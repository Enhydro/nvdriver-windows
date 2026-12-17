//! Proof inputs, caps structs, and refusal/obligation types for the Tier-0
//! minimal-honest caps model. Public WDK URLs and repo provenance live in the
//! parent [`super`] module documentation.

/// One engine-node row's engine classification.
/// `[D]` WDK `DXGK_GPUENGINETOPOLOGY` / `DXGK_NODEMETADATA`; `[A]`
/// `src/nvidia/src/gpu/submit_model.rs` `AMPERE_WDDM_NODES`,
/// `src/nvidia/src/rmapi/mod.rs` `fill_node_metadata`,
/// `docs/VIDEO_ENGINE_WDDM_WIRING_SPEC.md` §2/§9 (video nodes not proven;
/// one source of truth for the count and served metadata rows).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier0NodeKind {
    /// Ordinal 0: 3D / graphics engine (`DXGK_ENGINE_TYPE` 3D).
    ThreeD,
    /// Ordinal 1: Copy engine 0 (`DXGK_ENGINE_TYPE` Copy).
    Copy,
    /// Ordinal 2: dedicated paging node (`DXGK_ENGINE_TYPE` Copy, paging
    /// node index 2 in `PhysicalAdapterCaps`).
    Paging,
    /// Ordinal 3: Compute engine.
    Compute,
    /// Ordinal 4: VideoDecode node; extra node gated on per-node proof.
    VideoDecode,
    /// Ordinal 5: VideoEncode node; extra node gated on per-node proof.
    VideoEncode,
    /// Ordinal 6: extra Copy engine beyond the baseline DRIVERCAPS count.
    ExtraCopy,
    /// Ordinal 7: OFA node; `docs/VIDEO_ENGINE_WDDM_WIRING_SPEC.md` §2 records
    /// the OFA-as-Compute fallback defect and OPEN Q1/Q2; never enumerated
    /// until its type/name union is ruled.
    OpticalFlow,
}

/// One canonical engine-node row: ordinal plus kind plus whether it belongs to
/// the retained base core enumeration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tier0NodeRow {
    /// Zero-based WDDM node ordinal (`DXGKDDI_GETNODEMETADATA` ordinal).
    pub ordinal: u32,
    /// Engine kind for this ordinal.
    pub kind: Tier0NodeKind,
    /// Base core ordinals 0..3 are retained; ordinals 4..7 require proof.
    pub base_core: bool,
}

/// Evidence accepted for a gated completion path.
///
/// `[D]`/`[A]` `docs/CAPS_HANDSHAKE_AUDIT.md` requires proven completion
/// before advertising preemption, extra engine nodes, or HW queue use; only
/// `HardwareVblankProven` is accepted for flip completion.
/// `docs/FLIP_COMPLETION_CONTRACT.md` §6 M5 and
/// `docs/SYNTHETIC_EVENTS_AUDIT.md` forbid software vsync (`CRTC_VSYNC`) on
/// the full-WDDM path; OPEN-Q1 records that `docs/CAPS_HANDSHAKE_AUDIT.md`
/// itself still mentions the 60 Hz timer stand-in while the later flip
/// contract rejects it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FlipCompletionEvidence {
    /// No completion-path proof supplied (Tier-0 default).
    #[default]
    None,
    /// A software 60 Hz timer / fake `CRTC_VSYNC`; rejected as proof.
    SoftwareTimerTick,
    /// Hardware vblank latch + `CRTC_VSYNC` notify proof
    /// (`hardware_vblank_proven` in `flip_completion_model`:
    /// notifier `FINISHED` + tracked/effective address match).
    HardwareVblankProven,
}

