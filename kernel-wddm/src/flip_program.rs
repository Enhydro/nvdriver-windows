//! C4 ProgramFlip seat (docs/C4_PROGRAMFLIP_SEAT.md). Deny-by-default:
//! the gate-6 consult is the first statement and, with opt-in
//! persistence unwired, always denies today. In the unreachable Allow
//! branch the seat pre-validates the full guard set, encodes the
//! registration-format flip stream, and hands both streams to the
//! `g5b_publish` executor (ring append + adjacent PUTs + bounded GETs +
//! both FINISHED records). Only a bounded publication that observed both
//! FINISHED records returns `SEAT_OK` and publishes `program_flip_ready`;
//! refusals map to a CP-3 refusal and uncertain/quiescence outcomes map
//! to a held verdict. No hardware is contacted under any default selector.

use crate::g5b_executor::Gate6Consult;
use crate::g5b_publish::{publish_interlocked_pair, G5bPublishIo, G5bPublishVerdict};
use crate::vblank_chain::VblankChainState;
use nv_win_core::gpu::display::evo_method_stream::{
    build_window_flip_stream, flip_stream_set_params_format, PresentBeginMode, WindowFlipStream,
};
use nv_win_core::gpu::display::present_model::{
    binding_identity_matches, program_flip_request, PresentFormat, ProgramFlipBinding,
};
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
/// from the registration's PresentFormat.
pub const fn flip_format_matches(emitted_code: u32, registration: PresentFormat) -> bool {
    emitted_code == flip_stream_format_code(registration)
}

/// Seat verdict codes (chain-seat discipline: 0 ok, non-zero refuse/hold).
/// `SEAT_HOLD` retains PendingAck (no ack, no refusal); the others are
/// CP-3 refusals consumed through the synchronous refusal batch.
pub const SEAT_OK: u64 = 0;
pub const SEAT_DENIED_BY_GATE: u64 = 1;
pub const SEAT_NOT_WIRED: u64 = 2;
pub const SEAT_PROGRAM_REFUSED: u64 = 3;
pub const SEAT_HOLD: u64 = 4;

/// Whether `verdict` retains the unacked head (PutUncertain /
/// HoldForQuiescence / InProgress) rather than permitting CP-3 refusal.
pub const fn is_hold_verdict(verdict: u64) -> bool {
    verdict == SEAT_HOLD
}

/// Change-only verdict evidence: one `KdProgFl` record site for every
/// non-OK seat verdict (deny, not-wired, encode refusal, hold).
fn log_program_verdict(token: u64, verdict: u64) {
    static PROGFL_LAST: core::sync::atomic::AtomicU64 =
        core::sync::atomic::AtomicU64::new(u64::MAX);
    crate::dxgk::record_if_changed(&PROGFL_LAST, b"KdProgFl", verdict, token, verdict, 0, 0);
}

/// Full pre-encode guard set + pure request/build validation (C4 §4):
/// F-A8 programmable head + head-bootstrap readiness + F-A4 residency,
/// nonzero address, F-A12 source/segment/format identity, token-sized release
/// value, `NonTearing` request, and emitted SET_PARAMS format equality.
fn encode_program_flip(
    state: &VblankChainState,
    token: u64,
    buffer: usize,
    address: u64,
    segment: u32,
    pitch_bytes: u32,
    format: PresentFormat,
    binding: &ProgramFlipBinding,
) -> Result<WindowFlipStream, u64> {
    let head_ready = crate::vblank_chain::flip_head_programmable(state, token)
        && crate::vblank_chain::readiness_may_program_head(state)
        && crate::vblank_chain::flip_buffer_resident(state, buffer);
    if !head_ready || address == 0 {
        return Err(SEAT_PROGRAM_REFUSED);
    }
    if binding_identity_matches(binding, segment, format).is_err() {
        return Err(SEAT_PROGRAM_REFUSED);
    }
    let release_value = u32::try_from(token).map_err(|_| SEAT_PROGRAM_REFUSED)?;
    let (request, expected_code) = program_flip_request(
        format,
        pitch_bytes,
        binding,
        PresentBeginMode::NonTearing,
        release_value,
    )
    .map_err(|_| SEAT_PROGRAM_REFUSED)?;
    let stream =
        build_window_flip_stream(&request, expected_code).map_err(|_| SEAT_PROGRAM_REFUSED)?;
    let emitted = flip_stream_set_params_format(&stream).ok_or(SEAT_PROGRAM_REFUSED)?;
    if !flip_format_matches(emitted, format) {
        return Err(SEAT_PROGRAM_REFUSED);
    }
    Ok(stream)
}

