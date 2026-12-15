# Compute-only (MCDM) and virtualization (GPU-PV / DDA / VFIO) specification `[A]`

Hand-written spec. `[A]` = derived from public Microsoft Learn pages cited inline
and from reading this repository at `53cb4966` with file:line. Nothing in this
document is `[VM]`- or `[H]`-verified: no VM was run, no GPU touched, no driver
loaded to write it. Clean-room boundary: Microsoft Learn / public WDK docs only
plus existing clean-room repo files; no proprietary NVIDIA documents, headers,
binaries, or decompiled output were used. Where a claim cannot be settled from
those sources it is marked `OPEN` / `UNVERIFIED`, never guessed.

Scope, as tasked: (1) WDDM compute-only / headless adapters — `DXGK_DRIVERCAPS`,
no VidPn, and what the repo's TCC-parity goals in `AGENTS.md` actually need;
(2) GPU-PV paravirtualization (`DXGK` virtualization caps, vGPU) and Hyper-V
Discrete Device Assignment (DDA) / VFIO guests — what differs in the KMD
(BAR visibility, interrupt model, FLR, no display) and what the repo's VFIO
test setup already implies; (3) which of these are safe to claim today and
which must stay unclaimed.

---

## 0. Three words that must not be conflated `[A]`

| Term | What it is | Source |
|---|---|---|
| **MCDM compute-only** | Microsoft's documented model: a WDDM 2.6+ "render-only" subset driver with `MiscCaps.ComputeOnly = TRUE`, `ComputeAccelerator` INF class, no VidPn/present/overlay DDIs. Windows 10 version 1901 (WDDM 2.6) and later. | [MCDM overview](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/mcdm), [MCDM implementation guidelines](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/mcdm-implementation-guidelines) |
| **Render-only (legacy WDDM 1.2 definition)** | A full WDDM driver that implements all render DDIs and returns null for all display DDIs, **or** implements all DDIs but reports `DISPLAY_ADAPTER_INFO.NumVidPnSources = 0` and `NumVidPnTargets = 0`. | [WDDM Driver and Feature Caps](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/wddm-driver-and-feature-caps) |
| **NVIDIA TCC** | A **vendor** mode (Tesla Compute Cluster), selected per-adapter by vendor tooling (e.g. `nvidia-smi -dm`), not a Microsoft DDI contract. Microsoft Learn defines no TCC DDI, caps bit, or INF class. Any "TCC parity" claim is therefore a claim about observed stock-driver *behaviour*, not about implementing a published interface. | No Learn page defines TCC; see §1.5 |

Consequence for this repo: "compute-only", "render-only/0 VidPn sources", and
"TCC" are three different deliverables with three different evidence bars.
§4 separates what may be claimed under each name.

---

## 1. WDDM compute-only / headless adapters (MCDM)

### 1.1 Caps contract: `DXGK_DRIVERCAPS` `[A]`

`DXGK_DRIVERCAPS` is returned by `DxgkDdiQueryAdapterInfo` for
`DXGKQAITYPE_DRIVERCAPS` ([DXGK_DRIVERCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_drivercaps)).
The MCDM guidelines partition its members into must-set, must-zero, and
must-implement-as-true. The load-bearing rows:

