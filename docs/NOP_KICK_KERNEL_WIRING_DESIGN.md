# Gate-2 → Gate-3 KMD Wiring Design (NOP Kick + Scanout Backing)

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document derives the kernel-mode wiring for the offline gate-2 (allocation) → gate-3 (NOP kick) handoff from the pure models — [`nop_kick_model.rs`](../src/nvidia/src/gpu/nop_kick_model.rs), [`scanout_backing/`](../src/nvidia/src/gpu/display/scanout_backing/mod.rs), [`scanout_iso_join/`](../src/nvidia/src/gpu/display/scanout_iso_join/mod.rs) — and the existing kernel gate-2/3 paths in `kernel-wddm/src/dxgk.rs` (plus `kmdod/present_gate.rs`, `dma.rs`, `sync.rs`, `klog.rs`). Every kernel claim cites `file:line`; every model claim cites its module. **[A]**

## 1. What the pure models already prove (`[V]`)

- `check_gate2_exit` accepts only a `ChannelBringupPlan` with all five kick roles (GPFIFO ring, USERD, pushbuffer, semaphore, error-notifier) present, 4 KiB-aligned, with a power-of-two ring and a ≥16-dword pushbuffer; VA substitution between gates is rejected (`nop_kick_model.rs`, `nop_kick_model/tests.rs:gate2_exit_*`). **[V]**
- `build_nop_kick_plan` orders runlist-submit + dense-fence NOP submit/retire pairs; `kick_rollback` undoes the exact RM prefix (or the full plan plus 3 VA unmaps for kick-phase faults); the sim oracle proves two NOP kicks retire strictly in fence order and the final teardown drains all RM handles (`nop_kick_model/tests.rs:nop_kicks_retire_in_fence_order_on_sim`, `handoff_rollback_covers_alloc_and_kick_faults`; fuzz: `fuzz_nop_kick_handoff_random_plans`). **[V]**
- `back_scanout_surface` allocates pinned, non-evictable VRAM (no sysmem fallback), maps it with the video aperture, and marks the session resident; `bind_iso_scanout` joins it with the G5-5 `ScanoutAlloc` placement record and the G5-1 `IsoCtxDma` whole-VRAM descriptor (VRAM target + RDWR, containment, 1024-byte offset, dual residency), returning the exact `SET_OFFSET`/`SET_PLANAR_STORAGE` payloads; the combined SimGpuPlatform oracle runs VidMm alloc → v2 GMMU map + walk on `SimGpuDevice` → ISO values → `ScanoutSession` address/visibility → release ordering (`iso_join_binds_pinned_scanout_through_sim_platform`), plus a reject matrix, `fuzz_scanout_iso_join_random_bindings`, and a GA104 display-adjacent CE workload (`scanout_ce_fill_completes_before_session_latch`: pinned scanout → ChannelBringup → CE fill + fence retire with pixels verified → ISO bind → latch). Aperture lesson proven by the oracle: sysmem-backed ring/pushbuffer/semaphore GMMU entries must use the coherent sysmem aperture (a Video-aperture PTE over sysmem PAs faults `PhysicalOutOfBounds`), VRAM scanout the video aperture — the D1 `PHYS_PCI_COHERENT`=3 rule in miniature. **[V]**

## 2. Current kernel gate-2 paths (`[A]`, `kernel-wddm/src/dxgk.rs`)

- `dxgk_ddi_create_allocation` (`dxgk.rs:4009`): validates `DxgkArgCreateAllocation`, inspects UMD-private envelopes (`umd_private::inspect_alloc_private`, fail-closed `INVALID_PARAMETER`), sizes standard/NVDX allocations, logs `DdiCrAlloc`. Creates the `hAllocation` wrapper (`dxgk.rs:313`). No GSP-RM alloc RPC is issued here today — the handle is a software record. **[A]**
- `dxgk_ddi_build_paging_buffer` (`dxgk.rs:5578`): decodes `arg.operation` (klog `KdPageOp` + `PAGING_OPS[op&15]`, `dxgk.rs:5590-5606`) and for op 11 (`UPDATE_PAGE_TABLE`) writes native Blackwell Ver3 PDEs/dual-PDE0s/PTEs from `DXGK_PTE` entries (`dxgk.rs:5608-~5800`, trace tags `PgUpd0/1`). CPU-virtual page-table updates complete here. **[A]**
- `dxgk_ddi_get_root_page_table_size` (`dxgk.rs:4639`) / `dxgk_ddi_set_root_page_table` (`dxgk.rs:5049`, segment 1 → `Aperture::Video` else `SystemCoherent`) / `dxgk_ddi_map_cpu_host_aperture` (`dxgk.rs:5111`) / `unmap` (`dxgk.rs:5138`, klog `RootPtSz`): root-table sizing and aperture selection exist as pure bookkeeping. **[A]**
- `dxgk_ddi_create_context` (`dxgk.rs:5401`, klog `DdiCrCtx`) / `dxgk_ddi_create_hw_queue` (`dxgk.rs:5163`, wrapper at `dxgk.rs:327`): software handle wrappers; no `ChannelBringupPlan` op is emitted. **[A]**
- `dxgk_ddi_commit_vid_pn` (`dxgk.rs:3103`, klog `CommitVP`) is topology-only, matching the `ScanoutSession` contract. **[A]**

