//! C4 ProgramFlip seat (docs/C4_PROGRAMFLIP_SEAT.md). Deny-by-default:
//! the gate-6 consult is the first statement and, with opt-in
//! persistence unwired, always denies today — no EVO write, no
//! encode, and no readiness publish is reachable from this module
//! under any default selector. Method-sequence encode/push lands
//! only after G5-7's verdict on the design doc and its own
//! enabling approval; this skeleton proves the dominance shape.

use crate::dxgk::kmdod::present_gate::PresentGate;
use crate::vblank_chain::VblankChainState;
use nv_win_core::gpu::display::present_model::{PresentFormat, ProgramFlipBinding};
use nv_win_core::hw_gate::{Gate6Stage, GateDecision};

/// `SET_PARAMS_FORMAT_*` code a flip stream must program for a
/// registered format. Delegates to the single-source mapping
/// (`present_model::nv_params_format`, also used by the modeset
/// IsoProgram path) so flip and modeset can never diverge: the
/// window format latched at modeset is rewritten identically on
/// every flip (G5-7/Hardening format-conflict resolution;
/// B8G8R8A8 registration -> 0xCF A8R8G8B8 display-fetch code).
pub const fn flip_stream_format_code(format: PresentFormat) -> u32 {
    nv_win_core::gpu::display::present_model::nv_params_format(format)
}

/// Fail-closed format validation (G5-5 condition): an emitted
/// flip stream's SET_PARAMS word must equal the code derived
/// from the registration's PresentFormat. While the pure builder
/// still hardcodes the X8 code, B8 registrations mismatch here
/// and the future encode path must reject — never flip a B8
/// surface as X8.
pub const fn flip_format_matches(emitted_code: u32, registration: PresentFormat) -> bool {
    emitted_code == flip_stream_format_code(registration)
}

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
    state: &mut VblankChainState,
    token: u64,
    buffer: usize,
    address: u64,
    segment: u32,
    pitch_bytes: u32,
    format: PresentFormat,
    binding: Option<&ProgramFlipBinding>,
) -> u64 {
    if gate.consult_gate6(Gate6Stage::FlipChain) != GateDecision::Allow {
        // Deny evidence (change-only by verdict: first deny logs,
        // repeats suppressed). Field c carries the seat verdict so
        // the record distinguishes deny from not-wired (R8).
        static PROGFL_LAST: core::sync::atomic::AtomicU64 =
            core::sync::atomic::AtomicU64::new(u64::MAX);
        crate::dxgk::record_if_changed(
            &PROGFL_LAST,
            b"KdProgFl",
            SEAT_DENIED_BY_GATE,
            token,
            SEAT_DENIED_BY_GATE,
            0,
            0,
        );
        return SEAT_DENIED_BY_GATE;
    }
    // Unreachable today: consult_gate6 hardwires opt_in_present=false.
    // Allow-branch wiring (prep stack): with a binding record the
    // pure request is built + validated and the stream encoded
    // (pure builder call); the verdict stays SEAT_NOT_WIRED until
    // the executor push + ack landing — no push, no ack, no
    // readiness publish happens here (KMD-lead condition 2:
    // return semantics byte-identical until enabling).
    if let Some(b) = binding {
        let _ = address;
        // Enabling guards (all must pass before any encode; verdict
        // unchanged -- prep only): F-A8 full head/readiness predicate,
        // F-A4 buffer residency, F-A12 registration identity.
        let head_ready = crate::vblank_chain::flip_head_programmable(state, token)
            && crate::vblank_chain::readiness_ready_to_program(state)
            && crate::vblank_chain::flip_buffer_resident(state, buffer);
        let identity_ok = nv_win_core::gpu::display::present_model::binding_identity_matches(
            b, segment, format,
        )
        .is_ok();
        if head_ready && identity_ok {
            let release_value = u32::try_from(token).unwrap_or(u32::MAX);
            if let Ok((req, _code)) =
                nv_win_core::gpu::display::present_model::program_flip_request(
                    format,
                    pitch_bytes,
                    b,
                    nv_win_core::gpu::display::evo_method_stream::PresentBeginMode::NonTearing,
                    release_value,
                )
            {
                if let Ok(stream) =
                    nv_win_core::gpu::display::evo_method_stream::build_window_flip_stream(&req)
                {
                    // (e) Validate the emitted SET_PARAMS word before
                    // any future push (fail-closed while the builder
                    // hardcodes the X8 code; result discarded in prep).
                    if let Some(emitted) =
                        nv_win_core::gpu::display::evo_method_stream::flip_stream_set_params_format(
                            &stream,
                        )
                    {
                        let _ = flip_format_matches(emitted, format);
                    }
                }
            }
        }
    }
    static PROGFL_LAST: core::sync::atomic::AtomicU64 =
        core::sync::atomic::AtomicU64::new(u64::MAX);
    crate::dxgk::record_if_changed(
        &PROGFL_LAST,
        b"KdProgFl",
        SEAT_NOT_WIRED,
        token,
        SEAT_NOT_WIRED,
        0,
        0,
    );
    SEAT_NOT_WIRED
}

#[cfg(test)]
mod tests {
    use super::*;
    use nv_win_core::gpu::display::present_model::PresentFormat;

    #[test]
    fn flip_format_code_matches_modeset_mapping() {
        // Registration format -> flip SET_PARAMS code must equal the
        // modeset IsoProgram mapping for every variant (single
        // source by delegation; B8G8R8A8 pin = 0xCF display-fetch).
        for f in [
            PresentFormat::B8G8R8A8,
            PresentFormat::A8R8G8B8,
            PresentFormat::X8R8G8B8,
            PresentFormat::R8G8B8A8,
            PresentFormat::A2R10G10B10,
            PresentFormat::Fp16,
        ] {
            assert_eq!(
                flip_stream_format_code(f),
                nv_win_core::gpu::display::present_model::nv_params_format(f),
                "{f:?}"
            );
        }
        assert_eq!(flip_stream_format_code(PresentFormat::B8G8R8A8), 0xcf);
        assert_eq!(flip_stream_format_code(PresentFormat::X8R8G8B8), 0xe6);
        // Fail-closed validation: builder's current hardcoded 0xE6
        // must NOT validate against a B8G8R8A8 registration.
        assert!(flip_format_matches(0xe6, PresentFormat::X8R8G8B8));
        assert!(flip_format_matches(0xcf, PresentFormat::B8G8R8A8));
        assert!(!flip_format_matches(0xe6, PresentFormat::B8G8R8A8));
        assert!(!flip_format_matches(0xcf, PresentFormat::X8R8G8B8));
    }
}