Must be set appropriately / TRUE (MCDM guidelines, "Driver capability
requirements"):

- `HighestAcceptableAddress`, `InterruptMessageNumber`, `SchedulingCaps`,
  `MemoryManagementCaps`, `GpuEngineTopology` — appropriate values.
- `WDDMVersion` ≥ `DXGKDDI_WDDMv2_6`.
- `PreemptionCaps.GraphicsPreemptionGranularity` appropriate (at minimum
  packet-level for not-yet-started packets);
  `ComputePreemptionGranularity != D3DKMDT_COMPUTE_PREEMPTION_NONE`.
- `SupportPerEngineTDR = TRUE` (hence `DxgkDdiQueryDependentEngineGroup`,
  `DxgkDdiQueryEngineStatus`, `DxgkDdiResetEngine` must exist).
- `MiscCaps.ComputeOnly = TRUE` — "This flag must be implemented."
  `ComputeOnly` is bit 3 of the `MiscCaps.Value` bitfield
  (`SupportContextlessPresent`=0, `Detachable`=1, `VirtualGpuOnly`=2,
  `ComputeOnly`=3) per the struct definition, supported starting Windows 10
  version 1901 (WDDM 2.6) ([DXGK_DRIVERCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_drivercaps)).
- `HybridDiscrete = FALSE`, `HybridIntegrated = FALSE`.
- `SupportRuntimePowerManagement` set as appropriate;
  `SupportSurpriseRemovalInHibernation` TRUE if surprise removal in
  hibernation is supported, otherwise as appropriate;
  `SupportSurpriseRemoval` likewise as appropriate;
  `InternalGpuVirtualAddressRangeStart/End` set as appropriate — zero if
  GPUVA is not supported; if both are zero the OS uses the entire available
  VA range for internal resources.

Must be zero / FALSE (MCDM guidelines): `MaxAllocationListSlotId`,
`ApertureSegmentCommitLimit`, `MaxPointerWidth/Height`, `PointerCaps`,
`NumberOfSwizzlingRanges`, `MaxOverlays`, `GammaRampCaps`,
`ColorTransformCaps`, `PresentationCaps`, `MaxQueuedFlipOnVSync`, `FlipCaps`,
`SupportNonVGA`, `SupportSmoothRotation`, `SupportDirectFlip`,
`SupportMultiPlaneOverlay`, `MaxOverlayPlanes`,
`SupportMultiPlaneOverlayImmediateFlip`,
`CursorScaledWithMultiPlaneOverlayPlane0`, `HybridAcpiChainingRequired`,
`MaxQueuedMultiPlaneOverlayFlipVSync`, `SupportContextlessPresent`,
`Detachable`.

Sub-caps refinements from the same page:

- **SchedulingCaps**: `MultiEngineAware=TRUE`, `PreemptionAware=TRUE`,
  `VSyncPowerSaveAware=FALSE`, `NoDmaPatching=FALSE`,
  `LowIrqlPreemptCommand=TRUE`, `HwQueuePacketCap=0` (reserved).
- **MemoryManagementCaps** (`DXGK_VIDMMCAPS`,
  [DXGK_VIDMMCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_vidmmcaps)):
  `OutOfOrderLock=FALSE`, `DedicatedPagingEngine=FALSE`,
  `PagingEngineCanSwizzle=FALSE`, `SectionBackedPrimary=FALSE`,
  `ReplicateGdiContent=FALSE`, `NonCpuVisiblePrimary=FALSE`;
  `VirtualAddressingSupported` "set as appropriate — if set, the driver must
  also set `GpuMmuSupported` and/or `IoMmuSupported`". Virtual addressing is
  required by MCDM except for the single-process prototype-hardware
  carve-out (no IOMMU and no GPU-MMU, Windows 10 2004+) ([MCDM overview](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/mcdm),
  [MCDM architecture](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/mcdm-architecture)).
  `ParavirtualizationSupported` for MCDM is explicitly role-dependent — see
  §2.1, OPEN-4.

Memory model constraint (same guidelines, "Memory Management"): virtual
addressing required; physical addressing "might be enabled in the future";
only linear memory-space and linear aperture-space segments are supported;
a memory aperture is not required.

### 1.2 QueryAdapterInfo contract `[A]`

Must support ([MCDM implementation guidelines](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/mcdm-implementation-guidelines),
"Query adapter info requirements"): `DXGKQAITYPE_DRIVERCAPS`,
`DXGKQAITYPE_NUMPOWERCOMPONENTS`, `DXGKQAITYPE_HISTORYBUFFERPRECISION`,
`DXGKQAITYPE_QUERYSEGMENT4`. Conditional musts: `GPUMMUCAPS` +
`PAGETABLELEVELDESC` if GPUVA; `POWERCOMPONENTINFO` if power components > 0;
`FRAMEBUFFERSAVESIZE` + `HARDWARERESERVEDRANGES` if `IoMmuSecureModeSupported`;
`DXGKQAITYPE_SEGMENTMEMORYSTATE` if one or more invalid memory blocks were
reported.

Must **not** support: `DEVICE_TYPE_CAPS`, `DISPLAY_DRIVERCAPS_EXTENSION`,
`DISPLAYID_DESCRIPTOR`, `INTEGRATED_DISPLAY_DESCRIPTOR[2]`,
`POWERCOMPONENTPSTATEINFO`, `PREFERREDGPUNODE`, `QUERYCOLORIMETRYOVERRIDES`,
`QUERYSEGMENT`, `QUERYSEGMENT2`, `QUERYSEGMENT3`, `UEFIFRAMEBUFFERRANGES`.

### 1.3 Which DDIs vanish `[A]`

MCDM's "Prohibited functions" list is normative — these pointers must **not**
be provided ([MCDM implementation guidelines](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/mcdm-implementation-guidelines)):

`DxgkDdiAcquireSwizzlingRange`, `DxgkDdiCheckMultiPlaneOverlaySupport{,2,3}`,
`DxgkDdiCommitVidPn`, `DxgkDdiControlDiagnosticReporting`,
`DxgkDdiControlInterrupt{,2}`, `DxgkDdiControlModeBehavior`,
`DxgkDdiCreateOverlay`, `DxgkDdiCreatePeriodicFrameNotification`,
`DxgkDdiCreateProtectedSession`, `DxgkDdiDestroyOverlay`,
`DxgkDdiDestroyPeriodicFrameNotification`, `DxgkDdiDestroyProtectedSession`,
`DxgkDdiDisplayDetectControl`, `DxgkDdiEnumVidPnCofuncModality`,
`DxgkDdiExchangePreStartInfo`, `DxgkDdiFlipOverlay`,
`DxgkDdiGetMultiPlaneOverlayCaps`, `DxgkDdiGetPostCompositionCaps`,
`DxgkDdiGetScanLine`, `DxgkDdiIsSupportedVidPn`, `DxgkDdiNotifyAcpiEvent`,
`DxgkDdiNotifyFocusPresent`, `DxgkDdiPostMultiPlaneOverlayPresent`,
`DxgkDdiPresent`, `DxgkDdiQueryConnectionChange`, `DxgkDdiQueryCurrentFence`.

And the WDDM 1.x display functions must also be absent: `DxgkDdiRenderGdi`,
`DxgkDdiRenderKm`, `DxgkDdiSetPointerPosition/Shape`, `DxgkDdiSetPalette`,
`DxgkDdiSetTimingsFromVidPn`, `DxgkDdiSetVidPnSourceAddress*`,
`DxgkDdiSetVidPnSourceVisibility`, `DxgkDdiSystemDisplayEnable/Write`,
`DxgkDdiUpdateActiveVidPnPresentPath`, `DxgkDdiRecommendFunctionalVidPn`,
`DxgkDdiRecommendMonitorModes`, `DxgkDdiRecommendVidPnTopology`,
`DxgkDdiQueryVidPnHWCapability`, `DxgkDdiStopDeviceAndReleasePostDisplayOwnership`,
`DxgkDdiSubmitRender`, target gamma/colorimetry/content-type setters, etc.

Minimum required set (same page): `AddDevice`, `BuildPagingBuffer`,
`CalibrateGpuClock`, `CloseAllocation`, `CollectDbgInfo`, `CreateAllocation`,
`CreateContext`, `CreateDevice`, `DescribeAllocation`, `DestroyAllocation`,
`DestroyContext`, `DestroyDevice`, `DpcRoutine`, `FormatHistoryBuffer`,
`GetNodeMetadata`, `GetStandardAllocationDriverData`, `InterruptRoutine`,
`OpenAllocation`, `PreemptCommand`, `QueryAdapterInfo`,
`QueryDependentEngineGroup`, `QueryDeviceDescriptor`, `QueryEngineStatus`,
`RemoveDevice`, `ResetDevice`, `ResetEngine`, `ResetFromTimeout`,
`RestartFromTimeout`, `SetPowerState`, `SetStablePowerState`,
`SetVirtualMachineData`, `StartDevice`, `StopDevice`, `Unload`,
`QueryChildStatus`, `QueryChildRelations`, `QueryConnectionChange`
(listed twice on the page — see OPEN-5). Note `DxgkDdiSetVirtualMachineData`
is in the *minimum* MCDM set even though it is a virtualization DDI.

INF contract (same page): `Class=ComputeAccelerator`,
`ClassGuid={F01A9D53-3FF6-48D2-9F97-C8A7004BE10C}`.

Architecture in one paragraph ([MCDM architecture](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/mcdm-architecture)):
OS scheduler owns SW queues; driver turns DDI work into DMA buffers on
contexts per engine; engines must complete DMAs in submission order and
support preemption (finish partial, cancel unstarted, save resumable state);
one address space per host process, switched by root page table pointer;
single-address-space devices are single-use (one process at a time, others
fail).

### 1.4 Headless ≠ compute-only `[A]`

"Headless" in Learn is a *firmware/boot* property, not a driver model:
Windows 8+ boots without graphics hardware via the in-box Basic Display
Driver's stub display; firmware signals VGA-not-present via FADT
`IAPC_BOOT_ARCH` and/or an empty VBE mode list, and must not present a
working UEFI GOP display ([Support for Headless Systems](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/support-for-headless-systems)).
A headless *system* can still run a full WDDM driver on a passed-through GPU
with no monitor attached; an MCDM adapter is a *driver-model* choice that
removes display from the contract entirely. The repo's VFIO guests (§2.3)
are headless-system-like today (virtual display attached for reachability,
per `docs/GPU_BRINGUP_GUIDE.md:24-26`) — that says nothing about MCDM caps.

### 1.5 What the repo's TCC-parity goals need `[A]`

`AGENTS.md:130` names `621.14` R620 TCC and `582.99` R580 TCC as exact-logic
parity baselines alongside the WDDM baselines; `docs/PARITY_AND_UNLOCKS.md:7-8`
repeats them as reference baselines. Reading those as *behavioural targets*
is legitimate; reading them as "implement the Microsoft TCC interface" is
not, because no such interface is published. What exists in-tree today:

- Escape codec: `KMD_QUERY_TCC_MODE = 0x0100_0140`
  (`src/common/abi/src/wddm.rs:250`), payload `KmdTccMode { mode_state: u8,
  reserved: [u8; 5] }` at `src/common/abi/src/wddm.rs:2100-2107`, layout test
  at `src/common/abi/src/wddm.rs:1389`.
- Handler: returns `payload[0] = 1` ("D0 / WDDM active") for
  `KMD_QUERY_TCC_MODE | KMD_NVML_QUERY_POWER_STATE`
  (`src/nvidia/src/rmapi/mod.rs:805-810`).
- RM persistent-mode/TCC controls `0x0000_027c | 0x0080_028a` return `OK`
  with no state change (`src/nvidia/src/rmapi/controls.rs:1274-1275`).
- Control panel displays the raw byte read-only, explicitly "No
  mode-switch action" (`docs/CONTROL_PANEL_SPEC.md:38`, surfaced at
  `apps/nvdriver-cpl/src/backend.rs:768`).

