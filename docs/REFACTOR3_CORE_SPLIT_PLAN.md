# REFACTOR-3 — `nv-win-core` / `nv-win-abi` split plan (STEP 1, PLAN ONLY) [A]

**Status:** PLAN awaiting Orchestrator B acceptance and composition of the
conflicting lanes. **No production code moved yet.** Evidence tags: `[A]`
static inventory/design only; no VM, GPU, or hardware claims.

**Base:** composition tip `28381753d95610c79b7c7a35ebb8548a69571873`
(tree `542251cd49d9acd9e690ef9a1e525e5fa8a0cd59`). Worktree:
`/home/pepe/nvdriver-wt/refactor3-core` (branch `wt/refactor3-core`).

**Scope (STEP 2):** split only these oversized files into focused portions,
keeping each original path as a thin facade that re-exports every existing
symbol:

- `src/nvidia/src/rmapi/mod.rs` (4,419 lines)
- `src/nvidia/src/rmapi/controls.rs` (1,434 lines)
- `src/nvidia/src/gpu/display/first_modeset_model.rs` (3,021 lines)
- `src/nvidia/src/gpu/channel_alloc_model.rs` (2,787 lines)
- `src/nvidia/src/gpu/display/gate5_rm_sequence_model.rs` (2,475 lines)
- `src/nvidia/src/gpu/first_workload_model.rs` (1,941 lines)
- `src/nvidia/src/gpu/vidmm_model.rs` (1,967 lines)
- `src/common/abi/src/wddm.rs` (2,529 lines)
- `src/common/abi/src/wddm_args.rs` (1,887 lines)

**Rules read before authoring:** `Standards.MD` and `Standards-Large.MD`
(`/home/pepe/Downloads/CodingStandards/`). Existing repository license and
clean-room boundaries are unchanged; no new dependencies, no third-party
material, no `unsafe` additions, no public API/ABI behavior changes.

**Also proposed (plan only, not STEP 2):** §7 subsystem-folder grouping for the
flat `gpu/` (60 modules) and `gpu/display/` (67 modules) surfaces, and domain
renames for phase-named modules (`gate5_*`, `gate6_*`, `g5b_*`,
`first_modeset`) using old-path facades so no caller path breaks.

## 1. Behavior-preserving invariants `[A]`

Every STEP 2 commit is move-only or a mechanical helper extraction where the
seam is an existing stage/comment block:

- Original path stays a thin facade with `mod` declarations and `pub use` /
  `pub(crate) use` / `pub(super) use` re-exports. Every existing caller path
  and exported symbol keeps working, including inherent methods on re-exported
  types (`Type::method` path, receiver, visibility, signature).
- Existing test module paths and test names stay identical. External
  `xxx/tests.rs` companions remain at their current paths; inline `mod tests`
  / `mod chip_specs_tests` blocks move verbatim to a same-named test module
  (or a `#[path]`-preserved module) so full Rust test names do not change.
  No `*_vectors.rs` or test fixture data is hand-edited.
- No logic, signature, ABI, field layout, order of operations, side-effect
  order, status/error code, klog site/tag/count, IRQL comment, `SAFETY`
  comment, or `unsafe` block changes. No new panic/indexing site.
- `#![no_std]`, `#![forbid(unsafe_code)]` in both crates; private cross-module
  helpers use the narrowest `pub(super)` / `pub(in crate::<module>)` needed.
  No circular imports, no facet imports its own facade root, no catch-all
  `util`/`misc` module.
- Baselines may only shrink: `tools/test_coverage_baseline.json`,
  `tools/display_test_coverage_baseline.json`, `tools/irql_baseline.json`,
  `tools/stack_frame_baseline.json`, `tools/unsafe_safety_baseline.json`,
  `tools/panic_sites_baseline.json`, `tools/blocking_baseline.json`,
  `tools/klog_budget_baseline.json`, `tools/pci_bus_touch_baseline.json`,
  `tools/debug_break_baseline.json`, `tools/synthetic_events_baseline.json`,
  `tools/gate_isolation_baseline.json`. New portion files must not create new
  uncovered-module rows (see §5 tooling pre-step), and counts must be
  identical or smaller.
- Generated docs are regenerated only through their generator scripts in ONE
  final regen commit after the moves/decompositions; no hand edits to
  `docs/*_AUDIT.md`, matrices, `PARITY_STATUS`, or generated headers. Never
  push, stash, gc, or prune.
- Heavy builds only via the isolated-target + heavy-lock wrapper:
  `flock ~/.cache/nvdriver-heavy.lock nice -n 19 env CARGO_BUILD_JOBS=4
  NVDRIVER_OFFLINE_PARITY_RUNNER=1 CARGO_TARGET_DIR=<isolated> <cmd>`;
  run both fmt checks, clippy `-D warnings`, workspace tests.

## 2. Inventory at base `28381753` `[A]`

