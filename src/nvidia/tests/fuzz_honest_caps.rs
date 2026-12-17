//! Deterministic host-only fuzz/invariant sweep for the Tier-0 minimal-honest
//! caps model (`[V]` only; no VM/GPU execution).
//!
//! Invariants from `docs/CAPS_HANDSHAKE_AUDIT.md`:
//! - `FlipCaps` is never zeroed (#153 start constraint) and stays `0x2` only;
//! - every optional wait-inviting cap is masked unless its completion proof is
//!   supplied;
//! - WDK `DXGK_VIDSCHCAPS` dependency rules hold (`NoDmaPatching` requires
//!   `PreemptionAware`; `PreemptionAware` requires `MultiEngineAware`);
//! - `NbAsymetricProcessingNodes` and node metadata admission share one
//!   contiguous table (base 4, extra 4..7 proof-gated);
//! - reserved `DXGK_VIDMMCAPS.DedicatedPagingEngine` bit stays clear.

use nv_win_core::honest_caps_model::constants::{
    SCHED_CAPS_CANCEL_COMMAND_AWARE, SCHED_CAPS_MULTI_ENGINE_AWARE, SCHED_CAPS_NO_DMA_PATCHING,
    SCHED_CAPS_PREEMPTION_AWARE, TIER0_FLIP_CAPS,
};
use nv_win_core::honest_caps_model::nodes::{enumerate_nodes, node_metadata_admitted};
use nv_win_core::honest_caps_model::plan::{
    flip_completion_admitted, flip_wait_has_proven_completion, plan_tier0_caps,
    present_to_hw_queue_verdict,
};
use nv_win_core::honest_caps_model::types::{
    CapsProofs, FlipCompletionEvidence, FlipCompletionObligation, HwQueuePresentVerdict,
};

fn next_lcg(state: &mut u64) -> u32 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    (*state >> 32) as u32
}

#[test]
fn fuzz_honest_caps_invariants_over_proof_space() {
    let mut state = 0x5eed_ca95u64;
    for _ in 0..4096 {
        let a = next_lcg(&mut state);
        let proofs = CapsProofs {
            preempt_round_trip: (a & 1) != 0,
            cancel_command_round_trip: (a & 2) != 0,
            no_dma_patching_consistent: (a & 4) != 0,
            hw_queue_semaphore_fence_advance: (a & 8) != 0,
            flip_completion: match (a >> 4) % 3 {
                0 => FlipCompletionEvidence::None,
                1 => FlipCompletionEvidence::SoftwareTimerTick,
                _ => FlipCompletionEvidence::HardwareVblankProven,
            },
            extra_node_proofs: ((a >> 6) & 0xFF) as u8,
        };
        let plan = plan_tier0_caps(&proofs);
        let caps = plan.caps;

        // FlipCaps never zero and never grows optional bits; #153 constraint.
        assert_eq!(caps.flip_caps, TIER0_FLIP_CAPS);
        assert_eq!(caps.flip_caps, 0x2);
        assert_ne!(caps.flip_caps, 0);
        assert_eq!(caps.max_queued_flip_on_vsync, 1);
        assert_eq!(caps.presentation_caps, 0);
        assert_eq!(caps.max_hw_queued_flips, 0);

        // No unproven wait-inviting scheduling bit appears.
        assert_ne!(caps.scheduling_caps & SCHED_CAPS_MULTI_ENGINE_AWARE, 0);
        assert_eq!(
            (caps.scheduling_caps & SCHED_CAPS_PREEMPTION_AWARE) != 0,
            proofs.preempt_round_trip
        );
        if (caps.scheduling_caps & SCHED_CAPS_NO_DMA_PATCHING) != 0 {
            assert_ne!(caps.scheduling_caps & SCHED_CAPS_PREEMPTION_AWARE, 0);
        }
        assert_eq!(
            (caps.scheduling_caps & SCHED_CAPS_CANCEL_COMMAND_AWARE) != 0,
            proofs.cancel_command_round_trip
        );
        assert_eq!(
            caps.graphics_preemption_granularity != 0,
            proofs.preempt_round_trip
        );
        assert_eq!(
            caps.compute_preemption_granularity != 0,
            proofs.preempt_round_trip
        );

        // Memory caps always clear the reserved bit and keep the GpuMmu model.
        assert_eq!(caps.memory_management_caps, 0x60);
        assert_eq!(caps.memory_management_caps & 0x2, 0);
        assert_eq!(caps.paging_node, 2);
        assert_eq!(caps.wddm_version, 0x2600);

        // Node table count and admission are one contiguous prefix.
        let nodes = enumerate_nodes(&proofs);
        assert_eq!(plan.nodes, nodes);
        assert_eq!(
            caps.nb_asymmetric_processing_nodes,
            nodes.nb_asymmetric_processing_nodes
        );
        assert!((4..=8).contains(&nodes.nb_asymmetric_processing_nodes));
        assert_eq!(
            nodes.admitted_mask,
            ((1u16 << nodes.nb_asymmetric_processing_nodes) - 1)
        );
        for ordinal in 0..8u32 {
            assert_eq!(
                nodes.admits_ordinal(ordinal),
                ordinal < nodes.nb_asymmetric_processing_nodes
            );
            assert_eq!(
                node_metadata_admitted(&proofs, ordinal),
                nodes.admits_ordinal(ordinal)
            );
        }

        // Flip/queue decisions only track accepted proofs.
        assert_eq!(
            flip_completion_admitted(proofs.flip_completion),
            proofs.flip_completion == FlipCompletionEvidence::HardwareVblankProven
        );
        let flip_proven =
            plan.flip_obligation == FlipCompletionObligation::AdmittedWithProvenHardwareVblank;
        assert_eq!(
            flip_proven,
            proofs.flip_completion == FlipCompletionEvidence::HardwareVblankProven
        );
        assert_eq!(flip_wait_has_proven_completion(&plan), flip_proven);
        assert_eq!(
            plan.hw_queue_use_admitted,
            proofs.hw_queue_semaphore_fence_advance
        );
        assert_eq!(
            plan.present_to_hw_queue,
            present_to_hw_queue_verdict(&proofs)
        );
        assert_eq!(
            plan.present_to_hw_queue == HwQueuePresentVerdict::CompleteViaProvenGate,
            proofs.hw_queue_semaphore_fence_advance
        );

        // Zero overclaims remain zero.
        assert_eq!(caps.gamma_ramp_or_color_transform_caps, 0);
        assert!(!caps.support_direct_flip);
        assert!(!caps.support_multi_plane_overlay);
        assert_eq!(caps.max_overlay_planes, 0);
        assert!(!caps.support_multi_plane_overlay_immediate_flip);
        assert_eq!(caps.max_queued_multi_plane_overlay_flip_vsync, 0);
        assert_eq!(caps.misc_caps, 0);

        // Determinism.
        assert_eq!(plan, plan_tier0_caps(&proofs));
    }
}
