//! Property tests for the AUX-only planner (`[A]` vectors, no VM/HW).
//! Every test proves one gate-4a rule: AUX-only by construction, bounded
//! retries, VS/PE fallback coverage, fail-closed plans, forward-only
//! fallback walk, capped timeouts, determinism.

use super::super::dp_link_model::{LinkRate, AUX_RD_INTERVAL_US};
use super::super::dp_train_sequence::LinkCaps;
use super::{
    audit_aux_only, dp_aux_train_sequence, encode_aux_plan, next_aux_fallback_from,
    validate_aux_plan, AuxFallbackTarget, AuxTrainInputs, AuxTrainPlan, AuxTrainStep, TrainError,
    MAX_AUX_ATTEMPTS, MAX_AUX_TRAIN_STEPS,
};

fn inputs(pclk: u32, bpp: u32, rate: LinkRate, lanes: u8) -> AuxTrainInputs {
    AuxTrainInputs {
        pixel_clock_khz: pclk,
        bpp,
        caps: LinkCaps {
            max_rate: rate,
            max_lanes: lanes,
            fec: false,
        },
    }
}

fn count_step(plan: &AuxTrainPlan, pred: fn(&AuxTrainStep) -> bool) -> usize {
    let mut n = 0;
    let mut i = 0;
    while i < plan.len {
        match plan.steps.get(i) {
            Some(Some(s)) if pred(s) => n += 1,
            _ => {}
        }
        i += 1;
    }
    n
}

#[test]
fn aux_only_by_construction_over_input_matrix() {
    // [A] Rate x lanes x mode matrix, feasible and impossible: every
    // emitted plan audits AUX-only, and no plan carries RM identifiers
    // (the inputs have no fields that could address one).
    let rates = [LinkRate::Rbr, LinkRate::Hbr, LinkRate::Hbr2, LinkRate::Hbr3];
    let mut ri = 0;
    while ri < rates.len() {
        let mut li = 0;
        while li < 3 {
            let lanes = [1u8, 2, 4][li];
            let mut pi = 0;
            while pi < 4 {
                let (pclk, bpp) = [
                    (148_500u32, 24u32),
                    (594_000, 24),
                    (800_000, 24),
                    (9_000_000, 30),
                ][pi];
                let plan = dp_aux_train_sequence(&inputs(pclk, bpp, rates[ri], lanes)).unwrap();
                assert!(audit_aux_only(&plan));
                assert!(validate_aux_plan(&plan).is_ok());
                pi += 1;
            }
            li += 1;
        }
        ri += 1;
    }
}

#[test]
fn retries_bounded_and_fallback_covers_vs_pe() {
    // [A] 1080p60 against full caps: bounded ladder, bounded rounds per
    // phase, full VS ramp in CR and full PE ramp in EQ on attempt one.
    let plan = dp_aux_train_sequence(&inputs(148_500, 24, LinkRate::Hbr3, 4)).unwrap();
    assert!(plan.attempts >= 1 && plan.attempts <= MAX_AUX_ATTEMPTS as u8);
    assert!(plan.len <= MAX_AUX_TRAIN_STEPS);
    // Eight lane-set programs per attempt (4 CR + 4 EQ); the CR/EQ shapes
    // overlap on round 0 (pe 0) and round 3 (vs 3), so the total is the
    // exact count and the ramps are verified positionally below.
    let is_lane_set = |s: &AuxTrainStep| matches!(s, AuxTrainStep::WriteLaneSetAll { .. });
    assert_eq!(count_step(&plan, is_lane_set) as u8, 8 * plan.attempts);
    // CR VS covers 0..=3 and EQ PE covers 0..=3 on the first attempt.
    let mut vs_seen = [false; 4];
    let mut pe_seen = [false; 4];
    let mut i = 0;
    let mut cr_done = 0u8;
    while i < plan.len && cr_done == 0 {
        match plan.steps.get(i) {
            Some(Some(AuxTrainStep::WriteLaneSetAll { vs, pe })) if *pe == 0 => {
                if let Some(slot) = vs_seen.get_mut(*vs as usize) {
                    *slot = true;
                }
            }
            Some(Some(AuxTrainStep::WritePattern { tps: 2 })) => cr_done = 1,
            _ => {}
        }
        i += 1;
    }
    let mut j = 0;
    while j < 4 {
        assert!(vs_seen[j]);
        j += 1;
    }
    while i < plan.len {
        match plan.steps.get(i) {
            Some(Some(AuxTrainStep::WriteLaneSetAll { vs: 3, pe })) => {
                if let Some(slot) = pe_seen.get_mut(*pe as usize) {
                    *slot = true;
                }
            }
            Some(Some(AuxTrainStep::ExpectTrained { .. })) => break,
            _ => {}
        }
        i += 1;
    }
    j = 0;
    while j < 4 {
        assert!(pe_seen[j]);
        j += 1;
    }
}

#[test]
fn impossible_mode_fails_closed() {
    // [A] Nothing can carry the mode: fail-closed [ReadCaps, Abort] with
    // zero attempts and no link-config write anywhere.
    let plan = dp_aux_train_sequence(&inputs(9_000_000, 30, LinkRate::Hbr3, 4)).unwrap();
    assert_eq!(plan.attempts, 0);
    assert_eq!(plan.len, 2);
    assert!(audit_aux_only(&plan));
    assert!(validate_aux_plan(&plan).is_ok());
    assert_eq!(
        count_step(&plan, |s| matches!(
            s,
            AuxTrainStep::WriteLinkBw { .. } | AuxTrainStep::WriteLaneCount { .. }
        )),
        0
    );
    assert!(matches!(plan.steps.get(1), Some(Some(AuxTrainStep::Abort))));
}