So the honest current state is: **a read-only TCC-mode query byte that always
answers 1, plus no-op persistent-mode controls**. To claim TCC *parity*
(inner meaning of the byte, mode-switch semantics, what Session-0/CUDA-only
scheduling object graph the stock TCC driver exposes) would require
evidence this repo does not have and Learn does not publish — it stays
UNVERIFIED (OPEN-1). To claim MCDM *compute-only* instead, the work is
well-defined and offline-checkable in stages (§3): it is a *different,
documented* target that happens to cover the same "GPU with no display"
deployment shape. Recommended wording discipline: say "MCDM compute-only
variant (in progress, offline model only)" vs "TCC-mode query byte (stock
parity UNVERIFIED)" — never merge the two claims.

### 1.6 Repo mapping: full-WDDM today, zero compute-only surface `[A]`

`fill_driver_caps_baseline` (`src/nvidia/src/rmapi/mod.rs:1862-1909`) zeroes
the buffer then writes a full-graphics profile: `MaxAllocationListSlotId =
0x1000` (`:1870`), pointer 64×64 + caps `0x3` (`:1874-1876`),
`MaxQueuedFlipOnVSync=1`, `FlipCaps=0x2` (`:1882-1883` — with the recorded
`[VM]` lesson that `FlipCaps=0` failed adapter start, `:1877-1881`),
SchedulingCaps `0x1d` (`:1885`), MemoryManagementCaps `0x62` =
`DedicatedPagingEngine|VirtualAddressingSupported|GpuMmuSupported`
(`:1886-1887`), 6 processing nodes (`:1891`), `WDDMVersion=0x2600`
(WDDM 2.6, `:1892-1893`), preemption 100/100 (`:1897-1898`),
`SupportNonVGA=1` (`:1902`), `SupportSurpriseRemoval=1` (`:1906`).
Against §1.1's MCDM must-zero list this conflicts on at least:
`MaxAllocationListSlotId`, pointer fields, `MaxQueuedFlipOnVSync`,
`FlipCaps`, `SupportNonVGA`, `DedicatedPagingEngine` (bit 1 of `0x62`).
The SchedulingCaps byte conflicts too: `0x1d` decoded against
`DXGK_VIDSCHCAPS` order (MultiEngineAware0, VSyncPowerSaveAware1,
PreemptionAware2, NoDmaPatching3, CancelCommandAware4, No64BitAtomics5,
LowIrqlPreemptCommand6 — [DXGK_VIDSCHCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_vidschcaps))
is MultiEngineAware|PreemptionAware|**NoDmaPatching=1**|CancelCommandAware
with **LowIrqlPreemptCommand=0**, against MCDM's `NoDmaPatching=FALSE` and
`LowIrqlPreemptCommand=TRUE` (§1.1). The repo comment at
`src/nvidia/src/rmapi/mod.rs:1884` decodes `0x1d` correctly; this spec now
carries that decode into the conflict list. (`ApertureSegmentCommitLimit`
at `:1872` is likewise must-zero and covered by the "at least" hedge.)
`MiscCaps` is never written, so `ComputeOnly` and `VirtualGpuOnly` are 0
(`out.fill(0)` at `:1866`; no other write in the function). Host test pinning
today's bytes: `src/nvidia/src/rmapi/mod.rs:3385-3398`.

