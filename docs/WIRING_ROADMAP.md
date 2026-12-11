# Pure-Model Wiring Roadmap

Static `[A]` ranking of the unwired pure models in `src/nvidia` (`nv_win_core`) by value toward a full-WDDM picture, written from model headers and `kernel-wddm` handler reads — not from commit subjects alone. Status counts come from the generated wiring audit in [MODEL_WIRING_AUDIT.md](MODEL_WIRING_AUDIT.md) at `b0ca107`: 38 models, WIRED 0, PARTIAL 7, UNWIRED 31. P-GLM-9 (`c5182ec`) landed during writing; a fresh wiring run at HEAD reads PARTIAL 11 / UNWIRED 27, and rows below mark both states. `dxgk.rs` below means `kernel-wddm/src/dxgk.rs` unless a fuller path is given.

Ranking method `[A]`:

- Tier 1 is the gate-5 scanout chain, ordered by dependency (gate interlock first, flip decisions last).
- Tier 2 is the Task Manager / CPL telemetry surface; it can land in parallel with tier 1.
- Tier 3 is the first-rendering chain (memory, page tables, channels, submission, interrupts).
- Tier 4 is everything else, scanout-adjacent encoders first.
- Owner lanes `[A]`: KMD lead owns `gsp_session/*`, `klog.rs`, `ampere.rs`, evo/gate paths, `firmware.rs`, `tools/vfio/*`; GLM owns QueryAdapterInfo/QueryStatistics handlers; Spark owns Present/flip/vsync/interrupt/power handlers. Unlisted DDI surfaces default to the KMD lead as `kernel-wddm` owner.
- `PARTIAL (P-GLM-8)` marks the four models first referenced by commit `413e5fd` (monitor-discovery/VidPn wiring); `PARTIAL (P-GLM-9)` marks the four first referenced by `c5182ec` (Task Manager/adapter-telemetry wiring); `PARTIAL (earlier)` marks pre-existing partial use. No roadmap line here is kernel-gate-checked until its named offline proof runs `[A]`.

## Tier 1 — Gate 5 scanout: full WDDM shows a real picture

Tier-1 `[A]` chain, dependency order:

| Rank | Model (status) | Target DDI / call site | Owner | Blocking prerequisites | Risk (stack/IRQL) | Offline proof |
|---|---|---|---|---|---|---|
| 1 | `hw_gate` (UNWIRED) | `ampere_evo_kick` entry, `gsp_session/ampere.rs:1732` — gate check before any BAR0 PUT | KMD lead | Persistent opt-in storage + per-boot counter owned by the KMD (model is pure, no I/O); approved gate-5 plan + host-safety preflight | Caller runs in the PASSIVE gate path; wrong default means an accidental kick (host-hang class) | 7 inline tests; harness: kick refuses when gate is closed; wiring flip |
| 2 | `bar_engine_init_model` (UNWIRED) | `dxgk_ddi_start_device` `dxgk.rs:1697`, BAR/resource stage at `:1751` | KMD lead | Translated-resource list from `DxgkCbGetDeviceInformation` (`dxgk.rs:1737`) stays the BAR source | PASSIVE boot path; step order errors hang boot; keep BarStep replay stack-bounded | Core tests; StartDevice harness replaying BarStep order; wiring flip |
| 3 | `dp_link_model` (UNWIRED) | GSP-session DP training at boot; link-config input already read at `ampere.rs:1884` | KMD lead | AUX transport owned by GSP session; `head_readback` link-config decode as input | PASSIVE boot; AUX retries must stay bounded, no unbounded poll | Core tests; scripted-AUX training harness; wiring flip |
| 4 | `head_readback` (PARTIAL, earlier; 26%) | Readback probes in `ampere.rs:1815` onward; remaining surface feeds gate-5 preconditions | KMD lead | None new — transport and bounded reply buffers already exist | PASSIVE gate path; fixed-size reply buffers only | 8 inline tests; recorded-reply replay; coverage rises past current 18 symbols |
| 5 | `evo_bringup` (UNWIRED) | Gate sequencer driving `ampere_evo_kick` stages (`ampere.rs:1732`) for gate 5+ | KMD lead | Ranks 1, 3, 4; approved three-line gate plan + preflight | PASSIVE sequences with BAR0 polls; existing PUT/GET guards bound each kick | Core tests; offline gate-sequence replay harness (no MMIO); wiring flip |
| 6 | `present_model` (PARTIAL, P-GLM-8 caps only, 1/25) | `dxgk_ddi_present` `dxgk.rs:3552`; `SetVidPnSourceAddress` `:2435`; visibility `:2487`; `GetScanLine` `:2545`; caps already at `:5491` | Spark | Rank 5 modeset live before flip decisions carry picture value; VSYNC source (timer stand-in today, `dxgk.rs:2589`) | Present is PASSIVE; flip path may run at DIRQL per [DISPLAY_SCANOUT_CONTRACT.md](DISPLAY_SCANOUT_CONTRACT.md) — decision steps only, no RPC or allocation on the flip path | Core tests; harness mirroring `DXGKARG_PRESENT` decision table; coverage rises |
| 7 | `power_lifecycle_model` (UNWIRED) | `dxgk_ddi_set_power_state` `dxgk.rs:2625`; stop-device `:2081`; reset-from-timeout `:5386` | Spark | Teardown must quiesce kick/DPC state first (ranks 1, 5) | PASSIVE power transitions racing DPC work at DISPATCH | Core tests; lifecycle transition harness; wiring flip |

