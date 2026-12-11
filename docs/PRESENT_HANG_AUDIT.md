# Present/vblank hang audit: explorer AppHang 1002 with no TDR

**[O]** Observed failure signature (relayed, not measured here): on the full-WDDM adapter the desktop is visible and the mouse works, but `explorer.exe` logs Application Hang 1002. There is no bugcheck and no TDR. The gate file is absent, so no EVO display-engine code runs. **[O]**

**[A]** Static analysis only. No VM execution, no hardware execution. Evidence is the repo's own kernel code (`kernel-wddm/src/dxgk.rs`, `kernel-wddm/src/dxgk/kmdod/vsync.rs`, `kernel-wddm/src/dxgk/kmdod/present_gate.rs`) and the offline models (`src/nvidia/src/gpu/display/present_model.rs`, `src/nvidia/src/gpu/irq_demux_model.rs`). WDK contract language below cites public Learn page names; every numeric value beyond the two the repo already uses (3 = `CRTC_VSYNC`, 5 = display-only vsync) is UNVERIFIED and kept out of every plan encoding. **[A]**

**Implementation status:** the full-WDDM timer-driven `CRTC_VSYNC` and constant physical address described in F1 have been removed from the current candidate. `QueryCurrentFence` now reads the completed-fence tracker and attempts the required missed-notification callback before returning. Neither change adds a real scanout or hardware-vblank path; `vblank_notify_model` remains an offline plan until gate 5 can source actual head/latch evidence. This is source state only, not VM verification.

## Findings (repo code)

**[A]** F1 — software timer reports full-WDDM `CRTC_VSYNC` with a constant bogus address. `kmdod/vsync.rs:44-64`: the 60 Hz timer DPC runs `sync_notify` at DIRQL, which calls `DxgkCbNotifyInterrupt` with interrupt type 3 (`INTERRUPT_CRTC_VSYNC`), `VidPnTargetId 0x100`, and a hardcoded `PhysicalAddress 0x1000` (`vsync.rs:51-55`). The `CRTC_VSYNC` contract is a real retrace carrying the latched flip address; a constant `0x1000` can never match a real flip. **[A]**

**[A]** F2 — the per-source interrupt path starts no timer at all. `dxgk_ddi_control_interrupt2` starts the software timer only for type 3; `dxgk_ddi_control_interrupt3` (`dxgk.rs`, `dxgk_ddi_control_interrupt3`) updates `wddm_state` plus the `present_gate` model mirror and returns, starting nothing; `dxgk_ddi_control_interrupt` (v1) never touches the timer either. If `dxgkrnl` drives enables down the v3 path, zero notifications of any kind are produced. **[A]**

**[A]** F3 — flips are accepted but never queued, latched, or completed. `dxgk_ddi_set_vid_pn_source_address` runs `display.flip_primary` plus a deny-by-default `consult_kick` (no hardware kick, gate 5 owns it) and returns the mapped status. No flip enters the presenter's pending queue, no latch happens, and no completion path exists. `note_visibility` reports `NullAddress`/`NotVisible` model codes because no scanout address is ever latched (blink rule: never visible without an address). **[A]**

**[A]** F4 — the present path consumes nothing and completes nothing. `dxgk_ddi_present` logs the `DXGKARG_PRESENT` fields, runs `advance_dma_nop`, and returns success; `dxgk_ddi_present_to_hw_queue` returns success with no work. A synchronous Blt return is contract-fine, but any flip-path present has no progress or completion signal on this path (`DISPLAY_ONLY_PRESENT_PROGRESS` exists only for the display-only model, which this adapter is not). **[A]**

**[A]** F5 — the real interrupt path is a stub. `dxgk_ddi_interrupt_routine` returns 0 unconditionally (no MSI-X claim, no ack); `dxgk_ddi_dpc_routine` drains the GSP message queue, records DPC completion, and calls `notify_dpc`. No path exists from an EVO head vblank status bit to `DxgkCbNotifyInterrupt`. **[A]**

**[A]** F6 — the raster only moves on (fake) timer ticks. `DxgkDdiGetScanLine` reads `present_gate.scanline`, which advances only in `tick_vblank`, which runs only from the software timer DPC; the legacy `display.get_scanline` counter is compared via the transition-only `ScanDiv` log. A frozen raster therefore means no vblank arrived at all. **[A]**

**[A]** F7 — even model-side completions are dropped before the OS. `present_gate.tick_vblank` latches at most one pending flip and then drains `take_completion` in a loop that discards every id. This is deliberate (completions must not be faked outward; gate 5 owns the real latch + notify), but it means nothing model-side ever reaches `dxgkrnl` today. **[A]**

## Causal chain (deduction)

**[D]** DWM composes through flips: `SetVidPnSourceAddress` returns success, so the flip is pending from the OS side, and its completion requires a `CRTC_VSYNC` notification carrying the flipped address. The only notification on the wire is the software timer's constant-`0x1000` report, which never matches a real flip address — so the flip fence never signals, the DWM present thread stalls, and the wait surfaces as Application Hang 1002 in `explorer.exe`. No GPU work pends, so no TDR fires. On the v3 enable path the stall is even simpler: no notification of any kind is produced, so any vertical-blank or flip wait is never satisfied. This chain is deduction from the code above, UNVERIFIED against a live trace — see UNVERIFIED Items. **[D]**

## No-scanout miniport obligations (contract answers)

