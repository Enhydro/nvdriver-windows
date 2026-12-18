# REFACTOR-2 — `kernel-wddm` non-`dxgk` split plan (STEP 1, PLAN ONLY)

**Status:** PLAN accepted by B (commit `60c2d6aa`); generic invariance checker
+ RED/GREEN fixtures accepted as prep (`8304e04b`); host-only registry
alignment update. **Official base sent by A:**
`5c49ec5b8b3f47e7f320d38bb1bd602464818dad` / tree
`726b60bcb474ed0cd9f7046d2b1cefcfd4eb79f7` (contains `67d85ffe`, `dd8a3030`,
`6e501f59`, ESC-A `166daa3c`, IMPL-2 `ac8e238d`, hygiene `c5f00943`, and
PS5.1-safe gates). STEP 2 is conditionally pending the REFACTOR-3 source-pin
registry rebase tip; `wt/refactor2-kmd` will then rebase onto it dropping the
local rehearsal cherry-pick `23c8cc22` while keeping the checker `8304e04b` and
this plan. **No production code moved yet.** Evidence tags: `[A]` static
inventory/design only; no VM, GPU, or hardware claims. **Base:** `integ/kmd-stack` composition tip
`28381753d95610c79b7c7a35ebb8548a69571873` (tree
`542251cd49d9acd9e690ef9a1e525e5fa8a0cd59`); **official STEP 2 base**
`5c49ec5b` (tree `726b60bc`). Worktree:
`/home/pepe/nvdriver-wt/refactor2-kmd` (branch `wt/refactor2-kmd`).

**Scope:** `kernel-wddm/src/hw_exec.rs`, `gsp_session.rs`,
`gsp_session/ampere.rs`, `admin.rs`, `vblank_chain.rs`. `dxgk.rs` and
`kernel-wddm/src/dxgk/**` belong to REFACTOR-1 and are **not touched** here.
Generated docs are regenerated only via their generators in ONE final regen
commit; no generated-doc hand edits, no baseline growth, no `*_vectors.rs`
edits, no push, no stash/gc/prune.

## 1. Behavior-preserving invariants `[A]`

Every STEP 2 commit is a move or a mechanical helper extraction only:

- Identical exported symbol set and paths: each original file stays at its path
  as a thin facade that `mod`s the portions and `pub use`/`pub(crate) use`/
  `pub(super) use`s the exact existing symbols. Inherent methods on a
  re-exported type stay inherent methods with identical names, receivers,
  visibility, and signatures (so `Type::method` paths keep working).
- Identical logic, order of operations, side effects, error/status codes,
  allocation/free order, lock ownership, klog tags/sites/count, IRQL comments,
  SAFETY comments and `unsafe` blocks. No new `unsafe`; no new panic site.
- Pure `#![no_std]` Rust; frames <= 1,024 B; no private cross-module calls;
  cross-portion helpers use the narrowest shared visibility (`pub(super)` or
  `pub(in crate::<facade>)`), never widened to crate/`pub` beyond today's
  exported surface. No cycles; no catch-all util module. Structs whose fields
  are already `pub` keep them `pub`; private fields needed across portions use
  `pub(in crate::<facade>)` (e.g. `VblankChainState`, `admin` statics) so they
  remain private outside the facade.
- `tools/audit_unsafe_safety.py --baseline`, `tools/audit_panic_sites.py
  --strict`, `tools/audit_irql_docs.py`, `tools/audit_kernel_stack_frames.py`,
  `tools/audit_klog_budget.py`, `tools/audit_blocking_calls.py`,
  `tools/audit_synthetic_events.py`, `tools/audit_pci_bus_touch.py`,
  `tools/audit_debug_break_sites.py` remain `new=0`/strict-clean; baselines
  shrink only, never hand-edited.

## 2. Inventory at official base `5c49ec5b` `[A]`

Re-baselined against `5c49ec5b`: all five target files and the three
`gsp_session/ampere_s2_*` files are byte-identical to `28381753` (`git diff`
empty for those paths), so the line counts, blob prefixes, `unsafe`, klog, and
public-item counts below are unchanged and verified for `5c49ec5b`.
Line counts, blob prefixes, production `unsafe` keyword counts (comment/string
blanked via `audit_panic_sites.strip_comments_and_strings`), klog call-site
counts, and public/crate-relevant item counts:

| File | Lines | Blob sha256[:16] | `unsafe` (block/fn/impl) | klog sites | Public items |
|---|---:|---|---:|---:|---:|
| `kernel-wddm/src/hw_exec.rs` | 2846 | `28a64fdbf0abd614` | 153 (129/24/0) | 19 `record` | 26 (4 const, 5 struct, 1 fn, 16 methods) |
| `kernel-wddm/src/gsp_session.rs` | 2497 | `06365d86ed78d088` | 81 (74/7/0) | 64 (50 record, 1 record_str, 13 record_u64x2) | 16 (2 struct, 14 methods) + 1 re-export |
| `kernel-wddm/src/gsp_session/ampere.rs` | 3631 | `13bfdd4b22b69749` | 73 (72/1/0) | 170 (140 record, 22 record_u64x2, 8 flush_to_evo_file) | 9 (2 pub enum/struct, 7 pub/pub(crate)/pub(super) methods) |
| `kernel-wddm/src/admin.rs` | 863 | `06e39327800496c4` | 88 (82/6/0) | 6 (4 record, clear, read_into) | 7 (2 const, 5 fn) |
| `kernel-wddm/src/vblank_chain.rs` | 2292 | `d2d28c963cb72d03` | 24 (19/5/0) | 5 `record` | 76 (4 const, 3 struct, 4 pub(crate) type/static, 55 pub/pub(crate) fns) |

