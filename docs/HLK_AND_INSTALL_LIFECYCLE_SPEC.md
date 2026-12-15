# HLK/WHCP categories and install lifecycle spec `[A]`

**[A]** Static, clean-room specification on base `53cb4966`. Sources are
public Microsoft Learn pages (every URL cited inline) and this
repository's own files (cited as `path:line`). No HLK run, no VM run,
and no hardware execution was performed for this document: nothing here
is `[VM]` or `[H]`, and no category below is claimed passable today
unless its row says so explicitly. Repo DDI status is taken from
[docs/WDDM_STUB_INVENTORY.md](WDDM_STUB_INVENTORY.md) (90 handlers: 66
`implemented`, 16 `trivial_noop`, 4 `not_supported`, 4
`logging_or_partial`, machine-generated `[A]`) and the ranked fixes in
[docs/DDI_STUB_TRIAGE.md](DDI_STUB_TRIAGE.md) (rows R-1..R-5, #6..#15).

## 0. Bottom line `[A]`

**[A]** Three blockers rank above everything else, all in the PnP
lifecycle rather than in any single test job:

1. **PnP start does not yet perform the WDDM 1.2+ handoff the contract
   requires.** No `DxgkCbAcquirePostDisplayOwnership` call exists in
   `kernel-wddm/src/` (grep, `[A]`), and no source-visibility-FALSE /
   black-fill sequencing is evidenced in `dxgk_ddi_start_device`
   (`kernel-wddm/src/dxgk.rs:1799`). Learn requires the driver to
   acquire post-display ownership at start/resume, keep targets
   invisible-but-synced (black pixels) until the first frame, and —
   on UEFI failure — leave the GOP mode intact for BasicDisplay or
   return `STATUS_GRAPHICS_STALE_MODESET` (which bugchecks by design)
   [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/plug-and-play--pnp--start-and-stop-cases).
2. **PnP stop-and-release currently reports success with a zeroed
   display-info block.** `dxgk_ddi_stop_device_and_release_post_display_ownership`
   zeroes 0x28 bytes and delegates to StopDevice
   (`kernel-wddm/src/dxgk.rs:7695`). Learn permits zero
   Width/Height only in the narrow two-adapter/no-monitor POST case;
   otherwise success requires a framebuffer BasicDisplay can scan out
   at the current resolution, and failure instead falls through to
   plain StopDevice (headless BasicDisplay on UEFI) [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/plug-and-play--pnp--start-and-stop-cases).
3. **Upgrade-over-running-driver is not yet reboot-free by
   construction.** The service is demand-start (file-backed since
   Windows 10), but the INF `CopyFiles` entry carries no
   `COPYFLG_IN_USE_RENAME` (0x00004000)
   (`packaging/inf/nvdriver_wddm.inf:145`), which Learn names as the
   step that avoids a second restart when replacing a running
   file-backed driver [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/avoiding-system-restarts-during-device-installations).

**[A]** Everything else (rendering, VidMm paging, TDR stress) is real
work but is honestly gated by caps today in several places; HLK will
find whatever the caps advertise, so caps honesty (section 2, step
S6) is the multiplier that keeps unimplemented areas from becoming
false passes or hangs on a rig.

## 1. Which HLK/WHCP categories apply `[D]`/`[A]`

### 1.1 Framework facts `[D]`

- **[D]** The Windows Hardware Lab Kit is the test framework for
  Windows 11/10/Server 2016+; qualifying for the Windows Hardware
  Compatibility Program (WHCP) requires passing the applicable HLK
  tests **using the HLK version matching the target OS**, and
  certification may use the pre-built Virtual HLK (VHLK)
  [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/).
- **[D]** WHCP flow: EV code-signing certificate → register for the
  Hardware Developer Program → HLK-test → submit a signed `.hlkx`
  package to the Partner Center hardware dashboard (all submissions
  must be digitally signed; symbols encouraged) → dashboard-signed
  driver becomes eligible for Windows Update distribution;
  attestation signing alone cannot publish to Windows Update for
  retail audiences [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/get-started-with-the-hardware-dashboard),
  [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/getstarted/step-8-create-a-submission-package),
  [D](https://learn.microsoft.com/windows-hardware/drivers/dashboard/driver-signing-offerings).
- **[D]** The public Product Type Matrix (last updated 2019-01-18;
  treat as structural, not current-playlist, evidence) assigns a
  **full** "Graphics Adapter" product type the feature stack
  `AdapterBase` + `AdapterRender` + `WDDM` (+`.Display`/`.Render`/
  `.DisplayRender`) + one increment per WDDM version
  (`WDDM11`, `WDDM12`, `WDDM13`, `WDDM20.DisplayRender`, …), and
  narrower `DisplayOnly` / `RenderOnly` product types that drop the
  other half [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/user/hlk-product-type-matrix).
  Newer test pages express the same gating as versioned
  `*.CoreRequirement` specifications (e.g. `Device.Graphics.WDDM20.CoreRequirement`,
  `…WDDM22…`, `…WDDM26…`, `…WDDM27…`) [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/23f5342a-a1ad-4edc-ad58-9301669eed09),
  [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/dd947917-4c21-4d14-a4fe-855d9ae4072d),
  [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/3a6aac93-619b-4d57-b645-b9b86d74fcb8).
  **Which exact playlist a current HLK assigns to this INF is OPEN**
  (section 4, Q1) — it must be read from HLK Studio on the rig, not
  guessed here.
- **[D]** Rig prerequisites for graphics certification: at least two
  test computers per discrete device family in the INF, in one
  machine pool; at least two adapters per family, one multi-display
  capable with a monitor attached and enabled; a DDC2B/EDID monitor
  per test computer; feature hardware (stereo, HDCP, composite…)
  wherever the adapter claims the feature; "Full WDDM drivers must
  support OPM/COPP if they have a capable connector/monitor"
  [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/graphic-adapter-or-chipset-testing-prerequisites).
- **[D]** The Static Tools Logo Test enforces CodeQL "Must-Fix"
  queries for kernel submissions, but **graphics drivers are
  currently excluded** from the requirement (CodeQL still
  recommended) [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/6ab6df93-423c-4af6-ad48-8ea1049155ae).
  Our PE-hygiene gate is the in-repo analogue, not a substitute
  claim.

### 1.2 Category map: what each exercises, our status, honesty debt, rig `[A]`/`[D]`

Status shorthand: **impl** = inventory `implemented`; **noop** =
`trivial_noop`; **NS** = `not_supported`; **partial** =
`logging_or_partial` (all `[A]`, [docs/WDDM_STUB_INVENTORY.md](WDDM_STUB_INVENTORY.md)).

| # | HLK category (spec family) | Representative public test | DDIs exercised | Repo status `[A]` | Honest-before-pass | Rig need |
|---|---|---|---|---|---|---|
| C1 | **Version gate** — `System.Client.Graphics.WDDM` | Windows Client System Check for WDDM 1.1+ [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/7d52aeb9-54fb-46fb-a7bb-3a82a097e4d4) | `QueryAdapterInfo(DRIVERCAPS)` → `WDDMVersion`; adapter start must succeed | caps write `WDDMv2_6` (0x2600) at `src/nvidia/src/rmapi/mod.rs:1892`; StartDevice reports SUCCESS even when GSP boot fails (local RmServer fallback, `dxgk.rs:1933`) | Decide what SUCCESS means: Learn's start-success case requires the driver "ready to set to a valid mode" [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/plug-and-play--pnp--start-and-stop-cases) — a GSP-less start that cannot modeset must not claim it. Also reconcile INF `FeatureScore = CF` "WDDM 3.x" (`packaging/inf/nvdriver_wddm.inf:140`) vs caps 2.6 (Q2) | 1 machine, this test alone is trivial |
| C2 | **AdapterBase** — `Device.Graphics.AdapterBase` | family-wide base jobs in the matrix [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/user/hlk-product-type-matrix) | `DriverEntry`/`DxgkInitialize`, `AddDevice`, `StartDevice`, `QueryAdapterInfo` (caps, segments, perfdata), `Escape`, `StopDevice`, `RemoveDevice`, `Unload` | Add/Start/Stop/Remove/Unload all **impl** (`dxgk.rs:1738,1799,2223,2373,3850`); Stop/Remove are budget-bounded with a leak-safe poller-timeout SUCCESS path (`dxgk.rs:2273,2410`, [docs/STOP_DEVICE_LATENCY.md](STOP_DEVICE_LATENCY.md)) | Repeated stop/start cycles after a *degraded* (poller-timeout) stop: today the context and poller intentionally survive; a second StartDevice on that context is only model-tested (`stop_budget_model`) [V], not proven in the DDI | HLK machine pool (C-rig below); stop/start cycling is exactly what this family drives |
| C3 | **Display base + EDID/monitor** — `WDDM.Display`, `Device.Display.Monitor.EDID` | Test for EDID Requirements (native timing, named/serial/physical-size EDID rules) [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/b97fb72d-0f43-48e1-82e3-3af4c5bc96ca); Monitor Descriptor Native Timing [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/2d1aed5f-314f-4070-916b-7fea26870720) | `QueryChildRelations` (**partial**), `QueryChildStatus` (impl), `QueryDeviceDescriptor` (impl, EDID parse in `docs/EDID_PARSER.md`), `DisplayDetectControl` (R-1 fixed: poll refused for AlwaysConnected child [A] [docs/DDI_STUB_TRIAGE.md](DDI_STUB_TRIAGE.md):51) | StartDevice hard-codes 1 present source / 1 child (`dxgk.rs:2209`) | HLK prereq expects secondary heads connected+enabled and ≥1 multi-display system per family [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/graphic-adapter-or-chipset-testing-prerequisites); a 1-source/1-child driver needs the assigned product type confirmed (Q1) before any EDID job is meaningful | EDID/DDC2B monitor per machine; second head where claimed |
| C4 | **VidPn modeset** — `WDDM.DisplayRender`, `WDDM12.Display` (incl. **`PnpStopStartSupport`**) | Seamless-transition + PnP start/stop contract pages name `Device.Graphics.WDDM12.Display.PnpStopStartSupport` and `…DisplayOutputControl` as the certification specs [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/plug-and-play--pnp--start-and-stop-cases), [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/seamless-state-transitions-in-wddm-1-2-and-later) | `IsSupportedVidPn`, `RecommendFunctionalVidPn`, `RecommendMonitorModes`, `EnumVidPnCofuncModality`, `SetVidPnSourceAddress[/Mpo3]`, `SetVidPnSourceVisibility`, `CommitVidPn`, `UpdateActiveVidPnPresentPath` (**noop**, triage #10, status numeric OPEN), `GetScanLine`, `SetTimingsFromVidPn`, `QueryVidPnHwCapability` — all impl except the one noop | Gate-5 modeset is still deny-by-default in the model (`hw_gate` DENY; [docs/GATE5_ROLLBACK.md](GATE5_ROLLBACK.md) forward steps 0..13) | This is the #1 blocker pair (section 0): post-display ownership acquire, black-fill/visibility sequencing on start **and** stop, GOP-preserving failure exits. `StopDeviceAndReleasePostDisplayOwnership` zero-success must become either real mode info or an honest failure (failure ⇒ OS calls StopDevice; UEFI BasicDisplay headless) [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/plug-and-play--pnp--start-and-stop-cases) | UEFI+GOP machine (the failure-exit rules differ BIOS vs UEFI); HLK pool |
| C5 | **Present/flip/vsync** — `WDDM.DisplayRender.Base`, WDDM22/26 increments | Periodic frame notification (WDDM22 "precision at various points of the VSync interval") [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/dd947917-4c21-4d14-a4fe-855d9ae4072d); OS-based VRR (WDDM26) [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/3a6aac93-619b-4d57-b645-b9b86d74fcb8); WDDM Overlay (UMD+KMD overlays, no crash/hang) [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/7cbc46ba-9b13-4970-aba4-7ca1f585668f) | `Present` (impl), `PresentToHwQueue` (**NS**), `GetScanLine` (impl), `ControlInterrupt2/3` (impl), `QueryConnectionChange` (**partial**, honest `ALREADY_COMPLETE`), gamma/content-type/colorimetry setters (**noop** ×4, triage R-4: unreachable-by-caps because the WDDM 2.2 cap bits are written zero) | `FlipCaps = FlipOnVSyncMmIo` + `MaxQueuedFlipOnVSync = 1` are advertised and load-bearing for start (`src/nvidia/src/rmapi/mod.rs:1878`, #153 note) | Do not advertise (or keep advertising without completion): every flip path the caps invite must complete from hardware vblank, not software ticks — see [docs/CAPS_HANDSHAKE_AUDIT.md](CAPS_HANDSHAKE_AUDIT.md) H2/H3. Gamma-family setters stay dormant only while caps write zero; claiming the caps without programming the LUT would flip R-4 from dormant-lie to live failure | VRR-capable/HDR monitor only if claimed; precision tests need a real scanout clock |
| C6 | **AdapterRender / D3D** — `Device.Graphics.AdapterRender.*`, D3D10/11/12 cores | Capscheck / D3D Lines measure the *minimum* DirectX level actually supported [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/b64cd1af-2ba3-4855-8ff9-cb2afda34870), [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/20fd14c7-de9c-441f-a19e-83bcc81af488); Dynamic Resources renders and pixel-compares vs the reference rasterizer [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/a3485ad7-1aac-4cae-867b-29ef6959bf51) | UMD `GetCaps`/`CheckFormatSupport`/`CheckMultisampleQualityLevels` + KMD `CreateAllocation`/`SubmitCommandVirtual`/`Render` | UMD baseline build: 124/150 device slots `returns 0`, 23 `E_NOTIMPL`, 2 `partial` ([docs/UMD_SLOT_AUDIT.md](UMD_SLOT_AUDIT.md):29); warp-delegate is the only path that actually renders today [A] | Render HLK cannot pass until the UMD truly renders (or the assigned product type is honestly DisplayOnly, which the current full INF does not claim — Q1). Caps must report only the FL/formats proven ([docs/CAPS_HANDSHAKE_AUDIT.md](CAPS_HANDSHAKE_AUDIT.md) H5) | Any HLK machine; these jobs are the bulk of run time |
| C7 | **VidMm paging** — `WDDM20.CoreRequirement` (Offer/Reclaim, MakeResident, page-fault, Lock/BAR1) | LockConfirm-through-BAR1: locked-surface contents must survive page-in/out while CPU-written via BAR1 [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/23f5342a-a1ad-4edc-ad58-9301669eed09); Map-Default-Texture layout/swizzle correctness [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/caa1894d-f474-4d31-819b-755bcb39bbed); MoveTest segment moves preserve contents [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/4d0c5336-5b63-4518-8828-5ab96f6f7d3e) | `Create/Destroy/Describe/OpenAllocation` (Open is **partial**), `CloseAllocation` (fixed honest-null, triage #6), `BuildPagingBuffer`, `SetRootPageTable`, `GetRootPageTableSize` (fixed page-multiple, triage #5), `Map/UnmapCpuHostAperture`, `Acquire/ReleaseSwizzlingRange` (NS+noop consistent pair, triage #13) | `MemoryManagementCaps = 0x62` advertises DedicatedPagingEngine + VirtualAddressing + GpuMmu (`rmapi/mod.rs:1886`) | Every advertised paging bit must survive Offer/Reclaim and induced page faults on real GMMU tables; swizzling stays NS-only (never claim it). Node ≥32 / multi-segment handling is model-tested only [V] | Multi-GB VRAM adapter; long-running jobs (stress profiles are hours) |
| C8 | **Scheduler/TDR/preemption** — WDDM12+ scheduler specs, `WDDM24 Mandatory Caps` family | TDR2 jobs (a second app must survive when another app TDRs) [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/575d868d-b89a-48f7-b356-1c9f8c371a6f); Preempt scheduler validation in the Device.Graphics index [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/device-graphics-tests) | `SubmitCommand[Virtual]`, `PreemptCommand`, `CancelCommand` (fixed: always SUCCESS, error would bugcheck 0x119 on our advertised `CancelCommandAware`, triage #2), `QueryEngineStatus` (fixed), `QueryDependentEngineGroup` (R-2 fixed u64 mask), `ResetEngine`, `ResetFromTimeout`/`RestartFromTimeout`, `CollectDbgInfo` (fixed bounded record) | `SchedulingCaps = 0x1d` advertises MultiEngineAware\|PreemptionAware\|NoDmaPatching\|CancelCommandAware with DMA_BUFFER_BOUNDARY granularity both engines (`rmapi/mod.rs:1884`) | PreemptionAware is an invitation VidSch *will* accept across 6 advertised nodes; each node needs a proven preempt-complete path or the bit must go (CAPS_HANDSHAKE H4) [A]. TDR honestly requires the Reset→Restart pair to restore a *working* adapter, not just transition model state | 2-adapter machine for two-device TDR jobs |
| C9 | **HW queues / monitored fences** — WDDM 2.4+ | `WDDM2.4 Mandatory Caps` job in the index [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/device-graphics-tests) | `CreateHwQueue`/`DestroyHwQueue`/`SubmitCommandToHwQueue`/`SignalMonitoredFence` (impl), `PresentToHwQueue` (**NS**), `QueryCurrentFence` (impl) | Present-to-queue refusing while queue submit succeeds is the one internal inconsistency HLK probing will find first | Either complete PresentToHwQueue via the hardware fence path or stop routing presents to queues (caps-gate it); never bare-SUCCESS (the removed lie is documented in CAPS_HANDSHAKE H3) [A] | HLK pool |
| C10 | **Power / surprise removal / reliability** | Seamless-transitions table lists `System.Client.Firmware.UEFI.GOP.Display`, `…PnpStopStartSupport`, `…DisplayOutputControl` [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/seamless-state-transitions-in-wddm-1-2-and-later) | `SetPowerState` (impl; D3 drains, D0 re-arms, D1/D2 model-only UNVERIFIED `dxgk.rs:3688`), `NotifySurpriseRemoval` (impl-shaped), `SetStablePowerState` (**noop**, Spark lane) | Caps set `SupportSurpriseRemoval = 1` (`rmapi/mod.rs:1905`); the hibernation member is not written anywhere in `src/nvidia` (grep `[A]`) | Handler ignores `_removal_type` and always returns SUCCESS (`dxgk.rs:7773`): correct shape for `DxgkRemovalPnPNotify` only if the device is marked gone and hardware is never touched afterwards [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_notify_surprise_removal). Two live gaps: (a) the completion **poller thread is not stopped** in the surprise path (no `stop_hw_completion_poller` call there — it keeps dereferencing the context and touching submit paths); (b) caps/handler/type must agree per type (Q5) | Hot-unplug-capable rig (external/Thunderbolt adapter or VM device eject); hibernate/resume cycles |
| C11 | **Protected media / DXVA** — OPM/COPP, DXVA/HMFT supplemental content | OPM-HDCP: driver must support PVP-OPM interfaces and report HDCP/ACP/CGMSA availability for premium SKUs [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/4af26016-316b-42aa-b6e3-fe587be066df); prereq: full WDDM must support OPM/COPP on capable connectors, DXVA needs the supplemental-content install [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/graphic-adapter-or-chipset-testing-prerequisites) | `SetTargetAnalogCopyProtection` (**noop**), `DispatchIoRequest` (**NS**, blind — R-3: honest status, no evidence logging of `IOCTL_VIDEO_*` codes yet) | No OPM/COPP implementation is claimed in-repo [A] | Feature-detection honesty: do not present a connector/monitor combination that makes the driver "premium" while OPM is absent; or implement the query surface. DXVA jobs similarly gate on claimed decode caps (none claimed today) | HDCP monitor + analog connector only if claimed |
| C12 | **Submission hygiene** | Static Tools Logo (graphics excluded, CodeQL recommended) [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/6ab6df93-423c-4af6-ad48-8ea1049155ae); package signability incl. the Feb-2026 unreferenced-files check [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/user/add-driver-and-supplemental-content-to-your-package) | INF + catalog + `.sys` (+ symbols encouraged) [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/getstarted/step-8-create-a-submission-package) | INF is `PnpLockdown=1`, `CatalogFile=nvdriver_wddm.cat`, demand-start, `LoadOrderGroup=Video`, `ErrorControl=0` (`packaging/inf/nvdriver_wddm.inf:11,170`); registered UMD names point at third-party DLLs (`:155`) — see Q6 | The submission package must contain exactly the tested binaries, catalog-signed; every file in the package referenced by the INF (new signability warning class) [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/user/add-driver-and-supplemental-content-to-your-package) | EV cert + Partner Center account (organizational, not a rig) |

**[A]** Bugcheck-time display (triage R-5: `SystemDisplayEnable` NS /
`SystemDisplayWrite` empty) is **not** an HLK category driver; Learn
scopes it to displaying the bugcheck screen [docs/DDI_STUB_TRIAGE.md](DDI_STUB_TRIAGE.md):59
`[A]` — keep ranked below every row above. Legacy `Patch`/`Render`/
`ResetDevice` noops (triage #11) are unreachable on an advertised
WDDM 2.x adapter using `SubmitCommandVirtual` [A]; revisit only if
caps ever claim otherwise.

## 2. Install / update / uninstall / rollback lifecycle `[D]`/`[A]`

### 2.1 Install (INF `DDInstall` flow) `[D]`/`[A]`

**[D]** Per-Models `DDInstall` sections install files and registry
data; `DDInstall.Services` (required for driver services) carries
`AddService` with start-type/load-order data; `DDInstall.HW` carries
hardware-key registry writes [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-ddinstall-section),
[D](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-ddinstall-services-section),
[D](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-ddinstall-hw-section).
PnP drivers not needed early in boot should be
`SERVICE_DEMAND_START` (0x3) so PnP loads them on device discovery
[D](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/specifying-driver-load-order).

**[A]** This repo's flow (`packaging/inf/nvdriver_wddm.inf`):

1. `pnputil /add-driver nvdriver_wddm.inf /install` stages the package
   in the Driver Store and installs on matching devices (ranked by
   hardware ID + `FeatureScore`; without `/install` — or if not
   highest-ranked — it will *not* force onto the device
   [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/pnputil-command-syntax)).
   Models section is OS-decorated `NTamd64.10.0...17763`, 95 PCI IDs,
   guarded by `tools/gen_inf_pci_ids.py --check` [V]
   ([docs/INF_PCI_COVERAGE.md](INF_PCI_COVERAGE.md)).
2. `[NvDriver_WDDM_Install]` copies `nvdriver_wddm.sys` to DirId 13
   (`DefaultDestDir=13`, plain `CopyFiles`, **no
   `COPYFLG_IN_USE_RENAME`** — blocker 3 above) and writes the
   Display-class `AddReg` block including the UMD-name values (Q6).
3. `.HW` writes MSI-X properties (`MSISupported=1`,
   `MessageNumberLimit=1`) — matches the single-vector interrupt
   design; any HLK MSI-X topology test must see exactly this story.
4. `.Services` registers `nvdriver_wddm`: kernel driver, demand
   start, `Video` load-order group, `ErrorControl=0` (ignore) —
   demand-start makes the binary **file-backed** on Windows 10+
   [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/avoiding-system-restarts-during-device-installations).
5. PnP start: `DriverEntry`→`DxgkInitialize` [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/driverentry-of-display-miniport-driver)
   → `AddDevice` allocates the adapter context
   (`dxgk.rs:1738`) → `StartDevice` saves the dxgkrnl interface,
   queries translated resources, maps BAR0, probes identity, tries
   GSP boot (with sanctioned FLR/SBR retry), starts the completion
   poller, reports 1 source/1 child, returns SUCCESS
   (`dxgk.rs:1799`). Per Learn it must *also* save `DeviceHandle`,
   fill `DXGK_DEVICE_INFO`, and (WDDM 1.2+) acquire post-display
   ownership [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_start_device)
   — the first two are done, the third is blocker 1.

### 2.2 PnP stop/start, power, TDR `[D]`/`[A]`

- **[D]** StopDevice "resets a display adapter and frees resources
  allocated during StartDevice" at PASSIVE_LEVEL, should be pageable
  [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_stop_device);
  RemoveDevice frees AddDevice resources and *must* free the context
  block [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_remove_device);
  Unload frees DriverEntry resources and "typically there will be
  nothing to do" [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_unload).
  These three plus Start/SetPowerState/Reset/RestartFromTimeout are
  the level-3 (serialized) DDI set: dxgkrnl will not call them
  concurrently with each other, which is the ordering our stop plan
  relies on [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/threading-and-synchronization-third-level).
- **[A]** Ours: StopDevice is phase-budgeted (5 s `StopBudget`,
  `KdStopP` per-phase evidence) with leak-safe degraded SUCCESS when
  the poller join times out; RemoveDevice stops the vsync timer
  *before* the budget, joins the poller, tears channels down
  locally (`gsp=None`), and frees the context exactly once — unless
  the poller timed out, in which case it deliberately leaks and
  returns SUCCESS (`dxgk.rs:2373`); Unload stops the timer, flushes
  klog, destroys the (swap-idempotent) admin device
  (`kernel-wddm/src/admin.rs:824`).
  **[A]** Honest-return audit item: a SUCCESS that silently leaked is
  defensible exactly once (crash-avoidance); HLK stop/start *cycling*
  will expose it on cycle 2 if the leak is sticky — needs the
  restart-after-degraded-stop proof (step S5).
- **[A]** Device removal with active contexts: orderly removal
  reaches RemoveDevice only after dxgkrnl has drained contexts via
  their destroy DDIs (DestroyContext/Allocations are impl) — the
  context-active removal case is the *surprise* path, whose handler
  (C10) currently does not stop the poller. That is the ranked fix,
  not a RemoveDevice rewrite.
- **[A]** Power: D3 entry drains the vblank chain as a stop, D0
  installs a fresh chain, holdings retained for resume per
  `plan_for_event` [docs/GATE5_ROLLBACK.md](GATE5_ROLLBACK.md):63;
  TDR reset = full rollback disarm-first, restart re-runs forward
  (never restores into a stale vblank chain) [A]. D1/D2 have no model
  event (UNVERIFIED, `dxgk.rs:3688`).

### 2.3 Upgrade over a running driver `[D]`/`[A]`

**[D]** The seamless upgrade path is: OS PnP-stops the old driver
via `StopDeviceAndReleasePostDisplayOwnership` (success transfers a
BasicDisplay-usable framebuffer, so no reboot and no flicker), old
image unloads, new image starts and acquires that framebuffer as
post-display ownership [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/plug-and-play--pnp--start-and-stop-cases),
[D](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/seamless-state-transitions-in-wddm-1-2-and-later).
For file-backed (demand/system/auto-start) drivers, replacing the
running binary needs `COPYFLG_IN_USE_RENAME` in the INF `CopyFiles`
or the update costs an extra restart; PnP installation otherwise
attempts unload+restart of the device itself [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/avoiding-system-restarts-during-device-installations).

**[A]** Against that contract this repo today: (a) stop-and-release
zeroes its output (blocker 2) — the upgrade therefore flashes or
goes headless on UEFI; (b) `CopyFiles` lacks the rename flag
(blocker 3); (c) start never acquires the handed-over framebuffer
(blocker 1). All three are small, local, and ranked S1–S3 below.
**[A]** Never use INF `Reboot`/`Restart` entries to paper over this
[D](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/avoiding-system-restarts-during-device-installations).

### 2.4 Rollback: three different things, keep them separate `[D]`/`[A]`

1. **OS driver-package rollback** [D]: `DiRollbackDriver` / Device
   Manager "Roll Back Driver" swaps in the *backup* package — at
   most one exists, and Windows only designates a backup after a
   package installs successfully *and the device functions
   correctly*; a failed new package leaves rollback unavailable
   [D](https://learn.microsoft.com/en-us/windows/win32/api/newdev/nf-newdev-dirollbackdriver).
2. **In-driver modeset rollback** [A]: `docs/GATE5_ROLLBACK.md`
   (forward steps 0..13, exact 16-step undo, 2285 ms inside the 5 s
   stop budget, write-ahead journal; host-tested [V], not
   hardware-verified). This unwinds a half-finished first modeset;
   it is *not* a package rollback and cannot substitute for one.
3. **Package removal to BasicDisplay** [A]/[D]: the runbook in
   GATE5_ROLLBACK §"BasicDisplay Fallback" — with one correction
   found here: its step 1 (`pnputil /stop-device`) names a verb that
   does not exist in the current PnPUtil syntax (the verb list is
   `add/delete/enum-drivers`, `disable/enable/restart/remove-device`,
   `scan-devices`, …) [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/pnputil-command-syntax).
   The corrected sequence is: `/disable-device <instance-id>`
   (drives StopDevice; `/restart-device` if a restart instead of a
   disable is wanted) → `/delete-driver <oem>.inf /uninstall`
   (Win10 1607+: uninstalls from devices using it, then removes the
   package from the store [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/how-devices-and-driver-packages-are-uninstalled))
   → `/scan-devices` → verify "Microsoft Basic Display Driver" in
   Device Manager → collect klog/journal evidence → reinstall with
   `/add-driver … /install` + `/enable-device` (or
   `/restart-device`) [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/pnputil-examples).
   Device-uninstall ≠ package-delete: uninstalling a device leaves
   the package in the Driver Store and PnP will reinstall it on
   re-enumeration [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/how-devices-and-driver-packages-are-uninstalled) —
   which is why the runbook must delete the package, not just the
   device.

### 2.5 Safe-mode / BasicDisplay fallback `[D]`/`[A]`

**[D]** `BasicDisplay.sys` is the default safe-mode/setup driver,
loaded when no IHV driver is present, working, or enabled; it is
also the transition driver during IHV install/upgrade (**driver
upgrade needs no reboot because BasicDisplay covers the gap**) and
the fallback when the user/system disables a broken IHV driver;
safe mode loads only trusted drivers including BasicDisplay
[D](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/microsoft-basic-display-driver).
**[A]** Consequences for us: (i) in safe mode our demand-start KMD is
not expected to run — recovery there is *disable/uninstall*, never
"debug the KMD in safe mode"; (ii) every StartDevice failure exit
must respect the UEFI rule (leave GOP mode usable, else
`STATUS_GRAPHICS_STALE_MODESET` deliberately bugchecks) — audited in
S3; (iii) the headless case (BasicDisplay stub display, no hardware
needed [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/support-for-headless-systems))
is what a failed stop-and-release degenerates to on UEFI [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/plug-and-play--pnp--start-and-stop-cases),
so blocker 2's failure branch is survivable but user-visible.

### 2.6 Uninstall / DriverUnload completeness `[D]`/`[A]`

**[D]** Uninstall-device (DIF_REMOVE/`DiUninstallDevice`) removes
the devnode association (and child devnodes for the latter); the
package stays in the store until deleted as in 2.4.3
[D](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/how-devices-and-driver-packages-are-uninstalled),
[D](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/using-setupapi-to-uninstall-devices-and-driver-packages).
**[A]** Ours matches the shape: RemoveDevice frees the AddDevice
context (exactly once, poller-timeout caveat above), last-adapter
removal destroys the admin device, Unload is terminal bookkeeping
(timer stop + flush + admin destroy) [docs/STOP_DEVICE_LATENCY.md](STOP_DEVICE_LATENCY.md):206.
No `IoRegisterShutdownNotification` is registered anywhere (shutdown
arrives as ordinary PnP stop/power sequencing) [A].

## 3. Ranked implementation steps, each with its offline proof `[A]`

Offline proof = runnable on this Linux host, no rig/VM. "Rig proof"
is the later HLK/VM evidence this spec does **not** claim.

| Step | Change | Offline proof (now) | Rig proof (later) |
|---|---|---|---|
| S1 | INF: add `COPYFLG_IN_USE_RENAME` (0x00004000) to the `.sys` CopyFiles entry; verify catalog/`PnpLockdown=1` consistency for the staged package | `tools/check_inf_hygiene.py`, `gen_inf_pci_ids.py --check`, PE gate (`tools/validate_all.ps1` steps) [V] | VM: install v1, `pnputil /add-driver v2 /install` over the running adapter, no reboot prompt, new binary loaded |
| S2 | Stop-and-release honesty: return real `DXGK_DISPLAY_INFORMATION` for a BasicDisplay-usable linear framebuffer, **or** return failure (OS then calls StopDevice) — never zero-success outside the narrow 2-adapter case; pin the encoder as a pure core function first | Core unit tests for the encoder incl. both return shapes + the zero case guard [V]; KMD wiring reviewed against [STOP_DEVICE_LATENCY](STOP_DEVICE_LATENCY.md) budget | VM upgrade test (BasicDisplay covers the gap, display never blanks); HLK `PnpStopStartSupport` |
| S3 | StartDevice handoff: call `DxgkCbAcquirePostDisplayOwnership`, visibility-FALSE + black-fill until first frame; audit **every** failure exit for GOP-state side effects (return `STALE_MODESET` only when GOP truly unusable) | Pure-model tests over the exit table (each early return × touched/not-touched display state) [V]; grep-proof that no exit touches the display before the ownership decision | VM cold-start on UEFI/GOP (no flash, BasicDisplay takes over on induced probe failure); HLK GOP/PnpStopStart jobs |
| S4 | Surprise removal: stop the completion poller with a **software-only bounded join** (no MMIO submit after the mark), honor `RemovalType` explicitly, and align caps bits (`SupportSurpriseRemoval` vs `…InHibernation`) with handler behavior per type | `present_gate`/vblank model tests extended: surprise plan contains zero GPU-touching steps *and* poller-stopped precondition [V] | Rig/VM device-eject under load (active contexts, in-flight DMA); hibernate-then-unplug cycle |
| S5 | Degraded-stop restart: after a poller-timeout stop, a subsequent StartDevice on the same context must either fully reinitialize or fail honestly — never run two pollers | Extend `stop_budget_model` lifecycle-chain tests with restart-after-degraded-stop [V] | VM `pnputil /restart-device` loop ×N with an induced wedged poller (KdStopP `a=1 c=2` evidence) |
| S6 | Caps-honesty pass: one reviewed table from `fill_driver_caps_baseline` (WDDMVersion, FlipCaps #153 constraint, SchedulingCaps bits, MemoryManagementCaps, PresentToHwQueue) where every advertised bit names its completing DDI and proof; unproven bits are masked, and `FeatureScore` (CF) vs `WDDMVersion` (2.6) is reconciled (Q2) | Caps-layout unit tests in `rmapi` + stub inventory stays honest (no SUCCESS-noop promoted without a contract) [V] | HLK probes exactly the advertised surface: C5/C8/C9 jobs |
| S7 | UMD render decision: either DisplayOnly product-type submission (drop AdapterRender claims everywhere, INF included) or a real FL-claiming UMD; interim: keep `GetCaps`/format answers at the proven subset | `docs/UMD_SLOT_AUDIT.md` counts re-run; host tests for the claimed subset only [V] | Render HLK jobs (pixel-compare) — the long pole; not an install-lifecycle blocker |
| S8 | Protected-media declaration: confirm by caps/connector audit that no OPM/COPP/DXVA feature is claimed (or schedule implementation); add `DispatchIoRequest` code logging (R-3) so the first rig run names what arrives | Grep-level caps audit + triage R-3 logger [V] | HDCP-monitor rig only if claimed (C11) |
| S9 | HLK rig build (organizational): EV cert, Partner Center registration, HLK version matched to target OS, ≥2 machines/family pool with EDID monitor + secondary head, VHLK for setup speed | INF/package hygiene checks from S1 [V]; this spec's C-table as the run checklist | Full HLK run → signed `.hlkx` → dashboard submission [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/getstarted/step-8-create-a-submission-package) |
| S10 | VM lifecycle rehearsal *before* any HLK rigor: scripted install→modeset→restart-device→upgrade→rollback→BasicDisplay-fallback→reinstall cycle in a disposable VFIO VM, evidence = KdStopP + klog + Device Manager state each step | Host-side: the corrected §2.4.3 sequence reviewed against current PnPUtil syntax [D] | `[VM]` evidence only when actually run and tagged as such |

## 4. OPEN questions `[A]`

- **Q1 (product type/playlist):** Which product type and playlist
  will a current HLK assign to this INF — full Graphics Adapter
  (AdapterBase+AdapterRender+DisplayRender stack) or a DisplayOnly
  subset? The public matrix [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/user/hlk-product-type-matrix)
  predates WDDM 2.1+ CoreRequirement gating; read the assignment from
  HLK Studio on a rig before scoping S7/S9.
- **Q2 (version story):** INF `FeatureScore = CF` is commented
  "WDDM 3.x" while caps advertise `WDDMv2_6`. Which is claimed to
  dxgkrnl/model-line ranking, and does the mismatch change which
  HLK increments (WDDM27…WDDM3x) get scheduled?
- **Q3 (GSP-less start semantics):** StartDevice returns SUCCESS
  with the RmServer fallback when GSP boot fails or the arch has no
  live boot path (`dxgk.rs:1979`). Is that the honest
  "ready to set a valid mode" success Learn requires, or must those
  cases fail (leaving GOP intact per S3)? KMD-lead ruling needed.
- **Q4 (stop-and-release return shape):** Real framebuffer info
  (S2 option A) vs honest failure (option B)? Option A needs a
  scanout surface BasicDisplay can inherit — does the gate-5
  scanout backing design provide one at stop time on all archs?
- **Q5 (surprise-removal caps):** Which of
  `SupportSurpriseRemoval` / `SupportSurpriseRemovalInHibernation`
  does the pinned `DXGK_DRIVERCAPS` layout actually set today, and
  how should the handler behave per `RemovalType` given the poller
  finding (C10a)?
- **Q6 (UMD naming in INF):** `InstalledDisplayDrivers`/
  `UserModeDriverName` name third-party UMD DLLs that are not in this
  package. For clean-room submission: what does the package ship,
  what do the registry values point at, and does the HLK
  unreferenced-files signability check [D](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/user/add-driver-and-supplemental-content-to-your-package)
  accept the arrangement? (Submission-package decision, not an INF
  typo fix.)
- **Q7 (catalog/PnpLockdown):** Is `nvdriver_wddm.cat` generated for
  submission with `PnpLockdown=1` semantics (all files must be in
  the catalog) including future UMD files, and who owns the signing
  step in the build (`tools/build_sys.ps1` successors)?
- **Q8 (multi-head):** StartDevice reports exactly 1 source / 1
  child. Is a single-source driver submittable as assigned in Q1, or
  is a second source (even if only one connector is populated) a
  prerequisite for the DisplayRender family?
- **Q9 (degraded stop return):** Is SUCCESS-with-leak the right
  long-term contract for poller-timeout Stop/Remove, or should the
  second start be forced through a full device restart by failing
  StopDevice? Needs a dxgkrnl-behavior answer from a VM run, not
  from this spec.
- **Q10 (`/stop-device` runbook):** GATE5_ROLLBACK's BasicDisplay
  runbook step 1 should be corrected to `/disable-device` (or
  `/restart-device`) per current PnPUtil syntax [D](https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/pnputil-command-syntax);
  this spec flags it (§2.4.3) but edits only its own document.

## 5. UNVERIFIED `[A]`

- No HLK/WHCP run, rig, VM, or hardware execution backs any claim
  here. Current-playlist test membership (Q1/Q2) and all
  "would pass/fail" judgments are inference from public Learn pages
  plus repo static reads.
- Learn DDI pages were read as public documentation only; no example
  code was copied (clean-room: public MS Learn is the permitted
  source). Where Learn prose and this repo's pinned layouts could
  differ, the repo layout tests govern the code and Learn governs
  the contract intent — divergences are the OPEN items above.
