use super::*;

fn window(tokens: &[(u32, u32, u32)]) -> QueueWindow {
    let mut w = QueueWindow::new();
    for &(token, sync_interval, flags) in tokens {
        w.push(PresentToken::new(token, sync_interval, flags))
            .unwrap();
    }
    w
}

fn ctx(max_pending: usize, full_screen: bool, has_current_buffer: bool) -> PresentQueueContext {
    PresentQueueContext {
        max_pending,
        full_screen,
        has_current_buffer,
    }
}

#[test]
fn public_constants_match_public_headers() {
    assert_eq!(DXGI_PRESENT_DO_NOT_SEQUENCE, 0x0000_0002);
    assert_eq!(DXGI_PRESENT_RESTART, 0x0000_0004);
    assert_eq!(DXGI_PRESENT_DO_NOT_WAIT, 0x0000_0008);
    assert_eq!(MAX_FLIP_SYNC_INTERVAL, 4);
    assert_eq!(MAX_QUEUED_TOKENS, 8);
}

#[test]
fn window_storage_is_bounded_and_ordered() {
    let empty = QueueWindow::new();
    assert!(empty.is_empty());
    assert_eq!(empty.len(), 0);
    assert_eq!(empty.token(0), None);
    assert_eq!(QueueWindow::default(), empty);

    let mut w = QueueWindow::new();
    for i in 0..MAX_QUEUED_TOKENS {
        w.push(PresentToken::new(i as u32, (i as u32) % 5, 0))
            .unwrap();
    }
    assert!(!w.is_empty());
    assert_eq!(w.len(), MAX_QUEUED_TOKENS);
    for i in 0..MAX_QUEUED_TOKENS {
        assert_eq!(
            w.token(i),
            Some(PresentToken::new(i as u32, (i as u32) % 5, 0))
        );
    }
    assert_eq!(w.token(MAX_QUEUED_TOKENS), None);
    assert_eq!(w.push(PresentToken::new(99, 1, 0)), Err(QueueError::Full));
    assert_eq!(w.len(), MAX_QUEUED_TOKENS);
    // A failed push did not overwrite the newest token.
    assert_eq!(
        w.token(MAX_QUEUED_TOKENS - 1),
        Some(PresentToken::new(
            (MAX_QUEUED_TOKENS - 1) as u32,
            ((MAX_QUEUED_TOKENS - 1) as u32) % 5,
            0
        ))
    );
}

#[test]
fn documented_flip_queue_example_a3_b0_c0_d1_e0() {
    // Public Learn flip-model queue example: A:3, B:0, C:0, D:1, E:0.
    let w = window(&[
        (0xA, 3, 0),
        (0xB, 0, 0),
        (0xC, 0, 0),
        (0xD, 1, 0),
        (0xE, 0, DXGI_PRESENT_DO_NOT_SEQUENCE),
    ]);
    let r = resolve_flip_queue(&w).unwrap();
    assert_eq!(r.len, 3);
    assert_eq!(r.discarded_count, 2);
    // B (index 1) and C (index 2) are discarded.
    assert_eq!(r.discarded_mask, 0b0000_0110);
    assert_eq!(
        r.frames[0],
        Some(ResolvedFrame {
            token: 0xA,
            sync_interval: 3,
            flags: 0,
            hold: Hold::AtLeastVblanks(1),
            truncated: true,
        })
    );
    assert_eq!(
        r.frames[1],
        Some(ResolvedFrame {
            token: 0xD,
            sync_interval: 1,
            flags: 0,
            hold: Hold::AtLeastVblanks(1),
            truncated: false,
        })
    );
    assert_eq!(
        r.frames[2],
        Some(ResolvedFrame {
            token: 0xE,
            sync_interval: 0,
            flags: DXGI_PRESENT_DO_NOT_SEQUENCE,
            hold: Hold::UntilNewPresent,
            truncated: false,
        })
    );
    assert_eq!(r.frames[3], None);
}

