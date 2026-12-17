//! S2 registration dispatch caller shape + DXGK allocation handle
//! binding (FLIP-2 plumbing; plan s10.1/s10.2, roadmap s11.7 Item 2).
//!
//! Free functions over explicit parameters only — no session
//! ctx back-pointer (plan s10.1): the future dxgk-side dispatch
//! seat passes `&mut GspRuntimeSession`, the present gate, the
//! flip-chain state, the step capability, and the request.
//!
//! Zero callers in DDI code today (FLIP-3 owns the `dxgk.rs`
//! caller and any enabling). The dispatch consults
//! `StaticScanout` before anything else and returns the existing
//! seat codes (0 ok / 2 deny-or-reject); steps 1–3 remain
//! deny-stubbed and the default consult denies. The session S2
//! arena is allocated lazily only after the consult allows.

use super::ampere::S2RegisterRequest;
use super::GspRuntimeSession;
use crate::dxgk::PresentGate;
use crate::sync::SpinLock;
use crate::vblank_chain::VblankChainState;
use nv_win_core::gpu::display::evo_ctxdma_model::{verify_gate5_handle_map, Gate5HandleMap};
use nv_win_core::gpu::display::scanout_register_model::{
    bind_dxgk_handle, RegisterError, S2StepIo, ValidatedAllocHandle,
};

/// Validation half of the dispatch pair: consult `StaticScanout`
/// before any executor step. Returns true only on `Allow`.
fn ampere_s2_dispatch_allowed(gate: &PresentGate) -> bool {
    gate.consult_gate6(nv_win_core::hw_gate::Gate6Stage::StaticScanout)
        == nv_win_core::hw_gate::GateDecision::Allow
}

/// Lazy session S2 arena allocation, run only after the
/// `StaticScanout` consult allowed: dispatch is unreachable today,
/// so session setup never pays an eager 64 KiB coherent DMA
/// allocation. Failure leaves `None` (step 2 refuses fail-closed);
/// `release_dma` frees any lazy allocation symmetrically.
fn ampere_s2_ensure_arena(session: &mut GspRuntimeSession) -> bool {
    if session.s2_arena_dma.is_some() {
        return true;
    }
    session.s2_arena_dma = super::alloc_s2_arena();
    session.s2_arena_dma.is_some()
}

/// Run half of the dispatch pair: ensure the lazy arena then invoke
/// the landed session S2 executor after validation (the executor
/// re-checks the consult first).
fn ampere_s2_dispatch_run(
    session: &mut GspRuntimeSession,
    gate: &PresentGate,
    state: &mut VblankChainState,
    lock: &SpinLock,
    cap: &mut dyn S2StepIo,
    request: &S2RegisterRequest,
) -> u64 {
    if !ampere_s2_ensure_arena(session) {
        return 2;
    }
    session.ampere_s2_register_scanout(gate, state, lock, cap, request)
}

/// Future dxgk-side S2 dispatch caller (FLIP-2 plumbing only):
/// explicit parameters per plan s10.1, consult-first, seat codes
/// 0 ok / 2 deny-or-reject. Has ZERO DDI callers today — the
/// `dxgk.rs` caller belongs to FLIP-3/enabling. No hardware writes
/// become reachable: steps 1–3 stay deny-stubbed, the `StaticScanout`
/// consult denies under every default selector (no lazy arena is
/// allocated on deny), and no raw handle can be bound.
#[allow(dead_code)]
pub fn ampere_s2_dispatch(
    session: &mut GspRuntimeSession,
    gate: &PresentGate,
    state: &mut VblankChainState,
    lock: &SpinLock,
    cap: &mut dyn S2StepIo,
    request: &S2RegisterRequest,
) -> u64 {
    if !ampere_s2_dispatch_allowed(gate) {
        return 2;
    }
    ampere_s2_dispatch_run(session, gate, state, lock, cap, request)
}

/// Stores the executor-sourced notifier coordinates for a step-1 slot
/// from a verified G5 handle map (`core_sync` + `core_record`). The
/// record PA is later resolved from these fields only, never from a
/// caller-echo request field. Zero live callers today (the handle-map
/// producer is the G5-1/G5-2 seam); an unverified map or missing slot
/// refuses fail-closed.
#[allow(dead_code)]
pub(crate) fn ampere_s2_bind_notifier_coords(
    session: &mut GspRuntimeSession,
    slot: usize,
    handle_map: &Gate5HandleMap,
) -> Result<(), RegisterError> {
    verify_gate5_handle_map(handle_map).map_err(|_| RegisterError::CapabilityRefused)?;
    let Some(state) = session.s2_slots.get_mut(slot).and_then(|s| s.as_mut()) else {
        return Err(RegisterError::BadSlot);
    };
    state.core_sync = Some(handle_map.core_sync);
    state.core_record = Some(handle_map.core_record);
    Ok(())
}

/// Binds a validated DXGK allocation handle to a step-1 planner
/// slot's registration identity (FLIP-2 plumbing seam; the runtime
/// source of the validated handle at the future caller site is
/// OPEN — FLIP-B3 intended caller, see core
/// `ValidatedAllocHandle::validate_caller_handle`, whose kernel
/// adapter is the FLIP-B3 DXGKCB_GETHANDLEDATA resolver in
/// `dxgk.rs`; zero live callers today). A raw `u64` cannot be bound;
/// duplicate binds refuse through the core predicate (never
/// overwriting a bound slot).
#[allow(dead_code)]
pub(crate) fn ampere_s2_bind_dxgk_handle(
    session: &mut GspRuntimeSession,
    slot: usize,
    handle: ValidatedAllocHandle,
) -> Result<(), RegisterError> {
    let Some(state) = session.s2_slots.get_mut(slot).and_then(|s| s.as_mut()) else {
        return Err(RegisterError::BadSlot);
    };
    bind_dxgk_handle(&mut state.dxgk_handle, handle)
}

/// Reads the slot's bound validated DXGK allocation handle (`None`
/// = unbound; step 5 then denies `UnboundDxgkHandle`).
#[allow(dead_code)]
pub(crate) fn ampere_s2_dxgk_handle(
    session: &GspRuntimeSession,
    slot: usize,
) -> Option<ValidatedAllocHandle> {
    session
        .s2_slots
        .get(slot)
        .and_then(|s| s.as_ref())
        .and_then(|s| s.dxgk_handle)
}