Existing `gsp_session/ampere_s2_*` files stay at their current paths and are
**not** split in this lane: `ampere_s2_dispatch.rs` 139 lines (0 unsafe),
`ampere_s2_steps.rs` 423 lines (4 unsafe), `ampere_s2_teardown.rs` 216 lines
(0 unsafe). They import `super::GspRuntimeSession`,
`super::ampere::S2RegisterRequest`, `super::S2SlotState`, and
`super::alloc_s2_arena()`; the facade re-exports keep those paths intact.
**Registry alignment (`[A]`):** `tools/source_pin_registry.tsv` pre-registers
each of them as its own logical source row (facade = itself, empty portions),
so they are **not** portions of the `gsp_session.rs` row; a path may belong to
only one logical entry. Their rows stay unchanged with empty portions.

### 2.1 Long functions at base `[A]`

Mechanical helper extraction candidates (move-only split first; helpers only
where the boundary is a clear existing stage/comment and order/klog/SAFE
comments remain in sequence). **Registry contiguity rule (`[A]`):** a moved
logical unit (including a split long function and all its helpers) stays wholly
inside one portion file; convexity is never split across two portion files.

| Function (line span) | Lines | Mechanical stages / proposed helpers (all in the same portion) |
|---|---:|---|
| `HwExecManager::ensure_channel_live` 1390–1880 | 491 | in `hw_exec/channel_live.rs`: `channel_select_slot`, `channel_alloc_dmas`, `channel_map_ring_pages`, `channel_install_kmd_pd2`, `channel_alloc_tsg`, `channel_alloc_gpfifo`, `channel_alloc_engines`, `channel_schedule` (TSG + channel), `channel_query_work_token`, `channel_read_instance_backing`, `channel_prebind_subchannels`, `channel_wfi_selftest`, `channel_publish_handles`, sibling schedule; returns/steps identical |
| `GspRuntimeSession::execute_fsp_and_gsp_handshake` 1622–1974 | 353 | in `gsp_session/session_boot_fsp.rs`: `fsp_wait_ready_and_can_send`, `fsp_probe_type20_capability`, `fsp_stage_frts_and_scratch`, `fsp_submit_cot_and_wait_reply`, `gsp_wait_release_and_bcr`, `gsp_wait_init_rpc_and_publish_static`; exact timeout/release/phase updates preserved |
| `handle_admin_rm_control_nvos54` 197–530 | 334 | in `admin/nvos54.rs`: `nvos54_parse_and_refuse_clk`, `nvos54_alloc_and_copy_bounce`, `nvos54_marshal_gr_get_info`, `nvos54_marshal_bus_get_info`, `nvos54_forward_control` (ctx/GSP + fallback server arms), `nvos54_writeback_and_free`; allocation/free/copy order and status precedence identical |
| `HwExecManager::submit_async_ex` 2075–2288 | 214 | in `hw_exec/submit_async.rs`: `async_prepare_state`, `async_enqueue_primary_and_wfi`, `async_enqueue_siblings`, `async_wait_semaphores` |
| `HwExecManager::destroy_channel` 2294–2511 | 218 | in `hw_exec/destroy.rs`: `destroy_channel_rm_objects`, `destroy_channel_late_release` (same teardown order) |
| `GspRuntimeSession::stage_libos_and_wpr_meta` 1330–1548 | 219 | in `gsp_session/session_boot_libos.rs`: `libos_alloc_logs_and_rmargs`, `libos_write_r620_args`, `wpr_stage_meta` |
| `GspRuntimeSession::try_start_live` 1035–1271 | 237 | in `gsp_session/session_boot_start.rs`: `boot_load_images`, `boot_stage_fmc_and_args`, `boot_probe_pci_cfg` (linear order unchanged) |
| `GspRuntimeSession::ampere_display_probe` (ampere) 2666–2898 | 233 | in `gsp_session/ampere/display_probe.rs`: `display_probe_gate_policy`, `display_probe_query_static_info`, `display_probe_alloc_objects`, `display_probe_connect_scan`, `display_probe_flush_log` |
| `GspRuntimeSession::ampere_evo_head_readback` (ampere) 2034–2190 | 157 | in `gsp_session/ampere/evo_kick.rs`: `evo_head_readback_dispatch` + existing readback stages only if needed; may remain one function |
| `GspRuntimeSession::recv_msg_620` (gsp_session) 463–613 | 151 | in `gsp_session/session_rpc_recv.rs`: `decode_msg620_element` + `recv_msg_620` loop (same retry/age behavior) |
| `drain_one` / `feed_flip_chain` / `emit_drain_notifies` (vblank) 839–1071 | 72/73/73 | Keep intact; each <= 73 lines, only move |

