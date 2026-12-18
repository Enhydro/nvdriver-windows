use nv_win_abi::NvStatus;

/// Derived x64 `DXGK_DRIVERCAPS` offset of `InterruptMessageNumber` (UINT).
/// `[A]` public `d3dkmddi.h` member order, anchored after the repo-verified
/// `PointerCaps` write at `+0x020` (`fill_driver_caps_baseline`). Spec
/// `docs/COMPUTE_ONLY_AND_VIRT_SPEC.md` OPEN-3 pending a WDK-header record-layout dump.
pub const DXGK_DRIVERCAPS_INTERRUPT_MESSAGE_NUMBER_OFFSET: usize = 0x024;
/// Derived x64 `DXGK_DRIVERCAPS` offset of `SupportPerEngineTDR` (BOOLEAN).
/// `[A]` OPEN-3: after the repo-verified `SupportNonVGA` byte at `+0x218`
/// (`SupportSmoothRotation +0x219`, `SupportPerEngineTDR +0x21A`).
pub const DXGK_DRIVERCAPS_SUPPORT_PER_ENGINE_TDR_OFFSET: usize = 0x21a;
/// Derived x64 `DXGK_DRIVERCAPS` offset of `MiscCaps.Value` (UINT).
/// `[A]` OPEN-3: after the repo-verified `SupportSurpriseRemoval` byte at
/// `+0x238`, tail fields, and `MaxQueuedMultiPlaneOverlayFlipVSync` at `+0x23c`.
pub const DXGK_DRIVERCAPS_MISC_CAPS_OFFSET: usize = 0x240;

/// `MiscCaps.ComputeOnly` is bit 3 of `MiscCaps.Value` (public
/// `DXGK_DRIVERCAPS` definition; WDDM 2.6 / Windows 10 1901+).
pub const DXGK_MISC_CAPS_COMPUTE_ONLY: u32 = 1 << 3;
/// Minimum buffer accepted by `fill_driver_caps_compute_only`: through
/// `MiscCaps.Value` (`+0x240..+0x244`), so the mandatory ComputeOnly bit
/// is always written; full WDK 10.0.26100.0 buffers are `0x250` B.
pub const DXGK_DRIVERCAPS_COMPUTE_ONLY_MIN_LEN: usize = DXGK_DRIVERCAPS_MISC_CAPS_OFFSET + 4;

// Public `DXGK_DRIVERCAPS` prefix projection through `InterruptMessageNumber`
// (field order/types from the Learn d3dkmddi.h syntax block; x64 C layout).
#[allow(dead_code)]
#[repr(C)]
struct DxgkDriverCapsPrefixLayout {
    highest_acceptable_address: u64,
    max_allocation_list_slot_id: u32,
    aperture_segment_commit_limit: u64,
    max_pointer_width: u32,
    max_pointer_height: u32,
    pointer_caps: u32,
    interrupt_message_number: u32,
}

// Tail projection from the repo-verified `SupportNonVGA +0x218` anchor
// through `MiscCaps.Value` using the public field order/types. The prefix
// before `SupportNonVGA` is opaque here (deprecated fields, OPEN-3).
#[allow(dead_code)]
#[repr(C)]
struct DxgkDriverCapsTailLayout {
    _before_support_non_vga: [u8; 0x218],
    support_non_vga: u8,
    support_smooth_rotation: u8,
    support_per_engine_tdr: u8,
    support_direct_flip: u8,
    support_multi_plane_overlay: u8,
    support_runtime_power_management: u8,
    support_surprise_removal_in_hibernation: u8,
    hybrid_discrete: u8,
    max_overlay_planes: u32,
    hybrid_integrated: u8,
    internal_gpu_virtual_address_range_start: u64,
    internal_gpu_virtual_address_range_end: u64,
    support_surprise_removal: u8,
    support_multi_plane_overlay_immediate_flip: u8,
    cursor_scaled_with_multi_plane_overlay_plane0: u8,
    hybrid_acpi_chaining_required: u8,
    max_queued_multi_plane_overlay_flip_vsync: u32,
    misc_caps: u32,
}

