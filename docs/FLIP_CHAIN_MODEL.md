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
obligation needs, with one non-negotiable rule (M1 ruling, R-G61):
**the single completion authority is the kernel's accepted
`hardware_vblank_proven` event**, consumed here as the one
`HardwareVblank{ts_ns, vsync_boundary, proven_address}` type. This
module never calls an unproven path and rejects any event whose
`proven_address` does not match the queued head flip. There is no
timer path in the module. **[A]**

## Consumed seams (not duplicated)

**[A]** The chain delegates to existing models instead of re-deriving
them: `program_iso_params`/`PresentFormat` for the ISO payloads of a
latched flip ([`present_model.rs`](../src/nvidia/src/gpu/display/present_model.rs))
and `validate_scanout_layout` for buffer registration
([`scanout_backing/mod.rs`](../src/nvidia/src/gpu/display/scanout_backing/mod.rs)).
It owns NO `VblankNotifyChain` (M2: G5-4's kernel `vblank_chain` is the
sole owner) and performs NO storm-drain cadence (M13:
`note_dpc_drained` stays KMD-owned): the accepted proven event arrives
pre-built from that owner. All timestamps are monotonic nanoseconds
named `ts_ns` (M3: QPC/ticks/ms conversion only at the kernel edge).
The `ProgramFlip` outcome is the seam to the EVO window
(`SET_OFFSET`/ISO ctxdma/`UPDATE` via the method-stream builder);
`iso_program_for(token, ctx_dma, base)` returns the exact payloads.
Token allocation (M5): this module is the ONE token/present-id
allocator; `next_token_id()` is exposed for Pi-K2/KMD adoption. **[A]**

## Lifecycle

**[A]** `submit` stages a token against a registered, resident,
not-in-flight, not-on-screen buffer whose address/pitch match its
backing. `SyncMode::Immediate` submits are DENIED
(`ImmediateNotAdvertised`, M7: gate 6 is VsyncLocked only; the variant
stays modeled for when the cap is advertised). `cancel`/`supersede`
stage terminal outcomes. None emit completions. `on_hardware_vblank`
is the only successful-flip source: it checks timestamp monotonicity
and the proven address against the queued head, drains
terminal-pending FIFO heads, and latches at most one queued flip at a
vsync boundary, emitting `ProgramFlip` then
`Complete{Flipped, ts_ns}`. Completions are strictly token-ordered
(head-of-line FIFO) and exactly-once: `submitted == emitted + pending`
holds after every operation, including across drains. **[A]**