| File | Lines | Public surface at facade | Existing tests at base | Long-function hot spots |
|---|---:|---|---|---|
| `src/nvidia/src/rmapi/mod.rs` | 4,419 | `rmapi::controls` mod, `fill_gr_info_entries` re-export, `rm_class` mod, `adapter_product_name`, `default_probed_vram_bytes`, `GA102_FB_SIZE_MIB_REG`, `ga102_fb_size_bytes`, `RmServer`, `fill_umdriver_private*`, `fill_gpu_mmu_caps`, `fill_page_table_level_desc`, `fill_wddm_ext_caps`, `fill_node_metadata`, `DXGK_DRIVERCAPS_*` consts, `fill_driver_caps_*`, `fill_kmdod_driver_caps`, `fill_query_segment4_header`, `fill_segment_descriptor4`, `GspRpcForwarder`, `GspRingForwarder`, `dispatch_*` (33 `pub` items total) | inline `#[cfg(test)] mod tests` L2392–4419 (~2,027 lines); integration `escape_security`, `fuzz_decoders`, `fuzz_ecc_report`, `fuzz_telemetry_snapshot_codec`, `taskmgr_telemetry_honesty`, `display_wiring_pins::wi5` | `fill_umdriver_private_vram` L1388–1797 (**410**); `handle_kmd_or_common_escape` L792–1101 (310); `dispatch_nvl_escape` L1119–1320 (202); `GspRingForwarder::forward_rpc` 44; `RmServer` impl L176–1368 (1,193 across methods) |
| `src/nvidia/src/rmapi/controls.rs` | 1,434 | `cmd` mod, `P2P_CAPS_UNLOCKED_MASK`, `SYSTEM_FEATURES_UNLOCKED_MASK`, `NVENC_SESSIONS_UNLIMITED`, `fill_gr_info_entries`, `dispatch_rm_control`, `dispatch_rm_control_with_gpu_id` (7 `pub` items total) | inline `#[cfg(test)] mod chip_specs_tests` L1332–1434 (103); integration `fuzz_ecc_report`, `fuzz_telemetry_snapshot_codec`, `taskmgr_telemetry_honesty`, `fuzz_decoders` | `dispatch_rm_control_with_gpu_id` L862–1330 (**469**); `chip_specs` L145–344 (200); `handle_gpu_id_info` 36; `handle_gpu_gid_info` 36; `handle_dev_classlist` 35 |
| `src/nvidia/src/gpu/display/first_modeset_model.rs` | 3,021 | 36 `pub` items: constants, `Stage`, `StepTag`, `TraceAction`, `Trace`, `encode_trace`, `trace_digest`, `FaultPoint`, `AbortReason`, `Outcome`, `ModesetConfig`, `SinkScenario`, `AuxFailure`, `ScriptedSink`, `canonical_panel_edid`, `ModesetReport`, `run_modeset*`, `run_gate4a_training_only`, `encode_rehearsal_method_stream`, `gate_default_denies`, `LadderOutcome`, `GateLadderReport`, `run_gate_ladder*`, `E2eStage`, `E2eOutcome`, `FullLadderReport`, `run_full_ladder_e2e*`, `run_gate5a_only` | existing `first_modeset_model/tests.rs` (52 KB); integration `first_modeset`, `fuzz_first_modeset`, `gate5_cross_model`, `gate5_review`, `gate5a_probe_harness`, `gate6_rehearsal`, `scanout_power_e2e_diff` | `run_inner` L1047–1849 (**803**); `run_e2e_inner` L2349–2995 (**647**); `run_gate_ladder_with_edid` L2021–2179 (159); `panel_replies` 68; `encode_rehearsal_method_stream` 67; `e2e_fail` 46 |
| `src/nvidia/src/gpu/channel_alloc_model.rs` | 2,787 | 85 `pub` items: class/control/size constants, `ChannelAllocError`, `ChannelAllocReply`, `RmStatusKind`, `DecodedRmStatus`, `decode_rm_status`, typed `Nv*Params` + encoders, reply decoders, `GpuArchFamily`, `EngineCapMask`, `TargetEngine`, `AdapterFacts`, `ChannelRequest`, `MemoryObjectSpec`, `BringupOp`, `TeardownOp`, `HandleAssignments`, `PlanConfigSnapshot`, `TeardownPlan`, `ChannelBringupPlan`, `ChannelReplyState` | existing `channel_alloc_model/tests.rs`; integration `fuzz_models`, `first_workload*`, `fuzz_first_modeset` | `ChannelBringupPlan::build` L1955–2271 (**317**); `encode_step_params` L2274–2447 (174); `NvMemoryAllocParams::encode` 102; `build_rollback_for_failed_step` 40; `to_ring_config` 35 |
| `src/nvidia/src/gpu/display/gate5_rm_sequence_model.rs` | 2,475 | 61 `pub` items: display-RM control IDs, `Gate`, `StepClass`, `StepKind`, `TrainType`, `SupervisorMode`, `PlanError`, gate/class/cmd/tier/budget fns, `RmWaitClass`, `StepBudget`, `HungVerdict`, `SequenceOptions`, param structs + encoders, `AssignRouteError`, `assigned_sor_index`, `route_sor_and_protocol`, `encode_aux_write_u8`, `dp_ctrl_*`, `SequenceInputs`, `Step`, `Plan`, `plan_sequence*`, `rollback_plan`, `dp_ctrl_err_clean`, `dp_ctrl_should_retry`, `TrainOutcome`, `TrainNext`, `TrainState`, `advance_train`, `od_packet_size_ok` | inline `#[cfg(test)] mod tests` L1736–2475 (739); integration `fuzz_gate5_rm_sequence`, `fuzz_gate56_models`, `fuzz_display_gaps`, `gate4a_deny_pin`, `gate5_cross_model`, `gate5_executor_rehearsal`, `edid_multiblock_compat` | `plan_sequence_with_options` L1331–1433 (103); `rollback_plan` L1441–1510 (70); `advance_train` L1670–1729 (60); `step_budget` L431–481 (51); production helpers all <= ~103 |
| `src/nvidia/src/gpu/first_workload_model.rs` | 1,941 | 46 `pub` items: scenario constants, `WorkloadStage`, `WorkloadError`, `WorkloadBuffers`, `RollbackReport`, `WorkloadReport`, `WorkloadOutcome`, `TdrReport`, `FirmwarePath`, `SubmitKind`, `submit_kind_for_arch`, `ArchCapability`, `arch_capability`, `gpu_va_bits_for_arch`, `pre_gsp_config_for`, `run_workload`, `first_workload_gsp_arch`, `first_workload_pre_gsp`, `run_tdr_path`, `run_pre_gsp_tdr_path` | existing `first_workload_model/tests.rs`; integration `first_workload`, `first_workload_matrix`, `fuzz_models` | `run_workload_inner` L930–1620 (**691**); `run_pre_gsp_tdr_path` L1783–1937 (155); `run_tdr_path` L1626–1777 (152); `Run::rollback` L637–755 (119); `run_with_path` L814–905 (92) |
| `src/nvidia/src/gpu/vidmm_model.rs` | 1,967 | 30 `pub` items: limits/paging-counter helpers, CE class/method constants, `VidMmError`, `SegmentKind`, `SegmentConfig`, `FragmentationInfo`, `AllocRequest`, `AllocationRecord`, `CeAddrType`, `CePhysTarget`, `CeMethodWrite`, `CopyEngineDmaDesc`, `PagingOpKind`, `PagingOpRequest`, `PagingStep`, `PagingPlan`, `encode_plan`, `VidMmModel` | existing `vidmm_model/tests.rs`; integration `fuzz_models`, `fuzz_coverage_closers`, `fuzz_gate6_rehearsal`, `gate6_rehearsal`, `fuzz_gate6_rehearsal`, `fuzz_gate5_rm_sequence` via model docs | `VidMmModel::translate_paging_op` L1488–1836 (**349**); `PagingPlan::encode_plan` L835–1023 (189); `VidMmModel::allocate` L1321–1461 (141); `emit_pte_mapping` L1839–1957 (119); `free_coalesce` 85; `CopyEngineDmaDesc::to_clc6b5_methods` 69 |
| `src/common/abi/src/wddm.rs` | 2,529 | 41 `pub` items: Dxgk interface-version constants, `is_supported_dxgk_interface_version`, `QueryAdapterInfoType`, `PciResourceBar`, escape/admin wire constants, `esc_id` mod, `Rm*`/`Kmd*`/`Nv*`/`Escape*` Wire codecs, `NVWIN_ESCAPE_MAGIC`, `NativeEscapeOp`, `EscapeHeader`, `UmdClientKind`, `UmdPrivateAllocData`, `QueryGpuMmuCaps`, `Kmd*` telemetry/caps codecs, `CommonProcessAdapterInfo` | inline `#[cfg(test)] mod tests` L1288–1908 (~620); integration `escape_diff`, `fuzz_wire`, `fuzz_decoders`, `taskmgr_telemetry_honesty` | largest codec encoders: `KmdNvmlTelemetry::encode` L2283–2529 (247), `RmAlloc21::encode` L156–340 (197), `KmdCudaUvaRange` encoders ~122; no standalone production fn > 40 |
| `src/common/abi/src/wddm_args.rs` | 1,887 | 62 `pub` items: `DISPLAY_ADAPTER_HW_ID`, pointer/VidPn/child/perf/allocation/paging/context/command `#[repr(C)]` arg mirrors + flag constants; compile-time size/offset facts | inline `#[cfg(test)] mod tests` L1339–1887 (~549) | test `documented_arg_layouts` 400; production structs only, plus 20 `const _` layout assertions |

