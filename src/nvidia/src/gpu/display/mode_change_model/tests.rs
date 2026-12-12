//! Tests for `mode_change_model` (`[V]`, no VM/H).
use super::*;
use crate::gpu::display::flip_chain_model::{
    CompletionKind, FlipChain, FlipChainError, FlipSubmit, FlipTiming, HardwareVblank, SyncMode,
};
use crate::gpu::display::present_model::PresentFormat;
use crate::gpu::display::scanout_backing::ScanoutBacking;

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

fn new_timing() -> FlipTiming {
    FlipTiming {
        active_width: 1280,
        active_height: 720,
        htotal: 1650,
        vtotal: 750,
        vactive: 720,
        pixel_clock_khz: 74_250,
    }
}

fn chain3() -> FlipChain {
    let mut c = FlipChain::new(0, 3, timing()).unwrap();
    for (i, va) in [VA0, VA1, VA2].iter().enumerate() {
        c.register_buffer(
            i,
            ScanoutBacking {
                alloc_id: i as u64 + 1,
                gpu_va: *va,
                pa: 0x10_0000 + i as u64 * 0x0100_0000,
                size_bytes: PITCH as u64 * 1080,
                pitch_bytes: PITCH,
                format: PresentFormat::X8R8G8B8,
            },
        )
        .unwrap();
        c.note_buffer_resident(i, true).unwrap();
    }
    c
}

fn submit_head(c: &mut FlipChain, buffer: usize, va: u64) -> u64 {
    let result = c
        .submit_with_head(FlipSubmit {
            buffer,
            address: va,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::VsyncLocked,
        })
        .unwrap();
    if result.became_head {
        c.note_program_accepted(result.token).unwrap();
    }
    result.token
}

fn hw(ts: u64) -> HardwareVblank {
    HardwareVblank {
        ts_ns: ts,
        vsync_boundary: true,
        proven_address: VA0,
    }
}

fn base() -> CommitSeatInputs {
    CommitSeatInputs {
        commit_success: true,
        affected_is_head0_or_all: true,
        gate_allows: true,
        path_powered_off: false,
        head_awake: true,
    }
}

fn ok() -> FlushArmOutcome {
    FlushArmOutcome {
        flush_ok: true,
        arm_ok: true,
        run_ok: true,
    }
}

#[test]
fn flush_table_success_and_affected_only() {
    // Flush iff commit succeeded for head 0 / ID_ALL — independent of
    // gate verdict, power flag, and awake state (deny/powered-off
    // still supersede; pending fail-closes until a later confirm).
    let cases: [(CommitSeatInputs, bool); 8] = [
        (base(), true),
        (
            CommitSeatInputs {
                gate_allows: false,
                ..base()
            },
            true,
        ),
        (
            CommitSeatInputs {
                path_powered_off: true,
                ..base()
            },
            true,
        ),
        (
            CommitSeatInputs {
                head_awake: false,
                ..base()
            },
            true,
        ),
        (
            CommitSeatInputs {
                commit_success: false,
                ..base()
            },
            false,
        ),
        (
            CommitSeatInputs {
                affected_is_head0_or_all: false,
                ..base()
            },
            false,
        ),
        (
            CommitSeatInputs {
                commit_success: false,
                gate_allows: false,
                ..base()
            },
            false,
        ),
        (
            CommitSeatInputs {
                affected_is_head0_or_all: false,
                path_powered_off: true,
                ..base()
            },
            false,
        ),
    ];
    for (inputs, want) in cases {
        assert_eq!(should_flush(&inputs), want, "inputs={inputs:?}");
    }
}

#[test]
fn confirm_table_requires_every_success() {
    // Confirm iff every input and every seat outcome is successful.
    assert!(should_confirm(&base(), &ok()));
    let bad_inputs = [
        CommitSeatInputs {
            commit_success: false,
            ..base()
        },
        CommitSeatInputs {
            affected_is_head0_or_all: false,
            ..base()
        },
        CommitSeatInputs {
            gate_allows: false,
            ..base()
        },
        CommitSeatInputs {
            path_powered_off: true,
            ..base()
        },
        CommitSeatInputs {
            head_awake: false,
            ..base()
        },
    ];
    for inputs in bad_inputs {
        assert!(!should_confirm(&inputs, &ok()), "inputs={inputs:?}");
    }
    let bad_outcomes = [
        FlushArmOutcome {
            flush_ok: false,
            ..ok()
        },
        FlushArmOutcome {
            arm_ok: false,
            ..ok()
        },
        FlushArmOutcome {
            run_ok: false,
            ..ok()
        },
    ];
    for outcome in bad_outcomes {
        assert!(!should_confirm(&base(), &outcome), "outcome={outcome:?}");
    }
}