**[A]** Mode-change flush completes deterministically at flush time
(A7): every staged flip retires immediately as `Superseded` stamped
with the flush `ts_ns` (no dependence on a future vblank), the head
blanks, timing retimes, and submits refuse until
`confirm_mode_change`. TDR/stop `drain(ts_ns)`
retires every staged token exactly once — caller-cancelled tokens as
`Cancelled`, superseded as `Superseded`, still-queued flips as
`FailedHonest` (A8 honest close: a terminal failure outcome closing
the token exactly once, which the KMD maps to an OS-wait failure —
never a silent hang), never `Flipped` — stamped with the drain
event; TDR drain then allows
`restart_after_tdr` with monotonically continuing token ids. Stop
drain is TERMINAL (hardening ruling): any further drain or
`restart_after_tdr` refuses `WrongState` with no counters moved and
no outputs; only a fresh `FlipChain::new` re-arms. `last_emitted_token()` is the flip-chain fence space
(distinct from the chain's present-id space, M4), advancing only at
proven/drain events. `estimated_scanline_ns(now_ts_ns)` estimates the
raster from the last proven anchor (wrapping by frame period). **[A]**

## Verification (`[V]`)

**[V]** Thirteen unit tests pin vsync-locked eligibility, Immediate
denial, no-completion-without-proven-event, cancel/supersede FIFO
order, wrong-proven-address and backwards-timestamp rejection with no
state change, buffer reuse, submit validation, mode flush, TDR/stop
exactly-once drains, scanline anchoring, and the ISO seam against
`program_iso_params` directly. The seeded fuzz suite
(`fuzz_flip_chain.rs`, 6 seeds × 500 ops) asserts the invariants after
every operation and byte-identical replay, plus a differential leg
against `ScanoutSession` latch order/addresses. `[V]`

## Presenter facade seam (G6-13)

**[A]** [`scanout_presenter.rs`](../src/nvidia/src/gpu/display/scanout_presenter.rs)
sits exactly where `dxgk.rs` calls `present_gate` today, owning one
`FlipChain` + one `ScanoutSession` per source. It is pure and heap-free;
the KMD wires it at these existing consult sites (line numbers in the
merged tree; no kernel edits in this ticket): **[A]**

| DDI | Existing hook | Facade call |
|---|---|---|
| `DxgkDdiSetVidPnSourceAddress` | `dxgk.rs:2847`, `consult_kick:2880`, `note_address:2894` | `consult_gate()` then `set_primary_address(segment, address)` |
| `DxgkDdiPresentDisplayOnly` (flip path) | `kmdod/vidpn.rs:756` `present_display_only` | `submit_present(address, pitch, format)` → `Programmed` payloads (or `Denied`/`Rejected`, nothing staged) |
| `DxgkDdiGetScanLine` | `dxgk.rs:3164`, `present_gate.scanline:3186` | `get_scanline(now_ts_ns)` |
| `DxgkDdiQueryCurrentFence` | `dxgk.rs:7040` | `current_fence()` |
| Vblank DPC | `present_gate::tick_vblank` (`present_gate.rs:201`), called from `kmdod/vsync.rs:99` | `drain_latch(latch)` after the kernel chain's `hardware_vblank_proven` accepts (replaces the software-timer tick on the hardware path) |

**[A]** Lock-rule contract (N2): G5-4's kernel `vblank_chain` ring is
the ONE wired ISR->DPC mechanism. `AtomicVblankLatch` is a pure
model of that ring with identical claim/drain/shed semantics
(SPSC ring of `IRQ_RING_CAP` slots, full claims shed and counted),
never a second wired path. Claim is token-gated (A4): only a
`ProvenVblankToken` minted by `accept_proven_vblank` after
`hardware_vblank_proven` accepts can enter the latch — there is no
raw set. Caveat stated plainly: "unforgeable" is API-level only
within safe Rust; `accept_proven_vblank` trusts the
caller-supplied notifier-words snapshot exactly as the kernel
proven path trusts its DMA snapshot. The guarantee is that no
completion path exists without going through the accept function. The DPC (single
consumer) drains the latch and calls the facade under the adapter
lock like `tick_vblank` today. The facade's public completion entry
is token-only (`on_vblank(&ProvenVblankToken)` / `drain_latch`);
the raw-event core is private — no caller-supplied
`HardwareVblank` can complete a flip through the facade (A4
residual, G5-7 re-audit). DDI paths call the facade under the
same lock at PASSIVE_LEVEL. Gate rule mirrors
`present_gate::consult_kick` deny-by-default: with the gate closed,
submits stage nothing and hardware events are dropped by the facade —
behavior is exactly today's honest no-vblank state, zero completions.
The single latch/event type remains
`flip_chain_model::HardwareVblank{ts_ns, vsync_boundary,
proven_address}` (M1/R-G61), converted from the drained latch
snapshot inside `drain_latch`. **[A]**

**[V]** Property tests (`scanout_presenter/tests.rs`): gate-closed =
zero completions with frozen counters; all 12 ISR/DPC interleavings of
{set, set, drain, drain} preserve exactly-once + no-loss latch
accounting (`sets == drained + dropped + pending`); TDR/stop/dx-disable
drains close the gate until re-consult. `[V]`

## UNVERIFIED items / open questions

1. Real DWM `PresentDisplayOnly` token semantics (supersede-on-submit
   behavior, flip-chain depth interaction with `MaxQueuedFlipOnVSync`):
   the model's stages-then-emits policy is a contract proposal for the
   KMD lead, not measured dxgkrnl behavior. UNVERIFIED.
2. Whether `FlipImmediateMmIo` is ever advertised on the GA104
   full-WDDM path (M7 ruling: denied until then; gate 6 is
   VsyncLocked only). UNVERIFIED.
3. The `NotifyVsync` outcome vs the real `DxgkCbNotifyInterrupt`
   (CRTC_VSYNC + effective address) at DIRQL, and the KMD-owned
   `note_dpc_drained` cadence against the kernel chain's storm guard
   (M13: this module never drains). UNVERIFIED.
4. `GetScanLine` raster truth: `estimated_scanline_ns` is an anchored estimate;
   the authoritative scanline source (PDISP counters vs presenter
   ticks) is the KMD lead's gate-5 chain decision. UNVERIFIED.
5. Token-id width exhaustion and chain reset across adapter restart:
   counters are saturating/monotonic by design; OS-visible fence wrap
   policy is UNVERIFIED.
6. Live `[VM]`/`[H]` execution: none. DWM presenting a real flip chain
   through this model remains the gate-6 acceptance run. UNVERIFIED.
7. Facade wiring into `present_gate`: the KMD still consults the old
   `Presenter` mirror; replacing `note_present`/`tick_vblank` with
   facade calls (and deleting the software-timer tick on the full-WDDM
   path) is KMD-lead work. UNVERIFIED until wired.
8. Latch `dropped` accounting under true ISR/DPC concurrency is
   diagnostic (single-writer pre-load races the DPC's drained store);
   sequential schedules are exact. UNVERIFIED on hardware timing.

## See also

- [`ACTIVATION_FAILURE_AUDIT.md`](ACTIVATION_FAILURE_AUDIT.md) — R1 root
  cause this model closes at the contract level. **[A]**
- [`SCANOUT_SURFACE_MODEL.md`](SCANOUT_SURFACE_MODEL.md) — session,
  residency, and ISO programming the latch outcome feeds. **[A]**
- [`PRESENT_MODEL.md`](PRESENT_MODEL.md) — blink rules and the presenter
  under the consumed vblank chain. **[A]**
- [`SCANOUT_KERNEL_WIRING_SPEC.md`](SCANOUT_KERNEL_WIRING_SPEC.md) — DDI
  wiring and the 5b hang discipline. **[A]**
