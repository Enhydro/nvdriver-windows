use super::rm_class;
use super::server::{DmaMappingEntry, RmObjectEntry, RmServer, MAX_CLIENTS};
use nv_win_abi::wddm::RmDupObject;
use nv_win_abi::wddm::RmShare;
use nv_win_abi::NvStatus;
use nv_win_abi::Wire;

impl RmServer {
    pub(super) fn has_client(&self, h_client: u32) -> bool {
        h_client != 0 && self.clients.contains(&h_client)
    }

    fn alloc_root(&mut self, requested: u32) -> Result<u32, NvStatus> {
        // F3b: a caller-selected handle already held by any client is a
        // squat — reject it instead of installing a duplicate handle
        // two clients could each free/control through.
        if requested != 0 && self.clients.contains(&requested) {
            return Err(NvStatus::STATE_IN_USE);
        }
        // F3c: never evict another client to reuse its slot. A full
        // client table fails the allocation; the caller reclaims its
        // own clients explicitly via RM_FREE.
        if !self.clients.contains(&0) {
            return Err(NvStatus::INSUFFICIENT_RESOURCES);
        }
        let handle = if requested != 0 {
            requested
        } else {
            // Generated handles skip any value a caller already holds
            // (including a squatted generated-range handle).
            let mut h = self.next_client_handle;
            let mut tries = 0u32;
            while self.clients.contains(&h) && tries <= MAX_CLIENTS as u32 {
                h = h.wrapping_add(1);
                tries += 1;
            }
            if self.clients.contains(&h) {
                return Err(NvStatus::INSUFFICIENT_RESOURCES);
            }
            self.next_client_handle = h.wrapping_add(1);
            h
        };
        let slot_idx = self
            .clients
            .iter()
            .position(|c| *c == 0)
            .ok_or(NvStatus::INSUFFICIENT_RESOURCES)?;
        let slot = self
            .clients
            .get_mut(slot_idx)
            .ok_or(NvStatus::INSUFFICIENT_RESOURCES)?;
        *slot = handle;
        Ok(handle)
    }

    pub(super) fn alloc_object(
        &mut self,
        h_root: u32,
        h_parent: u32,
        h_new: u32,
        class_id: u32,
    ) -> Result<u32, NvStatus> {
        if matches!(
            class_id,
            rm_class::NV01_ROOT | rm_class::NV01_ROOT_NON_PRIV | rm_class::NV01_ROOT_CLIENT
        ) {
            return self.alloc_root(h_new);
        }
        if !self.has_client(h_root) {
            return Err(NvStatus::INVALID_CLIENT);
        }
        if h_new == 0 {
            return Err(NvStatus::INVALID_OBJECT_HANDLE);
        }
        if self
            .objects
            .iter()
            .any(|o| o.in_use && o.h_client == h_root && o.h_object == h_new)
        {
            return Err(NvStatus::STATE_IN_USE);
        }
        // F3c: never evict another client's objects (or client slot) to
        // satisfy this allocation. A full object table fails the
        // allocation; leaked entries are reclaimed by their owner.
        let slot_idx = self
            .objects
            .iter()
            .position(|o| !o.in_use)
            .ok_or(NvStatus::INSUFFICIENT_RESOURCES)?;
        let slot = self
            .objects
            .get_mut(slot_idx)
            .ok_or(NvStatus::INSUFFICIENT_RESOURCES)?;
        *slot = RmObjectEntry {
            in_use: true,
            h_client: h_root,
            h_parent,
            h_object: h_new,
            class_id,
        };
        Ok(h_new)
    }

    pub(super) fn free_object(&mut self, h_root: u32, h_object: u32) -> NvStatus {
        if !self.has_client(h_root) {
            return NvStatus::INVALID_CLIENT;
        }
        if h_object == h_root {
            for m in &mut self.dma_mappings {
                if m.in_use && m.h_client == h_root {
                    *m = DmaMappingEntry::empty();
                }
            }
            for o in &mut self.objects {
                if o.in_use && o.h_client == h_root {
                    *o = RmObjectEntry::empty();
                }
            }
            for c in &mut self.clients {
                if *c == h_root {
                    *c = 0;
                    return NvStatus::OK;
                }
            }
            return NvStatus::INVALID_CLIENT;
        }
        for o in &mut self.objects {
            if o.in_use && o.h_client == h_root && o.h_object == h_object {
                *o = RmObjectEntry::empty();
                return NvStatus::OK;
            }
        }
        NvStatus::OBJECT_NOT_FOUND
    }

    pub(super) fn dup_object(&mut self, dup: &RmDupObject) -> NvStatus {
        if !self.has_client(dup.h_client) || !self.has_client(dup.h_client_src) {
            return NvStatus::INVALID_CLIENT;
        }
        let src_class =
            match self.objects.iter().find(|o| {
                o.in_use && o.h_client == dup.h_client_src && o.h_object == dup.h_object_src
            }) {
                Some(o) => o.class_id,
                None => return NvStatus::OBJECT_NOT_FOUND,
            };
        match self.alloc_object(dup.h_client, dup.h_parent, dup.h_object, src_class) {
            Ok(_) => NvStatus::OK,
            Err(e) => e,
        }
    }

    pub(super) fn has_object(&self, h_client: u32, h_object: u32) -> bool {
        h_object == h_client
            || self
                .objects
                .iter()
                .any(|o| o.in_use && o.h_client == h_client && o.h_object == h_object)
    }

    #[inline(never)]
    pub(super) fn handle_share(&self, payload: &mut [u8]) -> Result<(), NvStatus> {
        let mut req = RmShare::decode(payload).map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        req.status = if !self.has_client(req.h_client) {
            NvStatus::INVALID_CLIENT.0
        } else if !self.has_object(req.h_client, req.h_object) {
            NvStatus::OBJECT_NOT_FOUND.0
        } else {
            NvStatus::OK.0
        };
        req.encode(payload)
            .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        Ok(())
    }
}
