//! Host-only unit tests for the Tier-0 minimal-honest caps model (`[V]`).

use super::constants::*;
use super::nodes::*;
use super::plan::*;
use super::types::*;

fn proofs_with(f: impl FnOnce(&mut CapsProofs)) -> CapsProofs {
    let mut proofs = CapsProofs::NONE;
    f(&mut proofs);
    proofs
}

#[test]
fn tier0_default_caps_pins_honest_values() {
    let plan = plan_tier0_caps(&CapsProofs::NONE);
    let caps = plan.caps;

    // Keep fields from the minimal-honest plan (`docs/CAPS_HANDSHAKE_AUDIT.md`).
    assert_eq!(caps.wddm_version, 0x2600);
    assert_eq!(caps.max_queued_flip_on_vsync, 1);
    assert_eq!(caps.flip_caps, 0x2);
    assert_ne!(caps.flip_caps, 0);
    assert_eq!(caps.presentation_caps, 0);
    assert_eq!(caps.nb_asymmetric_processing_nodes, 4);
    assert_eq!(caps.scheduling_caps, 0x01);
    assert_eq!(caps.memory_management_caps, 0x60);
    assert_eq!(caps.paging_node, 2);
    assert!(caps.support_non_vga);
    assert!(caps.support_surprise_removal);

    // Baseline geometry/misc fields preserved.
    assert_eq!(caps.highest_acceptable_address, 0x0000_FFFF_FFFF_FFFF);
    assert_eq!(caps.max_allocation_list_slot_id, 0x1000);
    assert_eq!(caps.aperture_segment_commit_limit, 0x0000_0002_0000_0000);
    assert_eq!(caps.max_pointer_width, 64);
    assert_eq!(caps.max_pointer_height, 64);
    assert_eq!(caps.pointer_caps, 0x3);

    // Unproven waits/overclaims are masked.
    assert!(!plan.preemption_aware_admitted);
    assert!(!plan.cancel_command_aware_admitted);
    assert!(!plan.no_dma_patching_admitted);
    assert_eq!(
        caps.graphics_preemption_granularity,
        GRAPHICS_PREEMPTION_NONE
    );
    assert_eq!(caps.compute_preemption_granularity, COMPUTE_PREEMPTION_NONE);
    assert_eq!(plan.nodes.nb_asymmetric_processing_nodes, 4);
    assert_eq!(plan.nodes.admitted_mask, 0x000F);
    assert_eq!(
        plan.flip_obligation,
        FlipCompletionObligation::AdvertisedButUnproven
    );
    assert!(!flip_wait_has_proven_completion(&plan));
    assert!(!plan.hw_queue_use_admitted);
    assert_eq!(plan.present_to_hw_queue, HwQueuePresentVerdict::Refuse);
    assert_eq!(caps.max_hw_queued_flips, 0);
    assert_eq!(caps.gamma_ramp_or_color_transform_caps, 0);
    assert!(!caps.support_direct_flip);
    assert!(!caps.support_multi_plane_overlay);
    assert_eq!(caps.max_overlay_planes, 0);
    assert!(!caps.support_multi_plane_overlay_immediate_flip);
    assert_eq!(caps.max_queued_multi_plane_overlay_flip_vsync, 0);
    assert_eq!(caps.misc_caps, 0);
}

