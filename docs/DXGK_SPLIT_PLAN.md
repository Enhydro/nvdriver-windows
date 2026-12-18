# REFACTOR-1 — `dxgk.rs` split plan (STEP 1, re-baselined)

**Status:** STEP 1 plan accepted by B; re-baselined on the composed base and R3
source-pin registry tip. **No production code moved in this doc commit.** Evidence
tags: `[A]` static inventory / design only; no VM or hardware claims.

**Base:** `wt/refactor3-s2` rebased registry tip `5f7d5ea394b01ebe212017e2d9af2f92206e289e`
(tree `b716220659b6bc1a7b12f9b460b67281396a889b`; official base
`5c49ec5b8b3f47e7f320d38bb1bd602464818dad` / tree
`726b60bcb474ed0cd9f7046d2b1cefcfd4eb79f7` + R3 source-pin registry and
source-pin test migrations). FIX-2 frame fix (`67d85ffe`), ESC-A F4/F9,
IMPL-2, PS5.1 and audit changes are already composed. Line ranges below are
inventory only; STEP 2 cuts on **function boundaries**, never on these ranges.

## 1. Inventory at base `5c49ec5b` / `5f7d5ea3` (`[A]`)

`kernel-wddm/src/dxgk.rs` = **9,133 lines**; `kernel-wddm/src/dxgk/` = **3,973 lines**
(13,106 total). 90 `dxgk_ddi_*` handlers live in `dxgk.rs`; the invariance baseline
is 90 DDI table fields, 90 wired assignments, 88 offset asserts.

| DDI family (narrow owner) | Current span(s) in `dxgk.rs` | Main contents at base |
|---|---|---|
| Shared ABI/context/table | 1–1,631 | imports, `record_if_changed`, `tdr_outcome_status`, `GspLockGuard`, `DxgkInterface`, `DxgkArgCbNotifyInterruptData`, `DxgkArgCbGetHandleData` + resolver, `WddmAdapterContext`, wrappers, all `#[repr(C)]` arg mirrors + layout asserts, `DriverInitializationData` + `init_in_place`, module decls |
| Init / DriverEntry / add-device / unload | 1,633–1,941; 4,099–4,108 | `query_dxgkrnl_init_fn`, `dxgk_initialize_raw`, `dxgk_initialize`, `initialize_miniport_driver`, `dxgk_ddi_add_device`, `dxgk_ddi_unload` |
| Adapter/query-info + child/monitor discovery | 2,673–2,904; 4,110–4,663; 8,391–8,447; 8,559–8,595 | `dispatch_io_request`, child relations/status/device descriptor, `query_adapter_info` (**554 lines**), `QueryVidPnHWCapability`, `GetNodeMetadata` |
| Start/stop/power/lifecycle | 1,943–2,671; 3,856–3,919; 8,449–8,485; 8,527–8,557; 8,707–8,762; 8,897–9,049 | `start_device` (**437**), `stop_device`, `remove_device`, `set_power_state`, `reset_device`, release-post-display, system display enable/write, surprise removal, pre-start exchange, timings-from-VidPn, monitor link info, clock/stable-power, `ampere_boot_or_probe` |
| Escape / private-data validation | 150–352; 7,270–7,730; 9,059–9,133 | handle callback arg/resolver + `dxgk_validate_caller_alloc_handle` region, `warp_mscb_escape`, `dxgk_ddi_escape` (**426**), `escape_security_tests` |
| VidPn / display / pointer / color | 2,906–3,854; 3,631–3,710; 7,975–8,140; 8,310–8,338; 8,775–8,888 | topology/supported/cofunc DDI, source address + MPO3 (**211**), visibility (**182**), commit (**150**), update path, get scanline, control interrupt2/3, palette, pointer position/shape, recommend topology, target gamma/content/colorimetry, display detect, connection change |
| Allocation / paging / memory objects | 4,665–4,720; 4,746–5,276; 5,578–5,680; 6,078–6,190; 6,364–6,565; 6,613–6,842; 7,961–7,977; 8,346–8,389; 8,610–8,682 | device create/destroy, `unwind_create_allocation`, `create_allocation` (**344**), destroy/describe/open/close allocation, process/context/root/aperture/standard-allocation, `build_paging_buffer` (**230**), swizzling/patch, hw-context create/destroy |
| Scheduling / submit / fences / hw queues / engines | 3,926–4,097; 5,286–5,576; 5,690–6,059; 6,192–6,340; 6,844–7,158; 8,215–8,295; 8,496–8,525; 8,684–8,697 | dependent engine group, engine status/reset, render/present/present-to-hw-queue, process/poller, hw-queue create/destroy/submit, signal monitored fence, submit/preempt/virtual submit (**191**), control interrupt v1, cancel command, query current fence, hw-engine reset |
| Interrupts / DPC / callbacks | 3,712–3,854; 5,690–5,779; 7,231–7,266; 7,732–7,786 | control interrupt 2/3, `sync_notify_dma_completed`, `notify_dma_completed_sync`, `dxgk_ddi_interrupt_routine`, `dxgk_ddi_dpc_routine`, v1 control interrupt |
| TDR / recovery / diagnostics | 7,786–7,959; 8,149–8,213 | TDR mirror statics + `publish_tdr_dbg_mirrors`, `reset_from_timeout`, `restart_from_timeout`, `collect_dbg_info`, `reset_engine` helper path |