Additional medium functions (`promote_gr_channel_ctx` 173,
`bind_vaspace_live` 128, `alloc_gr0_siblings` 142, `submit_and_wait` 140,
`ampere_stage_libos` 126, `ampere_pump_ready_r570` 142, `ampere_pump_ready` 115,
`ampere_evo_one_connector` 103, `handle_admin_device_control` 135,
`VblankChainState::init_in_place` 101) move verbatim into their narrow owner;
only split when a portion would exceed ~300 lines and a single-responsibility
seam already exists.

## 3. Portion tree, ownership, and dependency direction `[A]`

### 3.1 `kernel-wddm/src/hw_exec.rs` (facade) + `hw_exec/`

```text
kernel-wddm/src/hw_exec.rs      facade: mod decls + pub use only
kernel-wddm/src/hw_exec/
  layout.rs        VA/ring/sibling layout consts, class IDs, RM CTRL IDs, BAR0 offsets
  types.rs         HwVaSpace, GrGlobalCtx, SiblingChannel, HwChannel, HwExecManager
  mmu.rs           flush_tlb_gb202, fill_invalid_pdes_4k, write_mem_desc, zero_slice,
                   get_or_create_vaspace, patch_wddm_pd2, map_kmd_pages, time waits
  readback.rs      read_phys_u64, walk_va_to_pa, read_d3d_gpfifo
  gr_global.rs     map_gr_va_at, alloc_and_map_gr_va, ensure_gr_global_ctx
  gr_promote.rs    promote_gr_channel_ctx, bind_gr_zcull_ctx
  siblings_alloc.rs promote_gr_sibling_ctx, alloc_gr0_siblings
  siblings_ring.rs schedule_and_init_gr0_siblings, ring_sibling_slice, ring_sibling
  channel_live.rs  ensure_channel_live + all channel_select/alloc/map/PD2/object/engine/
                   schedule/token/prebind/WFI/publish helpers (one contiguous portion)
  vaspace_bind.rs  bind_vaspace_live
  submit.rs        submit_and_wait, submit_async (+ launch helper)
  submit_async.rs  submit_async_ex + its helpers (state/primary/siblings/semaphore wait)
  submit_d3d.rs    submit_d3d_async
  destroy.rs       destroy_channel + ordered helpers
  manager.rs       alloc_uninit, alloc_rm_handle, find_channel, teardown_and_free
```

Dependency direction: `layout` <- `types` <- all `impl HwExecManager` portions;
`mmu`/`readback` <- `gr_global` <- `gr_promote`/`siblings_alloc` <- `siblings_ring`
<- `channel_live`/`submit*`/`destroy`/`manager`. All portions
import `layout`/`types` directly; `mmu` owns shared `now_us`/`sleep_100us` only
if needed by submit/destroy via `pub(in crate::hw_exec)`. No portion imports
the facade root. `HwExecManager` fields are already `pub`; internal helpers are
`pub(in crate::hw_exec)`. The 15 production portion paths are registered in
deterministic order in §3.6 (`channel_live.rs` must not be split into separate
object/init files because those helpers belong to the pinned
`ensure_channel_live` unit).

### 3.2 `kernel-wddm/src/gsp_session.rs` (facade) + `gsp_session/`

```text
kernel-wddm/src/gsp_session.rs   facade: mod decls + re-exports only
kernel-wddm/src/gsp_session/
  session_types.rs      GspRuntimeSession, S2SlotState
  session_wait.rs       sleep_us, now_us, effective_deadline
  session_dma.rs        copy_to_dma, zero_bytes, alloc_s2_arena
  session_lifecycle.rs  alloc_uninit, release_ucodes_dma, release_dma, destroy
  session_stop.rs       stop_live
  session_sequencer.rs  LiveSequencerHost
  session_queue.rs      shm_wr32, msgq_used, enqueue_scratch_cmdq, push_rpc
  session_rpc_recv.rs   Msg620 + recv_msg_620 (+ decode helper)
  session_rpc_send.rs   push_wire_rpc, push_wire_gmcapi, send_live_rpc
  session_forward_control.rs forward_rm_control_obj_live, forward_rm_control_live
  session_forward_alloc.rs   forward_rm_alloc_live, forward_rm_free_live,
                             query_live_temp_deci_c
  session_escape.rs     dispatch_escape
  session_diag.rs       log_hw_state, drain_events_to_klog
  session_boot_start.rs try_start_live (+ load/stage-FMC/PCI-cfg helpers)
  session_boot_ucodes.rs stage_ucodes_radix3
  session_boot_libos.rs stage_libos_and_wpr_meta (+ log/rmargs helpers)
  session_boot_sysinfo.rs queue_boot_sysinfo_and_registry
  session_boot_fsp.rs   execute_fsp_and_gsp_handshake (whole function) + ordered FSP
                        ready/probe/FRTS/COT/reply and GSP release/BCR/CPUCTL/init/static
                        helpers in one contiguous portion
  (existing separate registry rows) ampere.rs, ampere_s2_dispatch.rs,
             ampere_s2_steps.rs, ampere_s2_teardown.rs
```

