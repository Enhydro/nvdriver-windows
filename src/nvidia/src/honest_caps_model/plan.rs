//! Pure decision functions mapping completion proofs to the Tier-0
//! minimal-honest caps plan.
//!
//! `[A]` `docs/CAPS_HANDSHAKE_AUDIT.md` minimal-honest caps section;
//! `[D]` WDK `DXGK_DRIVERCAPS`, `DXGK_FLIPCAPS`, `DXGK_VIDSCHCAPS`,
//! `DXGK_VIDMMCAPS`, `DXGK_PRESENTATIONCAPS`, `DXGK_GPUENGINETOPOLOGY`,
//! `D3DKMDT_PREEMPTION_CAPS` (URLs in parent module docs).

use super::constants::{
    COMPUTE_PREEMPTION_DMA_BUFFER_BOUNDARY, COMPUTE_PREEMPTION_NONE,
    GRAPHICS_PREEMPTION_DMA_BUFFER_BOUNDARY, GRAPHICS_PREEMPTION_NONE,
    SCHED_CAPS_CANCEL_COMMAND_AWARE, SCHED_CAPS_MULTI_ENGINE_AWARE, SCHED_CAPS_NO_DMA_PATCHING,
    SCHED_CAPS_PREEMPTION_AWARE, TIER0_FLIP_CAPS, TIER0_LEGACY_PAGING_NODE,
    TIER0_MAX_QUEUED_FLIP_ON_VSYNC, TIER0_MEMORY_MANAGEMENT_CAPS, TIER0_PRESENTATION_CAPS,
    TIER0_WDDM_VERSION,
};
use super::nodes::enumerate_nodes;
use super::types::{
    CapsProofs, FlipCompletionEvidence, FlipCompletionObligation, HwQueuePresentVerdict,
    Tier0CapsPlan, Tier0DriverCaps,
};

/// Only a hardware-vblank proof is accepted for `FlipOnVSyncMmIo` completion.
/// `[D]`/`[A]` `docs/FLIP_COMPLETION_CONTRACT.md` §1.1/§6 M5,
/// `docs/SYNTHETIC_EVENTS_AUDIT.md`; `[A]` `docs/CAPS_HANDSHAKE_AUDIT.md`
/// minimal-honest requires the flip to actually complete before the obligation
/// is met.
pub const fn flip_completion_admitted(evidence: FlipCompletionEvidence) -> bool {
    matches!(evidence, FlipCompletionEvidence::HardwareVblankProven)
}

/// Convenience wrapper: pure `PresentToHwQueue` admission verdict.
/// `[A]` `docs/CAPS_HANDSHAKE_AUDIT.md` H3/KMD plan and
/// `docs/ACTIVATION_FAILURE_AUDIT.md` R6.
pub const fn present_to_hw_queue_verdict(proofs: &CapsProofs) -> HwQueuePresentVerdict {
    if proofs.hw_queue_semaphore_fence_advance {
        HwQueuePresentVerdict::CompleteViaProvenGate
    } else {
        HwQueuePresentVerdict::Refuse
    }
}

