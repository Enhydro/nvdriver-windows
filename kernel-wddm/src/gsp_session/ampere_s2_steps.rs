//! S2 steps 2-3 kernel glue (plan s10.2/s11.5): thin delegates to
//! the pure core `scanout_register_model` plans via the narrow
//! `S2StepIo` capability. Mutating capability calls stay behind the
//! executor's `StaticScanout` consult and the core plan-before-write
//! gates; absent arena refuses step 2. Root install and ctxdma alloc
//! still fail closed with `CapabilityRefused` where the enabling
//! prerequisite is unidentified (RmLink transport; RM backing-memory
//! handle / handle source — see `docs/S2_STEPS23_STAGE.md`).
//! No raw MMIO handle appears in core step signatures; the kernel
//! capability owns the session BAR0 borrow and session RM helpers.

use super::ampere::S2RegisterRequest;
use super::GspRuntimeSession;
use crate::pci::MappedBar0;
use nv_win_core::gpu::display::evo_ctxdma_model::{
    ctxdma_flags_surface, encode_ctxdma_bind, CtxDmaAllocParams, CTXDMA_ALLOC_PARAMS_SIZE,
    CTXDMA_BIND_PARAMS_SIZE, NV0002_CTRL_CMD_BIND_CONTEXTDMA, NV01_CONTEXT_DMA,
};
use nv_win_core::gpu::display::gmmu_root_install::CMD_DMA_SET_PAGE_DIRECTORY;
use nv_win_core::gpu::display::scanout_register_model::{
    step2_gmmu_map, step3_ctxdma_bind, RegisterError, S2SlotSteps, S2StepIo, WriteScratch,
    PAGE_BYTES,
};

/// Narrow hardware capability over the live session: window
/// channel from retained session state; BAR0 and session RM helpers
/// are owned here (core step signatures never take `MappedBar0`).
/// The integrator constructs it per registration call.
#[allow(dead_code)]
pub struct SessionStepIo<'a> {
    session: &'a mut GspRuntimeSession,
    bar0: &'a mut MappedBar0,
}

impl<'a> SessionStepIo<'a> {
    pub fn new(session: &'a mut GspRuntimeSession, bar0: &'a mut MappedBar0) -> Self {
        Self { session, bar0 }
    }
}

/// Validate the root page directory PA before any transport attempt:
/// nonzero and 4 KiB aligned (`gmmu_root_install::SetPageDirectoryParams`
/// layout from OGKM-MIT `ctrl0080dma.h:809-821` / nouveau GPLv2
/// `r535/nvrm/vmm.h:96-107`; header requires all channels idle during
/// the call, `ctrl0080dma.h:762-826`).
fn validate_root_pa(root_pa: u64) -> Result<u64, RegisterError> {
    if root_pa == 0 {
        return Err(RegisterError::InvalidSize);
    }
    if root_pa & (PAGE_BYTES - 1) != 0 {
        return Err(RegisterError::MisalignedVa);
    }
    Ok(root_pa)
}

/// Validate step-3 alloc args against the core plan: 4 KiB-aligned
/// tile PA, nonzero size, exact inclusive limit, pitch-surface flags
/// (`cl0002.h:42`, `nvos.h:1609-1619`, both OGKM-MIT; RM requires
/// ISO/NISO ctxdmas 4 KiB aligned, OGKM-MIT `disp_channel.c:699-711`).
fn validate_ctxdma_alloc_args(
    pa: u64,
    size: u64,
    flags: u32,
    limit_inclusive: u64,
) -> Result<(), RegisterError> {
    if pa == 0 || size == 0 {
        return Err(RegisterError::InvalidSize);
    }
    if pa & (PAGE_BYTES - 1) != 0 {
        return Err(RegisterError::MisalignedVa);
    }
    let end = pa
        .checked_add(size - 1)
        .ok_or(RegisterError::RangeOutOfAlloc)?;
    if limit_inclusive != end {
        return Err(RegisterError::RangeOutOfAlloc);
    }
    if flags != ctxdma_flags_surface(false) {
        return Err(RegisterError::CapabilityRefused);
    }
    Ok(())
}