Facade re-exports preserve `crate::gsp_session::{GspRuntimeSession,
S2SlotState, AmpereBootError}` and existing child-module references
`super::GspRuntimeSession`, `super::S2SlotState`, `super::ampere::S2RegisterRequest`,
and `super::alloc_s2_arena`. Cross-portion helpers use
`pub(in crate::gsp_session)` (or `pub(super)` where only the facade needs them);
`GspRuntimeSession` fields are already `pub` for existing sibling S2 modules.
The 18 production portions listed above are the planned `gsp_session.rs`
registry row third column; `ampere.rs` and the three `ampere_s2_*` files are
separate pre-registered logical rows and are never listed under this row.
`execute_fsp_and_gsp_handshake` and its helpers stay in `session_boot_fsp.rs`
(no split into a separate init file) to honor the registry contiguity rule.

### 3.3 `gsp_session/ampere.rs` (facade) + `gsp_session/ampere/`

```text
gsp_session/ampere.rs        facade: mod decls + pub use only
gsp_session/ampere/
  boot_consts.rs     FN_*/STATIC_INFO/TAG/POLL_LIMIT/MIB/NON_WPR_HEAP constants,
                     AmpereBootError, alloc, alloc_with, fail, ctl_err_code
  gates.rs           evo_gate, Gate5Selector, Gate5Disposition, G5MutationPermit,
                     gate5_selector, gate5_deny_dispatch, hw_gate_decision,
                     evo_mutation_permit, EVO_KICK_RUN, evo_kick_begin/end
  seq_host.rs        AmpSeqHost + MmioAccess + SequencerHost impls
  boot_start.rs      try_start_ampere, ampere_boot_with, ampere_layout
  boot_stage.rs      ampere_stage_gsp_image, ampere_stage_booter, ampere_stage_meta,
                     ampere_bootstrap, ampere_program_flush_page, ampere_queue_gsp_init
  boot_pump.rs       ampere_pump_ready, ampere_log_regs, ampere_log_static_info,
                     ampere_dump_scratch
  boot_readback.rs   fb_peek, ampere_peek_fb, ampere_icd, ampere_log_riscv_trace
  r570_stage.rs      ampere_stage_libos, ampere_stage_libos_r570
  r570_pump.rs       ampere_queue_init_r570, ampere_push_r570, ampere_pump_ready_r570
  rm_r570.rs         ampere_rm_alloc_r570, ampere_rm_free_r570,
                     ampere_rm_alloc_r570_to, ampere_rm_ctrl_r570,
                     ampere_rm_ctrl_r570_raw, scratch_u32, ampere_rpc_r570
  unload.rs          ampere_unload_r570, ampere_wpr_teardown
  evo_alloc.rs       ampere_evo_classes, ampere_evo_root, ampere_evo_register_pb,
                     ampere_evo_core_alloc, ampere_evo_window_alloc
  evo_kick.rs        ampere_evo_kick, ampere_evo_head_readback
  evo_connector.rs   ampere_evo_connector_probe, ampere_evo_one_connector,
                     ampere_evo_dp_caps_readback
  evo_gates.rs       ampere_evo_gates
  evo_log.rs         ampere_log_output, ampere_log_edid
  display_probe.rs   ampere_display_probe (+ ordered stage helpers)
  display_setup.rs   ampere_display_instance_memory_setup, ampere_free_display_client
  s2_types.rs        S2_INST_VRAM_BASE/SIZE, S2RegisterRequest
  s2_register.rs     ampere_s2_register_scanout, ampere_s2_step1_undo,
                     ampere_s2_step2_gmmu_map, ampere_s2_step3_ctxdma_bind,
                     ampere_s2_step4_plan_shell, ampere_s2_step5_register
  s2_step1.rs        ampere_s2_step1_alloc_pin, ampere_s2_scanout_arch,
                     ampere_s2_ensure_planner
```

Dependency direction: `boot_consts`/`s2_types` <- {gates, seq_host, boot_*,
r570_*, evo_* , display_*, s2_register/s2_step1} <- facade. `gsp_session`
portions are imported explicitly; no `use super::*` in new portions. Facade
re-exports `pub use boot_consts::AmpereBootError; pub use s2_types::S2RegisterRequest;`
so `gsp_session.rs` (`pub use ampere::AmpereBootError`) and existing
`ampere_s2_*` sibling imports remain unchanged. Public/pub(crate)/pub(super)
methods keep their visibility on `impl GspRuntimeSession` in their owner
portion; only crate-internal helpers get `pub(in crate::gsp_session)`.
The 21 production portions listed above (excluding `ampere_s2_*`, which are
separate pre-registered logical rows) are the planned `gsp_session/ampere.rs`
registry row third column; `ampere_s2_*` rows stay unchanged and empty.

### 3.4 `kernel-wddm/src/admin.rs` (facade) + `admin/`

