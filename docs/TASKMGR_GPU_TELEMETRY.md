# Task Manager GPU telemetry contract [A]

This is a read-only contract and implementation gap analysis for Task Manager's GPU Performance
page and Details-tab `GPU` / `GPU engine` columns. It does not claim VM or physical-hardware
verification. WDK structure names below link to Microsoft Learn; open-module references are from the
read-only `nvdriver-ref/open-gpu-kernel-modules` tree. No header or driver code is copied here.

## Data flow

Task Manager obtains adapter, engine, and memory information through dxgkrnl/D3DKMT. A KMD does not
draw the graphs itself. WDDM `DXGKQAITYPE_NODEPERFDATA` (24), `DXGKQAITYPE_ADAPTERPERFDATA` (25),
and `DXGKQAITYPE_ADAPTERPERFDATA_CAPS` (26) are the documented KMD queries for interval engine
data, interval adapter data, and static performance-data capabilities, respectively ([`DXGK_QUERYADAPTERINFOTYPE`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ne-d3dkmddi-_dxgk_queryadapterinfotype)).
The KMD separately describes node identity through [`DXGK_NODEMETADATA`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ns-d3dkmdt-_dxgk_nodemetadata)
and memory segments through [`DXGK_QUERYSEGMENTOUT4`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_querysegmentout4)
and [`DXGK_SEGMENTDESCRIPTOR4`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_segmentdescriptor4).

Per-engine **utilization** is runtime accounting. dxgkrnl/VidSch can only attribute execution time
when the driver reports schedulable engine nodes and actual submissions complete through the WDDM
submission/fence/interrupt path. `DxgkDdiQueryEngineStatus` reports responsiveness; it is not a
utilization counter. Static engine names and memory capacity can be returned before any GPU command
is submitted. The current node-frequency triplet is policy-derived, not measured; it must not be
presented as a live clock or utilization sample.

## Honest output by bring-up stage [A]

| Data | Truthfully available before gate 5 | What gate 5 / later runtime work adds | Do not report as live |
|---|---|---|---|
| Engine identity | `DxgkDdiGetNodeMetadata` can return the current six-node driver model (3D, Copy, Paging, Compute, Video Decode, Video Encode); `DXGK_DRIVERCAPS` advertises six asymmetric processing nodes. This is declared topology, not proof each physical engine operates. | Gate 5 is display scanout only. Real per-engine graphs require actual VidSch submissions and completion accounting for each exposed node. | Do not infer activity from a node name, policy table, or successful `QueryEngineStatus`. |
| Engine responsiveness | `DxgkDdiQueryEngineStatus` checks whether the node ordinal exists in the shared model and returns the responsive bit for recognized nodes. This is a topology/health response, not a busy percentage. | Real queue submission and completion/fence progress let dxgkrnl account scheduler runtime. Gate 5 may enable a desktop workload but does not itself create utilization. | Do not convert responsive=1 into GPU %, or unknown-node=0 into an activity sample. |
| Engine frequency | Current `DXGKQAITYPE_NODEPERFDATA` output fills its frequency triplet from `nvml_policy_model` graphics maximum and zeroes remaining fields. These are policy ceilings, not measured current frequency. | A separately wired live clock query can provide measured frequency without graphics submissions; busy time still needs scheduler samples. | Do not label policy ceilings as instantaneous frequency. |
| Engine/GPU utilization | No honest utilization percentage is available from current submission/completion state. Report `N/A` (or the WDK-required zero encoding at the ABI boundary). | Once submissions are accepted, completed, and accounted over a defined interval, dxgkrnl can derive engine runtime. Gate 5 is not sufficient by itself. | Never synthesize nonzero utilization from presents, poll counts, temperatures, or RM engine-load-time counters. |
| Dedicated/shared memory capacity | Segment descriptors describe local BAR1-backed memory and a shared-system-memory aperture. Current values are declared descriptor outputs and require validation against translated PCI resources and WDK descriptor semantics. | No display gate is required for static capacity. | Do not call physical heap free bytes or aperture size VidMm used/budget bytes. |
| Dedicated/shared memory usage and process attribution | VidMm accounts allocations it owns; current KMD/CPL paths do not expose a trustworthy current/budget value here. Task Manager usage comes from dxgkrnl/D3DKMT memory accounting, not a general `DxgkDdiQueryStatistics` callback. | Gate 5 can create real display allocations VidMm can account, but process usage still comes from OS accounting and residency/budget state. | Do not derive “used” from VRAM total minus RM heap-free or from a synthetic segment plan. |
| VSync/present completion | Full-WDDM mode intentionally has no display-only synthetic VSync fallback. `KdVsync=0` is expected in this evidence mode and means no timer-generated display-only event was logged; it does not prove hardware VSync is wired. `QueryCurrentFence` reports tracked completion but cannot create hardware completion. | Gate 5 must program real scanout; hardware vblank/flip completion and command completion remain separate signals. | Do not treat a software timer tick or polled fence value as hardware VSync or completed work. |