/// Validate the bind handle pair before the RM control.
fn validate_ctxdma_bind_args(
    ctxdma: u32,
    channel: u32,
    client: u32,
    live: bool,
) -> Result<(), RegisterError> {
    if ctxdma == 0 {
        return Err(RegisterError::ZeroHandle);
    }
    if channel == 0 {
        return Err(RegisterError::ZeroChannel);
    }
    if client == 0 || !live {
        return Err(RegisterError::CapabilityRefused);
    }
    Ok(())
}

impl S2StepIo for SessionStepIo<'_> {
    fn window_channel(&self) -> u32 {
        self.session.window_channel
    }

    fn install_gmmu_root(&mut self, root_pa: u64) -> Result<(), RegisterError> {
        let root_pa = validate_root_pa(root_pa)?;
        self.install_gmmu_root_issue(root_pa)
    }

    fn alloc_surface_ctxdma(
        &mut self,
        pa: u64,
        size: u64,
        flags: u32,
        limit_inclusive: u64,
    ) -> Result<u32, RegisterError> {
        validate_ctxdma_alloc_args(pa, size, flags, limit_inclusive)?;
        let Some(h_memory) = self.session.ampere_s2_rm_memory_handle_for_tile(pa, size) else {
            return Err(RegisterError::CapabilityRefused);
        };
        self.alloc_surface_ctxdma_issue(pa, size, flags, limit_inclusive, h_memory)
    }

    fn bind_ctxdma(&mut self, ctxdma: u32, channel: u32) -> Result<(), RegisterError> {
        let client = self.session.disp_client;
        let live = self.session.ready && self.session.ampere_live;
        validate_ctxdma_bind_args(ctxdma, channel, client, live)?;
        self.bind_ctxdma_issue(ctxdma, channel, client)
    }

    fn free_ctxdma(&mut self, ctxdma: u32) -> Result<(), RegisterError> {
        let client = self.session.disp_client;
        let live = self.session.ready && self.session.ampere_live;
        validate_ctxdma_free_args(ctxdma, client, live)?;
        self.free_ctxdma_issue(ctxdma, client)
    }
}

impl SessionStepIo<'_> {
    /// Issue half of root install: `NV0080_CTRL_CMD_DMA_SET_PAGE_DIRECTORY`
    /// (`0x801813`, OGKM-MIT `ctrl0080dma.h:762-826`; nouveau GPLv2
    /// `r535/nvrm/vmm.h:96-107`) is encoded by the G5-3 codec, but
    /// no kernel RmLink transport has landed and this brief did not
    /// authorize the raw `forward_rm_control_obj_live` seam. Refuse
    /// fail-closed; see `docs/S2_STEPS23_STAGE.md`.
    fn install_gmmu_root_issue(&mut self, root_pa: u64) -> Result<(), RegisterError> {
        let _ = (root_pa, CMD_DMA_SET_PAGE_DIRECTORY);
        Err(RegisterError::CapabilityRefused)
    }

    /// Allocate `NV01_CONTEXT_DMA` (`0x02`) via the R570 RM alloc RPC
    /// using the landed `CtxDmaAllocParams` encoder. The backing
    /// `h_memory` comes only from the session tile mapping; when the
    /// direct RM memory object and client-chosen object-handle source
    /// are absent this refuses fail-closed (never a caller echo).
    fn alloc_surface_ctxdma_issue(
        &mut self,
        pa: u64,
        size: u64,
        flags: u32,
        limit_inclusive: u64,
        h_memory: u32,
    ) -> Result<u32, RegisterError> {
        let params = CtxDmaAllocParams::new(h_memory, flags, limit_inclusive);
        let mut encoded = [0u8; CTXDMA_ALLOC_PARAMS_SIZE];
        params
            .encode(&mut encoded)
            .map_err(|_| RegisterError::CapabilityRefused)?;
        let Some(slot) = self.session.ampere_s2_slot_for_tile_range(pa, size) else {
            return Err(RegisterError::CapabilityRefused);
        };
        let Some((client, parent, object)) = self
            .session
            .ampere_s2_rm_ctxdma_alloc_target(slot, NV01_CONTEXT_DMA)
        else {
            return Err(RegisterError::CapabilityRefused);
        };
        let status = self
            .session
            .ampere_rm_alloc_r570(
                self.bar0,
                [client, parent, object, NV01_CONTEXT_DMA],
                &encoded,
            )
            .map_err(|_| RegisterError::CapabilityRefused)?;
        if status != 0 || object == 0 {
            return Err(RegisterError::CapabilityRefused);
        }
        Ok(object)
    }

    /// Bind the allocated ctxdma to the window channel through
    /// `NV0002_CTRL_CMD_BIND_CONTEXTDMA` (`0x20102`, params
    /// `{hChannel}` 4 B; OGKM-MIT `ctrl0002.h:147-153`) with the
    /// landed bind encoder.
    fn bind_ctxdma_issue(
        &mut self,
        ctxdma: u32,
        channel: u32,
        client: u32,
    ) -> Result<(), RegisterError> {
        let mut params = [0u8; CTXDMA_BIND_PARAMS_SIZE];
        encode_ctxdma_bind(channel, &mut params).map_err(|_| RegisterError::CapabilityRefused)?;
        let status = self
            .session
            .ampere_rm_ctrl_r570(
                self.bar0,
                client,
                ctxdma,
                NV0002_CTRL_CMD_BIND_CONTEXTDMA,
                &mut params,
            )
            .map_err(|_| RegisterError::CapabilityRefused)?;
        if status == 0 {
            Ok(())
        } else {
            Err(RegisterError::CapabilityRefused)
        }
    }

    /// Bare ctxdma free via `rpc_free_v03_00` (`FN_FREE` 10; nouveau
    /// GPLv2 `r535/nvrm/alloc.h:22-36`, `r535/alloc.c:28-46`). Open
    /// nvkms never sends `NV0002_CTRL_CMD_UNBIND_CONTEXTDMA`
    /// (`0x20103`), so teardown is a bare object free.
    fn free_ctxdma_issue(&mut self, ctxdma: u32, client: u32) -> Result<(), RegisterError> {
        let status = self
            .session
            .ampere_rm_free_r570(self.bar0, client, ctxdma)
            .map_err(|_| RegisterError::CapabilityRefused)?;
        if status == 0 {
            Ok(())
        } else {
            Err(RegisterError::CapabilityRefused)
        }
    }
}

