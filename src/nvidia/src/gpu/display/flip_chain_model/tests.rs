//! Tests for `flip_chain_model` (`[A]` vectors, no VM/H).
use super::*;
use crate::gpu::display::present_model::program_iso_params;

const VA0: u64 = 0x1000_2000;
const VA1: u64 = 0x1008_2000;
const VA2: u64 = 0x1010_2000;
const PITCH: u32 = 7680;

fn timing() -> FlipTiming {
    FlipTiming {
        active_width: 1920,
        active_height: 1080,
        htotal: 2200,
        vtotal: 1125,
        vactive: 1080,
        pixel_clock_khz: 148_500,
    }
}

fn backing(id: u64, va: u64) -> ScanoutBacking {
    ScanoutBacking {
        alloc_id: id,
        gpu_va: va,
        pa: 0x10_0000 + id * 0x0100_0000,
        size_bytes: PITCH as u64 * 1080,
        pitch_bytes: PITCH,
        format: PresentFormat::X8R8G8B8,
    }
}

fn chain3() -> FlipChain {
    let mut c = FlipChain::new(0, 3, timing()).unwrap();
    for (i, va) in [VA0, VA1, VA2].iter().enumerate() {
        c.register_buffer(i, backing(i as u64 + 1, *va)).unwrap();
        c.note_buffer_resident(i, true).unwrap();
    }
    c
}

fn submit(c: &mut FlipChain, buffer: usize, va: u64, sync: SyncMode) -> u64 {
    let result = c
        .submit_with_head(FlipSubmit {
            buffer,
            address: va,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync,
        })
        .unwrap();
    if result.became_head {
        c.note_program_accepted(result.token).unwrap();
    }
    result.token
}

fn ack_programmed(c: &mut FlipChain, batch: &FlipChainBatch) {
    let mut i = 0;
    while i < batch.len {
        if let Some(FlipChainOutcome::ProgramFlip { token, .. }) = batch.get(i) {
            c.note_program_accepted(token).unwrap();
        }
        i += 1;
    }
}

fn hw(ts: u64, boundary: bool) -> HardwareVblank {
    hw_at(ts, boundary, VA0)
}

fn hw_at(ts: u64, boundary: bool, proven_address: u64) -> HardwareVblank {
    HardwareVblank {
        ts_ns: ts,
        vsync_boundary: boundary,
        proven_address,
    }
}

fn completions(batch: &FlipChainBatch) -> [(u64, CompletionKind); 8] {
    let mut out = [(0u64, CompletionKind::Cancelled); 8];
    let mut n = 0;
    let mut i = 0;
    while i < batch.len {
        if let Some(FlipChainOutcome::Complete(done)) = batch.get(i) {
            if n < 8 {
                out[n] = (done.token, done.kind);
                n += 1;
            }
        }
        i += 1;
    }
    out
}

fn program_flips(batch: &FlipChainBatch) -> [u64; 8] {
    let mut out = [0u64; 8];
    let mut n = 0;
    let mut i = 0;
    while i < batch.len {
        if let Some(FlipChainOutcome::ProgramFlip { token, .. }) = batch.get(i) {
            if n < 8 {
                out[n] = token;
                n += 1;
            }
        }
        i += 1;
    }
    out
}

fn notify_count(batch: &FlipChainBatch) -> usize {
    let mut n = 0;
    let mut i = 0;
    while i < batch.len {
        if let Some(FlipChainOutcome::NotifyVsync { .. }) = batch.get(i) {
            n += 1;
        }
        i += 1;
    }
    n
}

fn submit_raw(c: &mut FlipChain, buffer: usize, va: u64, sync: SyncMode) -> u64 {
    c.submit_with_head(FlipSubmit {
        buffer,
        address: va,
        segment: 1,
        pitch_bytes: PITCH,
        format: PresentFormat::X8R8G8B8,
        sync,
    })
    .unwrap()
    .token
}

#[test]
fn accessors_report_configuration() {
    // [V] Plain accessors: head/buffer count, slot view, timing validity.
    let c = chain3();
    assert_eq!(c.head(), 0);
    assert_eq!(c.num_buffers(), 3);
    let slot0 = c.slot(0).unwrap();
    assert_eq!(slot0.backing.map(|b| b.gpu_va), Some(VA0));
    assert!(slot0.resident);
    assert!(!slot0.on_screen);
    assert_eq!(c.slot(3), None);
    assert!(timing().valid());
    assert!(!FlipTiming {
        pixel_clock_khz: 0,
        ..timing()
    }
    .valid());
}

#[test]
fn vsync_locked_flips_complete_in_order_at_boundaries() {
    // [V] Two vsync-locked flips: no completion at a non-boundary
    // event, one latch per boundary, FIFO order, fence follows.
    let mut c = chain3();
    let t1 = submit(&mut c, 0, VA0, SyncMode::VsyncLocked);
    let t2 = submit(&mut c, 1, VA1, SyncMode::VsyncLocked);
    assert_eq!((t1, t2), (1, 2));

    let b = c.on_hardware_vblank(hw(100, false)).unwrap();
    assert_eq!(completions(&b)[0].0, 0, "no completion off-boundary");
    assert_eq!(c.last_emitted_token(), 0);

    let b = c.on_hardware_vblank(hw(200, true)).unwrap();
    assert_eq!(completions(&b)[0], (1, CompletionKind::Flipped));
    assert_eq!(c.last_emitted_token(), 1);
    assert_eq!(c.programmed_buffer(), Some(0));
    assert_eq!(c.programmed_address(), VA0);
    ack_programmed(&mut c, &b);

    let b = c.on_hardware_vblank(hw_at(300, true, VA1)).unwrap();
    assert_eq!(completions(&b)[0], (2, CompletionKind::Flipped));
    assert_eq!(c.last_emitted_token(), 2);
    assert_eq!(c.programmed_buffer(), Some(1));
    assert_eq!(c.counters().flipped, 2);
    assert_eq!(c.counters().hw_events, 3);
    assert_eq!(c.counters().hw_events, 3);
}

#[test]
fn immediate_submit_denied_until_advertised() {
    // [V] M7: Immediate flips are modeled but denied — submit fails
    // closed and stages nothing (gate 6 is VsyncLocked only).
    let mut c = chain3();
    assert_eq!(
        c.submit(FlipSubmit {
            buffer: 0,
            address: VA0,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::Immediate,
        }),
        Err(FlipChainError::ImmediateNotAdvertised)
    );
    assert_eq!(c.pending_len(), 0);
    assert_eq!(c.next_token_id(), 1, "denied submit allocates nothing");
}

#[test]
fn no_completion_without_hardware_event() {
    // [V] The R1 property: submits + cancels stage outcomes but emit
    // nothing; fence and counters stay frozen until a hardware event.
    let mut c = chain3();
    let t1 = submit(&mut c, 0, VA0, SyncMode::VsyncLocked);
    let t2 = submit(&mut c, 1, VA1, SyncMode::VsyncLocked);
    c.cancel(t2).unwrap();
    assert_eq!(c.last_emitted_token(), 0);
    assert_eq!(c.counters().flipped, 0);
    assert_eq!(c.counters().cancelled, 0);
    assert_eq!(c.token_state(t1), Some(FlipChainTokenState::Queued));
    assert_eq!(
        c.token_state(t2),
        Some(FlipChainTokenState::CancelledPending)
    );

    // One boundary event: latch t1, then drain t2's cancellation.
    let b = c.on_hardware_vblank(hw(1000, true)).unwrap();
    let done = completions(&b);
    assert_eq!(done[0], (1, CompletionKind::Flipped));
    assert_eq!(done[1], (2, CompletionKind::Cancelled));
    assert_eq!(c.last_emitted_token(), 2);
    assert_eq!(c.token_state(t1), None);
}