## 3. Current kernel gate-3 paths (`[A]`)

- `dxgk_ddi_submit_command` (`dxgk.rs:5809`, klog `DdiSubmit`/`Submit`/`KdSubmitD`): validates the UMD submit envelope, `ctx.fences.note_submitted(...)`, runs `wddm_state.submit_command`, then **notifies DMA completion synchronously** (`notify_dma_completed_sync`, `dxgk.rs:~5880`). The fence retires on bookkeeping, not on engine execution. **[A]**
- `dxgk_ddi_submit_command_virtual` (`dxgk.rs:5891`): decodes pre-encoded 64-bit Blackwell GPFIFO entries from UMD private data (CUDA `off 0x30/0x354`, D3D12 GPU-resident array, `SubOth`/`SubGp`/`D3dSub` traces), flushes GB202 TLB+L2, rings the doorbell. This is the real-submission path shape. **[A]**
- `dxgk_ddi_submit_command_to_hw_queue` (`dxgk.rs:5232`) / `dxgk_ddi_signal_monitored_fence` (`dxgk.rs:5272`): monitored-fence path keyed by `hw_queue_progress_fence_id`. **[A]**
- `dxgk_ddi_query_current_fence` (`dxgk.rs:6985`, sampled klog `QcfC`): reads `last_completed_fence` and re-notifies when fresh. **[A]**
- `dxgk_ddi_interrupt_routine` (`dxgk.rs:6653`): returns 0 — no hardware interrupt is claimed; completions cannot arrive from the engine today. `dxgk_ddi_dpc_routine` (`dxgk.rs:6667`) drains the GSP message queue and calls `DxgkCbNotifyDpc`. **[A]**
- `dxgk_ddi_reset_from_timeout` (`dxgk.rs:6692`, klog `TdrRst`/`TdrPlan`): fast-forwards `notified_fence` to `submitted_fence` and runs `wddm_state.reset_from_timeout()` — a software TDR without engine quiesce. **[A]**
- `dxgk_ddi_preempt_command` (`dxgk.rs:6124`): present; engine preemption semantics UNVERIFIED. **[A]**
- Display: `dxgk_ddi_set_vid_pn_source_address` (`dxgk.rs:2847`, klog `SetSrcAd`/`GateKick`) calls `ctx.display.flip_primary(...)` then consults `PresentGate::consult_kick` / `note_address` (`kmdod/present_gate.rs:99,158`); `dxgk_ddi_set_vid_pn_source_visibility` (`dxgk.rs:2953`) mirrors visibility. **`ScanoutSession` (`present_model.rs:583-686`) is never consulted**: neither the address latch nor visibility checks `is_resident`, so an evicted surface's address programs without the `NotResident` gate. `present_gate` (kick interlock) and `ScanoutSession` (residency gate) are two different gates; only the first is wired. **[A]**

## 4. Wiring map: model step → KMD call site

| Pure-model step | KMD home (existing) | Wiring work |
|---|---|---|
| `check_gate2_exit` roles present + aligned | `create_allocation` (`dxgk.rs:4009`) + `build_paging_buffer` op-11 (`dxgk.rs:5608`) | Emit/verify the 5-role checklist at create time; reject VA substitution before first submit |
| `to_ring_config` + `register_channel` | `create_context` (`dxgk.rs:5401`) / `create_hw_queue` (`dxgk.rs:5163`) | Carry `RingConfig` (chid, runlist, GP PUT/GET, USERD, doorbell token) in the context/hwqueue wrapper |
| `SubmitNop` + doorbell | `submit_command_virtual` (`dxgk.rs:5891`) GP decode + TLB flush + doorbell | NOP kick = one legit submit kind alongside CUDA/D3D12 decodes |
| Fence retire in order | `query_current_fence` (`dxgk.rs:6985`) + `notify_dma_completed_sync` | Retire only after semaphore/IRQ completion is polled, not at submit time |
| `kick_rollback` RM prefix | `destroy_allocation` (`dxgk.rs:4299`) in reverse | Reverse-order free matching `build_rollback_for_failed_step` |
| TDR reset plan | `reset_from_timeout` (`dxgk.rs:6692`) | Quiesce-then-recover per `submit_model` TDR plan instead of fence fast-forward |
| `back_scanout_surface` pin+map | `create_allocation` (pinned VRAM) + `build_paging_buffer` map + `set_root_page_table` (`dxgk.rs:5049`) | Pin flag + video-aperture map for scanout allocations |
| `bind_iso_scanout` + session gate | `set_vid_pn_source_address` (`dxgk.rs:2847`) / `set_vid_pn_source_visibility` (`dxgk.rs:2953`) | Consult `ScanoutSession::is_resident` before latch/visible-TRUE; `NotResident` → retryable status |