All existing public items stay at their paths through facade `pub use`s; counts
above are the export baseline each STEP 2 commit must match.

## 3. Portion trees and façade map `[A]`

Every facade below is declaration/re-export only (target < 80 lines), keeps
the original module doc summary and `#![*]` crate attributes unchanged, and
declares `#[cfg(test)] mod tests;` (or `#[cfg(test)] mod chip_specs_tests;`)
so test module paths/names remain identical. Submodule files live under the
directory paired with the existing file (`foo.rs` + `foo/`), which Rust
already resolves for the existing `*/tests.rs` companions.

### 3.1 `src/nvidia/src/rmapi/mod.rs` facade + `rmapi/` portions

```text
rmapi/mod.rs                 facade: mods + pub use/re-exports only
rmapi/bounds.rs              read_u32_le, read_u64_le
rmapi/identity.rs            GA102_FB_SIZE_MIB_REG, adapter_product_name,
                             default_probed_vram_bytes, ga102_fb_size_bytes
rmapi/server.rs              MAX_* limits, GPU_VA_BASE, DEFAULT_VRAM_BYTES,
                             DmaMappingEntry, RmObjectEntry, RmServer,
                             new/init_zeroed, gate/admin/ownership accessors,
                             gpu/pci/vram accessors, Default
rmapi/server_objects.rs      has_client, alloc_root, alloc_object, free_object,
                             dup_object, has_object, handle_share
rmapi/server_controls.rs     handle_control, handle_kmd_adapter_info,
                             handle_config_get, handle_vid_heap_control,
                             handle_i2c_access, handle_map_memory,
                             handle_map_memory_dma, handle_unmap_memory_dma,
                             handle_alloc_context_dma2, handle_bind_context_dma,
                             handle_alloc_memory64, handle_alloc_inline,
                             dispatch_control_params, handle_control_inline
rmapi/server_escape.rs       handle_kmd_or_common_escape, dispatch_nvl_escape
rmapi/server_admin.rs        dispatch_admin_enum_adapters, dispatch_admin_ioctl
rmapi/escape_dispatch.rs     GspRpcForwarder, GspRingForwarder,
                             dispatch_nvl_escape_with_gsp,
                             dispatch_escape_with_gsp, dispatch_escape,
                             dispatch_native_escape
rmapi/umdriver_private.rs    fill_umdriver_private, fill_umdriver_private_vram
                             (mechanical format helpers in separate commit)
rmapi/gpu_mmu.rs             fill_gpu_mmu_caps, fill_page_table_level_desc,
                             fill_wddm_ext_caps, fill_node_metadata
rmapi/driver_caps.rs         DXGK_DRIVERCAPS_* consts, caps layout mirrors,
                             fill_driver_caps_compute_only,
                             fill_driver_caps_baseline, fill_kmdod_driver_caps
rmapi/segments.rs            fill_query_segment4_header,
                             fill_segment_descriptor4
rmapi/tests.rs               verbatim move of inline mod tests
```

**Facade map:** `pub mod controls; pub use controls::fill_gr_info_entries;`
plus `pub mod rm_class;`, `pub use identity::*;`, `pub use server::*;`,
`pub use escape_dispatch::*;`, `pub use umdriver_private::*;`,
`pub use gpu_mmu::*;`, `pub use driver_caps::*;`, `pub use segments::*;`.
`RmServer` field visibility: fields touched by sibling `server_*` portions
become `pub(super)` (not `pub`); helper methods called across portions become
`pub(super)`; tests use facade re-exports/child access so `rmapi::tests::*`
names stay identical. No facade root imports from any portion.

**Dependency direction:** `bounds`/`identity`/`server` <- `server_*` impls;
`escape_dispatch` -> `server_escape`/`server_admin`; caps/segments/umd-private
portions depend only on `bounds`/`identity` and nv-win-abi types.

### 3.2 `src/nvidia/src/rmapi/controls.rs` facade + `rmapi/controls/`

```text
rmapi/controls.rs            facade: pub mod cmd; pub use masks/dispatch/re-export
rmapi/controls/cmd.rs        command-ID constants module (pub mod cmd body)
rmapi/controls/constants.rs  P2P_CAPS_UNLOCKED_MASK, SYSTEM_FEATURES_UNLOCKED_MASK,
                             NVENC_SESSIONS_UNLIMITED
rmapi/controls/chip_specs.rs ChipSpecs, chip_specs, rd32, wr32
rmapi/controls/handlers.rs   handle_sys_*, handle_gpu_*, handle_dev_classlist,
                             handle_fb_info_v2, handle_mc_arch_info,
                             handle_bus_*, fill_gr_info_entries_specs,
                             fill_gr_info_entries, handle_gr_info_v2,
                             handle_fifo_info, handle_thermal_temp,
                             handle_gpu_gid_info, handle_clk_info,
                             handle_pmgr_power, handle_nvlink_caps
rmapi/controls/dispatch.rs   dispatch_rm_control, dispatch_rm_control_with_gpu_id
rmapi/controls/chip_specs_tests.rs  verbatim inline tests (same module name)
```

Facade exports keep `rmapi::controls::cmd::*`, all constants, and both
dispatch functions at their exact paths. Internal `dispatch` imports
`ChipSpecs`/handlers with `pub(super)` visibility only as needed. The inline
test module keeps its existing name `chip_specs_tests` (file
`controls/chip_specs_tests.rs`), so `rmapi::controls::chip_specs_tests::*`
names are unchanged.

### 3.3 `.../gpu/display/first_modeset_model.rs` facade + directory portions

```text
first_modeset_model.rs             facade: mods + pub use only
first_modeset_model/types.rs       panel constants, Stage, StepTag, TraceAction
first_modeset_model/config.rs      FaultPoint, AbortReason, Outcome, ModesetConfig,
                                   SinkScenario, AuxFailure
first_modeset_model/trace.rs       TraceStep, Trace + empty/push/get/contains/count,
                                   encode_trace, push_word, trace_digest, fnv_word
first_modeset_model/sink.rs        ScriptedSink + DPCD fixtures, put_byte,
                                   put_u32_le, canonical_panel_edid
first_modeset_model/report.rs      ModesetReport + impl, step, rollback,
                                   rate_code, lane_code, PanelReplies
first_modeset_model/run_modeset.rs Run state + abort/finish/word_at/u32_of +
                                   run_modeset*, run_gate4a_training_only; owns
                                   run_inner (dedicated portion, see §4)
first_modeset_model/method_stream.rs encode_rehearsal_method_stream,
                                   method_dwords_digest, lane_mask
first_modeset_model/gate_ladder.rs gate_default_denies, LadderOutcome,
                                   GateLadderReport, trace_has_evo,
                                   run_gate_ladder*, count_notify_ops
first_modeset_model/e2e_types.rs   E2eStage, E2eOutcome, FullLadderReport,
                                   prefix_with, E2ePartial, e2e_fail, arch_for_bind
first_modeset_model/e2e_run.rs     run_full_ladder_e2e*, run_gate5a_only,
                                   run_e2e_inner
first_modeset_model/tests.rs       existing tests.rs, untouched
```

