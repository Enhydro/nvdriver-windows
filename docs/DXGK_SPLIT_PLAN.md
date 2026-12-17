# REFACTOR-1 — `dxgk.rs` split plan (STEP 1, PLAN ONLY)

**Status:** PLAN awaiting B acceptance and composition of FIX-2/PE-hand, ESC-A, and
IMPL-2. **No production code moved yet.** Evidence tags: `[A]` static inventory /
design only; no VM or hardware claims.

**Base:** `integ/kmd-stack` composition tip `28381753d95610c79b7c7a35ebb8548a69571873`
(tree `542251cd49d9acd9e690ef9a1e525e5fa8a0cd59`).

## 1. Inventory at base `28381753` (`[A]`)

`kernel-wddm/src/dxgk.rs` = **9,007 lines**; `kernel-wddm/src/dxgk/` = **3,972 lines**
(12,979 total). 90 `dxgk_ddi_*` handlers live in `dxgk.rs`; `DriverInitializationData`
has 56 wired slots (`0x608` B, version `0x11007`).

| DDI family (narrow owner) | Current span(s) in `dxgk.rs` | Main contents at base |
|---|---|---|
| Shared ABI/context/table | 1–1,628 | imports, `record_if_changed`, `tdr_outcome_status`, `GspLockGuard`, `DxgkInterface`, `DxgkArgCbNotifyInterruptData`, `DxgkArgCbGetHandleData` + resolver, `WddmAdapterContext`, wrappers, all `#[repr(C)]` arg mirrors + layout asserts, `DriverInitializationData` + `init_in_place`, module decls |
| Init / DriverEntry / add-device / unload | 1,630–1,938; 4,096–4,105 | `query_dxgkrnl_init_fn`, `dxgk_initialize_raw`, `dxgk_initialize`, `initialize_miniport_driver`, `dxgk_ddi_add_device`, `dxgk_ddi_unload` |
| Adapter/query-info + child/monitor discovery | 2,670–2,901; 4,107–4,660; 8,271–8,327; 8,439–8,475 | `dxgk_ddi_dispatch_io_request`, child relations/status/device descriptor, `dxgk_ddi_query_adapter_info` (**554 lines**), `QueryVidPnHWCapability`, `GetNodeMetadata` |
| Start/stop/power/lifecycle | 1,940–2,668; 3,853–3,916; 8,329–8,365; 8,407–8,437; 8,587–8,642; 8,777–8,896 | `start_device` (**437**), `stop_device`, `remove_device`, `set_power_state`, `reset_device`, release-post-display, system display enable/write, surprise removal, pre-start exchange, timings-from-VidPn, monitor link info, `ampere_boot_or_probe` |
| Escape / private-data validation | 150–349; 7,150–7,610; 8,939–9,007 | handle callback arg/resolver + `dxgk_validate_caller_alloc_handle` region, `warp_mscb_escape`, `dxgk_ddi_escape` (**426**), `escape_security_tests` |
| VidPn / display / pointer / color | 2,903–3,851; 3,660–3,707; 7,859–8,020; 8,190–8,218; 8,655–8,768 | topology/supported/cofunc DDI, source address + MPO3 (**211**), visibility (**182**), commit (**150**), update path, get scanline, control interrupt2/3, palette, pointer position/shape, recommend topology, target gamma/content/colorimetry, display detect, connection change |
| Allocation / paging / memory objects | 4,662–5,204; 5,094–5,162; 5,464–5,566; 5,964–6,076; 6,227–6,481; 6,493–6,722; 7,841–7,857; 8,226–8,269; 8,479–8,562 | device create/destroy, `create_allocation` (**289**), destroy/describe/open/close allocation, render helper, process/context/root/aperture/standard-allocation, `build_paging_buffer` (**230**), swizzling/patch, hw-context create/destroy |
| Scheduling / submit / fences / hw queues / engines | 3,923–4,094; 5,211–5,462; 5,569–5,962; 6,078–6,220; 6,724–7,146; 8,095–8,175; 8,376–8,405; 8,564–8,577 | dependent engine group, engine status/reset, render/present/present-to-hw-queue, process/poller, hw-queue create/destroy/submit, signal monitored fence, submit/preempt/virtual submit (**191**), control interrupt v1, cancel command, query current fence, hw-engine reset |
| Interrupts / DPC / callbacks | 3,709–3,851; 5,569–5,665; 7,111–7,146; 7,612–7,666 | control interrupt 2/3, `sync_notify_dma_completed`, `notify_dma_completed_sync`, `dxgk_ddi_interrupt_routine`, `dxgk_ddi_dpc_routine`, v1 control interrupt |
| TDR / recovery / diagnostics | 7,670–7,839; 8,029–8,093 | TDR mirror statics + `publish_tdr_dbg_mirrors`, `reset_from_timeout`, `restart_from_timeout`, `collect_dbg_info`, `reset_engine` helper path |