```text
kernel-wddm/src/admin.rs      facade: mod decls + pub use only
kernel-wddm/src/admin/
  state.rs        NV_ADMIN_DEVICE_TYPE, FILE_DEVICE_SECURE_OPEN, ADMIN_* statics,
                  ACTIVE_ADAPTER_CTX, ADMIN_LOCK, SAVED_DXGK_MAJOR, UTF-16 names,
                  set_active_adapter_ctx, clear_active_adapter_ctx
  device_lifecycle.rs hook_major_functions, ensure_admin_device_created,
                  destroy_admin_device
  irp.rs          complete_irp, nvwin_major_dispatch
  device_control.rs handle_admin_device_control
  nvos54.rs       handle_admin_rm_control_nvos54 (whole fn) + parse/refuse/bounce/
                  GR_GET_INFO/BUS_GET_INFO/locked-forward/writeback helpers in one
                  contiguous portion
```

Dependency direction: `state` <- `device_lifecycle`/`irp`/`device_control`/
`nvos54`; `irp` -> `device_control` -> `nvos54`. Statics/name arrays/complete_irp/
dispatch helpers use `pub(in crate::admin)`; all seven existing public symbols
re-exported. `handle_admin_rm_control_nvos54` and its extraction helpers stay
in `admin/nvos54.rs` (registry contiguity rule; no separate `nvos54_marshal` or
`nvos54_forward` portions). The 5 production portion paths are the planned
`admin.rs` registry row third column.

### 3.5 `kernel-wddm/src/vblank_chain.rs` (facade) + `vblank_chain/`

```text
kernel-wddm/src/vblank_chain.rs facade: mod decls + pub/pub(crate) use only
kernel-wddm/src/vblank_chain/
  state.rs        constants INTERRUPT_CRTC_VSYNC/VIDPN_TARGET_ID/MAX_DRAIN_NOTIFIES/
                  CRTC_VSYNC_IS_BOUNDARY; VblankNotifyItem, VblankDrain(+empty),
                  FlipBatchScratch, FlipRefusalScratch, VblankChainState fields,
                  EMIT_KLOG_CNT
  init.rs         VblankChainState::init_in_place + init_chain_field/init_flip_field/
                  make_flip_chain/init_flip_identity_fields/init_batch_scratch_field
  time.rs         qpc_now_counts, counts_to_ns, now_ns
  publish.rs      publish, proof_address, flip_refused
  isr.rs          notify_crtc_at_dirql, queue_dpc_at_dirql, isr_claim_and_notify,
                  admit_one, DeferredNotifyCtx, dirql_notify_deferred
  drain.rs        notify_one, drain_to_notify, drain_one
  emit.rs         feed_flip_chain, emit_drain_notifies
  program.rs      FlipSubmitOutcome, PROGRAM_HELD, submit_flip, call_program_seat,
                  program_and_ack_head, consume_refusal_batch, count_batch_retired,
                  discard_handoff, drain_flip_count
  control.rs      control_vblank, note_source_address
  lifecycle.rs    stop_vblank, tdr_reset, restart_after_tdr, current_flip_timing,
                  flush_for_mode_change, confirm_mode_change
  buffers.rs      buffer_slot_valid, registered_buffer_at, decode_present_buffer,
                  decode_present_buffer_handle, register_buffer, unregister_buffer,
                  note_buffer_resident, cancel_flip, supersede_flip
  observe.rs      scanline_at_now, scanline, observe_qcf_flip, completed_present_id,
                  flip_token_fence, note_dma_pending, note_panel_replay
  readiness.rs    head_armed, head_running, completion_ready, registration_ready,
                  note_registration_ready, program_flip_ready, program_held_count,
                  readiness_ready_to_program, flip_head_programmable,
                  flip_buffer_resident, note_program_flip_ready, clear_readiness
  counters.rs     note_arm_failure, arm_failures, note_unwind, unwind_count,
                  note_s2_refusal, s2_refusal_count, note_mode_change_failure,
                  mode_change_failure_count, arm_head, set_head_running
  notifier.rs     note_notifier_snapshot, note_notifier_binding, note_notifier_mapped,
                  notifier_bound, notifier_record_pa, notifier_mapped_va,
                  notifier_binding_current, sample_notifier_snapshot,
                  note_notifier_pending_release, take_notifier_pending_release,
                  notifier_pending_release_va
```

Dependency direction: `state` <- `init`/`time`/`publish`/`isr`/`drain`/`emit`/
`program`/`control`/`lifecycle`/`buffers`/`observe`/`readiness`/`counters`/
`notifier`; leaf modules may call `publish`/readiness helpers via
`pub(in crate::vblank_chain)`. `VblankChainState`'s currently private fields
become `pub(in crate::vblank_chain)`; its public struct remains opaque outside
the facade. No portion imports the facade root; cross-portion functions keep
`pub(crate)` where dxgk/notifier_bind/flip_program already call them through
the facade re-export. The 15 production portion paths are the planned
`vblank_chain.rs` registry row third column; `init.rs` must carry the composed
`#[inline(never)]` attribute and its immediately following `// SAFETY:`
comment from `67d85ffe` verbatim with `init_in_place` (no duplicate attribute).

### 3.6 Registry alignment (`tools/source_pin_registry.tsv`, c799db14 / composed 23c8cc22) `[A]`

The accepted registry pre-registers all eight REFACTOR-2 rows with **empty
third column** (no portion paths exist yet, and `--check` fails closed on
missing declared paths). Per its split procedure, the STEP 2 commit that
creates a split's portion files must add those portion paths to that row's
third column in the deterministic order below and run
`python3 tools/source_pin_registry.py --check --json`; needles, assertions,
and test names are never changed. No planned path below collides with another
row's facade/portion; `gsp_session/ampere.rs` and the three `ampere_s2_*` files
remain independent pre-registered rows (never portions of `gsp_session.rs`).

