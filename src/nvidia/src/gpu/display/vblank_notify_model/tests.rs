//! Host tests for `vblank_notify_model` (`[A]` vectors, no VM/HW).
//! Every test proves one honest-interim rule: notification only from an
//! armed AND running hardware head, software ticks frozen, completion
//! only on address match, storm shed without losing flips.

extern crate std;

use std::vec::Vec;

use super::super::evo_notifier::NotifierClass;
use super::super::present_model::{FlipRequest, InterruptKind, PresentFormat};
use super::{
    encode_notify_plan, qpc_counts_to_ns, target_for_source, ChainError, NotifyOp,
    PresentCountEpoch, VblankNotifyChain, VblankSource, STORM_LIMIT, VIDPN_TARGET_ID_SOURCE0,
};

const TARGET: u32 = 0x100;

fn chain() -> VblankNotifyChain {
    VblankNotifyChain::new(TARGET, 2200, 1125, 1080)
}

/// Armed head 0, observed running, interrupts enabled: the healthy
/// gate-5 steady state.
fn running_chain() -> VblankNotifyChain {
    let mut c = chain();
    c.arm_head(0).unwrap();
    c.set_head_running(0, true).unwrap();
    c.control_interrupt(InterruptKind::CrtcVsync, true);
    c
}

fn flip(id: u64, addr: u64) -> FlipRequest {
    FlipRequest {
        present_id: id,
        address: addr,
        segment: 1,
        pitch_bytes: 7680,
        format: PresentFormat::X8R8G8B8,
    }
}

fn has_notify(plan: &super::NotifyPlan) -> bool {
    let mut i = 0;
    while i < plan.len {
        if let Some(Some(NotifyOp::NotifyInterrupt { .. })) = plan.ops.get(i) {
            return true;
        }
        i += 1;
    }
    false
}

fn has_complete(plan: &super::NotifyPlan, id: u64, addr: u64) -> bool {
    let mut i = 0;
    while i < plan.len {
        match plan.ops.get(i) {
            Some(Some(NotifyOp::CompleteFlip {
                present_id,
                address,
            })) if *present_id == id && *address == addr => return true,
            _ => {}
        }
        i += 1;
    }
    false
}

#[test]
fn armed_hw_vblank_notifies_with_latched_address() {
    let mut c = chain();
    assert_eq!(c.source(), VblankSource::None);
    assert!(c.arm_head(0).is_ok());
    assert!(c.set_head_running(0, true).is_ok());
    c.control_interrupt(InterruptKind::CrtcVsync, true);
    assert!(c.queue_flip(flip(7, 0x4000)).is_ok());
    let plan = c.hardware_vblank(0).unwrap();
    assert!(has_notify(&plan));
    // The notify carries the latched flip address, not a constant.
    let mut saw_addr = false;
    let mut i = 0;
    while i < plan.len {
        if let Some(Some(NotifyOp::NotifyInterrupt {
            kind,
            target_id,
            address,
            ts_ns: _,
        })) = plan.ops.get(i)
        {
            assert_eq!(*kind, InterruptKind::CrtcVsync);
            assert_eq!(*target_id, TARGET);
            assert_eq!(*address, 0x4000);
            saw_addr = true;
        }
        i += 1;
    }
    assert!(saw_addr);
    assert!(has_complete(&plan, 7, 0x4000));
    assert_eq!(c.vblank(), 1);
    assert_eq!(c.notified_vblank(), 1);
    // Latch registered: visibility now legal, hw latch matches.
    assert!(c.set_visibility(true).is_ok());
    assert!(c.report_hw_latch(0x4000).is_ok());
}

#[test]
fn vblank_without_flip_still_notifies_but_completes_nothing() {
    let mut c = running_chain();
    let plan = c.hardware_vblank(0).unwrap();
    assert!(has_notify(&plan));
    assert!(!has_complete(&plan, 0, 0));
    assert_eq!(c.vblank(), 1);
}

#[test]
fn disabled_vblank_advances_silently() {
    let mut c = chain();
    assert!(c.arm_head(0).is_ok());
    assert!(c.set_head_running(0, true).is_ok());
    // Interrupts never enabled: the retrace is real (counter moves) but
    // nothing is emitted.
    let plan = c.hardware_vblank(0).unwrap();
    assert_eq!(plan.len, 0);
    assert_eq!(c.vblank(), 1);
    assert_eq!(c.notified_vblank(), 0);
}

#[test]
fn software_ticks_stay_frozen() {
    let mut c = running_chain();
    let (v0, t0) = c.software_tick();
    let mut n = 0;
    while n < 60 {
        let (v, t) = c.software_tick();
        assert_eq!((v, t), (v0, t0));
        n += 1;
    }
    let (line0, vb0) = c.scanline();
    let (v1, t1) = c.software_tick();
    assert_eq!((v1, t1), (v0, t0));
    assert_eq!(c.scanline(), (line0, vb0));
    // One hardware vblank moves everything exactly once.
    c.note_dpc_drained();
    let _ = c.hardware_vblank(0).unwrap();
    assert_eq!(c.vblank(), v0 + 1);
}

#[test]
fn disarmed_or_wrong_head_fails_closed() {
    let mut c = chain();
    c.control_interrupt(InterruptKind::CrtcVsync, true);
    assert_eq!(
        c.hardware_vblank(0).unwrap_err(),
        ChainError::NoVblankSource
    );
    assert_eq!(c.vblank(), 0);
    assert!(c.arm_head(1).is_ok());
    assert!(c.set_head_running(1, true).is_ok());
    assert_eq!(
        c.hardware_vblank(0).unwrap_err(),
        ChainError::NoVblankSource
    );
    assert_eq!(c.vblank(), 0);
    // Right head works.
    assert!(c.hardware_vblank(1).is_ok());
    assert_eq!(c.vblank(), 1);
    // Disarm closes it again.
    c.disarm();
    assert_eq!(
        c.hardware_vblank(1).unwrap_err(),
        ChainError::NoVblankSource
    );
}

#[test]
fn armed_but_not_running_fails_closed() {
    let mut c = chain();
    assert!(c.arm_head(0).is_ok());
    c.control_interrupt(InterruptKind::CrtcVsync, true);
    // Armed but never observed AWAKE: no notify, counters frozen.
    assert!(!c.head_running(0));
    assert_eq!(
        c.hardware_vblank(0).unwrap_err(),
        ChainError::HeadNotRunning
    );
    assert_eq!(
        c.hardware_vblank_latched(0, 0).unwrap_err(),
        ChainError::HeadNotRunning
    );
    assert_eq!(c.vblank(), 0);
    assert_eq!(c.notified_vblank(), 0);
    // Head starts driving: the same vblank notifies.
    assert!(c.set_head_running(0, true).is_ok());
    assert!(c.hardware_vblank(0).is_ok());
    assert_eq!(c.vblank(), 1);
    // Head stops driving (tear-down): closed again, counters frozen.
    assert!(c.set_head_running(0, false).is_ok());
    assert_eq!(
        c.hardware_vblank(0).unwrap_err(),
        ChainError::HeadNotRunning
    );
    assert_eq!(c.vblank(), 1);
    // Re-arm clears the running flag: a fresh AWAKE is required.
    assert!(c.arm_head(0).is_ok());
    assert!(!c.head_running(0));
    assert_eq!(
        c.hardware_vblank(0).unwrap_err(),
        ChainError::HeadNotRunning
    );
}

