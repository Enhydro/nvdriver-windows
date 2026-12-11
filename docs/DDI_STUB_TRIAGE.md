# Remaining dxgk DDI Stub Triage [A]

**[A]** Static triage on main `d04c81b`: `docs/WDDM_STUB_INVENTORY.md` classifications (90 handlers: 59 implemented, 18 trivial_noop, 3 not_supported, 10 logging_or_partial) cross-read against `docs/BLOCKING_CALLS_AUDIT.md` findings and the actual handler bodies in `kernel-wddm/src/dxgk.rs`, against Microsoft Learn contracts (`[D]`). No VM/hardware claim. **[A]**

## Ranking method [A]

**[A]** Rank = (reachable on this full-WDDM adapter by dxgkrnl/DWM/scheduler) × (harm when the stub lies: hang, bugcheck, modeset failure, or silent wrong-state) × (a contract-correct return is implementable today from pinned layouts). Handlers already verified implemented in the body read are excluded from the stub ranking: `QueryChildStatus`, `GetNodeMetadata` (real `submit_model` encoder), `SetPowerState` (power-model sequenced; Spark lane, untouched), `PreemptCommand` (notifies DMA preempted). `DxgkDdiControlEtwLogging` has no registered handler at all (table slot `None`), so dxgkrnl cannot call it — nothing to fix. **[A]**

## Implemented this ticket (P-GLM-17) [A]

**[A]** 1. `dxgk_ddi_recommend_vid_pn_topology` — was unconditional SUCCESS with untouched args, claiming a topology augmentation that never happened. Now reads the pinned `DXGKARG_RECOMMENDVIDPNTOPOLOGY` (24 B [D]), logs change-only (`KdRecTop`), returns `STATUS_GRAPHICS_NO_RECOMMENDED_VIDPN_TOPOLOGY` so dxgkrnl uses `hFallbackTopology` exactly as documented [D]. Modeset-critical: highest hang/hard-fail relevance of the stub set. **[A]** **[D]**

**[A]** 2. `dxgk_ddi_cancel_command` — we advertise `CancelCommandAware` in `DXGK_VIDSCHCAPS` (0x1d scheduling caps), so dxgkrnl calls this on TDR cleanup and any error return bugchecks 0x119 [D]. Now reads documented prefix offsets (hContext +0, sizes +16/+20/+24, private size +40 [D]), logs change-only (`KdCancel`), always SUCCESS. Cleanup is honest-null: the submit/paging paths allocate no per-packet driver-private resources (pool allocations are per-allocation/process/context wrappers freed at their destroy DDIs). **[A]** **[D]**

**[A]** 3. `dxgk_ddi_collect_dbg_info` — TDR/bugcheck debug-report path ("should collect debug information" [D]; SUCCESS-with-no-write is only documented for the OS-ignored case). Now reads pinned `DXGKARG_COLLECTDBGINFO` (32 B [D]), writes a bounded ≤32 B diagnostic record (magic/reason/buffer-size/call-count) clamped to `BufferSize`, leaves optional `pExtension` untouched, logs change-only (`KdDbgInf`). **[A]** **[D]**

**[A]** 4. `dxgk_ddi_query_engine_status` — scheduler TDR polling ("should always succeed" [D]). Behavior was already near-correct; now uses the pinned `DXGKARG_QUERYENGINESTATUS` (12 B [D]) with unaligned access and writes only the `Responsive` bit with Reserved=0 [D]. Semantics unchanged: responsive iff the node is in the `submit_model` table. **[A]** **[D]**

**[A]** 5. `dxgk_ddi_get_root_page_table_size` — VidMm paging path, but unreachable today (called only when `PageTableLevelCount==2` [D]; we advertise 4). Fixed anyway: pinned `DXGKARG_GETROOTPAGETABLESIZE` (8 B [D]), size rounded up to a GPU-page multiple (previous `n_pte*8` violated the multiple-of-page-size rule [D]), `NumberOfPte` written back as the actual entry count [D]. **[A]** **[D]**

**[A]** 6–8. Implemented in P-GLM-18 (same honesty rules): `dxgk_ddi_close_allocation` validates the pinned `DXGKARG_CLOSEALLOCATION` (16 B [D]) and logs change-only (`KdCloseAl`); unbind is honest-null because `OpenAllocation` device-specific handles are pure functions of the allocation handle with no driver-side binding state. `dxgk_ddi_exchange_pre_start_info` writes the pinned `DXGK_PRE_START_INFO` (8 B [D]) Output word as 0 — deny-safe: neither boot-display preservation nor UEFI-framebuffer CPU accessibility is claimed. `dxgk_ddi_update_monitor_link_info` writes the pinned `DXGK_MONITORLINKINFO` (12 B [D]) output words as 0 (Capabilities and DitheringSupport; UsageHints preserved) and returns `INVALID_PARAMETER` for a null info pointer [D]. **[A]** **[D]**