#[test]
fn resolution_empty_and_single_tokens() {
    let r = resolve_flip_queue(&QueueWindow::new()).unwrap();
    assert_eq!(r.len, 0);
    assert_eq!(r.discarded_count, 0);
    assert_eq!(r.discarded_mask, 0);
    assert_eq!(r.frames, [None; MAX_QUEUED_TOKENS]);

    // A single newest interval-0 token is shown until a new present.
    let r = resolve_flip_queue(&window(&[(7, 0, 0)])).unwrap();
    assert_eq!(r.len, 1);
    assert_eq!(r.discarded_count, 0);
    assert_eq!(r.frames[0].unwrap().hold, Hold::UntilNewPresent);

    // Single interval-0 at tail after earlier interval-0 tokens: only
    // the last survives, and the previous kept frame is clamped.
    let r = resolve_flip_queue(&window(&[(1, 4, 0), (2, 0, 0), (3, 0, 0), (4, 0, 0)])).unwrap();
    assert_eq!(r.len, 2);
    assert_eq!(r.discarded_count, 2);
    assert_eq!(r.discarded_mask, 0b0000_0110);
    let first = r.frames[0].unwrap();
    assert_eq!(first.token, 1);
    assert_eq!(first.hold, Hold::AtLeastVblanks(1));
    assert!(first.truncated);
    let last = r.frames[1].unwrap();
    assert_eq!(last.token, 4);
    assert_eq!(last.hold, Hold::UntilNewPresent);
}

#[test]
fn intervals_one_through_four_hold_exact_and_zero_clamps_previous() {
    for interval in 1..=4u32 {
        let r = resolve_flip_queue(&window(&[(1, interval, 0)])).unwrap();
        assert_eq!(r.len, 1);
        assert_eq!(
            r.frames[0].unwrap().hold,
            Hold::AtLeastVblanks(interval as u8)
        );
        assert!(!r.frames[0].unwrap().truncated, "interval {interval}");
    }

    // A later interval-0 present cancels a >1 hold down to 1 vblank.
    let r = resolve_flip_queue(&window(&[(1, 4, 0), (2, 0, 0)])).unwrap();
    assert_eq!(r.len, 2);
    assert_eq!(r.frames[0].unwrap().hold, Hold::AtLeastVblanks(1));
    assert!(r.frames[0].unwrap().truncated);
    assert_eq!(r.frames[1].unwrap().hold, Hold::UntilNewPresent);

    // An interval-0 frame does not mark a 1-vblank hold as truncated
    // (there was no remaining time > 1 to cancel).
    let r = resolve_flip_queue(&window(&[(1, 1, 0), (2, 0, 0)])).unwrap();
    assert_eq!(r.len, 2);
    assert_eq!(r.frames[0].unwrap().hold, Hold::AtLeastVblanks(1));
    assert!(!r.frames[0].unwrap().truncated);

    // Non-zero intervals after a >1 hold do not cancel it.
    let r = resolve_flip_queue(&window(&[(1, 4, 0), (2, 1, 0)])).unwrap();
    assert_eq!(r.len, 2);
    assert_eq!(r.frames[0].unwrap().hold, Hold::AtLeastVblanks(4));
    assert!(!r.frames[0].unwrap().truncated);
    assert_eq!(r.frames[1].unwrap().hold, Hold::AtLeastVblanks(1));
}

#[test]
fn resolution_rejects_invalid_sync_intervals_fail_closed() {
    for bad in [5u32, 6, 16, u32::MAX] {
        let w = window(&[(1, 1, 0), (2, bad, 0)]);
        assert_eq!(
            resolve_flip_queue(&w),
            Err(QueueError::InvalidSyncInterval),
            "bad={bad}"
        );
    }
}