Existing `kernel-wddm/src/dxgk/` owners (move untouched unless stated): `kmdod.rs` 282,
`kmdod/{optin_state 201, pacing 579, present_gate 460, vidpn 1065, vsync 175}`,
`display_hooks.rs` 188, `notifier_bind.rs` 290, `paging_counters.rs` 37,
`perf_availability.rs` 73, `power_log.rs` 68, `stop_trace.rs` 79, `umd_private.rs` 476.

## 2. Proposed module tree and dependency direction

`kernel-wddm/src/dxgk.rs` becomes a declaration-only facade (module declarations +
`pub`/`pub(crate)` re-exports preserving every existing `crate::dxgk::*` path).

```text
kernel-wddm/src/dxgk.rs                 facade: mods + re-exports only
kernel-wddm/src/dxgk/
  abi.rs          #[repr(C)] arg/context mirrors, layout asserts, DriverInitializationData layout
  context.rs      WddmAdapterContext, wrappers, DxgkInterface, notify data, record_if_changed,
                  GspLockGuard, PendingD3dSub, fw_flip_timing
  init.rs         DriverEntry handshake/init, add_device, unload, ddi_table init_in_place
  adapter_info.rs query_adapter_info (+ per-type qai_* helpers), child/monitor discovery,
                  dispatch_io_request, query_vid_pn_hw_capability, get_node_metadata
  lifecycle.rs    start/stop/remove, reset_device, power state, post-display release,
                  system display, surprise removal, pre-start exchange, clock/stable-power
  escape.rs       dxgk_ddi_escape, warp_mscb_escape, escape_security_tests
  handle.rs       DxgkArgCbGetHandleData, DxgkCbHandleDataResolver, validate_caller_alloc_handle
  vidpn.rs        VidPn topology/source/commit/visibility/scanline, control interrupt2/3
  display.rs      palette, pointer, timings, target gamma/content/colorimetry, detect,
                  connection-change, monitor-link-info (calls existing display_hooks.rs)
  allocation.rs   device/process/context/allocation create-destroy-open-close-describe,
                  standard-allocation data, hw-context wrappers (allocation owners)
  paging.rs       build_paging_buffer, root page table, host aperture, swizzling/patch
  scheduling.rs   render/present/present-to-hw-queue, submit/preempt/virtual submit,
                  hw queues, monitored fence, poller, query current fence, engines, cancel command
  interrupt.rs    ISR, DPC, control interrupt v1, sync/notify DMA helpers, callback wrappers
  tdr.rs          reset/restart from timeout, collect dbg info, debug mirrors, reset_engine path
  (existing)      display_hooks.rs, notifier_bind.rs, paging_counters.rs, perf_availability.rs,
                  power_log.rs, stop_trace.rs, umd_private.rs, kmdod.rs, kmdod/*
```

**Dependency direction (strictly acyclic at file/owner level):**