#[test]
fn hw_latch_mismatch_rejects_completion() {
    let mut c = running_chain();
    assert!(c.queue_flip(flip(3, 0x4000)).is_ok());
    let _ = c.hardware_vblank(0).unwrap();
    // Stale/torn latch: a different address must never complete the flip.
    assert_eq!(
        c.report_hw_latch(0x5000).unwrap_err(),
        ChainError::AddressMismatch
    );
    assert!(c.report_hw_latch(0x4000).is_ok());
}

#[test]
fn latched_fast_path_checks_before_advancing() {
    let mut c = running_chain();
    assert!(c.queue_flip(flip(3, 0x4000)).is_ok());
    // Torn latch: rejected BEFORE any counter moves or flip is consumed.
    assert_eq!(
        c.hardware_vblank_latched(0, 0x5000).unwrap_err(),
        ChainError::AddressMismatch
    );
    assert_eq!(c.vblank(), 0);
    assert_eq!(c.notified_vblank(), 0);
    // The flip is still queued: the matching latch completes it.
    let plan = c.hardware_vblank_latched(0, 0x4000).unwrap();
    assert!(has_notify(&plan));
    assert!(has_complete(&plan, 3, 0x4000));
    assert_eq!(c.vblank(), 1);
    // Steady state with no pending flip: hw must equal programmed.
    assert_eq!(
        c.hardware_vblank_latched(0, 0x9000).unwrap_err(),
        ChainError::AddressMismatch
    );
    assert_eq!(c.vblank(), 1);
    let plan = c.hardware_vblank_latched(0, 0x4000).unwrap();
    assert!(has_notify(&plan));
    assert_eq!(c.vblank(), 2);
}

#[test]
fn proven_latch_requires_finished_notifier() {
    use super::super::evo_notifier::NotifierClass;
    // Status lives in bits 31:30 (0 NOT_BEGUN, 1 BEGUN, 2 FINISHED).
    let finished = [0x8000_0000u32, 0, 9, 2];
    let begun = [0x4000_0001u32, 0, 9, 2];
    let not_begun = [0u32, 0, 1, 0];
    let invalid = [0xC000_0000u32, 0, 9, 2];
    let torn: [u32; 2] = [0x8000_0000, 0];

    let mut c = running_chain();
    assert!(c.queue_flip(flip(5, 0x6000)).is_ok());
    // Not-begun / begun / torn / invalid-status snapshots all fail
    // closed with frozen counters and the flip still queued.
    for words in [&not_begun[..], &begun[..], &torn[..], &invalid[..]] {
        assert_eq!(
            c.hardware_vblank_proven(0, 0x6000, NotifierClass::C67eWindow, words)
                .unwrap_err(),
            ChainError::UpdateNotComplete
        );
        assert_eq!(c.vblank(), 0);
        assert_eq!(c.notified_vblank(), 0);
    }
    // Finished notifier but wrong address: AddressMismatch, still frozen.
    assert_eq!(
        c.hardware_vblank_proven(0, 0x7000, NotifierClass::C67eWindow, &finished)
            .unwrap_err(),
        ChainError::AddressMismatch
    );
    assert_eq!(c.vblank(), 0);
    // Finished + matching address: notify + complete. The wrong-address
    // record was only observed, not accepted (R2), so the same record
    // is retryable and completes.
    let plan = c
        .hardware_vblank_proven(0, 0x6000, NotifierClass::C67eWindow, &finished)
        .unwrap();
    assert!(has_notify(&plan));
    assert!(has_complete(&plan, 5, 0x6000));
    assert_eq!(c.vblank(), 1);
    // Gates still apply first: disarmed head rejects before decode.
    c.disarm();
    assert_eq!(
        c.hardware_vblank_proven(0, 0x6000, NotifierClass::C67eWindow, &finished)
            .unwrap_err(),
        ChainError::NoVblankSource
    );
}

#[test]
fn storm_sheds_whole_retraces_without_losing_flips() {
    let mut c = running_chain();
    assert!(c.queue_flip(flip(9, 0xA000)).is_ok());
    // Drain normally for the first notify so the queue is understood.
    let plan = c.hardware_vblank(0).unwrap();
    assert!(has_complete(&plan, 9, 0xA000));
    assert_eq!(c.pending_notifies(), 1);
    // DPC stalls: keep interrupting without draining.
    let mut n = 1u32;
    while n < STORM_LIMIT {
        let plan = c.hardware_vblank(0).unwrap();
        assert!(has_notify(&plan));
        n += 1;
    }
    assert_eq!(c.pending_notifies(), STORM_LIMIT);
    // Past the limit: whole retraces shed, counters frozen.
    let v = c.vblank();
    let plan = c.hardware_vblank(0).unwrap();
    assert_eq!(plan.len, 0);
    assert_eq!(c.vblank(), v);
    assert_eq!(c.storm_dropped(), 1);
    let plan = c.hardware_vblank(0).unwrap();
    assert_eq!(plan.len, 0);
    assert_eq!(c.storm_dropped(), 2);
    // A queued flip waits intact through the storm.
    assert!(c.queue_flip(flip(10, 0xB000)).is_ok());
    let plan = c.hardware_vblank(0).unwrap();
    assert_eq!(plan.len, 0);
    // DPC recovers: the next vblank latches and completes the flip.
    c.note_dpc_drained();
    assert_eq!(c.pending_notifies(), 0);
    assert_eq!(c.storm_dropped(), 3);
    let plan = c.hardware_vblank(0).unwrap();
    assert!(has_notify(&plan));
    assert!(has_complete(&plan, 10, 0xB000));
    // Disabled interrupts never trip the storm guard.
    c.control_interrupt(InterruptKind::CrtcVsync, false);
    c.note_dpc_drained();
    let mut n = 0;
    while n < STORM_LIMIT + 4 {
        let plan = c.hardware_vblank(0).unwrap();
        assert_eq!(plan.len, 0);
        n += 1;
    }
    assert_eq!(c.storm_dropped(), 3);
    assert_eq!(c.pending_notifies(), 0);
}