#[test]
fn cancel_supersede_head_of_line_order() {
    // [V] A terminal-pending token behind a queued head waits its turn:
    // completions are strictly token-ordered.
    let mut c = chain3();
    let t1 = submit(&mut c, 0, VA0, SyncMode::VsyncLocked);
    let t2 = submit(&mut c, 1, VA1, SyncMode::VsyncLocked);
    c.supersede(t2).unwrap();
    // Non-boundary event cannot latch t1, so nothing emits at all.
    let b = c.on_hardware_vblank(hw(10, false)).unwrap();
    assert_eq!(completions(&b)[0].0, 0);
    let b = c.on_hardware_vblank(hw(20, true)).unwrap();
    let done = completions(&b);
    assert_eq!(done[0], (t1, CompletionKind::Flipped));
    assert_eq!(done[1], (t2, CompletionKind::Superseded));
    assert_eq!(c.counters().superseded, 1);
}

#[test]
fn equal_ts_is_a_counted_duplicate_not_a_second_latch() {
    // A3: the second event at the same timestamp is a duplicate of the vblank
    // already consumed. It is shed as an empty batch: no latch, no state
    // change, and the shed is counted.
    let mut c = chain3();
    let t1 = submit(&mut c, 0, VA0, SyncMode::VsyncLocked);
    let t2 = submit(&mut c, 1, VA1, SyncMode::VsyncLocked);
    let b1 = c.on_hardware_vblank(hw_at(100, true, VA0)).unwrap();
    assert_eq!(completions(&b1)[0].0, t1);
    let b2 = c.on_hardware_vblank(hw_at(100, true, VA1)).unwrap();
    assert_eq!(b2.len, 0);
    assert_eq!(c.token_state(t2), Some(FlipChainTokenState::Queued));
    assert_eq!(c.counters().duplicate_events, 1);
    assert_eq!(c.counters().flipped, 1);
}

#[test]
fn zero_ts_is_invalid_evidence_without_state_change() {
    // A9: timestamp 0 is the unset sentinel; refused before any state moves.
    let mut c = chain3();
    let t1 = submit(&mut c, 0, VA0, SyncMode::VsyncLocked);
    assert_eq!(
        c.on_hardware_vblank(hw_at(0, true, VA0)),
        Err(FlipChainError::InvalidTimestamp)
    );
    assert_eq!(c.token_state(t1), Some(FlipChainTokenState::Queued));
    assert_eq!(c.counters().invalid_events, 1);
}

#[test]
fn non_boundary_event_never_latches_a_queued_head() {
    // N3: a retrace that is not a vblank boundary cannot latch the head, so a
    // constant boundary flag can never mask a missed one.
    let mut c = chain3();
    let t1 = submit(&mut c, 0, VA0, SyncMode::VsyncLocked);
    let b = c.on_hardware_vblank(hw_at(100, false, VA0)).unwrap();
    assert_eq!(b.len, 1, "only the NotifyVsync outcome, no completion");
    assert_eq!(c.token_state(t1), Some(FlipChainTokenState::Queued));
}

#[test]
fn head_queued_tracks_the_head_token_for_the_proof_address() {
    // A2 fallback rule: the proof address is the queued head's only while a
    // flip waits. An empty chain has no queued head.
    let mut c = chain3();
    assert!(!c.head_queued());
    let _t1 = submit(&mut c, 0, VA0, SyncMode::VsyncLocked);
    assert!(c.head_queued());
    assert_eq!(c.next_latch_address(), VA0);
}

#[test]
fn fake_events_rejected_without_state_change() {
    // [V] An event whose proven_address does not match the queued head
    // flip is not an accepted proven event for this chain: rejected
    // with no state change. Backwards timestamps likewise.
    let mut c = chain3();
    submit(&mut c, 0, VA0, SyncMode::VsyncLocked);
    for addr in [VA1, VA2, 0] {
        assert_eq!(
            c.on_hardware_vblank(hw_at(100, true, addr)),
            Err(FlipChainError::NotHardwareVblank)
        );
    }
    assert_eq!(c.counters().invalid_events, 3);
    assert_eq!(c.counters().hw_events, 0);
    assert_eq!(c.last_emitted_token(), 0);
    assert_eq!(c.pending_len(), 1);

    c.on_hardware_vblank(hw(500, true)).unwrap();
    assert_eq!(
        c.on_hardware_vblank(hw(499, true)),
        Err(FlipChainError::NonMonotonicTimestamp)
    );
    assert_eq!(c.counters().hw_events, 1);
    assert_eq!(c.last_emitted_token(), 1);
}

#[test]
fn buffer_reuse_rules() {
    // [V] In-flight and on-screen buffers refuse submits; the previous
    // on-screen buffer frees when the next flip latches.
    let mut c = chain3();
    submit(&mut c, 0, VA0, SyncMode::VsyncLocked);
    assert_eq!(
        c.submit(FlipSubmit {
            buffer: 0,
            address: VA0,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::VsyncLocked,
        }),
        Err(FlipChainError::BufferInUse)
    );
    c.on_hardware_vblank(hw(10, true)).unwrap();
    assert_eq!(
        c.submit(FlipSubmit {
            buffer: 0,
            address: VA0,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::VsyncLocked,
        }),
        Err(FlipChainError::BufferOnScreen)
    );
    submit(&mut c, 1, VA1, SyncMode::VsyncLocked);
    c.on_hardware_vblank(hw_at(20, true, VA1)).unwrap();
    // Buffer 0 is free again now.
    submit(&mut c, 0, VA0, SyncMode::VsyncLocked);
    assert_eq!(c.pending_len(), 1);
}

#[test]
fn submit_validation_failures() {
    // [V] Registration, residency, address, and pitch gates.
    let mut c = FlipChain::new(0, 2, timing()).unwrap();
    assert_eq!(
        c.submit(FlipSubmit {
            buffer: 0,
            address: VA0,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::VsyncLocked,
        }),
        Err(FlipChainError::BufferNotRegistered)
    );
    c.register_buffer(0, backing(1, VA0)).unwrap();
    assert_eq!(
        c.submit(FlipSubmit {
            buffer: 0,
            address: VA0,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::VsyncLocked,
        }),
        Err(FlipChainError::NotResident)
    );
    c.note_buffer_resident(0, true).unwrap();
    assert_eq!(
        c.submit(FlipSubmit {
            buffer: 0,
            address: VA1,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::VsyncLocked,
        }),
        Err(FlipChainError::AddressMismatch)
    );
    assert_eq!(
        c.submit(FlipSubmit {
            buffer: 0,
            address: VA0,
            segment: 1,
            pitch_bytes: 4096,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::VsyncLocked,
        }),
        Err(FlipChainError::BadPitch)
    );
    assert_eq!(
        FlipChain::new(0, 1, timing()).map(|_| ()),
        Err(FlipChainError::BadBufferCount)
    );
    assert_eq!(
        FlipChain::new(0, 5, timing()).map(|_| ()),
        Err(FlipChainError::BadBufferCount)
    );
}

