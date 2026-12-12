//! Differential fuzz (G5-4 fold): the ISR admission verdict computed from the
//! published `ProofSnapshot` must agree with the LIVE proven gate on every
//! retrace. Moved here from `isr_handoff_model/tests.rs` so the coverage matrix
//! sees a `fuzz_*` suite; the body is unchanged.

use nv_win_core::gpu::display::evo_notifier::NotifierClass;
use nv_win_core::gpu::display::isr_handoff_model::{isr_admit, IsrShed, IsrVerdict};
use nv_win_core::gpu::display::present_model::{FlipRequest, InterruptKind, PresentFormat};
use nv_win_core::gpu::display::vblank_notify_model::{NotifyOp, NotifyPlan, VblankNotifyChain};

const TARGET: u32 = 0x100;
const FINISHED: [u32; 4] = [0x8000_0000, 0, 9, 2];
const BEGUN: [u32; 4] = [0x4000_0001, 0, 9, 2];
const NOT_BEGUN: [u32; 4] = [0, 0, 1, 0];

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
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

fn has_notify(plan: &NotifyPlan) -> bool {
    let mut i = 0;
    while i < plan.len {
        if let Some(Some(NotifyOp::NotifyInterrupt { .. })) = plan.ops.get(i) {
            return true;
        }
        i += 1;
    }
    false
}

#[test]
fn isr_admission_matches_the_live_proven_gate_fuzz() {
    let words_set = [FINISHED, BEGUN, NOT_BEGUN];
    let mut admitted = 0u64;
    let mut admitted_no_notify = 0u64;
    let mut storm_shed = 0u64;
    let mut other_shed = 0u64;
    for seed in 0..400u64 {
        let mut rng = Lcg(seed.wrapping_mul(7919).wrapping_add(1));
        let mut chain = VblankNotifyChain::new(TARGET, 2200, 1125, 1080);
        // C4: the ISR gate requires a live notifier-binding epoch
        // (epoch 0 is unbound/fail-closed); the pure fuzz models a
        // bound record.
        chain.note_notifier_bound();
        let mut words = FINISHED;
        let mut count: u8 = 0;
        let mut ts: u64 = 0;
        let mut next_id: u64 = 1;
        let mut step = 0;
        while step < 300 {
            step += 1;
            // Biased mix: mostly a healthy steady state (head 0 armed,
            // running, VSYNC on, FINISHED notifier) with occasional
            // disruption, so every branch is reached in bulk.
            match rng.below(20) {
                0 => {
                    let head = if rng.below(4) == 0 { 1 } else { 0 };
                    let _ = chain.arm_head(head);
                }
                1 => {
                    let head = if rng.below(4) == 0 { 1 } else { 0 };
                    let _ = chain.set_head_running(head, rng.below(5) != 0);
                }
                2 => chain.control_interrupt(InterruptKind::CrtcVsync, rng.below(5) != 0),
                3 => {
                    let _ = chain.latch_address(1, 0x1000 * (1 + rng.below(4)));
                }
                4 => {
                    words = if rng.below(5) == 0 {
                        words_set[1 + rng.below(2) as usize]
                    } else {
                        FINISHED
                    };
                }
                5 => {
                    let addr = 0x1000 * (1 + rng.below(4));
                    let _ = chain.queue_flip(flip(next_id, addr));
                    next_id += 1;
                }
                6 | 7 => chain.note_dpc_drained(),
                8 => {
                    if rng.below(3) == 0 {
                        chain.disarm();
                    }
                }
                _ => {
                    // OQ-W1: a retrace that would retire a queued flip
                    // needs a finished record newer than the previous
                    // flip's. Advance the count on most retraces;
                    // occasionally replay the previous record so the
                    // scoped stale shed is exercised by both the ISR
                    // snapshot and the chain (they must agree).
                    if words[0] >> 30 == 2 && rng.below(4) != 0 {
                        count = count.wrapping_add(1);
                        words = [0x8000_0000 | u32::from(count), 0, 9, 2];
                    }
                    let head = if rng.below(5) == 0 { 1 } else { 0 };
                    ts = if rng.below(16) == 0 {
                        ts.saturating_sub(rng.below(50))
                    } else {
                        ts + 1 + rng.below(40)
                    };
                    let snap = chain.proof_snapshot(NotifierClass::C67eWindow, &words);
                    if snap.expected_address == 0 {
                        // Kernel edge: nothing latched is an ISR AddressUnset shed.
                        continue;
                    }
                    let verdict = isr_admit(
                        &snap,
                        head,
                        ts,
                        chain.last_hw_ts_ns(),
                        chain.pending_notifies(),
                    );
                    let res = chain.hardware_vblank_proven_ts(
                        head,
                        snap.expected_address,
                        NotifierClass::C67eWindow,
                        &words,
                        ts,
                    );
                    match verdict {
                        IsrVerdict::Admit {
                            notify, address, ..
                        } => {
                            assert_eq!(address, snap.expected_address);
                            let plan = res.expect("ISR-admitted retrace must be accepted");
                            assert_eq!(has_notify(&plan), notify, "notify flag == VSYNC gate");
                            admitted += 1;
                            if !notify {
                                admitted_no_notify += 1;
                            }
                        }
                        IsrVerdict::Shed(IsrShed::StormLimit) => {
                            let plan = res.expect("storm shed is an empty Ok plan");
                            assert_eq!(plan.len, 0, "storm sheds emit nothing");
                            storm_shed += 1;
                        }
                        IsrVerdict::Shed(reason) => {
                            assert!(res.is_err(), "ISR shed {reason:?} but the gate accepted");
                            other_shed += 1;
                        }
                    }
                }
            }
        }
    }
    // The fuzz must actually reach every branch, not just one.
    assert!(admitted > 500, "admitted={admitted}");
    assert!(
        admitted_no_notify > 0,
        "no VSYNC-disabled admissions reached"
    );
    assert!(storm_shed > 0, "storm branch never reached");
    assert!(other_shed > 0, "shed branches never reached");
}
