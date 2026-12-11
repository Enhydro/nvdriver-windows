//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` gate-2 (allocation) to
//! gate-3 (NOP kick) transition plan.
//!
//! Zero MMIO/I/O, zero heap, zero unchecked indexing. Gate 2 ends when every
//! GSP-RM allocation the first engine kick needs exists with exact sizes,
//! alignments, and apertures; gate 3 is the first NOP pushbuffer submitted
//! through the GPFIFO ring, completed by the fence semaphore, and retired in
//! order. This module codifies that handoff without duplicating the
//! mechanics owned elsewhere:
//!
//! - [`crate::gpu::channel_alloc_model`] — exact RM alloc/control op order,
//!   `ChannelBringupPlan::to_ring_config`, per-step rollback.
//! - [`crate::gpu::submit_model`] — GPFIFO ring, `SubmitPlan`, fence retire.
//! - [`crate::gpu::engine_push_model`] — NOP pushbuffer emission,
//!   `submit_work_item_to_ring`.
//! - [`crate::gpu::sim_gpu_model`] — offline oracle that executes the plan
//!   (`FakeGspRm::execute_bringup`, `SimGpuDevice::{apply_submit_plan, step,
//!   poll_and_retire_channel, apply_tdr_recovery}`).
//!
//! Clean-room open-source provenance (read-only):
//! - `open-gpu-kernel-modules/.../cla06c.h`, `clc56f.h`, `clc6b5.h`
//!   (allocation parameter structs, consumed via `channel_alloc_model`).
//! - `linux-nouveau/.../nvkm/subdev/mmu/vmmgp100.c:237-252`
//!   (`gp100_vmm_pde` host-table VOL precedent for table placement checks).
//!
//! Anything beyond the plan shapes above — live runlist programming,
//! interrupt routing, TDR timeouts in wall-clock time — is explicitly
//! UNVERIFIED and stays in the sim oracle (`SimGpuDevice` injected ticks).

#[cfg(test)]
mod tests;

use super::channel_alloc_model::{ChannelAllocError, ChannelBringupPlan, MemRole, TeardownPlan};
use super::submit_model::RingConfig;

// ---------------------------------------------------------------------------
// Gate-2 exit checklist
// ---------------------------------------------------------------------------

/// Minimum pushbuffer arena the NOP kick needs (one NOP + fence-release
/// semaphore sequence fits in far less; the bound mirrors
/// `ChannelBringupPlan::to_ring_config`'s `< 16 dwords` rejection).
pub const MIN_NOP_KICK_PB_DWORDS: u32 = 16;

/// Minimum GPFIFO entries for one kick plus back-pressure headroom
/// (mirrors `ContextRingModel::new`'s `ring_entries >= 2` floor, doubled so
/// a second kick can queue while the first retires).
pub const MIN_NOP_KICK_RING_ENTRIES: u32 = 4;

/// Exact allocation set gate 2 must hand to gate 3, extracted from a
/// [`ChannelBringupPlan`]. All VAs are GPU virtual addresses the KMD/GSP
/// programmed; the kick itself only reads them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gate2Artifacts {
    pub gpfifo_entries: u32,
    pub gpfifo_va: u64,
    pub userd_va: u64,
    pub pb_va: u64,
    pub pb_dwords: u32,
    pub sem_va: u64,
    pub notifier_va: u64,
    pub node_ordinal: u16,
    pub engine_ordinal: u16,
}