The offline model may report declared node identity, policy ceilings clearly labelled as policy,
segment descriptor capacity clearly labelled as declared, and sensor values only when a read-only
live query succeeds. It cannot claim utilization, current memory usage, process attribution, or a
completed display flip merely because the adapter starts.

## Task Manager fields and current coverage

| Task Manager field | Windows data source / KMD contract | Current repo behavior [A] | Status |
|---|---|---|---|
| GPU overall (%) | Aggregate of dxgkrnl engine runtime; per-engine interval data via `DXGKQAITYPE_NODEPERFDATA`. | Node performance query emits policy-derived frequency ceilings and zeroes runtime fields; it does not measure activity (`kernel-wddm/src/dxgk.rs`, `dxgk_ddi_query_adapter_info`, `NodePerfData`). | **N/A until real submissions/completions provide scheduler runtime.** |
| Per-engine graphs (3D, Copy, Video Encode, Video Decode, Compute) | `DXGK_NODEMETADATA.EngineType` identifies nodes; node interval data plus scheduler runtime supplies graph values. [`DXGKDDI_GETNODEMETADATA`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_getnodemetadata) and [`DXGK_NODEMETADATA`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ns-d3dkmdt-_dxgk_nodemetadata) define the metadata contract. | Current repo advertises six nodes and the shared model contains eight candidate entries; `GetNodeMetadata` delegates recognized ordinals through `submit_model::lookup_ampere_node` and rejects unknown ordinals. The KMD emits policy-max frequency fields and zeroes remaining node perf bytes; this is not measured activity. | **Declared node topology only; scheduler-derived utilization unavailable until real submission/completion.** |
| Dedicated GPU memory, used / total | `DXGKQAITYPE_QUERYSEGMENT4` describes local segments. VidMm tracks allocations, budgets, residency, and process attribution; applications query current budget/usage through [`D3DKMT_QUERYVIDEOMEMORYINFO`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmthk/ns-d3dkmthk-_d3dkmt_queryvideomemoryinfo) / `IDXGIAdapter3::QueryVideoMemoryInfo`. These are OS accounting results, not a separate KMD `DxgkDdiQueryStatistics` callback. | KMD reports two segments (local BAR1-backed and shared system memory) from `src/nvidia/src/rmapi/mod.rs:1902-1971`; QueryAdapterInfo calls both descriptor writers at `kernel-wddm/src/dxgk.rs:2671-2715`. There is no registered `DxgkDdiQueryStatistics` callback in the KMD DDI table; that name is not a missing hardware query hook. | **Capacity descriptors present; current usage/budget must come from VidMm's tracked allocations and valid descriptor semantics.** |
| Shared GPU memory, used / total | Shared segment descriptor and VidMm's system-memory allocation accounting. The WDK says `NbSegment` and the strided descriptor array describe supported memory segments. | Shared segment is advertised with an 8-GiB aperture in `fill_segment_descriptor4`; the CPL backend has no shared budget/usage query yet. | **Capacity descriptor present; used bytes not exposed by current CPL.** |
| Driver version / date | PnP driver package/INF and installed driver metadata; not an RM performance query. | Driver version/branch and PCI location already appear in CPL adapter info. Driver date depends on the installed package's INF/catalog metadata, not a fabricated telemetry field. | **Version/location available in CPL; date comes from package install metadata.** |
| DirectX version | dxgkrnl's adapter/driver capability negotiation and the installed UMD/runtime. | Repo advertises WDDM capabilities but does not provide a single DirectX-version field. DirectX feature level is a graphics API/UMD result, not an RM clock control. | **Not directly answered by telemetry module.** |
| Physical location | PnP PCI location information / adapter enumeration. | Adapter PCI location is exposed by the existing CPL backend. | **Available through existing query path.** |
| Temperature | `DXGK_ADAPTER_PERFDATA.Temperature`, in 0.1 °C units. | `AdapterPerfData` attempts a live GSP read via `query_live_temp_deci_c`; unavailable is currently encoded as zero (`kernel-wddm/src/dxgk.rs`, `AdapterPerfData`). | **A live read path exists; zero currently conflates unavailable with 0 °C.** |
| Memory clock / bandwidth | `DXGK_ADAPTER_PERFDATA` fields are documented in hertz / bytes. Static capability maxima come from `DXGK_ADAPTER_PERFDATACAPS`. | Memory-frequency fields come from an architecture policy row; bandwidth and unsupported perf fields remain zero. The policy row is not a live clock measurement (`kernel-wddm/src/dxgk.rs`, `AdapterPerfData`). | **Policy-derived values only; clock/bandwidth telemetry is not measured.** |
| Fan RPM / power | `DXGK_ADAPTER_PERFDATA.FanRPM` and `Power` (tenths of percent). | Current DDI leaves these fields zero as unavailable; separate RM reply formats are not wired as live measurements into this DDI. | **Unavailable; zero is not a measurement.** |
| Details tab `GPU` / `GPU engine` | dxgkrnl process and engine attribution, based on VidMm allocations and VidSch node execution. | CPL can format available adapter fields, but cannot produce Windows process attribution. No real completed graphics workload is established by this module. | **Needs allocation + submission completion; UI cannot substitute for OS accounting.** |