## 5. Blockers, ranked

1. **Software completion (gate-3 honesty).** `submit_command` notifies completion at submit time (`dxgk.rs:~5880`) while `interrupt_routine` claims nothing (`dxgk.rs:6653-6662`). Per the no-fakes rule, completions the KMD reports must be engine-observed (semaphore poll or IRQ) or explicitly software-bookkeeping no-ops (e.g. paging-only DMA that needs no GPU work). Wiring the NOP kick honestly means: submit → poll semaphore/GP_GET → retire (the exact `SimGpuDevice::step` → `poll_and_retire_channel` order the oracle proves). Until then the KMD must not report real engine fences as complete. **[A]**
2. **Residency gate unwired (gate-5 scanout).** `set_vid_pn_source_address` programs via `flip_primary` without consulting `ScanoutSession::is_resident` (`dxgk.rs:2847-2900` vs `present_model.rs:663-686`). An evicted scanout surface keeps scanning or latches a stale address. Fix: `note_resident` from the VidMm evict/page-in paths, gate latch + visible-TRUE on it. **[A]**
3. **No RM channel bringup behind contexts.** `create_context`/`create_hw_queue` mint software wrappers; no `ChannelBringupPlan` op sequence runs, so GPFIFO/USERD/pushbuffer/semaphore VAs in `RingConfig` have no kernel owner. The `check_gate2_exit` checklist has nowhere to run. **[A]**
4. **TDR is fence fast-forward.** `reset_from_timeout` marks submitted fences notified without quiescing or re-emitting anything (`dxgk.rs:6692-6734`); a genuinely hung engine wedges while fences read complete. Wire the `submit_model` TDR plan (quiesce → re-init → resubmit) behind `RstHwEng`-style accounting. **[A]**
5. **Preemption semantics UNVERIFIED.** `preempt_command` (`dxgk.rs:6124`) exists; its contract against `submit_model` preemption states is unproven on the oracle. **[A]**

## 6. klog counters for the wiring (existing tags to reuse)

`DdiCrAlloc` (create), `KdPageOp` + `PAGING_OPS[16]` + `PgUpd0/1` (paging ops, `dxgk.rs:5590-5640`), `RootPtSz` (root tables), `DdiCrCtx` (contexts), `DdiSubmit`/`Submit`/`KdSubmitD`/`SubOth`/`SubGp`/`D3dSub` (submit decode), `QcfC` sampled (fence queries), `TdrRst`/`TdrPlan` (reset), `SetSrcAd` + `GateKick` (address latch + gate consult), `PresAd0/Ad/Al0/Al1/As/HwQ` (present paths), `CommitVP` (commit), `RstHwEng` (engine reset). New tags needed: gate-2 checklist pass/fail per role, NOP-kick submit/retire pair, rollback depth, residency gate open/closed per source. **[A]**

## 7. Rollback mapping

- Bringup-phase failure → `build_rollback_for_failed_step(failed_step)` → `destroy_allocation` per handle in reverse (matches `TeardownPlan` order the sim oracle drains to zero handles). **[V]**
- Kick-phase failure → full RM rollback + 3 VA unmaps (ring, pushbuffer, semaphore) via the paging-buffer unmap path, then TDR plan. **[V]**
- Scanout release → `release_scanout_surface` order (unmap → free → clear residency) mapped onto `unmap` + `destroy_allocation` + `note_resident(false)`; `ScanoutSession::teardown` restores fresh state (`present_model.rs:716-…`). **[A]**

## 8. What SimGpuPlatform already validates (and the gap it closes)

Proven on the oracle today: gate-2 exit accept/reject (`nop_kick` unit tests), two-kick fence ordering + full rollback drain (`nop_kicks_retire_in_fence_order_on_sim`), fault injection at every workload stage (`first_workload` fault loops), scanout pin/no-evict/alignment/aperture + session gating + ISO join payloads (`scanout_backing` + `scanout_iso_join` tests, incl. the GA104 display-adjacent CE-fill workload below). What the oracle cannot validate: real PBDMA fetch, runlist scheduling weight, interrupt latency, wall-clock TDR timeouts, live GSP-RM replies, per-SKU firmware behavior (`[VM]`/`[H]` only). **[V]**

## UNVERIFIED Items

- Live runlist programming, PBDMA fetch timing, interrupt routing, and wall-clock TDR timeouts are UNVERIFIED; the sim advances GPFIFO entries synchronously per `step()`. **[A]**
- Stock `pbTargetAperture` for a cached+snooped EVO pushbuffer must be `PHYS_PCI_COHERENT` (3), not `PHYS_PCI` (2) — G5-7 D1, still open in the KMD until the channel-bringup wiring lands. **[A]**
- Privileged/read-only `PCF` rows, compressed KINDs, huge pages, and per-SKU GSP availability remain UNVERIFIED. **[A]**
- Exact `NTSTATUS` codes for the new fail-closed paths (`NotResident` mapping to a retryable status) need WDK cross-check, not just `INVALID_PARAMETER`. **[A]**
