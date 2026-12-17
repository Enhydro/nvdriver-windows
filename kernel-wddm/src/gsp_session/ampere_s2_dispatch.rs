//! S2 registration dispatch caller shape + dxgkrnl handle binding
//! (FLIP-2 plumbing; plan s10.1/s10.2, roadmap s11.7 Item 2).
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
//! deny-stubbed and the default consult denies.

use super::ampere::S2RegisterRequest;
use super::GspRuntimeSession;
use crate::dxgk::PresentGate;
use crate::vblank_chain::VblankChainState;
use nv_win_core::gpu::display::scanout_register_model::{
    bind_dxgkrnl_handle, RegisterError, S2StepIo,
};

/// Validation half of the dispatch pair: consult `StaticScanout`
/// before any executor step. Returns true only on `Allow`.
fn ampere_s2_dispatch_allowed(gate: &PresentGate) -> bool {
    gate.consult_gate6(nv_win_core::hw_gate::Gate6Stage::StaticScanout)
        == nv_win_core::hw_gate::GateDecision::Allow
}

/// Run half of the dispatch pair: invoke the landed session S2
/// executor after validation (it re-checks the consult first).
fn ampere_s2_dispatch_run(
    session: &mut GspRuntimeSession,
    gate: &PresentGate,
    state: &mut VblankChainState,
    cap: &mut dyn S2StepIo,
    request: &S2RegisterRequest,
) -> u64 {
    session.ampere_s2_register_scanout(gate, state, cap, request)
}

/// Future dxgk-side S2 dispatch caller (FLIP-2 plumbing only):
/// explicit parameters per plan s10.1, consult-first, seat codes
/// 0 ok / 2 deny-or-reject. Has ZERO DDI callers today — the
/// `dxgk.rs` caller belongs to FLIP-3/enabling. No hardware writes
/// become reachable: steps 1–3 stay deny-stubbed and the
/// `StaticScanout` consult denies under every default selector.
#[allow(dead_code)]
pub fn ampere_s2_dispatch(
    session: &mut GspRuntimeSession,
    gate: &PresentGate,
    state: &mut VblankChainState,
    cap: &mut dyn S2StepIo,
    request: &S2RegisterRequest,
) -> u64 {
    if !ampere_s2_dispatch_allowed(gate) {
        return 2;
    }
    ampere_s2_dispatch_run(session, gate, state, cap, request)
}

/// Binds the dxgkrnl allocation handle to a step-1 planner slot's
/// registration identity (FLIP-2 plumbing seam; the runtime source
/// of the handle at the future caller site is OPEN — FLIP-3+).
/// Zero is the unbound sentinel and duplicate binds refuse through
/// the core predicate (never overwriting a bound slot).
#[allow(dead_code)]
pub(crate) fn ampere_s2_bind_dxgkrnl_handle(
    session: &mut GspRuntimeSession,
    slot: usize,
    handle: u64,
) -> Result<(), RegisterError> {
    let Some(state) = session.s2_slots.get_mut(slot).and_then(|s| s.as_mut()) else {
        return Err(RegisterError::BadSlot);
    };
    bind_dxgkrnl_handle(&mut state.dxgkrnl_handle, handle)
}

/// Reads the slot's bound dxgkrnl allocation handle (0 = unbound).
#[allow(dead_code)]
pub(crate) fn ampere_s2_dxgkrnl_handle(session: &GspRuntimeSession, slot: usize) -> u64 {
    session
        .s2_slots
        .get(slot)
        .and_then(|s| s.as_ref())
        .map(|s| s.dxgkrnl_handle)
        .unwrap_or(0)
}
