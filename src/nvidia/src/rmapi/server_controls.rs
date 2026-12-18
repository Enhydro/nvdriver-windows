use super::bounds::{read_u32_le, read_u64_le};
use super::controls;
use super::identity::adapter_product_name;
use super::rm_class;
use super::server::{DmaMappingEntry, RmServer};
use crate::gpu::ProbedIdentity;
use nv_win_abi::wddm::KmdAdapterInfo;
use nv_win_abi::wddm::RmAllocContextDma2;
use nv_win_abi::wddm::RmAllocInlineHeader;
use nv_win_abi::wddm::RmAllocMemory64;
use nv_win_abi::wddm::RmBindContextDma;
use nv_win_abi::wddm::RmConfigGet;
use nv_win_abi::wddm::RmControlInlineHeader;
use nv_win_abi::wddm::RmI2cAccess;
use nv_win_abi::wddm::RmMapMemory;
use nv_win_abi::wddm::RmMapMemoryDma;
use nv_win_abi::wddm::RmUnmapMemoryDma;
use nv_win_abi::wddm::RmVidHeapControl;
use nv_win_abi::NvStatus;
use nv_win_abi::RmControl;
use nv_win_abi::Wire;

impl RmServer {
    pub(super) fn handle_control(&self, ctrl: &RmControl) -> NvStatus {
        if !self.has_client(ctrl.h_client) {
            return NvStatus::INVALID_CLIENT;
        }
        if !self.has_object(ctrl.h_client, ctrl.h_object) {
            return NvStatus::OBJECT_NOT_FOUND;
        }
        NvStatus::NOT_SUPPORTED
    }