| Pre-registered logical/facade row | Current portions | Planned STEP 2 portions (comma-separated, in order) |
|---|---|---|
| `kernel-wddm/src/admin.rs` | empty | `kernel-wddm/src/admin/{state,device_lifecycle,irp,device_control,nvos54}.rs` (5) |
| `kernel-wddm/src/vblank_chain.rs` | empty | `kernel-wddm/src/vblank_chain/{state,init,time,publish,isr,drain,emit,program,control,lifecycle,buffers,observe,readiness,counters,notifier}.rs` (15) |
| `kernel-wddm/src/hw_exec.rs` | empty | `kernel-wddm/src/hw_exec/{layout,types,mmu,readback,gr_global,gr_promote,siblings_alloc,siblings_ring,channel_live,vaspace_bind,submit,submit_async,submit_d3d,destroy,manager}.rs` (15) |
| `kernel-wddm/src/gsp_session.rs` | empty | `kernel-wddm/src/gsp_session/{session_types,session_wait,session_dma,session_lifecycle,session_stop,session_sequencer,session_queue,session_rpc_recv,session_rpc_send,session_forward_control,session_forward_alloc,session_escape,session_diag,session_boot_start,session_boot_ucodes,session_boot_libos,session_boot_sysinfo,session_boot_fsp}.rs` (18) |
| `kernel-wddm/src/gsp_session/ampere.rs` | empty | `kernel-wddm/src/gsp_session/ampere/{boot_consts,gates,seq_host,boot_start,boot_stage,boot_pump,boot_readback,r570_stage,r570_pump,rm_r570,unload,evo_alloc,evo_kick,evo_connector,evo_gates,evo_log,display_probe,display_setup,s2_types,s2_register,s2_step1}.rs` (21) |
| `kernel-wddm/src/gsp_session/ampere_s2_dispatch.rs` | empty | none — row stays unchanged |
| `kernel-wddm/src/gsp_session/ampere_s2_steps.rs` | empty | none — row stays unchanged |
| `kernel-wddm/src/gsp_session/ampere_s2_teardown.rs` | empty | none — row stays unchanged |

Source-pin pins that target these five logical sources (e.g. `flip_adversarial`
and `gate5_cross_model` for `vblank_chain`/`ampere`, `display_wiring_pins`
for `gsp_session`/`ampere`, `tests/parity/test_gate1_flush_census.py` and
`test_optin_persistence_pins.py` for `ampere`) resolve through the facade +
portions once the registry is composed; `gate5_review.rs` pins are wired by
REFACTOR-4 (no separate scheme) and must stay green. `tools/check_refactor2_kmd_invariance.py`
remains prep-only and does not replace the per-commit IRQL/stack/panic audits.

## 4. Facade / re-export map (symbol -> owner -> export) `[A]`

| Facade path | Symbols re-exported from portions | Visibility / exact existing path preserved |
|---|---|---|
| `crate::hw_exec` | `MAX_HW_VASPACES`, `MAX_HW_CHANNELS`, `KMD_VA_BASE`, `KMD_GR_VA_BASE` (layout); `HwVaSpace`, `GrGlobalCtx`, `SiblingChannel`, `HwChannel`, `HwExecManager` (types); `flush_tlb_gb202` (mmu) | `pub use` each; all 16+ methods of `HwExecManager` remain inherent on the re-exported type (same names/signatures/visibility, including `alloc_uninit`, `get_or_create_vaspace`, `patch_wddm_pd2`, `bind_gr_zcull_ctx`, `bind_vaspace_live`, `ensure_channel_live`, `find_channel`, `submit_and_wait`, `submit_async`, `submit_async_ex`, `destroy_channel`, `read_phys_u64`, `walk_va_to_pa`, `read_d3d_gpfifo`, `submit_d3d_async`, `teardown_and_free`) |
| `crate::gsp_session` | `GspRuntimeSession`, `S2SlotState` (session_types); `AmpereBootError` (ampere -> boot_consts) | `pub use` all three; `pub(crate) use session_dma::alloc_s2_arena;` for existing `super::alloc_s2_arena()`; 14 public methods of `GspRuntimeSession` remain inherent (`alloc_uninit`, `msgq_used`, `stop_live`, `release_dma`, `destroy`, `try_start_live`, `send_live_rpc`, `forward_rm_control_obj_live`, `forward_rm_control_live`, `forward_rm_alloc_live`, `forward_rm_free_live`, `query_live_temp_deci_c`, `drain_events_to_klog`, `dispatch_escape`) |
| `crate::gsp_session::ampere` (private mod; sibling path) | `AmpereBootError` (boot_consts), `S2RegisterRequest` (s2_types) | `pub use` both so existing `gsp_session.rs` and `ampere_s2_dispatch.rs` imports work; `pub unsafe fn try_start_ampere`, `pub(super)` `ampere_rm_alloc_r570`/`ampere_rm_free_r570`/`ampere_rm_ctrl_r570`/`ampere_s2_register_scanout`, `pub(crate)` `ampere_unload_r570`/`ampere_s2_scanout_arch` stay inherent methods with exact visibility |
| `crate::admin` | `NV_ADMIN_DEVICE_TYPE`, `FILE_DEVICE_SECURE_OPEN`, `set_active_adapter_ctx`, `clear_active_adapter_ctx` (state); `hook_major_functions`, `ensure_admin_device_created`, `destroy_admin_device` (device_lifecycle) | `pub use` all seven; `dxgk.rs` imports at lines 7–10 and `NV_ADMIN_DEVICE_TYPE` use at 8973 unchanged; internal `pub(in crate::admin)` helpers not re-exported |
| `crate::vblank_chain` | All 76 public/pub(crate) items listed in inventory: constants (`INTERRUPT_CRTC_VSYNC`, `VIDPN_TARGET_ID`, `MAX_DRAIN_NOTIFIES`, `CRTC_VSYNC_IS_BOUNDARY`); types (`VblankNotifyItem`, `VblankDrain`, `FlipSubmitOutcome`, `VblankChainState`, `FlipBatchScratch`, `FlipRefusalScratch`); `VblankDrain::empty`/inherent `VblankChainState::init_in_place`; every `pub`/`pub(crate)` function from `publish` through `confirm_mode_change` (including the 14 `pub(crate)` readiness/notifier/release functions used by `dxgk::notifier_bind` and `flip_program`) | `pub use`/`pub(crate) use` from exact owner portion; `VblankChainState`'s `pub(crate)` `pacing` field remains `pub(crate)`; external callers `dxgk.rs`, `dxgk/notifier_bind.rs`, `flip_program.rs`, `gsp_session/ampere.rs` keep paths |