#[test]
fn head_source_target_mapping_is_single_path() {
    let mut c = chain();
    // Disarmed: no head maps anywhere.
    assert_eq!(c.head_to_vidpn_source(0), None);
    assert!(c.arm_head(0).is_ok());
    // Armed head drives source 0; siblings map to nothing.
    assert_eq!(c.head_to_vidpn_source(0), Some(0));
    assert_eq!(c.head_to_vidpn_source(1), None);
    assert_eq!(c.head_to_vidpn_source(9), None);
    // Source 0 is the single 0x100 target; nothing else exists.
    assert_eq!(target_for_source(0), Some(VIDPN_TARGET_ID_SOURCE0));
    assert_eq!(target_for_source(0), Some(TARGET));
    assert_eq!(target_for_source(1), None);
    assert_eq!(target_for_source(u32::MAX), None);
    // Disarm unmaps the head.
    c.disarm();
    assert_eq!(c.head_to_vidpn_source(0), None);
}

#[test]
fn bad_head_and_blink_rule_rejections() {
    let mut c = chain();
    assert_eq!(c.arm_head(9).unwrap_err(), ChainError::BadHead);
    assert_eq!(c.arm_head(4).unwrap_err(), ChainError::BadHead);
    assert_eq!(
        c.set_head_running(9, true).unwrap_err(),
        ChainError::BadHead
    );
    assert!(!c.head_running(9));
    // Visible without any programmed address stays rejected.
    assert!(c.set_visibility(true).is_err());
}

#[test]
fn notify_plans_are_deterministic() {
    let run = || {
        let mut c = running_chain();
        c.queue_flip(flip(11, 0x8000)).unwrap();
        c.hardware_vblank(0).unwrap()
    };
    let a = run();
    let b = run();
    let mut ea = [0u8; 128];
    let mut eb = [0u8; 128];
    let na = encode_notify_plan(&a, &mut ea);
    let nb = encode_notify_plan(&b, &mut eb);
    assert_eq!(na, nb);
    assert!(na > 0);
    let mut i = 0;
    while i < na {
        assert_eq!(ea[i], eb[i]);
        i += 1;
    }
}

#[test]
fn hardware_vblank_proven_sweep_reject_freezes_and_success_completes_once() {
    use super::super::evo_notifier::{decode_notifier, NotifierClass, NotifierStatus};
    // Deterministic xorshift64 (no external crates).
    struct Rng(u64);
    impl Rng {
        fn next_u64(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next_u64() % n
        }
    }
    let mut rng = Rng(0xc121_0001);
    let finished = [0x8000_0000u32, 0, 9, 2];
    for iter in 0..250u64 {
        let mut c = running_chain();
        let addr = 0x6000 + (iter % 3) * 0x1000;
        let id = 100 + iter;
        c.queue_flip(flip(id, addr)).unwrap();
        let mut words = [
            (rng.next_u64() >> 32) as u32,
            (rng.next_u64() >> 32) as u32,
            (rng.next_u64() >> 32) as u32,
            (rng.next_u64() >> 32) as u32,
        ];
        if rng.below(3) == 0 {
            // Force the Finished status bits (31:30 = 2) sometimes.
            words[0] = (words[0] & 0x3fff_ffff) | 0x8000_0000;
        }
        let hw = [addr, addr + 0x1000, 0][rng.below(3) as usize];
        let oracle_finished = matches!(
            decode_notifier(NotifierClass::C67eWindow, &words),
            Ok(st) if st.status == NotifierStatus::Finished
        );
        let v0 = c.vblank();
        let n0 = c.notified_vblank();
        let res = c.hardware_vblank_proven(0, hw, NotifierClass::C67eWindow, &words);
        if oracle_finished && hw == addr {
            let plan = res.unwrap();
            assert!(has_complete(&plan, id, addr), "iter {iter}");
            assert_eq!(c.vblank(), v0 + 1, "success advances exactly once");
            // Exactly-once completion: a repeat proven call (expected
            // address is now the latched one, no flip pending) emits
            // no second CompleteFlip for the same id. The pure-model
            // caller explicitly claims idle (fail-closed default).
            c.set_flip_retire_pending(false);
            let plan2 = c
                .hardware_vblank_proven(0, addr, NotifierClass::C67eWindow, &finished)
                .unwrap();
            assert!(
                !has_complete(&plan2, id, addr),
                "iter {iter}: double completion"
            );
            assert_eq!(c.vblank(), v0 + 2, "vblank monotonic +1 per success");
        } else {
            let want = if oracle_finished {
                ChainError::AddressMismatch
            } else {
                ChainError::UpdateNotComplete
            };
            assert_eq!(
                res.unwrap_err(),
                want,
                "iter {iter} hw={hw:#x} words={words:?}"
            );
            // Rejection freezes every counter and preserves the flip.
            assert_eq!(c.vblank(), v0, "iter {iter}: reject advanced vblank");
            assert_eq!(c.notified_vblank(), n0, "iter {iter}: reject notified");
            // OQ-W1/R2: a Finished record shed for its address is only
            // observed, not accepted; retrying the same record at the
            // right address must complete the flip (no count+1 needed).
            let recovery = if oracle_finished { words } else { finished };
            let plan = c
                .hardware_vblank_proven(0, addr, NotifierClass::C67eWindow, &recovery)
                .unwrap();
            assert!(
                has_complete(&plan, id, addr),
                "iter {iter}: flip lost after reject"
            );
            assert_eq!(c.vblank(), v0 + 1);
        }
    }
}