#[test]
fn timing_getter_tracks_flush() {
    let mut c = chain3();
    assert_eq!(c.timing(), timing());
    c.flush_for_mode_change(new_timing(), 100).unwrap();
    assert_eq!(c.timing(), new_timing());
}

#[test]
fn sequence_flush_gates_then_confirm_reopens() {
    // The F-A7 scenario: token queued under the old mode; the commit
    // seat flushes (current-timing pass-through), submits refuse
    // ModeChangePending, the old token never flips on a new-mode
    // retrace, and confirm reopens submits with the new timing.
    let mut c = chain3();
    let old = submit_head(&mut c, 0, VA0);
    let inputs = base();
    assert!(should_flush(&inputs));
    let flushed = c.flush_for_mode_change(c.timing(), 100).unwrap();
    assert_eq!(flushed.len, 1);
    // L1 locality: the flush batch itself retires `old` as Superseded
    // (not vacuous post-flush loops over an empty hw batch).
    match flushed.get(0) {
        Some(crate::gpu::display::flip_chain_model::FlipChainOutcome::Complete(done)) => {
            assert_eq!(done.token, old);
            assert_eq!(done.kind, CompletionKind::Superseded);
        }
        other => panic!("flush batch[0] must be Complete(Superseded), got {other:?}"),
    }
    assert!(c.mode_change_pending());
    assert_eq!(
        c.submit_with_head(FlipSubmit {
            buffer: 1,
            address: VA1,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::VsyncLocked,
        })
        .map(|_| ()),
        Err(FlipChainError::ModeChangePending)
    );
    // A retrace arriving while pending completes nothing for `old`:
    // it already retired at flush. The hw batch carries one
    // non-Complete outcome; assert over every outcome present.
    let batch = c.on_hardware_vblank(hw(101)).unwrap();
    assert_eq!(batch.len, 1, "one non-completion outcome expected");
    for i in 0..batch.len {
        assert!(
            !matches!(
                batch.get(i),
                Some(crate::gpu::display::flip_chain_model::FlipChainOutcome::Complete(_))
            ),
            "no token may complete after flush retired it"
        );
    }
    assert!(should_confirm(&inputs, &ok()));
    c.confirm_mode_change().unwrap();
    assert!(!c.mode_change_pending());
    let next = submit_head(&mut c, 1, VA1);
    assert_ne!(next, old);
}

#[test]
fn sequence_failed_arm_leaves_pending_closed() {
    // Flush ok but arm failed: confirm refuses, submits stay gated,
    // and a re-flush on the next commit is idempotent before confirm.
    let mut c = chain3();
    let _old = submit_head(&mut c, 0, VA0);
    let inputs = base();
    assert!(should_flush(&inputs));
    c.flush_for_mode_change(c.timing(), 100).unwrap();
    let failed = FlushArmOutcome {
        arm_ok: false,
        ..ok()
    };
    assert!(!should_confirm(&inputs, &failed));
    assert!(c.mode_change_pending());
    // Next successful commit: re-flush (empty queue) then confirm.
    c.flush_for_mode_change(c.timing(), 200).unwrap();
    assert!(should_confirm(&inputs, &ok()));
    c.confirm_mode_change().unwrap();
    assert!(!c.mode_change_pending());
}

#[test]
fn sequence_failed_commit_keeps_old_tokens() {
    // Commit failed: no flush, queue untouched, submit path unchanged.
    let mut c = chain3();
    let _old = submit_head(&mut c, 0, VA0);
    let inputs = CommitSeatInputs {
        commit_success: false,
        ..base()
    };
    assert!(!should_flush(&inputs));
    assert!(!c.mode_change_pending());
    assert_eq!(c.pending_len(), 1);
}