#[test]
fn mode_change_flush_supersedes_and_gates() {
    // [V] Flush completes deterministically NOW (A7): queued flips
    // retire as Superseded stamped ts_ns, head blanks, submits
    // refused until confirm; a later hardware event emits nothing.
    let mut c = chain3();
    submit(&mut c, 0, VA0, SyncMode::VsyncLocked);
    submit(&mut c, 1, VA1, SyncMode::VsyncLocked);
    // A9: ts_ns == 0 is invalid evidence at every layer.
    assert_eq!(
        c.flush_for_mode_change(timing(), 0).map(|_| ()),
        Err(FlipChainError::InvalidTimestamp)
    );
    let flushed = c
        .flush_for_mode_change(
            FlipTiming {
                active_width: 1280,
                active_height: 720,
                htotal: 1650,
                vtotal: 750,
                vactive: 720,
                pixel_clock_khz: 74_250,
            },
            100,
        )
        .unwrap();
    assert_eq!(completions(&flushed)[0], (1, CompletionKind::Superseded));
    assert_eq!(completions(&flushed)[1], (2, CompletionKind::Superseded));
    assert_eq!(c.pending_len(), 0);
    assert!(c.mode_change_pending());
    assert_eq!(c.programmed_buffer(), None);
    assert_eq!(
        c.submit(FlipSubmit {
            buffer: 2,
            address: VA2,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::Immediate,
        }),
        Err(FlipChainError::ModeChangePending)
    );
    let b = c.on_hardware_vblank(hw(101, true)).unwrap();
    assert_eq!(completions(&b)[0].0, 0, "flush already retired both tokens");
    c.confirm_mode_change().unwrap();
    assert!(!c.mode_change_pending());
}

#[test]
fn into_batch_variants_match_wrappers() {
    // [V] Caller-storage variants (PE frame fix) emit the same outcomes
    // as the by-value wrappers into a reused scratch batch.
    let mut c = chain3();
    submit(&mut c, 0, VA0, SyncMode::VsyncLocked);
    submit(&mut c, 1, VA1, SyncMode::VsyncLocked);
    let mut scratch = FlipChainBatch::empty();
    c.on_hardware_vblank_into(hw_at(100, true, VA0), &mut scratch)
        .unwrap();
    assert_eq!(completions(&scratch)[0], (1, CompletionKind::Flipped));
    ack_programmed(&mut c, &scratch);
    c.drain_into(5000, DrainReason::TdrReset, &mut scratch)
        .unwrap();
    assert_eq!(completions(&scratch)[0], (2, CompletionKind::FailedHonest));
    assert_eq!(c.pending_len(), 0);

    // flush_into matches the by-value wrapper (PE *_into pattern).
    let mut c2 = chain3();
    submit(&mut c2, 0, VA0, SyncMode::VsyncLocked);
    c2.flush_for_mode_change_into(timing(), 600, &mut scratch)
        .unwrap();
    assert_eq!(completions(&scratch)[0], (1, CompletionKind::Superseded));
    assert_eq!(c2.pending_len(), 0);
    let mut c3 = chain3();
    submit(&mut c3, 0, VA0, SyncMode::VsyncLocked);
    let wrapped = c3.flush_for_mode_change(timing(), 600).unwrap();
    assert_eq!(completions(&wrapped)[0], (1, CompletionKind::Superseded));
}

#[test]
fn tdr_drain_exactly_once_and_restart() {
    // [V] TDR drain completes every staged token exactly once
    // (queued -> FailedHonest, cancelled -> Cancelled; never flips),
    // fence reaches the last token, a
    // second drain is empty, restart reopens submits with continuing
    // token ids.
    let mut c = chain3();
    submit(&mut c, 0, VA0, SyncMode::VsyncLocked);
    let t2 = submit(&mut c, 1, VA1, SyncMode::VsyncLocked);
    c.cancel(t2).unwrap();
    let b = c.drain(5000, DrainReason::TdrReset).unwrap();
    let done = completions(&b);
    assert_eq!(done[0], (1, CompletionKind::FailedHonest));
    assert_eq!(done[1], (2, CompletionKind::Cancelled));
    assert_eq!(c.last_emitted_token(), 2);
    assert_eq!(c.pending_len(), 0);
    let b = c.drain(6000, DrainReason::TdrReset).unwrap();
    assert_eq!(b.len, 0);
    assert_eq!(
        c.submit(FlipSubmit {
            buffer: 0,
            address: VA0,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::Immediate,
        }),
        Err(FlipChainError::Stopped)
    );
    c.restart_after_tdr().unwrap();
    let t3 = submit(&mut c, 0, VA0, SyncMode::VsyncLocked);
    assert_eq!(t3, 3, "token ids continue across restart");
    let b = c.on_hardware_vblank(hw(7000, true)).unwrap();
    assert_eq!(completions(&b)[0], (3, CompletionKind::Flipped));
}

#[test]
fn stop_drain_is_terminal() {
    // [V] Stop drain: same exactly-once honest close, then terminal —
    // no restart, no hardware acceptance.
    let mut c = chain3();
    submit(&mut c, 0, VA0, SyncMode::VsyncLocked);
    let b = c.drain(42, DrainReason::Stop).unwrap();
    assert_eq!(completions(&b)[0], (1, CompletionKind::FailedHonest));
    assert_eq!(c.restart_after_tdr(), Err(FlipChainError::WrongState));
    assert_eq!(
        c.on_hardware_vblank(hw(100, true)).map(|_| ()),
        Err(FlipChainError::Stopped)
    );
}

#[test]
fn stop_drain_is_terminal_no_reactivation() {
    // [V] Hardening ruling: after drain(Stop), further drains and
    // restart_after_tdr refuse with WrongState, move no counters,
    // emit nothing; only a fresh chain re-arms. TDR drain -> restart
    // stays allowed (pinned by tdr_drain_exactly_once_and_restart).
    let mut c = chain3();
    submit(&mut c, 0, VA0, SyncMode::VsyncLocked);
    let b = c.drain(42, DrainReason::Stop).unwrap();
    assert_eq!(completions(&b)[0], (1, CompletionKind::FailedHonest));
    let counters_before = c.counters();
    let fence_before = c.last_emitted_token();

    assert_eq!(
        c.drain(100, DrainReason::TdrReset),
        Err(FlipChainError::WrongState)
    );
    assert_eq!(
        c.drain(200, DrainReason::Stop),
        Err(FlipChainError::WrongState)
    );
    assert_eq!(c.restart_after_tdr(), Err(FlipChainError::WrongState));
    assert_eq!(c.counters(), counters_before, "refusals move no counters");
    assert_eq!(c.last_emitted_token(), fence_before);
    assert_eq!(c.pending_len(), 0);

    // Fresh chain re-arms (KMD builds a fresh chain on re-enable).
    let mut fresh = chain3();
    let t = submit(&mut fresh, 0, VA0, SyncMode::VsyncLocked);
    assert_eq!(t, 1);
    let b = fresh.on_hardware_vblank(hw(300, true)).unwrap();
    assert_eq!(completions(&b)[0], (1, CompletionKind::Flipped));
}