#[test]
fn decide_accepts_normal_and_interval_zero_presents() {
    let c = ctx(3, false, true);
    assert_eq!(
        decide_present(&QueueWindow::new(), PresentToken::new(1, 3, 0), c),
        PresentDecision::Accept {
            cancel_remaining: false
        }
    );
    // Even with no pending predecessor, interval 0 reports that the
    // remaining time on the on-screen frame must be canceled.
    assert_eq!(
        decide_present(&QueueWindow::new(), PresentToken::new(1, 0, 0), c),
        PresentDecision::Accept {
            cancel_remaining: true
        }
    );
    // Appending behind non-zero intervals accepts with no discards.
    let w = window(&[(1, 3, 0), (2, 1, 0)]);
    assert_eq!(
        decide_present(&w, PresentToken::new(3, 2, 0), ctx(3, false, true)),
        PresentDecision::Accept {
            cancel_remaining: false
        }
    );
    assert_eq!(
        decide_present(&w, PresentToken::new(3, 0, 0), ctx(3, false, true)),
        PresentDecision::Accept {
            cancel_remaining: true
        }
    );
}

#[test]
fn decide_discards_superseded_tail_interval_zero_token() {
    let w = window(&[(1, 3, 0), (2, 0, 0)]);
    // Tail interval 0 is superseded once a newer frame is queued.
    assert_eq!(
        decide_present(&w, PresentToken::new(3, 1, 0), ctx(3, false, true)),
        PresentDecision::DiscardQueued {
            start: 1,
            end: 2,
            cancel_remaining: false
        }
    );
    assert_eq!(
        decide_present(&w, PresentToken::new(3, 0, 0), ctx(3, false, true)),
        PresentDecision::DiscardQueued {
            start: 1,
            end: 2,
            cancel_remaining: true
        }
    );
}

#[test]
fn decide_queue_full_blocks_or_was_still_drawing() {
    let full = window(&[(1, 1, 0), (2, 1, 0), (3, 1, 0)]);
    let c = ctx(3, false, true);
    assert_eq!(
        decide_present(&full, PresentToken::new(4, 1, 0), c),
        PresentDecision::WouldBlock
    );
    assert_eq!(
        decide_present(&full, PresentToken::new(4, 1, DXGI_PRESENT_DO_NOT_WAIT), c),
        PresentDecision::DoNotWaitWouldStillDrawing
    );
    // Unrelated flags (e.g. ALLOW_TEARING) do not change the block.
    assert_eq!(
        decide_present(
            &full,
            PresentToken::new(4, 1, 0x200 | DXGI_PRESENT_DO_NOT_WAIT),
            c
        ),
        PresentDecision::DoNotWaitWouldStillDrawing
    );

    // Discarding a tail interval-0 token keeps the resulting depth at
    // max_pending, so the present fits without blocking.
    let tail_zero = window(&[(1, 1, 0), (2, 1, 0), (3, 0, 0)]);
    assert_eq!(
        decide_present(&tail_zero, PresentToken::new(4, 1, 0), c),
        PresentDecision::DiscardQueued {
            start: 2,
            end: 3,
            cancel_remaining: false
        }
    );

    // max_pending = 1: empty accepts the first frame, a second blocks.
    let one = window(&[(1, 1, 0)]);
    let c1 = ctx(1, false, true);
    assert_eq!(
        decide_present(&one, PresentToken::new(2, 1, 0), c1),
        PresentDecision::WouldBlock
    );
    assert_eq!(
        decide_present(&one, PresentToken::new(2, 1, DXGI_PRESENT_DO_NOT_WAIT), c1),
        PresentDecision::DoNotWaitWouldStillDrawing
    );
    assert_eq!(
        decide_present(&QueueWindow::new(), PresentToken::new(1, 1, 0), c1),
        PresentDecision::Accept {
            cancel_remaining: false
        }
    );
}