/// Map one executor publication verdict to the seat verdict code. Only
/// `PublishedFinished` maps to `SEAT_OK`; uncertainty/quiescence maps to
/// `SEAT_HOLD` (retain PendingAck); definite non-publication maps to the
/// CP-3 refusal code.
const fn map_publish_verdict(verdict: G5bPublishVerdict) -> u64 {
    match verdict {
        G5bPublishVerdict::Denied => SEAT_DENIED_BY_GATE,
        G5bPublishVerdict::Refused => SEAT_PROGRAM_REFUSED,
        G5bPublishVerdict::Held => SEAT_HOLD,
        G5bPublishVerdict::PublishedFinished => SEAT_OK,
    }
}

/// Unreachable Allow branch: guard + encode, then executor publication.
/// Missing binding is an encode-refusal; missing channel publisher is NotWired.
/// The program-flip readiness bit is published only after the executor
/// returns PublishedFinished (F-A9: push success, never encode alone).
fn program_allow_path<G: Gate6Consult>(
    gate: &G,
    state: &mut VblankChainState,
    token: u64,
    buffer: usize,
    address: u64,
    segment: u32,
    pitch_bytes: u32,
    format: PresentFormat,
    binding: Option<&ProgramFlipBinding>,
    publisher: Option<&mut dyn G5bPublishIo>,
) -> u64 {
    let Some(binding) = binding else {
        return SEAT_PROGRAM_REFUSED;
    };
    let stream = match encode_program_flip(
        state,
        token,
        buffer,
        address,
        segment,
        pitch_bytes,
        format,
        binding,
    ) {
        Ok(stream) => stream,
        Err(verdict) => return verdict,
    };
    let Some(publisher) = publisher else {
        return SEAT_NOT_WIRED;
    };
    let verdict = publish_interlocked_pair(
        gate,
        publisher,
        &stream.core,
        &stream.window,
        crate::vblank_chain::ack_count_epoch(state),
    );
    if verdict == G5bPublishVerdict::PublishedFinished {
        crate::vblank_chain::note_program_flip_ready(state, true);
    }
    map_publish_verdict(verdict)
}

/// C4 seat entry, called from the vblank publish/ack path.
///
/// IRQL: DISPATCH_LEVEL (DPC drain, caller holds `state_lock` for the
/// consult and the bounded publisher; pure predicate, no waits, no
/// allocation, no mapping, no RM/GSP calls).
///
/// Dominance: the consult is the first statement; every write-capable
/// step (encode, publisher push, readiness publish) stays textually below
/// it (pinned by tests/parity/test_flip_program_seat.py).
#[allow(clippy::too_many_arguments)]
pub fn on_program_flip<G: Gate6Consult>(
    gate: &G,
    state: &mut VblankChainState,
    token: u64,
    buffer: usize,
    address: u64,
    segment: u32,
    pitch_bytes: u32,
    format: PresentFormat,
    binding: Option<&ProgramFlipBinding>,
    publisher: Option<&mut dyn G5bPublishIo>,
) -> u64 {
    if gate.consult_gate6(Gate6Stage::FlipChain) != GateDecision::Allow {
        log_program_verdict(token, SEAT_DENIED_BY_GATE);
        return SEAT_DENIED_BY_GATE;
    }
    let verdict = program_allow_path(
        gate,
        state,
        token,
        buffer,
        address,
        segment,
        pitch_bytes,
        format,
        binding,
        publisher,
    );
    if verdict != SEAT_OK {
        log_program_verdict(token, verdict);
    }
    verdict
}

#[cfg(test)]
mod tests {
    use super::*;
    use nv_win_core::gpu::display::present_model::PresentFormat;

    #[test]
    fn flip_format_code_matches_modeset_mapping() {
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
        assert!(flip_format_matches(0xe6, PresentFormat::X8R8G8B8));
        assert!(flip_format_matches(0xcf, PresentFormat::B8G8R8A8));
        assert!(!flip_format_matches(0xe6, PresentFormat::B8G8R8A8));
        assert!(!flip_format_matches(0xcf, PresentFormat::X8R8G8B8));
    }
}