/// Verify the gate-2 exit criteria against `plan`: every memory role the NOP
/// kick touches must be present with a 4 KiB-aligned VA and nonzero size, the
/// ring must hold at least [`MIN_NOP_KICK_RING_ENTRIES`] power-of-two
/// entries, and the pushbuffer must hold [`MIN_NOP_KICK_PB_DWORDS`] dwords.
/// Missing or under-sized roles fail closed with the existing
/// [`ChannelAllocError`] variants (no new error type: the checklist adds
/// presence rules, not new failure modes).
pub fn check_gate2_exit(plan: &ChannelBringupPlan) -> Result<Gate2Artifacts, ChannelAllocError> {
    let need = |role: MemRole| {
        plan.find_mem(role)
            .ok_or(ChannelAllocError::MissingReplyData)
    };
    let gpfifo = need(MemRole::GpFifoRing)?;
    let userd = need(MemRole::Userd)?;
    let pb = need(MemRole::PushbufferArena)?;
    let sem = need(MemRole::SemaphorePage)?;
    let notifier = need(MemRole::ErrorNotifier)?;
    for spec in [gpfifo, userd, pb, sem, notifier] {
        if spec.gpu_va & 0xfff != 0 || spec.size_bytes == 0 {
            return Err(ChannelAllocError::InvalidInput);
        }
    }
    let entries = plan.config.gpfifo_entries;
    if entries < MIN_NOP_KICK_RING_ENTRIES || !entries.is_power_of_two() {
        return Err(ChannelAllocError::InvalidInput);
    }
    let pb_dwords = plan.config.pushbuffer_bytes / 4;
    if pb_dwords < MIN_NOP_KICK_PB_DWORDS {
        return Err(ChannelAllocError::InvalidInput);
    }
    Ok(Gate2Artifacts {
        gpfifo_entries: entries,
        gpfifo_va: gpfifo.gpu_va,
        userd_va: userd.gpu_va,
        pb_va: pb.gpu_va,
        pb_dwords,
        sem_va: sem.gpu_va,
        notifier_va: notifier.gpu_va,
        node_ordinal: plan.config.node_ordinal,
        engine_ordinal: plan.config.engine_ordinal,
    })
}

// ---------------------------------------------------------------------------
// Gate-3 NOP kick plan
// ---------------------------------------------------------------------------

/// One ordered step of the NOP kick. The payload bytes themselves are owned
/// by `submit_model`/`engine_push_model`; the plan only orders the operations
/// and pins the fence values the sim oracle must observe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KickStep {
    /// Submit the channel to the runlist (`chid`, `runlist_id` from live RM
    /// replies; the plan carries the values, never programs hardware).
    RunlistSubmit { chid: u16, runlist_id: u16 },
    /// Emit one NOP + fence-release pushbuffer and queue it on the ring for
    /// `fence_id`.
    SubmitNop { fence_id: u64 },
    /// Advance the simulated engine until the fence semaphore completes.
    GpuStepAndRetire { fence_id: u64 },
}

/// Bounded gate-3 plan: `kick_count` NOP kicks with strictly increasing
/// fence ids starting at `first_fence`.
pub struct NopKickPlan {
    steps: [KickStep; MAX_KICK_STEPS],
    len: usize,
    /// First fence id; kick `i` (0-based) uses `first_fence + i`.
    pub first_fence: u64,
    pub kick_count: usize,
}

/// Three steps per kick (submit, step/retire) plus one runlist submit.
pub const MAX_KICK_STEPS: usize = 1 + 2 * MAX_KICKS_PER_PLAN;
/// Upper bound on kicks per plan (fence ids stay dense for the oracle).
pub const MAX_KICKS_PER_PLAN: usize = 8;

impl NopKickPlan {
    pub const fn empty() -> Self {
        Self {
            steps: [KickStep::RunlistSubmit {
                chid: 0,
                runlist_id: 0,
            }; MAX_KICK_STEPS],
            len: 0,
            first_fence: 0,
            kick_count: 0,
        }
    }

    fn push(&mut self, step: KickStep) -> Result<(), ChannelAllocError> {
        let slot = self
            .steps
            .get_mut(self.len)
            .ok_or(ChannelAllocError::InvalidCapacity)?;
        *slot = step;
        self.len += 1;
        Ok(())
    }

    pub fn steps_slice(&self) -> &[KickStep] {
        self.steps.get(..self.len).unwrap_or(&[])
    }