/// Validate the free handle/client before the RM free RPC.
fn validate_ctxdma_free_args(ctxdma: u32, client: u32, live: bool) -> Result<(), RegisterError> {
    if ctxdma == 0 {
        return Err(RegisterError::ZeroHandle);
    }
    if client == 0 || !live {
        return Err(RegisterError::CapabilityRefused);
    }
    Ok(())
}

impl GspRuntimeSession {
    /// Derive the backing RM memory handle for the step-1 slot tile
    /// range `[pa, pa+size)` (plan Q3 ruling: never caller echo).
    /// OPEN at this stage: the step-1 tile is a KMD planner
    /// allocation, not an RM memory object, and no open source
    /// identifies a mirrored RM memory handle; refuse fail-closed
    /// until the session RM layer owns one.
    pub(super) fn ampere_s2_rm_memory_handle_for_tile(&self, pa: u64, size: u64) -> Option<u32> {
        let _slot = self.ampere_s2_slot_for_tile_range(pa, size)?;
        None
    }

    fn ampere_s2_slot_for_tile_range(&self, pa: u64, size: u64) -> Option<usize> {
        let mut index = 0usize;
        while index < self.s2_slots.len() {
            if let Some(Some(slot)) = self.s2_slots.get(index) {
                if slot.alloc.base == pa && slot.alloc.size == size {
                    return Some(index);
                }
            }
            index += 1;
        }
        None
    }

    /// RM alloc target for the ctxdma object. OPEN: no session field
    /// carries the display device parent handle, and the object
    /// handle is client-chosen (nvkms `nvGenerateUnixRmHandle`,
    /// OGKM-MIT `nvkms-ctxdma.c:185-194`); never fabricate either.
    fn ampere_s2_rm_ctxdma_alloc_target(&self, slot: usize, class: u32) -> Option<(u32, u32, u32)> {
        let client = self.disp_client;
        let _ = (slot, class, client);
        None
    }