`DXGK_ADAPTER_PERFDATA`'s documented public members are `MemoryFrequency`,
`MaxMemoryFrequency`, `MaxMemoryFrequencyOC`, `MemoryBandwidth`, `PCIEBandwidth`, `FanRPM`,
`Power`, `Temperature`, and `PowerStateOverride`. The first five use Hz/bytes as documented; power
uses tenths of a percent and temperature uses tenths of a degree Celsius. See [Microsoft's
structure page](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ns-d3dkmdt-_dxgk_adapter_perfdata).
The KMD source still documents a `0x35` size check while referring to a `0x38` structure size.
That discrepancy remains unverified against the targeted WDK in this work; do not change the wire
boundary based on this document. This spec deliberately does not add a guessed `repr(C)` ABI struct.

## RM/GSP telemetry inputs

The shared-core module `src/nvidia/src/gpu/telemetry.rs` offers a small snapshot, checked scalar
decoders for reply shapes already emitted by this repository's RM handlers, a bounded indexed-list
encoder/decoder for `FB_GET_INFO_V2`, a borrowed bounded view of
`NV2080_CTRL_CMD_GPU_GET_ENGINE_LOAD_TIMES`, and memory accounting validation. The CPL GPU Status
view consumes that shared snapshot type. Its `AdapterPerfData` is a logical value object, not a
wire-layout definition.

| Data | RM control and evidence | Parser disposition |
|---|---|---|
| Temperature | Repo dispatcher `NV2080_CTRL_CMD_THERMAL_GET_TEMPERATURE` (`controls.rs:65,762-768`) writes an integer Celsius at byte `+4`; live KMD currently uses a separate GSP thermal policy query. Open header `ctrl2080thermal.h:90-135,405-415` documents variable thermal instruction execution, not this fixed scalar reply. | Decode repo handler reply only; no claim that this reply is universal SDK ABI. |
| Graphics/memory clocks | `NV2080_CTRL_CMD_CLK_GET_INFO` is in `controls.rs:70,810-827`; repo handler reply has scalar kHz at `+4/+8`. The public control uses a pointer-bearing list (same local comment); no generic pointer payload encoder is asserted. | Decode only local fixed handler reply; pointer/list form remains caller-specific. |
| VRAM capacity | `NV2080_CTRL_CMD_FB_GET_INFO_V2` is `0x20801303` in open header `ctrl2080fb.h:490-496`; list entries alias `NVXXXX_CTRL_XXX_INFO` (`ctrlxxxx.h:71-74`) and maximum count is `ctrl2080fb.h:397`. `RAM_SIZE` and `HEAP_FREE` indexes/units are described at `ctrl2080fb.h:78-104,325-344`. | Bounded indexed list encoder/decoder; reports RM physical KiB/free KiB as separate fields, never as VidMm used memory. |
| Engine load time | `NV2080_CTRL_CMD_GPU_GET_ENGINE_LOAD_TIMES` (`0x2080019b`) and its fixed arrays are defined at `ctrl2080gpu.h:3887-3918`. | Borrowed view with count bound and truncated-buffer errors. Load time is not Task Manager utilization. |
| Utilization, PMGR power, fan | Repo IDs are `controls.rs:94,97,99`; repo handlers write simple scalar values at `controls.rs:1089-1105`. Matching fixed payload definitions were not established in the open header subset used here. | Decode local repo handler formats only; mark public RM ABI layout **unverified**. |
| PCIe link state | `NV2080_CTRL_CMD_BUS_GET_INFO_V2` (`0x20801823`) and fixed indexed list are at `ctrl2080bus.h:637-643`; the current GPU link-control-status index/bit fields are at lines 314 and 449-464. | Bounded request/reply view decodes the link-speed code and lane width. Current local RM handler does not return index 7 data, so the decoder is ready for a truthful hardware response but does not create one. |