#[test]
fn scanline_at_anchors_on_hardware_events_only() {
    // [V] No event -> no estimate; backwards time -> None; estimates
    // wrap by frame period until the next hardware event.
    let mut c = chain3();
    assert_eq!(c.estimated_scanline_ns(0), None);
    let period = timing().frame_period_ns();
    assert_eq!(period, 2200u64 * 1125 * 1000 / 148_500);
    c.on_hardware_vblank(hw(10_000, true)).unwrap();
    assert_eq!(c.estimated_scanline_ns(10_000), Some((0, false)));
    let mid = c.estimated_scanline_ns(10_000 + period / 2).unwrap();
    assert!(mid.0 > 0 && mid.0 < 1080 && !mid.1);
    let blank = c
        .estimated_scanline_ns(10_000 + period * 1100 / 1125)
        .unwrap();
    assert!(blank.1, "line {blank:?} should be in vblank");
    assert_eq!(c.estimated_scanline_ns(9_999), None);
}

#[test]
fn iso_seam_matches_program_iso_params() {
    // [V] The latch outcome's ISO payloads equal the consumed
    // present_model seam computed directly.
    let mut c = chain3();
    let t = submit(&mut c, 0, VA0, SyncMode::VsyncLocked);
    c.on_hardware_vblank(hw(10, true)).unwrap();
    let via_chain = c.iso_program_for(t, 0xbeef_0001, 0).unwrap();
    let direct =
        program_iso_params(0xbeef_0001, VA0, PITCH, 1920, PresentFormat::X8R8G8B8).unwrap();
    assert_eq!(via_chain, direct);
    assert_eq!(via_chain.pitch_units, 120);
    assert_eq!(via_chain.format, 0xe6);
}

#[test]
fn submit_reports_became_head() {
    // [V] CP-1: only a submit into an empty queue becomes head.
    let mut c = chain3();
    let a = c
        .submit_with_head(FlipSubmit {
            buffer: 0,
            address: VA0,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::VsyncLocked,
        })
        .unwrap();
    assert!(a.became_head);
    let b = c
        .submit_with_head(FlipSubmit {
            buffer: 1,
            address: VA1,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::VsyncLocked,
        })
        .unwrap();
    assert!(!b.became_head);
    c.note_program_accepted(a.token).unwrap();
    let batch = c.on_hardware_vblank(hw(10, true)).unwrap();
    let next = program_flips(&batch);
    assert_eq!(next[0], b.token, "next head is programmed at completion");
    assert_eq!(next[1], 0, "no second program");
}

#[test]
fn two_queued_flips_program_next_head_only() {
    // [V] CP-2: the completing token is never ProgramFlip'ed in its own
    // completion batch; the next queued head is. Acking it completes
    // the second token exactly once.
    let mut c = chain3();
    let a = submit_raw(&mut c, 0, VA0, SyncMode::VsyncLocked);
    c.note_program_accepted(a).unwrap();
    let b = submit_raw(&mut c, 1, VA1, SyncMode::VsyncLocked);
    let batch = c.on_hardware_vblank(hw(100, true)).unwrap();
    assert_eq!(completions(&batch)[0], (a, CompletionKind::Flipped));
    let programs = program_flips(&batch);
    assert_eq!(programs[0], b);
    assert_eq!(programs[1], 0);
    c.note_program_accepted(b).unwrap();
    let batch = c.on_hardware_vblank(hw_at(200, true, VA1)).unwrap();
    assert_eq!(completions(&batch)[0], (b, CompletionKind::Flipped));
    assert_eq!(program_flips(&batch)[0], 0, "no next head");
    assert_eq!(c.counters().flipped, 2);
}

#[test]
fn refused_first_flip_cancels_without_notify() {
    // [V] CP-3: a refused head retires Complete{Cancelled} immediately,
    // with no NotifyVsync and no Flipped; no future vblank is needed.
    let mut c = chain3();
    let t = submit_raw(&mut c, 0, VA0, SyncMode::VsyncLocked);
    let batch = c.note_program_refused(t, 100).unwrap();
    assert_eq!(notify_count(&batch), 0);
    assert_eq!(completions(&batch)[0], (t, CompletionKind::Cancelled));
    assert_eq!(program_flips(&batch)[0], 0);
    assert_eq!(c.pending_len(), 0);
    assert_eq!(c.last_emitted_token(), t);
    assert_eq!(c.counters().flipped, 0);
    assert_eq!(c.counters().program_refused, 1);
    let later = c.on_hardware_vblank(hw_at(200, true, 0)).unwrap();
    assert_eq!(notify_count(&later), 1);
    assert_eq!(c.counters().flipped, 0);
}

#[test]
fn refused_after_accepted_rejected() {
    // [V] CP-3 ruling: a late refusal after ProgramAccepted is a
    // counted no-op error. The token stays Accepted and queued; its
    // next proven vblank completes Flipped exactly once, never a
    // second terminal and never an un-flip.
    let mut c = chain3();
    let t = submit_raw(&mut c, 0, VA0, SyncMode::VsyncLocked);
    c.note_program_accepted(t).unwrap();
    assert_eq!(
        c.note_program_refused(t, 100),
        Err(FlipChainError::WrongState)
    );
    assert_eq!(c.program_state(t), Some(ProgramState::Accepted));
    assert_eq!(c.pending_len(), 1);
    assert_eq!(c.counters().program_state_invalid, 1);
    assert_eq!(c.counters().program_refused, 0);
    assert_eq!(c.counters().cancelled, 0);
    assert_eq!(c.counters().flipped, 0);
    let batch = c.on_hardware_vblank(hw(200, true)).unwrap();
    assert_eq!(completions(&batch)[0], (t, CompletionKind::Flipped));
    assert_eq!(c.counters().flipped, 1);
    assert_eq!(c.query_current_fence(), t);
}

#[test]
fn refused_after_cancel_rejected() {
    // [V] CP-3/ML2: a refusal on an already-cancelled (terminal-pending)
    // token is a counted no-op error — no state change, no second
    // terminal, program_refused unchanged; the staged cancel still
    // completes exactly once.
    let mut c = chain3();
    let t = submit_raw(&mut c, 0, VA0, SyncMode::VsyncLocked);
    c.cancel(t).unwrap();
    let before = c.counters();
    assert_eq!(
        c.note_program_refused(t, 100),
        Err(FlipChainError::WrongState)
    );
    assert_eq!(c.counters(), before);
    assert_eq!(
        c.token_state(t),
        Some(FlipChainTokenState::CancelledPending)
    );
    let batch = c.on_hardware_vblank(hw(200, true)).unwrap();
    assert_eq!(completions(&batch)[0], (t, CompletionKind::Cancelled));
    assert_eq!(c.counters().cancelled, before.cancelled + 1);
    assert_eq!(c.counters().program_refused, before.program_refused);
}

#[test]
fn double_ack_and_non_head_ack_refused() {
    // [V] CP-3 exactly-once: double ack and ack for a non-head are
    // WrongState with no state change.
    let mut c = chain3();
    let a = submit_raw(&mut c, 0, VA0, SyncMode::VsyncLocked);
    c.note_program_accepted(a).unwrap();
    assert_eq!(c.note_program_accepted(a), Err(FlipChainError::WrongState));
    let b = submit_raw(&mut c, 1, VA1, SyncMode::VsyncLocked);
    assert_eq!(c.note_program_accepted(b), Err(FlipChainError::WrongState));
    let batch = c.on_hardware_vblank(hw(100, true)).unwrap();
    assert_eq!(program_flips(&batch)[0], b);
    c.note_program_accepted(b).unwrap();
}