**Facade map:** re-export every current `pub` item from the owning portion;
existing `first_modeset_model::tests::*` path stays because the facade keeps
`#[cfg(test)] mod tests;`. No callers change. `report.rs` helpers stay
`pub(super)` as needed by `run_modeset.rs`/`gate_ladder.rs`; no root imports.

### 3.4 `src/nvidia/src/gpu/channel_alloc_model.rs` facade + directory portions

```text
channel_alloc_model.rs             facade: mods + pub use only
channel_alloc_model/constants.rs   class/control/engine/size/plan constants
channel_alloc_model/wire_layouts.rs WireNv* #[repr(C)] witness structs +
                                   const size/offset assertions
channel_alloc_model/status.rs      ChannelAllocError, RmStatusKind,
                                   DecodedRmStatus, decode_rm_status
channel_alloc_model/buffers.rs     BufWriter, BufReader (checked slice helpers)
channel_alloc_model/params_alloc.rs Nv0000/Nv0080/Nv2080/NvVaSpace/NvMemory/
                                   NvChannelGroup/NvMemoryDesc/NvChannelAlloc
                                   structs + encoders
channel_alloc_model/params_controls.rs Nvc6b5/NvGr/Nva06f/Nvc36f/promote-ctx/
                                   zcull/fifo-info request structs + encoders,
                                   encode_fifo_get_channel_mem_info_request,
                                   encode_zero_params
channel_alloc_model/model_types.rs GpuArchFamily..ChannelBringupPlan structs,
                                   HandleAlloc, align_up_u64
channel_alloc_model/bringup_plan.rs ChannelBringupPlan::new/alloc/reset/ops/mem/
                                   push*/build (uses step encoder helpers)
channel_alloc_model/bringup_steps.rs encode_step_params, build_teardown,
                                   build_rollback_for_failed_step, to_ring_config
channel_alloc_model/reply_decoders.rs ControlReplyHeader, reply structs/decoders,
                                   ChannelReplyState
channel_alloc_model/tests.rs       existing tests.rs, untouched
```

Facade re-exports all 85 `pub` items; tests keep `super::*` behavior because
the facade re-exports both public and needed `pub(super)` names into the
`tests` child module scope. `BringupPlan` methods stay inherent methods on
the same type split across two impl blocks in the two owner files (same
signatures/visibility).

### 3.5 `.../gpu/display/gate5_rm_sequence_model.rs` facade + directory portions

```text
gate5_rm_sequence_model.rs           facade: mods + pub use only
gate5_rm_sequence_model/constants.rs display/control IDs, DPCD/DP/OD constants,
                                     MAX_* limits
gate5_rm_sequence_model/gate_policy.rs Gate, StepClass, StepKind, TrainType,
                                     SupervisorMode, PlanError, min_gate,
                                     step_class, step_cmd, can_issue_at*,
                                     GateTier/gate_tier, is_gate5a_rm_step,
                                     is_gate5b_modeset_step, RmWaitClass,
                                     StepBudget/step_budget,
                                     plan_gate5a_worst_case_ms, HungVerdict,
                                     classify_hung_call
gate5_rm_sequence_model/params_route.rs SequenceOptions, put_u32/put_u8/get_u32,
                                     DfpAssignSorParams, AssignRouteError,
                                     assigned_sor_index,
                                     dp_protocol_from_sor_link,
                                     dp_link_b_from_sor_link,
                                     route_sor_and_protocol
gate5_rm_sequence_model/params_control.rs Nvc670AllocParams..DpConfigStreamParams,
                                     encode_aux_write_u8, dp_ctrl_* words
gate5_rm_sequence_model/plan.rs      SequenceInputs, Step, Plan, popcount32,
                                     plan_sequence*, rollback_plan
gate5_rm_sequence_model/training.rs  dp_ctrl_err_clean, dp_ctrl_should_retry,
                                     TrainOutcome, TrainNext, TrainState,
                                     lower_* helpers, advance_train,
                                     od_packet_size_ok
gate5_rm_sequence_model/tests.rs     verbatim move of inline tests
```

Facade re-exports all `pub` items; test module stays
`gate5_rm_sequence_model::tests::*`.

### 3.6 `src/nvidia/src/gpu/first_workload_model.rs` facade + directory portions

```text
first_workload_model.rs              facade: mods + pub use only
first_workload_model/constants.rs    scenario base/VA/upload/fence constants
first_workload_model/types.rs        WorkloadStage, WorkloadError + From impls,
                                     WorkloadBuffers, RollbackReport,
                                     WorkloadReport, WorkloadOutcome, TdrReport,
                                     FirmwarePath, SubmitKind, ArchCapability,
                                     arch_capability, gpu_va_bits_for_arch,
                                     pre_gsp_config_for
first_workload_model/run_state.rs    make_facts, make_channel_req,
                                     sysmem_coherent_k4, check_fault, RunOwned,
                                     Run + Deref/DerefMut, rollback, ring_cfg_chid
first_workload_model/run_entry.rs    run_workload, first_workload_gsp_arch,
                                     first_workload_pre_gsp, run_with_path,
                                     pin_graphics_encoding_arch
first_workload_model/run_pipeline.rs run_workload_inner (dedicated portion)
first_workload_model/tdr.rs          run_tdr_path, run_pre_gsp_tdr_path
first_workload_model/tests.rs        existing tests.rs, untouched
```

### 3.7 `src/nvidia/src/gpu/vidmm_model.rs` facade + directory portions

```text
vidmm_model.rs                 facade: mods + pub use only
vidmm_model/constants.rs       limits, paging-op counter helpers, CE class/method
                               constants
vidmm_model/types.rs           VidMmError, SegmentKind, SegmentConfig,
                               FragmentationInfo, AllocRequest, AllocationRecord,
                               CeAddrType, CePhysTarget, CeMethodWrite,
                               CopyEngineDmaDesc + impls
vidmm_model/allocator.rs       FreeBlock, SegmentAllocator, align_up, first-fit/
                               free-coalesce/fragmentation internals
vidmm_model/paging.rs          PagingOpKind, PagingOpRequest, PagingStep,
                               PagingPlan, encode_plan
vidmm_model/model.rs           VidMmModel struct + empty/init/config/fragmentation/
                               touch/pin/victim selection/allocate/free
vidmm_model/translate.rs       translate_paging_op, emit_pte_mapping, Default
vidmm_model/tests.rs           existing tests.rs, untouched
```

### 3.8 `src/common/abi/src/wddm.rs` facade + `wddm/` portions