## Remaining stubs, ranked for future tickets [A]

**[A]** 6. `dxgk_ddi_close_allocation` (SUCCESS noop) — pairing leak only: `CreateAllocation` pool wrappers are freed at DestroyAllocation, so Close leaks nothing today; revisit if Close-time private data appears. Low hang risk. **[A]**

**[A]** 7. `dxgk_ddi_exchange_pre_start_info` (SUCCESS, args untouched) — output flags never written; dxgkrnl proceeds with zeroed pre-start info. Contract not yet fetched; fetch before touching. Medium-low. **[A]**

**[A]** 8. `dxgk_ddi_dispatch_io_request` (NOT_SUPPORTED) — child-device IO path; believed unreachable for our single-child topology, contract not yet fetched. Medium-low, verify reachability first. **[A]**

**[A]** 9. `dxgk_ddi_system_display_enable` (NOT_SUPPORTED) / `system_display_write` (empty) — boot-display takeover path; firmware display is inherited by this driver, but reachability at StartDevice is UNVERIFIED. Display-lane adjacent; KMD-lead call. **[A]**

**[A]** 10. `dxgk_ddi_update_active_vid_pn_present_path` (SUCCESS + `KdUpdPath` log) — rotation/path updates unprogrammed; status change blocked on the unpinned `STATUS_GRAPHICS_PATH_NOT_IN_TOPOLOGY` numeric (OPEN in SETVIS_LOOP_ANALYSIS.md). Display lane. **[A]**

**[A]** 11. `dxgk_ddi_patch`, `dxgk_ddi_render`, `dxgk_ddi_reset_device` (legacy WDDM 1.x entries) — likely unreachable on a WDDM 2.x+ adapter using SubmitCommandVirtual; verify against advertised caps before spending effort. Low. **[A]**

**[A]** 12. Display-output noops (`set_target_gamma`, `set_target_content_type`, `set_target_analog_copy_protection`, `set_target_adjusted_colorimetry`, `display_detect_control`, `set_stable_power_state`) — SUCCESS without effect; benign-lying (dxgkrnl proceeds, pixels mildly wrong). Display/power lanes; deferred by this ticket's ownership rules. Low hang risk. **[A]**

**[A]** 13. `dxgk_ddi_acquire_swizzling_range` (NOT_SUPPORTED) + `release_swizzling_range` (SUCCESS) — consistent pairing: acquire never succeeds so release is never owed. Low. **[A]**

**[A]** 14. `dxgk_ddi_query_dependent_engine_group` (writes `1<<node` mask, 0 for node ≥ 32) — nodes are small today; pin the contract layout before hardening. Low. **[A]**

**[A]** 15. Cursor/palette (`set_palette`, `set_pointer_shape` pinned-logging; `set_pointer_position` classifying) — display lane, already evidence-logged post P-GLM-10/11. Low hang risk. **[A]**

**[A]** Explicitly not stubs for this ticket: `dxgk_ddi_interrupt_routine` returning 0 is a deliberate DIRQL-race avoidance (comment in body; Spark lane), `dxgk_ddi_present_to_hw_queue` and the vsync/fence paths are Spark/KMD-lead lanes, `dxgk_ddi_query_connection_change` already returns the honest `STATUS_ALREADY_COMPLETE`. **[A]**

## OPEN

- `DXGKARG_CANCELCOMMAND` trailing layout: Learn syntax omits a `Flags` member its `hContext` text references — full size ambiguous; only prefix offsets are read. OPEN.
- `STATUS_GRAPHICS_NO_RECOMMENDED_VIDPN_TOPOLOGY` numeric (0xC01E031A): name/semantics [D] Learn; numeric corroborated by concordant public NTSTATUS mirrors, not read on a fetched Learn page (MS-ERREF fetch truncates before C01E03xx). Noted, not guessed silently.
- Contract not yet fetched: `DxgkDdiDispatchIoRequest` (dispmprt page slug 404 on first try; believed unreachable for our single-child topology). OPEN.
- Live behavior on Windows (`[VM]`/`[H]`) remains UNVERIFIED. UNVERIFIED.