#[test]
fn ack_after_cancel_refused() {
    // [V] CP-3: a token staged for cancellation is terminal-pending, so
    // an ack refuses and the cancel still emits exactly once.
    let mut c = chain3();
    let t = submit_raw(&mut c, 0, VA0, SyncMode::VsyncLocked);
    c.cancel(t).unwrap();
    assert_eq!(c.note_program_accepted(t), Err(FlipChainError::WrongState));
    let batch = c.on_hardware_vblank(hw(100, true)).unwrap();
    assert_eq!(completions(&batch)[0], (t, CompletionKind::Cancelled));
    assert_eq!(c.counters().flipped, 0);
    assert_eq!(
        c.note_program_refused(t, 200),
        Err(FlipChainError::WrongState)
    );
}

#[test]
fn unacked_completion_sheds_notify_only() {
    // [V] CP-3 fail-closed: a proven event reaching an unaccepted head
    // emits NotifyVsync only, keeps the token queued and is counted;
    // a later ack lets the next proof complete it.
    let mut c = chain3();
    let a = submit_raw(&mut c, 0, VA0, SyncMode::VsyncLocked);
    let _b = submit_raw(&mut c, 1, VA1, SyncMode::VsyncLocked);
    let batch = c.on_hardware_vblank(hw(100, true)).unwrap();
    assert_eq!(notify_count(&batch), 1);
    assert_eq!(completions(&batch)[0].0, 0);
    assert_eq!(program_flips(&batch)[0], 0);
    assert_eq!(c.pending_len(), 2);
    assert_eq!(c.counters().unacked_program_shed, 1);
    assert_eq!(c.counters().flipped, 0);
    c.note_program_accepted(a).unwrap();
    let batch = c.on_hardware_vblank(hw(200, true)).unwrap();
    assert_eq!(completions(&batch)[0], (a, CompletionKind::Flipped));
}

#[test]
fn drain_unaccepted_cancelled_accepted_failed_honest() {
    // [V] CP-3 drain split: an unaccepted queued flip retires Cancelled;
    // an accepted queued-at-drain flip keeps FailedHonest (A8).
    let mut c = chain3();
    let a = submit_raw(&mut c, 0, VA0, SyncMode::VsyncLocked);
    c.note_program_accepted(a).unwrap();
    let b = submit_raw(&mut c, 1, VA1, SyncMode::VsyncLocked);
    let batch = c.on_hardware_vblank(hw(100, true)).unwrap();
    assert_eq!(program_flips(&batch)[0], b);
    // b is PendingAck (not accepted): drain cancels it.
    let drained = c.drain(500, DrainReason::Stop).unwrap();
    assert_eq!(completions(&drained)[0], (b, CompletionKind::Cancelled));

    let mut c2 = chain3();
    let a2 = submit_raw(&mut c2, 0, VA0, SyncMode::VsyncLocked);
    c2.note_program_accepted(a2).unwrap();
    let b2 = submit_raw(&mut c2, 1, VA1, SyncMode::VsyncLocked);
    let batch = c2.on_hardware_vblank(hw(100, true)).unwrap();
    assert_eq!(program_flips(&batch)[0], b2);
    c2.note_program_accepted(b2).unwrap();
    let drained = c2.drain(500, DrainReason::TdrReset).unwrap();
    assert_eq!(completions(&drained)[0], (b2, CompletionKind::FailedHonest));
}

#[test]
fn program_state_transitions_fail_closed() {
    // [V] CP-3 state machine: Unprogrammed -> PendingAck -> Accepted;
    // a non-head stays Unprogrammed; a retired token has no state.
    let mut c = chain3();
    let a = submit_raw(&mut c, 0, VA0, SyncMode::VsyncLocked);
    assert_eq!(c.program_state(a), Some(ProgramState::Unprogrammed));
    let b = submit_raw(&mut c, 1, VA1, SyncMode::VsyncLocked);
    assert_eq!(c.program_state(b), Some(ProgramState::Unprogrammed));
    c.note_program_accepted(a).unwrap();
    assert_eq!(c.program_state(a), Some(ProgramState::Accepted));
    let _batch = c.on_hardware_vblank(hw(100, true)).unwrap();
    assert_eq!(c.program_state(b), Some(ProgramState::PendingAck));
    c.note_program_accepted(b).unwrap();
    assert_eq!(c.program_state(b), Some(ProgramState::Accepted));
    let batch = c.on_hardware_vblank(hw_at(200, true, VA1)).unwrap();
    assert_eq!(completions(&batch)[0], (b, CompletionKind::Flipped));
    assert_eq!(c.program_state(b), None);
    assert_eq!(
        c.note_program_refused(b, 300),
        Err(FlipChainError::WrongState)
    );
}

#[test]
fn legacy_submit_matches_pre_cp_golden() {
    // [V] Option (a): legacy submit() is bit-identical to main c017c09.
    // It stages Accepted and the batch is ProgramFlip(completing) then
    // Complete; submit_with_head remains the fail-closed ack-gated path.
    let mut c = chain3();
    let a = c
        .submit(FlipSubmit {
            buffer: 0,
            address: VA0,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::VsyncLocked,
        })
        .unwrap();
    let b = c
        .submit(FlipSubmit {
            buffer: 1,
            address: VA1,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::VsyncLocked,
        })
        .unwrap();
    assert_eq!(c.program_state(a), Some(ProgramState::Accepted));
    assert_eq!(c.program_state(b), Some(ProgramState::Accepted));
    let batch = c.on_hardware_vblank(hw(100, true)).unwrap();
    assert_eq!(batch.len, 3, "notify + program(completing) + complete");
    assert!(matches!(
        batch.get(0),
        Some(FlipChainOutcome::NotifyVsync { ts_ns: 100 })
    ));
    assert!(matches!(
        batch.get(1),
        Some(FlipChainOutcome::ProgramFlip { token, .. }) if token == a
    ));
    assert!(matches!(
        batch.get(2),
        Some(FlipChainOutcome::Complete(FlipChainCompletion {
            token,
            kind: CompletionKind::Flipped,
            ..
        })) if token == a
    ));
    let batch = c.on_hardware_vblank(hw_at(200, true, VA1)).unwrap();
    assert_eq!(batch.len, 3);
    assert!(matches!(
        batch.get(1),
        Some(FlipChainOutcome::ProgramFlip { token, .. }) if token == b
    ));
    assert!(matches!(
        batch.get(2),
        Some(FlipChainOutcome::Complete(FlipChainCompletion {
            token,
            kind: CompletionKind::Flipped,
            ..
        })) if token == b
    ));
    assert_eq!(c.counters().flipped, 2);
    assert_eq!(c.counters().unacked_program_shed, 0);
}

#[test]
fn ack_after_stop_is_wrong_state() {
    // [V] V3: ack/refusal on a stopped/drained chain are terminal-token
    // WrongState (not Stopped), with no counter/state change.
    let mut c = chain3();
    let t = submit_raw(&mut c, 0, VA0, SyncMode::VsyncLocked);
    c.drain(100, DrainReason::Stop).unwrap();
    assert_eq!(c.note_program_accepted(t), Err(FlipChainError::WrongState));
    assert_eq!(
        c.note_program_refused(t, 200),
        Err(FlipChainError::WrongState)
    );
    assert_eq!(c.counters().program_state_invalid, 0);
}