```text
wddm.rs                    facade: mods + pub use/esc_id export
wddm/wire_helpers.rs       put_u32, put_bytes
wddm/versions.rs           DXGKDDI_INTERFACE_VERSION_*, DRIVER_INITIALIZATION_DATA_
                           SIZE_WDDM3_3, IOCTL_DXGK_INITIALIZE_*, is_supported_*,
                           QueryAdapterInfoType, PciResourceBar
wddm/escape_envelope.rs    NVL_ESC_*, IOCTL_NV_ADMIN_*, UMDRIVERPRIVATE_* consts,
                           esc_id mod, EscapeCategory, NvlEscapeHeader,
                           NvAdminIoctlHeader, NVWIN_ESCAPE_MAGIC, NativeEscapeOp,
                           EscapeHeader
wddm/escape_admin.rs       RmAlloc21, RmDupObject, RmShare, KmdAdapterInfo,
                           KmdVramMemoryInfo, NvAdminEnumAdapters, RmConfigGet,
                           RmVidHeapControl, RmI2cAccess
wddm/escape_memory.rs      RmMapMemory, RmMapMemoryDma, RmUnmapMemoryDma,
                           RmAllocContextDma2, RmBindContextDma, RmAllocMemory64,
                           RmAllocInlineHeader, RmControlInlineHeader
wddm/query_codecs.rs       UmdClientKind, UmdPrivateAllocData, QueryGpuMmuCaps,
                           KmdDriverVersion, KmdPciLocation, KmdRebarState,
                           KmdFeatureMask, KmdCudaUvaRange
wddm/nvml_codecs.rs        KmdNvencCaps, KmdTccMode, KmdNvmlPowerState,
                           KmdCudaSyncObj, KmdCudaP2pCaps, KmdNvmlTelemetry,
                           KmdNvmlUtilization, CommonProcessAdapterInfo
wddm/tests.rs              verbatim move of inline tests
```

Facade `pub use escape_envelope::esc_id;` preserves
`nv_win_abi::wddm::esc_id::*`; tests keep `nv_win_abi::wddm::tests::*` and all
codec tests unchanged. ABI layouts/traits/signatures/re-exports are identical.

### 3.9 `src/common/abi/src/wddm_args.rs` facade + `wddm_args/` portions

```text
wddm_args.rs                  facade: mods + pub use only
wddm_args/display_args.rs     DISPLAY_ADAPTER_HW_ID, SetPalette,
                              SetPointerPosition/Flags/Shape, QueryVidPnHwCap,
                              QueryCurrentFence, RecommendFunctionalVidPn,
                              CommitVidPn, ChildStatus, AdapterPerfData,
                              DxgkNodePerfData, segment bank/preference structs
wddm_args/allocation_args.rs  DxgkAllocationInfo, CreateAllocation,
                              DestroyAllocation, DescribeAllocation,
                              OpenAllocationInfo, ArgOpenAllocation,
                              CloseAllocation
wddm_args/paging_args.rs      D3dgpuPhysicalAddress, PageTableUpdateAddress,
                              Adl/Flags, BuildPagingBuffer* member structs,
                              ArgBuildPagingBuffer
wddm_args/context_args.rs     ContextInfoCaps/Info, CreateContext, CreateDevice,
                              D3dddiMultisamplingMethod, D3dddiRational,
                              RecommendVidPnTopology, CollectDbgInfo,
                              QueryEngineStatus, GetRootPageTableSize,
                              PreStartInfo, UpdateMonitorLinkInfo,
                              MonitorLinkInfo
wddm_args/command_args.rs     Render, CancelCommandPrefix, SubmitCommand,
                              context/device creation args (symbol mapping only;
                              no symbol path changes)
wddm_args/layout_proofs.rs    all `const _: () = assert!(size_of/offset_of…)`
                              facts, importing only the narrow owner types
wddm_args/tests.rs            verbatim move of inline tests
```

The layout-fact expressions are moved byte-for-byte (no changed size/offset
literal); compile-time proof failures remain build failures. Facade
re-exports all 62 `pub` items; tests keep `nv_win_abi::wddm_args::tests::*`.

## 4. Long-function decomposition (mechanical only) `[A]`

Portion isolation is the primary split; only clear existing stage/branch
boundaries are extracted, in a separate commit per function after moves:

| Function | Base size | Mechanical decomposition | Order/invariant |
|---|---:|---|---|
| `fill_umdriver_private_vram` | 410 | Extract the existing contiguous format branches: `fill_compact_040d`, `fill_r580_c115`, `fill_r620_cdf8`; keep shared identity/VRAM preamble in caller | Same offset writes, size checks, byte order, no reorder; each branch returns `Result<(), NvStatus>`; no control-flow change |
| `ChannelBringupPlan::build` | 317 | Split at existing `push_*` stage blocks into `build_memory_objects`, `build_pushbuffer_steps`, `build_control_steps` only if a pure slice/return boundary preserves the exact push order | Same op ordering/handles/errors; if boundary requires duplicated state, move verbatim as one function instead |
| `VidMmModel::translate_paging_op` | 349 | Split per existing `PagingOpKind` match arm/group into `translate_transfer/fill/discard`, `translate_map_aperture`, `translate_update_page_table`, `translate_flush_tlb`, `translate_virtual` helpers | Same plan steps/order/errors; dispatch helper keeps identical match arms |
| `run_inner` | 803 | First pass moves verbatim into `run_modeset.rs`; optional second pass extracts the explicit `// ---- Stage 1..5` blocks only if passing `&mut Run` preserves every early-abort/trace/rollback line | No semantic change; `Run` trace rows and digests pinned by tests |
| `run_e2e_inner` | 647 | Same policy: move verbatim into `e2e_run.rs`; stage helpers only if purely mechanical with unchanged `Partial`/rollback order | Pinned e2e digests/outcomes must remain byte-identical |
| `dispatch_rm_control_with_gpu_id` | 469 | Keep as one `match` table in `dispatch.rs`; group match arms only if each arm stays byte-identical and arm order remains unchanged | Match arm order overlaps wildcard/range arms; do not reorder |
| `run_workload_inner` | 691 | Move verbatim into `run_pipeline.rs`; extract only existing top-level stage blocks (`stage_segment_plan`, …) if a helper boundary is direct | Same stage order, rollback prefix, error mapping, pinned digests |
| `fill_driver_caps_baseline` / codec `encode` impls | 55–247 | Keep as-is in owning portions; not decomposed (already single-responsibility offset writers) | No change |

If a proposed helper extraction cannot be shown mechanical by an AST/line diff
plus unchanged pinned tests/digests, keep the function intact in its focused
portion and stop the decomposition commit.

## 5. Tooling, source-pin, and generated-doc preconditions `[A]`

These must land **before** production moves (one shared tooling pre-step,
output-identical on unchanged base), otherwise existing gates either lose
coverage or create baseline growth:

1. **Logical-module/source registry (new `tools/split_portions.json` or
   equivalent shared helper):** maps facade path -> portion paths/globs.
   - `tools/audit_test_coverage_matrix.py`: fold declared portions into the
     owning facade row so new portion files do not create new module rows /
     `no_fuzz_diff` gaps (baseline must not grow). On unchanged base the
     report must be byte-identical to base.
   - `tools/audit_model_wiring.py`: aggregate `pub` items across facade +
     portions for `public_surface()` so surface counts/status/coverage stay
     the same as base; discovery must not treat a thin facade as an empty
     model or duplicate a moved `*_model` file. Update `audit_kmd_readiness.py`
     consumer only if its model-info output changes.
   - `tools/audit_cpl_abi.py` and `tools/audit_display_ddis.py`: scan the
     logical `rmapi` source set (`rmapi/mod.rs` + its portions) instead of the
     facade alone; retain explicit `--rmapi` override compatibility for
     synthetic parity tests. Generated docs then carry actual portion file
     labels at final regen.
   - `tools/audit_display_test_coverage.py`: verify per-`pub fn` coverage
     continues across moved display portion files (call-syntax corpus is
     global; empty baseline must remain empty).
   - `tools/generate_parity_dashboard.py` / `run_offline_parity_checks.py`:
     any hardcoded logical source labels updated in the same pre-step; on
     unchanged base output unchanged.