#[test]
fn restart_fullscreen_discards_outstanding_queue() {
    let w = window(&[(1, 2, 0), (2, 2, 0), (3, 2, 0)]);
    // Fullscreen flip RESTART clears every queued token, even when full
    // and with DO_NOT_WAIT set.
    assert_eq!(
        decide_present(
            &w,
            PresentToken::new(4, 1, DXGI_PRESENT_RESTART | DXGI_PRESENT_DO_NOT_WAIT),
            ctx(3, true, true)
        ),
        PresentDecision::DiscardQueued {
            start: 0,
            end: 3,
            cancel_remaining: false
        }
    );
    // Interval 0 on the restarting present also cancels remaining time.
    assert_eq!(
        decide_present(
            &w,
            PresentToken::new(4, 0, DXGI_PRESENT_RESTART),
            ctx(3, true, true)
        ),
        PresentDecision::DiscardQueued {
            start: 0,
            end: 3,
            cancel_remaining: true
        }
    );
    // Empty window + RESTART fullscreen accepts without a discard.
    assert_eq!(
        decide_present(
            &QueueWindow::new(),
            PresentToken::new(4, 1, DXGI_PRESENT_RESTART),
            ctx(3, true, true)
        ),
        PresentDecision::Accept {
            cancel_remaining: false
        }
    );
}

#[test]
fn restart_windowed_is_rejected() {
    // Public Learn: RESTART is valid only for flip-model swap chains and
    // full screen.
    let w = window(&[(1, 2, 0), (2, 2, 0), (3, 2, 0)]);
    assert_eq!(
        decide_present(
            &w,
            PresentToken::new(4, 1, DXGI_PRESENT_RESTART),
            ctx(3, false, true)
        ),
        PresentDecision::Reject(PresentReject::RestartNotFullscreen)
    );
    assert_eq!(
        decide_present(
            &QueueWindow::new(),
            PresentToken::new(4, 1, DXGI_PRESENT_RESTART),
            ctx(3, false, true)
        ),
        PresentDecision::Reject(PresentReject::RestartNotFullscreen)
    );
}

#[test]
fn do_not_sequence_first_present_is_ignored_but_later_present_accepts() {
    let flag = DXGI_PRESENT_DO_NOT_SEQUENCE;
    // First present (no current buffer) is ignored even when the queue
    // would otherwise block.
    let full = window(&[(1, 1, 0), (2, 1, 0)]);
    assert_eq!(
        decide_present(&full, PresentToken::new(3, 1, flag), ctx(2, false, false)),
        PresentDecision::DoNotSequenceIgnored
    );
    assert_eq!(
        decide_present(
            &QueueWindow::new(),
            PresentToken::new(1, 0, flag),
            ctx(2, false, false)
        ),
        PresentDecision::DoNotSequenceIgnored
    );
    // With a current buffer it proceeds through normal queue rules.
    assert_eq!(
        decide_present(
            &QueueWindow::new(),
            PresentToken::new(1, 0, flag),
            ctx(2, false, true)
        ),
        PresentDecision::Accept {
            cancel_remaining: true
        }
    );
    assert_eq!(
        decide_present(&full, PresentToken::new(3, 1, flag), ctx(2, false, true)),
        PresentDecision::WouldBlock
    );
}

#[test]
fn invalid_expectations_are_refused_fail_closed() {
    let good = ctx(3, false, true);
    for bad in [5u32, 6, u32::MAX] {
        assert_eq!(
            decide_present(&QueueWindow::new(), PresentToken::new(1, bad, 0), good),
            PresentDecision::Reject(PresentReject::InvalidSyncInterval),
            "bad={bad}"
        );
    }
    for bad_max in [0usize, MAX_QUEUED_TOKENS + 1, 100] {
        assert_eq!(
            decide_present(
                &QueueWindow::new(),
                PresentToken::new(1, 1, 0),
                ctx(bad_max, false, true)
            ),
            PresentDecision::Reject(PresentReject::InvalidCapacity),
            "bad_max={bad_max}"
        );
    }
    let invalid_queue = window(&[(1, 1, 0), (2, 5, 0)]);
    assert_eq!(
        decide_present(&invalid_queue, PresentToken::new(3, 1, 0), good),
        PresentDecision::Reject(PresentReject::InvalidQueueWindow)
    );
    // Canonical pending window cannot have an older interval-0 token.
    let noncanonical = window(&[(1, 0, 0), (2, 1, 0)]);
    assert_eq!(
        decide_present(&noncanonical, PresentToken::new(3, 1, 0), good),
        PresentDecision::Reject(PresentReject::NonCanonicalQueue)
    );
    assert_eq!(
        decide_present(
            &noncanonical,
            PresentToken::new(3, 1, DXGI_PRESENT_DO_NOT_SEQUENCE),
            ctx(3, false, false)
        ),
        PresentDecision::Reject(PresentReject::NonCanonicalQueue)
    );
    // A single tail interval-0 token is canonical.
    let tail_zero = window(&[(1, 1, 0), (2, 0, 0)]);
    assert!(matches!(
        decide_present(&tail_zero, PresentToken::new(3, 1, 0), good),
        PresentDecision::DiscardQueued { .. }
    ));
}