#[test]
fn storm_shed_sweep_model_vs_chain() {
    use super::super::evo_notifier::{decode_notifier, NotifierClass, NotifierStatus};
    // Deterministic xorshift64 (no external crates).
    struct Rng(u64);
    impl Rng {
        fn next_u64(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next_u64() % n
        }
    }
    // Model state mirroring the documented chain semantics:
    // reject checks (address/decode) precede the storm shed; a shed
    // freezes vblank/notified counters, increments storm_dropped,
    // and preserves the pending flip queue; note_dpc_drained resets
    // only pending_notifies (storm_dropped is sticky).
    // Deterministic boundary block (C-22 mutation round 3): random
    // trials alone rarely sit exactly at STORM_LIMIT when a drain or
    // shed decision lands, so pin the boundary explicitly.
    {
        let mut c = running_chain();
        c.queue_flip(flip(900, 0xA000)).unwrap();
        for _ in 0..STORM_LIMIT {
            let plan = c.hardware_vblank(0).unwrap();
            assert!(has_notify(&plan));
        }
        assert_eq!(c.pending_notifies(), STORM_LIMIT);
        assert_eq!(c.storm_dropped(), 0);
        let v = c.vblank();
        let plan = c.hardware_vblank(0).unwrap();
        assert_eq!(plan.len, 0, "retrace at the limit must shed");
        assert_eq!(c.vblank(), v, "shed freezes the vblank counter");
        assert_eq!(c.storm_dropped(), 1);
        c.note_dpc_drained();
        assert_eq!(c.pending_notifies(), 0);
        assert_eq!(c.storm_dropped(), 1, "drain must not reset storm_dropped");
        let plan = c.hardware_vblank(0).unwrap();
        assert!(
            has_notify(&plan),
            "first retrace after drain notifies again"
        );
    }
    let mut rng = Rng(0xc121_0002);
    let finished = [0x8000_0000u32, 0, 9, 2];
    let begun = [0x4000_0000u32, 0, 9, 2];
    for _trial in 0..40 {
        let mut c = running_chain();
        let mut queue: std::collections::VecDeque<(u64, u64)> = std::collections::VecDeque::new();
        let mut programmed: u64 = 0;
        let mut vblank_cnt: u32 = 0;
        let mut notified_cnt: u32 = 0;
        let mut pending_notifies: u32 = 0;
        let mut storm_dropped: u64 = 0;
        let mut vsync_enabled = true;
        let mut completed: Vec<u64> = Vec::new();
        let mut next_id: u64 = 1;
        // OQ-W1/R2: newest observed count (sheds advance it) and the
        // last accepted count (only a retiring proof advances it).
        let mut last_observed: Option<u8> = None;
        let mut last_accepted: Option<u8> = None;
        let expected_addr = |queue: &std::collections::VecDeque<(u64, u64)>, programmed: u64| {
            queue.front().map(|(_, a)| *a).unwrap_or(programmed)
        };
        for _op in 0..300 {
            // Shared latch-step prediction (after reject/shed gates).
            macro_rules! latch_step {
                () => {{
                    vblank_cnt += 1;
                    let mut done: Option<(u64, u64)> = None;
                    if let Some((qid, qaddr)) = queue.pop_front() {
                        programmed = qaddr;
                        completed.push(qid);
                        done = Some((qid, qaddr));
                    }
                    if vsync_enabled {
                        notified_cnt = vblank_cnt;
                        pending_notifies += 1;
                    }
                    done
                }};
            }
            match rng.below(20) {
                0..=4 => {
                    // queue_flip (capacity 3 in the presenter)
                    let addr = 0x6000 + (next_id % 5) * 0x1000;
                    let res = c.queue_flip(flip(next_id, addr));
                    if queue.len() >= 3 {
                        assert!(res.is_err(), "queue full must reject");
                    } else {
                        res.unwrap();
                        queue.push_back((next_id, addr));
                    }
                    next_id += 1;
                }
                5..=10 => {
                    let res = c.hardware_vblank(0);
                    if vsync_enabled && pending_notifies >= STORM_LIMIT {
                        storm_dropped += 1;
                        let plan = res.unwrap();
                        assert_eq!(plan.len, 0, "shed plan must be empty");
                    } else {
                        let plan = res.unwrap();
                        let done = latch_step!();
                        match done {
                            Some((qid, qaddr)) => assert!(has_complete(&plan, qid, qaddr)),
                            None => assert!(!plan.ops[..plan.len]
                                .iter()
                                .any(|o| matches!(o, Some(NotifyOp::CompleteFlip { .. })))),
                        }
                        assert_eq!(has_notify(&plan), vsync_enabled);
                    }
                }
                11..=14 => {
                    let want_addr = expected_addr(&queue, programmed);
                    let addr = [want_addr, want_addr + 0x1000, 0][rng.below(3) as usize];
                    let res = c.hardware_vblank_latched(0, addr);
                    if addr != want_addr {
                        assert_eq!(res.unwrap_err(), ChainError::AddressMismatch);
                    } else if vsync_enabled && pending_notifies >= STORM_LIMIT {
                        storm_dropped += 1;
                        assert_eq!(res.unwrap().len, 0, "shed plan must be empty");
                    } else {
                        let plan = res.unwrap();
                        let done = latch_step!();
                        if let Some((qid, qaddr)) = done {
                            assert!(has_complete(&plan, qid, qaddr));
                        }
                        assert_eq!(has_notify(&plan), vsync_enabled);
                    }
                }
                15..=17 => {
                    let want_addr = expected_addr(&queue, programmed);
                    let addr = [want_addr, want_addr + 0x1000][rng.below(2) as usize];
                    let words: [u32; 4] = match rng.below(3) {
                        0 => finished,
                        1 => begun,
                        _ => [
                            (rng.next_u64() >> 32) as u32,
                            (rng.next_u64() >> 32) as u32,
                            (rng.next_u64() >> 32) as u32,
                            (rng.next_u64() >> 32) as u32,
                        ],
                    };
                    let decoded = decode_notifier(NotifierClass::C67eWindow, &words);
                    let oracle_finished = matches!(
                        decoded,
                        Ok(st) if st.status == NotifierStatus::Finished
                    );
                    let oracle_count = match decoded {
                        Ok(st) if st.status == NotifierStatus::Finished => Some(st.present_count),
                        _ => None,
                    };
                    // OQ-W1/R2: an unset feed is fail-closed (pending =
                    // true). A Finished record is stale only when it
                    // replays the last accepted count or is serial-older
                    // than an observed (possibly shed) record; a retry of
                    // the newest observed record is fresh.
                    let stale = match (oracle_finished, oracle_count) {
                        (true, Some(count)) => {
                            let stale = last_accepted == Some(count)
                                || last_observed
                                    .is_some_and(|last| count.wrapping_sub(last) >= 128);
                            if !stale {
                                if last_observed != Some(count) {
                                    last_observed = Some(count);
                                }
                            }
                            stale
                        }
                        _ => false,
                    };
                    let res = c.hardware_vblank_proven(0, addr, NotifierClass::C67eWindow, &words);
                    if !oracle_finished {
                        assert_eq!(res.unwrap_err(), ChainError::UpdateNotComplete);
                    } else if stale {
                        assert_eq!(res.unwrap_err(), ChainError::StaleNotifier);
                    } else if addr != want_addr {
                        assert_eq!(res.unwrap_err(), ChainError::AddressMismatch);
                    } else if vsync_enabled && pending_notifies >= STORM_LIMIT {
                        storm_dropped += 1;
                        assert_eq!(res.unwrap().len, 0, "shed plan must be empty");
                    } else {
                        let plan = res.unwrap();
                        let done = latch_step!();
                        // Unset feed = fail-closed pending, so an
                        // accepted retrace consumes the proof even when
                        // no local flip retires (kernel-path model).
                        last_accepted = oracle_count;
                        if let Some((qid, qaddr)) = done {
                            assert!(has_complete(&plan, qid, qaddr));
                        }
                        assert_eq!(has_notify(&plan), vsync_enabled);
                    }
                }
                18 => {
                    c.note_dpc_drained();
                    pending_notifies = 0;
                }
                _ => {
                    vsync_enabled = !vsync_enabled;
                    c.control_interrupt(InterruptKind::CrtcVsync, vsync_enabled);
                }
            }
            assert_eq!(c.vblank(), vblank_cnt, "vblank counter drift");
            assert_eq!(c.notified_vblank(), notified_cnt, "notified counter drift");
            assert_eq!(c.pending_notifies(), pending_notifies, "pending drift");
            assert_eq!(
                c.storm_dropped(),
                storm_dropped,
                "storm_dropped drift (must be sticky/monotonic)"
            );
        }
        // Exactly-once FIFO: completions are a prefix of queued ids in
        // submission order with no duplicates.
        let mut sorted = completed.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), completed.len(), "flip completed twice");
        assert!(
            completed.windows(2).all(|w| w[0] < w[1]),
            "completions must be FIFO increasing"
        );
    }
}