// Remaining caps-offset pins for the compute-only writer (spec step 1):
// offset_of! assertions over the public field order, plus bounds/order
// checks against the minimum buffer and baseline-written fields.
const _: () = assert!(
    core::mem::offset_of!(DxgkDriverCapsPrefixLayout, interrupt_message_number)
        == DXGK_DRIVERCAPS_INTERRUPT_MESSAGE_NUMBER_OFFSET
);
const _: () = assert!(DXGK_DRIVERCAPS_INTERRUPT_MESSAGE_NUMBER_OFFSET == 0x024);
const _: () = assert!(DXGK_DRIVERCAPS_INTERRUPT_MESSAGE_NUMBER_OFFSET + 4 <= 0x040);
const _: () = assert!(core::mem::offset_of!(DxgkDriverCapsTailLayout, support_non_vga) == 0x218);
const _: () =
    assert!(core::mem::offset_of!(DxgkDriverCapsTailLayout, support_surprise_removal) == 0x238);
const _: () = assert!(
    core::mem::offset_of!(DxgkDriverCapsTailLayout, support_per_engine_tdr)
        == DXGK_DRIVERCAPS_SUPPORT_PER_ENGINE_TDR_OFFSET
);
const _: () = assert!(DXGK_DRIVERCAPS_SUPPORT_PER_ENGINE_TDR_OFFSET == 0x21a);
const _: () = assert!(DXGK_DRIVERCAPS_SUPPORT_PER_ENGINE_TDR_OFFSET < 0x220);
const _: () = assert!(
    core::mem::offset_of!(DxgkDriverCapsTailLayout, misc_caps) == DXGK_DRIVERCAPS_MISC_CAPS_OFFSET
);
const _: () = assert!(DXGK_DRIVERCAPS_MISC_CAPS_OFFSET == 0x240);
const _: () = assert!(DXGK_DRIVERCAPS_MISC_CAPS_OFFSET + 4 == DXGK_DRIVERCAPS_COMPUTE_ONLY_MIN_LEN);

/// Populates a pure, unwired MCDM compute-only `DXGK_DRIVERCAPS` profile
/// per `docs/COMPUTE_ONLY_AND_VIRT_SPEC.md` sections 1.1 and 3 step 2.
/// No caller in `kernel-wddm`; the full-graphics baseline and INF are
/// untouched. Must-set fields (MCDM guidelines): heads/address and
/// `SchedulingCaps` `0x45` (`MultiEngineAware | PreemptionAware |
/// LowIrqlPreemptCommand`; `VSyncPowerSaveAware=0`, `NoDmaPatching=0`),
/// `MemoryManagementCaps` `0x60` (`VirtualAddressingSupported |
/// GpuMmuSupported`; `DedicatedPagingEngine=0`, unlike baseline `0x62`),
/// `GpuEngineTopology` (`PagingNode=2`, 6 processing nodes),
/// `WDDMVersion=0x2600`, preemption 100/100, `SupportPerEngineTDR=1`
/// (`+0x21a`), and `MiscCaps.ComputeOnly` bit 3 (`+0x240`). Every MCDM
/// must-zero field is left zero by the initial `fill(0)`: in particular
/// `MaxAllocationListSlotId`, `ApertureSegmentCommitLimit`, pointer
/// caps/geometry, swizzling/overlay/flip/gamma/colorimetry/presentation
/// caps, `SupportNonVGA`, `SupportSmoothRotation`, `SupportDirectFlip`,
/// `SupportMultiPlaneOverlay*`, `MaxOverlayPlanes`,
/// `CursorScaledWithMultiPlaneOverlayPlane0`,
/// `HybridAcpiChainingRequired`, `MaxQueuedMultiPlaneOverlayFlipVSync`,
/// `MiscCaps.SupportContextlessPresent`, `MiscCaps.Detachable`, and
/// `MiscCaps.VirtualGpuOnly`. `InterruptMessageNumber` stays 0 for the
/// INF's single MSI message (`MessageNumberLimit=1`; OPEN-6).
pub fn fill_driver_caps_compute_only(out: &mut [u8]) -> Result<(), NvStatus> {
    if out.len() < DXGK_DRIVERCAPS_COMPUTE_ONLY_MIN_LEN {
        return Err(NvStatus::INVALID_ARGUMENT);
    }
    out.fill(0);
    // +0x000: HighestAcceptableAddress (48-bit positive physical address ceiling)
    out[0x000..0x008].copy_from_slice(&0x0000_FFFF_FFFF_FFFFu64.to_le_bytes());
    // +0x040: SchedulingCaps = MultiEngineAware(0) | PreemptionAware(2) | LowIrqlPreemptCommand(6)
    out[0x040..0x044].copy_from_slice(&0x45u32.to_le_bytes());
    // +0x044: MemoryManagementCaps = VirtualAddressingSupported(5) | GpuMmuSupported(6)
    out[0x044..0x048].copy_from_slice(&0x60u32.to_le_bytes());
    // +0x048: PagingNode = 2; +0x04c: NbAsymetricProcessingNodes = 6
    out[0x048..0x04C].copy_from_slice(&2u32.to_le_bytes());
    out[0x04C..0x050].copy_from_slice(&6u32.to_le_bytes());
    // +0x150: WDDMVersion = DXGKDDI_WDDMv2_6
    out[0x150..0x154].copy_from_slice(&0x2600u32.to_le_bytes());
    // +0x210/+0x214: Graphics/ComputePreemptionGranularity = DMA_BUFFER_BOUNDARY (100)
    out[0x210..0x214].copy_from_slice(&100u32.to_le_bytes());
    out[0x214..0x218].copy_from_slice(&100u32.to_le_bytes());
    // +0x21a: SupportPerEngineTDR = TRUE (MCDM must-set)
    out[DXGK_DRIVERCAPS_SUPPORT_PER_ENGINE_TDR_OFFSET] = 1;
    // +0x240: MiscCaps.Value = ComputeOnly only (bit 3)
    out[DXGK_DRIVERCAPS_MISC_CAPS_OFFSET..DXGK_DRIVERCAPS_COMPUTE_ONLY_MIN_LEN]
        .copy_from_slice(&DXGK_MISC_CAPS_COMPUTE_ONLY.to_le_bytes());
    Ok(())
}

