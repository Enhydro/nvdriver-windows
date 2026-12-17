//! WDK bit positions, enum values, and pinned caps fields for the Tier-0
//! minimal-honest caps model. Public WDK URLs and repo provenance are listed
//! in the parent [`super`] module documentation; every constant cites its own
//! source (`[D]` public WDK docs, `[A]` repo docs/code).

// ---------------------------------------------------------------------------
// DXGK_FLIPCAPS
// ---------------------------------------------------------------------------

/// `DXGK_FLIPCAPS.FlipOnVSyncWithNoWait` bit 0 (`0x0000_0001`).
/// `[D]` WDK `DXGK_FLIPCAPS`; `[A]` `docs/DISPLAY_SCANOUT_CONTRACT.md` §3.
pub const FLIP_CAP_FLIP_ON_VSYNC_NO_WAIT: u32 = 0x0000_0001;
/// `DXGK_FLIPCAPS.FlipOnVSyncMmIo` bit 1 (`0x0000_0002`): requires null-DMA
/// `DxgkDdiPresent` plus DIRQL `DxgkDdiSetVidPnSourceAddress` scanout + CRTC
/// VSYNC notify. `[D]` WDK `DXGK_FLIPCAPS`; `[A]`
/// `docs/DISPLAY_SCANOUT_CONTRACT.md` §3, `docs/CAPS_HANDSHAKE_AUDIT.md` H2.
pub const FLIP_CAP_FLIP_ON_VSYNC_MMIO: u32 = 0x0000_0002;
/// `DXGK_FLIPCAPS.FlipInterval` bit 2 (`0x0000_0004`).
/// `[D]` WDK `DXGK_FLIPCAPS`; `[A]` `docs/DISPLAY_SCANOUT_CONTRACT.md` §3.
pub const FLIP_CAP_FLIP_INTERVAL: u32 = 0x0000_0004;
/// `DXGK_FLIPCAPS.FlipImmediateMmIo` bit 3 (`0x0000_0008`): immediate MMIO
/// flip; NOT advertised by Tier-0. `[D]` WDK `DXGK_FLIPCAPS`; `[A]`
/// `docs/DISPLAY_SCANOUT_CONTRACT.md` §3, M7 ruling in
/// `docs/FLIP_COMPLETION_CONTRACT.md` §1.3 (immediate flips refused).
pub const FLIP_CAP_FLIP_IMMEDIATE_MMIO: u32 = 0x0000_0008;
/// `DXGK_FLIPCAPS.FlipIndependent` bit 4 (`0x0000_0010`).
/// `[D]` WDK `DXGK_FLIPCAPS`; OPEN-Q2 in [`super::types`]/parent docs records
/// the baseline omission.
pub const FLIP_CAP_FLIP_INDEPENDENT: u32 = 0x0000_0010;
/// `DXGK_FLIPCAPS.DdiPresentForIFlip` bit 5 (`0x0000_0020`).
/// `[D]` WDK `DXGK_FLIPCAPS`; `[A]` `docs/DISPLAY_SCANOUT_CONTRACT.md` §3.
pub const FLIP_CAP_DDI_PRESENT_FOR_IFLIP: u32 = 0x0000_0020;

/// Tier-0 `FlipCaps` value: `FlipOnVSyncMmIo` only, never zero.
/// `[D]` WDK `DXGK_FLIPCAPS`; `[A]` repo-recorded `[VM]` #153 start
/// requirement (`docs/CAPS_HANDSHAKE_AUDIT.md`; `src/nvidia/src/rmapi/mod.rs`
/// `fill_driver_caps_baseline`); `[A]` `docs/DISPLAY_SCANOUT_CONTRACT.md` §3
/// forbids adding more MMIO flip bits without the implementing path.
/// OPEN-Q2: the public WDK page says WDDM 1.3+ drivers must set
/// `FlipIndependent` (bit 4), but the baseline/plan keeps `0x2` only; adding
/// bit 4 without an independent flip path would over-claim. Keep `0x2` for
/// Tier-0 and record the question for the KMD lead.
pub const TIER0_FLIP_CAPS: u32 = FLIP_CAP_FLIP_ON_VSYNC_MMIO;