#[test]
fn proven_ts_stamps_notify_and_advances_fence() {
    // G6-11: the timestamped proven path stamps its NotifyInterrupt
    // op with the retrace ts, and a retired flip advances the fence.
    let finished = [0x8000_0000u32, 0, 9, 2];
    let mut c = running_chain();
    c.queue_flip(flip(42, 0x6000)).unwrap();
    assert_eq!(c.last_retired_present_id(), 0);
    assert_eq!(c.last_hw_ts_ns(), None);
    let plan = c
        .hardware_vblank_proven_ts(0, 0x6000, NotifierClass::C67eWindow, &finished, 1_000)
        .unwrap();
    let mut saw_ts = None;
    let mut i = 0;
    while i < plan.len {
        if let Some(Some(NotifyOp::NotifyInterrupt { ts_ns, .. })) = plan.ops.get(i) {
            saw_ts = Some(*ts_ns);
        }
        i += 1;
    }
    assert_eq!(saw_ts, Some(1_000));
    assert!(has_complete(&plan, 42, 0x6000));
    assert_eq!(c.last_retired_present_id(), 42);
    assert_eq!(c.last_hw_ts_ns(), Some(1_000));
    // Legacy entry points stamp the last anchor, never a new clock.
    let plan2 = c.hardware_vblank(0).unwrap();
    let mut saw_ts2 = None;
    let mut i = 0;
    while i < plan2.len {
        if let Some(Some(NotifyOp::NotifyInterrupt { ts_ns, .. })) = plan2.ops.get(i) {
            saw_ts2 = Some(*ts_ns);
        }
        i += 1;
    }
    assert_eq!(saw_ts2, Some(1_000));
    assert_eq!(c.last_hw_ts_ns(), Some(1_000));
}

#[test]
fn proven_ts_backwards_rejects_frozen() {
    // A backwards ts is torn evidence: reject before anything moves.
    // OQ-W1: distinct counts so each flip-pending retrace passes the
    // record-freshness gate and reaches the timestamp gate.
    let next = |count: u8| [0x8000_0000u32 | u32::from(count), 0, 9, 2];
    let mut c = running_chain();
    c.queue_flip(flip(1, 0x6000)).unwrap();
    c.hardware_vblank_proven_ts(0, 0x6000, NotifierClass::C67eWindow, &next(0), 500)
        .unwrap();
    c.queue_flip(flip(2, 0x7000)).unwrap();
    let v_before = c.vblank();
    let err = c
        .hardware_vblank_proven_ts(0, 0x7000, NotifierClass::C67eWindow, &next(1), 499)
        .unwrap_err();
    assert_eq!(err, ChainError::NonMonotonicTimestamp);
    assert_eq!(c.vblank(), v_before);
    assert_eq!(c.last_hw_ts_ns(), Some(500));
    assert_eq!(c.last_retired_present_id(), 1);
    // A3: an equal ts is a duplicate of the vblank already consumed. It is
    // refused with the state frozen, so it can never latch a second flip.
    let err = c
        .hardware_vblank_proven_ts(0, 0x7000, NotifierClass::C67eWindow, &next(2), 500)
        .unwrap_err();
    assert_eq!(err, ChainError::NonMonotonicTimestamp);
    assert_eq!(c.last_retired_present_id(), 1);
    assert_eq!(c.last_hw_ts_ns(), Some(500));
    // The next distinct vblank completes flip 2.
    let plan = c
        .hardware_vblank_proven_ts(0, 0x7000, NotifierClass::C67eWindow, &next(3), 501)
        .unwrap();
    assert!(has_complete(&plan, 2, 0x7000));
    assert_eq!(c.last_retired_present_id(), 2);
}

#[test]
fn proven_ts_zero_is_invalid_evidence() {
    // A9: 0 is the unset sentinel, never a valid retrace timestamp.
    let finished = [0x8000_0000u32, 0, 9, 2];
    let mut c = running_chain();
    c.queue_flip(flip(1, 0x6000)).unwrap();
    let v_before = c.vblank();
    let err = c
        .hardware_vblank_proven_ts(0, 0x6000, NotifierClass::C67eWindow, &finished, 0)
        .unwrap_err();
    assert_eq!(err, ChainError::InvalidTimestamp);
    assert_eq!(c.vblank(), v_before);
    assert_eq!(c.last_hw_ts_ns(), None);
    assert_eq!(c.last_retired_present_id(), 0);
}

#[test]
fn head_latch_override_is_the_single_proof_address() {
    // A2: once the head's address is installed, a retrace proves exactly that
    // address. A stale or other-token address is refused with the state frozen.
    // OQ-W1: each flip-pending retrace needs a newer Finished record.
    let finished = [0x8000_0000u32, 0, 9, 2];
    let next = |count: u8| [0x8000_0000u32 | u32::from(count), 0, 9, 2];
    let mut c = running_chain();
    c.queue_flip(flip(1, 0x6000)).unwrap();
    c.queue_flip(flip(2, 0x7000)).unwrap();
    c.set_head_latch_address(Some(0x6000));
    assert_eq!(
        c.proof_snapshot(NotifierClass::C67eWindow, &finished)
            .expected_address,
        0x6000
    );
    let v_before = c.vblank();
    let err = c
        .hardware_vblank_proven_ts(0, 0x7000, NotifierClass::C67eWindow, &next(0), 100)
        .unwrap_err();
    assert_eq!(err, ChainError::AddressMismatch);
    assert_eq!(c.vblank(), v_before);
    assert_eq!(c.last_retired_present_id(), 0);
    // The head's own address proves the head.
    let plan = c
        .hardware_vblank_proven_ts(0, 0x6000, NotifierClass::C67eWindow, &next(1), 100)
        .unwrap();
    assert!(has_complete(&plan, 1, 0x6000));
    // Once flip 1 retires, the head is flip 2: its address proves it, and
    // the retired flip's address no longer does.
    c.set_head_latch_address(Some(0x7000));
    let stale = c
        .hardware_vblank_proven_ts(0, 0x6000, NotifierClass::C67eWindow, &next(2), 101)
        .unwrap_err();
    assert_eq!(stale, ChainError::AddressMismatch);
    let plan = c
        .hardware_vblank_proven_ts(0, 0x7000, NotifierClass::C67eWindow, &next(3), 101)
        .unwrap();
    assert!(has_complete(&plan, 2, 0x7000));
}