2. **Source-scanning Rust tests to retarget (test names/bodies otherwise
   unchanged):**
   - `src/nvidia/tests/display_wiring_pins/wi5.rs`: `include_str!` of
     `rmapi/mod.rs` (forbidden DSC token check) -> `rmapi/driver_caps.rs` (or
     a helper concatenating all `rmapi/**/*.rs`).
   - `src/nvidia/tests/fuzz_ecc_report.rs`: `include_str!` of
     `rmapi/controls.rs` ECC arm -> `rmapi/controls/dispatch.rs`.
   - `src/nvidia/tests/fuzz_telemetry_snapshot_codec.rs`: telemetry/utilization
     arms in `rmapi/mod.rs` -> `rmapi/server_escape.rs`; controls ECC arm ->
     `rmapi/controls/dispatch.rs`.
   - `src/nvidia/tests/taskmgr_telemetry_honesty.rs`: `CONTROLS` section pin
     (`handle_clk_info`..`handle_pmgr_power`) -> `rmapi/controls/handlers.rs`.
   - `src/nvidia/tests/gate5_cross_model.rs`: `FIRST_MODESET_RS`
     (`run_full_ladder_e2e_with_edid` body contains
     `route_sor_and_protocol`) -> `first_modeset_model/e2e_run.rs` (keep both
     wrapper and body in that same portion, or include both portions).
   - `tests/parity/test_audit_cpl_abi.py` / `test_audit_unlock_parity.py` /
     `test_gen_inf_pci_ids.py`: verify synthetic fixture paths keep working;
     real-repo tests continue scanning the logical sources. No assertion
     weakening or deletion.
3. **Generated-doc ownership:** `docs/DISPLAY_DDI_AUDIT.md`,
   `CPL_ABI_COVERAGE.md`, `MODEL_WIRING_AUDIT.md`, `KMD_WIRING_READINESS.md`,
   `TEST_COVERAGE_MATRIX.md`, `DISPLAY_TEST_COVERAGE_AUDIT.md`,
   `KERNEL_STACK_FRAMES.md`, `IRQL_AUDIT.md`, `KLOG_TAGS.md`, and other
   registered outputs are regenerated by their generators only in the ONE
   final regen commit after all moves/decompositions (and after any composed
   lane changes). Hand docs that cite line numbers/paths are updated only if
   needed, not generated docs.
4. **Test identity/count check:** capture sorted `cargo test --workspace`
   test names (`-- --list`/output) at base and compare after each commit;
   production split commits add/remove zero tests and keep identical names.
   Tooling pre-step may add Python parity tests only if explicitly counted and
   explained; no Rust test renames.

## 6. Conflict map against in-flight lanes (must be composed before STEP 2)

Verified against worktree status at plan authoring time; these are live
clears, so re-check immediately before starting STEP 2.

| Lane / worktree-ref | Current in-flight surfaces | Conflict risk with REFACTOR-3 | Gate |
|---|---|---|---|
| FIX-2/PE frame fix — `wt/fix2-hvci-stack` (`/home/pepe/nvdriver-wt/fix2-hvci-stack`) | uncommitted `kernel-wddm/src/{dxgk.rs,display_state.rs}`, `gpu/display/{edid.rs,mode_list.rs,modeset_matrix_model.rs}`, `gpu/umd_submit_valid.rs(+tests)`, untracked `src/nvidia/tests/size_probe.rs` | No overlap with the 9 STEP 2 scoped files. Conflicts with §7 future grouping/rename moves of `edid.rs`, `mode_list.rs`, `modeset_matrix_model.rs`, `umd_submit_valid.rs`; wait for composition before §7 | Wait for composition confirmation |
| FIX-2/PE frame fix — `wt/driverentry-stack-fix` (`/home/pepe/nvdriver-wt/driverentry-stack-fix`) | uncommitted `kernel-wddm/src/{display_state.rs,dxgk/kmdod/vidpn.rs,vblank_chain.rs}`, `src/nvidia/src/gpu/display/{dcb.rs,mod.rs}` (`#[inline(never)]`/stack-separating helpers), `mode_list.rs`, `modeset_matrix_model.rs`, `src/nvidia/src/rmapi/mod.rs` (**direct**: `#[inline(never)]` on `RmServer::init_zeroed` L203), `src/nvidia/src/wddm_state.rs` | **Direct conflict in `rmapi/mod.rs`**: compose this hunk first, then move the attribute + `init_zeroed` verbatim into `rmapi/server.rs`. Also conflicts with §7 display moves of `dcb.rs`/`mod.rs`/`mode_list.rs`/`modeset_matrix_model.rs` | Compose FIX-2 first |
| ESC-A F4/F9 — `fix/esc-f4-f9-composition` (`/home/pepe/nvdriver-wt/esc-f4f9-composition`, `30be813e`, 2 commits ahead) | `kernel-wddm/src/dxgk.rs`, `src/nvidia/src/gpu/umd_submit_valid.rs`, `src/nvidia/src/wddm_state.rs`, `src/nvidia/tests/escape_security.rs`, docs/tools/baselines (generated regen included) | No overlap with the 9 STEP 2 files. Future §7 grouping moves `umd_submit_valid.rs`; baseline/docs state differs, so final one-pass regen must run after composition; do not merge generated docs by hand | Compose first / coordinate final regen |
| IMPL-2 — `wt/impl2-hwq-2838` (`/home/pepe/nvdriver-wt/impl2-hwq-2838`, commits `b90f9b4f`/`ac8e238d`) | `kernel-wddm/src/dxgk.rs`, `src/nvidia/src/gpu/hw_queue_model.rs`, new `hw_queue_model/ddi_signal.rs(+tests)`, `src/nvidia/src/wddm_state.rs`, new `src/nvidia/tests/fuzz_hw_queue_ddi.rs`, docs/audits | No overlap with the 9 STEP 2 files. Conflicts with §7 future grouping of `hw_queue_model.rs` into channels (and its new subdir must travel with it); compose first | Wait for composition confirmation |
| PS5.1 validation fix — `wt/ps51-validate-fix` (`/home/pepe/nvdriver-wt/ps51-validate-fix`, `6e501f59`) | tools only: `tools/build_sys.ps1`, `tools/validate_all.ps1` | No source/tool overlap with REFACTOR-3; no conflict | None (use composed validation scripts for gates) |
| REFACTOR-1 `dxgk.rs` — `wt/refactor1-dxgk` (`/home/pepe/nvdriver-wt/refactor1-dxgk`, plan commit `a66bd704`) | plan only; STEP 2 owns `kernel-wddm/src/dxgk.rs` + `dxgk/**`; proposed tooling pre-step touches `audit_model_wiring.py`, `audit_display_ddis.py`, `audit_klog_budget.py`, `audit_kmd_readiness.py`, `generate_parity_dashboard.py`, `run_offline_parity_checks.py` | No production-file overlap. **Shared tooling overlap**: both lanes need split-aware scanner pre-steps in `audit_model_wiring.py`, `audit_display_ddis.py`, `audit_kmd_readiness.py`, `run_offline_parity_checks.py`. Serialize pre-step ownership or land one shared pre-step commit before either split; coordinate ONE final generated-doc regen after both lanes land | Coordinate tooling pre-step + final regen |
| REFACTOR-2 `kernel-wddm` non-dxgk — `wt/refactor2-kmd` (`/home/pepe/nvdriver-wt/refactor2-kmd`, untracked `docs/REFACTOR2_KMD_SPLIT_PLAN.md`) | plan only; STEP 2 owns `hw_exec.rs`, `gsp_session/**`, `ampere.rs`, `admin.rs`, `vblank_chain.rs`; shares final generated-doc regen and audit gates | No target-file overlap. Shared generated-doc regen order and `tests/parity` / audit baseline coordination; coordinate one final regen/merge order | Coordinate final regen + baseline shrink checks |
| REFACTOR-4 UMD/tests — `wt/refactor4-umd-tests` (`/home/pepe/nvdriver-wt/refactor4-umd-tests`) | clean at base; future UMD/test split | No overlap with these 9 files; may touch generated docs/test count; coordinate final regen only if active | Re-check status before start |