/// Computes the Tier-0 minimal-honest caps plan from completion proofs.
///
/// Default (`CapsProofs::NONE`) yields:
/// - `FlipCaps = 0x2`, `MaxQueuedFlipOnVSync = 1`, `PresentationCaps = 0`;
/// - `SchedulingCaps = 0x01` (MultiEngineAware only: PreemptionAware,
///   NoDmaPatching, CancelCommandAware masked per WDK dependency rules);
/// - `MemoryManagementCaps = 0x60` (reserved DedicatedPagingEngine clear);
/// - base core node enumeration 4 (ordinals 0..3), extra nodes 4..7 masked;
/// - `WDDMVersion = 0x2600`, `SupportNonVGA`, `SupportSurpriseRemoval`;
/// - preemption granularity NONE (0/0), `MaxHwQueuedFlips = 0`, MPO/direct
///   flip/gamma/color zero, `PresentToHwQueue` refused, flip obligation
///   unproven.
pub const fn plan_tier0_caps(proofs: &CapsProofs) -> Tier0CapsPlan {
    let nodes = enumerate_nodes(proofs);
    let preemption_aware = proofs.preempt_round_trip;
    // WDK DXGK_VIDSCHCAPS: NoDmaPatching=1 requires PreemptionAware=1 and
    // MultiEngineAware=1, else the OS halts driver initialization. Cancellation
    // awareness only requires MultiEngineAware, which Tier-0 always sets.
    let no_dma_patching = preemption_aware && proofs.no_dma_patching_consistent;
    let cancel_aware = proofs.cancel_command_round_trip;

    let mut scheduling_caps = SCHED_CAPS_MULTI_ENGINE_AWARE;
    if preemption_aware {
        scheduling_caps |= SCHED_CAPS_PREEMPTION_AWARE;
    }
    if no_dma_patching {
        scheduling_caps |= SCHED_CAPS_NO_DMA_PATCHING;
    }
    if cancel_aware {
        scheduling_caps |= SCHED_CAPS_CANCEL_COMMAND_AWARE;
    }

    let (graphics_granularity, compute_granularity) = if preemption_aware {
        (
            GRAPHICS_PREEMPTION_DMA_BUFFER_BOUNDARY,
            COMPUTE_PREEMPTION_DMA_BUFFER_BOUNDARY,
        )
    } else {
        (GRAPHICS_PREEMPTION_NONE, COMPUTE_PREEMPTION_NONE)
    };

    let flip_obligation = if flip_completion_admitted(proofs.flip_completion) {
        FlipCompletionObligation::AdmittedWithProvenHardwareVblank
    } else {
        FlipCompletionObligation::AdvertisedButUnproven
    };

    let hw_queue_use_admitted = proofs.hw_queue_semaphore_fence_advance;
    let present_to_hw_queue = present_to_hw_queue_verdict(proofs);

    let caps = Tier0DriverCaps {
        highest_acceptable_address: 0x0000_FFFF_FFFF_FFFF,
        max_allocation_list_slot_id: 0x1000,
        aperture_segment_commit_limit: 0x0000_0002_0000_0000,
        max_pointer_width: 64,
        max_pointer_height: 64,
        pointer_caps: 0x3,
        gamma_ramp_or_color_transform_caps: 0,
        presentation_caps: TIER0_PRESENTATION_CAPS,
        max_queued_flip_on_vsync: TIER0_MAX_QUEUED_FLIP_ON_VSYNC,
        flip_caps: TIER0_FLIP_CAPS,
        scheduling_caps,
        memory_management_caps: TIER0_MEMORY_MANAGEMENT_CAPS,
        paging_node: TIER0_LEGACY_PAGING_NODE,
        nb_asymmetric_processing_nodes: nodes.nb_asymmetric_processing_nodes,
        wddm_version: TIER0_WDDM_VERSION,
        graphics_preemption_granularity: graphics_granularity,
        compute_preemption_granularity: compute_granularity,
        support_non_vga: true,
        support_surprise_removal: true,
        support_direct_flip: false,
        support_multi_plane_overlay: false,
        max_overlay_planes: 0,
        support_multi_plane_overlay_immediate_flip: false,
        max_queued_multi_plane_overlay_flip_vsync: 0,
        misc_caps: 0,
        max_hw_queued_flips: 0,
    };

    Tier0CapsPlan {
        caps,
        nodes,
        flip_obligation,
        preemption_aware_admitted: preemption_aware,
        cancel_command_aware_admitted: cancel_aware,
        no_dma_patching_admitted: no_dma_patching,
        hw_queue_use_admitted,
        present_to_hw_queue,
    }
}

/// Pure wait-path refusal: true when this cap plan advertises a proven
/// completion path for `FlipCaps = 0x2`. `[A]` `docs/CAPS_HANDSHAKE_AUDIT.md` H2/minimal-honest;
/// `[V]` unit/fuzz tests.
pub const fn flip_wait_has_proven_completion(plan: &Tier0CapsPlan) -> bool {
    matches!(
        plan.flip_obligation,
        FlipCompletionObligation::AdmittedWithProvenHardwareVblank
    )
}