`abi` ← `context` ← {handler family modules} → existing leaf helpers
(`display_hooks`, `notifier_bind`, `paging_counters`, `perf_availability`, `power_log`,
`stop_trace`, `umd_private`, `kmdod::present_gate` model) and `init`/`ddi_table` →
handler family modules. `context` alone owns shared types; `init.rs` alone imports all
handler fns to fill `DriverInitializationData`. No handler module imports `init.rs` or
the `dxgk.rs` facade root; no `use super::*`; cross-owner helpers are
`pub(in crate::dxgk)` (facade re-exports remain `pub`/`pub(crate)` exactly as today).
`kmdod.rs` imports DDI handlers directly from their owner modules (or a narrow
re-export module) and continues to use `kmdod/*` without cycles; `kmdod/vidpn.rs` and
`kmdod/pacing.rs` import `context::record_if_changed` (facade re-export keeps old
`crate::dxgk::record_if_changed` path available). Existing external callers
(`lib.rs`, `admin.rs`, `vblank_chain.rs`, `gsp_session/ampere.rs`, `flip_program.rs`,
`g5b_executor.rs`, `dxgk/kmdod/pacing.rs`) keep their current paths unchanged.

**Behavior-preserving invariants:** move-only per commit (no logic/status/order/klog
change); identical DDI signatures/table slots/offsets; identical `unsafe` blocks and
`SAFETY` comments; identical IRQL comments; identical klog tags/sites/count; `#![no_std]`,
`#![forbid(unsafe_code)]` outside existing FFI, stack frames ≤1,024 B, zero new panic
sites; no logic inside moved helpers; generated docs only through generators in one final
regen; `*_vectors.rs` untouched; baselines never grow (path re-keying, if any, keeps
entry count ≤ baseline via tool `--write-baseline`, never hand edits). Source-pin
registry: add dxgk portion paths to the `kernel-wddm/src/dxgk.rs` row in the same commit
that creates them; keep each pinned function contiguous inside one portion; run
`python3 tools/source_pin_registry.py --check --json` per commit. `gate5_review.rs`
wiring is R4-owned; coordinate sequencing if a move would break its pins before R4 lands.

## 3. Long-function decomposition (separate mechanical commits after moves)

| Function / region at base | Current | Proposed single-responsibility helpers (same order/status/klog/unsafe) |
|---|---|---|
| `dxgk_ddi_query_adapter_info` 4110–4663 | 554 lines | one dispatcher + per-`QueryAdapterInfoType` helpers (`qai_umdriver_private`, `qai_driver_caps`, `qai_num_power_components`, `qai_query_segment`, `qai_gpu_mmu_caps`, `qai_page_table_level_desc`, `qai_physical_adapter_caps`, `qai_display_driver_caps_ext`, `qai_colorimetry_overrides`, `qai_node_perf_data`, `qai_adapter_perf_data`, `qai_adapter_perfdata_caps`, `qai_gpu_version`, `qai_wddm_device_caps`) with shared output-slice/log guards unchanged |
| `dxgk_ddi_start_device` 1943–2379 | 437 lines | `start_reset_context_state`, `start_query_device_bars`, `start_map_and_probe`, `start_ampere_probe` (calls `ampere_boot_or_probe`), `start_gsp_boot_and_flr_retry`, `start_publish_and_poller`, output dedupe; every early return/`klog`/`DbgPrintEx`/FLR path and order preserved |
| `dxgk_ddi_escape` 7305–7730 | 426 lines | `escape_validate_entry`, `escape_classify_foreign_or_umd`, `escape_handle_gr_get_info`, `escape_handle_admin_or_forward`, `escape_dispatch_locked` (existing `GspLockGuard` bracket and klog unchanged); `warp_mscb_escape` stays separate |
| handle region 150–352 (`DxgkArgCbGetHandleData`, resolver, `dxgk_validate_caller_alloc_handle`) | resolver + wrapper spread | callback args, typed callback invocation, resolver trait impl, thin validate entry; same `DeviceSpecific` only-allocation rule, NULL→`STATUS_INVALID_HANDLE`, `#[allow(dead_code)]` and SAFETY text preserved |
| Second wave (only if small helpers needed) | `create_allocation` 344, `build_paging_buffer` 230, `hw_completion_poller` 223, `set_vid_pn_source_address` 211, `submit_command_virtual` 191, `set_vid_pn_source_visibility` 182 | Split at existing stage boundaries (validation/plan, descriptor fill, loop body) without changing calls, locks, or log sequence; no new public API |

## 4. Conflict map against in-flight lanes

All named blockers are **composed** at official base `5c49ec5b` / registry tip `5f7d5ea3`:

