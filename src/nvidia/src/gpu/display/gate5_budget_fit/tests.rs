extern crate std;

use std::vec::Vec;

use super::*;
use crate::gpu::display::gate5_rollback_model::{
    simulate_rollback, RollbackConfig, StepClass, StepOutcome,
};
use crate::gpu::stop_budget_model::StopPhase;

#[test]
fn full_plan_fits_default_budget_with_no_skips() {
    let plan = full_plan();
    assert_eq!(plan.len, 16);
    assert_eq!(min_fitting_budget_ms(&plan), 2285);
    assert!(fits_default_budget(&plan));
    let (rows, n, blown, total) = simulate_budget_fit(&plan, ROLLBACK_BUDGET_MS);
    assert_eq!(n, 16);
    assert_eq!(blown, None);
    assert_eq!(total, 2285);
    for row in rows.iter().take(n) {
        assert_eq!(row.outcome, FitOutcome::Ran, "{:?}", row.step);
    }
}

#[test]
fn tight_budgets_skip_monotonically_locals_always_run() {
    let plan = full_plan();
    // Boundary: exactly the tail bounded step (AuxPowerD3, 50 ms)
    // starts at elapsed 2235; budget 2234 blows it, 2285 fits all.
    let (_, _, blown, _) = simulate_budget_fit(&plan, 2234);
    assert_eq!(blown, Some(StopPhase::GspStop));
    let (rows, n, _, _) = simulate_budget_fit(&plan, 2234);
    let mut seen_skip = false;
    for row in rows.iter().take(n) {
        match row.outcome {
            FitOutcome::SkippedBudget => {
                seen_skip = true;
                assert!(step_needs_budget(row.step), "{:?}", row.step);
            }
            FitOutcome::Ran => {
                if seen_skip {
                    assert!(
                        !step_needs_budget(row.step),
                        "bounded {:?} ran after a budget skip",
                        row.step
                    );
                }
            }
        }
        if matches!(row.step.class(), StepClass::LocalAlways) {
            assert_eq!(
                row.outcome,
                FitOutcome::Ran,
                "{:?} must always run",
                row.step
            );
        }
    }
    assert!(seen_skip);
    // Zero budget: every bounded step skips, locals still run.
    let (rows, n, blown, _) = simulate_budget_fit(&plan, 0);
    assert!(blown.is_some());
    for row in rows.iter().take(n) {
        if step_needs_budget(row.step) {
            assert_eq!(row.outcome, FitOutcome::SkippedBudget, "{:?}", row.step);
        } else {
            assert_eq!(row.outcome, FitOutcome::Ran, "{:?}", row.step);
        }
    }
}

#[test]
fn phase_mapping_matches_kernel_rules() {
    // Independent restatement of the KMD mapping (stop_trace.rs):
    // local -> Cleanup exemption; quiesce + engine legs ->
    // ChannelTeardown; link/display RPC legs -> GspStop.
    let all = [
        UndoStep::DisarmVblankChain,
        UndoStep::MaskInterrupts,
        UndoStep::BlankHead,
        UndoStep::ProveQuiesce,
        UndoStep::TeardownEvoChannels,
        UndoStep::ReleasePushBuffers,
        UndoStep::FreeSurfacePin,
        UndoStep::FreeNotifierDma,
        UndoStep::FreeIsoCtxdma,
        UndoStep::FreeRootCaps,
        UndoStep::SorDpPowerDown,
        UndoStep::ClearDpConfigStream,
        UndoStep::ClearLinkConfig,
        UndoStep::AuxPowerD3,
        UndoStep::ReturnGateDeny,
        UndoStep::SealJournal,
    ];
    for step in all {
        let want = match step.class() {
            StepClass::LocalAlways => StopPhase::Cleanup,
            StepClass::QuiesceGate => StopPhase::ChannelTeardown,
            StepClass::Bounded => match step {
                UndoStep::BlankHead
                | UndoStep::SorDpPowerDown
                | UndoStep::ClearDpConfigStream
                | UndoStep::ClearLinkConfig
                | UndoStep::AuxPowerD3 => StopPhase::GspStop,
                _ => StopPhase::ChannelTeardown,
            },
        };
        assert_eq!(undo_stop_phase(step), want, "{step:?}");
        assert_eq!(
            step_needs_budget(step),
            !matches!(step.class(), StepClass::LocalAlways),
            "{step:?}"
        );
    }
}

