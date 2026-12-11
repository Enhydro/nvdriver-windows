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
is submitted. The current fake RM values and synthetic timing are not live telemetry.

## Task Manager fields and current coverage

| Task Manager field | Windows data source / KMD contract | Current repo behavior [A] | Status |
|---|---|---|---|
| GPU overall (%) | Aggregate of dxgkrnl engine runtime; per-engine interval data via `DXGKQAITYPE_NODEPERFDATA`. | Node performance query returns hard-coded Frequency / MaxFrequency / MaxFrequencyOC values and zeros the remaining bytes (`kernel-wddm/src/dxgk.rs:2802-2819`); present/submission completion path is not a trustworthy live workload source yet. | **Blocked on real submissions/completions.** |
| Per-engine graphs (3D, Copy, Video Encode, Video Decode, Compute) | `DXGK_NODEMETADATA.EngineType` names/types the node; node performance data supplies its interval readings. [`DXGKDDI_GETNODEMETADATA`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_getnodemetadata) requires success for each valid node ordinal. The WDK [`DXGK_NODEMETADATA`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ns-d3dkmdt-_dxgk_nodemetadata) page says the friendly name should be empty for known engine types and supplied for `OTHER`. | `fill_node_metadata` maps ordinals 0..5 to types/names, but `DXGK_DRIVERCAPS` writes `NbAsymetricProcessingNodes=4` at `src/nvidia/src/rmapi/mod.rs:1878` while metadata defines six entries at `src/nvidia/src/rmapi/mod.rs:1817`. It also returns a `0x4a` output span and writes `GpuMmuSupported` at `+0x48`; the public structure lists `Reserved`, `GpuMmuSupported`, and `IoMmuSupported` after `Flags`. **Exact byte offsets/size need the WDK probe**; current byte placement may overlap `Reserved`. | **Engine labels exist, topology count/name rules disagree; metadata layout is a likely blocker pending WDK measurement; utilization unavailable.** |
| Dedicated GPU memory, used / total | `DXGKQAITYPE_QUERYSEGMENT4` describes local segments. VidMm tracks allocations, budgets, residency, and process attribution; applications query current budget/usage through [`D3DKMT_QUERYVIDEOMEMORYINFO`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmthk/ns-d3dkmthk-_d3dkmt_queryvideomemoryinfo) / `IDXGIAdapter3::QueryVideoMemoryInfo`. These are OS accounting results, not a separate KMD `DxgkDdiQueryStatistics` callback. | KMD reports two segments (local BAR1-backed and shared system memory) from `src/nvidia/src/rmapi/mod.rs:1902-1971`; QueryAdapterInfo calls both descriptor writers at `kernel-wddm/src/dxgk.rs:2671-2715`. There is no registered `DxgkDdiQueryStatistics` callback in the KMD DDI table; that name is not a missing hardware query hook. | **Capacity descriptors present; current usage/budget must come from VidMm's tracked allocations and valid descriptor semantics.** |
| Shared GPU memory, used / total | Shared segment descriptor and VidMm's system-memory allocation accounting. The WDK says `NbSegment` and the strided descriptor array describe supported memory segments. | Shared segment is advertised with an 8-GiB aperture in `fill_segment_descriptor4`; the CPL backend has no shared budget/usage query yet. | **Capacity descriptor present; used bytes not exposed by current CPL.** |
| Driver version / date | PnP driver package/INF and installed driver metadata; not an RM performance query. | Driver version/branch and PCI location already appear in CPL adapter info. Driver date depends on the installed package's INF/catalog metadata, not a fabricated telemetry field. | **Version/location available in CPL; date comes from package install metadata.** |
| DirectX version | dxgkrnl's adapter/driver capability negotiation and the installed UMD/runtime. | Repo advertises WDDM capabilities but does not provide a single DirectX-version field. DirectX feature level is a graphics API/UMD result, not an RM clock control. | **Not directly answered by telemetry module.** |
| Physical location | PnP PCI location information / adapter enumeration. | Adapter PCI location is exposed by the existing CPL backend. | **Available through existing query path.** |
| Temperature | `DXGK_ADAPTER_PERFDATA.Temperature`, in 0.1 °C units. | `AdapterPerfData` query reads GSP temperature via `query_live_temp_deci_c` and otherwise emits zero (`kernel-wddm/src/dxgk.rs:2821-2868`; GSP helper in `kernel-wddm/src/gsp_session.rs:2153`). | **A live read path exists; zero currently conflates unavailable with 0 °C.** |
| Memory clock / bandwidth | `DXGK_ADAPTER_PERFDATA` fields are documented in hertz / bytes. Static capability maxima come from `DXGK_ADAPTER_PERFDATACAPS`. | Adapter perf data emits a fixed 14 GHz memory frequency and static caps constants at `kernel-wddm/src/dxgk.rs:2858-2887`; not sourced from live clock/bandwidth controls. | **Fields can appear without submissions; current values are placeholders.** |
| Fan RPM / power | `DXGK_ADAPTER_PERFDATA.FanRPM` and `Power` (tenths of percent). | KMD returns FanRPM=0 and Power=73 at `kernel-wddm/src/dxgk.rs:2865-2867`. The read-only RM handlers have separate synthetic fan/power reply shapes in `src/nvidia/src/rmapi/controls.rs:1097-1105`; they are not wired to this DDI. | **Values are currently placeholders.** |
| Details tab `GPU` / `GPU engine` | dxgkrnl process and engine attribution, based on VidMm allocations and VidSch node execution. | CPL can format available adapter fields, but cannot produce Windows process attribution. No real completed graphics workload is established by this module. | **Needs allocation + submission completion; UI cannot substitute for OS accounting.** |