Registration: `DriverInitializationData::init_in_place`
(`kernel-wddm/src/dxgk.rs:1376-1482`) registers interface version
`DXGKDDI_INTERFACE_VERSION_WDDM2_6` (`:1381`) **and** registers prohibited
MCDM display DDIs, among them `IsSupportedVidPn` (`:1416`),
`CommitVidPn` (`:1422`), `Present` (`:1433`), `GetScanLine` (`:1427`),
`ControlInterrupt{,2}` (`:1428`, `:1448`), `QueryCurrentFence` (`:1415`),
`EnumVidPnCofuncModality` (`:1418`), `SetVidPnSourceAddress{,Visibility}`
(`:1419-1421`), `AcquireSwizzlingRange` (`:1402`), `ExchangePreStartInfo`
(`:1476`), `QueryConnectionChange` (`:1475`), `DisplayDetectControl`
(`:1474`), `SystemDisplayEnable/Write` (`:1443-1444`),
`StopDeviceAndReleasePostDisplayOwnership` (`:1441-1442`).

StartDevice reports one video-present source and one child
(`kernel-wddm/src/dxgk.rs:2211-2215`); `QueryChildRelations` synthesizes one
DisplayPort-external child (`kernel-wddm/src/dxgk.rs:2491-2528`). Under the
legacy render-only definition (§0) that is the opposite of render-only:
sources/targets must be 0, or display DDIs must be null. Both profiles
cannot be served by one caps byte pattern; MCDM needs its own variant
function + its own registration table (or nulls), selected before
`DxgkInitialize`.

QueryAdapterInfo dispatch (`kernel-wddm/src/dxgk.rs:3861` ff.): `DriverCaps`
(`:3927`), `NumPowerComponents`→0 (`:3944-3952`), `QuerySegment[2|3|4]`
all routed to the Segment4 writer (`:3953-4016`) — MCDM forbids
`QUERYSEGMENT{,2,3}` (§1.2), so a compute variant must split these.
`DisplayDriverCapsExt` returns SUCCESS/0 (`:4082-4090`) and
`QueryColorimetryOverrides` returns SUCCESS/zeroed (`:4091-4106`) — both are
must-not-support types for MCDM (§1.2); today they are answered. Default arm
is `STATUS_NOT_SUPPORTED` (`:4287`), which is the correct MCDM answer for
the must-not list. `WddmDeviceCaps` answers `0x2600` (`:4276-4286`),
consistent with the caps byte.

INF: `Class = Display`, ClassGUID `{4d36e968-...}`
(`packaging/inf/nvdriver_wddm.inf:7-8`), `FeatureScore = CF` full
display/compute (`:140-141`) — the opposite class from MCDM's
`ComputeAccelerator` (§1.3).

Also relevant: `SupportPerEngineTDR` is never written by
`fill_driver_caps_baseline` (stays 0), yet MCDM *requires* TRUE (§1.1) while
the repo registers `QueryDependentEngineGroup/QueryEngineStatus/ResetEngine`
(`kernel-wddm/src/dxgk.rs:1437-1440`). That is a pre-existing full-WDDM
honesty gap, not an MCDM-specific one; flagged here because an MCDM caps
variant must not copy it (OPEN-2).

---

## 2. Virtualization: GPU-PV, Hyper-V DDA, and the repo's VFIO guests

### 2.1 GPU-PV (paravirtualization, WDDM 2.4+) `[A]`

Model ([GPU paravirtualization](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/gpu-paravirtualization),
available starting Windows 10 version 1803 / WDDM 2.4):

- Host keeps the real KMD. **There is no KMD in the guest** — a Microsoft
  Virtual Render Device (VRD) KMD replaces it only to load guest
  `dxgkrnl`; guest `dxgkrnl` marshals thunks to the host over VM bus
  channels. No VidMm/VidSch in the guest.
- Guest UMD is largely unchanged but must know its KMD calls cross the VM
  boundary, "**shouldn't** use any process context-related data (pointers,
  handles) in the private driver data" (guideline wording, not a hard
  must), cannot share memory with the host KMD, and must read
  host registry values via `pfnQueryAdapterInfoCb2` /
  `D3DKMTQueryAdapterInfo(KMTQAITYPE_QUERYREGISTRY)` because host KMD keys
  are not reflected into the guest.
- VM-bus message ceiling is **128 KiB**, not chunked by `dxgkrnl`: private
  data across a create burst (header + global + per-allocation × count)
  must fit one message. This is a hard design constraint on allocation-burst
  private-data sizes.
- Host KMD work for VMs runs in `vmmem.exe` context; `DxgkDdiCreateProcess`
  gains `hKmdVmWorkerProcess`, `pProcessName`, `VirtualMachineProcess` /
  `VirtualMachineWorkerProcess` flags so the KMD can link VM process → VM
  worker process. `DxgkDdiSetVirtualMachineData` passes VM info to the KMD;
  per its DDI page it distinguishes client GPU virtualization (isolation at
  the `dxgkrnl` level, VM work treated as a separate GPU client process)
  from server GPU virtualization (hypervisor-level isolation, guaranteed
  fixed GPU time slice, per-VM scheduling across priority bands/processes/
  contexts) ([DXGKDDI_SETVIRTUALMACHINEDATA](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_setvirtualmachinedata)).