Existing `kernel-wddm/src/dxgk/` owners (move untouched unless stated): `kmdod.rs` 282,
`kmdod/{optin_state 201, pacing 579, present_gate 460, vidpn 1064, vsync 175}`,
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
entry count ≤ baseline via tool `--write-baseline`, never hand edits).

## 3. Long-function decomposition (separate mechanical commits after moves)

| Function / region at base | Current | Proposed single-responsibility helpers (same order/status/klog/unsafe) |
|---|---|---|
| `dxgk_ddi_query_adapter_info` 4107–4660 | 554 lines | one dispatcher + per-`QueryAdapterInfoType` helpers (`qai_umdriver_private`, `qai_driver_caps`, `qai_num_power_components`, `qai_query_segment`, `qai_gpu_mmu_caps`, `qai_page_table_level_desc`, `qai_physical_adapter_caps`, `qai_display_driver_caps_ext`, `qai_colorimetry_overrides`, `qai_node_perf_data`, `qai_adapter_perf_data`, `qai_adapter_perfdata_caps`, `qai_gpu_version`, `qai_wddm_device_caps`) with shared `qai_out_slice`/`qai_log_first_calls` guards unchanged |
| `dxgk_ddi_start_device` 1940–2376 | 437 lines | `start_reset_context_state`, `start_query_device_bars`, `start_map_and_probe`, `start_ampere_probe` (calls `ampere_boot_or_probe`), `start_gsp_boot_and_flr_retry`, `start_publish_and_poller`, output dedupe; every early return/`klog`/`DbgPrintEx`/FLR path and order preserved |
| `dxgk_ddi_escape` 7185–7610 | 426 lines | `escape_validate_entry`, `escape_classify_foreign_or_umd`, `escape_handle_gr_get_info`, `escape_handle_admin_or_forward`, `escape_dispatch_locked` (existing `GspLockGuard` bracket and klog unchanged); `warp_mscb_escape` stays separate |
| handle region 150–349 (`DxgkArgCbGetHandleData`, resolver, `dxgk_validate_caller_alloc_handle`) | resolver + wrapper spread | `handle_data_callback_args(h_object, device_specific)`, `call_get_handle_data(interface, &args)`, `resolve_alloc_handle_data` thin trait impl, `dxgk_validate_caller_alloc_handle` thin entry; same `DeviceSpecific` only-allocation rule, NULL→`STATUS_INVALID_HANDLE`, `#[allow(dead_code)]` and SAFETY text preserved |
| Second wave (only if small helpers needed) | `create_allocation` 289, `build_paging_buffer` 230, `hw_completion_poller` 223, `set_vid_pn_source_address` 211, `submit_command_virtual` 191, `set_vid_pn_source_visibility` 182 | Split at existing stage boundaries (validation/plan, descriptor fill, loop body) without changing calls, locks, or log sequence; no new public API |

## 4. Conflict map against in-flight lanes (must be composed before STEP 2)

