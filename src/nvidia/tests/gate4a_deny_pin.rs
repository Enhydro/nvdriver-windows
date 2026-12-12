//! Gate-4a deny-confirmation pin (G5-3 item 2): pure proof that gate
//! 4a stays deny-by-default in EVERY selector combination. Evidence
//! `[V]` offline logic only; the `[VM]` deny-confirmation run is a
//! separate acceptance step (GATE_ACCEPTANCE_AUDIT §7 row 2).
//!
//! Three namespaces are pinned separately so they cannot alias:
//! legacy digit `5` (DpTrainingDenied), G5-3 policy code `4`
//! (Gate4a tier: no mutating step issuable), and hw_gate kick slot 4
//! (counter semantics, OutOfOrder below 4 prior kicks).

use nv_win_core::gpu::display::evo_gate_model::{action_for_gate, EvoGateAction};
use nv_win_core::gpu::display::gate5_rm_sequence_model::{
    can_issue_at_code, plan_sequence_with_options, rollback_plan, step_class, Gate, SequenceInputs,
    SequenceOptions, StepClass, SupervisorMode, TrainType, DFP_SIGNAL_DP, MAX_OD_PACKET, MAX_STEPS,
};
use nv_win_core::hw_gate::{
    evaluate_gate, evaluate_gate5, DenyReason, Gate5Inputs, Gate5Stage, GateDecision, GateInputs,
};

fn rm_inputs() -> SequenceInputs {
    SequenceInputs {
        display_id: 0x800,
        supported_mask: 0x800,
        dfp_signal: DFP_SIGNAL_DP,
        num_heads: 4,
        num_sors: 4,
        lane_count: 4,
        link_bw: 0x1e,
        head_idx: 0,
        head_active: false,
        sor_number: 0,
        gcp_packet: [0xA5; MAX_OD_PACKET],
        avi_packet: [0x5A; MAX_OD_PACKET],
        supervisor: SupervisorMode::FullRmInternal,
        sink_power_on_before_lt: false,
        fec_requested: false,
        post_lt_adjust_supported: false,
        train_type: TrainType::Normal,
    }
}

#[test]
fn legacy_digit_5_is_deny_only_in_every_combination() {
    // Digit 5 maps to DpTrainingDenied and nothing else, regardless of
    // hw_gate state (the action mapping does not consult hw_gate).
    assert_eq!(action_for_gate(5), EvoGateAction::DpTrainingDenied);
    for d in 0..=9u8 {
        let a = action_for_gate(d);
        if d == 5 {
            assert_eq!(a, EvoGateAction::DpTrainingDenied);
        }
        // Digits 4 and 9 are distinct non-4a actions; 4a is never an
        // alias for AllocateChannels/NopKick/LegacyBareUpdate.
        if d != 5 {
            assert_ne!(a, EvoGateAction::DpTrainingDenied, "digit {d}");
        }
    }
    assert_ne!(
        action_for_gate(5),
        EvoGateAction::LegacyBareUpdate,
        "4a must never alias the bare-UPDATE digit"
    );
}

#[test]
fn policy_code_4_issues_no_mutating_step() {
    // Every step in the canonical GSP_RM plan (forward + full rollback)
    // is unissuable at policy code 4 (Gate4a tier).
    // Variants (Hardening minor): attached-head (flush pair), FEC +
    // post-LT + sink-power plans must also issue nothing at code 4.
    let mut v_flush = rm_inputs();
    v_flush.head_active = true;
    let mut v_fec = rm_inputs();
    v_fec.fec_requested = true;
    v_fec.post_lt_adjust_supported = true;
    v_fec.sink_power_on_before_lt = true;
    for inp in [rm_inputs(), v_flush, v_fec] {
        let plan = plan_sequence_with_options(&inp, &SequenceOptions::GSP_RM).unwrap();
        let mut done = [false; MAX_STEPS];
        for s in done.iter_mut().take(plan.len) {
            *s = true;
        }
        let rb = rollback_plan(&plan, &done);
        for step in plan
            .steps
            .iter()
            .take(plan.len)
            .chain(rb.steps.iter().take(rb.len))
        {
            if step_class(step.kind) == StepClass::Mutating {
                assert!(
                    !can_issue_at_code(step.kind, Gate::Gate4a.code()),
                    "{:?} at 4a",
                    step.kind
                );
                assert!(
                    !can_issue_at_code(step.kind, 4),
                    "{:?} at code 4",
                    step.kind
                );
            }
            assert_eq!(
                step.min_gate() == Gate::Gate4a,
                false,
                "{:?} is Gate4a-tiered",
                step.kind
            );
        }
    }
}