/// Populates exact x64 WDK `DXGK_DRIVERCAPS` (`DXGKQAITYPE_DRIVERCAPS = 1`, `0x23c..0x250` B).
/// Offsets compiler-verified against WDK `10.0.28000.0\shared\d3dkmddi.h`.
pub fn fill_driver_caps_baseline(out: &mut [u8]) -> Result<(), NvStatus> {
    if out.len() < 0x154 {
        return Err(NvStatus::INVALID_ARGUMENT);
    }
    out.fill(0);
    // +0x000: HighestAcceptableAddress (48-bit positive physical address ceiling)
    out[0x000..0x008].copy_from_slice(&0x0000_FFFF_FFFF_FFFFu64.to_le_bytes());
    // +0x008: MaxAllocationListSlotId
    out[0x008..0x00C].copy_from_slice(&0x1000u32.to_le_bytes());
    // +0x010: ApertureSegmentCommitLimit (8 GiB shared system memory commit ceiling)
    out[0x010..0x018].copy_from_slice(&0x0000_0002_0000_0000u64.to_le_bytes());
    // +0x018: MaxPointerWidth / +0x01c: MaxPointerHeight / +0x020: PointerCaps (Monochrome|Color)
    out[0x018..0x01C].copy_from_slice(&64u32.to_le_bytes());
    out[0x01C..0x020].copy_from_slice(&64u32.to_le_bytes());
    out[0x020..0x024].copy_from_slice(&0x3u32.to_le_bytes());
    // +0x034: PresentationCaps stays 0 (no `No*Blt`/CDD-DWM-interop/kernel-mode-command-buffer claims; `[A]` offset
    // from d3dkmddi.h 10.0.26100.0 layout). +0x038: MaxQueuedFlipOnVSync = 1, +0x03c: FlipCaps = 0: FlipOnVSyncMmIo
    // (0x2) must stay advertised: `[VM]` #153 with FlipCaps = 0 made dxgkrnl fail the adapter start
    // (CM_PROB_FAILED_POST_START); a Full-WDDM adapter apparently needs a flip capability. Revisit only together with a
    // real DIRQL flip + null-DMA present (docs/DISPLAY_SCANOUT_CONTRACT.md section 3).
    out[0x038..0x03C].copy_from_slice(&1u32.to_le_bytes());
    out[0x03C..0x040].copy_from_slice(&0x2u32.to_le_bytes());
    // +0x040: SchedulingCaps (MultiEngineAware|PreemptionAware|NoDmaPatching|CancelCommandAware = 0x1d)
    out[0x040..0x044].copy_from_slice(&0x1du32.to_le_bytes());
    // +0x044: MemoryManagementCaps (DedicatedPagingEngine bit 1 | VirtualAddressingSupported bit 5 | GpuMmuSupported bit 6 = 0x62)
    out[0x044..0x048].copy_from_slice(&0x0000_0062u32.to_le_bytes());
    // +0x048: MemoryManagementCaps.PagingNode = 2 (dedicated paging node separate from user Copy node 1)
    out[0x048..0x04C].copy_from_slice(&2u32.to_le_bytes());
    // +0x04c: GpuEngineTopology.NbAsymetricProcessingNodes = 6 (3D, Copy, Paging, Compute, VideoDecode, VideoEncode)
    out[0x04C..0x050].copy_from_slice(&6u32.to_le_bytes());
    // +0x150: WDDMVersion = DXGKDDI_WDDMv2_6 (0x2600, enables AllowNotZeroed + ADAPTERPERFDATA)
    out[0x150..0x154].copy_from_slice(&0x2600u32.to_le_bytes());
    if out.len() >= 0x218 {
        // +0x210: GraphicsPreemptionGranularity = DMA_BUFFER_BOUNDARY (100)
        // +0x214: ComputePreemptionGranularity  = DMA_BUFFER_BOUNDARY (100)
        out[0x210..0x214].copy_from_slice(&100u32.to_le_bytes());
        out[0x214..0x218].copy_from_slice(&100u32.to_le_bytes());
    }
    if out.len() >= 0x219 {
        // +0x218: SupportNonVGA = TRUE (secondary GPU alongside VirtIO fallback display)
        out[0x218] = 1;
    }
    if out.len() >= 0x239 {
        // +0x238: SupportSurpriseRemoval = TRUE
        out[0x238] = 1;
    }
    Ok(())
}