#[test]
fn full_capacity_window_with_invalid_queue_still_rejects_before_blocking() {
    let mut w = QueueWindow::new();
    for i in 0..MAX_QUEUED_TOKENS {
        w.push(PresentToken::new(i as u32, 1, 0)).unwrap();
    }
    let c = ctx(MAX_QUEUED_TOKENS, false, true);
    assert_eq!(
        decide_present(&w, PresentToken::new(99, 1, 0), c),
        PresentDecision::WouldBlock
    );
    let mutated = window(&[(1, 5, 0)]);
    assert_eq!(
        decide_present(&mutated, PresentToken::new(2, 1, 0), c),
        PresentDecision::Reject(PresentReject::InvalidQueueWindow)
    );
}

#[test]
fn modeled_present_flags_masks_unmodeled_bits() {
    assert_eq!(modeled_present_flags(0), 0);
    // Bit 0 (DXGK present/blt bit) and tearing 0x200 must not survive.
    assert_eq!(modeled_present_flags(1), 0);
    assert_eq!(modeled_present_flags(0x200), 0);
    assert_eq!(modeled_present_flags(0xffff_ffff), 0x0000_000e);
    assert_eq!(
        modeled_present_flags(
            DXGI_PRESENT_DO_NOT_SEQUENCE
                | DXGI_PRESENT_RESTART
                | DXGI_PRESENT_DO_NOT_WAIT
                | 0x1
                | 0x200
        ),
        DXGI_PRESENT_DO_NOT_SEQUENCE | DXGI_PRESENT_RESTART | DXGI_PRESENT_DO_NOT_WAIT
    );
}

fn assert_window(w: &QueueWindow, expected: &[(u32, u32, u32)]) {
    assert_eq!(w.len(), expected.len());
    for (i, &(token, sync_interval, flags)) in expected.iter().enumerate() {
        assert_eq!(
            w.token(i),
            Some(PresentToken::new(token, sync_interval, flags)),
            "window token {i}"
        );
    }
}

