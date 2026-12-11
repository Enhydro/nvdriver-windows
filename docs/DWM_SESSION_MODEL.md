# DWM Session Model — Explorer Hang Audit (Analysis Only)

**[A]** Static analysis only; no VM execution (`[VM]`), no hardware execution (`[H]`), and no kernel edits in this ticket. This document describes [`dwm_session_model.rs`](../src/nvidia/src/gpu/display/dwm_session_model.rs) (unit tests in [`dwm_session_model/tests.rs`](../src/nvidia/src/gpu/display/dwm_session_model/tests.rs), integration tests in [`src/nvidia/tests/dwm_session.rs`](../src/nvidia/tests/dwm_session.rs), fuzz suite in [`src/nvidia/tests/fuzz_dwm_session.rs`](../src/nvidia/tests/fuzz_dwm_session.rs)), a pure deterministic simulation of what dxgkrnl/DWM does against a miniport with no real scanout yet. **[A]**

**Historical implementation note:** the observed counters and kernel truth table below describe the deployed build before the offline no-fake-vblank / `QueryCurrentFence` correction. The current candidate no longer emits timer-driven full-WDDM `CRTC_VSYNC` and returns its tracked completed fence; it still has no hardware-sourced vblank or real scanout path, so the prior model verdict is not a runtime result for that candidate.

## Observed Guest Signature (`[O]`, as supplied)

**[O]** Desktop visible, mouse works, explorer reports Application Hang (event 1002), no bugcheck, no TDR. Guest counters supplied with the ticket: `SetVidPnSourceVisibility` called ~29,920 times, all with `visible=FALSE` (133 sampled `FlipVis` rows all `req=0`); `ControlInterrupt2` starts a 60 Hz software timer reporting `CRTC_VSYNC` with `PhysicalAddress 0x1000`; ISR returns 0; `QueryCurrentFence` always 0; `SubmitCommand` completes immediately. **[O]**

## Kernel Notification Truth Table (`[A]`)

**[A]** Read from this repo's own kernel sources (clean-room: no proprietary code consulted). **[A]**

| Notification | Raised? | Evidence |
|---|---|---|
| `DMA_COMPLETED` (1) | Yes, synchronously at SubmitCommand | [dxgk.rs:5225](../kernel-wddm/src/dxgk.rs:5225) |
| `DMA_PREEMPTED` (2) | Only on the preempt path | [dxgk.rs:5427](../kernel-wddm/src/dxgk.rs:5427) |
| `CRTC_VSYNC` (3) | Timer every 16 ms, but hardcoded target `0x100` and phys `0x1000` | [vsync.rs:27](../kernel-wddm/src/dxgk/kmdod/vsync.rs:27), [vsync.rs:52](../kernel-wddm/src/dxgk/kmdod/vsync.rs:52), [vsync.rs:54](../kernel-wddm/src/dxgk/kmdod/vsync.rs:54) |
| `CRTC_VSYNC` enable via ControlInterrupt3 | Timer never started | [dxgk.rs:2845](../kernel-wddm/src/dxgk.rs:2845) (vs. CI2 timer start [dxgk.rs:2835](../kernel-wddm/src/dxgk.rs:2835)) |
| `DISPLAYONLY_VSYNC` (5) | Display-only miniport only; full handler ignores type 5 | [dxgk.rs:2800](../kernel-wddm/src/dxgk.rs:2800) |
| `MONITORED_FENCE_SIGNALED` (11) | Never raised as an interrupt | handler only writes CPU fence VA, [dxgk.rs:4656](../kernel-wddm/src/dxgk.rs:4656) |
| `QueryCurrentFence` | Always returns 0 | [dxgk.rs:6210](../kernel-wddm/src/dxgk.rs:6210) |
| ISR | Always returns 0 (not handled) | [dxgk.rs:5943](../kernel-wddm/src/dxgk.rs:5943) |
| `Present` | NOP DMA advance only; no flip completion generated | [dxgk.rs:3976](../kernel-wddm/src/dxgk.rs:3976), [dxgk.rs:3988](../kernel-wddm/src/dxgk.rs:3988) |
| `SetVidPnSourceVisibility` | Model mirror rejects visible-without-address (blink rule) | [dxgk.rs:2688](../kernel-wddm/src/dxgk.rs:2688), [present_gate.rs:145](../kernel-wddm/src/dxgk/kmdod/present_gate.rs:145) |

## Session Loop and Wait Rules (`[A]`)

**[A]** Per frame the model checks, in order: `DmaCompletion` (VidSch wait; bounded by the 2 s default TDR delay, so expiry is a TDR, not a hang), `FlipVblank` (DWM waits the flip/vblank latch; no GPU watchdog, and once SubmitCommand has completed there is no DMA work outstanding for TDR to fire on, so a lost vblank is a silent unbounded hang), `FenceProgress` (caller polls QueryCurrentFence; silent if stuck at 0), `HwQueueMonitoredFence` (only on the hw-queue present path; hang-checked, so TDR-bounded), `SourceVisibility` (visible requires a latched scanout address per the blink rule; silent). **[A]**

**[A]** `run_session` composes `present_model` (flip queue/latch), `irq_demux_model::classify` (notification to DPC events), `hw_queue_model::MonitoredFenceState`, `power_lifecycle_model` (D0 admission), and `submit_model::lookup_ampere_node`. **[A]**