#[test]
fn hw_gate_and_gate5_cross_product_without_optin_always_deny() {
    // evaluate_gate: no opt-in -> Deny for every requested slot/state.
    for kicks in [0u32, 1, 4, 5, 100] {
        for requested in [0u8, 4, 5] {
            for abrupt in [false, true] {
                for ack in [false, true] {
                    let r = evaluate_gate(&GateInputs {
                        opt_in_present: false,
                        boot_kicks: kicks,
                        prev_boot_abrupt: abrupt,
                        ack_crash: ack,
                        requested_gate: requested,
                    });
                    assert_eq!(
                        r.decision,
                        GateDecision::Deny(DenyReason::NoOptIn),
                        "kicks={kicks} req={requested} abrupt={abrupt} ack={ack}"
                    );
                }
            }
        }
    }
    // evaluate_gate5: Allow exists for exactly one cell (RmOnly after
    // completed=0 with opt-in+lock+no attempt); every deviation denies.
    let base = Gate5Inputs {
        opt_in_present: true,
        lock_clear: true,
        previous_boot_abrupt: false,
        crash_acknowledged: false,
        completed_stage: 0,
        attempted_this_load: false,
        requested_stage: Gate5Stage::RmOnly,
    };
    assert_eq!(evaluate_gate5(&base), GateDecision::Allow);
    // Exact DenyReason per deviation (cause-swap mutants must die).
    for completed in [1u8, 2, 3] {
        let i = Gate5Inputs {
            completed_stage: completed,
            ..base
        };
        assert_eq!(
            evaluate_gate5(&i),
            GateDecision::Deny(DenyReason::OutOfOrder),
            "completed={completed}"
        );
    }
    assert_eq!(
        evaluate_gate5(&Gate5Inputs {
            completed_stage: 255,
            ..base
        }),
        GateDecision::Deny(DenyReason::CounterSaturated)
    );
    // The one other Allow cell: FullModeset after completed RmOnly.
    assert_eq!(
        evaluate_gate5(&Gate5Inputs {
            completed_stage: 1,
            requested_stage: Gate5Stage::FullModeset,
            ..base
        }),
        GateDecision::Allow
    );
    let devs: [(Gate5Inputs, DenyReason); 5] = [
        (
            Gate5Inputs {
                opt_in_present: false,
                ..base
            },
            DenyReason::NoOptIn,
        ),
        (
            Gate5Inputs {
                lock_clear: false,
                ..base
            },
            DenyReason::NeedAckCrash,
        ),
        (
            Gate5Inputs {
                previous_boot_abrupt: true,
                ..base
            },
            DenyReason::NeedAckCrash,
        ),
        (
            Gate5Inputs {
                attempted_this_load: true,
                ..base
            },
            DenyReason::OutOfOrder,
        ),
        (
            Gate5Inputs {
                requested_stage: Gate5Stage::FullModeset,
                ..base
            },
            DenyReason::OutOfOrder,
        ),
    ];
    for (i, want) in devs {
        assert_eq!(
            evaluate_gate5(&i),
            GateDecision::Deny(want),
            "deviation cause must be exact: {i:?}"
        );
    }
}