#[test]
fn apply_decision_documented_trace_step_by_step() {
    let c = ctx(8, false, true);
    let mut w = QueueWindow::new();
    let inputs = [
        PresentToken::new(0xA, 3, 0),
        PresentToken::new(0xB, 0, 0),
        PresentToken::new(0xC, 0, 0),
        PresentToken::new(0xD, 1, 0),
        PresentToken::new(0xE, 0, 0),
    ];
    // A:3 -> Accept, window [A3].
    let d = decide_present(&w, inputs[0], c);
    assert_eq!(
        d,
        PresentDecision::Accept {
            cancel_remaining: false
        }
    );
    assert_eq!(apply_decision(&mut w, inputs[0], d), Ok(()));
    assert_window(&w, &[(0xA, 3, 0)]);
    // B:0 -> Accept (newest interval 0), window [A3, B0].
    let d = decide_present(&w, inputs[1], c);
    assert_eq!(
        d,
        PresentDecision::Accept {
            cancel_remaining: true
        }
    );
    assert_eq!(apply_decision(&mut w, inputs[1], d), Ok(()));
    assert_window(&w, &[(0xA, 3, 0), (0xB, 0, 0)]);
    // C:0 -> discards the superseded tail B, window [A3, C0].
    let d = decide_present(&w, inputs[2], c);
    assert_eq!(
        d,
        PresentDecision::DiscardQueued {
            start: 1,
            end: 2,
            cancel_remaining: true,
        }
    );
    assert_eq!(apply_decision(&mut w, inputs[2], d), Ok(()));
    assert_window(&w, &[(0xA, 3, 0), (0xC, 0, 0)]);
    // D:1 -> discards the superseded tail C, window [A3, D1].
    let d = decide_present(&w, inputs[3], c);
    assert_eq!(
        d,
        PresentDecision::DiscardQueued {
            start: 1,
            end: 2,
            cancel_remaining: false,
        }
    );
    assert_eq!(apply_decision(&mut w, inputs[3], d), Ok(()));
    assert_window(&w, &[(0xA, 3, 0), (0xD, 1, 0)]);
    // E:0 -> Accept, window [A3, D1, E0] (canonical: only newest is 0).
    let d = decide_present(&w, inputs[4], c);
    assert_eq!(
        d,
        PresentDecision::Accept {
            cancel_remaining: true
        }
    );
    assert_eq!(apply_decision(&mut w, inputs[4], d), Ok(()));
    assert_window(&w, &[(0xA, 3, 0), (0xD, 1, 0), (0xE, 0, 0)]);
    let r = resolve_flip_queue(&w).unwrap();
    assert_eq!(r.len, 3);
    assert_eq!(r.discarded_count, 0);
    assert_eq!(r.frames[0].unwrap().hold, Hold::AtLeastVblanks(3));
    assert_eq!(r.frames[1].unwrap().hold, Hold::AtLeastVblanks(1));
    assert_eq!(r.frames[2].unwrap().hold, Hold::UntilNewPresent);
}

#[test]
fn apply_decision_restart_discards_all_and_pushes_request() {
    let c = ctx(4, true, true);
    let mut w = window(&[(1, 3, 0), (2, 1, 0)]);
    let req = PresentToken::new(3, 1, DXGI_PRESENT_RESTART);
    let d = decide_present(&w, req, c);
    assert_eq!(
        d,
        PresentDecision::DiscardQueued {
            start: 0,
            end: 2,
            cancel_remaining: false,
        }
    );
    assert_eq!(apply_decision(&mut w, req, d), Ok(()));
    assert_window(&w, &[(3, 1, DXGI_PRESENT_RESTART)]);
}

#[test]
fn apply_decision_do_not_wait_full_queue_is_noop() {
    let c = ctx(2, false, true);
    let mut w = window(&[(1, 1, 0), (2, 1, 0)]);
    let req = PresentToken::new(3, 1, DXGI_PRESENT_DO_NOT_WAIT);
    let d = decide_present(&w, req, c);
    assert_eq!(d, PresentDecision::DoNotWaitWouldStillDrawing);
    let before = w;
    assert_eq!(apply_decision(&mut w, req, d), Ok(()));
    assert_eq!(w, before);
}

#[test]
fn apply_decision_would_block_is_noop() {
    let c = ctx(2, false, true);
    let mut w = window(&[(1, 1, 0), (2, 1, 0)]);
    let req = PresentToken::new(3, 1, 0);
    let d = decide_present(&w, req, c);
    assert_eq!(d, PresentDecision::WouldBlock);
    let before = w;
    assert_eq!(apply_decision(&mut w, req, d), Ok(()));
    assert_eq!(w, before);
}

#[test]
fn apply_decision_full_returns_err_with_window_unchanged() {
    let mut w = QueueWindow::new();
    for i in 0..MAX_QUEUED_TOKENS {
        w.push(PresentToken::new(i as u32 + 1, 1, 0)).unwrap();
    }
    let before = w;
    let req = PresentToken::new(99, 1, 0);
    assert_eq!(
        apply_decision(
            &mut w,
            req,
            PresentDecision::Accept {
                cancel_remaining: false
            }
        ),
        Err(QueueError::Full)
    );
    assert_eq!(w, before);
    // Malformed discard range is a fail-closed no-op.
    let bad = PresentDecision::DiscardQueued {
        start: 5,
        end: 2,
        cancel_remaining: false,
    };
    assert_eq!(apply_decision(&mut w, req, bad), Ok(()));
    assert_eq!(w, before);
}