#[test]
fn qpc_counts_to_ns_is_exact_total_and_saturating() {
    // M3/A9: exact conversion from a fixed base; a backwards count or the
    // base-equal (unset) count maps to 0; a zero frequency never divides.
    assert_eq!(
        qpc_counts_to_ns(10_000_000, 100, 100 + 10_000_000),
        1_000_000_000
    );
    assert_eq!(qpc_counts_to_ns(10_000_000, 100, 100), 0);
    assert_eq!(qpc_counts_to_ns(10_000_000, 100, 99), 0);
    assert_eq!(qpc_counts_to_ns(0, 0, 5), 0);
    // Fractional: 3 ticks from base at 2 Hz is 1.5 s.
    assert_eq!(qpc_counts_to_ns(2, 0, 3), 1_500_000_000);
    // Whole-term saturation, never wrap.
    assert_eq!(qpc_counts_to_ns(1, 0, u64::MAX), u64::MAX);
}

#[test]
fn scanline_at_anchors_on_last_retrace() {
    // G6-11: anchored interpolation is monotonic and hardware-derived.
    let finished = [0x8000_0000u32, 0, 9, 2];
    let mut c = running_chain();
    // Before any accepted timestamped retrace: no anchor.
    assert_eq!(c.scanline_at(0, 16_666_667), None);
    c.hardware_vblank_proven_ts(0, 0, NotifierClass::C67eWindow, &finished, 10_000)
        .unwrap();
    // At the anchor the beam is at the first blank line (vactive).
    assert_eq!(c.scanline_at(10_000, 16_666_667), Some((1080, true)));
    // Zero period and backwards queries have no raster.
    assert_eq!(c.scanline_at(10_000, 0), None);
    assert_eq!(c.scanline_at(9_999, 16_666_667), None);
    // One full frame later the same line returns.
    assert_eq!(
        c.scanline_at(10_000 + 16_666_667, 16_666_667),
        Some((1080, true))
    );
    // Quarter frame: vactive + vtotal/4 = 1080 + 281 (1125/4 trunc).
    assert_eq!(
        c.scanline_at(10_000 + 16_666_667 / 4, 16_666_667),
        Some(((1080 + 281) % 1125, (1080 + 281) % 1125 >= 1080))
    );
    // Disarm clears the anchor but never the fence.
    c.disarm();
    assert_eq!(c.scanline_at(20_000, 16_666_667), None);
    assert_eq!(c.last_hw_ts_ns(), None);
}

#[test]
fn proof_count_fresh_rejects_replay_and_older_accepts_retry_and_wrap() {
    // (count, accepted, observed) -> fresh. R2: a retry of the newest
    // observed (shed) record is fresh; a replay of the accepted record
    // is stale even when a newer record was observed.
    assert!(super::proof_count_fresh(7, None, None));
    assert!(!super::proof_count_fresh(7, Some(7), Some(7)));
    assert!(!super::proof_count_fresh(6, Some(7), Some(7)));
    assert!(super::proof_count_fresh(8, Some(7), Some(8)));
    assert!(!super::proof_count_fresh(7, Some(7), Some(9)));
    assert!(!super::proof_count_fresh(6, Some(7), Some(8)));
    // Exactly 128 is the ambiguous half-way point: stale.
    assert!(!super::proof_count_fresh(128, None, Some(0)));
    // 255 -> 0 is a forward step of 1.
    assert!(super::proof_count_fresh(0, Some(255), Some(255)));
    // A >127 shed gap does not false-stale the next genuine record.
    assert!(super::proof_count_fresh(141, Some(7), Some(140)));
}

#[test]
fn present_count_epoch_admits_first_rejects_replay_and_allows_observed_retry_r2() {
    let mut epoch = PresentCountEpoch::new();
    assert_eq!(epoch, PresentCountEpoch::default());
    assert!(epoch.admit(7));
    assert!(epoch.admit(7));
    epoch.note_accepted(7);
    assert!(!epoch.admit(7));
    assert!(epoch.admit(8));
    assert!(epoch.admit(8));
}

#[test]
fn present_count_epoch_serial_distance_128_is_stale_and_wrap_is_forward() {
    let mut epoch = PresentCountEpoch::new();
    assert!(epoch.admit(140));
    assert!(!epoch.admit(12));
    assert!(epoch.admit(11));

    let mut wrap = PresentCountEpoch::new();
    wrap.note_accepted(255);
    assert!(wrap.admit(0));
}

#[test]
fn present_count_epoch_rearm_restarts_the_epoch_r1() {
    let mut epoch = PresentCountEpoch::new();
    assert!(epoch.admit(9));
    epoch.note_accepted(9);
    assert!(!epoch.admit(9));
    epoch.note_rearmed();
    assert!(epoch.admit(9));
}

#[test]
fn stale_record_sheds_only_when_a_flip_retires() {
    // OQ-W1: the record that proved flip 1 cannot prove flip 2. With
    // nothing queued the same record still notifies (steady state).
    let mut c = running_chain();
    let record = [0x8000_0007u32, 0, 9, 2]; // Finished, present_count 7
    c.queue_flip(flip(1, 0x2000)).unwrap();
    let first = c
        .hardware_vblank_proven_ts(0, 0x2000, NotifierClass::C67eWindow, &record, 100)
        .unwrap();
    assert!(has_complete(&first, 1, 0x2000));
    assert!(has_notify(&first));
    assert_eq!(c.last_flip_proof_count(), Some(7));

    // Idle retrace: same record, no flip queued -> notify, no retire.
    // The pure-model caller explicitly claims idle (the chain's unset
    // default is fail-closed).
    c.set_flip_retire_pending(false);
    let idle = c
        .hardware_vblank_proven_ts(0, 0x2000, NotifierClass::C67eWindow, &record, 150)
        .unwrap();
    assert!(has_notify(&idle));
    assert!(!has_complete(&idle, 0, 0));
    assert_eq!(
        c.last_flip_proof_count(),
        Some(7),
        "idle reuse keeps baseline"
    );

    // New flip, same record: stale, rejected before any advance.
    c.queue_flip(flip(2, 0x3000)).unwrap();
    c.set_flip_retire_pending(true);
    let v = c.vblank();
    assert_eq!(
        c.hardware_vblank_proven_ts(0, 0x3000, NotifierClass::C67eWindow, &record, 200),
        Err(ChainError::StaleNotifier)
    );
    assert_eq!(c.vblank(), v, "counters frozen on stale proof");
    assert_eq!(c.last_retired_present_id(), 1, "no retire on stale proof");

    // The next UPDATE's record (count 8) proves flip 2.
    let fresh = [0x8000_0008u32, 0, 9, 2];
    let done = c
        .hardware_vblank_proven_ts(0, 0x3000, NotifierClass::C67eWindow, &fresh, 250)
        .unwrap();
    assert!(has_complete(&done, 2, 0x3000));
    assert_eq!(c.last_flip_proof_count(), Some(8));
}