| Lane / worktree-ref | Composed evidence | Remaining rule |
|---|---|---|
| FIX-2/PE hand — `wt/fix2-hvci-stack`, `wt/driverentry-stack-fix` | frame fix `67d85ffe` + stack-frame audit extension merged in official base; `add_device` now uses `init_reference_caps_in_place()` under the pool context | Keep DriverEntry/add_device frames and `init_in_place` attr+SAFETY verbatim; PE-stack gate must not regress |
| ESC-A F4/F9 — `esc-f4f9-composition` | merge `26a094d8` / `166daa3c` in official base; `unwind_create_allocation`, F4/F9 checks present at new lines | Move `unwind_create_allocation`/allocation functions as verbatim function-boundary blocks |
| IMPL-2 — `wt/impl2-hwq-2838` | merge `38286b3b` / `ac8e238d` in official base; `signal_monitored_fence_ddi` body and docs present | Move scheduling/hw-queue handlers verbatim; preserve new IRQL doc/comments |
| PS5.1 fix — `wt/ps51-validate-fix` (`6e501f59`) | merge `d75b362e` in official base; tools only | No source overlap |
| R3 source-pin registry — `wt/refactor3-s2` (`5f7d5ea3` / tree `b7162206`) | official base + registry `c799db14` + docs `01fdaf04` + fix `f3af97bb`; non-gate5 pins migrated | Only edit dxgk rows in `tools/source_pin_registry.tsv` in same commit as portions; run registry `--check` per commit; `gate5_review.rs` wiring is R4's (coordinate/sequence) |

## 5. STEP 2 execution order and per-commit proof

1. **Tooling pre-step (output-identical):** make remaining dxgk scanners
   (`audit_wddm_stubs.py`, `audit_klog_budget.py`, `audit_kmd_readiness.py`,
   `generate_parity_dashboard.py`, `run_offline_parity_checks.py`) read the logical
   source through `source_pin_registry` (or facade + `dxgk/` portions), with stable
   relative labels and byte-identical reports on unchanged base. R3 already wired
   `audit_display_ddis.py`, `audit_cpl_abi.py`, `audit_model_wiring.py`,
   `audit_test_coverage_matrix.py`.
2. **ABI/context extraction:** `abi.rs`, `context.rs`, facade re-exports; no handler moves.
3. **Family moves, one owner per commit (lowest-risk first):**
   `handle`, `init` (careful: DriverEntry/add_device/init_in_place bytes/attrs/SAFETY
   verbatim), `escape`, `tdr`, `interrupt`, `adapter_info`, `lifecycle`, `vidpn`,
   `display`, `allocation`, `paging`, `scheduling` (move-only; preserve each function
   verbatim; re-export facade paths; update dxgk registry row portions in same commit).
4. **Decomposition commits:** one long function per commit (query_adapter_info,
   start_device, escape, handle region, then second wave only if approved) with helper
   bodies mechanically extracted; no call/order/klog/lock/unsafe semantic change; keep
   pinned functions contiguous inside one portion.
5. **No per-lane doc regen:** Helper 1 performs the single final generated-doc regen
   at landing. Never hand-edit generated docs or `*_vectors.rs`. Baselines only via
   tools, never growing.

**Per-commit proof (all in commit message):**
- `python3 tools/check_dxgk_refactor_invariance.py --base 5f7d5ea3 --head HEAD --run-companion-audits`
  PASS (symbols/table/offsets/item visibility/unsafe/klog unchanged; IRQL/stack/panic/
  unsafe/klog companion audits strict PASS).
- `python3 tools/source_pin_registry.py --check --json` PASS.
- Offline gate: `cargo fmt --all -- --check` + kernel-wddm fmt, `cargo clippy --workspace
  --all-targets -- -D warnings`, `cargo test --workspace`, kernel host check both feature
  sets, PE-stack gate no regression (DriverEntry/add_device frames, `init_in_place`
  attr+SAFETY verbatim), panic-strict. Heavy builds use the isolated target + heavy-lock
  wrapper and `TMPDIR=/home/pepe/.cache/tmp-gate`.
- **Stop condition:** any symbol/offset/visibility/unsafe/IRQL/klog count change, any new
  panic site, any baseline growth, any PE-stack regression, or any semantic diff in a
  decomposition commit → revert that commit and re-plan; never weaken a test/audit.