`DXGK_ADAPTER_PERFDATA`'s documented public members are `MemoryFrequency`,
`MaxMemoryFrequency`, `MaxMemoryFrequencyOC`, `MemoryBandwidth`, `PCIEBandwidth`, `FanRPM`,
`Power`, `Temperature`, and `PowerStateOverride`. The first five use Hz/bytes as documented; power
uses tenths of a percent and temperature uses tenths of a degree Celsius. See [Microsoft's
structure page](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ns-d3dkmdt-_dxgk_adapter_perfdata).
The KMD's current `0x35` size check conflicts with its own comment that the structure is `0x38`;
the exact active WDK layout must be re-measured before replacing that boundary. This spec deliberately
does not add a guessed `repr(C)` ABI struct.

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
| `dxgk_ddi_get_node_metadata` plus driver-cap node count | `DXGK_NODEMETADATA` and the node-count field in `DXGK_DRIVERCAPS` | `submit_model::AMPERE_WDDM_NODES` supplies a suggested ordinal/engine/name mapping. Reconcile it with `fill_node_metadata` and advertised node count before exposing it. Current repo evidence differs: the caps path reports 4, `fill_node_metadata` defines 6, and the shared model proposes 8. None is a detected hardware count. | Engine labels can be static model metadata, but runtime graphs stay `N/A`. Reject unsupported ordinals according to the DDI contract. |
| `dxgk_ddi_query_adapter_info` / `DXGKQAITYPE_QUERYSEGMENT4` | `DXGK_QUERYSEGMENTOUT4` with `DXGK_SEGMENTDESCRIPTOR4` entries | `vram_vaspace_model::PhysicalMemory` can describe planned local-visible, local-invisible, and system-memory regions. Actual capacity must come from translated PCI resources and valid segment descriptors; current allocation usage/budget belongs to VidMm/D3DKMT accounting, not the physical-memory planner. | Segment usage/budget remains `N/A` until VidMm tracks allocations. Do not convert FB heap free/capacity into per-process or system usage. |
| `dxgk_ddi_query_engine_status` | `DXGKARG_QUERYENGINESTATUS` (status response in the DDI argument) | `submit_model` responsiveness/reset state can answer responsiveness after KMD wiring. This is a health check, not `GpuTelemetrySnapshot.engine_util_percent`. | Responsive does not mean busy; utilization remains `N/A` without scheduler runtime samples. |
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