Engine load time, engine utilization, and WDDM node runtime are distinct concepts. The module does
not convert cumulative load-time values into a Task Manager percentage. Percent utilization needs
well-defined sample windows or dxgkrnl's scheduler interval data.

## What can work before command submission

**Does not need GPU command submission:** PnP driver/package information, PCI location, static engine
enumeration, segment capacities, adapter performance capability maxima, and sensor/clock/fan/power
reads when a working GSP/RM control path supplies them. In this repository only temperature has a
KMD live GSP read path; current clock, fan, and power values in `DXGK_ADAPTER_PERFDATA` are fixed
placeholders. Such live readings can exist while utilization remains zero or unavailable.

**Needs real WDDM workload:** GPU/engine percentage and per-process GPU/engine attribution require
real queue submissions, completion/fence progress, and accurate node metadata. A successful
`DxgkDdiQueryEngineStatus` response (`Responsive=1`) alone only says the node is responsive; it does
not establish activity.

## KMD integration hooks to implement

These are the exact boundaries for a follow-up KMD slice; keep performance output truthful and
bounded:

| KMD hook and `DXGKQAITYPE` | Exact WDK result structure | Model/source and fields | Honest unavailable state |
|---|---|---|---|
| `dxgk_ddi_query_adapter_info` / `DXGKQAITYPE_ADAPTERPERFDATA` (25) | `DXGK_ADAPTER_PERFDATA` | `nv_win_core::gpu::telemetry::GpuTelemetrySnapshot` -> `to_adapter_perfdata` -> WDK-boundary structure. It maps memory frequency, maxima, bandwidth, fan RPM, power, temperature, and power-state override. The KMD must measure the WDK size/offsets before writing the structure. | Each absent snapshot `Option` stays unavailable; do not substitute fixed clocks, guessed watts, or a temperature of zero as a real sample. |
| `dxgk_ddi_query_adapter_info` / `DXGKQAITYPE_ADAPTERPERFDATA_CAPS` (26) | `DXGK_ADAPTER_PERFDATACAPS` | No current shared-core caps value object is wired. Derive maxima only from validated hardware/GSP policy and the corresponding `GpuTelemetrySnapshot` capability inputs; layout and supported flags are KMD/WDK-boundary work. | Advertise only measured supported fields. Unsupported maxima/OC fields remain zero only where the WDK contract requires it, and must not be described as live readings. |
| `dxgk_ddi_query_adapter_info` / `DXGKQAITYPE_NODEPERFDATA` (24) | `DXGK_NODE_PERFDATA` | Runtime interval utilization must come from VidSch submission/completion accounting. `GpuTelemetrySnapshot.engine_util_percent` is the shared logical destination; the RM engine-load-time decoder is cumulative load time and is not a substitute. | All node runtime/utilization values remain `N/A` (or the WDK-required zero encoding) until real submissions complete and a valid sample interval exists. |
| `dxgk_ddi_get_node_metadata` plus driver-cap node count | `DXGK_NODEMETADATA` and the node-count field in `DXGK_DRIVERCAPS` | `DXGK_DRIVERCAPS` advertises six nodes; `GetNodeMetadata` accepts ordinals present in `submit_model::AMPERE_WDDM_NODES` (eight model entries) and returns `INVALID_PARAMETER` for missing ordinals. This remains driver-declared topology, not a detected hardware engine count. | Engine labels can be static model metadata, but runtime graphs stay `N/A`. Ensure every advertised ordinal has a valid contract-compliant metadata response. |
| `dxgk_ddi_query_adapter_info` / `DXGKQAITYPE_QUERYSEGMENT4` | `DXGK_QUERYSEGMENTOUT4` with `DXGK_SEGMENTDESCRIPTOR4` entries | `vram_vaspace_model::PhysicalMemory` can describe planned local-visible, local-invisible, and system-memory regions. Actual capacity must come from translated PCI resources and valid segment descriptors; current allocation usage/budget belongs to VidMm/D3DKMT accounting, not the physical-memory planner. | Segment usage/budget remains `N/A` until VidMm tracks allocations. Do not convert FB heap free/capacity into per-process or system usage. |
| `dxgk_ddi_query_engine_status` | `DXGKARG_QUERYENGINESTATUS` (status response in the DDI argument) | Current handler recognizes node ordinals through `submit_model::lookup_ampere_node`; it returns the responsive bit only. This is not `GpuTelemetrySnapshot.engine_util_percent`. | Responsive does not mean busy; utilization remains `N/A` without scheduler runtime samples. |
| `dxgk_ddi_query_current_fence` | `DXGKARG_QUERYCURRENTFENCE` | Current handler reports the tracked per-node completed fence and synchronously sends the existing completion notification when completion is complete but not yet reported. `QcfC` is a cumulative diagnostic sample emitted once per 1024 queries (`kernel-wddm/src/dxgk.rs`, `dxgk_ddi_query_current_fence`). | A fence query is a completion value, not a work-rate/utilization counter; zero or a repeated value is not proof of an interrupt source. |
| `DxgkDdiSubmitCommand` / completion interrupt + DPC/fence path | WDDM submit/completion structures, followed by dxgkrnl scheduler accounting | `submit_model` plans submissions/fences; `GpuTelemetrySnapshot.engine_util_percent` is where a KMD may expose a valid interval result after real completion samples exist. The pure model does not observe hardware by itself. | Until submission and completion counters advance, per-engine and total GPU percentage must be zero/unavailable as required by the WDK contract; never synthesize activity. |
| CPL `GpuStatusView` / `taskmgr` | Presentation of the structures above; no additional KMD callback | CPL can render node names, segment capacities, and `AdapterPerfData` option fields. Its Task Manager view is explicitly an offline model, not a replacement for dxgkrnl/D3DKMT process accounting. | Null JSON fields / text `N/A` for unsupported perfdata, usage/budget, and all node runtime values. |