#[test]
fn flip_caps_never_zero_and_software_timer_is_not_proof() {
    for evidence in [
        FlipCompletionEvidence::None,
        FlipCompletionEvidence::SoftwareTimerTick,
        FlipCompletionEvidence::HardwareVblankProven,
    ] {
        let proofs = proofs_with(|p| p.flip_completion = evidence);
        let plan = plan_tier0_caps(&proofs);
        assert_eq!(plan.caps.flip_caps, TIER0_FLIP_CAPS);
        assert_ne!(plan.caps.flip_caps & FLIP_CAP_FLIP_ON_VSYNC_MMIO, 0);
        assert_eq!(
            plan.caps.flip_caps & !FLIP_CAP_FLIP_ON_VSYNC_MMIO,
            0,
            "no FlipImmediate/FlipIndependent/extra flip bit"
        );
        assert_eq!(plan.caps.max_queued_flip_on_vsync, 1);
    }

    let software = proofs_with(|p| {
        p.flip_completion = FlipCompletionEvidence::SoftwareTimerTick;
    });
    let plan = plan_tier0_caps(&software);
    assert!(!flip_completion_admitted(
        FlipCompletionEvidence::SoftwareTimerTick
    ));
    assert_eq!(
        plan.flip_obligation,
        FlipCompletionObligation::AdvertisedButUnproven
    );
    assert!(!flip_wait_has_proven_completion(&plan));

    let hardware = proofs_with(|p| {
        p.flip_completion = FlipCompletionEvidence::HardwareVblankProven;
    });
    let plan = plan_tier0_caps(&hardware);
    assert!(flip_completion_admitted(
        FlipCompletionEvidence::HardwareVblankProven
    ));
    assert_eq!(
        plan.flip_obligation,
        FlipCompletionObligation::AdmittedWithProvenHardwareVblank
    );
    assert!(flip_wait_has_proven_completion(&plan));
    // Completion proof does not add any optional flip capability.
    assert_eq!(plan.caps.flip_caps, 0x2);
}

#[test]
fn preemption_aware_is_proof_gated_with_public_granularity_values() {
    let unproven = plan_tier0_caps(&CapsProofs::NONE);
    assert_eq!(
        unproven.caps.scheduling_caps & SCHED_CAPS_PREEMPTION_AWARE,
        0
    );
    assert_eq!(unproven.caps.graphics_preemption_granularity, 0);
    assert_eq!(unproven.caps.compute_preemption_granularity, 0);

    let proven = plan_tier0_caps(&proofs_with(|p| p.preempt_round_trip = true));
    assert!(proven.preemption_aware_admitted);
    assert_eq!(
        proven.caps.scheduling_caps,
        SCHED_CAPS_MULTI_ENGINE_AWARE | SCHED_CAPS_PREEMPTION_AWARE
    );
    assert_eq!(proven.caps.scheduling_caps, 0x05);
    assert_eq!(
        proven.caps.graphics_preemption_granularity,
        GRAPHICS_PREEMPTION_DMA_BUFFER_BOUNDARY
    );
    assert_eq!(
        proven.caps.compute_preemption_granularity,
        COMPUTE_PREEMPTION_DMA_BUFFER_BOUNDARY
    );
    // NoDmaPatching still needs its own consistency proof.
    assert_eq!(proven.caps.scheduling_caps & SCHED_CAPS_NO_DMA_PATCHING, 0);
    assert!(!proven.no_dma_patching_admitted);
}

#[test]
fn no_dma_patching_requires_preemption_aware_per_wdk_init_rule() {
    // Public DXGK_VIDSCHCAPS: NoDmaPatching=1 without PreemptionAware=1 halts
    // driver initialization, so the dependency must coerce bit 3 clear.
    let alone = plan_tier0_caps(&proofs_with(|p| p.no_dma_patching_consistent = true));
    assert_eq!(alone.caps.scheduling_caps, SCHED_CAPS_MULTI_ENGINE_AWARE);
    assert_eq!(alone.caps.scheduling_caps & SCHED_CAPS_NO_DMA_PATCHING, 0);
    assert!(!alone.no_dma_patching_admitted);

    let both = plan_tier0_caps(&proofs_with(|p| {
        p.preempt_round_trip = true;
        p.no_dma_patching_consistent = true;
    }));
    assert_eq!(
        both.caps.scheduling_caps,
        SCHED_CAPS_MULTI_ENGINE_AWARE | SCHED_CAPS_PREEMPTION_AWARE | SCHED_CAPS_NO_DMA_PATCHING
    );
    assert_eq!(both.caps.scheduling_caps, 0x0D);
    assert!(both.no_dma_patching_admitted);

    // 0x1d is recovered only when every proof is present.
    let all = plan_tier0_caps(&proofs_with(|p| {
        p.preempt_round_trip = true;
        p.cancel_command_round_trip = true;
        p.no_dma_patching_consistent = true;
    }));
    assert_eq!(all.caps.scheduling_caps, 0x1D);
    assert!(all.preemption_aware_admitted);
    assert!(all.cancel_command_aware_admitted);
    assert!(all.no_dma_patching_admitted);
}