/// Proof bits the KMD/hardware run must supply before any gated capability is
/// advertised. All false by default: Tier-0 advertises no unproven path.
/// `[A]` `docs/CAPS_HANDSHAKE_AUDIT.md` (minimal-honest caps);
/// `[D]` WDK `DXGK_VIDSCHCAPS` dependency rules and
/// `DXGK_DRIVERCAPS.PreemptionCaps`/`MaxHwQueuedFlips` pages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CapsProofs {
    /// `DxgkDdiPreemptCommand` round-trip observed on the target GPU/VM.
    /// Gates `SchedulingCaps.PreemptionAware` and (with the next field)
    /// `NoDmaPatching`.
    pub preempt_round_trip: bool,
    /// `DxgkDdiCancelCommand` cleanup round-trip proven; gates
    /// `SchedulingCaps.CancelCommandAware` (`docs/DX12_WDDM2_KERNEL_CONTRACT_SPEC.md`
    /// §6.2/§7-R1).
    pub cancel_command_round_trip: bool,
    /// Classic `Render`/`Patch` path is consistent with `NoDmaPatching`
    /// (`docs/DX12_WDDM2_KERNEL_CONTRACT_SPEC.md` OPEN-Q5). Combined with
    /// `preempt_round_trip` per WDK dependency rules.
    pub no_dma_patching_consistent: bool,
    /// GPU semaphore-observed monotone fence advance proven for hardware
    /// queues (`docs/CAPS_HANDSHAKE_AUDIT.md` H3; required before HW queue use
    /// and `PresentToHwQueue` completion).
    pub hw_queue_semaphore_fence_advance: bool,
    /// Evidence for the advertised `FlipCaps = 0x2` completion obligation.
    pub flip_completion: FlipCompletionEvidence,
    /// Per-ordinal proof bits for extra nodes 4..=7 (bit N = ordinal N has a
    /// proven submit/completion path). Bits 0..=3 are ignored because the base
    /// core four are retained. Nodes are admitted only as a contiguous prefix.
    /// `[A]` `docs/CAPS_HANDSHAKE_AUDIT.md` (extra engine nodes gated),
    /// `docs/VIDEO_ENGINE_WDDM_WIRING_SPEC.md` §2/§9 (video node proof), and
    /// `docs/DX12_WDDM2_KERNEL_CONTRACT_SPEC.md` §6.1 (count consistency).
    pub extra_node_proofs: u8,
}

impl CapsProofs {
    /// Tier-0 default: no completion-path proof supplied.
    pub const NONE: Self = Self {
        preempt_round_trip: false,
        cancel_command_round_trip: false,
        no_dma_patching_consistent: false,
        hw_queue_semaphore_fence_advance: false,
        flip_completion: FlipCompletionEvidence::None,
        extra_node_proofs: 0,
    };
}

/// Admitted engine-node enumeration derived from `CapsProofs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeEnumeration {
    /// `DXGK_DRIVERCAPS.GpuEngineTopology.NbAsymetricProcessingNodes` value:
    /// count of the contiguous admitted prefix of the canonical node table.
    /// `[D]` WDK `DXGK_GPUENGINETOPOLOGY` ("number of parallel engines");
    /// `[A]` `docs/VIDEO_ENGINE_WDDM_WIRING_SPEC.md` §2/§9 rule 2 (count and
    /// `DxgkDdiGetNodeMetadata` rows from one table).
    pub nb_asymmetric_processing_nodes: u32,
    /// Bitmask of admitted ordinals (bits 0..=7, contiguous prefix).
    pub admitted_mask: u16,
}

impl NodeEnumeration {
    /// True iff `DxgkDdiGetNodeMetadata` may answer `ordinal` in this plan.
    /// `[A]` `docs/VIDEO_ENGINE_WDDM_WIRING_SPEC.md` S1 (reject out-of-range
    /// ordinals; count == enumerable rows).
    pub const fn admits_ordinal(&self, ordinal: u32) -> bool {
        ordinal < self.nb_asymmetric_processing_nodes
    }
}

/// Flip completion obligation state for the load-bearing `FlipCaps = 0x2`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlipCompletionObligation {
    /// `FlipCaps = 0x2` stays advertised for adapter start (#153) but no
    /// hardware-vblank completion proof was supplied; DWM flip waits remain
    /// the H2 risk in `docs/CAPS_HANDSHAKE_AUDIT.md`.
    AdvertisedButUnproven,
    /// `FlipCaps = 0x2` advertised with a proven hardware-vblank completion
    /// path (`hardware_vblank_proven`).
    AdmittedWithProvenHardwareVblank,
}