#[test]
fn fallback_walk_terminates_at_abort() {
    // [A] From every step index, the fallback walk moves strictly forward
    // and ends at terminal Abort (provably terminating: no back edges).
    let plan = dp_aux_train_sequence(&inputs(594_000, 24, LinkRate::Hbr3, 4)).unwrap();
    let mut pc = 0;
    let mut hops = 0u32;
    while let AuxFallbackTarget::Step(i) = next_aux_fallback_from(&plan, pc) {
        assert!(i > pc);
        pc = i;
        hops += 1;
        assert!(hops <= plan.len as u32 + 1);
    }
    // Past-the-end lookup also fails closed.
    assert_eq!(
        next_aux_fallback_from(&plan, plan.len + 8),
        AuxFallbackTarget::Abort
    );
}

#[test]
fn reads_carry_capped_timeouts() {
    // [A] Every status/adjust read carries exactly one
    // TRAINING_AUX_RD_INTERVAL timeout: bounded waits, fail-closed expiry
    // handled by the KMD seeking the plan's Fallback edge.
    let plan = dp_aux_train_sequence(&inputs(148_500, 24, LinkRate::Hbr3, 4)).unwrap();
    let mut n = 0;
    let mut i = 0;
    while i < plan.len {
        match plan.steps.get(i) {
            Some(Some(AuxTrainStep::ReadStatus { timeout_us }))
            | Some(Some(AuxTrainStep::ReadAdjust { timeout_us })) => {
                assert_eq!(*timeout_us, AUX_RD_INTERVAL_US);
                assert!(*timeout_us > 0);
                n += 1;
            }
            _ => {}
        }
        i += 1;
    }
    assert!(n > 0);
    // Two reads (status + adjust) per round, eight rounds per attempt.
    assert_eq!(n as u8, 16 * plan.attempts);
}

#[test]
fn plans_are_deterministic() {
    // [A] Same inputs, byte-identical encoding across builds.
    let run = |pclk: u32| {
        let plan = dp_aux_train_sequence(&inputs(pclk, 24, LinkRate::Hbr3, 4)).unwrap();
        let mut out = [0u8; 4096];
        let n = encode_aux_plan(&plan, &mut out);
        // The whole plan must fit: truncation would hide divergence.
        assert!(n < out.len());
        (n, out)
    };
    let (na, ea) = run(148_500);
    let (nb, eb) = run(148_500);
    assert_eq!(na, nb);
    assert!(na > 0);
    let mut i = 0;
    while i < na {
        assert_eq!(ea[i], eb[i]);
        i += 1;
    }
    // A distinct mode gives a byte-distinct plan (length or content).
    let (nc, ec) = run(594_000);
    let mut diff = nc != na;
    i = 0;
    while i < na && i < nc {
        if ea[i] != ec[i] {
            diff = true;
        }
        i += 1;
    }
    assert!(diff);
}

#[test]
fn malformed_plans_rejected() {
    // [A] Empty, unterminated, and branch-corrupted plans fail validation;
    // bad lane counts fail at build.
    assert_eq!(
        validate_aux_plan(&AuxTrainPlan::empty()).unwrap_err(),
        TrainError::BadShape
    );
    let mut unterminated = dp_aux_train_sequence(&inputs(148_500, 24, LinkRate::Hbr3, 4)).unwrap();
    unterminated.len -= 1;
    assert_eq!(
        validate_aux_plan(&unterminated).unwrap_err(),
        TrainError::BadShape
    );
    assert_eq!(
        dp_aux_train_sequence(&inputs(148_500, 24, LinkRate::Hbr3, 3)).unwrap_err(),
        TrainError::BadLanes
    );
}

#[test]
fn ladder_prefers_minimal_then_falls_back() {
    // [A] 1080p60 starts at the minimal sufficient link (HBR2 x1) and the
    // fallback ladder is strictly easier at every edge.
    use super::super::dp_link_model::available_mbps;
    let plan = dp_aux_train_sequence(&inputs(148_500, 24, LinkRate::Hbr3, 4)).unwrap();
    let mut cfgs = [(LinkRate::Rbr, 0u8); 8];
    let mut n = 0usize;
    let mut i = 0;
    while i < plan.len {
        if let Some(Some(AuxTrainStep::WriteLinkBw { rate })) = plan.steps.get(i) {
            if let Some(Some(AuxTrainStep::WriteLaneCount { lanes })) = plan.steps.get(i + 1) {
                if n < cfgs.len() {
                    match cfgs.get_mut(n) {
                        Some(slot) => *slot = (*rate, *lanes),
                        None => break,
                    }
                    n += 1;
                }
            }
        }
        i += 1;
    }
    assert_eq!(n, plan.attempts as usize);
    assert_eq!(cfgs[0], (LinkRate::Hbr2, 1));
    let mut k = 1;
    while k < n {
        let (pr, pl) = cfgs[k - 1];
        let (r, l) = cfgs[k];
        assert!(available_mbps(r, l) < available_mbps(pr, pl));
        k += 1;
    }
}