#[test]
fn differential_clean_runs_agree_with_real_executor() {
    // The fit oracle and gate5_rollback_model::simulate_rollback must
    // agree row-for-row on clean runs (no faults) across budgets and
    // prefixes: Ran <-> Ok, SkippedBudget <-> SkippedBudget, and the
    // same final tick. (Faulted runs legitimately diverge into
    // SkippedDependency/HeldStop, which the fit oracle does not model.)
    let full = prefix_mask(ForwardStep::COUNT);
    let masks = [
        full,
        prefix_mask(ForwardStep::PublishWindow as usize + 1),
        prefix_mask(ForwardStep::AllocChannels as usize + 1),
        prefix_mask(ForwardStep::RegisterPushBuffers as usize + 1),
    ];
    for budget in [0u64, 1, 285, 1000, 1850, 2234, 2285, 5000] {
        for mask in masks {
            let plan = plan_undo(mask);
            let (rows, n, _, total) = simulate_budget_fit(&plan, budget);
            let cfg = RollbackConfig {
                budget_ms: budget,
                ..RollbackConfig::clean()
            };
            let rep = simulate_rollback(mask, None, &cfg);
            assert_eq!(rep.total_elapsed_ms, total, "budget={budget}");
            let mut i = 0;
            while i < plan.len {
                let step = plan.get(i).expect("plan step");
                let fit = rows.get(i).expect("fit row").outcome;
                let real = rep
                    .record_for(step)
                    .map(|r| r.outcome)
                    .unwrap_or(StepOutcome::HeldStop);
                match fit {
                    FitOutcome::Ran => {
                        assert_eq!(real, StepOutcome::Ok, "budget={budget} step={step:?}")
                    }
                    FitOutcome::SkippedBudget => assert_eq!(
                        real,
                        StepOutcome::SkippedBudget,
                        "budget={budget} step={step:?}"
                    ),
                }
                i += 1;
            }
            assert_eq!(n, plan.len);
        }
    }
}

#[test]
fn combined_handle_spaces_are_disjoint() {
    // 1 root + 73 EVO channels + 3 RAMHT binds + 15 journal bits +
    // 64 engine-alloc seeds = 156 live entries, zero collisions.
    assert_eq!(prove_disjoint_spaces(), Ok(156));
}

#[test]
fn handle_space_collision_rules_by_kind() {
    let mut s = HandleSpace::new();
    let root = s
        .insert(HandleKind::RmObject, 0xC670_0000, NO_PARENT, 0)
        .unwrap();
    // Same kind+value collides.
    assert_eq!(
        s.insert(HandleKind::RmObject, 0xC670_0000, NO_PARENT, 0),
        Err(SpaceError::Collision)
    );
    // Same value, different kind domain: legal (disjoint namespaces).
    assert!(s
        .insert(HandleKind::EngineAlloc, 0xC670_0000, NO_PARENT, 0)
        .is_ok());
    // RAMHT binds collide only within the same chid.
    assert!(s
        .insert(HandleKind::RamhtBind, 0xF000_0000, root as u32, 0)
        .is_ok());
    assert!(s
        .insert(HandleKind::RamhtBind, 0xF000_0000, root as u32, 2)
        .is_ok());
    assert_eq!(
        s.insert(HandleKind::RamhtBind, 0xF000_0000, root as u32, 0),
        Err(SpaceError::Collision)
    );
    // Zero handles rejected outside the journal kind.
    assert_eq!(
        s.insert(HandleKind::EvoChannel, 0, root as u32, 0),
        Err(SpaceError::ZeroHandle)
    );
    assert!(s
        .insert(HandleKind::JournalResource, 0, NO_PARENT, 0)
        .is_ok());
}