- Secure VMs (Sandbox/MDAG-class): driver escapes forbidden except known
  escapes (`DriverKnownEscape`); IoMmu isolation required — VM creation
  fails without it; `SecureVirtualMachine` flag set in both
  `SetVirtualMachineData` and `QueryAdapterInfo`.
- DriverStore: guest UMD path translates host
  `…\DriverStore\FileRepository\<Dir>\x.dll` →
  guest `…\HostDriverStore\FileRepository\<Dir>\x.dll`; `CopyToVm*` INF
  `HKR` values copy files into guest `%windir%\system32`/`syswow64`.
- Guest IO space backs CPU-visible allocations (`GuestIoSpaceSizeInMb`,
  default 1000 MB); setup guidance is ≥8 GB VM IO space total.
- LDA in GPU-PV is opt-in via `DxgkCbIsFeatureEnabled(DXGK_FEATURE_LDA_GPUPV)`;
  absent that call, `dxgkrnl` assumes no LDA-GPU-PV support.

Gate cap: host KMD sets
[`DXGK_VIDMMCAPS::ParavirtualizationSupported`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_vidmmcaps)
"if it implements all the DDIs described" in the GPU-PV article. Bit
position 10 of the `DXGK_VIDMMCAPS.Value` bitfield (after
`OutOfOrderLock`0 … `NonCpuVisiblePrimary`9), i.e. `0x400`. Registry escape
hatch `GpuVirtualizationFlags` bit `0x1` *forces* the cap for all adapters
on the host — a lab tool, not a substitute for implementing the DDIs.

Repo state `[A]`: MemoryManagementCaps is `0x62` (§1.6), so
`ParavirtualizationSupported` (bit 10) and `IoMmuSecureModeSupported`
(bit 11) are both 0. There is no `DxgkDdiSetVirtualMachineData` slot or
handler anywhere in `kernel-wddm/src` or `src/common/abi/src`
(`grep` count 0 at `53cb4966`), and no `VirtualMachineProcess` handling in
`DxgkDdiCreateProcess`. The INF registers UMD DLL names directly
(`InstalledDisplayDrivers`/`UserModeDriverName`, `packaging/inf/nvdriver_wddm.inf`
AddReg block) with no `CopyToVm*` values. Conclusion: **GPU-PV guest support
is entirely unimplemented; nothing about the current driver may be described
as GPU-PV-capable**, and flipping bit 10 without the§2.1 DDI/process/128 KiB
work would be a false advertisement (exactly what the cap's definition
forbids).

MCDM-specific wrinkle `[A]`: the MCDM guidelines say
`ParavirtualizationSupported` should be FALSE for "MCDM host drivers that
support the virtualization of the device through the GPU partitioning
interface (GPU-P with SR-IOV)" and TRUE for "drivers for physical machines
without GPU-P support or guest drivers of vGPUs exposed through GPU-P"
([MCDM implementation guidelines](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/mcdm-implementation-guidelines)).
This looks inverted relative to the GPU-PV article's host-sets-the-cap rule
and is recorded as OPEN-4 rather than resolved by preference.

`MiscCaps.VirtualGpuOnly` (bit 2, WDDM 2.5+) means "The adapter should not
be used by Direct3D applications on the host"
([DXGK_DRIVERCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_drivercaps)) —
a usage hint for host-side partitioning setups, **not** a GPU-PV
implementation claim. Repo: never written, hence 0 (§1.6).

### 2.2 Hyper-V Discrete Device Assignment (DDA) `[A]`