Also re-check `git status` of all listed worktrees and whether `28381753` has
moved before STEP 2; if a conflicting lane has landed a hunk in one of the 9
files or in shared tooling, rebase/re-extract from the new composed base.

## 7. Proposed subsystem grouping + phase-name renames (PLAN ONLY)

**Not part of STEP 2.** This is a follow-up architecture proposal; it requires
its own B approval and must wait for FIX-2/ESC-A/IMPL-2/REFACTOR-1/2
composition. No file moves below are authorized by this plan.

### 7.1 Scheme: old path stays a facade, narrow owner receives the file

For a move `gpu/<old>.rs` -> `gpu/<group>/<old>.rs`:

- Old `gpu/<old>.rs` becomes a thin facade: `pub use super::<group>::<old>::*;`
  (plus `pub use` of module-level items/types) so every existing
  `nv_win_core::gpu::<old>::…` path and every `include_str!`/source-pin test
  path works until explicitly updated.
- `gpu.rs` keeps its `pub mod <old>;` declaration unchanged; no caller imports
  change. Inherent methods/types stay same symbols via re-export.
- Existing directories (`old/`, `old/tests.rs`, nested subdirs) move with the
  owner and the old facade preserves `#[cfg(test)] mod tests;` via `#[path]`
  if needed so `gpu::<old>::tests::*` test names remain identical.
- Subsystem folders own only related behavior; no `util`/`common`/`misc`
  catch-all. Cross-group imports go through narrow leaf modules, never through
  facade roots (avoid cycles). `gpu.rs`/`display/mod.rs` remain registration
  facades.
- Tooling must be taught the facade -> owner map (same logical-module
  registry as §5) before any move: `audit_model_wiring` must select the real
  owner for `*_model` public surface (not a facade or duplicate stem),
  `audit_test_coverage_matrix` folds facade+owner into one logical row,
  display coverage reports one logical file, and generated docs are regenerated
  once at the end. Source-pin tests are retargeted to owner paths in the same
  commit that moves the text (no pin weakening).
- Phase-named module renames create the new domain-named module as the owner
  and keep the old phase path as a re-export facade; old test module path is
  preserved on the facade (e.g. `#[cfg(test)] mod tests;` with a `#[path]`
  to the existing tests), so no test full path/name changes.

### 7.2 Flat `gpu/` (60 flat `.rs` modules; existing subdirectories travel with owner)

| Proposed folder | Modules moved there (owner) |
|---|---|
| `gpu/arch/` | `chip_arch`, `vbios_rom` |
| `gpu/boot/` | `fsp`, `ga10x_boot`, `ga10x_booter`, `ga10x_bootloader`, `ga10x_falcon_ctl`, `ga10x_fwsec`, `ga10x_gfw`, `ga10x_gsp`, `ga10x_hs_falcon`, `ga10x_r570`, `ga10x_wpr_meta`, `pre_gsp_exec_model` (existing `pre_gsp/` travels with it) |
| `gpu/channels/` | `channel_alloc_model`, `engine_push_model`, `hw_queue_model`, `nop_kick_model`, `submit_model`, `sync_timeline` |
| `gpu/memory/` | `bar_engine_init_model`, `dma_sg_iommu_model`, `gmmu_ga10x`, `gmmu_v1_model`, `gmmu_v3_model`, `vidmm_model`, `vram_vaspace_model` |
| `gpu/gsp/` | `gsp_boot`, `gsp_image`, `gsp_live`, `gsp_pointer_controls`, `gsp_rpc`, `gsp_sequencer`, `gsp_split_turing`, `gsp_transport` |
| `gpu/interrupts/` | `intr_table_probe`, `irq_demux_model` |
| `gpu/bus/` | `nvlink`, `pcie_aspm_aer`, `rebar_model` |
| `gpu/power/` | `fan_cooler`, `power_lifecycle_model`, `rc_watchdog`, `rtd3_pm`, `stop_budget_model`, `thermal_monitor` |
| `gpu/telemetry/` | `ecc_report`, `nvml_policy_model`, `telemetry`, `telemetry_snapshot_codec` |
| `gpu/video/` | `ofa_nvjpg`, `video_engine_model`, `video_falcon`, `video_processor_model` |
| `gpu/display/` | `present_blit_model` (joins the display subsystem) |
| `gpu/scenarios/` | `first_workload_model` -> owner rename `workload_pipeline_model` (§7.4) |
| `gpu/validation/` | `umd_submit_valid` |
| `gpu/diagnostics/` | `vm_evidence` |
| `gpu/features/` | `ada_tensor_unlock` |
| `gpu/oracle/` | `sim_gpu_model` |

Existing `gpu/*/` directories are moved alongside their paired module facade
(`bar_engine_init_model/`, `channel_alloc_model/`, etc.); no orphaned files
are left behind. The `gpu.rs` module declarations keep old paths for every
moved module.

### 7.3 Flat `gpu/display/` (67 flat `.rs` modules + 53 directories/standalone `mod.rs` units)

