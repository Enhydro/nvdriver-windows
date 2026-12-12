//! S2 steps 2-3 kernel glue (plan s10.2/s11.5): thin delegates to
//! the pure core `scanout_register_model` plans via the narrow
//! `S2StepIo` capability. Fail-closed today: absent arena refuses
//! step 2; capability install/alloc/bind/free refuse until the
//! enabling landing identifies the RM map/RPC surface and adopts
//! the brief-lock executor section (s11.5). No raw MMIO handle
//! appears in step signatures.

use super::ampere::S2RegisterRequest;
use super::GspRuntimeSession;
use nv_win_core::gpu::display::scanout_register_model::{
    step2_gmmu_map, step3_ctxdma_bind, RegisterError, S2SlotSteps, S2StepIo, WriteScratch,
};

/// Narrow hardware capability over the live session: window
/// channel from retained session state; every hardware op
/// refuses fail-closed at this stage (see module doc). The
/// integrator constructs it per registration call.
#[allow(dead_code)]
pub struct SessionStepIo<'a> {
    session: &'a mut GspRuntimeSession,
}

impl<'a> SessionStepIo<'a> {
    pub fn new(session: &'a mut GspRuntimeSession) -> Self {
        Self { session }
    }
}

impl S2StepIo for SessionStepIo<'_> {
    fn window_channel(&self) -> u32 {
        self.session.window_channel
    }

    fn install_gmmu_root(&mut self, _root_pa: u64) -> Result<(), RegisterError> {
        Err(RegisterError::CapabilityRefused)
    }

    fn alloc_surface_ctxdma(
        &mut self,
        _pa: u64,
        _size: u64,
        _flags: u32,
        _limit_inclusive: u64,
    ) -> Result<u32, RegisterError> {
        Err(RegisterError::CapabilityRefused)
    }

    fn bind_ctxdma(&mut self, _ctxdma: u32, _channel: u32) -> Result<(), RegisterError> {
        Err(RegisterError::CapabilityRefused)
    }

    fn free_ctxdma(&mut self, _ctxdma: u32) -> Result<(), RegisterError> {
        Err(RegisterError::CapabilityRefused)
    }
}

impl GspRuntimeSession {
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
        let Some(alloc) = self.s2_slots[request.slot].as_ref().map(|s| s.alloc) else {
            return 2;
        };
        if self.s2_arena_dma.is_none() {
            return 2;
        }
        if let Some(slot) = self.s2_slots[request.slot].as_mut() {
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
        let Some(slot) = self.s2_slots[request.slot].as_mut() else {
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
    /// step-1 alloc; capability refuses at this stage.
    pub(crate) fn ampere_s2_step3_impl(
        &mut self,
        cap: &mut dyn S2StepIo,
        request: &S2RegisterRequest,
    ) -> u64 {
        if request.slot >= self.s2_slots.len() {
            return 2;
        }
        let Some(alloc) = self.s2_slots[request.slot].as_ref().map(|s| s.alloc) else {
            return 2;
        };
        let Some(slot) = self.s2_slots[request.slot].as_mut() else {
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
                core::slice::from_raw_parts_mut(
                    bytes.as_mut_ptr().cast::<u64>(),
                    bytes.len() / 8,
                )
            };
            match nv_win_core::gpu::display::scanout_register_model::clear_gmmu_map(
                arena,
                arena_pa,
                plan,
            ) {
                Ok(cleared) => cleared == plan.pages,
                Err(_) => false,
            }
        } else {
            false
        }
    }
}
