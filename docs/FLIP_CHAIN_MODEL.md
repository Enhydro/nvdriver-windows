# Flip-chain model (gate 6: hardware-sourced flip completion)

**[A]** Static analysis and clean-room specification only; no VM execution
(`[VM]`), no hardware execution (`[H]`). This document describes
[`flip_chain_model.rs`](../src/nvidia/src/gpu/display/flip_chain_model.rs)
(unit tests in [`flip_chain_model/tests.rs`](../src/nvidia/src/gpu/display/flip_chain_model/tests.rs),
seeded fuzz/differential suite in [`fuzz_flip_chain.rs`](../src/nvidia/tests/fuzz_flip_chain.rs)):
the pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free lifecycle of a
primary-surface flip chain (2-4 buffers) from submit to hardware-latched
token retirement. Nothing is registered in the kernel; the KMD lead wires
it behind `DxgkDdiPresentDisplayOnly` / `DxgkDdiSetVidPnSourceAddress`. **[A]**

## Why this exists (R1)

**[A]** `docs/ACTIVATION_FAILURE_AUDIT.md` R1: DWM's Token thread blocks
waiting for kernel flip tokens because no hardware flip/vblank completion
exists on the full-WDDM path, while `FlipCaps.FlipOnVSyncMmIo` is
advertised and contractually obliges a CRTC_VSYNC notify at the vsync
following each flip [D]. This model is the completion discipline that
obligation needs, with one non-negotiable rule: **no successful flip
completion is ever produced without an explicit `HardwareVblank{ts}`
input event** carrying a real PDISP head-timing IRQ for this head. There
is no timer path in the module at all. **[A]**

## Consumed seams (not duplicated)

**[A]** The chain delegates to existing models instead of re-deriving
them: `program_iso_params`/`PresentFormat` for the ISO payloads of a
latched flip ([`present_model.rs`](../src/nvidia/src/gpu/display/present_model.rs)),
`validate_scanout_layout` for buffer registration
([`scanout_backing/mod.rs`](../src/nvidia/src/gpu/display/scanout_backing/mod.rs)),
`VblankNotifyChain::hardware_vblank` for vblank accounting (armed +
running head gate; the chain drains its notify plan synchronously per
event, the KMD DPC equivalent, so the storm guard never sheds a latch),
and `IrqWorkEvent::to_vblank_head` ([`irq_demux_model.rs`](../src/nvidia/src/gpu/irq_demux_model.rs))
for event provenance. The `ProgramFlip` outcome is the seam to the EVO
window (`SET_OFFSET`/ISO ctxdma/`UPDATE` via the method-stream builder);
`iso_program_for(token, ctx_dma, base)` returns the exact payloads. **[A]**

## Lifecycle

**[A]** `submit` stages a token against a registered, resident,
not-in-flight, not-on-screen buffer whose address/pitch match its
backing. `cancel`/`supersede` stage terminal outcomes. None of these
emit completions. `on_hardware_vblank` is the only successful-flip
source: it validates the IRQ head and a non-decreasing timestamp,
advances the consumed vblank chain, drains terminal-pending FIFO heads,
and latches at most one queued flip — `VsyncLocked` only at a vsync
boundary, `Immediate` at any hardware event — emitting `ProgramFlip`
then `Complete{Flipped, ts}`. Completions are strictly token-ordered
(head-of-line FIFO: a terminal-pending token behind a queued head waits
its turn) and exactly-once: `submitted == emitted + pending` holds
after every operation, including across drains. **[A]**

**[A]** Mode-change flush supersedes every staged flip (emitted at the
next hardware event), blanks the programmed surface, retimes, and
refuses submits until `confirm_mode_change`. TDR/stop `drain(ts)`
retires every staged token exactly once — as `Cancelled`/`Superseded`,
never `Flipped` — stamped with the drain event; TDR drain then allows
`restart_after_tdr` with monotonically continuing token ids, stop drain
is terminal. `completed_fence()`/`query_current_fence()` is the last
emitted token (0 before any event), advancing only at hardware/drain
events. `scanline_at(now)` estimates the raster from the last hardware
anchor (wrapping by frame period); authoritative counters stay in the
consumed vblank chain. **[A]**

## Verification (`[V]`)

**[V]** Twelve unit tests pin vsync-locked/immediate eligibility,
no-completion-without-hardware, cancel/supersede FIFO order, fake-event
and backwards-timestamp rejection with no state change, buffer reuse,
submit validation, mode flush, TDR/stop exactly-once drains, scanline
anchoring, and the ISO seam against `program_iso_params` directly. The
seeded fuzz suite (`fuzz_flip_chain.rs`, 6 seeds × 500 ops) asserts the
invariants after every operation and byte-identical replay, plus a
differential leg against `ScanoutSession` latch order/addresses. `[V]`

## UNVERIFIED items / open questions

1. Real DWM `PresentDisplayOnly` token semantics (supersede-on-submit
   behavior, flip-chain depth interaction with `MaxQueuedFlipOnVSync`):
   the model's stages-then-emits policy is a contract proposal for the
   KMD lead, not measured dxgkrnl behavior. UNVERIFIED.
2. Whether immediate flips may latch mid-frame on GA104 without tearing
   artifacts in practice, and which event the ISR actually delivers for
   them. UNVERIFIED.
3. The `NotifyVsync` outcome vs the real `DxgkCbNotifyInterrupt`
   (CRTC_VSYNC + effective address) at DIRQL, and DPC drain timing
   against the storm guard in `vblank_notify_model`. UNVERIFIED.
4. `GetScanLine` raster truth: `scanline_at` is an anchored estimate;
   the authoritative scanline source (PDISP counters vs presenter
   ticks) is the KMD lead's gate-5 chain decision. UNVERIFIED.
5. Token-id width exhaustion and chain reset across adapter restart:
   counters are saturating/monotonic by design; OS-visible fence wrap
   policy is UNVERIFIED.
6. Live `[VM]`/`[H]` execution: none. DWM presenting a real flip chain
   through this model remains the gate-6 acceptance run. UNVERIFIED.

## See also

- [`ACTIVATION_FAILURE_AUDIT.md`](ACTIVATION_FAILURE_AUDIT.md) — R1 root
  cause this model closes at the contract level. **[A]**
- [`SCANOUT_SURFACE_MODEL.md`](SCANOUT_SURFACE_MODEL.md) — session,
  residency, and ISO programming the latch outcome feeds. **[A]**
- [`PRESENT_MODEL.md`](PRESENT_MODEL.md) — blink rules and the presenter
  under the consumed vblank chain. **[A]**
- [`SCANOUT_KERNEL_WIRING_SPEC.md`](SCANOUT_KERNEL_WIRING_SPEC.md) — DDI
  wiring and the 5b hang discipline. **[A]**
