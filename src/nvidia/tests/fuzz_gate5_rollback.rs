//! Deterministic seeded property sweep for `gate5_rollback_model`
//! (evidence `[V]`): random completed masks, forward failures,
//! rollback faults, and budgets; the safety invariants must hold for
//! every case. No external crates; a tiny LCG keeps runs reproducible.

use nv_win_core::gpu::display::gate5_rollback_model::{
    fully_unwound, held_mask, plan_budget_ms, simulate_rollback, ForwardFailure, ForwardStep,
    RollbackConfig, RollbackFault, StepClass, StepOutcome, Terminal, UndoStep,
};

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(0x5851_f42d_4c95_7f2d)
            .wrapping_add(0x1405_7b7e_296d_2053);
        self.0 >> 11
    }
    fn pick(&mut self, n: u64) -> usize {
        (self.next() % n.max(1)) as usize
    }
}

const UNDO_STEPS: [UndoStep; 11] = [
    UndoStep::BlankHead,
    UndoStep::ProveQuiesce,
    UndoStep::TeardownEvoChannels,
    UndoStep::UnregisterPushBuffers,
    UndoStep::FreeSurfacePin,
    UndoStep::FreeNotifierDma,
    UndoStep::FreeIsoCtxdma,
    UndoStep::FreeRootCaps,
    UndoStep::SorDpPowerDown,
    UndoStep::ClearLinkConfig,
    UndoStep::AuxPowerD3,
];

#[test]
fn seeded_sweep_preserves_safety_invariants() {
    let mut rng = Lcg(0x9e37_79b9_7f4a_7c15);
    let budgets = [0u64, 100, 1000, 2235, 5000, 60_000];
    let mut case = 0;
    while case < 4000 {
        // Forward prefixes only: the real sequence completes steps
        // in order, so holdings are always a prefix's acquisitions.
        let k = rng.pick(14);
        let mask = if k >= ForwardStep::COUNT {
            (1u16 << ForwardStep::COUNT) - 1
        } else if k == 0 {
            0
        } else {
            (1u16 << k) - 1
        };
        // Failure must be consistent with the prefix: FailedAt names
        // a step at/after the prefix end; PutUnconfirmed only when
        // PublishCore (index 9) is the next step.
        let failure = match rng.pick(4) {
            0 => None,
            1 => {
                if k == 9 {
                    Some(ForwardFailure::PutUnconfirmed)
                } else {
                    None
                }
            }
            _ => {
                if k < ForwardStep::COUNT {
                    let at = k + rng.pick((ForwardStep::COUNT - k) as u64);
                    ForwardStep::from_index(at).map(ForwardFailure::FailedAt)
                } else {
                    None
                }
            }
        };
        let fault = match rng.pick(5) {
            0 => RollbackFault::None,
            1 => RollbackFault::QuiesceNeverProves,
            2 => RollbackFault::FailStep(UNDO_STEPS[rng.pick(UNDO_STEPS.len() as u64)]),
            3 => RollbackFault::SlowStep(
                UNDO_STEPS[rng.pick(UNDO_STEPS.len() as u64)],
                rng.pick(8000) as u64,
            ),
            _ => RollbackFault::None,
        };
        let cfg = RollbackConfig {
            budget_ms: budgets[rng.pick(budgets.len() as u64)],
            verified_pushbuffer_retirement: rng.pick(4) != 0,
            fault,
        };
        let rep = simulate_rollback(mask, failure, &cfg);
        // Sealed journal always matches the terminal disposition.
        assert_eq!(
            rep.journal.sealed(),
            Some(rep.terminal.journal_status()),
            "case {case}"
        );
        assert_eq!(rep.journal.last_unclosed(), None, "case {case}");
        // No stale vsync/flip completion can fire after rollback.
        assert_eq!(rep.vblank_at_seal, 0, "case {case}");
        // Gate latch (bit 8 in the effective mask) always returns DENY.
        let gate_taken = rep.completed_mask & ForwardStep::HwGateAllow.bit() != 0;
        assert_eq!(rep.gate_returns_deny, gate_taken, "case {case}");
        // Held/leaked are disjoint subsets of what was held.
        assert_eq!(rep.held_mask & rep.leaked_mask, 0, "case {case}");
        let initial = held_mask(rep.completed_mask);
        assert_eq!(rep.remaining_mask() & !initial, 0, "case {case}");
        // Every planned step recorded exactly once; locals always Ok.
        assert_eq!(rep.records_len, rep.plan.len, "case {case}");
        let mut i = 0;
        while i < rep.plan.len {
            let step = rep.plan.get(i).expect("plan step");
            let rec = rep.record_for(step).expect("record");
            if step.class() == StepClass::LocalAlways {
                assert_eq!(rec.outcome, StepOutcome::Ok, "case {case} {step:?}");
            }
            i += 1;
        }
        // Terminal coherence.
        match rep.terminal {
            Terminal::Clean => assert!(fully_unwound(&rep), "case {case}"),
            Terminal::Held => assert_ne!(rep.held_mask, 0, "case {case}"),
            Terminal::LeakedSafe => {
                assert_eq!(rep.held_mask, 0, "case {case}");
                assert_ne!(rep.leaked_mask, 0, "case {case}");
            }
        }
        // Clean fast path: enough budget + no fault + verified.
        if cfg.fault == RollbackFault::None
            && cfg.verified_pushbuffer_retirement
            && cfg.budget_ms >= plan_budget_ms(&rep.plan)
        {
            assert_eq!(
                rep.terminal,
                Terminal::Clean,
                "case {case} mask={mask:#x} failure={failure:?} cfg={cfg:?} records={:?}",
                &rep.records[..rep.records_len]
            );
        }
        case += 1;
    }
}