#[test]
fn cancel_command_aware_is_proof_gated_and_needs_multi_engine_aware() {
    let cancel = plan_tier0_caps(&proofs_with(|p| p.cancel_command_round_trip = true));
    assert_eq!(
        cancel.caps.scheduling_caps,
        SCHED_CAPS_MULTI_ENGINE_AWARE | SCHED_CAPS_CANCEL_COMMAND_AWARE
    );
    assert!(cancel.cancel_command_aware_admitted);
}

#[test]
fn hw_queue_and_present_to_hw_queue_require_semaphore_proof() {
    let unproven = CapsProofs::NONE;
    assert_eq!(
        present_to_hw_queue_verdict(&unproven),
        HwQueuePresentVerdict::Refuse
    );
    let plan = plan_tier0_caps(&unproven);
    assert!(!plan.hw_queue_use_admitted);
    assert_eq!(plan.present_to_hw_queue, HwQueuePresentVerdict::Refuse);
    assert_eq!(plan.caps.max_hw_queued_flips, 0);
    assert_eq!(
        plan.caps.scheduling_caps & SCHED_CAPS_HW_QUEUE_PACKET_CAP_MASK,
        0
    );

    let proven = proofs_with(|p| p.hw_queue_semaphore_fence_advance = true);
    assert_eq!(
        present_to_hw_queue_verdict(&proven),
        HwQueuePresentVerdict::CompleteViaProvenGate
    );
    let plan = plan_tier0_caps(&proven);
    assert!(plan.hw_queue_use_admitted);
    assert_eq!(
        plan.present_to_hw_queue,
        HwQueuePresentVerdict::CompleteViaProvenGate
    );
    // Hardware flip queue stays off even with hw-queue fence proof.
    assert_eq!(plan.caps.max_hw_queued_flips, 0);
}

#[test]
fn extra_nodes_are_gated_and_admitted_only_as_contiguous_prefix() {
    let base = plan_tier0_caps(&CapsProofs::NONE);
    assert_eq!(base.nodes.nb_asymmetric_processing_nodes, 4);
    assert_eq!(base.nodes.admitted_mask, 0x000F);
    for ordinal in 0..8 {
        assert_eq!(base.nodes.admits_ordinal(ordinal), ordinal < 4);
        assert_eq!(
            node_metadata_admitted(&CapsProofs::NONE, ordinal),
            ordinal < 4
        );
    }

    // Proving ordinal 5 without 4 must not create a gap or bump count.
    let gap = plan_tier0_caps(&proofs_with(|p| {
        p.extra_node_proofs = extra_node_proof_bit(5)
    }));
    assert_eq!(gap.nodes.nb_asymmetric_processing_nodes, 4);
    assert_eq!(gap.nodes.admitted_mask, 0x000F);
    assert!(!gap.nodes.admits_ordinal(5));

    let p4 = plan_tier0_caps(&proofs_with(|p| {
        p.extra_node_proofs = extra_node_proof_bit(4)
    }));
    assert_eq!(p4.nodes.nb_asymmetric_processing_nodes, 5);
    assert_eq!(p4.nodes.admitted_mask, 0x001F);
    assert!(p4.nodes.admits_ordinal(4));
    assert!(!p4.nodes.admits_ordinal(5));

    let p5 = plan_tier0_caps(&proofs_with(|p| {
        p.extra_node_proofs = extra_node_proof_bit(4) | extra_node_proof_bit(5);
    }));
    assert_eq!(p5.nodes.nb_asymmetric_processing_nodes, 6);
    assert_eq!(p5.nodes.admitted_mask, 0x003F);

    let all = plan_tier0_caps(&proofs_with(|p| p.extra_node_proofs = 0xF0));
    assert_eq!(all.nodes.nb_asymmetric_processing_nodes, 8);
    assert_eq!(all.nodes.admitted_mask, 0x00FF);
    assert_eq!(all.caps.nb_asymmetric_processing_nodes, 8);

    for ordinal in 0..4 {
        assert_eq!(extra_node_proof_bit(ordinal), 0);
    }
    assert_eq!(extra_node_proof_bit(4), 1 << 4);
    assert_eq!(extra_node_proof_bit(7), 1 << 7);
    assert_eq!(extra_node_proof_bit(8), 0);
    assert_eq!(extra_node_proof_bit(u32::MAX), 0);
}