/// Tier-0 `MaxQueuedFlipOnVSync`: a single queued VSync flip, matching the
/// advertised one-deep MMIO flip path. `[D]` WDK `DXGK_DRIVERCAPS`
/// (`MaxQueuedFlipOnVSync`); `[A]` `docs/CAPS_HANDSHAKE_AUDIT.md` table.
pub const TIER0_MAX_QUEUED_FLIP_ON_VSYNC: u32 = 1;

/// Tier-0 `PresentationCaps`: zero (no kernel-mode command buffer, CDD/DWM
/// interop, blit-format, or linear-heap claims). `[D]` WDK
/// `DXGK_PRESENTATIONCAPS`; `[A]` `docs/DISPLAY_SCANOUT_CONTRACT.md` §3,
/// `docs/MPO_HDR_VRR_KERNEL_WIRING_SPEC.md` §4, `docs/CAPS_HANDSHAKE_AUDIT.md`
/// table (`+0x034 = 0`).
pub const TIER0_PRESENTATION_CAPS: u32 = 0;

// ---------------------------------------------------------------------------
// DXGK_VIDSCHCAPS (public bitfield order, d3dkmddi.h)
// ---------------------------------------------------------------------------

/// `DXGK_VIDSCHCAPS` bit positions (`d3dkmddi.h` public bitfield order;
/// `[D]` WDK `DXGK_VIDSCHCAPS`, `[A]` `docs/COMPUTE_ONLY_AND_VIRT_SPEC.md`
/// §2.2 lines 233-235): bit0 MultiEngineAware, bit1 VSyncPowerSaveAware,
/// bit2 PreemptionAware, bit3 NoDmaPatching, bit4 CancelCommandAware,
/// bit5 No64BitAtomics, bit6 LowIrqlPreemptCommand, bits7..10 HwQueuePacketCap,
/// bit11 NativeGpuFence, bit12 OptimizedNativeFenceSignaledInterrupt.
pub const SCHED_CAPS_MULTI_ENGINE_AWARE: u32 = 1 << 0;
/// `[D]` WDK `DXGK_VIDSCHCAPS`; Tier-0 leaves clear (no VSync power-save
/// implementation; baseline is zero and `docs/MPO_HDR_VRR_KERNEL_WIRING_SPEC.md`
/// §4 must-zero table keeps it zero).
pub const SCHED_CAPS_VSYNC_POWER_SAVE_AWARE: u32 = 1 << 1;
/// `[D]` WDK `DXGK_VIDSCHCAPS`: requires `MultiEngineAware = 1` or the OS halts
/// driver initialization. Tier-0 sets it only with a proven preempt DDI
/// round-trip (`docs/CAPS_HANDSHAKE_AUDIT.md` H4/minimal-honest).
pub const SCHED_CAPS_PREEMPTION_AWARE: u32 = 1 << 2;
/// `[D]` WDK `DXGK_VIDSCHCAPS`: requires BOTH `PreemptionAware = 1` and
/// `MultiEngineAware = 1` or the OS halts driver initialization. Tier-0 sets
/// it only when preemption is also proven and the classic Render/Patch
/// consistency question (`docs/DX12_WDDM2_KERNEL_CONTRACT_SPEC.md` OPEN-Q5)
/// is resolved (OPEN-Q5).
pub const SCHED_CAPS_NO_DMA_PATCHING: u32 = 1 << 3;
/// `[D]` WDK `DXGK_VIDSCHCAPS`: `CancelCommandAware`; requires
/// `MultiEngineAware = 1`; Tier-0 sets it only with a proven cancel round-trip
/// (`docs/DX12_WDDM2_KERNEL_CONTRACT_SPEC.md` §6.2/§7-R1).
pub const SCHED_CAPS_CANCEL_COMMAND_AWARE: u32 = 1 << 4;
/// `[D]` WDK `DXGK_VIDSCHCAPS`; Tier-0 leaves clear (baseline is zero; GPU
/// 64-bit atomic fence capability is not claimed here).
pub const SCHED_CAPS_NO_64BIT_ATOMICS: u32 = 1 << 5;
/// `[D]` WDK `DXGK_VIDSCHCAPS`; Tier-0 leaves clear (baseline is zero; MCDM
/// must-zero table in `docs/COMPUTE_ONLY_AND_VIRT_SPEC.md` §1.1).
pub const SCHED_CAPS_LOW_IRQL_PREEMPT_COMMAND: u32 = 1 << 6;
/// `[D]` WDK `DXGK_VIDSCHCAPS`; `HwQueuePacketCap` is 4 bits at 7..10 and
/// Tier-0 keeps it zero (no proven HwQueue packet depth;
/// `docs/CAPS_HANDSHAKE_AUDIT.md` gates HW queue use on semaphore-observed
/// fence advance).
pub const SCHED_CAPS_HW_QUEUE_PACKET_CAP_MASK: u32 = 0xF << 7;
/// `[D]` WDK `DXGK_VIDSCHCAPS`; WDDM 3.1 native GPU fence bit 11 stays clear
/// in this WDDM 2.6 Tier-0 set.
pub const SCHED_CAPS_NATIVE_GPU_FENCE: u32 = 1 << 11;
/// `[D]` WDK `DXGK_VIDSCHCAPS`; WDDM 3.1 optimized native fence signal bit 12
/// stays clear in this WDDM 2.6 Tier-0 set.
pub const SCHED_CAPS_OPTIMIZED_NATIVE_FENCE_SIGNALED_INTERRUPT: u32 = 1 << 12;