#[test]
fn kernel_flip_pending_override_applies_the_scoped_rule() {
    // OQ-W1 kernel path: the KMD's queued flips live in FlipChain, not
    // this chain's presenter. The seat surfaces head_queued(), and the
    // same one-shot freshness rule applies; clearing it restores idle
    // reuse for the notify.
    let mut c = running_chain();
    c.set_flip_retire_pending(true);
    let record = [0x8000_0007u32, 0, 9, 2]; // Finished, present_count 7
    let first = c
        .hardware_vblank_proven_ts(0, 0, NotifierClass::C67eWindow, &record, 100)
        .unwrap();
    assert!(has_notify(&first));
    assert!(!has_complete(&first, 0, 0), "kernel completes in FlipChain");
    assert_eq!(c.last_flip_proof_count(), Some(7));
    assert_eq!(
        c.hardware_vblank_proven_ts(0, 0, NotifierClass::C67eWindow, &record, 150),
        Err(ChainError::StaleNotifier)
    );
    // No kernel flip queued: the same record still notifies (idle).
    c.set_flip_retire_pending(false);
    let idle = c
        .hardware_vblank_proven_ts(0, 0, NotifierClass::C67eWindow, &record, 200)
        .unwrap();
    assert!(has_notify(&idle));
}

#[test]
fn rearm_starts_a_new_proof_epoch_and_wrap_is_forward() {
    let mut c = running_chain();
    let pre_wrap = [0x8000_00ffu32, 0, 9, 2]; // count 255
    c.queue_flip(flip(1, 0x2000)).unwrap();
    let first = c
        .hardware_vblank_proven_ts(0, 0x2000, NotifierClass::C67eWindow, &pre_wrap, 100)
        .unwrap();
    assert!(has_complete(&first, 1, 0x2000));
    c.queue_flip(flip(2, 0x3000)).unwrap();
    let wrapped = [0x8000_0000u32, 0, 9, 2]; // count 0
    let done = c
        .hardware_vblank_proven_ts(0, 0x3000, NotifierClass::C67eWindow, &wrapped, 150)
        .unwrap();
    assert!(has_complete(&done, 2, 0x3000), "255 -> 0 is forward");

    // Re-arm: the executor re-programs the record; any first count of
    // the new epoch is accepted.
    c.arm_head(0).unwrap();
    assert_eq!(c.last_flip_proof_count(), None);
    c.set_head_running(0, true).unwrap();
    c.queue_flip(flip(3, 0x4000)).unwrap();
    let epoch = [0x8000_0003u32, 0, 9, 2]; // count 3 (not newer than 0)
    let third = c
        .hardware_vblank_proven_ts(0, 0x4000, NotifierClass::C67eWindow, &epoch, 200)
        .unwrap();
    assert!(has_complete(&third, 3, 0x4000));
}

#[test]
fn shed_retry_does_not_burn_the_proof_r2() {
    // G5-7 R2: a duplicate-timestamp shed observes count 2 but must not
    // accept it; retrying the same genuine record at a distinct vblank
    // completes the flip. A replay after the acceptance is stale.
    let rec = |count: u8| [0x8000_0000u32 | u32::from(count), 0, 9, 2];
    let mut c = running_chain();
    c.queue_flip(flip(1, 0x6000)).unwrap();
    c.hardware_vblank_proven_ts(0, 0x6000, NotifierClass::C67eWindow, &rec(1), 500)
        .unwrap();
    c.queue_flip(flip(2, 0x7000)).unwrap();
    assert_eq!(
        c.hardware_vblank_proven_ts(0, 0x7000, NotifierClass::C67eWindow, &rec(2), 500),
        Err(ChainError::NonMonotonicTimestamp)
    );
    let plan = c
        .hardware_vblank_proven_ts(0, 0x7000, NotifierClass::C67eWindow, &rec(2), 501)
        .unwrap();
    assert!(
        has_complete(&plan, 2, 0x7000),
        "the shed record retry must complete"
    );
    // A replay of the accepted count is still stale for a new flip.
    c.queue_flip(flip(3, 0x8000)).unwrap();
    assert_eq!(
        c.hardware_vblank_proven_ts(0, 0x8000, NotifierClass::C67eWindow, &rec(2), 502),
        Err(ChainError::StaleNotifier)
    );
}

#[test]
fn storm_shed_retry_does_not_burn_the_proof_r2() {
    // G5-7 R2 storm variant: the proof is observed but storm-shed (empty
    // plan, nothing retired); after the drain the same record completes.
    let rec = [0x8000_0001u32, 0, 9, 2]; // Finished, count 1
    let mut c = running_chain();
    // Fill the storm counter with idle retraces (nothing queued yet).
    let mut n = 0;
    while n < STORM_LIMIT {
        assert!(has_notify(&c.hardware_vblank(0).unwrap()));
        n += 1;
    }
    c.queue_flip(flip(1, 0x6000)).unwrap();
    let plan = c
        .hardware_vblank_proven(0, 0x6000, NotifierClass::C67eWindow, &rec)
        .unwrap();
    assert_eq!(plan.len, 0, "storm shed");
    assert_eq!(c.last_retired_present_id(), 0);
    c.note_dpc_drained();
    let plan = c
        .hardware_vblank_proven(0, 0x6000, NotifierClass::C67eWindow, &rec)
        .unwrap();
    assert!(
        has_complete(&plan, 1, 0x6000),
        "retry after storm completes"
    );
}