    #[inline(never)]
    pub(super) fn handle_kmd_adapter_info(
        &self,
        identity: Option<ProbedIdentity>,
        payload: &mut [u8],
    ) -> Result<(), NvStatus> {
        if payload.len() != KmdAdapterInfo::SIZE {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        // Live-verified [O] on RTX 5090 stock 621.01:
        // +0x00 = decimal driver version (e.g. 62147 = 621.47 * 100)
        // +0x10 = ASCII branch string ("r620_97-3\0")
        // +0x50 = ASCII product name ("NVIDIA GeForce RTX 5090\0")
        payload.fill(0);
        payload[0x00..0x04].copy_from_slice(&62147u32.to_le_bytes());
        const BRANCH: &[u8] = b"r620_97-3\0";
        payload[0x10..0x10 + BRANCH.len()].copy_from_slice(BRANCH); // panic-audit: guarded(payload length equals SIZE entry check)
        let name = adapter_product_name(identity);
        let n = name.len().min(64);
        payload[0x50..0x50 + n].copy_from_slice(&name[..n]); // panic-audit: guarded(payload length equals SIZE entry check)
        Ok(())
    }

    #[inline(never)]
    pub(super) fn handle_config_get(
        &self,
        identity: Option<ProbedIdentity>,
        payload: &mut [u8],
    ) -> Result<(), NvStatus> {
        let mut req = RmConfigGet::decode(payload).map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        if !self.has_client(req.h_client) {
            req.status = NvStatus::INVALID_CLIENT.0;
        } else {
            req.value = match req.index {
                0x0000_0001 => identity.map_or(0x1b2, |id| id.boot_id.chip_id),
                _ => 0,
            };
            req.status = NvStatus::OK.0;
        }
        req.encode(payload)
            .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        Ok(())
    }

    #[inline(never)]
    pub(super) fn handle_vid_heap_control(&mut self, payload: &mut [u8]) -> Result<(), NvStatus> {
        if payload.len() != RmVidHeapControl::SIZE {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        let h_root = read_u32_le(payload, 0x00)?;
        let function = read_u32_le(payload, 0x08)?;
        let status = if !self.has_client(h_root) {
            NvStatus::INVALID_CLIENT
        } else {
            match function {
                // NVOS32_FUNCTION_INFO (5) / FREE (4) / ALLOC_SIZE (2)
                2 => {
                    let size = read_u64_le(payload, 0x38)?;
                    let align_sz = (size.saturating_add(0xfff)) & !0xfff;
                    if self.vram_used.saturating_add(align_sz) <= self.vram_total {
                        let off = self.vram_used;
                        self.vram_used = self.vram_used.saturating_add(align_sz);
                        payload[0x30..0x38].copy_from_slice(&off.to_le_bytes());
                        NvStatus::OK
                    } else {
                        NvStatus::INSUFFICIENT_RESOURCES
                    }
                }
                4 | 5 => NvStatus::OK,
                _ => NvStatus::OK,
            }
        };
        let free = self.vram_total.saturating_sub(self.vram_used);
        payload[0x14..0x18].copy_from_slice(&status.0.to_le_bytes());
        payload[0x18..0x20].copy_from_slice(&self.vram_total.to_le_bytes());
        payload[0x20..0x28].copy_from_slice(&free.to_le_bytes());
        Ok(())
    }

    #[inline(never)]
    pub(super) fn handle_i2c_access(&self, payload: &mut [u8]) -> Result<(), NvStatus> {
        let mut req = RmI2cAccess::decode(payload).map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        req.status = if !self.has_client(req.h_client) {
            NvStatus::INVALID_CLIENT.0
        } else {
            NvStatus::NOT_SUPPORTED.0
        };
        req.encode(payload)
            .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        Ok(())
    }

    #[inline(never)]
    pub(super) fn handle_map_memory(&self, payload: &mut [u8]) -> Result<(), NvStatus> {
        let mut req = RmMapMemory::decode(payload).map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        let is_rusd = self.objects.iter().any(|o| {
            o.in_use
                && o.h_client == req.h_client
                && o.h_object == req.h_memory
                && o.class_id == 0x00de
        });
        if !self.has_client(req.h_client) {
            req.status = NvStatus::INVALID_CLIENT.0;
        } else if !self.has_object(req.h_client, req.h_memory) {
            req.status = NvStatus::OBJECT_NOT_FOUND.0;
        } else if is_rusd {
            // RM User Shared Data (`NV00DE_RUSD`) has no kernel-to-user mapped shared page yet;
            // returning NOT_SUPPORTED here triggers NVML's live GSP-RM thermal RPC fallback.
            req.status = NvStatus::NOT_SUPPORTED.0;
        } else {
            // Do not claim OK without mapping a valid user-mode VA into `p_linear_address`,
            // otherwise UMDs (e.g. `nvoglv64.dll` HOPPER_USERMODE_A PTIMER) dereference garbage.
            req.linear_address = 0;
            req.status = NvStatus::NOT_SUPPORTED.0;
        }
        req.encode(payload)
            .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        Ok(())
    }

    #[inline(never)]
    pub(super) fn handle_map_memory_dma(&mut self, payload: &mut [u8]) -> Result<(), NvStatus> {
        let mut req = RmMapMemoryDma::decode(payload).map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        // Live Windows `0x0500001B` (`48` B) also carries `NVOS33_PARAMETERS` (`NvRmMapMemory`),
        // where `hMemory` is at `+0x08` (`req.h_dma`), `+0x0c` (`req.h_memory`) is padding (`0`),
        // and `status` is at `+0x28`. Detect both layouts cleanly.
        let is_nvos33 = req.h_memory == 0 && req.h_dma != 0;
        let mem_handle = if is_nvos33 { req.h_dma } else { req.h_memory };
        let is_rusd = self.objects.iter().any(|o| {
            o.in_use
                && o.h_client == req.h_client
                && o.h_object == mem_handle
                && o.class_id == 0x00de
        });
        if !self.has_client(req.h_client) {
            req.status = NvStatus::INVALID_CLIENT.0;
        } else if !self.has_object(req.h_client, mem_handle) {
            req.status = NvStatus::OBJECT_NOT_FOUND.0;
        } else if is_rusd {
            // RM User Shared Data (`NV00DE_RUSD`) has no kernel-to-user mapped shared page yet;
            // returning NOT_SUPPORTED triggers NVML's live GSP-RM thermal RPC fallback.
            req.status = NvStatus::NOT_SUPPORTED.0;
        } else if is_nvos33 {
            req.status = NvStatus::NOT_SUPPORTED.0;
        } else if let Some(slot) = self.dma_mappings.iter_mut().find(|m| !m.in_use) {
            let align_len = (req.length.max(0x1000).saturating_add(0xffff)) & !0xffff;
            let va = if req.dma_offset != 0 {
                req.dma_offset
            } else {
                let assigned = self.next_gpu_va;
                self.next_gpu_va = self.next_gpu_va.saturating_add(align_len);
                assigned
            };
            *slot = DmaMappingEntry {
                in_use: true,
                h_client: req.h_client,
                h_memory: req.h_memory,
                dma_offset: va,
                length: align_len,
            };
            req.dma_offset = va;
            req.status = NvStatus::OK.0;
        } else {
            req.status = NvStatus::INSUFFICIENT_RESOURCES.0;
        }
        req.encode(payload)
            .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        Ok(())
    }

    #[inline(never)]
    pub(super) fn handle_unmap_memory_dma(&mut self, payload: &mut [u8]) -> Result<(), NvStatus> {
        let mut req = RmUnmapMemoryDma::decode(payload).map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        if !self.has_client(req.h_client) {
            req.status = NvStatus::INVALID_CLIENT.0;
        } else if let Some(slot) = self.dma_mappings.iter_mut().find(|m| {
            m.in_use
                && m.h_client == req.h_client
                && m.h_memory == req.h_memory
                && m.dma_offset == req.dma_offset
        }) {
            *slot = DmaMappingEntry::empty();
            req.status = NvStatus::OK.0;
        } else {
            req.status = NvStatus::OBJECT_NOT_FOUND.0;
        }
        req.encode(payload)
            .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        Ok(())
    }

    #[inline(never)]
    pub(super) fn handle_alloc_context_dma2(&mut self, payload: &mut [u8]) -> Result<(), NvStatus> {
        let mut req =
            RmAllocContextDma2::decode(payload).map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        req.status = match self.alloc_object(
            req.h_object_parent,
            req.h_object_parent,
            req.h_object_new,
            req.h_class,
        ) {
            Ok(_) => NvStatus::OK.0,
            Err(st) => st.0,
        };
        req.encode(payload)
            .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        Ok(())
    }

    #[inline(never)]
    pub(super) fn handle_bind_context_dma(&self, payload: &mut [u8]) -> Result<(), NvStatus> {
        let mut req = RmBindContextDma::decode(payload).map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        req.status = if !self.has_client(req.h_client) {
            NvStatus::INVALID_CLIENT.0
        } else if !self.has_object(req.h_client, req.h_ctx_dma) {
            NvStatus::OBJECT_NOT_FOUND.0
        } else {
            NvStatus::OK.0
        };
        req.encode(payload)
            .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        Ok(())
    }

    #[inline(never)]
    pub(super) fn handle_alloc_memory64(&mut self, payload: &mut [u8]) -> Result<(), NvStatus> {
        let mut req = RmAllocMemory64::decode(payload).map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        req.status = match self.alloc_object(
            req.h_root,
            req.h_object_parent,
            req.h_object_new,
            req.h_class,
        ) {
            Ok(_) => NvStatus::OK.0,
            Err(st) => st.0,
        };
        req.encode(payload)
            .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        Ok(())
    }

    #[inline(never)]
    pub(super) fn handle_alloc_inline(&mut self, payload: &mut [u8]) -> Result<(), NvStatus> {
        if payload.len() < RmAllocInlineHeader::SIZE {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        let mut hdr = RmAllocInlineHeader::decode(&payload[..RmAllocInlineHeader::SIZE])
            .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        let need = RmAllocInlineHeader::SIZE
            .checked_add(hdr.params_size as usize)
            .ok_or(NvStatus::INVALID_ARGUMENT)?;
        if need > payload.len() {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        match self.alloc_object(hdr.h_root, hdr.h_parent, hdr.h_new, hdr.class) {
            Ok(h) => {
                if matches!(
                    hdr.class,
                    rm_class::NV01_ROOT | rm_class::NV01_ROOT_NON_PRIV | rm_class::NV01_ROOT_CLIENT
                ) {
                    hdr.h_root = h;
                    hdr.h_new = h;
                    if hdr.params_size >= 4 {
                        payload[RmAllocInlineHeader::SIZE..RmAllocInlineHeader::SIZE + 4]
                            .copy_from_slice(&h.to_le_bytes());
                    }
                }
                hdr.status = NvStatus::OK.0;
            }
            Err(st) => hdr.status = st.0,
        }
        hdr.encode(&mut payload[..RmAllocInlineHeader::SIZE])
            .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        Ok(())
    }

    /// Dispatches one RM control command (`NVOS54` or inline) against a caller-marshaled parameter
    /// slice after validating `(h_client, h_object)`.
    #[inline(never)]
    pub fn dispatch_control_params(
        &self,
        identity: Option<ProbedIdentity>,
        h_client: u32,
        h_object: u32,
        cmd: u32,
        params: &mut [u8],
    ) -> NvStatus {
        // F3a: ownership is required unconditionally — `h_client == 0`
        // is not a bypass (has_client already rejects 0).
        if !self.has_client(h_client) {
            return NvStatus::INVALID_CLIENT;
        }
        if !self.has_object(h_client, h_object) {
            return NvStatus::OBJECT_NOT_FOUND;
        }
        controls::dispatch_rm_control_with_gpu_id(identity, self.gpu_id, cmd, params)
    }

    #[inline(never)]
    pub(super) fn handle_control_inline(
        &mut self,
        identity: Option<ProbedIdentity>,
        payload: &mut [u8],
    ) -> Result<(), NvStatus> {
        if payload.len() < RmControlInlineHeader::SIZE {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        let mut hdr = RmControlInlineHeader::decode(&payload[..RmControlInlineHeader::SIZE])
            .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        let need = RmControlInlineHeader::SIZE
            .checked_add(hdr.params_size as usize)
            .ok_or(NvStatus::INVALID_ARGUMENT)?;
        if need > payload.len() {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        let inline_params = &mut payload[RmControlInlineHeader::SIZE..need]; // panic-audit: guarded(need at most payload length check above)
        hdr.status = self
            .dispatch_control_params(identity, hdr.h_client, hdr.h_object, hdr.cmd, inline_params)
            .0;
        hdr.encode(&mut payload[..RmControlInlineHeader::SIZE])
            .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        Ok(())
    }
}