// ---------------------------------------------------------------------------
// DXGK_VIDMMCAPS
// ---------------------------------------------------------------------------

/// `DXGK_VIDMMCAPS` bit 1 `DedicatedPagingEngine`: the public WDK page says
/// "This member is reserved and should be set to zero."
/// `[D]` WDK `DXGK_VIDMMCAPS`; `[A]` `docs/DX12_WDDM2_KERNEL_CONTRACT_SPEC.md`
/// §2.2/§7-R1. Tier-0 always clears it (baseline wrote `0x62`).
pub const MEM_CAPS_DEDICATED_PAGING_ENGINE_RESERVED: u32 = 1 << 1;
/// `DXGK_VIDMMCAPS` bit 2 `PagingEngineCanSwizzle`: also reserved / should be
/// zero per the public WDK page; Tier-0 keeps it clear.
/// `[D]` WDK `DXGK_VIDMMCAPS`.
pub const MEM_CAPS_PAGING_ENGINE_CAN_SWIZZLE_RESERVED: u32 = 1 << 2;
/// `DXGK_VIDMMCAPS` bit 5 `VirtualAddressingSupported`.
/// `[D]` WDK `DXGK_VIDMMCAPS`; kept by Tier-0 per
/// `docs/CAPS_HANDSHAKE_AUDIT.md` ("keep ... GpuMmu caps").
pub const MEM_CAPS_VIRTUAL_ADDRESSING_SUPPORTED: u32 = 1 << 5;
/// `DXGK_VIDMMCAPS` bit 6 `GpuMmuSupported`.
/// `[D]` WDK `DXGK_VIDMMCAPS`; kept by Tier-0 per
/// `docs/CAPS_HANDSHAKE_AUDIT.md`.
pub const MEM_CAPS_GPU_MMU_SUPPORTED: u32 = 1 << 6;
/// `DXGK_VIDMMCAPS` bit 7 `IoMmuSupported`: must not be set together with
/// `GpuMmuSupported`; discrete GPU keeps it clear.
/// `[D]` WDK `DXGK_VIDMMCAPS`; `[A]` `docs/DX12_WDDM2_KERNEL_CONTRACT_SPEC.md`
/// §2.1.
pub const MEM_CAPS_IO_MMU_SUPPORTED: u32 = 1 << 7;

/// Tier-0 `MemoryManagementCaps`: `VirtualAddressingSupported` (bit 5) |
/// `GpuMmuSupported` (bit 6) = `0x60`, with reserved bit 1 cleared.
/// `[D]` WDK `DXGK_VIDMMCAPS`; `[A]` `docs/DX12_WDDM2_KERNEL_CONTRACT_SPEC.md`
/// §2.2/§7-R1 (baseline `0x62` over-claims reserved bit 1), and
/// `docs/CAPS_HANDSHAKE_AUDIT.md` keeps the GpuMmu model.
pub const TIER0_MEMORY_MANAGEMENT_CAPS: u32 =
    MEM_CAPS_VIRTUAL_ADDRESSING_SUPPORTED | MEM_CAPS_GPU_MMU_SUPPORTED;