| Proposed folder | Modules moved there (owner; existing directories travel with owner) |
|---|---|
| `gpu/display/topology/` | `child_model`, `custom_timing_model`, `dcb`, `edid`, `mode_change_model`, `mode_list`, `modeset_matrix_model`, `modeset_transition_executor`, `mst_topology_model`, `vidpn_model` |
| `gpu/display/link/` | `dp_aux`, `dp_aux_train`, `dp_link_model`, `dp_sink_eval`, `dp_stream_params`, `dp_train_sequence`, `hdcp`, `hdmi_audio_model`, `head_readback`, `rm_link_transport`, `sim_dp_sink`, plus renamed `gate5_aux_read` -> `aux_dpcd_read_model` |
| `gpu/display/present/` | `present_model`, `present_queue_model`, `flip_chain_model`, `flip_completion_model`, `hw_flip_queue_model`, `scanout_plan`, `scanout_presenter`, `scanout_backing/`, `scanout_iso_join/`, `scanout_register_model/`, `scanout_teardown_model/`, `vblank_notify_model`, `notifier_bind_model`, `isr_handoff_model`, `proof_readiness`, `tearing_model`, `frame_latency_model`, `frame_stats_model`, `dwm_session_model`, and `gpu/present_blit_model` from §7.2 |
| `gpu/display/evo/` | `evo_bringup`, `evo_channel_model`, `evo_core`, `evo_ctxdma_model`, `evo_gate_model`, `evo_hang_model`, `evo_method_stream`, `evo_notifier`, `evo_publish_ack`, `evo_ring`, `evo_update_sequence`, `evo_window`, `gmmu_root_install` |
| `gpu/display/color/` | `advanced_color_model`, `color_cursor_model`, `dsc_model`, `gamma_csc_model`, `hdr_static_model`, `panel_edp_psr_model`, `scaler_model`, `vrr_gsync`, `vrr_range_model` |
| `gpu/display/mpo/` | `mpo_model` |
| `gpu/display/modeset/` | renamed phase models `first_modeset_model` -> `modeset_rehearsal_model`, `gate5_rm_sequence_model` -> `modeset_rm_sequence_model`, `gate5_rollback_model` -> `modeset_rollback_model`, `gate5_journal` -> `modeset_journal`, `gate5_budget_fit` -> `modeset_rollback_budget_model`, `gate5_inputs` -> `modeset_inputs_model`, `gate6_rehearsal` -> `display_session_rehearsal` |

`gpu/display/mod.rs` keeps `pub mod` declarations for every old path; old
paths remain facade re-export files at `gpu/display/<old>.rs`. `head_readback`
and the four standalone `scanout_*` directory modules (`scanout_backing`,
`scanout_iso_join`, `scanout_register_model`, `scanout_teardown_model`) move
with their owner folders while old paths stay as facades where applicable.

### 7.4 Phase-name -> domain-owner rename table (proposal)

| Old path/module (facade kept) | Proposed domain owner | Owner folder |
|---|---|---|
| `gpu/display/first_modeset_model` | `modeset_rehearsal_model` | `display/modeset/` |
| `gpu/display/gate5_rm_sequence_model` | `modeset_rm_sequence_model` | `display/modeset/` |
| `gpu/display/gate5_rollback_model` | `modeset_rollback_model` | `display/modeset/` |
| `gpu/display/gate5_journal` | `modeset_journal` | `display/modeset/` |
| `gpu/display/gate5_budget_fit` | `modeset_rollback_budget_model` | `display/modeset/` |
| `gpu/display/gate5_inputs` | `modeset_inputs_model` | `display/modeset/` |
| `gpu/display/gate5_aux_read` | `aux_dpcd_read_model` | `display/link/` |
| `gpu/display/gate6_rehearsal` | `display_session_rehearsal` | `display/modeset/` |
| `gpu/first_workload_model` | `workload_pipeline_model` | `gpu/scenarios/` |
| `kernel-wddm/gate5_rm_codecs` (outside this lane) | `display_rm_codecs` | `kernel-wddm/display/` — coordinate REFACTOR-1/2 owner |
| `kernel-wddm/g5b_executor` (outside this lane) | `program_flip_executor` | `kernel-wddm/flip/` — coordinate REFACTOR-1/2 owner |
| `kernel-wddm/g5b_publish` (outside this lane) | `program_flip_publish` | `kernel-wddm/flip/` — coordinate REFACTOR-1/2 owner |

For every rename, the old module file remains as a `pub use` facade (and old
`#[cfg(test)] mod tests;` path preserved), so `gpu::display::gate5_*` /
`gpu::display::first_modeset_model` / `gpu::first_workload_model` and all
existing tests/symbols/imports keep compiling. Test file names are not renamed
in the same move; a later explicit test-owner ticket may rename files only if
test functions/counts stay identical or are reported.

## 8. STEP 2 execution order and per-commit proof (after B accepts + conflicts composed)

1. **Shared tooling pre-step (output-identical):** add logical portion
   registry/helpers for §5 scanners, retarget source-pin tests, verify on
   unchanged base that all scorecard/generated reports are unchanged (except
   allowed tool test additions counted and reported). Coordinate file
   ownership with REFACTOR-1/2 so overlapping scanner scripts have one author
   at a time.
2. **Move-only portion commits, one file at a time, narrowest owner first:**
   `wddm.rs` -> `wddm_args.rs` (ABI crate), then `vidmm_model.rs` ->
   `first_workload_model.rs` -> `channel_alloc_model.rs` ->
   `gate5_rm_sequence_model.rs` -> `first_modeset_model.rs` (core),
   `controls.rs` -> `mod.rs` (rmapi; after FIX-2 `init_zeroed` hunk is
   composed). Each commit moves code verbatim, creates facade re-exports,
   moves/preserves tests, and leaves no behavior change.
3. **Mechanical decomposition commits:** only §4 approved helpers, one
   function per commit, with line-order/status/trace digest proofs; stop if not
   mechanical.
4. **Final regen commit:** ONE generator pass for all affected generated docs
   (`audit_* --markdown`, registry freshness loop, docs index/dashboard as
   required); never hand-edit generated docs; baselines only via tool and only
   shrink/unchanged. Coordinate with other refactor lanes so only one final
   generated-doc refresh is required after all land.

**Per-commit proof (documented in commit message):**
- Export proof: sorted public symbols/paths at base vs commit equal for every
  facade; inherent method/type paths and ABI layout/const-assert facts
  unchanged; `cargo test --workspace -- --list` test-name set equal (counts
  explained; zero Rust test rename/add/remove in production commits).
- Behavior/audit proof: `cargo fmt --all -- --check`, kernel fmt,
  `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test
  --workspace` in isolated heavy-lock target; `tools/check_pure_rust_invariants.py`,
  `tools/audit_panic_sites.py --strict` (new=0),
  `tools/audit_unsafe_safety.py --baseline`, `tools/audit_rust_crate_hygiene.py`,
  `tools/audit_clean_room_sources.py`, `tools/audit_test_coverage_matrix.py
  --baseline` (no new gaps), `tools/audit_display_test_coverage.py --strict`
  (for display moves), targeted parity tests, and relevant generated-doc
  freshness check at final regen.
- Stop condition: any exported symbol/path/ABI/digest/order change, any Rust
  test name change, any new panic/unsafe/IRQL/klog/coverage gap, any baseline
  growth, or any emitted diff not explained by a move/mechanical helper ->
  stop and re-plan; never weaken an audit or test to pass.

## 9. Open items for B `[A]`

1. Accept/reject the §3 portion trees and §7 grouping/rename proposal (STEP 2
   only executes §3 after B acceptance; §7 is explicitly deferred).
2. Confirm shared tooling pre-step ownership/merge order with REFACTOR-1/2
   (`audit_model_wiring.py`, `audit_display_ddis.py`, `audit_kmd_readiness.py`,
   `run_offline_parity_checks.py`), and confirm one final generated-doc regen
   is run after all refactor lanes land.
3. Confirm FIX-2 `wt/driverentry-stack-fix` `rmapi/mod.rs` `#[inline(never)]`
   hunk is composed before `rmapi` split, and re-check worktree status right
   before STEP 2.
4. Orchestrator to add the `AGENTS.md` pointer line for this plan at landing
   (pointer lines are orchestrator-only per `docs/ORCHESTRATION_PLAN.md` §7).