    /// Fence id of kick `i` (0-based). Wraps fail-closed: callers pass dense
    /// counts (`kick_count <= MAX_KICKS_PER_PLAN`) so `first_fence + i`
    /// cannot overflow in practice; the checked add still guards it.
    pub fn fence_for_kick(&self, i: usize) -> Result<u64, ChannelAllocError> {
        if i >= self.kick_count {
            return Err(ChannelAllocError::StepOutOfRange);
        }
        self.first_fence
            .checked_add(i as u64)
            .ok_or(ChannelAllocError::VaRangeOverflow)
    }
}

/// Build the gate-3 plan: one runlist submit for the channel plus
/// `kick_count` dense-fence NOP submit/retire pairs. `ring` carries the live
/// RM reply metadata (`cid`, `hw_runlist_id`) — the same struct
/// `to_ring_config` produces.
pub fn build_nop_kick_plan(
    artifacts: &Gate2Artifacts,
    ring: &RingConfig,
    first_fence: u64,
    kick_count: usize,
    out: &mut NopKickPlan,
) -> Result<(), ChannelAllocError> {
    if kick_count == 0 || kick_count > MAX_KICKS_PER_PLAN {
        return Err(ChannelAllocError::InvalidInput);
    }
    if first_fence.checked_add(kick_count as u64).is_none() {
        return Err(ChannelAllocError::VaRangeOverflow);
    }
    if artifacts.gpfifo_va != ring.gpfifo_gpu_va
        || artifacts.pb_va != ring.pb_arena_gpu_va
        || artifacts.sem_va != ring.sem_gpu_va
    {
        // Ring config must describe the same VAs the gate-2 checklist
        // approved: no silent VA substitution between the gates.
        return Err(ChannelAllocError::MissingReplyData);
    }
    *out = NopKickPlan::empty();
    out.first_fence = first_fence;
    out.kick_count = kick_count;
    out.push(KickStep::RunlistSubmit {
        chid: ring.chid,
        runlist_id: ring.runlist_id,
    })?;
    let mut i = 0usize;
    while i < kick_count {
        let fence = first_fence + i as u64;
        out.push(KickStep::SubmitNop { fence_id: fence })?;
        out.push(KickStep::GpuStepAndRetire { fence_id: fence })?;
        i += 1;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Rollback across the handoff
// ---------------------------------------------------------------------------

/// Where a handoff failure happened: inside the RM allocation sequence
/// (`BringupOp`, undone with `build_rollback_for_failed_step`) or after all
/// RM ops succeeded (`KickStep`, undone by retiring the ring and unmapping
/// the kick VAs in reverse).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandoffFaultPoint {
    BringupOp { step_index: usize },
    KickStep { step_index: usize },
}

/// Rollback for a failure at `at`: fills `rm_undo` with the RM free sequence
/// (always: every succeeded alloc op is undone, even for kick-phase faults)
/// and returns the number of kick VAs the caller must unmap in reverse
/// (GPFIFO ring, pushbuffer arena, semaphore page — the three mappings the
/// kick path establishes after bringup).
pub fn kick_rollback(
    plan: &ChannelBringupPlan,
    at: HandoffFaultPoint,
    rm_undo: &mut TeardownPlan,
) -> Result<usize, ChannelAllocError> {
    let failed_bringup_step = match at {
        HandoffFaultPoint::BringupOp { step_index } => step_index,
        // Kick-phase fault: every RM op succeeded, so roll back all of them.
        HandoffFaultPoint::KickStep { .. } => plan.op_count,
    };
    plan.build_rollback_for_failed_step(failed_bringup_step, rm_undo)?;
    match at {
        HandoffFaultPoint::BringupOp { .. } => Ok(0),
        HandoffFaultPoint::KickStep { .. } => Ok(KICK_UNMAP_COUNT),
    }
}

/// Kick-phase VA unmaps on rollback: ring + pushbuffer + semaphore.
pub const KICK_UNMAP_COUNT: usize = 3;