| Lane / worktree-ref | In-flight dxgk surface | Conflict risk against proposed tree | Gate |
|---|---|---|---|
| FIX-2/PE hand — `wt/fix2-hvci-stack` (`/home/pepe/nvdriver-wt/fix2-hvci-stack`) | uncommitted `dxgk.rs` hunk `dxgk_ddi_add_device` 1926–1933 (`SubmitValidator::with_reference_caps()` → `init_reference_caps_in_place()`); also `src/nvidia` files | Direct conflict in `init.rs`/`lifecycle.rs` extraction of `add_device`; must land/be composed first | Wait for composition confirmation |
| FIX-2/PE hand — `wt/driverentry-stack-fix` (`/home/pepe/nvdriver-wt/driverentry-stack-fix`, at base) | `display_state.rs`, `dxgk/kmdod/vidpn.rs`, `vblank_chain.rs` (stack-frame braces) | No direct `dxgk.rs` hunk at base; overlaps stack-frame audit/gate and `kmdod/vidpn.rs` only — keep untouched | Verify composed tip |
| ESC-A F4/F9 — `fix/esc-f4-f9-composition` (`/home/pepe/nvdriver-wt/esc-f4f9-composition`, `30be813e`, 2 commits ahead) | `dxgk.rs` imports ~101–104; new `unwind_create_allocation` ~4722–4774; `create_allocation` ~4790–5114; `describe_allocation`/`open_allocation` 5205–5271; `escape_security_tests` tail 9047–9126 | Direct overlap with `allocation.rs` move + `abi.rs`/imports + `escape.rs` test module; compose first | Wait for composition confirmation |
| IMPL-2 — `wt/impl2-hwq-2838` (`/home/pepe/nvdriver-wt/impl2-hwq-2838`) | uncommitted `dxgk.rs` hunk `dxgk_ddi_submit_command_to_hw_queue`/`dxgk_ddi_signal_monitored_fence` 6184–6230 (new doc + `signal_monitored_fence_ddi` body); docs + `wddm_state`/`hw_queue_model` | Direct overlap with `scheduling.rs` extraction of hw-queue/monitored-fence handlers; compose first | Wait for composition confirmation |
| PS5.1 fix — `wt/ps51-validate-fix` (`/home/pepe/nvdriver-wt/ps51-validate-fix`, `6e501f59`) | tools only: `tools/build_sys.ps1`, `tools/validate_all.ps1` | No `dxgk.rs`/`dxgk/` overlap (verified diff); no conflict | None |

## 5. STEP 2 execution order and per-commit proof (after B accepts + lanes composed)

1. **Tooling pre-step (output-identical):** update dxgk scanners (`audit_display_ddis.py`,
   `audit_wddm_stubs.py`, `audit_klog_budget.py`, `audit_kmd_readiness.py`,
   `audit_model_wiring.py`, `generate_parity_dashboard.py`, `run_offline_parity_checks.py`)
   to read `kernel-wddm/src/dxgk.rs` + `kernel-wddm/src/dxgk/**/*.rs` as one logical DDI
   source with stable relative file labels; on unchanged base the generated reports must be
   byte-identical except no path changes.
2. **ABI/context extraction:** `abi.rs`, `context.rs`, facade re-exports; no handler moves.
3. **Family moves, one owner per commit:** `init`, `adapter_info`, `lifecycle`, `escape`,
   `handle`, `vidpn`, `display`, `allocation`, `paging`, `scheduling`, `interrupt`, `tdr`
   (move-only; preserve each function verbatim; re-export facade paths).
4. **Decomposition commits:** one long function per commit (query_adapter_info, start_device,
   escape, handle region, then second-wave only if approved) with helper bodies mechanically
   extracted; no call/order/klog/lock/unsafe semantic change.
5. **Final regen commit:** run generators once for generated docs; never hand-edit
   `docs/*_AUDIT.md`, matrices, or `*_vectors.rs`. Baselines only via tool, never growing.

**Per-commit proof (all in commit message):**
- Export proof: sorted `dxgk_ddi_*` handler set (90 names) and `DriverInitializationData`
  slot assignment/offset-assert set unchanged (`pub`/`pub(crate)` facade symbols equal base);
  `stat`/`wc` diff shows expected moved lines only.
- Unsafe proof: `tools/audit_unsafe_safety.py` raw site totals unchanged and baseline
  `new=0`; `tools/audit_irql_docs.py`, `tools/audit_kernel_stack_frames.py`,
  `tools/audit_klog_budget.py`, `tools/audit_panic_sites.py --strict` all `new=0`.
- Offline gate each commit: `cargo fmt --all -- --check` + kernel-wddm fmt, `cargo clippy
  --workspace --all-targets -- -D warnings`, `cargo test --workspace`,
  `tools/check_kernel_wddm_host.py` both feature sets, panic-strict, relevant parity
  unit tests. Heavy builds use the isolated target + heavy-lock wrapper.
- **Stop condition:** any symbol/offset/unsafe/IRQL/klog count change, any new panic site,
  any baseline growth, or any semantic diff in a decomposition commit → revert that commit
  and re-plan; never weaken an audit/test to pass.