#[test]
fn refused_into_matches_wrapper() {
    // [V] The kernel scratch-batch variant is byte-identical to the
    // by-value wrapper; a validation error leaves the scratch untouched.
    let mut a = chain3();
    let t = submit_raw(&mut a, 0, VA0, SyncMode::VsyncLocked);
    let batch = a.note_program_refused(t, 100).unwrap();
    let mut b = chain3();
    let t2 = submit_raw(&mut b, 0, VA0, SyncMode::VsyncLocked);
    let mut scratch = batch;
    b.note_program_refused_into(t2, 100, &mut scratch).unwrap();
    assert_eq!(batch, scratch);
    let mut c = chain3();
    let t3 = submit_raw(&mut c, 0, VA0, SyncMode::VsyncLocked);
    c.cancel(t3).unwrap();
    let before = scratch;
    assert_eq!(
        c.note_program_refused_into(t3, 200, &mut scratch),
        Err(FlipChainError::WrongState)
    );
    assert_eq!(scratch, before);
}

#[test]
fn refused_into_resets_stale_scratch_and_matches_corpus() {
    // [V] Differential over the refusal corpus: the by-value wrapper and
    // the kernel scratch variant return identical batches, and a stale
    // scratch batch is reset (never appended).
    // Scenario 1: refuse the first head.
    let mut a = chain3();
    let a1 = submit_raw(&mut a, 0, VA0, SyncMode::VsyncLocked);
    let wrapper = a.note_program_refused(a1, 100).unwrap();
    let mut b = chain3();
    let b1 = submit_raw(&mut b, 0, VA0, SyncMode::VsyncLocked);
    // Fill scratch with a 3-op batch from an unrelated chain.
    let mut fill = chain3();
    let f1 = submit_raw(&mut fill, 0, VA0, SyncMode::VsyncLocked);
    fill.note_program_accepted(f1).unwrap();
    let _f2 = submit_raw(&mut fill, 1, VA1, SyncMode::VsyncLocked);
    let mut scratch = fill.on_hardware_vblank(hw(50, true)).unwrap();
    assert!(scratch.len > 1);
    b.note_program_refused_into(b1, 100, &mut scratch).unwrap();
    assert_eq!(wrapper, scratch);
    // Scenario 2: refuse a PendingAck next head after a completed flip.
    let mut c = chain3();
    let c1 = submit_raw(&mut c, 0, VA0, SyncMode::VsyncLocked);
    c.note_program_accepted(c1).unwrap();
    let c2 = submit_raw(&mut c, 1, VA1, SyncMode::VsyncLocked);
    let c_batch = c.on_hardware_vblank(hw(100, true)).unwrap();
    let wrapper2 = c.note_program_refused(c2, 200).unwrap();
    let mut d = chain3();
    let d1 = submit_raw(&mut d, 0, VA0, SyncMode::VsyncLocked);
    d.note_program_accepted(d1).unwrap();
    let d2 = submit_raw(&mut d, 1, VA1, SyncMode::VsyncLocked);
    let mut scratch2 = d.on_hardware_vblank(hw(100, true)).unwrap();
    let d_batch = scratch2;
    d.note_program_refused_into(d2, 200, &mut scratch2).unwrap();
    assert_eq!(wrapper2, scratch2);
    assert_eq!(c_batch, d_batch);
}

#[test]
fn unregister_refuses_in_flight_and_on_screen() {
    // [V] S2 teardown: unregister refuses while in flight (queued)
    // and while on screen; after the next latch frees the slot it
    // succeeds and submits see BufferNotRegistered.
    let mut c = chain3();
    submit(&mut c, 0, VA0, SyncMode::VsyncLocked);
    assert_eq!(c.unregister_buffer(0), Err(FlipChainError::BufferInUse));
    c.on_hardware_vblank(hw(10, true)).unwrap();
    assert_eq!(c.unregister_buffer(0), Err(FlipChainError::BufferInUse));
    submit(&mut c, 1, VA1, SyncMode::VsyncLocked);
    c.on_hardware_vblank(hw_at(20, true, VA1)).unwrap();
    assert_eq!(c.unregister_buffer(0), Ok(()));
    assert_eq!(
        c.submit(FlipSubmit {
            buffer: 0,
            address: VA0,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::VsyncLocked,
        }),
        Err(FlipChainError::BufferNotRegistered)
    );
}

#[test]
fn register_rejects_aliased_backings() {
    // [V] F2: duplicate VA / alloc id / overlapping phys range is an
    // alias, so core resolution can never disagree with the kernel's
    // first-match registered_buffer_at.
    let mut c = chain3();
    let mut dup_va = backing(9, VA1);
    dup_va.pa = 0x10_0000 + 9 * 0x0100_0000;
    assert_eq!(
        c.register_buffer(0, dup_va),
        Err(FlipChainError::AliasedBuffer)
    );
    let dup_alloc = backing(2, 0x2000_0000);
    assert_eq!(
        c.register_buffer(0, dup_alloc),
        Err(FlipChainError::AliasedBuffer)
    );
    let mut overlap = backing(9, 0x2000_0000);
    overlap.pa = 0x10_0000 + 2 * 0x0100_0000;
    assert_eq!(
        c.register_buffer(0, overlap),
        Err(FlipChainError::AliasedBuffer)
    );
    // A live slot must be unregistered before a distinct backing can
    // register (certificate/residency path cannot be bypassed).
    assert_eq!(
        c.register_buffer(0, backing(9, 0x2000_0000)),
        Err(FlipChainError::BufferInUse)
    );
    c.unregister_buffer(0).unwrap();
    c.register_buffer(0, backing(9, 0x2000_0000)).unwrap();
    assert_eq!(c.slot(0).unwrap().backing.unwrap().gpu_va, 0x2000_0000);
}

#[test]
fn submit_rejects_format_mismatch() {
    // [V] F3: the chain refuses a submit whose format diverges from
    // the registered backing (no wrong SET_PARAMS can be staged).
    let mut c = chain3();
    assert_eq!(
        c.submit(FlipSubmit {
            buffer: 0,
            address: VA0,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::B8G8R8A8,
            sync: SyncMode::VsyncLocked,
        }),
        Err(FlipChainError::FormatMismatch)
    );
    submit(&mut c, 0, VA0, SyncMode::VsyncLocked);
}

#[test]
fn register_over_occupied_slot_refused() {
    // [V] R1: a live slot must be unregistered before replacement, so
    // the certificate/proof path runs; the replacement starts
    // non-resident (residency is never inherited).
    let mut c = chain3();
    let replacement = backing(9, 0x2000_0000);
    assert_eq!(
        c.register_buffer(0, replacement),
        Err(FlipChainError::BufferInUse)
    );
    assert_eq!(c.slot(0).unwrap().backing.unwrap().gpu_va, VA0);
    assert!(c.slot(0).unwrap().resident);
    c.unregister_buffer(0).unwrap();
    c.register_buffer(0, replacement).unwrap();
    assert!(!c.slot(0).unwrap().resident);
    assert_eq!(
        c.submit(FlipSubmit {
            buffer: 0,
            address: 0x2000_0000,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::VsyncLocked,
        }),
        Err(FlipChainError::NotResident)
    );
    c.note_buffer_resident(0, true).unwrap();
    assert!(c
        .submit(FlipSubmit {
            buffer: 0,
            address: 0x2000_0000,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::VsyncLocked,
        })
        .is_ok());
}

#[test]
fn register_clears_stale_residency() {
    // [V] MR1b: a resident bit set before registration must not survive
    // the registration; the first submit is NotResident until the
    // caller re-notes residency. Deleting the register-side clear is RED.
    let mut c = FlipChain::new(0, 3, timing()).unwrap();
    c.note_buffer_resident(0, true).unwrap();
    c.register_buffer(0, backing(1, VA0)).unwrap();
    assert!(!c.slot(0).unwrap().resident);
    assert_eq!(
        c.submit(FlipSubmit {
            buffer: 0,
            address: VA0,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::VsyncLocked,
        }),
        Err(FlipChainError::NotResident)
    );
    c.note_buffer_resident(0, true).unwrap();
    assert!(c
        .submit(FlipSubmit {
            buffer: 0,
            address: VA0,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::VsyncLocked,
        })
        .is_ok());
}