DDA ([Plan for deploying devices using DDA](https://learn.microsoft.com/en-us/windows-server/virtualization/hyper-v/plan/plan-for-deploying-devices-using-discrete-device-assignment),
[Deploy graphics devices using DDA](https://learn.microsoft.com/en-us/windows-server/virtualization/hyper-v/deploy/deploying-graphics-devices-using-dda),
[Plan for GPU acceleration](https://learn.microsoft.com/en-us/windows-server/virtualization/hyper-v/plan/plan-for-gpu-acceleration-in-windows-server)):

- The **entire PCIe device** is passed to one guest; the guest installs the
  vendor driver "like normal … as though you were running on a bare metal
  system". No host driver required; no mitigation driver unless the vendor
  ships one (absent one, dismount needs `-Force`, trusted-tenants-only).
- Platform requirements: server-class hardware, native PCIe control, PCIe
  Root Complex **ACS** so traffic is forced through the IOMMU; devices using
  legacy INTx interrupts are **not supported** (MSI required `[A]` —
  inference from the INTx exclusion, not stated verbatim on the page).
- MMIO: default VM low 128 MB / high 512 MB is usually insufficient for a
  GPU; raise via `Set-VM -LowMemoryMappedIoSpace/-HighMemoryMappedIoSpace`
  (examples 3 GB / 33280 MB) sized from the SurveyDDA script plus buffer;
  `GuestControlledCacheTypes $true` for write-combining BAR access.
- While a device is attached: no VM save/restore, no live migration, no
  dynamic memory, no HA cluster (pre-2025; clustered GPU pools are a later,
  separately-gated feature).
- Troubleshooting guidance confirms DDA and GPU-P cannot assign the same GPU
  simultaneously, and only one GPU partition per VM for GPU-P
  ([Troubleshooting Hyper-V GPU assignment](https://learn.microsoft.com/en-us/troubleshoot/windows-server/virtualization/troubleshoot-hyper-v-gpu-assignment-partitioning-passthrough-issues)).

KMD-visible differences vs bare metal `[A]` (inference from the above, marked
as such): the DDI contract is unchanged — same driver, same caps, same DDIs.
What changes is everything *under* the driver:

- **BAR visibility**: BARs arrive as guest MMIO windows whose addresses/sizes
  come from the guest's translated resource list, not host-physical
  addresses. The repo already consumes exactly this form:
  `DxgkCbGetDeviceInformation` → `translated_resource_list` →
  `extract_all_bars_from_cm_resource_list`
  (`kernel-wddm/src/dxgk.rs:1829-1864`, `kernel-wddm/src/pci.rs:85`), then
  `MmMapIoSpaceEx` (`kernel-wddm/src/pci.rs:32-43`). No code change is
  implied by DDA for BAR handling *provided* the VM MMIO gap is sized (§2.2
  bullet 3) — an undersized gap presents as "device not usable", not as a
  driver bug. Write-combining (`GuestControlledCacheTypes`) is a VM-setting
  property, again outside the KMD.
- **Interrupt model**: INTx devices are inadmissible; MSI/MSI-X must work
  through IOMMU interrupt remapping. Repo INF already declares
  `MSISupported=1, MessageNumberLimit=1`
  (`packaging/inf/nvdriver_wddm.inf:164-168`), and caps
  `InterruptMessageNumber` is never written by `fill_driver_caps_baseline`
  (offset `+0x024` stays 0 through `out.fill(0)`,
  `src/nvidia/src/rmapi/mod.rs:1866`; offset derived `[A]` from struct order
  in [DXGK_DRIVERCAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_drivercaps)
  anchored by the repo's verified `+0x018/+0x01c/+0x020` writes at
  `:1874-1876`). Whether message-number 0 is correct under DDA remapping is
  OPEN-6 — DDA changes delivery, not the caps field's meaning, but nothing
  in-tree has exercised it.
- **FLR / reset**: function-level reset inside a guest goes through the
  standard bus-driver interface, not direct config-space poking:
  [`GUID_DEVICE_RESET_INTERFACE_STANDARD`](https://learn.microsoft.com/en-us/windows-hardware/drivers/kernel/working-with-guid-device-reset-interface-standard)
  (function-level reset "restricted to a specific device … device stays
  connected", bus driver or ACPI `_RST` may implement it). The repo already
  does this correctly: `try_function_level_reset`
  (`kernel-wddm/src/pci.rs:191`, doc at `:182-187`) queries the V2 interface,
  prefers in-place FLR variants, asserts single-device scope, and is invoked
  from StartDevice retry paths (`kernel-wddm/src/dxgk.rs:2025`, `:2099`).
  Under DDA/VFIO the *hypervisor* owns device assignment; whether an
  in-guest FLR request is honoured depends on the hypervisor's device model
  (OPEN-7) — the KMD-side contract is already the sanctioned one.
- **No display**: a DDA guest with no monitor attached still runs the full
  WDDM driver; display absence is a VidPn/child-topology fact (§1.4), not a
  reason to flip MCDM caps. Conversely an MCDM driver (§1) would work under
  DDA unchanged — the two axes (driver model × placement) are orthogonal.
  This orthogonality is `[A]` inference from the two contracts, not a tested
  combination.

### 2.3 What the repo's VFIO test setup already implies `[A]`

Repo facts: testing prefers "a disposable VFIO Windows VM (QEMU/KVM on a
Linux host with `vfio-pci`, or Hyper-V Discrete Device Assignment)"
(`docs/GPU_BRINGUP_GUIDE.md:14`); harness is Q35/OVMF, single isolated
IOMMU-group GPU, virtual display kept attached during compute bring-up
(`:24-26`); `docs/HOST_SAFETY_PREFLIGHT.md:1-40` gates launches on IOMMU
group membership, AER/link state, prior-boot cleanliness. Every live result
in `docs/PARITY_AND_UNLOCKS.md` is tagged `[VM]` precisely because it ran in
such a guest (its evidence-tag note, line 10).

Implications, stated carefully:

1. **VFIO guest ≡ DDA guest from the KMD's seat `[A]`.** Both hand the guest
   a real PCIe function (BARs via translated resources, MSI through IOMMU
   remapping, FLR via the guest bus stack). The repo's existing `[VM]`
   evidence therefore *does* exercise the same guest-visible contract a
   Hyper-V DDA deployment would present — but it does not verify Hyper-V
   host-side steps (dismount, MMIO-gap sizing, ACS) and must not be quoted
   as "DDA verified on Hyper-V". Correct claim: "verified in a VFIO
   passthrough guest `[VM]`; DDA guest contract is the same shape `[A]`".
2. **VFIO evidence says nothing about GPU-PV `[A]`.** GPU-PV has no guest
   KMD, no guest BARs of the physical device, and a 128 KiB VMBus ceiling
   (§2.1). No `[VM]` run in this repo has ever exercised that path.
3. **Host-side differences that *do* leak into evidence `[A]`**: IOMMU group
   isolation quality (ACS-equivalent), MMIO gap sizing, and hypervisor FLR
   honouring are properties of the specific host setup. A `[VM]` pass on
   QEMU/KVFIO does not transfer those properties to a Hyper-V host, and a
   failure could belong to either layer (see `docs/VM_RUN_PROTOCOL.md`
   host-journal collection). Keep `[VM]` claims pinned to the harness that
   produced them.
4. **Secure Boot/testsigning is a guest-firmware property, not a virt-model
   property**: the repo already documents it in the VFIO context
   (`docs/GPU_BRINGUP_GUIDE.md:40-52`); DDA Gen-2 guests have the same
   constraint shape. No caps/DDI consequence.

---

## 3. Ranked offline-provable steps `[A]`

All steps below are host-only (no VM/GPU/deploy). Ranked by
claim-unblocking value per effort. None of them, alone or together, upgrades
any claim to `[VM]`/`[H]`.

1. **Pin the unwritten caps offsets.** Add `offset_of!`-style asserts for
   `InterruptMessageNumber` (+0x024 candidate), `SupportPerEngineTDR`
   (+0x21A derived — see OPEN-3) and `MiscCaps.Value` (+0x240 derived) in
   `fill_driver_caps_baseline`'s module, derived from a compiler record-layout
   dump of the public WDK header (the method already used in
   `docs/UMD_D3D11_CONTRACT.md` §3/§6). Until pinned, do not write
   `ComputeOnly`/`VirtualGpuOnly` bits. *Proves: byte positions.* [V]-able.
2. **Pure compute-caps model + tests (no KMD change).** In `nv-win-core`,
   add `fill_driver_caps_compute_only()` implementing §1.1's must-set/
   must-zero tables (incl. SchedulingCaps `LowIrqlPreemptCommand=TRUE`,
   `NoDmaPatching=FALSE`, `VSyncPowerSaveAware=FALSE`; MemoryManagementCaps
   with `GpuMmuSupported`, `DedicatedPagingEngine=FALSE` — note this differs
   from today's `0x62`). Host tests assert every must-zero byte is 0 and
   `ComputeOnly` bit (MiscCaps bit 3) set. *Proves: caps-table compliance
   against Learn text.* [V]-able. Does not prove OS acceptance.
3. **DDI-table diff audit as a test.** Encode MCDM's prohibited list (§1.3)
   as a data table; test asserts which slots `init_in_place`
   (`kernel-wddm/src/dxgk.rs:1376-1482`) would have to null for a compute
   variant, and that the minimum-required set (§1.3, incl.
   `SetVirtualMachineData`) is present/shaped. Output is a gap list, not a
   driver change. *Proves: distance to the published table.* [V]-able.
4. **INF variant text (not installed).** Draft a `ComputeAccelerator` INF
   (`ClassGuid={F01A9D53-...}`) beside the tracked Display INF, plus a
   checker asserting class/divergence and absence of
   `InstalledDisplayDrivers` display-UMD keys. *Proves: packaging shape
   only.* [V]-able as a text test.
5. **GPU-PV readiness gap list.** From §2.1: bit-10 audit (today 0),
   `SetVirtualMachineData` absence, `CreateProcess` VM-flag absence,
   128 KiB private-data budget for current allocation-create bursts
   (measure worst-case `pfnAllocateCb` private bytes in-tree). Publish as a
   table; no cap flipping. *Proves: current distance, honestly.* [A]/[V].
6. **Docs/claims hygiene.** Keep `PARITY_AND_UNLOCKS` TCC rows worded as
   "query byte, semantics UNVERIFIED" (§1.5); add this spec to the
   `AGENTS.md` pointer map so `tools/audit_docs_index.py` reports 0 orphans
   (the index entry is the deliverable's inbound link). *Proves: index
   hygiene.* [V] via the audit tool.

Explicitly **not** offline-provable: OS acceptance of an MCDM caps/DDI
profile, DDA-on-Hyper-V behaviour, GPU-PV negotiation, FLR honouring by any
hypervisor, TCC byte semantics. Each needs its own `[VM]` evidence later,
under Orchestrator/user gates — out of scope here.

---

## 4. Claim discipline: safe to claim vs must stay unclaimed `[A]`

| Claim | Verdict | Basis |
|---|---|---|
| "Current driver is full-graphics WDDM (Display class, 1 VidPn source/child, display DDIs registered)" | **Safe** `[A]` | §1.6 file:line |
| "Caps report WDDM 2.6, `PagingNode=2`, 6 nodes, per-engine TDR not claimed" | **Safe** `[A]` | `fill_driver_caps_baseline` §1.6; note `SupportPerEngineTDR` unwritten (OPEN-2) |
| "TCC-mode query escape answers byte 1 read-only; no mode switch exists" | **Safe** `[A]` | §1.5 |
| "An MCDM compute-only variant is *specified* (caps/DDI/INF tables) and offline-modelled" | **Safe once step 1–4 land**, tagged `[A]`/`[V]` | §1.1–1.3, §3 |
| "VFIO `[VM]` results exercise the same guest-visible contract as Hyper-V DDA" | **Safe as `[A]` inference**, pinned to harness | §2.3(1) |
| "Driver uses the sanctioned `GUID_DEVICE_RESET_INTERFACE_STANDARD` FLR path" | **Safe** `[A]` | `kernel-wddm/src/pci.rs:191` |
| "Compute-only / MCDM driver (OS-accepted, CUDA-via-MCDM works)" | **Must stay unclaimed** | No variant exists; OS acceptance is `[VM]`-only |
| "TCC parity / TCC mode semantics match stock 621.14/582.99" | **Must stay unclaimed** | Byte meaning UNVERIFIED (OPEN-1); no Learn TCC contract |
| "GPU-PV / vGPU capable", "ParavirtualizationSupported" | **Must stay unclaimed** | Bit 10 = 0, no `SetVirtualMachineData`, no VM-process handling (§2.1) |
| "Hyper-V DDA verified" | **Must stay unclaimed** (VFIO `[VM]` ≠ Hyper-V host verification) | §2.3(1) |
| "VirtualGpuOnly partitioning support" | **Must stay unclaimed** | Bit never written; hint ≠ implementation (§2.1) |
| "Headless-system support" as a driver feature | **Must stay unclaimed** — it is a firmware/OS-boot property (§1.4), and the repo's driver has never been run display-less by design (virtual display attached, `GPU_BRINGUP_GUIDE.md:26`) | §1.4 |

---

## 5. OPEN questions `[A]`

- **OPEN-1 (TCC semantics):** What does `KmdTccMode.mode_state` byte 1 mean,
  and what object/scheduling surface does stock TCC expose (Session 0,
  pinned-allocation behaviour)? No Learn source; needs stock-behaviour
  evidence under the clean-room rules before any parity wording. Until then
  the byte is display-only.
- **OPEN-2 (PerEngineTDR honesty):** `fill_driver_caps_baseline` never sets
  `SupportPerEngineTDR` although the reset-engine DDIs are registered
  (§1.6). Is bit 0 the intended honest answer today, and which reset paths
  does `dxgkrnl` then actually call? Affects both full-WDDM and any MCDM
  variant (MCDM mandates TRUE).
- **OPEN-3 (MiscCaps/InterruptMessageNumber/SupportPerEngineTDR offsets):**
  Byte offsets inside `DXGK_DRIVERCAPS` for `MiscCaps.Value`,
  `InterruptMessageNumber` and `SupportPerEngineTDR` are derived from struct
  order, not compiler-pinned in-tree. Derivations `[A]`, anchored by
  repo-verified writes (`SupportNonVGA` BOOLEAN at `+0x218`,
  `src/nvidia/src/rmapi/mod.rs:1901-1902`; `SupportSurpriseRemoval` at
  `+0x238`, `:1905-1906`): `SupportSmoothRotation +0x219`,
  **`SupportPerEngineTDR +0x21A`**, and **`MiscCaps.Value +0x240`** (after
  `MaxQueuedMultiPlaneOverlayFlipVSync` UINT at `+0x23C`). Step 1 of §3 must
  pin all three before any bit is written. Size note: in-tree writer accepts
  `0x23c..0x250` B buffers (`src/nvidia/src/rmapi/mod.rs:1860`); the variant
  must re-check minimum-size behaviour for older `dxgkrnl` expectations.
- **OPEN-4 (MCDM `ParavirtualizationSupported` rule):** MCDM guidelines'
  FALSE-for-GPU-P-host / TRUE-otherwise wording (§2.1) vs GPU-PV article's
  host-sets-cap rule. Which applies to a compute-only host driver that also
  partitions? Needs a Learn clarification or an `[VM]` experiment later;
  default FALSE (no false advertisement) until resolved.
- **OPEN-5 (MCDM minimum list duplication):** `DxgkDdiQueryConnectionChange`
  appears in both the MCDM minimum-required list *and* the prohibited list
  on the same Learn page (§1.3). Prohibited presumably wins, but the page
  contradicts itself; record, don't guess. Similarly
  `DxgkDdiQueryDeviceDescriptor` is listed twice in the minimum set.
- **OPEN-6 (InterruptMessageNumber under passthrough):** Caps field is 0
  today (§2.2). Correct value/message under DDA/VFIO MSI remapping is
  untested; INF already limits MSI to 1 message.
- **OPEN-7 (FLR honouring by hypervisor):** In-guest FLR via
  `GUID_DEVICE_RESET_INTERFACE_STANDARD` is the sanctioned KMD contract
  (§2.2), but whether QEMU/VFIO and Hyper-V honour it identically (in-place
  vs doorbell-reset semantics, BAR restoration) is hypervisor-specific and
  `[VM]`-only to settle.
- **OPEN-8 (Single-process MCDM carve-out applicability):** GA10x+ parts have
  GPU-MMU, so the no-MMU single-use exception (§1.1) should not apply — but
  the per-arch `GpuMmuSupported` story (V1/V2/V3 page tables) vs MCDM's
  "virtual addressing required" needs a per-arch mapping table before any
  compute variant claims an arch.

---

## References (Microsoft Learn unless noted)

- [DXGK_DRIVERCAPS (d3dkmddi.h)](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_drivercaps)
- [DXGK_VIDMMCAPS (d3dkmddi.h)](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_vidmmcaps)
- [DXGK_VIDSCHCAPS (d3dkmddi.h)](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_vidschcaps)
- [Microsoft Compute Driver Model overview](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/mcdm)
- [MCDM architecture](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/mcdm-architecture)
- [MCDM kernel-mode driver implementation guidelines](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/mcdm-implementation-guidelines)
- [WDDM Driver and Feature Caps](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/wddm-driver-and-feature-caps)
- [Support for Headless Systems](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/support-for-headless-systems)
- [GPU paravirtualization](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/gpu-paravirtualization)
- [Working with GUID_DEVICE_RESET_INTERFACE_STANDARD](https://learn.microsoft.com/en-us/windows-hardware/drivers/kernel/working-with-guid-device-reset-interface-standard)
- [Plan for deploying devices using Discrete Device Assignment](https://learn.microsoft.com/en-us/windows-server/virtualization/hyper-v/plan/plan-for-deploying-devices-using-discrete-device-assignment)
- [Deploy graphics devices using Discrete Device Assignment](https://learn.microsoft.com/en-us/windows-server/virtualization/hyper-v/deploy/deploying-graphics-devices-using-dda)
- [Plan for GPU acceleration in Windows Server](https://learn.microsoft.com/en-us/windows-server/virtualization/hyper-v/plan/plan-for-gpu-acceleration-in-windows-server)
- [Troubleshooting Hyper-V GPU assignment, partitioning, and passthrough](https://learn.microsoft.com/en-us/troubleshoot/windows-server/virtualization/troubleshoot-hyper-v-gpu-assignment-partitioning-passthrough-issues)
- [DxgkDdiSetVirtualMachineData](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_setvirtualmachinedata)
- [DXGK_WDDMDEVICECAPS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_wddmdevicecaps)
- [DXGK_QUERYADAPTERINFOTYPE](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ne-d3dkmddi-_dxgk_queryadapterinfotype)

Repo files cited: `AGENTS.md`, `docs/PARITY_AND_UNLOCKS.md`,
`docs/GPU_BRINGUP_GUIDE.md`, `docs/HOST_SAFETY_PREFLIGHT.md`,
`docs/CONTROL_PANEL_SPEC.md`, `docs/VM_RUN_PROTOCOL.md`,
`src/nvidia/src/rmapi/mod.rs`, `src/nvidia/src/rmapi/controls.rs`,
`src/common/abi/src/wddm.rs`, `kernel-wddm/src/dxgk.rs`,
`kernel-wddm/src/pci.rs`, `packaging/inf/nvdriver_wddm.inf`,
`apps/nvdriver-cpl/src/backend.rs` — all at `53cb4966`.