    /// Step 2 impl: core plan-before-write GMMU map over the
    /// session arena. Absent arena, slot, or steps state refuses
    /// fail-closed (typed code 2 via the delegate).
    pub(crate) fn ampere_s2_step2_impl(
        &mut self,
        cap: &mut dyn S2StepIo,
        request: &S2RegisterRequest,
    ) -> u64 {
        let Some(arch) = self.ampere_s2_scanout_arch() else {
            return 2;
        };
        if request.slot >= self.s2_slots.len() {
            return 2;
        }
        let Some(alloc) = self
            .s2_slots
            .get(request.slot)
            .and_then(|s| s.as_ref())
            .map(|s| s.alloc)
        else {
            return 2;
        };
        if self.s2_arena_dma.is_none() {
            return 2;
        }
        if let Some(slot) = self.s2_slots.get_mut(request.slot).and_then(|s| s.as_mut()) {
            if slot.steps.is_none() {
                slot.steps = Some(S2SlotSteps::new());
            }
        }
        let Some(arena_dma) = self.s2_arena_dma.as_mut() else {
            return 2;
        };
        let arena_pa = arena_dma.phys_addr();
        // SAFETY: arena DMA buffer owned by the session (coherent
        // allocation sized to a multiple of 8); exclusively
        // borrowed here under the executor discipline.
        let arena_bytes = unsafe { arena_dma.as_bytes_mut() };
        // SAFETY: byte length is a multiple of 8 and the allocation
        // outlives this call.
        let arena: &mut [u64] = unsafe {
            core::slice::from_raw_parts_mut(
                arena_bytes.as_mut_ptr().cast::<u64>(),
                arena_bytes.len() / 8,
            )
        };
        let Some(slot) = self.s2_slots.get_mut(request.slot).and_then(|s| s.as_mut()) else {
            return 2;
        };
        let Some(steps) = slot.steps.as_mut() else {
            return 2;
        };
        let scratch = match arch {
            nv_win_core::gpu::vram_vaspace_model::ScanoutArch::Ampere => {
                WriteScratch::V2(&mut self.s2_scratch)
            }
            nv_win_core::gpu::vram_vaspace_model::ScanoutArch::Blackwell => {
                WriteScratch::V3(&mut self.s2_scratch)
            }
        };
        match step2_gmmu_map(
            cap,
            steps,
            &alloc,
            arch,
            request.phys_base,
            request.backing_va,
            arena,
            arena_pa,
            scratch,
        ) {
            Ok(()) => 0,
            Err(_) => 2,
        }
    }

    /// Step 3 impl: core ctxdma bind over the authoritative
    /// step-1 alloc; capability validates-and-issues behind the
    /// executor deny gates.
    pub(crate) fn ampere_s2_step3_impl(
        &mut self,
        cap: &mut dyn S2StepIo,
        request: &S2RegisterRequest,
    ) -> u64 {
        if request.slot >= self.s2_slots.len() {
            return 2;
        }
        let Some(alloc) = self
            .s2_slots
            .get(request.slot)
            .and_then(|s| s.as_ref())
            .map(|s| s.alloc)
        else {
            return 2;
        };
        let Some(slot) = self.s2_slots.get_mut(request.slot).and_then(|s| s.as_mut()) else {
            return 2;
        };
        let Some(steps) = slot.steps.as_mut() else {
            return 2;
        };
        match step3_ctxdma_bind(cap, steps, &alloc) {
            Ok(()) => 0,
            Err(_) => 2,
        }
    }

    /// Clear only the failed slot's leaf PTEs in the step-2
    /// arena (unwind UnmapGmmu execution, P2): core
    /// `clear_gmmu_map` walks `plan.va` leaves; success requires
    /// cleared == plan.pages. Shared intermediates remain
    /// (enabling refcount item). No arena = false (fail-closed).
    pub(crate) fn ampere_s2_clear_arena(
        &mut self,
        plan: &nv_win_core::gpu::display::scanout_register_model::GmmuMapPlan,
    ) -> bool {
        if let Some(dma) = self.s2_arena_dma.as_mut() {
            let arena_pa = dma.phys_addr();
            // SAFETY: arena DMA owned by the session; exclusive
            // access under the executor discipline.
            let bytes = unsafe { dma.as_bytes_mut() };
            // SAFETY: byte length is a multiple of 8 and the
            // allocation outlives this call.
            let arena: &mut [u64] = unsafe {
                core::slice::from_raw_parts_mut(bytes.as_mut_ptr().cast::<u64>(), bytes.len() / 8)
            };
            match nv_win_core::gpu::display::scanout_register_model::clear_gmmu_map(
                arena, arena_pa, plan,
            ) {
                Ok(cleared) => cleared == plan.pages,
                Err(_) => false,
            }
        } else {
            false
        }
    }
}