fn submit_req(buffer: usize, va: u64) -> FlipSubmit {
    FlipSubmit {
        buffer,
        address: va,
        segment: 1,
        pitch_bytes: PITCH,
        format: PresentFormat::X8R8G8B8,
        sync: SyncMode::VsyncLocked,
    }
}

#[test]
fn programmable_head_predicate_covers_states() {
    // [V] F-A8: the seat guard predicate -- queue head, still
    // Queued, and program state Unprogrammed|PendingAck only.
    let mut c = chain3();
    assert!(!c.is_programmable_head(0));
    assert!(!c.is_programmable_head(999));
    let t1 = c.submit_with_head(submit_req(0, VA0)).unwrap().token;
    assert!(c.is_programmable_head(t1), "head + Unprogrammed");
    c.note_program_accepted(t1).unwrap();
    assert!(!c.is_programmable_head(t1), "Accepted is not programmable");
    let t2 = c.submit_with_head(submit_req(1, VA1)).unwrap().token;
    assert!(!c.is_programmable_head(t2), "non-head is not programmable");
    // Head completes Flipped; t2 becomes head in PendingAck.
    let b = c.on_hardware_vblank(hw(7000, true)).unwrap();
    assert_eq!(completions(&b)[0], (t1, CompletionKind::Flipped));
    assert_eq!(c.program_state(t2), Some(ProgramState::PendingAck));
    assert!(c.is_programmable_head(t2), "head + PendingAck");
    // Cancelled-pending is no longer Queued.
    c.cancel(t2).unwrap();
    assert!(!c.is_programmable_head(t2), "cancelled is not programmable");
}

#[test]
fn invalidate_all_residency_blocks_submit_until_renoted() {
    // [V] F-A4: TDR residency invalidation -- registrations stay,
    // residency flags clear, submissions refuse NotResident until
    // the caller re-drives residency per buffer.
    let mut c = chain3();
    c.invalidate_all_residency();
    for i in 0..3 {
        let s = c.slot(i).unwrap();
        assert!(!s.resident, "slot {i} residency cleared");
        assert!(s.backing.is_some(), "slot {i} registration preserved");
    }
    assert_eq!(
        c.submit_with_head(submit_req(0, VA0)),
        Err(FlipChainError::NotResident)
    );
    // Idempotent: a second invalidation changes nothing.
    c.invalidate_all_residency();
    assert_eq!(
        c.submit_with_head(submit_req(1, VA1)),
        Err(FlipChainError::NotResident)
    );
    c.note_buffer_resident(0, true).unwrap();
    assert!(c.submit_with_head(submit_req(0, VA0)).is_ok());
    assert!(!c.slot(1).unwrap().resident, "other slots stay invalidated");
}

#[test]
fn decode_allocation_exact_identity_only() {
    // S3 identity decode (impl/s3-identity-decode): exact
    // (alloc_id, gpu_va) resident match only. Cross-matches,
    // wrong identity, zero identity, and non-resident slots
    // all deny as BufferNotRegistered — never substitute the
    // latest tracked address.
    let mut c = chain3();
    assert_eq!(c.decode_allocation(2, VA1), Ok(1));
    assert_eq!(c.decode_allocation_handle(3), Ok(2));
    // Cross-match: id of slot 0 with VA of slot 1.
    assert_eq!(
        c.decode_allocation(1, VA1),
        Err(FlipChainError::BufferNotRegistered)
    );
    // Wrong VA for a known id; unknown id; zero identity.
    assert_eq!(
        c.decode_allocation(1, VA0 + 0x1000),
        Err(FlipChainError::BufferNotRegistered)
    );
    assert_eq!(
        c.decode_allocation(99, VA0),
        Err(FlipChainError::BufferNotRegistered)
    );
    assert_eq!(
        c.decode_allocation(0, VA0),
        Err(FlipChainError::BufferNotRegistered)
    );
    assert_eq!(
        c.decode_allocation(1, 0),
        Err(FlipChainError::BufferNotRegistered)
    );
    assert_eq!(
        c.decode_allocation_handle(0),
        Err(FlipChainError::BufferNotRegistered)
    );
    assert_eq!(
        c.decode_allocation_handle(99),
        Err(FlipChainError::BufferNotRegistered)
    );
    // Non-resident registration does not decode.
    c.note_buffer_resident(0, false).unwrap();
    assert_eq!(
        c.decode_allocation(1, VA0),
        Err(FlipChainError::BufferNotRegistered)
    );
    assert_eq!(
        c.decode_allocation_handle(1),
        Err(FlipChainError::BufferNotRegistered)
    );
    // A registered but never-resident slot does not decode.
    let mut c2 = FlipChain::new(0, 2, timing()).unwrap();
    c2.register_buffer(0, backing(7, VA0)).unwrap();
    assert_eq!(
        c2.decode_allocation(7, VA0),
        Err(FlipChainError::BufferNotRegistered)
    );
}

#[test]
fn flip_token_fence_tracks_emitted_tokens_s5() {
    // S5 (impl/s5-flip-token-fence): the flip-token fence is
    // the last EMITTED (completed) token id in TOKEN space —
    // 0 before any completion, unchanged by submits alone,
    // exactly the emitted token after its hardware-vblank
    // completion, monotonic. It is never DMA fence space
    // (kernel seat publishes it separately, never merges into
    // current_fence).
    let mut c = chain3();
    assert_eq!(c.query_current_fence(), 0);
    let t1 = submit(&mut c, 0, VA0, SyncMode::VsyncLocked);
    assert_eq!(c.query_current_fence(), 0, "submit alone emits nothing");
    let batch = c.on_hardware_vblank(hw(200, true)).unwrap();
    assert_eq!(completions(&batch)[0], (t1, CompletionKind::Flipped));
    assert_eq!(c.query_current_fence(), t1);
    let t2 = submit(&mut c, 1, VA1, SyncMode::VsyncLocked);
    assert_eq!(
        c.query_current_fence(),
        t1,
        "second submit alone emits nothing"
    );
    let _ = c.on_hardware_vblank(hw_at(400, true, VA1)).unwrap();
    let _ = c.on_hardware_vblank(hw_at(600, true, VA1)).unwrap();
    assert_eq!(c.query_current_fence(), t2);
}

#[test]
fn decode_allocation_single_zero_guards_deny() {
    // Zero-guard pin (Helper 5 survivor): a RESIDENT slot whose
    // backing alloc_id is literally 0 must still deny on both
    // single-zero identities — decode(0, VA) and decode(id, 0)
    // and handle(0) all refuse BufferNotRegistered. The va=0
    // slot itself is unregistrable (NullAddress), so the va
    // guard is pinned by the known-id/zero-VA deny plus the
    // alloc guard pin here.
    let mut c = FlipChain::new(0, 2, timing()).unwrap();
    c.register_buffer(0, backing(0, VA0)).unwrap();
    c.note_buffer_resident(0, true).unwrap();
    assert_eq!(
        c.decode_allocation(0, VA0),
        Err(FlipChainError::BufferNotRegistered),
        "single-zero alloc_id must deny even on exact VA match"
    );
    assert_eq!(
        c.decode_allocation_handle(0),
        Err(FlipChainError::BufferNotRegistered),
        "single-zero handle must deny even with a resident zero-id slot"
    );
    assert_eq!(
        c.decode_allocation(1, 0),
        Err(FlipChainError::BufferNotRegistered),
        "single-zero gpu_va must deny"
    );
}