#[test]
fn notifier_binding_epoch_bumps_on_rebind_and_zeroes_on_unbind() {
    // Legacy alias view (Ruling 4): bind and same-PA rebind bump the
    // u64 generation; the deprecated u32 alias reads 0 while unbound
    // (fail-closed in isr_admit) while the counter itself is retained.
    let mut c = running_chain();
    assert_eq!(c.notifier_binding_epoch(), 0, "new chain is unbound");
    assert_eq!(c.note_notifier_bound(), 1);
    assert_eq!(c.note_notifier_bound(), 2, "same-PA rebind bumps");
    let record = [0x8000_0000u32, 0, 9, 2];
    assert_eq!(
        c.proof_snapshot(NotifierClass::C67eWindow, &record)
            .binding_generation,
        2
    );
    c.note_notifier_unbound();
    assert_eq!(c.notifier_binding_epoch(), 0, "alias is 0 while unbound");
    assert_eq!(c.binding_generation(), 2, "counter retained after unbind");
    assert_eq!(
        c.proof_snapshot(NotifierClass::C67eWindow, &record)
            .binding_generation,
        0
    );
}

// --- G5-7 Ruling 4: monotonic u64 binding generation (never resets) ---

#[test]
fn binding_generation_monotonic_across_bind_withdraw_rebind() {
    let mut c = running_chain();
    let g1 = c.note_notifier_bound();
    assert_eq!(g1, 1);
    c.note_notifier_unbound();
    assert_eq!(
        c.binding_generation(),
        g1,
        "unbind must not reset the generation counter"
    );
    assert_eq!(
        c.current_binding_generation(),
        0,
        "no current generation while unbound"
    );
    let g2 = c.note_notifier_bound();
    assert_eq!(g2, 2, "rebind issues a fresh generation, never 1 again");
    assert!(g2 > g1);
    c.note_notifier_unbound();
    let g3 = c.note_notifier_bound();
    assert_eq!(g3, 3);
    assert!(g3 > g2);
}

#[test]
fn binding_generation_zero_only_before_first_bind() {
    let mut c = running_chain();
    let record = [0x8000_0000u32, 0, 9, 2];
    assert_eq!(c.binding_generation(), 0, "never bound yet");
    assert_eq!(c.current_binding_generation(), 0);
    assert_eq!(
        c.proof_snapshot(NotifierClass::C67eWindow, &record)
            .binding_generation,
        0
    );
    assert_eq!(c.note_notifier_bound(), 1);
    assert_ne!(c.binding_generation(), 0);
    c.note_notifier_unbound();
    assert_ne!(
        c.binding_generation(),
        0,
        "counter stays nonzero after first bind even while unbound"
    );
    assert_eq!(
        c.current_binding_generation(),
        0,
        "current is 0 only while unbound"
    );
    assert_eq!(
        c.proof_snapshot(NotifierClass::C67eWindow, &record)
            .binding_generation,
        0,
        "snapshot carries the current (unbound) generation"
    );
}

#[test]
fn binding_generation_exhaustion_refuses_bind() {
    let mut c = running_chain();
    assert_eq!(c.note_notifier_bound(), 1);
    c.binding_generation_counter = u64::MAX;
    assert_eq!(
        c.note_notifier_bound(),
        0,
        "bind at u64::MAX is refused (fail closed, no wrap to 1)"
    );
    assert_eq!(c.binding_generation_counter, u64::MAX, "no wrap/reset");
    assert_eq!(c.current_binding_generation(), 0, "refused bind is unbound");
    let record = [0x8000_0000u32, 0, 9, 2];
    assert_eq!(
        c.proof_snapshot(NotifierClass::C67eWindow, &record)
            .binding_generation,
        0
    );
    assert_eq!(c.note_notifier_bound(), 0, "exhaustion stays refused");
}

#[test]
fn rearm_does_not_reset_binding_generation() {
    let mut c = running_chain();
    let g = c.note_notifier_bound();
    c.note_notifier_rearmed();
    assert_eq!(c.binding_generation(), g, "re-arm keeps the counter");
    assert_eq!(
        c.current_binding_generation(),
        g,
        "re-arm keeps the live binding"
    );
    c.note_notifier_unbound();
    c.note_notifier_rearmed();
    assert_eq!(c.binding_generation(), g, "re-arm never resets the counter");
    assert_eq!(c.current_binding_generation(), 0);
}

#[test]
fn snapshot_carries_full_binding_generation() {
    let mut c = running_chain();
    assert_eq!(c.note_notifier_bound(), 1);
    // Past the u32 range: a truncating store would read back as 1.
    c.binding_generation_counter = 0x0000_0001_0000_0001;
    let record = [0x8000_0000u32, 0, 9, 2];
    let snap = c.proof_snapshot(NotifierClass::C67eWindow, &record);
    assert_eq!(snap.binding_generation, 0x0000_0001_0000_0001);
    assert_ne!(
        snap.binding_generation, 1,
        "full u64 width, not u32-truncated"
    );
}

#[test]
fn notifier_rearm_resets_the_proof_epoch_r1() {
    // G5-7 R1: the S1b per-flip re-arm may restart PRESENT_COUNT at 0;
    // note_notifier_rearmed starts a new epoch so the first flip after
    // the re-arm completes. Without it, 0 vs observed 7 is stale (the
    // mutant this test kills).
    let rec = |count: u8| [0x8000_0000u32 | u32::from(count), 0, 9, 2];
    let mut c = running_chain();
    c.queue_flip(flip(1, 0x6000)).unwrap();
    c.hardware_vblank_proven_ts(0, 0x6000, NotifierClass::C67eWindow, &rec(7), 100)
        .unwrap();
    c.queue_flip(flip(2, 0x7000)).unwrap();
    c.note_notifier_rearmed();
    let plan = c
        .hardware_vblank_proven_ts(0, 0x7000, NotifierClass::C67eWindow, &rec(0), 200)
        .unwrap();
    assert!(has_complete(&plan, 2, 0x7000), "post-rearm count 0 proves");
    // Same-count retry after a second re-arm pins the ACCEPTED baseline
    // reset specifically: a partial reset that clears only `observed`
    // leaves accepted=0 and would shed this as a replay.
    c.queue_flip(flip(3, 0x8000)).unwrap();
    c.note_notifier_rearmed();
    let plan = c
        .hardware_vblank_proven_ts(0, 0x8000, NotifierClass::C67eWindow, &rec(0), 250)
        .unwrap();
    assert!(
        has_complete(&plan, 3, 0x8000),
        "same-count re-arm retry proves (accepted baseline cleared)"
    );
    // Re-arm keeps the pending override (only the serial baselines
    // reset); the published snapshot reports the explicit claim.
    c.set_flip_retire_pending(false);
    c.note_notifier_rearmed();
    assert!(
        !c.proof_snapshot(NotifierClass::C67eWindow, &rec(0))
            .flip_retire_pending,
        "re-arm must keep the explicit pending override"
    );
}