**[D]** With no active scanout head, the miniport must keep `dxgkrnl`'s state machine alive without inventing hardware events. Per DDI ("DxgkDdiControlInterrupt", "DxgkDdiControlInterrupt2", "DxgkDdiGetScanLine", "DxgkDdiPresent", "DxgkCbNotifyInterrupt", "DXGKDDI_DPC_ROUTINE", "DXGKARG_PRESENT"): **[D]**

**[D]** `DxgkDdiControlInterrupt` / 2 / 3: record the enable state per interrupt kind and source id, return success, and emit nothing for a kind with no hardware source. Returning failure risks `dxgkrnl` tearing the adapter down; returning success while never notifying leaves blank-waits and flip-waits pending — which is exactly the observable stall until a real vblank source exists (gate 5). The stall is honest only if flips are also never reported complete (F3/F7). **[D]**

**[D]** `DxgkDdiGetScanLine`: report the last-known raster and freeze it while no vblank source ticks. Never synthesize per-call motion: a line counter that advances without a vblank is a second fake-vblank source and must be removed or pinned (the legacy `display.get_scanline` counter compared by `ScanDiv` is suspect on exactly this ground). **[D]**

**[D]** `DxgkDdiSetVidPnSourceAddress` / Visibility: record the address and visibility in the model and return success for the bookkeeping, but report no flip completion and program no scanout. The blink rule stays enforced: visibility with a null programmed address must fail or pend, never silently succeed. **[D]**

**[D]** `DxgkDdiPresent` (Blt): synchronous success on consume is contract-correct — the copy is done when the DDI returns. Document that no copy happens here (the visible desktop is firmware-scanned, not miniport-scanned). `DxgkDdiPresentToHwQueue`: must not return success for work it did not do; validate the packet is empty, log anything non-empty, and leave real queue packets to gate 5. **[D]**

**[D]** Unsatisfied `WaitForVerticalBlankEvent`: DWM's present thread throttles against vblank; with flip-model presents outstanding, an unsatisfied wait plus an uncompleted flip surfaces as an application hang rather than a TDR, because from the scheduler's view nothing is executing — the thread is only waiting. UNVERIFIED against a live DWM trace. **[D]**

## Real hardware path (gate 5; pure model delivered here)

**[D]** The path that unblocks flips: EVO head vblank status bit → CPU-intr/PMC display word → MSI-X → ISR claims (returns nonzero) and acks at the latched register → `DxgkCbNotifyInterrupt` with `CRTC_VSYNC`, the target id, and the hardware-latched flip address (via `DxgkCbSynchronizeExecution` at DIRQL) → `DxgkCbQueueDpc` → DPC drains `take_completion` and pairs each completion by address match before reporting it. Vblank notifications are unconditional when enabled (the retrace is real); flip completions are conditional on the notified address matching a queued flip. That split — real unconditional vblank, conditional completion — is the exact inverse of today's bug (fake vblank, never-completing flips) and is encoded as pure-model code in `src/nvidia/src/gpu/display/vblank_notify_model.rs` (+ tests): `HardwareVblank` events are the only producers of `NotifyInterrupt`; `SoftwareTick` is explicitly ignored with the counters frozen; `report_hw_latch` rejects an address mismatch instead of completing. Register offsets, MSI-X vector wiring, and the live ISR/DPC hookup are gate-5 KMD work. **[D]**

## Kernel file-level plan (for the KMD lead; I touch none of these)

**[A]** Ownership boundary: the ControlInterrupt kernel fix belongs to the KMD lead. No `kernel-wddm` file is modified in this ticket. Proposed hunks, for approval before anyone edits: **[A]**

- `kernel-wddm/src/dxgk/kmdod/vsync.rs`: stop reporting type 3 (`INTERRUPT_CRTC_VSYNC`) from the software timer; keep a timer-driven `DISPLAYONLY_VSYNC` only on a display-only path, if at all. Route a hardware vblank event (gate 5) into `sync_notify` with the caller-latched flip address instead of the `0x1000` constant.
- `kernel-wddm/src/dxgk.rs` `dxgk_ddi_control_interrupt3`: record the per-source enable (as v2 does for its path) so the gate-5 ISR knows which sources may notify; do not start any software timer here.
- `kernel-wddm/src/dxgk.rs` ISR/DPC: claim and ack the real display interrupt in `dxgk_ddi_interrupt_routine`; drain paired completions in `dxgk_ddi_dpc_routine` (gate 5).
- `kernel-wddm/src/dxgk/kmdod/present_gate.rs` `tick_vblank`: drive it from the hardware vblank event (gate 5), never from the software timer; keep dropping nothing outward until the notify pairing is wired.

## UNVERIFIED Items

- The causal chain above is deduction `[D]` from static code, not a measured trace: no live `[VM]`/`[H]` confirmation was run, and DWM's internal wait mapping is UNVERIFIED.
- `DxgkDdiControlInterrupt2`/`3` vs v1 exact Learn semantics, numeric `DXGK_INTERRUPT_*` values beyond 3/5, `DxgkDdiGetScanLine` failure semantics, `DxgkDdiPresentToHwQueue` packet handling, and flip-completion-via-vsync-notify mechanics are UNVERIFIED against the WDK headers and Learn.
- EVO head vblank register offsets, MSI-X vector assignment for display, and the CPU-intr subtree carrying the display bit are UNVERIFIED (see `docs/IRQ_DEMUX_MODEL.md` UNVERIFIED Items).
- The visible-desktop-without-miniport-scanout mechanism (firmware/GOP scanout) is UNVERIFIED inference, not a measured framebuffer trace.