## Evidence limits

- `[A]` WDK pages above define the public concepts/units. Exact x64 offsets, pack mode, and the
  `0x35` versus `0x38` discrepancy are **unverified here**; measure against the targeted WDK with
  `sizeof`/`offsetof` before KMD wire edits.
- `[A]` Repo source establishes current outputs and gaps; it does not establish Task Manager's
  exact rendering policy or prove that these fields are accepted by the running OS.
- `[V]` The new pure-Rust decoder, accounting helper, and CPL view-model tests validate byte bounds
  and formatting only. No Windows VM or GPU was accessed for this ticket.
- `[A]` `tools/analyze_vm_run.py` now includes `klog.display_observability`: it decodes `ScanC`,
  `QcfC`, `PresHwQ`, `KdVsync`, and the `SetVis*` snapshots. `ScanC`/`QcfC` are sampled once per
  1024 calls; `PresHwQ` logs only the first six valid calls; `SetVis*` uses capped event records
  and cumulative snapshots. Missing records are therefore inconclusive and may also reflect ring
  overwrite. In full-WDDM mode the analyzer marks zero `KdVsync` records as expected; a positive
  count is flagged as unexpected display-only timer evidence, not as proof of a hardware VSync.

## Gate-6 display-state telemetry notes

- **[A]** The CPL `display status` view reads the existing NvAdmin klog IOCTL
  (`IOCTL_NV_ADMIN_READ_KLOG`, `0x08DE00F0`; typed in `src/common/abi/src/escape_params.rs`)
  and the existing Windows CCD read-only topology APIs. It does not add a KMD escape or issue a
  display mutation. A caller may also provide a saved klog and EDID file for offline analysis.
- **[A]** `EvoHeadLk.a` identifies a phase/head pair and is associated to the `displayId` from the
  matching `EvoHead` row. It records the low 32-bit link-bandwidth code and low 32-bit vblank counter in
  the current text ring. `record()` prints only eight hex digits per argument, so packed lane count
  and scanline high halves are lost. The logger does not record a hardware-vblank timestamp or
  issued/retired flip-token totals. Those fields must remain `UNKNOWN` until a reviewed diagnostic
  source exposes them.
- **[A]** `AmpEdid`/`AmpEdOk` retain probe transport/RM status, reported byte count, checksum
  result, and checksum sum, but not the EDID bytes or a parsed panel identity. Monitor names come
  from CCD; manufacturer/product/name/mode summaries require explicit EDID input. `TdrRst` and
  `TdrPlan` tag counts can be counted from the supplied/current ring. AppHang is a Windows event
  log/debugger observation, not a current KMD klog counter.
- **[V]** CPL tests use mock paths and hand-built klog/EDID fixtures to confirm known fields are
  surfaced and missing fields stay null/`UNKNOWN`. They do not establish live scanout, vblank, or
  Task Manager utilization.