/// Legacy `DXGK_VIDMMCAPS.PagingNode` field value retained from the baseline
/// (`+0x048 = 2`, dedicated paging node). `[D]` WDK `DXGK_VIDMMCAPS`: this
/// member applies to WDDM 1.x only; in WDDM 2.x it moved to
/// `DXGK_PHYSICALADAPTERCAPS.PagingNodeIndex` (live value `2` at
/// `kernel-wddm/src/dxgk.rs` `PhysicalAdapterCaps`). `[A]`
/// `docs/CAPS_HANDSHAKE_AUDIT.md` table. OPEN-Q6: whether to zero the dead
/// WDDM 1.x field while keeping the live `PhysicalAdapterCaps` index.
pub const TIER0_LEGACY_PAGING_NODE: u32 = 2;

// ---------------------------------------------------------------------------
// WDDMVersion, preemption granularity, node baseline
// ---------------------------------------------------------------------------

/// `DXGK_WDDMVERSION` marker retained by Tier-0: WDDM 2.6 (`0x2600`).
/// `[A]` `docs/CAPS_HANDSHAKE_AUDIT.md` table, `docs/UMD_D3D11_CONTRACT.md`
/// §6, `src/nvidia/src/rmapi/mod.rs` `fill_driver_caps_baseline`.
/// OPEN-Q3: the public Learn `DXGK_DRIVERCAPS` page says `WDDMVersion` is
/// reserved/should be zero for drivers supporting Windows 7 or later features,
/// conflicting with the repo's live `0x2600` marker; keep the plan's marker
/// and resolve against the target WDK header before KMD wiring.
pub const TIER0_WDDM_VERSION: u32 = 0x2600;

/// `D3DKMDT_GRAPHICS_PREEMPTION_NONE` = 0.
/// `[D]` WDK `D3DKMDT_GRAPHICS_PREEMPTION_GRANULARITY`.
pub const GRAPHICS_PREEMPTION_NONE: u32 = 0;
/// `D3DKMDT_GRAPHICS_PREEMPTION_DMA_BUFFER_BOUNDARY` = 1 in the public enum
/// declaration order (0 = NONE, 1 = DMA_BUFFER_BOUNDARY, ...).
/// `[D]` WDK `D3DKMDT_GRAPHICS_PREEMPTION_GRANULARITY`.
/// OPEN-Q4: the repo baseline writes 100/100 labelled DMA_BUFFER_BOUNDARY;
/// the public enum page puts DMA_BUFFER_BOUNDARY at 1. This model uses the
/// public enum value and NONE when preemption is unproven.
pub const GRAPHICS_PREEMPTION_DMA_BUFFER_BOUNDARY: u32 = 1;
/// `D3DKMDT_COMPUTE_PREEMPTION_NONE` = 0.
/// `[D]` WDK `D3DKMDT_COMPUTE_PREEMPTION_GRANULARITY`.
pub const COMPUTE_PREEMPTION_NONE: u32 = 0;
/// `D3DKMDT_COMPUTE_PREEMPTION_DMA_BUFFER_BOUNDARY` = 1 in the public enum
/// declaration order (0 = NONE, 1 = DMA_BUFFER_BOUNDARY, ...).
/// `[D]` WDK `D3DKMDT_COMPUTE_PREEMPTION_GRANULARITY`; OPEN-Q4 applies.
pub const COMPUTE_PREEMPTION_DMA_BUFFER_BOUNDARY: u32 = 1;

/// `DXGK_DRIVERCAPS.GpuEngineTopology.NbAsymetricProcessingNodes` baseline
/// core node count. The base four ordinals are the current `PhysicalAdapterCaps`
/// enumeration (`NumExecutionNodes = 4`, `PagingNodeIndex = 2`,
/// `GpuMmuSupported`), matching `fill_node_metadata` ordinals 0..3 (3D, Copy,
/// Paging, Compute). `[D]` WDK `DXGK_GPUENGINETOPOLOGY`; `[A]`
/// `docs/CAPS_HANDSHAKE_AUDIT.md` (keep node metadata for engines whose submit
/// path provably completes today), `docs/ACTIVATION_FAILURE_AUDIT.md` R8,
/// `docs/HANG_FIX_QUEUE.md` Q29. OPEN-Q7: H3 notes GPU semaphore fence advance
/// is not proven live; this base four is a retained enumeration, not a new
/// hardware proof claim.
pub const TIER0_BASE_CORE_NODE_COUNT: u32 = 4;
