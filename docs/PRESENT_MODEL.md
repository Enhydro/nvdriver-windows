# Present / flip / VSYNC model (pure decision logic)

**[A]** Static analysis only. No VM execution, no hardware execution. This
doc describes `src/nvidia/src/gpu/display/present_model.rs` (plus
`present_model/tests.rs`), the pure heap-free extraction of the present,
flip, and VSYNC contract currently buried in unsafe KMD code
(`kernel-wddm/src/dxgk/kmdod/vsync.rs`, `kernel-wddm/src/dxgk.rs`
`DdiPresent` / `DdiSetVidPnSourceAddress` /
`DdiSetVidPnSourceVisibility` / `DdiControlInterrupt[23]` /
`DdiGetScanLine` / ISR / DPC paths). The KMD keeps every WDK pointer,
BAR/MMIO access, and callback; this module decides the ordered operations.

WDK public-doc page names cited (numeric values copied only for the two
interrupt types the repo already uses; everything else UNVERIFIED and kept
out of the plan encoding): "DXGK_FLIPCAPS", "DXGKDDI_PRESENT",
"DXGK_INTERRUPT_CRTC_VSYNC" (documented type 3),
"DXGK_INTERRUPT_DISPLAYONLY_VSYNC" (repo `[A]` value 5 in `kmdod/vsync.rs`),
"DxgkCbNotifyInterrupt", "DXGKDDI_DPC_ROUTINE",
"DxgkDdiControlInterrupt2", "DxgkDdiGetScanLine",
"CheckMultiPlaneOverlaySupport3".

## State machine

**[A]** `Presenter`: per-source state (visible flag, programmed address /
segment / pitch / format, fixed pending-flip queue of depth 3, fixed
completion list), VSYNC gate (`vsync_enabled` + `InterruptKind`), monotonic
`vblank` counter + `tick`, and live timing totals (`htotal`, `vtotal`,
`vactive` from `mode_list.rs`). All fixed arrays, `Copy`, no heap. `[A]`
`query_hw_caps` answers the MPO question explicitly: single plane, no
overlay, no MPO3, one queued flip — anything else is rejected with
`OverlayUnsupported`, never advertised. **[A]**

## Rules (blink invariants as code)

- **Visible needs an address.** `set_visibility(true)` with a zero
  programmed address returns `NullAddress` instead of reporting visible.
  (Root cause 1: metadata-only success with no scanout address.) **[A]**
- **Latch only at vblank.** `request_flip` queues; `on_vblank` latches at
  most one pending flip FIFO, programs the scanout address, and emits the
  completion. No completion exists without a latch. **[A]**
- **Never drop VSYNC while enabled.** Every enabled `on_vblank` emits
  exactly one `NotifyVsync` + one `NotifyDpc`; disabled ticks still advance
  the counter and latch flips but emit no notify ops. **[A]**
- **Monotonic vblank.** The counter advances once per `on_vblank` with
  `wrapping_add` and is never reset by `retime`; mode changes only rewrite
  the scanline totals. **[A]**
- **Back-pressure, not silent drop.** A full queue returns `QueueFull` and
  bumps `dropped_storm`; null address, unaligned/zero pitch, bad source id,
  and multi-plane requests are rejected before queueing. **[A]**
- **Scanline math.** `(tick % vtotal, line >= vactive)`; zero totals fail
  closed to `(0, false)`; wrap is explicit and tested. **[A]**

## Ops and errors

`plan_present` is spelled `on_vblank(source)` returning a `PresentPlan`:
`ProgramScanout{address,pitch}` (the EVO-flip slot), `RetireFlip{present_id}`,
`NotifyVsync{target_id,address}`, `NotifyDpc` — in that order whenever each
applies. Errors are stable classes, never numeric NTSTATUS:
`BadSource`, `QueueFull`, `NullAddress`, `BadPitch`,
`OverlayUnsupported`, `NotVisible`. The KMD maps them to statuses.
`encode_plan` gives the byte-identical determinism check. **[A]**

## Tests

**[A]** Hand-built `[A]` vectors, no VM/H: steady 60 Hz flipping (60 ticks,
4 ops each, monotonic counter), flip storm past depth 3 (back-pressure +
MPO/pitch/address rejections), mode change mid-flight (queue and counter
survive, scanline rewraps at new totals), VSYNC disable/enable races,
scanline wrap/blank edges, visible-without-address rejection, determinism
(byte-identical plans), MPO single-plane caps. **[A]**

## See also

- [`SCANOUT_SURFACE_MODEL.md`](SCANOUT_SURFACE_MODEL.md) — DDI-order
  session, residency-gated latch, and ISO programming on top of this
  presenter. **[A]**

## Not verified

- Numeric `D3DDDIFORMAT`, rotation, scaling, and NTSTATUS mappings are
  UNVERIFIED and excluded by design.
- The placeholder `PhysicalAddress = 0x1000` path in `kmdod/vsync.rs` is
  replaced here by the *programmed* address; wiring the real CRTC ISR/DIRQL
  path is KMD work.
- Multi-source/multi-target topologies, HDR/wide-color flip metadata, and
  hardware-queue presents are out of scope; the gate rejects them.
- Pixels on a monitor remain KMD + VM work after this model. **[A]**