## Tier 2 — Task Manager / CPL telemetry

Tier-2 `[A]` chain; GLM lane, independent of tier 1:

| Rank | Model (status) | Target DDI / call site | Owner | Blocking prerequisites | Risk (stack/IRQL) | Offline proof |
|---|---|---|---|---|---|---|
| 8 | `telemetry` (PARTIAL, P-GLM-9; AdapterPerfData at `dxgk.rs:3058`) | QueryAdapterInfo perf answers: NodePerfData `dxgk.rs:2945`, AdapterPerfData `:2964` (landed), AdapterPerfDataCaps `:3014` | GLM | GSP reply buffers already owned by `gsp_session`; perf-counter source mapping for the remaining surface | PASSIVE query; bounded copy-out only | 8 inline tests; QAI harness with canned replies; coverage rises past 2/35 |
| 9 | `nvml_policy_model` (PARTIAL, P-GLM-9; `policy_for` at `dxgk.rs:2997`) | QueryAdapterInfo perf/caps answers (`dxgk.rs:2997,3056,3098` landed); `dxgk_ddi_escape` `:4999` + CPL diag next | GLM | Clean-room escape subtype allocation in the ABI crate | PASSIVE query/escape; clamp/policy math only | Core tests; escape harness; CPL diag snapshot compare |
| 10 | `fence_tracker` (PARTIAL, earlier; 18%) | `dxgk_ddi_get_node_metadata` `dxgk.rs:5552` (`NodeFences` field at `:262`); submit completion | KMD lead | Submit/interrupt completion actually retires fences (rank 18) | DISPATCH-adjacent completion; atomics only, no sleeping locks | 8 inline tests; node-metadata harness; coverage rises |
| 11 | `sync_timeline` (UNWIRED) | `dxgk_ddi_query_current_fence` `dxgk.rs:5462`; `dxgk_ddi_signal_monitored_fence` `:4220` | KMD lead | Rank 10 backing store | PASSIVE query, DISPATCH signal; bounded timeline steps | 1 inline test; timeline harness; wiring flip |

## Tier 3 — First rendering

Tier-3 `[A]` chain, dependency order (memory/page tables → channels → streams → submit → queues → interrupts):

| Rank | Model (status) | Target DDI / call site | Owner | Blocking prerequisites | Risk (stack/IRQL) | Offline proof |
|---|---|---|---|---|---|---|
| 12 | `vidmm_model` (UNWIRED) | `dxgk_ddi_create_allocation` `dxgk.rs:3194` segment choice; `dxgk_ddi_build_paging_buffer` `:4461` | KMD lead | `vram_vaspace_model` segment plan (rank 34) or current segment table as interim; rank 13 builder | Paging path at raised IRQL; fixed arrays, no pageable allocation or locks | Core tests; allocation-decision harness; wiring flip |
| 13 | `gmmu_ga10x` (UNWIRED) | BuildPagingBuffer UPDATE_PAGE_TABLE payload `dxgk.rs:4473`; `GetRootPageTableSize` `:3685`; `SetRootPageTable` `:4028` | KMD lead | Rank 12 segment/level decisions; caller-owned arena lifetime | Raised-IRQL paging; arena and stack sizing are the hazard | Core tests; walk-back harness over canned PD/PTE buffers; wiring flip |
| 14 | `channel_alloc_model` (UNWIRED) | `dxgk_ddi_create_context` `dxgk.rs:4336`; GSP-session channel setup | KMD lead | Live GSP-RM session from StartDevice; rollback ownership | PASSIVE create; bounded RPC reply buffers | Core tests; bringup/teardown replay on the sim oracle; wiring flip |
| 15 | `engine_push_model` (UNWIRED) | DMA stream build inside the SubmitCommand path (`dxgk.rs:4661`, GSP publish) | KMD lead | Rank 14 rings; `evo_ring` bookkeeping pattern already in the kick path | DISPATCH-adjacent submit; preallocated stream buffers, no mid-submit allocation | Core tests; golden-stream replay against the sim oracle; wiring flip |
| 16 | `submit_model` (PARTIAL, P-GLM-9; node lookup/metadata at `dxgk.rs:2675,5648`) | `dxgk_ddi_submit_command` `dxgk.rs:4661`; virtual submit `:4693`; render stub `:3529` | KMD lead | Ranks 14–15; fence retirement via rank 18 | Raised-IRQL submit; never wait inline for completion | Core tests; submit/fence harness; coverage rises past 2/132 |
| 17 | `hw_queue_model` (UNWIRED) | `dxgk_ddi_create_hw_queue` `dxgk.rs:4126`; submit-to-queue `:4184`; signal fence `:4220` | KMD lead | Rank 16 submit rings; rank 11 monitored-fence timeline | DISPATCH submit/signal; bounded queue steps on stack | Core tests; hw-queue scheduling harness; wiring flip |
| 18 | `irq_demux_model` (UNWIRED) | `dxgk_ddi_interrupt_routine` `dxgk.rs:5351`; `dxgk_ddi_dpc_routine` `:5365`; ControlInterrupt2/3 `:2565,2602` | Spark | Real MSI-X source wiring (timer stand-in today, `dxgk.rs:2589`); fence-retire contract with rank 16 | DIRQL/DPC — highest tier: ack/demux steps only, no RPC, no new lock pattern beyond the existing state lock | Core tests; ISR snapshot replay harness; wiring flip |