/// Populates the display-only (`KMDDOD`) `DXGK_DRIVERCAPS` baseline:
/// `WDDMVersion = v1` (`0x1000`), MSBDD-style fields, and every other byte
/// zero. No OPM/HDCP/content-protection-adjacent field is claimed
/// (`docs/CONTENT_PROTECTION_SPEC.md` §4 rules C1/C2: public
/// `DXGK_DRIVERCAPS` has none). Shared with `kernel-wddm` so the host
/// caps-zero pin exercises the same buffer writer.
pub fn fill_kmdod_driver_caps(out: &mut [u8]) -> Result<(), NvStatus> {
    if out.len() < 0x154 {
        return Err(NvStatus::INVALID_ARGUMENT);
    }
    out.fill(0);
    // +0x000: HighestAcceptableAddress (same MSBDD baseline as WDK sample)
    out[0x000..0x008].copy_from_slice(&u64::MAX.to_le_bytes());
    // +0x008: MaxAllocationListSlotId
    out[0x008..0x00c].copy_from_slice(&16u32.to_le_bytes());
    // +0x018: MaxPointerWidth / +0x01c: MaxPointerHeight / +0x020: PointerCaps (Monochrome | Color)
    out[0x018..0x01c].copy_from_slice(&64u32.to_le_bytes());
    out[0x01c..0x020].copy_from_slice(&64u32.to_le_bytes());
    out[0x020..0x024].copy_from_slice(&3u32.to_le_bytes());
    // +0x04c: GpuEngineTopology.NbAsymetricProcessingNodes
    out[0x04c..0x050].copy_from_slice(&1u32.to_le_bytes());
    // +0x150: WDDMVersion = DXGKDDI_WDDMv1
    out[0x150..0x154].copy_from_slice(&0x1000u32.to_le_bytes());
    Ok(())
}
