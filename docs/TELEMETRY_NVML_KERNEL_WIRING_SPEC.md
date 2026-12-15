# Telemetry / NVML Kernel Wiring Spec — QueryAdapterInfo PerfData, Task Manager, Escape Diagnostics, ECC/Clock/Power Policy [A]

**[A]** Offline clean-room design spec only. No VM (`[VM]`), no bare-metal
hardware (`[H]`), no proprietary NVIDIA code was read for this document.
Sources are public Microsoft Learn pages, the open-source
`open-gpu-kernel-modules` headers as cited in existing repo files, and
existing clean-room repo files at `53cb4966`. This spec designs wiring; it
changes no code. Every numeric claim about current behaviour is tied to a
`file:line` at `53cb4966` or a cited public URL. Where a layout or value is
not pinned by those sources it is marked **UNVERIFIED** and must not be
guessed into code.

Scope: roadmap ranks 8/9 in [WIRING_ROADMAP.md](WIRING_ROADMAP.md) —
`telemetry` (rank 8) and `nvml_policy_model` (rank 9) — and the gaps in
[TASKMGR_GPU_TELEMETRY.md](TASKMGR_GPU_TELEMETRY.md). Rank 8/9 owner lane is
GLM per [WIRING_ROADMAP.md:11](WIRING_ROADMAP.md), rows at
[WIRING_ROADMAP.md:34-35](WIRING_ROADMAP.md).

> **[A] Line-number drift (correct your bookmarks):** the roadmap cites
> `dxgk.rs:2945` (NodePerfData), `:2964` (AdapterPerfData), `:3014`
> (AdapterPerfDataCaps), `:2997/:3056/:3098` (`policy_for`), and escape at
> `:4999`. At `53cb4966`, `kernel-wddm/src/dxgk.rs` has moved: NodePerfData
> arm at [`dxgk.rs:4107`](../kernel-wddm/src/dxgk.rs), AdapterPerfData at
> `:4138`, AdapterPerfDataCaps at `:4218`, `policy_for` calls at
> `:4128,4194,4237`, and `dxgk_ddi_escape` at `:6711`. All `dxgk.rs:NNNN`
> below are `53cb4966` numbers unless stated otherwise.

## 1. Contracts (public, verified for this spec)

**[A]** `DxgkDdiQueryAdapterInfo` is called by dxgkrnl, runs at
**PASSIVE_LEVEL**, should be pageable, and returns `STATUS_SUCCESS`,
`STATUS_INVALID_PARAMETER`, `STATUS_NO_MEMORY`, or
`STATUS_GRAPHICS_DRIVER_MISMATCH` —
[DXGKDDI_QUERYADAPTERINFO](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_queryadapterinfo).
The query type is `DXGK_QUERYADAPTERINFOTYPE` —
[DXGK_QUERYADAPTERINFOTYPE](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ne-d3dkmddi-_dxgk_queryadapterinfotype):
`NODEPERFDATA=24`, `ADAPTERPERFDATA=25`, `ADAPTERPERFDATA_CAPS=26` (repo
mirror: [`QueryAdapterInfoType`](../src/common/abi/src/wddm.rs) at
`wddm.rs:84-100`, `from_raw` at `:106-130`).

| QAI type | Value | Result struct (public) | Units (public page) |
|---|---:|---|---|
| `DXGKQAITYPE_NODEPERFDATA` | 24 | `DXGK_NODE_PERFDATA` ([page](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ns-d3dkmdt-_dxgk_node_perfdata)) | `Frequency`/`MaxFrequency`/`MaxFrequencyOC` in Hz; `Voltage*` in mV; `MaxTransitionLatency` (unit unstated on page) |
| `DXGKQAITYPE_ADAPTERPERFDATA` | 25 | `DXGK_ADAPTER_PERFDATA` ([page](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ns-d3dkmdt-_dxgk_adapter_perfdata)) | Frequencies Hz; bandwidths bytes; `Power` in tenths of percent (1 = 0.1%); `Temperature` deci-Celsius (1 = 0.1 °C); `PowerStateOverride` 1 = powered on |
| `DXGKQAITYPE_ADAPTERPERFDATA_CAPS` | 26 | `DXGK_ADAPTER_PERFDATACAPS` ([page](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ns-d3dkmdt-_dxgk_adapter_perfdatacaps)) | `MaxMemoryBandwidth`/`MaxPCIEBandwidth` bytes per 1 second; `MaxFanRPM`; `TemperatureMax`/`TemperatureWarning` deci-Celsius |

**[A]** `DXGK_ADAPTER_PERFDATA` field order is `MemoryFrequency,
MaxMemoryFrequency, MaxMemoryFrequencyOC, MemoryBandwidth, PCIEBandwidth,
FanRPM, Power, Temperature, PowerStateOverride` (public page above; repo
mirror [`DxgkAdapterPerfData`](../src/common/abi/src/wddm_args.rs) at
`wddm_args.rs:183-195`, natural-alignment size `0x38` asserted at
`wddm_args.rs:549-551` and `:670-672`). The repo also records an earlier
`#pragma pack(1)` claim giving `0x35`
([`wddm_args.rs:176-182`](../src/common/abi/src/wddm_args.rs), comment at
[`dxgk.rs:4139`](../kernel-wddm/src/dxgk.rs)); offsets of the fields the KMD
writes (`0x00,0x08,0x10,0x28,0x2c,0x30`) are identical under both packings,
but total size is **UNVERIFIED** — see §6/T1. Do not change the wire
boundary on the basis of this spec.

**[A]** Task Manager does not call the KMD for per-process GPU memory:
usage/budget come from dxgkrnl/D3DKMT accounting
(`D3DKMT_QUERYVIDEOMEMORYINFO` / `IDXGIAdapter3::QueryVideoMemoryInfo`),
and engine percentages come from dxgkrnl/VidSch scheduler runtime over
submitted work. There is no `DxgkDdiQueryStatistics` callback to fill —
[TASKMGR_GPU_TELEMETRY.md:48](TASKMGR_GPU_TELEMETRY.md). The KMD's part is:
honest `NODEPERFDATA`/`ADAPTERPERFDATA`/`ADAPTERPERFDATA_CAPS` answers,
correct node metadata, and correct segment descriptors. Percentages and
per-process attribution are *derived by the OS* from real
submission/completion accounting; the KMD must never synthesize them.