**Proof per STEP 2 commit:** symbol snapshot (sorted facade `pub`/`pub(crate)`
item names + inherent method signatures + struct field visibility outside the
facade) equals base; per-file+total `unsafe` block/fn/impl counts equal base
(419 cleaned `unsafe` keyword counts: 153/81/73/88/24; exact tool site totals equal); klog call
counts equal base (19/64/170/6/5); no source diff outside the moved portion
sets; `git diff --color-moved` review shows moves only (or helper extraction
with identical statement order).

## 5. Conflict map against in-flight lanes `[A]`

All lanes must be composed and accepted before STEP 2; lane worktrees are
read-only to this lane. `[A]`

| Lane / worktree state | In-flight files overlapping or neighboring our scope | Conflict risk / gate |
|---|---|---|
| FIX-2/PE DriverEntry frame fix — `wt/fix2-hvci-stack` (`/home/pepe/nvdriver-wt/fix2-hvci-stack`, HEAD base + uncommitted) | Dirty `kernel-wddm/src/dxgk.rs` hunk at 1926–1934 (`SubmitValidator::init_reference_caps_in_place`), `display_state.rs`, and `src/nvidia` files | **No textual hunk in our 5 files.** `dxgk.rs` is REFACTOR-1; our facades preserve all `crate::admin`/`crate::gsp_session`/`crate::hw_exec`/`crate::vblank_chain` paths dxgk imports. Gate: compose/confirm before STEP 2; do not touch dxgk |
| FIX-2/PE DriverEntry frame fix — `wt/driverentry-stack-fix` (`/home/pepe/nvdriver-wt/driverentry-stack-fix`, composed tip `67d85ffe`) | Accepted `kernel-wddm/src/vblank_chain.rs` state around `init_in_place` (277): single `#[inline(never)]` immediately followed by `// SAFETY: caller guarantees ...` then `pub unsafe fn init_in_place` (the duplicate `// PE stack gate` attribute from `d5f7202f` was removed by `67d85ffe`); plus `display_state.rs`, `dxgk/kmdod/vidpn.rs`, `src/nvidia` files | **DIRECT boundary in `vblank_chain.rs` `init_in_place`** (planned `vblank_chain/init.rs` move). Compose `67d85ffe` first into the base/our branch, then move `init_in_place` with the single `#[inline(never)]` + adjacent `// SAFETY:` comment verbatim; verify stack-frame gate still reports `init_in_place` outlined |
| ESC-A F4/F9 — `fix/esc-f4-f9-composition` (`/home/pepe/nvdriver-wt/esc-f4f9-composition`, HEAD `166daa3c`) | Committed `kernel-wddm/src/dxgk.rs` only among kernel files (plus `src/nvidia`, docs, tools) | **No target-file overlap.** Semantic boundary: `admin.rs` and `dxgk.rs` imports (including `GspLockGuard` usage in `nvos54_forward`) unchanged; compose/confirm before STEP 2 |
| IMPL-2 HWQ — `wt/impl2-hwq-2838` (`/home/pepe/nvdriver-wt/impl2-hwq-2838`, HEAD `ac8e238d`) | Committed `kernel-wddm/src/dxgk.rs` only among kernel files (plus core `hw_queue_model`, docs, tools) | **No target-file overlap.** `dxgk.rs` call sites/imports preserved by facades; compose/confirm before STEP 2 |
| PS5.1 validation — `wt/ps51-validate-fix` (`/home/pepe/nvdriver-wt/ps51-validate-fix`, `6e501f59`) | `tools/build_sys.ps1`, `tools/validate_all.ps1` only | **No source overlap.** Do not edit; use composed validation scripts for gates |
| REFACTOR-1 `dxgk.rs` — `wt/refactor1-dxgk` (`/home/pepe/nvdriver-wt/refactor1-dxgk`, plan commit `a66bd704`) | `docs/DXGK_SPLIT_PLAN.md` plan only; owns `dxgk.rs` and `dxgk/**` | **No target-file overlap** by exclusion. Shared boundary: dxgk keeps calling our facade paths; coordinate the single final generated-doc regen and line-reference audits after both lanes land; no simultaneous `lib.rs` edits needed (module names unchanged) |
| REFACTOR-3 source-pin registry — `wt/refactor3-core` (registry `c799db14`; accepted docs tip `01fdaf04`; rebasing onto official base `5c49ec5b`, tip pending A) | `tools/source_pin_registry.{py,tsv}`, `docs/SOURCE_PIN_REGISTRY.md`, `docs/REFACTOR3_CORE_SPLIT_PLAN.md`, `src/nvidia/tests/support/source_pins.rs`, test pin migrations (except `gate5_review.rs`, R4-owned) | **No target-file overlap.** Await R3 rebase tip, then rebase this branch onto it (drop local cherry-pick `23c8cc22`, keep `8304e04b` + plan); each split commit updates only its own row third column and runs `python3 tools/source_pin_registry.py --check --json`; never edit pin needles/test names; `gate5_review.rs` wiring stays R4-owned |

