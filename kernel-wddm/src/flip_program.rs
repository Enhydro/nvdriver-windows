//! C4 ProgramFlip seat (docs/C4_PROGRAMFLIP_SEAT.md). Deny-by-default:
//! the gate-6 consult is the first statement and, with opt-in
//! persistence unwired, always denies today — no EVO write, no
//! encode, and no readiness publish is reachable from this module
//! under any default selector. Method-sequence encode/push lands
//! only after G5-7's verdict on the design doc and its own
//! enabling approval; this skeleton proves the dominance shape.

use crate::dxgk::kmdod::present_gate::PresentGate;
use crate::vblank_chain::VblankChainState;
use nv_win_core::gpu::display::present_model::PresentFormat;
use nv_win_core::hw_gate::{Gate6Stage, GateDecision};

/// Seat verdict codes (chain-seat discipline: 0 ok, deny/not-wired
/// non-zero; the drain caller records via existing counters only).
pub const SEAT_OK: u64 = 0;
pub const SEAT_DENIED_BY_GATE: u64 = 1;
pub const SEAT_NOT_WIRED: u64 = 2;

/// C4 seat entry, called from the vblank drain's ProgramFlip arm.
///
/// IRQL: DISPATCH_LEVEL (DPC drain, caller holds `state_lock` for
/// the consult; pure predicate, no waits, no allocation).
///
/// Dominance: the consult is the first statement; every future
/// write-capable step (encode, push, readiness publish) must stay
/// textually below it (pinned by tests/parity/test_flip_program_seat.py).
pub fn on_program_flip(
    gate: &PresentGate,
    _state: &mut VblankChainState,
    _token: u64,
    _buffer: usize,
    _address: u64,
    _segment: u32,
    _pitch_bytes: u32,
    _format: PresentFormat,
) -> u64 {
    if gate.consult_gate6(Gate6Stage::FlipChain) != GateDecision::Allow {
        return SEAT_DENIED_BY_GATE;
    }
    // Unreachable today: consult_gate6 hardwires opt_in_present=false.
    // The enabling landing must, in this branch only: validate a
    // NonTearing begin mode, encode via the pure stream builder,
    // push through the executor seat, and only then publish
    // readiness via the vblank_chain setter with `true`.
    SEAT_NOT_WIRED
}