## Tier 4 — The rest

Tier-4 `[A]` order: scanout-adjacent encoders, monitor-discovery completion, then breadth models:

| Rank | Model (status) | Target DDI / call site | Owner | Blocking prerequisites | Risk (stack/IRQL) | Offline proof |
|---|---|---|---|---|---|---|
| 19 | `scanout_plan` (UNWIRED) | Commit/SetTimings composition: `dxgk_ddi_commit_vid_pn` `dxgk.rs:2527`, `dxgk_ddi_set_timings_from_vid_pn` `:5673` | Spark | Tier-1 chain (rank 5) | PASSIVE commit; planning work stays allocation-light | 5 inline tests; commit-plan harness |
| 20 | `evo_core` (UNWIRED) | Core-channel method words for the kick control stage (`ampere.rs:1732`) | KMD lead | Rank 14 Core DMA channel IDs | PASSIVE gate path; word buffers fixed-size | 4 inline tests; golden-word diff vs kick stream |
| 21 | `evo_window` (UNWIRED) | Window-channel packets for the kick window stage | KMD lead | Rank 14 Window channel | PASSIVE gate path | 5 inline tests; golden-word diff vs kick stream |
| 22 | `evo_ring` (PARTIAL, earlier; 15%) | `ampere_evo_kick` reserve/publish, `ampere.rs:1740` (already used); extend to submit path | KMD lead | Rank 16 submit rings | Gate path; bounded ring, no heap | 5 inline tests; coverage rises past PushRing/RingWrite |
| 23 | `evo_notifier` (UNWIRED) | Completion wait after kick in `gsp_session`; VSYNC notify via DPC callback | KMD lead | Rank 5 sequencer; rank 18 interrupt source (Spark owns the notify side) | PASSIVE poll with bounds; DPC-side read is Spark's | 4 inline tests; notifier snapshot harness |
| 24 | `edid` (PARTIAL, P-GLM-8; 8%) | `dxgk_ddi_query_device_descriptor` `dxgk.rs:2217` (via `kmdod/vidpn.rs:237`); `RecommendMonitorModes` `:2405` | GLM | Multi-block/CTA extension reads (today one validated 128-byte block, `dxgk.rs:2242`) | PASSIVE; block-bounded copies | 8 inline tests; descriptor harness; coverage rises |
| 25 | `mode_list` (UNWIRED) | `dxgk_ddi_recommend_monitor_modes` `dxgk.rs:2405` | GLM | Rank 24 extended EDID data | PASSIVE; mode list capped at 64 entries | 8 inline tests; mode-list harness; wiring flip |
| 26 | `child_model` (PARTIAL, P-GLM-8; 25%) | `QueryChildRelations` `dxgk.rs:2150`; `QueryChildStatus` `:2190`; `QueryDeviceDescriptor` `:2217` | GLM | Rank 3 link/HPD truth replaces the always-connected assumption | PASSIVE polls; no blocking reads | Core tests; child-status harness; coverage rises past 5/20 |
| 27 | `vidpn_model` (PARTIAL, P-GLM-8; 21%) | `IsSupportedVidPn` `dxgk.rs:2324`; `RecommendFunctionalVidPn` `:2316`; `SetTimingsFromVidPn` `:5673` | GLM | Ranks 24–25 real mode lists; rank 19 commit path | PASSIVE; planning structures heap-free | Core tests; topology harness; coverage rises past 5/24 |
| 28 | `mpo_model` (UNWIRED) | `dxgk_ddi_set_vid_pn_source_address_mpo3` `dxgk.rs:2461` (synthetic segment today) | Spark | Rank 21 window planes; rank 6 flip path | Flip path DIRQL-paced per contract doc; validation steps only | Core tests; MPO3 header harness |
| 29 | `mst_topology_model` (UNWIRED) | Multi-target child relations (`dxgk.rs:2150`) + AUX in `gsp_session` | GLM | Rank 3 AUX transport; rank 26 multi-child state | PASSIVE; sideband retries bounded | Core tests; MST routing harness |
| 30 | `hdmi_audio_model` (UNWIRED) | `dxgk_ddi_update_monitor_link_info` `dxgk.rs:5803`; audio caps via descriptor query | KMD lead | Rank 3 AUX E-DDC transport | PASSIVE; ELD/InfoFrame buffers fixed-size | Core tests; ELD golden-bytes harness |
| 31 | `color_cursor_model` (UNWIRED) | `dxgk_ddi_set_target_gamma` `dxgk.rs:5723`; pointer shape/position `:5454,5447` | Spark | Rank 6 present/flip live | PASSIVE setters; LUT upload chunked | Core tests; LUT/CSC plan harness |
| 32 | `panel_edp_psr_model` (UNWIRED) | Panel sequencing inside `dxgk_ddi_set_power_state` `dxgk.rs:2625` | Spark | Rank 7 power lifecycle; eDP applicability on the GA104 DP head | PASSIVE; waits returned as steps, never slept inline at raised IRQL | Core tests; sequencer harness |
| 33 | `dma_sg_iommu_model` (UNWIRED) | BuildPagingBuffer DMA translation `dxgk.rs:4461`; aperture mapping `:4082` | KMD lead | Rank 13 GMMU mapping seam | Raised IRQL; fixed-size extent arrays | Core tests; scatter-gather coalescing harness |
| 34 | `vram_vaspace_model` (PARTIAL, P-GLM-9; segment sizes at `dxgk.rs:2854`) | CreateAllocation segment plan `dxgk.rs:3194`; QuerySegment answers `:2815` (sizes landed) | KMD lead (segment answers: GLM) | Rank 12 segment configs | PASSIVE create; paging consumer runs raised | Core tests; allocator harness; coverage rises past 1/40 |
| 35 | `pre_gsp_exec_model` (UNWIRED) | StartDevice fallback when GSP-RM is absent (`gsp_session` boot selection) | KMD lead | Shared interlocks with ranks 1–2 | PASSIVE boot; long sequences stack-bounded | Core tests; pre-GSP bringup replay harness |
| 36 | `video_engine_model` (UNWIRED) | `dxgk_ddi_create_context` video types `dxgk.rs:4336`; NVENC caps escape | KMD lead (caps query: GLM) | Rank 14 video channel classes | PASSIVE create; capability/session math only | Core tests; session-allocator harness |
| 37 | `sim_gpu_model` (UNWIRED) | None — offline oracle composing ranks 12–16 over caller-owned memory | Muse Code (fuzz lane) | Ranks 12–16 models exist (they do) | None kernel-side; never shipped in the driver | Oracle replay/fuzz suites; stays UNWIRED in the kernel audit by design |
| 38 | `rtd3_pm` (UNWIRED) | D3cold path inside `dxgk_ddi_set_power_state` `dxgk.rs:2625` | Spark | Rank 7 power lifecycle | PASSIVE power; preservation copies bounded | Core tests; suspend/resume harness |

## Sequencing notes

Sequencing `[A]` for the orchestrator:

- Gate-5 critical path is ranks 1→5 (interlock, BAR init, link training, readback preconditions, sequencer) and only then rank 6 present/flip decisions; rank 7 power lifecycle surrounds it and is not on the critical path.
- Tier 2 (ranks 8–11) is GLM-lane query work and can land in parallel with tier 1; rank 10/11 also unblock honest Task Manager timelines once rank 18 retires fences.
- Tier 3 order is a dependency chain (12→13→14→15→16→17); rank 18 interrupt demux contracts with rank 16 and can be built against its harness first.
- P-GLM-8 (`413e5fd`) already landed the monitor-discovery partials marked above (ranks 6 caps-only, 24, 26, 27); completing those surfaces is rank 24–27 work, not new wiring from zero. P-GLM-9 (`c5182ec`) then landed the telemetry partials (ranks 8, 9, 16, 34) via QueryAdapterInfo perf answers; the remaining surface on those four is the bulk of the work.
- Every flip from UNWIRED to PARTIAL/WIRED in [MODEL_WIRING_AUDIT.md](MODEL_WIRING_AUDIT.md) is the receipt that a row above actually landed; until then the model is catalogue state only `[A]`.