#[test]
fn handle_space_free_order_is_child_before_parent() {
    let mut s = HandleSpace::new();
    let root = s
        .insert(HandleKind::RmObject, 0xC670_0000, NO_PARENT, 0)
        .unwrap();
    let core = s
        .insert(HandleKind::EvoChannel, 0xC67D_0000, root as u32, 0)
        .unwrap();
    let win = s
        .insert(HandleKind::EvoChannel, 0xC67E_0002, root as u32, 0)
        .unwrap();
    // Parents cannot be freed over live children.
    assert_eq!(s.free(root), Err(SpaceError::FreeOrder));
    assert_eq!(s.free(core), Ok(()));
    assert_eq!(s.free(root), Err(SpaceError::FreeOrder));
    assert_eq!(s.free(win), Ok(()));
    assert_eq!(s.free(root), Ok(()));
    // Double-free and unknown entries fail closed.
    assert_eq!(s.free(root), Err(SpaceError::FreeOrder));
    assert_eq!(s.free(999), Err(SpaceError::FreeOrder));
}

struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

#[test]
fn property_handle_space_churn_never_collides_live_set() {
    // Seeded churn: every Collission report must name a live shadow
    // entry; every successful free must have no live children; the
    // space contents always equal the shadow exactly.
    for seed in [1u64, 0xBEE5, 0xFEED_F00D] {
        let mut rng = XorShift::new(seed);
        let mut space = HandleSpace::new();
        let root = space
            .insert(HandleKind::RmObject, 0xC670_0000, NO_PARENT, 0)
            .unwrap();
        // Shadow: (space index, kind, value, chid, parent index)
        let mut live: Vec<(usize, HandleKind, u32, u32, u32)> =
            std::vec![(root, HandleKind::RmObject, 0xC670_0000, 0, NO_PARENT)];
        let values = [
            0x1000u32,
            0x2000,
            0xC67D_0000,
            0xC67E_0002,
            0xF000_0000,
            0xFB00_0004,
        ];
        let kinds = [
            HandleKind::EvoChannel,
            HandleKind::RamhtBind,
            HandleKind::EngineAlloc,
            HandleKind::JournalResource,
        ];
        for _ in 0..1024 {
            if rng.below(3) == 0 && !live.is_empty() {
                let at = rng.below(live.len() as u64) as usize;
                let (idx, _, _, _, _) = live[at];
                let has_child = live.iter().any(|e| e.4 as usize == idx);
                match space.free(idx) {
                    Ok(()) => {
                        assert!(!has_child, "freed parent with live child");
                        live.remove(at);
                    }
                    Err(SpaceError::FreeOrder) => {
                        assert!(has_child, "free refused without live child");
                    }
                    Err(e) => panic!("unexpected free error {e:?}"),
                }
            } else {
                let kind = kinds[rng.below(4) as usize];
                let v = values[rng.below(values.len() as u64) as usize];
                let chid = [0u32, 1, 2, 73][rng.below(4) as usize];
                let parent = if rng.below(2) == 0 {
                    root as u32
                } else {
                    NO_PARENT
                };
                // Collides iff a live shadow entry shares the key.
                let expect_collision = live.iter().any(|e| {
                    if matches!(kind, HandleKind::RamhtBind) && matches!(e.1, HandleKind::RamhtBind)
                    {
                        e.2 == v && e.3 == chid
                    } else {
                        e.1 == kind && e.2 == v
                    }
                });
                match space.insert(kind, v, parent, chid) {
                    Ok(idx) => {
                        assert!(!expect_collision, "missed collision {kind:?} {v:#x}");
                        live.push((idx, kind, v, chid, parent));
                    }
                    Err(SpaceError::Collision) => {
                        assert!(expect_collision, "over-reported collision {kind:?} {v:#x}");
                    }
                    Err(SpaceError::ZeroHandle) => {
                        assert_eq!(v, 0);
                    }
                    Err(SpaceError::Full) => {
                        assert_eq!(space.len(), MAX_HANDLE_ENTRIES);
                    }
                    Err(e) => panic!("unexpected insert error {e:?}"),
                }
            }
        }
        // Every shadow-live entry is retrievable with identical fields.
        for (idx, kind, v, chid, parent) in live.iter() {
            let got = space.get(*idx).expect("live entry present");
            assert_eq!(
                (got.kind, got.value, got.chid, got.parent),
                (*kind, *v, *chid, *parent)
            );
        }
    }
}