#[test]
fn proof_surface_keeps_invariants_and_reserved_bits_clear() {
    for bits in 0u16..=1023 {
        let proofs = CapsProofs {
            preempt_round_trip: (bits & 1) != 0,
            cancel_command_round_trip: (bits & 2) != 0,
            no_dma_patching_consistent: (bits & 4) != 0,
            hw_queue_semaphore_fence_advance: (bits & 8) != 0,
            flip_completion: match (bits >> 4) % 3 {
                0 => FlipCompletionEvidence::None,
                1 => FlipCompletionEvidence::SoftwareTimerTick,
                _ => FlipCompletionEvidence::HardwareVblankProven,
            },
            extra_node_proofs: ((bits >> 5) & 0x0F) as u8,
        };
        let first = plan_tier0_caps(&proofs);
        let second = plan_tier0_caps(&proofs);
        assert_eq!(first, second);
        assert_eq!(first.caps.wddm_version, 0x2600);

        // FlipCaps never zero and no optional flip bits appear.
        assert_eq!(first.caps.flip_caps, 0x2);
        assert_eq!(first.caps.max_queued_flip_on_vsync, 1);
        assert_eq!(first.caps.presentation_caps, 0);

        // WDK scheduling dependency rules.
        let sc = first.caps.scheduling_caps;
        assert_ne!(sc & SCHED_CAPS_MULTI_ENGINE_AWARE, 0);
        assert_eq!(
            (sc & SCHED_CAPS_PREEMPTION_AWARE) != 0,
            proofs.preempt_round_trip
        );
        if (sc & SCHED_CAPS_NO_DMA_PATCHING) != 0 {
            assert_ne!(sc & SCHED_CAPS_PREEMPTION_AWARE, 0);
            assert_ne!(sc & SCHED_CAPS_MULTI_ENGINE_AWARE, 0);
        }
        assert_eq!(
            first.no_dma_patching_admitted,
            (sc & SCHED_CAPS_NO_DMA_PATCHING) != 0
        );
        assert_eq!(
            first.caps.graphics_preemption_granularity != 0,
            proofs.preempt_round_trip
        );
        assert_eq!(
            first.caps.compute_preemption_granularity != 0,
            proofs.preempt_round_trip
        );
        assert_eq!(sc & SCHED_CAPS_VSYNC_POWER_SAVE_AWARE, 0);
        assert_eq!(sc & SCHED_CAPS_NO_64BIT_ATOMICS, 0);
        assert_eq!(sc & SCHED_CAPS_LOW_IRQL_PREEMPT_COMMAND, 0);
        assert_eq!(sc & SCHED_CAPS_HW_QUEUE_PACKET_CAP_MASK, 0);
        assert_eq!(sc & SCHED_CAPS_NATIVE_GPU_FENCE, 0);
        assert_eq!(sc & SCHED_CAPS_OPTIMIZED_NATIVE_FENCE_SIGNALED_INTERRUPT, 0);
        assert_eq!(
            sc & !(SCHED_CAPS_MULTI_ENGINE_AWARE
                | SCHED_CAPS_PREEMPTION_AWARE
                | SCHED_CAPS_NO_DMA_PATCHING
                | SCHED_CAPS_CANCEL_COMMAND_AWARE),
            0
        );

        // Memory caps always clear reserved bits and keep the GpuMmu model.
        let mm = first.caps.memory_management_caps;
        assert_eq!(mm, 0x60);
        assert_eq!(mm & MEM_CAPS_DEDICATED_PAGING_ENGINE_RESERVED, 0);
        assert_eq!(mm & MEM_CAPS_PAGING_ENGINE_CAN_SWIZZLE_RESERVED, 0);
        assert_ne!(mm & MEM_CAPS_VIRTUAL_ADDRESSING_SUPPORTED, 0);
        assert_ne!(mm & MEM_CAPS_GPU_MMU_SUPPORTED, 0);
        assert_eq!(mm & MEM_CAPS_IO_MMU_SUPPORTED, 0);
        assert_eq!(first.caps.paging_node, 2);

        // One contiguous 4..=8 node prefix shared by count and metadata.
        let n = first.nodes.nb_asymmetric_processing_nodes;
        assert!((4..=8).contains(&n));
        assert_eq!(first.caps.nb_asymmetric_processing_nodes, n);
        assert_eq!(first.nodes.admitted_mask, (1u16 << n) - 1);
        assert_eq!(first.nodes, enumerate_nodes(&proofs));
        for ordinal in 0..8 {
            assert_eq!(
                node_metadata_admitted(&proofs, ordinal),
                first.nodes.admits_ordinal(ordinal)
            );
        }

        // Flip obligation and HW queue decisions track only real proofs.
        let flip_proven =
            first.flip_obligation == FlipCompletionObligation::AdmittedWithProvenHardwareVblank;
        assert_eq!(
            flip_proven,
            proofs.flip_completion == FlipCompletionEvidence::HardwareVblankProven
        );
        assert_eq!(flip_wait_has_proven_completion(&first), flip_proven);
        assert_eq!(
            first.hw_queue_use_admitted,
            proofs.hw_queue_semaphore_fence_advance
        );
        assert_eq!(
            first.present_to_hw_queue,
            present_to_hw_queue_verdict(&proofs)
        );

        // Zero overclaims remain zero.
        assert_eq!(first.caps.max_hw_queued_flips, 0);
        assert_eq!(first.caps.gamma_ramp_or_color_transform_caps, 0);
        assert!(!first.caps.support_direct_flip);
        assert!(!first.caps.support_multi_plane_overlay);
        assert_eq!(first.caps.max_overlay_planes, 0);
        assert!(!first.caps.support_multi_plane_overlay_immediate_flip);
        assert_eq!(first.caps.max_queued_multi_plane_overlay_flip_vsync, 0);
        assert_eq!(first.caps.misc_caps, 0);
    }
}

#[test]
fn node_table_matches_ampere_rows_and_base_core_split() {
    assert_eq!(TIER0_NODE_TABLE.len(), 8);
    assert_eq!(TIER0_BASE_CORE_NODE_COUNT, 4);
    let expected_kinds = [
        Tier0NodeKind::ThreeD,
        Tier0NodeKind::Copy,
        Tier0NodeKind::Paging,
        Tier0NodeKind::Compute,
        Tier0NodeKind::VideoDecode,
        Tier0NodeKind::VideoEncode,
        Tier0NodeKind::ExtraCopy,
        Tier0NodeKind::OpticalFlow,
    ];
    for (index, row) in TIER0_NODE_TABLE.iter().enumerate() {
        assert_eq!(row.ordinal, index as u32);
        assert_eq!(row.kind, expected_kinds[index]);
        assert_eq!(row.base_core, index < 4);
    }
}