**[A]** NVML is a public user-mode API surface
([NVML Device Queries](https://docs.nvidia.com/deploy/nvml-api/latest/api/group__nvmlDeviceQueries.html):
`nvmlDeviceGetTemperature`, `nvmlDeviceGetPowerUsage`,
`nvmlDeviceGetClockInfo`, power-limit and throttle-reason getters).
On Windows, NVML/`nvidia-smi` reach the driver through `D3DKMTEscape`
(`NVL` signature, `RM_CONTROL`/`RM_CONTROL_INLINE` escape ids
`0x05000024`/`0x0500002b`, repo constants at
[`wddm.rs:172,322-334`](../src/common/abi/src/wddm.rs)). This repo has no
NVML library and must not impersonate one; §5 designs a *clean-room
diagnostic escape* for a CPL/`nvidia-smi`-like client instead.

## 2. Current state at `53cb4966`: real, policy-derived, fabricated, unavailable

Verdict key: **REAL-PATH** = a live-read code path exists in source
(static `[A]` read only — this doc made no measurement; `[VM]`/`[H]`
remain absent, so "real" never means "measured today" here);
**POLICY** = derived from `nvml_policy_model::policy_for` generation rows
(architecture from probed identity is real; the *values* are generation
reference defaults, UNVERIFIED per SKU —
[`policy_for`](../src/nvidia/src/gpu/nvml_policy_model.rs) at
`nvml_policy_model.rs:233-335`, header warning at `:27-30`);
**FABRICATED** = a hard-coded number presented as a measurement (bug);
**UNAVAIL.** = zero-filled, indistinguishable from a real zero reading.

### 2.1 `DXGKQAITYPE_NODEPERFDATA` (24) — arm at `dxgk.rs:4107-4137`

**[A]** Handler zero-fills the output, then writes the same Hz value to
`Frequency` (+0x00), `MaxFrequency` (+0x08), and `MaxFrequencyOC` (+0x10):
`policy_for(arch).clocks.graphics_max_khz * 1000` (`dxgk.rs:4127-4134`),
arch from `ctx.adapter.identity` with `Blackwell2` fallback. Remaining
fields (`Voltage*`, `MaxTransitionLatency`) stay zero. It does not read any
node ordinal from `pInputData`, so every node gets the identical triplet.

| Field | Source of truth (intended) | Today | Verdict |
|---|---|---|---|
| `Frequency` (current) | Live per-domain clock from GSP-RM `CLK_GET_INFO` (`0x2080_1002`, [`telemetry.rs:14`](../src/nvidia/src/gpu/telemetry.rs), `controls.rs:70`) | Policy graphics **maximum** | **FABRICATED as a current reading** (it is a ceiling) |
| `MaxFrequency` | VBIOS/GSP ceiling for the SKU | Policy `graphics_max_khz` | **POLICY**, value UNVERIFIED per SKU |
| `MaxFrequencyOC` | Ceiling under current OC setting | Same policy value | **POLICY**; no OC source exists, value UNVERIFIED |
| `Voltage`, `VoltageMax`, `VoltageMaxOC` | GSP-RM voltage telemetry | 0 | **UNAVAIL.** (0 mV is not a plausible reading) |
| `MaxTransitionLatency` | GSP-RM / policy | 0 | **UNAVAIL.** |
| Per-node selection | No input per [DXGKARG_QUERYADAPTERINFO](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_queryadapterinfo) (`NODEPERFDATA` absent; other types NULL — §8.2 residue UNVERIFIED) | Handler reads no input; same answer for all nodes | **UNAVAIL.** per-node distinction (no public selection mechanism pinned) |

Honest behaviour today is already half right: the comment at
`dxgk.rs:4119-4122` states utilization stays zero because no real
submissions exist, and [TASKMGR_GPU_TELEMETRY.md:31](TASKMGR_GPU_TELEMETRY.md)
labels the triplet "policy ceilings, not measured current frequency". The
wire cannot carry that label — dxgkrnl/Task Manager will read `Frequency`
as current. Fix in T2 (§6).

**[A] Size/guard defect (F4):** from the public syntax in §1
(3×`ULONGLONG` + 3×`ULONG` + pad + `ULONGLONG`), natural
`sizeof(DXGK_NODE_PERFDATA) == 0x30` with `MaxTransitionLatency` at
`+0x28`. The handler guard `< 0x20` (`dxgk.rs:4108`) therefore accepts
buffers too small for the documented struct. Today's writes stay
within the first 24 bytes (`dxgk.rs:4132-4134`), so this is a
contract-guard defect, not a live overwrite. There is also **no repo
mirror** for `DXGK_NODE_PERFDATA` or `DXGK_ADAPTER_PERFDATACAPS` in
[`wddm_args.rs`](../src/common/abi/src/wddm_args.rs) — only
`DxgkAdapterPerfData` (`:183-195`). T2 raises the guard to `0x30`
and adds both mirrors with layout asserts.

### 2.2 `DXGKQAITYPE_ADAPTERPERFDATA` (25) — arm at `dxgk.rs:4138-4217`

**[A]** If `gsp_session` is non-null, the handler allocates a `0xcfc`-byte
non-paged pool buffer, takes `gsp_lock`, and calls
`query_live_temp_deci_c` (`dxgk.rs:4144-4173`); temperature then flows
through `GpuTelemetrySnapshot::default()` + `to_adapter_perfdata`
([`telemetry.rs:91-126,157-185`](../src/nvidia/src/gpu/telemetry.rs),
mapper at `:169` — `None` stays `None` in the logical object). The KMD
then maps each `Option` to `unwrap_or(0)` bytes (`dxgk.rs:4196-4214`) and
only writes offsets `0x00-0x17, 0x28-0x33`; bandwidth fields (`0x18,0x20`)
and `PowerStateOverride` (`0x34`) remain zero from the initial hole fill.

| Field (offset) | Source of truth (intended) | Today | Verdict |
|---|---|---|---|
| `MemoryFrequency` (+0x00) | Live memory clock, `CLK_GET_INFO` via GSP-RM | `policy.clocks.memory_max_khz` (snapshot field set from policy at `dxgk.rs:4198`) | **FABRICATED as current** (ceiling) |
| `MaxMemoryFrequency` (+0x08) | SKU/VBIOS max | Same policy value | **POLICY**, UNVERIFIED per SKU |
| `MaxMemoryFrequencyOC` (+0x10) | Max under current OC | Same policy value | **POLICY**, no OC source |
| `MemoryBandwidth` (+0x18) | Cumulative bytes counter sampled by RM | 0 (never written) | **UNAVAIL.** |
| `PCIEBandwidth` (+0x20) | Cumulative bytes counter sampled by RM | 0 (never written) | **UNAVAIL.** |
| `FanRPM` (+0x28) | `FAN_COOLER_GET_STATUS` (`0x2080_2702`) via GSP-RM | 0 (`snapshot.fan_rpm` never set) | **UNAVAIL.** — honest zero, but indistinguishable from stopped fan |
| `Power` (+0x2c, tenths %) | `PMGR_PWR_MONITOR_GET_STATUS` (`0x2080_2604`) mW ÷ rated limit | 0 (previous fixed `Power=73` placeholder already removed, comment `dxgk.rs:4185-4188`) | **UNAVAIL.**; removal was correct, do not re-add a constant |
| `Temperature` (+0x30, deci-C) | Live GSP-RM thermal policy status | `query_live_temp_deci_c` when GSP session live; else 0 | **REAL-PATH when the read succeeds (live GSP session required); 0.0 °C conflation bug when it does not** (`dxgk.rs:4213-4214`, noted at [TASKMGR_GPU_TELEMETRY.md:53](TASKMGR_GPU_TELEMETRY.md)) |

**[A]** The one REAL-PATH: `query_live_temp_deci_c`
([`gsp_session.rs:2330-2357`](../kernel-wddm/src/gsp_session.rs)) sends
`NV2080_CTRL_CMD_THERM_POLICY_GET_STATUS` (`0x2080_852b`, `0xcfc` B buffer,
caller pool — PASSIVE_LEVEL per its Safety contract), reads `T.Limit`
(24.8 fixed point) at +0x2e0, computes `90.0 − T.Limit`, clamps to
0..1250 deci-C. Caveat: the `90 °C TjMax` constant is labelled GB202
(`gsp_session.rs:2337`); applying it to Maxwell…Blackwell1 is
**UNVERIFIED**. Bounded: `params_buf.len() >= 0xcfc` checked, `ready`
checked, RPC failure → `None`.

**[A]** Bounds today: null/`output_data_size < 0x35` → `INVALID_PARAMETER`
(`dxgk.rs:4140-4142`). See §6/T1 for the `0x35` vs `0x38` size question;
the handler never writes past +0x33, so `0x35` is sufficient for its own
writes but may reject a dxgkrnl buffer sized to the packed struct — either
way it must be settled by measurement against the target WDK, not by this
spec.

### 2.3 `DXGKQAITYPE_ADAPTERPERFDATA_CAPS` (26) — arm at `dxgk.rs:4218-4253`

**[A]** Handler logs `policy_for(arch)` thermal trips + clock ceilings to
klog `KdAdpCap` (`dxgk.rs:4235-4244`) but then emits five hard-coded
constants for **every** architecture, including the zeroed Rubin row:
`1_792_000_000_000`, `64_000_000_000`, `3200`, `900`, `880`
(`dxgk.rs:4246-4250`). Guard: null/`output_data_size < 0x1c` →
`INVALID_PARAMETER`. Mapped to the public struct (§1):

| Field (offset) | Today | Verdict |
|---|---|---|
| `MaxMemoryBandwidth` (+0x00, B/s) | `1_792_000_000_000` for all SKUs | **FABRICATED** — no bus-width × rate derivation, no per-arch variation |
| `MaxPCIEBandwidth` (+0x08, B/s) | `64_000_000_000` for all SKUs | **FABRICATED** — PCIe gen/lanes from `policy.max_pcie_gen` + probed link are available in principle (`PcieGen::bandwidth_gbit_s`, `nvml_policy_model.rs:175-179`) but unused here |
| `MaxFanRPM` (+0x10) | `3200` for all SKUs | **FABRICATED** |
| `TemperatureMax` (+0x14, deci-C) | `900` (90.0 °C) for all SKUs | **FABRICATED**; policy thermal row says shutdown `950`, slowdown `850` (`nvml_policy_model.rs:247-250`) — the emitted bytes disagree with the model's own trips |
| `TemperatureWarning` (+0x18, deci-C) | `880` (88.0 °C) for all SKUs | **FABRICATED**; same disagreement |

The handler's own comment admits this: "emitted caps bytes are unchanged
(exact layout UNVERIFIED)" (`dxgk.rs:4232-4234`). Layout is in fact pinned
by the public page in §1 (5 fields, `0x1c` B natural size matches the
guard); what is unverified is the *values*. Fix in T1 (§6).

### 2.4 Escape path and local RM dispatcher — fabricated telemetry reachable by NVML-like clients

**[A]** `dxgk_ddi_escape` (`dxgk.rs:6711`) accepts `NVL`
(`0x4E564441`) / `NVWN` payloads, validates UMD-submit envelopes
fail-closed, answers four exact WARP shapes (8/16/56/48 B, shape
codes 1-4, `warp_mscb_escape` at `dxgk.rs:6678-6709`, dispatch
`:6684-6697` — the in-code comment at `:6676` also says "three" and
then lists four; do not inherit that miscount), and returns
`STATUS_NOT_SUPPORTED` for foreign signatures (`dxgk.rs:6737-6795`). Three
telemetry-relevant branches then exist, with opposite honesty:

1. **[A] REAL-PATH only on the session-live sub-path (failure masked
   as OK today):** pointer-bearing `BUS_GET_INFO`
   (`0x2080_1802` request → `0x2080_1823` V2) is bounced to a pool buffer
   and forwarded via `forward_rm_control_live` under `state_lock` +
   `gsp_lock` at PASSIVE (`dxgk.rs:6895-6960`, forward call at `:6927`),
   count bound `cnt <= 52`, user pointer range-checked
   (`0x10000 <= uptr < 0x0000_7fff_ffff_0000`). **Failure masking (F2):**
   the bounce buffer is zero-filled (`:6909`); a failed forward is
   collapsed to success (`unwrap_or(NvStatus::OK)`, `:6927-6928`), a null
   GSP session also yields `NvStatus::OK` (`:6929-6931`), and that OK is
   written back as the RM status (`:6955`) — so with no session or a
   failed RPC the caller receives OK plus zero-filled entries,
   indistinguishable from a healthy all-zero reply. Afterwards the
   handler also patches zero-valued entries (`idx 0x00→3`,
   `0x0d→0x10000`, `0x0f→pci_bus`, `dxgk.rs:6937-6944`). T5 must cover
   both the OK-masking and the patches.
2. **[A] FABRICATED:** pointer-bearing `CLK_GET_INFO` (`0x2080_1002`) never
   forwards; it writes a hard-coded table by domain word —
   `14_000_000` kHz (mem domains), `2_407_000` kHz (graphics/SM),
   `1_500_000` kHz (default) — into both the current and max slots of
   every entry (`dxgk.rs:6961-6988`, table at `:6973-6977`). Any
   NVML/`nvidia-smi` client reading clocks through this path gets invented
   numbers labelled as live. Fix in T4.
3. **[A] FABRICATED (local dispatcher):** RM controls that reach the
   in-core dispatcher ([`controls.rs`](../src/nvidia/src/rmapi/controls.rs))
   instead of live GSP-RM return constants presented as measurements:
   thermal temperature `38` °C (`handle_thermal_temp`, `controls.rs:764-771`);
   clocks `2_407_000`/`1_530_000` kHz SM and `14_000_000`/`877_000` kHz mem
   by PCI id (`handle_clk_info`, `:812-835`); power draw/limit
   `42_000`/`575_000` mW (5090) or `38_000`/`300_000` mW (`handle_pmgr_power`,
   `:838-851`); fan `30 %` / `1200` RPM (`:1101-1108`); utilization `1 %`
   "idle GPU util" (`PERF_GET_UTILIZATION`, `:1091-1098`); P-state always
   `1<<0` = P0 (`PERF_GET_CURRENT_PSTATE`, `:1083-1090`, comment claims
   live-verified bitmask shape — the *encoding* claim is `[O]`-labelled in
   code, the *value* P0 is still constant); ECC aggregate counts zero-filled
   with `OK` (`:1110-1114`, indistinguishable from a healthy read);
   `CLK_GET_DOMAINS` returns `0x3` GPC+MCLK (`:1067-1073`).

**[A]** The pure decoders for the real shapes already exist and are
host-tested: [`telemetry.rs`](../src/nvidia/src/gpu/telemetry.rs) control
ids at `:11-33`, snapshot at `:91-126`, `decode_repo_control_reply` at
`:266`, `EngineLoadTimes` borrowed view at `:337-463` (cumulative load
time — explicitly *not* Task Manager utilization (statement at
`telemetry.rs:92-93`) and
[TASKMGR_GPU_TELEMETRY.md:81-87](TASKMGR_GPU_TELEMETRY.md)), FB/BUS list
codecs at `:203-265,346-421`. The gap is transport honesty, not parsers:
a caller on path (2) or (3) cannot distinguish fabricated from measured.

### 2.5 Engine identity, VRAM capacity/usage, fences — what Task Manager will actually show

**[A] Engine identity is declared topology, not detection.**
`dxgk_ddi_get_node_metadata` (`dxgk.rs:7799-7834`) serves ordinals found
in `submit_model::AMPERE_WDDM_NODES` (8 entries,
[`submit_model.rs:1662`](../src/nvidia/src/gpu/submit_model.rs),
`lookup_ampere_node` at `:1752`) and returns `INVALID_PARAMETER` for the
rest. `DXGK_DRIVERCAPS` advertises six nodes
([TASKMGR_GPU_TELEMETRY.md:29,112](TASKMGR_GPU_TELEMETRY.md)) — the 6-vs-8
mismatch is pre-existing and owned by the caps/metadata lane, noted here
because Task Manager engine labels depend on it.
`dxgk_ddi_query_engine_status` (`dxgk.rs:3747-3793`, PASSIVE_LEVEL)
returns only the Responsive bit for table-known ordinals — correctly not
a busy percentage.

**[A] VRAM capacity is REAL-PATH declared (copied from translated BAR
resources; no measurement made for this doc); usage does not exist
in the KMD.**
`QuerySegment4` arm (`dxgk.rs:3954-4016`) logs
`vram_vaspace_model::visible_invisible_sizes(vram_total, bar1.size)`
(call `dxgk.rs:3977-3980`, klog `:3981-3987`) and fills two descriptors via
[`fill_segment_descriptor4`](../src/nvidia/src/rmapi/mod.rs)
(`rmapi/mod.rs:1938-1980`): segment 0 = BAR1 aperture,
size `min(bar1_size, 30 GiB)` when BAR ≥ 1 MiB else `256 MiB` fallback,
physical address copied from translated resources; segment 1 = shared
system aperture, hard-coded `8 GiB`
(`rmapi/mod.rs:1968-1978`, declared, not measured). Neither descriptor
carries used/budget — correctly: used/budget is VidMm/dxgkrnl accounting
(§1). The pure planner [`vidmm_model.rs`](../src/nvidia/src/gpu/vidmm_model.rs)
(first-fit/coalesce, `SegmentConfig` at `:116`) and
[`vram_vaspace_model.rs`](../src/nvidia/src/gpu/vram_vaspace_model.rs)
(INVISIBLE/visible split at `:871`) exist and are host-tested, but the
CreateAllocation/paging path that would make their accounting *the*
accounting OS sees is ranks 12–13 work — until then Task Manager "used"
must stay unavailable, never `total − heap_free`. The telemetry-side validator
`memory_usage()` ([`telemetry.rs:57-88`](../src/nvidia/src/gpu/telemetry.rs):
budget ≤ capacity, used ≤ budget, checked adds) is the shape any future
exposure must pass; `FB_GET_INFO_V2` `RAM_SIZE`/`HEAP_FREE` KiB
(`telemetry.rs:30-32`) are RM physical counters, never VidMm used bytes.

**[A] Fences are REAL-PATH completion tracking (atomics written by the
completion path) with no busy-time accounting.**
Per-adapter `last_completed_fence[8]` atomics
(`dxgk.rs:276-278`, `NodeFences` at
[`fence_tracker.rs:57`](../src/nvidia/src/fence_tracker.rs)) advance via
`fetch_max` on completion (`dxgk.rs:5197-5198`) and are reported by
`dxgk_ddi_query_current_fence` (`dxgk.rs:7499`). A fence value is a
completion *position*, not a duration: utilization requires timestamped
busy intervals ([TASKMGR_GPU_TELEMETRY.md:115-116](TASKMGR_GPU_TELEMETRY.md)),
which no current code records. `GpuTelemetrySnapshot.engine_util_percent`
(doc comment `telemetry.rs:92-93`, field `:94`; setter
`set_engine_utilization` at `:134-148`, percent ≤ 100 and ordinal < 16
checked) is the designated logical destination and has **no KMD writer**
today.

## 3. Honest unsupported behaviour, IRQL, and bounds (binding rules for all wiring)

**[A]** Every telemetry wiring commit below must obey:

1. **Caps vs live values.** Static maxima (`Max*`, `*Caps`) may be
   POLICY-derived and must be labelled as policy in code comments/klog;
   *current* fields (`Frequency`, `MemoryFrequency`, `FanRPM`, `Power`,
   `Temperature`, bandwidth counters) must be live-measured or explicitly
   unavailable — never a policy ceiling, never a constant.
2. **Zero is the only in-struct "unavailable" encoding, and it lies.**
   `DXGK_ADAPTER_PERFDATA`/`DXGK_NODE_PERFDATA` have no validity bits, so
   an unavailable current field must still be written 0 for dxgkrnl
   compatibility — but the KMD must simultaneously emit a distinct klog
   marker per unavailable group (existing pattern: `KdAdpCap`,
   `dxgk.rs:4238`) so offline analysis can separate "0 measured" from
   "0 unknown", and the CPL/diag client (§5) must render `unavailable`/`N/A` from the
   logical `Option`, never from the wire zero. Zero temperature (0.0 °C)
   is the worst conflation today (§2.2); T3 fixes the *observability*,
   the wire encoding cannot change.
3. **Fail closed on shape, not on data.** Null pointer or undersized
   output → `STATUS_INVALID_PARAMETER` (existing guards: NodePerf
   `< 0x20` at `dxgk.rs:4108` — undersized vs natural `0x30`, see
   §2.1/T2; AdapterPerf `< 0x35` at `:4140`, Caps
   `< 0x1c` at `:4219`). Unknown `DXGKQAITYPE_*` → `STATUS_NOT_SUPPORTED`
   (default arm). ABI-parsed but unhandled types today:
   `SegmentMemoryState=12`, `DeviceTypeCaps=28`
   ([`wddm.rs:94,101`](../src/common/abi/src/wddm.rs)) — both fall to the
   default `NOT_SUPPORTED` arm, which is the correct honest answer until
   VidMm accounting (T7) resp. a caps decision exists. Do not zero-fill
   and return SUCCESS for them.
4. **IRQL: PASSIVE_LEVEL only.** `DxgkDdiQueryAdapterInfo` is
   PASSIVE_LEVEL per Microsoft Learn (§1); the AdapterPerfData GSP RPC
   already requires it (pool alloc + `gsp_lock` + RPC,
   `dxgk.rs:4144-4173`). No telemetry query may be added to ISR/DPC/fence
   paths (DISPATCH/DIRQL): sampling there is limited to atomics/counters
   (the fence pattern, §2.5). `DxgkDdiEscape` user-pointer marshaling is
   likewise PASSIVE (existing branch comments, e.g. `dxgk.rs:6862`,
   BUS branch at `dxgk.rs:6897`); bounce buffers are `ExAllocatePool2(NON_PAGED)`
   with exact-size frees.
5. **Bounds.** Every copy-out is bounded by the caller-declared
   `output_data_size` and checked before a slice is formed; every
   user-pointer escape payload keeps the existing range check
   (`0x10000 <= ptr < 0x0000_7fff_ffff_0000`) and count caps (BUS ≤ 52,
   CLK ≤ 32, GR ≤ 64 — `dxgk.rs:6837,6900,6963`). New GSP queries reuse
   fixed pool buffers sized to the reply struct (temp: `0xcfc`), never
   stack arrays > 768 B class without audit exemption, never unbounded
   retries: one RPC attempt per query, failure → unavailable path.
6. **No identity fallback fabrication.** Arch fallback
   `Blackwell2` when `identity` is `None` (QAI arms:
   `dxgk.rs:4126`, `:4193`, `:4236`) silently applies GB202-class policy to unknown silicon.
   Today identity is probed at StartDevice so the fallback is defensive;
   wiring commits must klog when the fallback fires and must not extend
   fallback-based answers to new fields.

## 4. ECC / clock / power policy surface (open sources → pure model → KMD seat)

**[A]** The policy *math* already exists, pure and host-tested, in
[`nvml_policy_model.rs`](../src/nvidia/src/gpu/nvml_policy_model.rs)
(604 lines; tests in `nvml_policy_model/tests.rs`, 9 test fns) with
open-header provenance recorded at its header (`:13-30`:
`cl00de.h` throttle bits/domains/`RUSD_MEM_ERROR_COUNTS`,
`ctrl2080perf.h:893` P-state cmd, `ctrl2080ecc.h` ECC counters,
`ctrl2080fb.h:364` page-retirement index) and
[NVML_POLICY_MODEL.md](NVML_POLICY_MODEL.md). Inventory:

| Surface | Pure API (file:line) | Semantics | KMD seat today |
|---|---|---|---|
| Power-limit clamp | `clamp_power_limit` (`nvml_policy_model.rs:339-351`), `PowerPolicy{min,default,max}_mw` (`:186-197`) | In-range pass-through; out-of-range clamped to caller policy bound; zeroed row → `None`. No artificial restriction (unlock parity) | **None.** No setter exists; `policy_for` read only at QAI (`dxgk.rs:4128,4194,4237`) |
| P-state | `PState` 0..=15 (`:103-133`) from `PERF_GET_CURRENT_PSTATE=0x2080_2068` (`controls.rs:93`) | Raw encoding beyond 0..=15 **UNVERIFIED** ([NVML_POLICY_MODEL.md](NVML_POLICY_MODEL.md) §UNVERIFIED); local dispatcher returns constant P0 (§2.4.3) | **None** (no QAI field carries P-state; diag escape only, §5) |
| Clock domains + ceilings | `ClockDomain` Graphics/Memory/Video/SM (`:61-88`), `ClockLimits` (`:206-216`), `clamp_clock_khz` (`:395-412`) | Domain ceiling always; optional slowdown cap while thermal bits active | **Read-only misuse:** ceilings emitted as currents (§2.1/2.2) |
| Thermal trips | `ThermalPolicy{slowdown=850,shutdown=950,acoustic=None}` (`:199-204,247-251`) | Deci-C; acoustic **UNVERIFIED**, `None` on every row | Logged only (`KdAdpCap`); caps bytes fabricated instead (§2.3) |
| Throttle mask | `evaluate_throttle` (`:370-392`), bits 0..10 (`:42-53`) | SW/HW thermal ≥ trips; SW power cap when draw > limit; idle bit only when mask otherwise 0 | **None** |
| PCIe descriptor | `PcieGen` codes 1..5 (`:136-180`) | Rate table + raw `rate×lanes` Gbit/s, no encoding deduction | **None** in QAI; BUS escape forwards live codes (§2.4.1) |
| ECC accounting | `EccState::record/reset_volatile/status` (`:468-539`), counters (`:440-446`) | Checked adds (overflow fails closed, no partial update); 1 page retired per double-bit error (model policy); volatile reset preserves aggregate+retired; `ThresholdExceeded` at caller threshold | **None.** Local dispatcher zero-fills aggregate counts with OK (§2.4.3); GSP ECC controls (`0x2080_3403` aggregate in repo `controls.rs:104`; open-header volatile `0x20803401` per [NVML_POLICY_MODEL.md](NVML_POLICY_MODEL.md)) are never forwarded |
| Report seam | `report_from_snapshot` (`:558-604`) → `NvmlReport` (`:541-556`) | Snapshot fields pass through `Option`; limit falls back to policy default **only** when snapshot has none; PCIe code 6+ → `None` | **None** — no caller constructs it in KMD |

**[A]** Policy *values* caution (repeat of the model's own warning,
`nvml_policy_model.rs:233-236`): every per-arch mW/MHz/deci-C number in
`policy_for` rows (`:253-333`, table in [NVML_POLICY_MODEL.md](NVML_POLICY_MODEL.md))
is a generation reference default **UNVERIFIED per SKU**; runtime values
must come from VBIOS/GSP. Wiring must therefore treat `policy_for` output
as *declared policy*, suitable for maxima/clamps with labelling, and must
not present it as measured state. Rubin row (`:332`) zeroes
power/clocks/PCIe, but the shared `row()` helper still sets thermal
`slowdown=850, shutdown=950` (`:247-251`) for Rubin too — so the row
is **not** all-zero: `clamp_power_limit` → `None` and clocks are 0,
while the thermal trips leak through the helper. Caps builders must
special-case the zero-power row (T1), and diag/CPL must render a
zero-power row as unavailable rather than emitting helper-default
trips as Rubin maxima; QAI maxima must be 0, never §2.3 constants.

**[A]** Mutating policy (set power limit, set clocks, ECC reset/retire)
has **no clean-room seat today** and this spec does not invent one
silently: §5/T8 designs it as a separate, later commit behind the same
gate discipline as other KMD mutations, using only the clamp functions
above, PASSIVE_LEVEL, with read-back verification and default rollback.
Until T8 lands, honest behaviour for any NVML-style setter reaching the
KMD is `STATUS_NOT_SUPPORTED` / `NV_STATUS_NOT_SUPPORTED` — not a
fabricated local-dispatcher success.

## 5. `DxgkDdiEscape` diagnostics for a CPL / `nvidia-smi`-like client

**[A]** Existing seats (all PASSIVE_LEVEL, §3.4): `NVL` RM-control
forwarding to live GSP-RM for pointer-bearing GR/BUS (real, §2.4.1), the
generic out-of-line `RM_CONTROL` bounce (`dxgk.rs:6990+`), the
`\\.\NvAdminDevice` IOCTL family (`IOCTL_NV_ADMIN_READ_KLOG=0x08DE00F0`
etc., [`escape_params.rs:17-41`](../src/common/abi/src/escape_params.rs),
escape-id parse at `:46-65`), and the `NVWN` magic
([`wddm.rs:1229`](../src/common/abi/src/wddm.rs)). The CPL already renders
a `GpuStatusView` whose telemetry fields are logical `Option`s
([`gpu_status.rs:279-302`](../apps/nvdriver-cpl/src/gpu_status.rs)):
`temperature_c`, `power_mw`, clocks, utilizations, memory MB are each
`Option` (non-telemetry fields `adapter_id`/`adapter_name`/`lifecycle`/
`engine_utilization`/`offline_models` are not); display helper at
`:473-475` renders `unavailable` for `None`. That
view is the client contract to feed; it must never be fed wire zeros.

**[A] Design (read-only first, T8):** allocate **one new clean-room
escape subtype** in `nv-win-abi` under the existing `NVWN` magic —
`GET_TELEMETRY_SNAPSHOT` — returning a versioned, fixed-size record
encoding `GpuTelemetrySnapshot` + `NvmlReport` + per-field validity
(`Option` → validity bit per field, so *unavailable* survives the trip to
the client, unlike QAI wire zeros). Rules:

- Request: magic + version + subtype only; no user pointers (avoid the
  pointer-marshaling class entirely), output ≤ 4 KiB fixed bound,
  undersized → `INVALID_PARAMETER`, wrong version → `NOT_SUPPORTED`
  echoing supported version. This mirrors the fail-closed envelope
  validation already used for UMD-submit escapes (`dxgk.rs:6748-6767`).
- Response fields: arch (+`identity.is_none()` fallback flag), live
  temperature/power/fan/clocks/PCIe (only when the T3 GSP reads
  succeeded this call), policy maxima + trips (labelled POLICY in the
  record), throttle mask from `evaluate_throttle`, ECC counters/status
  from live GSP ECC reads once T8 forwards them, engine utilization
  `Option`s (all `None` until T6), VidMm used/budget `Option`s (all
  `None` until T7). Validity bits are the point: a client that ignores
  them is buggy by construction.
- IRQL PASSIVE; one bounded GSP RPC per sensor group per call (reuse T3
  pool buffers, `gsp_lock` held only around the RPC, never across
  copy-out); klog one marker per call group (`KdTele0` style) with
  success/failure per group — no per-field klog spam (QAI poll budget
  lesson at `dxgk.rs:4334-4338`).
- Auth: same device-open requirements as existing admin escapes; this
  spec takes no position on admin-vs-user gating beyond "do not widen
  the existing admin surface without a security review" — mutating
  subtypes (T8b) additionally require the gate discipline of other KMD
  mutations and are out of the read-only commit.

**[A]** What this is *not*: it is not NVML ABI compatibility. Stock
`nvml.dll`/`nvidia-smi` speak `NVL` RM controls; those keep working only
to the extent the forwarded controls are real (BUS only on the
session-live, forward-succeeded sub-path until T5 unmasks failure;
CLK after T4;
thermal/perf/power/fan/ECC after T5 stops fabricating and either forwards
or refuses). The CPL/`nvidia-smi`-like client for this driver is the
CPL diag view, not stock `nvidia-smi` — claiming stock-client
compatibility from this escape would be fabrication of a different kind.

## 6. Ranked smallest wiring commits (each: core builder + thin KMD seat + offline proof)

Order rationale: stop the bleeding (fabricated caps/clocks) first, then
make currents real, then utilization/VidMm (blocked on ranks 12–18), then
policy mutation last. All commits PASSIVE, bounded per §3. Owners per
roadmap GLM lane for QAI seats; KMD lead for `gsp_session` forwards.

### T1 — Honest `AdapterPerfDataCaps` + settle `0x35`/`0x38` (no live data needed)

Core: add `caps_from_policy(policy, pcie_gen, lanes: Option<u8>)` in
`telemetry.rs` (or `nvml_policy_model.rs`) returning the five public
fields as `Option`s: `TemperatureMax ← thermal.shutdown_deci_c`,
`TemperatureWarning ← thermal.slowdown_deci_c` (fixing the §2.3
disagreement with the model trips); `MaxPCIEBandwidth ←
PcieGen::bandwidth_gbit_s(lanes)` converted Gbit/s → B/s **only** when
both gen and lanes are known live/probed, else `None`; `MaxMemoryBandwidth`
and `MaxFanRPM ← None` (no validated source: memory bus width and fan
max are not in `policy_for` — deriving bandwidth from clock MHz alone
would be a new fabrication). **Zero-power-row rule (F12):** when
`!policy.power.present()` (Rubin, `nvml_policy_model.rs:332`), the
builder returns all-`None` — the shared `row()` helper otherwise
leaks helper-default thermal trips (850/950, `:247-251`) as Rubin
caps. KMD seat: write `Some` values, 0 for
`None`, keep `KdAdpCap` klog. Simultaneously resolve the AdapterPerfData
size question by *measurement note*: record targeted-WDK
`sizeof(DXGK_ADAPTER_PERFDATA)` evidence in the commit; until measured,
keep the `0x35` guard (writes ≤ +0x33 are safe under both packings,
§2.2) and say so. Proof: host unit tests for `caps_from_policy` (Rubin
zero row → all `None`/0; Ampere+lanes → PCIe B/s arithmetic incl.
overflow; trips pass-through), `KERNEL_WDDM_HOST_CHECK` pass.

### T2 — `NodePerfData`: ceilings labelled, current only when live

Core: `node_perf_from(policy, live_graphics_khz: Option<u32>)` pure
builder in `telemetry.rs`. KMD seat: add
`query_live_graphics_clock_khz` beside `query_live_temp_deci_c`
(`gsp_session.rs:2330`, same pool/lock/RPC discipline, `CLK_GET_INFO`
forward; reply-shape decode via existing `decode_repo_control_reply`
path — pointer-list form stays **UNVERIFIED**, use only the scalar form
the live forward actually returns, else `None`). Write
`Frequency ← live ?? 0`, `MaxFrequency/OC ← policy` (OC = max until an
OC source exists, comment it), voltages/latency 0 + klog `KdNodeNF`
when live read missing. Input: per
[DXGKARG_QUERYADAPTERINFO](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_queryadapterinfo),
`NODEPERFDATA` (24) is absent from the `pInputData` table and "Other
types don't require input, so `pInputData` is NULL" — so there is no
readable node ordinal to klog (residual ambiguity: the
`DXGK_NODE_PERFDATA` member text says "requested engine", implying a
selection mechanism the fetched pages do not specify; that residue
stays UNVERIFIED, §8.2). Keep one triplet for all nodes. Also raise
the guard from `< 0x20` to the natural `0x30` and add
`DxgkNodePerfData`/`DxgkAdapterPerfDataCaps` mirrors with
size/offset asserts in `wddm_args.rs` (§2.1). Proof: builder host tests (live present/absent,
Rubin zero); canned-reply harness replaying a recorded CLK reply
through the decoder (no `[VM]` claim).

### T3 — `AdapterPerfData`: live memory clock, fan, power; temperature observability

Core: extend the snapshot assembly (pure): `power_tenths_percent ←
power_draw_mw × 1000 / policy_max_mw` with checked math and `None` when
draw/limit-max unknown (never `unwrap_or` a percent); bandwidth fields
stay `None` until a cumulative-counter source is pinned (do not
differentiate a counter — that is a measurement design, not wiring).
KMD seat: GSP forwards for `PMGR_PWR_MONITOR_GET_STATUS`
(`0x2080_2604`), `FAN_COOLER_GET_STATUS` (`0x2080_2702`) and mem clock
via T2's CLK path, each one attempt, pool buffers, `Option` results;
remove the policy value from `memory_clock_khz` snapshot field
(`dxgk.rs:4198`) — maxima keep policy values, current comes only from
live read. Temperature: keep wire write, add klog `KdTempNA` when
`temp_deci_c` is `None` (distinguishes 0.0 °C unknown, §3.2). Proof:
host tests for percent conversion (0 %, 100 %, overflow, missing max);
QAI harness with canned GSP replies (success → fields populated;
failure → zeros + `KdTempNA`); stack/pool audit unchanged (no new large
stack arrays).

### T4 — Escape `CLK_GET_INFO`: forward live or refuse (delete fabricated table)

KMD seat only: replace the hard-coded domain table
(`dxgk.rs:6973-6977`) with the BUS-branch pattern — bounce to pool,
`forward_rm_control_live(CLK_GET_INFO)`, copy back, status from RM — or,
if the live forward shape cannot be validated for the pointer-list form,
return `STATUS_NOT_SUPPORTED` without touching the buffer. Keeping the
table "for compatibility" is not an option: §2.4.2 is a live bug.
Proof: escape harness with canned replies (forward success copies
verbatim; GSP down → NOT_SUPPORTED, buffer untouched); host-check pass.

### T5 — Local dispatcher: stop fabricating measurements

`controls.rs` seats: for telemetry controls with no live source in the
local dispatcher — thermal temp (`:764`), util (`:1091`), P-state
(`:1083`, value), PMGR power (`:838`), fan (`:1101`), ECC aggregate
(`:1110`) — return `NvStatus::NOT_SUPPORTED` (check the repo's exact
constant name at implementation time) instead of constants/zero-fill OK,
**or** route through the live forwarder when a GSP session is attached
(preferred where T3's forwards exist). Structural handlers (domains,
caps shapes) stay. Also cover the BUS escape branch's OK-masking
(`dxgk.rs:6909` zero-fill, `:6928` `unwrap_or(OK)`, `:6929-6931`
null-session OK, `:6955` OK write-back — §2.4.1): propagate the RM
failure (or NOT_SUPPORTED with no session) instead of returning OK
with zero-filled entries. Also inventory the BUS zero-patches
(`dxgk.rs:6937-6944`): keep only patches backed by a stated source
(`pci_bus` copied from probed identity; `idx0→3`, `0x0d→0x10000` need a
pinned source or deletion). Proof: dispatcher host tests asserting
NOT_SUPPORTED (not fabricated values) for each listed control with no
session, BUS-branch harness asserting failure/no-session no longer
returns OK with zero entries, and live-shaped replies with canned session; grep gate: no
remaining hard-coded measurement constants in the listed handlers.

### T6 — Engine utilization from real completions (blocked on ranks 16/18)

⊗ Blocked: needs genuine submissions retiring through fences (§2.5).
Design only until then: a pure `UtilizationWindow` in `submit_model`/
`telemetry.rs` — per-node `(busy_ticks, window_ticks)` accumulated from
submit-start/complete timestamps recorded by the completion path
(atomics only at DISPATCH; interval math at PASSIVE query time);
`engine_util_percent[node] ← busy×100/window` only after a complete
window with ≥1 retired fence, else `None`. RM engine-load-times
cumulative counters (`telemetry.rs:337-463`) may be sampled for the
*diag escape* (§5) labelled cumulative — never converted to % (§2.4).
Proof (when unblocked): `sim_gpu_model` scripted submit/complete replay
asserting % for known busy fractions, 0 % for idle window, `None`
before first window; no OS claim until [VM].

### T7 — VidMm usage exposure (blocked on ranks 12–13)

⊗ Blocked: needs CreateAllocation/paging accounting live. Design: the
KMD never computes used/budget for Task Manager (§1) — dxgkrnl does from
VidMm tracking of real allocations. KMD-side deliverables are only:
(a) segment descriptors stay REAL-PATH declared (§2.5; replace the hard-coded
8 GiB shared aperture with a named, klogged policy constant derived
from system RAM if/when a source is pinned — until then comment it as
declared); (b) `SegmentMemoryState` (12) stays NOT_SUPPORTED until
VidMm accounting exists to answer it truthfully; (c) diag escape (§5)
exposes `memory_usage()`-validated totals ([`telemetry.rs:57-88`](../src/nvidia/src/gpu/telemetry.rs))
once the model is wired, `None` before. Proof: `vidmm_model` harness
alloc/free replay → used/budget invariants (used ≤ budget ≤ capacity)
from the existing core tests; QAI segment harness unchanged.

### T8 — Read-only diag escape, then (separately) gated policy setters

8a (read-only): §5 `GET_TELEMETRY_SNAPSHOT` — ABI codec in `nv-win-abi`
(host-tested round-trip + fuzz bounds, like UMD-submit envelopes),
KMD handler composing T2/T3 live reads + `report_from_snapshot` +
ECC live forwards (`ECC_GET_AGGREGATE 0x2080_3403` and volatile per
open header, else validity=absent), CPL `GpuStatusView` fed from it
with `unavailable` rendering preserved (`gpu_status.rs:473-475`). Proof: ABI codec tests; escape harness
(canned replies → snapshot compare; GSP down → validity all-absent +
SUCCESS with absent bits, *not* fabricated zeros presented as data);
CPL view-model tests with mock snapshots (existing `mod tests` at
[`gpu_status.rs:478`](../apps/nvdriver-cpl/src/gpu_status.rs), display
helper `:473-475`).
8b (mutating, separate future commit, gated): `SET_POWER_LIMIT`
(clamp via `clamp_power_limit`, then forward PMGR set, read back,
rollback to previous on mismatch), `SET_CLOCK` (clamp via
`clamp_clock_khz` + throttle evaluation), ECC volatile reset (record
via `EccState::reset_volatile` only on confirmed GSP reset). Each
setter: PASSIVE, audited, default-restore on StopDevice. Until 8b,
setters → NOT_SUPPORTED (§4). Proof: clamp/throttle/Ecc host tests
already exist ([NVML_POLICY_MODEL.md](NVML_POLICY_MODEL.md) §Verification);
setter harness must prove out-of-range requests are clamped (never
rejected-into-fabrication, never passed through unclamped beyond policy).

## 7. Verification summary (what "done" means per commit) [A]

- `[V]` host unit tests in `nv-win-core`/`nv-win-abi` for every pure
  builder/codec (T1–T3, T6, T8a); existing suites:
  `telemetry.rs` tests (`mod tests` at `:476`, 8 test fns),
  `nvml_policy_model/tests.rs` (9 test fns).
- `[V]` KMD host type-check gate per [KERNEL_WDDM_HOST_CHECK.md](KERNEL_WDDM_HOST_CHECK.md)
  for every `dxgk.rs`/`gsp_session` touch; IRQL/stack audits must not
  regress (pool buffers, PASSIVE only, §3).
- `[V]` path harness with canned GSP replies (the QAI/escape branches
  take reply buffers as inputs — replay them; assert both populated and
  unavailable paths, including buffer-untouched on refusal, T4).
- `[A]` grep/read audit: no hard-coded measurement constants remain in
  the §2.3/§2.4 seats after T1/T4/T5 (list the exact constants in the
  commit message so reviewers can grep them).
- Explicitly **not** claimed by any of T1–T8: `[VM]` Task Manager
  rendering, `[H]` silicon values, stock `nvidia-smi` compatibility.
  Those need a VM run with KDNET per repo protocol, separately approved.

## 8. UNVERIFIED / open items (do not guess these into code)

1. PerfData sizes: `DXGK_ADAPTER_PERFDATA` natural `0x38`
   ([`wddm_args.rs:183-195,549`](../src/common/abi/src/wddm_args.rs)) vs
   packed `0x35` claim (`dxgk.rs:4139`) — offsets agree, resolve by
   targeted-WDK `sizeof` measurement (T1). `DXGK_NODE_PERFDATA`
   natural `0x30` (latency at `+0x28`, §2.1) vs handler guard `< 0x20`
   (`dxgk.rs:4108`) — raise guard + add missing
   `NODE_PERFDATA`/`ADAPTER_PERFDATACAPS` mirrors in `wddm_args.rs` (T2).
2. `DXGK_NODE_PERFDATA` input: **resolved** — no input per
   [DXGKARG_QUERYADAPTERINFO](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_queryadapterinfo)
   (`NODEPERFDATA` absent; other types' `pInputData` is NULL). Residue
   UNVERIFIED: the "requested engine" member text implies a selection
   mechanism those pages do not specify (§2.1, T2).
3. `MaxTransitionLatency` unit; voltage telemetry RM source — no pinned
   open source consulted here. Stay 0/unavailable.
4. `policy_for` values per SKU (power/clocks/trips) — generation
   defaults, UNVERIFIED ([NVML_POLICY_MODEL.md](NVML_POLICY_MODEL.md)).
   Affects labelled maxima/clamps only, never currents after T2/T3.
5. GB202 TjMax 90 °C constant in `query_live_temp_deci_c`
   (`gsp_session.rs:2337`) applied to all archs — per-arch TjMax
   **UNVERIFIED** outside GB202.
6. `CLK_GET_INFO` pointer-list reply shape vs scalar repo handler shape
   ([TASKMGR_GPU_TELEMETRY.md:79](TASKMGR_GPU_TELEMETRY.md),
   `controls.rs:812-835` comment) — live forward must validate the shape
   it actually receives (T2/T4), else refuse.
7. P-state raw encoding beyond 0..=15; ECC retirement internals;
   acoustic trip — all **UNVERIFIED** per
   [NVML_POLICY_MODEL.md](NVML_POLICY_MODEL.md) §UNVERIFIED.
8. BUS zero-patch values `idx0→3`, `0x0d→0x10000` (`dxgk.rs:6937-6944`):
   source unpinned in repo comments — T5 must pin or remove.
9. 6-node caps vs 8-node metadata mismatch (§2.5) — owned outside this
   spec; Task Manager engine labels depend on the resolution.
10. Cumulative bandwidth counters (memory/PCIe bytes): RM source and
    sampling semantics unpinned — fields stay unavailable (T3) rather
    than differentiated guesses.