/// Pure refusal decision for `DxgkDdiPresentToHwQueue`.
/// `[A]` `docs/CAPS_HANDSHAKE_AUDIT.md` H3/KMD plan and
/// `docs/ACTIVATION_FAILURE_AUDIT.md` R6: never return bare SUCCESS for work
/// not done. OPEN-Q8: the exact refusing NTSTATUS is a KMD contract decision
/// (current handler returns `STATUS_NOT_SUPPORTED`, which the repo audit calls
/// off-table for this DDI); this model decides only admit-vs-refuse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HwQueuePresentVerdict {
    /// Refuse the present; do not signal a fence that no work will advance.
    Refuse,
    /// Admit only through the same completion gate once semaphore-observed
    /// fence advance is proven.
    CompleteViaProvenGate,
}

/// Driver-caps fields written by the Tier-0 minimal-honest plan.
///
/// Field values preserve the baseline's benign fields (`docs/CAPS_HANDSHAKE_AUDIT.md`
/// "Keep: WDDM 2.6 marker, segments/VRAM geometry, GpuMmu caps, SupportNonVGA,
/// node metadata ...") and mask the unproven wait-inviting claims. Every field
/// cites its public WDK structure and repo provenance above or on the field.
/// This is a logical model only; byte-offset serialization stays in the
/// existing rmapi writers until KMD wiring is approved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tier0DriverCaps {
    /// `DXGK_DRIVERCAPS.HighestAcceptableAddress` (`48-bit` physical ceiling).
    /// `[D]` WDK `DXGK_DRIVERCAPS`; `[A]` `fill_driver_caps_baseline` and
    /// `docs/CAPS_HANDSHAKE_AUDIT.md` ("keep segments/VRAM geometry").
    pub highest_acceptable_address: u64,
    /// `DXGK_DRIVERCAPS.MaxAllocationListSlotId` (`0x1000`).
    /// `[D]` WDK `DXGK_DRIVERCAPS`; `[A]` `fill_driver_caps_baseline`.
    pub max_allocation_list_slot_id: u32,
    /// `DXGK_DRIVERCAPS.ApertureSegmentCommitLimit` (`8 GiB`).
    /// `[D]` WDK `DXGK_DRIVERCAPS`; `[A]` `fill_driver_caps_baseline`.
    pub aperture_segment_commit_limit: u64,
    /// `DXGK_DRIVERCAPS.MaxPointerWidth` (`64`).
    /// `[D]` WDK `DXGK_DRIVERCAPS`; `[A]` `fill_driver_caps_baseline`.
    pub max_pointer_width: u32,
    /// `DXGK_DRIVERCAPS.MaxPointerHeight` (`64`).
    /// `[D]` WDK `DXGK_DRIVERCAPS`; `[A]` `fill_driver_caps_baseline`.
    pub max_pointer_height: u32,
    /// `DXGK_DRIVERCAPS.PointerCaps` (`0x3`, Monochrome|Color).
    /// `[D]` WDK `DXGK_POINTERFLAGS`; `[A]` `fill_driver_caps_baseline`.
    pub pointer_caps: u32,
    /// `DXGK_DRIVERCAPS` `GammaRampCaps`/`ColorTransformCaps` union (zero; no
    /// gamma/color-transform claim). `[D]` WDK `DXGK_DRIVERCAPS`; `[A]`
    /// `docs/MPO_HDR_VRR_KERNEL_WIRING_SPEC.md` §4 must-zero table and
    /// `docs/CAPS_HANDSHAKE_AUDIT.md` table (`+0x030` zero).
    pub gamma_ramp_or_color_transform_caps: u32,
    /// `DXGK_DRIVERCAPS.PresentationCaps` (zero; no kernel-mode command
    /// buffer, CDD/DWM interop, blit-format, or linear-heap claims).
    /// `[D]` WDK `DXGK_PRESENTATIONCAPS`; `[A]`
    /// `docs/CAPS_HANDSHAKE_AUDIT.md` table, `docs/DISPLAY_SCANOUT_CONTRACT.md`
    /// §3.
    pub presentation_caps: u32,
    /// `DXGK_DRIVERCAPS.MaxQueuedFlipOnVSync` (`1`).
    /// `[D]` WDK `DXGK_DRIVERCAPS`; `[A]` `docs/CAPS_HANDSHAKE_AUDIT.md` table.
    pub max_queued_flip_on_vsync: u32,
    /// `DXGK_DRIVERCAPS.FlipCaps` (`0x2`, never zero for #153).
    /// `[D]` WDK `DXGK_FLIPCAPS`; `[A]` `docs/CAPS_HANDSHAKE_AUDIT.md` H2/
    /// minimal-honest, `docs/DISPLAY_SCANOUT_CONTRACT.md` §3.
    pub flip_caps: u32,
    /// `DXGK_DRIVERCAPS.SchedulingCaps` (`DXGK_VIDSCHCAPS`; proof-gated bits,
    /// WDK dependency rules enforced). `[D]` WDK `DXGK_VIDSCHCAPS`; `[A]`
    /// `docs/CAPS_HANDSHAKE_AUDIT.md` H4/minimal-honest,
    /// `docs/DX12_WDDM2_KERNEL_CONTRACT_SPEC.md` §6.2/§7-R1.
    pub scheduling_caps: u32,
    /// `DXGK_DRIVERCAPS.MemoryManagementCaps` (`DXGK_VIDMMCAPS`; `0x60` with
    /// reserved `DedicatedPagingEngine` bit cleared). `[D]` WDK
    /// `DXGK_VIDMMCAPS`; `[A]` `docs/DX12_WDDM2_KERNEL_CONTRACT_SPEC.md`
    /// §2.2/§7-R1.
    pub memory_management_caps: u32,
    /// Legacy `DXGK_VIDMMCAPS.PagingNode` (`+0x048`, WDDM 1.x only; live
    /// `PhysicalAdapterCaps.PagingNodeIndex = 2`). `[D]` WDK `DXGK_VIDMMCAPS`;
    /// `[A]` `docs/CAPS_HANDSHAKE_AUDIT.md` table; OPEN-Q6.
    pub paging_node: u32,
    /// `DXGK_DRIVERCAPS.GpuEngineTopology.NbAsymetricProcessingNodes` (derived
    /// from the canonical node table's admitted prefix: 4 base, extra gated).
    /// `[D]` WDK `DXGK_GPUENGINETOPOLOGY`; `[A]`
    /// `docs/CAPS_HANDSHAKE_AUDIT.md` (extra nodes gated),
    /// `docs/VIDEO_ENGINE_WDDM_WIRING_SPEC.md` §9 rule 2.
    pub nb_asymmetric_processing_nodes: u32,
    /// `DXGK_DRIVERCAPS.WDDMVersion` (`0x2600`, WDDM 2.6 marker).
    /// `[A]` `docs/CAPS_HANDSHAKE_AUDIT.md` table; OPEN-Q3.
    pub wddm_version: u32,
    /// `DXGK_DRIVERCAPS.PreemptionCaps.GraphicsPreemptionGranularity`
    /// (`NONE=0` unless preemption is proven, then `DMA_BUFFER_BOUNDARY=1`).
    /// `[D]` WDK `D3DKMDT_PREEMPTION_CAPS` /
    /// `D3DKMDT_GRAPHICS_PREEMPTION_GRANULARITY`; OPEN-Q4.
    pub graphics_preemption_granularity: u32,
    /// `DXGK_DRIVERCAPS.PreemptionCaps.ComputePreemptionGranularity`
    /// (`NONE=0` unless preemption is proven, then `DMA_BUFFER_BOUNDARY=1`).
    /// `[D]` WDK `D3DKMDT_PREEMPTION_CAPS` /
    /// `D3DKMDT_COMPUTE_PREEMPTION_GRANULARITY`; OPEN-Q4.
    pub compute_preemption_granularity: u32,
    /// `DXGK_DRIVERCAPS.SupportNonVGA` (true; keep per minimal-honest plan).
    /// `[D]` WDK `DXGK_DRIVERCAPS`; `[A]` `docs/CAPS_HANDSHAKE_AUDIT.md` table.
    pub support_non_vga: bool,
    /// `DXGK_DRIVERCAPS.SupportSurpriseRemoval` (true; keep baseline).
    /// `[D]` WDK `DXGK_DRIVERCAPS`; `[A]` `docs/CAPS_HANDSHAKE_AUDIT.md` table.
    pub support_surprise_removal: bool,
    /// `DXGK_DRIVERCAPS.SupportDirectFlip` stays false (no direct flip
    /// implementation). `[D]` WDK `DXGK_DRIVERCAPS`; `[A]`
    /// `docs/MPO_HDR_VRR_KERNEL_WIRING_SPEC.md` §4 must-zero table.
    pub support_direct_flip: bool,
    /// `DXGK_DRIVERCAPS.SupportMultiPlaneOverlay` (false). `[D]` WDK
    /// `DXGK_DRIVERCAPS`; `[A]` `docs/MPO_HDR_VRR_KERNEL_WIRING_SPEC.md` §4.
    pub support_multi_plane_overlay: bool,
    /// `DXGK_DRIVERCAPS.MaxOverlayPlanes` (zero). `[D]` WDK
    /// `DXGK_DRIVERCAPS`; `[A]` `docs/MPO_HDR_VRR_KERNEL_WIRING_SPEC.md` §4.
    pub max_overlay_planes: u32,
    /// `DXGK_DRIVERCAPS.SupportMultiPlaneOverlayImmediateFlip` (false).
    /// `[D]` WDK `DXGK_DRIVERCAPS`; `[A]`
    /// `docs/MPO_HDR_VRR_KERNEL_WIRING_SPEC.md` §4.
    pub support_multi_plane_overlay_immediate_flip: bool,
    /// `DXGK_DRIVERCAPS.MaxQueuedMultiPlaneOverlayFlipVSync` (zero).
    /// `[D]` WDK `DXGK_DRIVERCAPS`; `[A]`
    /// `docs/MPO_HDR_VRR_KERNEL_WIRING_SPEC.md` §4.
    pub max_queued_multi_plane_overlay_flip_vsync: u32,
    /// `DXGK_DRIVERCAPS.MiscCaps` (zero; no contextless present, detachable,
    /// compute-only, independent-vsync, etc.). `[D]` WDK `DXGK_DRIVERCAPS`;
    /// `[A]` `docs/MPO_HDR_VRR_KERNEL_WIRING_SPEC.md` §4 and
    /// `docs/COMPUTE_ONLY_AND_VIRT_SPEC.md` §1.1.
    pub misc_caps: u32,
    /// `DXGK_DRIVERCAPS.MaxHwQueuedFlips` (zero; WDDM 3.0 hardware flip queue
    /// not claimed; `docs/MPO_HDR_VRR_KERNEL_WIRING_SPEC.md` §3.2/§4 requires
    /// `MaxHwQueuedFlips` stay 0 while immediate-flip rejection is used).
    /// `[D]` WDK `DXGK_DRIVERCAPS`.
    pub max_hw_queued_flips: u32,
}

/// Complete Tier-0 caps decision: caps fields, derived node enumeration, and
/// the refusal/obligation decisions for wait-producing paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tier0CapsPlan {
    /// Logical `DXGK_DRIVERCAPS` subset written by the plan.
    pub caps: Tier0DriverCaps,
    /// Node enumeration derived from the same single table.
    pub nodes: NodeEnumeration,
    /// Whether the load-bearing `FlipCaps = 0x2` obligation is proven.
    pub flip_obligation: FlipCompletionObligation,
    /// `SchedulingCaps.PreemptionAware` admitted (proof present).
    pub preemption_aware_admitted: bool,
    /// `SchedulingCaps.CancelCommandAware` admitted (proof present).
    pub cancel_command_aware_admitted: bool,
    /// `SchedulingCaps.NoDmaPatching` admitted (dependency + proof).
    pub no_dma_patching_admitted: bool,
    /// Hardware-queue use admitted (semaphore-observed fence advance proven).
    pub hw_queue_use_admitted: bool,
    /// Pure `PresentToHwQueue` admission/refusal decision.
    pub present_to_hw_queue: HwQueuePresentVerdict,
}