If any lane's dirty diff grows into our five files before STEP 2, pause and
re-plan the affected portion; never resolve a conflict by blind ours/theirs.

## 6. STEP 2 execution order and gates (after B accepts + lanes composed) `[A]`

1. **Rebase onto the official composed base** `5c49ec5b` plus the REFACTOR-3
   source-pin registry rebase tip (pending A; drop local rehearsal cherry-pick
   `23c8cc22`, keep `8304e04b` + plan); recheck this conflict map. Official
   base already includes `67d85ffe` (`init_in_place` single `#[inline(never)]`
   + adjacent `// SAFETY:` comment), ESC-A, IMPL-2, hygiene, and PS5.1 gates.
2. **Facade skeletons + pure moves, one owner per commit** in this order:
   `admin` -> `vblank_chain` -> `hw_exec` -> `gsp_session` -> `gsp_session/ampere`
   (smallest dependency-first, preserving original files as facades; move
   structs/consts first, then leaf owners, then method owners). Each split
   commit adds its own portion paths to the facade's `tools/source_pin_registry.tsv`
   row (order per §3.6) and runs `python3 tools/source_pin_registry.py --check --json`
   with unchanged pins/tests.
3. **Mechanical helper extractions, one long function per commit** (only after
   its move commit is green): `ensure_channel_live`,
   `execute_fsp_and_gsp_handshake`, `handle_admin_rm_control_nvos54`, then the
   other >200-line functions in §2.1 if B approves. Each extraction preserves
   operation order, returns, klog/SAFE/IRQL comments and unsafe blocks.
4. **No per-lane generated-doc regen** (Helper 1 does ONE regen at landing).
   If acceptance instead requires the final single generator regen commit,
   run each registered generator (`audit_kernel_stack_frames.py`,
   `audit_irql_docs.py`, `audit_unsafe_safety.py`, `audit_klog_budget.py`,
   `audit_blocking_calls.py`, `audit_synthetic_events.py`,
   `audit_pci_bus_touch.py`, `audit_debug_break_sites.py`, `audit_klog_tags.py`,
   `audit_display_ddis.py`, `audit_wddm_stubs.py`, `audit_kmd_readiness.py`,
   `audit_model_wiring.py`, `audit_test_coverage_matrix.py`,
   `audit_display_test_coverage.py`) with `--markdown docs/<doc>.md`; append a
   generator-output entry to hand-written `docs/GENERATED_DOCS_REFRESH.md`; never
   hand-edit a generated doc. Baselines may only shrink via the tool's
   `--write-baseline` path, never grow.

**Per-commit offline gates (heavy commands under `flock
~/.cache/nvdriver-heavy.lock nice -n 19 env CARGO_BUILD_JOBS=4
NVDRIVER_OFFLINE_PARITY_RUNNER=1 CARGO_TARGET_DIR=<isolated> ...`):**
both fmt checks (`cargo fmt --all -- --check`, `cargo fmt --manifest-path
kernel-wddm/Cargo.toml --all -- --check`), workspace clippy `-D warnings`,
workspace tests, `tools/check_kernel_wddm_host.py` both feature sets,
`audit_panic_sites.py --strict`, `audit_unsafe_safety.py --baseline`, IRQL/
stack/klog/blocking/synthetic/PCI/debug audits, `source_pin_registry.py --check
--json`, affected source-pin tests, and exported-symbol/unsafe/
klog-count diffs equal base. Stop condition: any symbol/signature/visibility
change outside the facade, any unsafe/IRQL/klog/stack change, any new panic
site, any baseline growth, or any semantic diff -> revert that commit and
re-plan; never weaken an audit/test to pass.