#[test]
fn allocation_identity_map_separates_dxgk_and_planner_domains() {
    // S3 fix: a raw DXGK allocation handle is NEVER compared with the
    // planner alloc_id. Even when the numeric DXGK handle equals a
    // registered alloc_id, decode without an explicit map binding must
    // deny with the distinct AllocationNotMapped error; with a binding
    // (handle X -> slot/alloc_id) it resolves through the map.
    let mut c = chain3();
    let dc = AllocationIdentityMap::empty();
    assert_eq!(
        dc.decode_source(&c, 1, VA0),
        Err(FlipChainError::AllocationNotMapped),
        "raw handle numerically equal to alloc_id must not decode"
    );
    assert_eq!(
        dc.decode_source_handle(&c, 1),
        Err(FlipChainError::AllocationNotMapped)
    );
    assert_eq!(
        dc.decode_source(&c, 0, VA0),
        Err(FlipChainError::AllocationNotMapped)
    );

    let mut m = AllocationIdentityMap::empty();
    let dxgk_handle = 0x4F50_0000_0000_0001_u64;
    m.bind(dxgk_handle, 0, 1).unwrap();
    let (idx, backing) = m.decode_source(&c, dxgk_handle, VA0).unwrap();
    assert_eq!(idx, 0);
    assert_eq!(backing.alloc_id, 1);
    assert_eq!(backing.gpu_va, VA0);
    assert_eq!(
        m.decode_source(&c, dxgk_handle, VA1),
        Err(FlipChainError::BufferNotRegistered),
        "mapped handle with another slot's VA denies"
    );
    assert_eq!(
        m.decode_source(&c, 1, VA0),
        Err(FlipChainError::AllocationNotMapped),
        "the planner-id numeric lookalike is still unmapped"
    );
    let (idx, backing) = m.decode_source_handle(&c, dxgk_handle).unwrap();
    assert_eq!(idx, 0);
    assert_eq!(backing.gpu_va, VA0);

    // Mapped but non-resident slot denies BufferNotRegistered (distinct
    // from the unmapped AllocationNotMapped deny).
    c.note_buffer_resident(0, false).unwrap();
    assert_eq!(
        m.decode_source(&c, dxgk_handle, VA0),
        Err(FlipChainError::BufferNotRegistered)
    );
    assert_eq!(
        m.decode_source_handle(&c, dxgk_handle),
        Err(FlipChainError::BufferNotRegistered)
    );
    assert_ne!(
        FlipChainError::AllocationNotMapped,
        FlipChainError::BufferNotRegistered
    );

    // Binding whose stored planner id disagrees with the slot backing
    // fails closed (never trusts the map binding blindly).
    let mut mismatch = AllocationIdentityMap::empty();
    mismatch.bind(dxgk_handle, 0, 2).unwrap();
    assert_eq!(
        mismatch.decode_source(&c, dxgk_handle, VA0),
        Err(FlipChainError::BufferNotRegistered)
    );
    assert_eq!(
        mismatch.decode_source_handle(&c, dxgk_handle),
        Err(FlipChainError::BufferNotRegistered)
    );
}

#[test]
fn allocation_identity_map_bind_conflicts_and_lifecycle() {
    let mut m = AllocationIdentityMap::empty();
    // Zero identities and out-of-range slots refuse distinctly.
    assert_eq!(m.bind(0, 0, 1), Err(FlipChainError::BadAllocationIdentity));
    assert_eq!(m.bind(7, 0, 0), Err(FlipChainError::BadAllocationIdentity));
    assert_eq!(
        m.bind(7, MAX_BUFFERS, 1),
        Err(FlipChainError::BadAllocationIdentity)
    );
    assert_eq!(m.resolve(7), Err(FlipChainError::AllocationNotMapped));

    // One handle, one slot, one planner id: conflicting binds deny.
    m.bind(10, 0, 1).unwrap();
    assert_eq!(m.bind(10, 1, 2), Err(FlipChainError::AliasedBuffer));
    assert_eq!(m.bind(11, 0, 2), Err(FlipChainError::AliasedBuffer));
    assert_eq!(m.bind(11, 1, 1), Err(FlipChainError::AliasedBuffer));
    assert_eq!(m.resolve(10).map(|b| (b.slot, b.alloc_id)), Ok((0, 1)));

    // Full map denies a further bind.
    m.bind(11, 1, 2).unwrap();
    m.bind(12, 2, 3).unwrap();
    m.bind(13, 3, 4).unwrap();
    assert_eq!(m.bind(14, 4, 5), Err(FlipChainError::BadAllocationIdentity));
    assert_eq!(m.bind(14, 2, 5), Err(FlipChainError::AliasedBuffer));

    // Unbind frees loops the binding for reuse; unrelated slots stay.
    assert_eq!(m.unbind_slot(2).map(|b| b.dxgk_handle), Some(12));
    assert_eq!(m.unbind_slot(2), None);
    assert_eq!(m.resolve(12), Err(FlipChainError::AllocationNotMapped));
    assert_eq!(m.bind(15, 2, 3), Ok(()));
    assert_eq!(m.resolve(15).map(|b| b.slot), Ok(2));
    assert_eq!(m.resolve(10).map(|b| b.slot), Ok(0));
}

#[test]
fn register_buffer_with_identity_populates_and_rolls_back_map() {
    let mut c = FlipChain::new(0, 2, timing()).unwrap();
    let mut m = AllocationIdentityMap::empty();
    let handle = 0x4F50_0000_0000_0003_u64;
    register_buffer_with_identity(&mut c, &mut m, 0, backing(3, VA0), handle).unwrap();
    // Registered but not resident: map exists, decode denies not-registered.
    assert_eq!(
        m.decode_source_handle(&c, handle),
        Err(FlipChainError::BufferNotRegistered)
    );
    c.note_buffer_resident(0, true).unwrap();
    assert_eq!(m.decode_source(&c, handle, VA0).map(|(i, _)| i), Ok(0));
    // Duplicate handle on another slot rolls the new chain registration
    // back and preserves the original binding.
    assert_eq!(
        register_buffer_with_identity(&mut c, &mut m, 1, backing(4, VA1), handle),
        Err(FlipChainError::AliasedBuffer)
    );
    assert!(c.slot(1).unwrap().backing.is_none());
    assert!(!c.slot(1).unwrap().resident);
    assert_eq!(m.resolve(handle).map(|b| b.slot), Ok(0));
    // Unregister removes the map binding; decode returns the distinct
    // unmapped deny and the handle can be rebound to a fresh registration.
    unregister_buffer_with_identity(&mut c, &mut m, 0).unwrap();
    assert_eq!(m.resolve(handle), Err(FlipChainError::AllocationNotMapped));
    assert_eq!(
        m.decode_source_handle(&c, handle),
        Err(FlipChainError::AllocationNotMapped)
    );
    register_buffer_with_identity(&mut c, &mut m, 0, backing(3, VA0), handle).unwrap();
    c.note_buffer_resident(0, true).unwrap();
    assert_eq!(m.decode_source(&c, handle, VA0).map(|(i, _)| i), Ok(0));
}