## Verdict for the Guest Evidence (`[A]`/`[V]`)

**[V]** With `SessionInputs::guest_evidence()` (DMA raised + immediate, timer running via ControlInterrupt2, target/physical-address incorrect, fence query stuck at 0, source never visible, no scanout programmed), the first stalled wait is `FlipVblank`: outcome `SilentHang{FlipVblank}`, zero frames completed, no TDR row. **[V]**

**[A]** This is exactly the observed signature: DMA completion is healthy (so VidSch has nothing to TDR), the desktop static image and mouse path do not depend on presented flips, while DWM's per-frame flip/vblank wait never returns — its retry loop is the ~29,920 `SetVidPnSourceVisibility(FALSE)` calls (hide, attempt flip, wait, repeat; the TRUE step is never reached). Explorer's synchronous composition wait then reports Application Hang 1002 with the GPU idle. **[A]**

## Ranked Causes and Minimal Honest Fixes (`[A]`/`[V]`)

**[V]** `ranked_causes()` corrects one cause at a time on the guest inputs; `minimal_fixes()` greedily fixes the first stalled wait until progress. **[V]**

| Rank | Cause | Evidence | Fix alone moves stall to | Class |
|---|---|---|---|---|
| 1 | CRTC_VSYNC undeliverable: hardcoded target `0x100`, phys `0x1000`; CI3 enable starts no timer | [vsync.rs:27](../kernel-wddm/src/dxgk/kmdod/vsync.rs:27), [dxgk.rs:2845](../kernel-wddm/src/dxgk.rs:2845) | `SourceVisibility` | Silent hang |
| 2 | No scanout programmed; visible-without-address rejected (blink rule) | [present_gate.rs:145](../kernel-wddm/src/dxgk/kmdod/present_gate.rs:145) | `FenceProgress` (with rank 1 fixed) | Silent hang |
| 3 | `QueryCurrentFence` always 0 | [dxgk.rs:6210](../kernel-wddm/src/dxgk.rs:6210) | (with ranks 1–2 fixed) progress | Silent hang |
| 4 | `MONITORED_FENCE_SIGNALED` never raised | [dxgk.rs:4656](../kernel-wddm/src/dxgk.rs:4656) | unchanged (legacy present path) | TDR if hw-queue present is used |

**[A]** Minimal honest fix set for the observed session (model-verified): (1) deliver CRTC_VSYNC with the committed VidPnTargetId and the real scanout physical address, and start the software timer from ControlInterrupt3 enables as well as ControlInterrupt2; (2) program/latch a scanout address (gate 5) so visibility TRUE and the flip latch succeed; (3) return the last completed fence from `QueryCurrentFence`. **[A]**

**[A]** Rank 4 is conditional: it only bites if DWM presents through a hardware queue (`PresentToHwQueue` currently returns success without signalling, [dxgk.rs:4051](../kernel-wddm/src/dxgk.rs:4051)); that path's wait is hang-checked, so it would TDR rather than hang silently — inconsistent with the guest signature, hence ranked last. Either raise `MONITORED_FENCE_SIGNALED` on hw-queue completion or stop advertising hw-queue present until that exists. **[A]**

**[A]** ISR returning 0 is not a cause: every notification this miniport sends is software-driven (`DxgkCbNotifyInterrupt` from submit/timer paths), so no hardware interrupt is ever expected to be claimed. **[A]**

## Verification (`[V]`)

**[V]** Unit tests pin the healthy progress path, the guest-evidence silent hang at `FlipVblank`, the minimal fix mask (vsync + scanout + fence, not monitored-fence), each single-cause stall, DMA-missing TDR at 2000 ms, ControlInterrupt3 never starting the timer, hw-queue-without-fence TDR, and determinism. **[V]**

**[V]** Integration tests (`src/nvidia/tests/dwm_session.rs`) re-assert the guest signature and ranked table through the public API; the fuzz suite (`src/nvidia/tests/fuzz_dwm_session.rs`) runs 3000 seeded random sessions asserting no panic, two-run determinism, first-stall/outcome consistency, TDR rows only on TDR-bounded waits at exactly 2000 ms, and that progress implies every gate held; the guest signature and ranked table are re-asserted through the public API. **[V]**

## UNVERIFIED Items

- Whether dxgkrnl drops a CRTC_VSYNC whose `VidPnTargetId` does not match the committed target, or delivers it anyway, is UNVERIFIED from public docs alone; the model treats mismatch as undeliverable, which matches the guest hang but needs a guest klog A/B (correct target id) to confirm. **[A]**
- The exact synchronous wait explorer blocks on (composition flush vsync wait vs present-progress event) is UNVERIFIED; both are modelled as the same unbounded `FlipVblank` wait. **[A]**
- `TdrDelay` in the guest is assumed to be the 2 s default; a configured 0/disabled TDR would reclassify the DMA/hw-queue waits as silent hangs. **[A]**
- Fence ids submitted by DWM composition in the guest are assumed > 0 (evidence: QueryCurrentFence observed stuck at 0 while submits complete); with fence 0 the `FenceProgress` wait passes vacuously. **[A]**
