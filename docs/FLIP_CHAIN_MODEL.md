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
not-in-flight, not-on-screen buffer whose address/pitch/format match
its backing (a divergent format is `FormatMismatch`; registration
rejects duplicate `gpu_va`, duplicate `alloc_id`, and overlapping
physical ranges as `AliasedBuffer`, and a slot that still holds a
backing is `BufferInUse` until unregistered). `SyncMode::Immediate`
submits are DENIED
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

**[V]** The `flip_chain_model` unit suite (38 `#[test]`s on main
`6d388029`; re-derive with
`grep -c '^#\[test\]' src/nvidia/src/gpu/display/flip_chain_model/tests.rs`)
pins vsync-locked eligibility, Immediate denial,
no-completion-without-proven-event, cancel/supersede FIFO
order, wrong-proven-address and backwards-timestamp rejection with no
state change, buffer reuse, submit validation, mode flush, TDR/stop
exactly-once drains, scanline anchoring, and the ISO seam against
`program_iso_params` directly. The seeded fuzz suite
(`fuzz_flip_chain.rs`, 6 seeds × 500 ops) asserts the invariants after
every operation and byte-identical replay, plus a differential leg
against `ScanoutSession` latch order/addresses. `[V]`

## Program-ahead lifecycle (CP-1/CP-2/CP-3)

**[A]** The chain contract for the Stage B program-ahead seat (plan
section 11, branch `wt/kmd-s2` at `e56a83e`/`8cf92ba`; G5-7 conditions
3/6/7). The completing token is never the one programmed in its own
completion batch: a flip is programmed when it **becomes head**, either
at submit-ahead or when the previous head completes.

- **CP-1:** `submit_with_head(FlipSubmit) -> Result<SubmitResult,
  FlipChainError>` with `SubmitResult { token: u64, became_head: bool }`;
  `became_head` is true only when the queue was empty at the successful
  submit. `submit()` stays the token-only wrapper for landed callers.
  The S3 seat programs a `became_head` flip immediately and acks it.
- **CP-2:** a completion batch is ordered `NotifyVsync`, terminal
  completions, the completing token's `Complete{Flipped}`, then one
  `ProgramFlip` for the next queued head when one exists. The
  completing token has no `ProgramFlip`; the next head's program is the
  only program-ahead signal.
- **Legacy submit (pre-adoption, option a):** `submit()` remains
  bit-identical to pre-CP main. It stages the token `Accepted` and its
  completion batch programs the completing token then completes
  (`ProgramFlip` then `Complete`), so the live kernel `note_flip` keeps
  completing exactly as on main until the KMD adoption. Only
  `submit_with_head` stages `Unprogrammed` and enters the ack-gated path;
  a source pin holds the kernel on `submit()` and forbids
  `submit_with_head`/`note_program_*` until the adoption commit flips it.
- **CP-3:** every token carries `ProgramState` (`Unprogrammed` default,
  `PendingAck`, `Accepted`); only `Accepted` permits
  `Complete{Flipped}`. A refusal is terminal immediately
  (`Complete{Cancelled}`), so there is no persistent `Refused` state. `note_program_accepted(token)` is legal for the
  current queued head in `Unprogrammed`/`PendingAck` (double ack and
  non-head answer `WrongState`). `note_program_refused(token, ts_ns)`
  is legal ONLY in the program-pending window (`Unprogrammed`/
  `PendingAck`); `ts_ns` 0 is invalid. From `Accepted` (or a terminal
  token) it returns `WrongState`, increments `program_state_invalid`,
  and changes nothing: the token stays accepted/queued, its next proven
  vblank may complete `Flipped` exactly once, and a post-Accepted
  failure takes the proof-shed/TDR path (accepted-at-drain retires
  `FailedHonest`). A legal refusal retires `Complete{Cancelled}`
  immediately, emits **no** `NotifyVsync`, settles following terminal
  heads, and emits the next head's `ProgramFlip` — deterministic,
  exactly-once, no wedge. `note_program_refused_into(token, ts_ns,
  &mut FlipChainBatch)` writes the same batch into caller-provided
  scratch (the kernel adoption uses its pool-resident scratch, so no
  776 B batch value lands on a kernel stack); the by-value wrapper
  delegates to it. Ack/refusal on a stopped/drained chain return
  `WrongState` (a terminal token), not `Stopped`. An event that reaches an
  unaccepted head sheds `NotifyVsync` only, keeps the token queued and
  counts `unacked_program_shed` (fail-closed). Drains retire
  unaccepted tokens `Cancelled` (never `FailedHonest`/`Flipped`);
  accepted queued-at-drain keeps `FailedHonest` (A8). Refusals count
  `program_refused`.
- **Ordering:** the C4/S1b seat calls `note_notifier_rearmed()` first on
  the Allow branch, then encodes/pushes, then calls
  `note_program_accepted` on success or `note_program_refused` on
  refusal. The notifier binding epoch (Pi-K2 seam) invalidates DPC
  entries captured under an older binding.

### G5-2 publisher/ack integration contract

**[A]** The pure `evo_publish_ack::EvoPublishAck` model composes the CP-3
`submit_with_head`, `note_program_accepted`, and `note_program_refused`
API with the publisher ordering required by the G5-5 contract. On the
Allow path the order is re-arm, publisher-owned Core and Window ring
append, Core PUT, Window PUT, bounded post-PUT GET sampling, FINISHED
record evidence, then `note_program_accepted`. The Core and Window
FINISHED records are decoded before the ack. `observe_finished_records`
requires a caller-owned `PresentCountEpoch` for the core record; a replay
or serial-older count holds the ack (deny-default), while the window
record stays FINISHED-only. In `kernel-wddm`, the persistent owner is
`VblankChainState::ack_count_epoch`, passed as `ack_count_epoch(state)`
through `publish_interlocked_pair` (which never mints or resets an epoch);
it is initialized/reset at lifecycle boundaries and deliberately not reset
per flip in `program_and_ack_head` (P1 remains open, and the publisher
stays unreachable while the seat is `None, None`). The two PUTs are adjacent
in the bounded trace: no GET, wait, or other operation may be inserted
between them. Ring append belongs to the publisher transaction; its
caller supplies encoded dword slices and cannot separately append
through this seam.

The model uses a numeric maximum of **8 GET reads per channel** for its
bounded sampler. This is a test-contract ceiling, not a hardware-derived
timing guarantee; the eventual publisher must pin its selected numeric
ceiling and refuse when that budget is exhausted. `PutUncertain` and
`HoldForQuiescence` remain unacked and unrefused: a possibly published
pair is not converted into either acceptance or cancellation. A
`NotPublished` result may use the CP-3 pre-accept refusal path. **[V]**
The `gate5_publish_ack_contract` integration test exercises both API
paths and the failure classifications. These assertions are offline
contract evidence only; there is no live publisher integration, VM, or
hardware verification.

**[V]** The CP path is pinned by `submit_reports_became_head`,
`two_queued_flips_program_next_head_only`,
`refused_first_flip_cancels_without_notify`,
`refused_after_accepted_rejected`,
`refused_after_cancel_rejected`, `ack_after_stop_is_wrong_state`,
`legacy_submit_matches_pre_cp_golden`,
`double_ack_and_non_head_ack_refused`, `ack_after_cancel_refused`,
`unacked_completion_sheds_notify_only`,
`drain_unaccepted_cancelled_accepted_failed_honest`, and
`program_state_transitions_fail_closed`, plus the adapted gate6,
gate6b, adversarial and fuzz harnesses, the G5-2
`gate5_publish_ack_contract` ack-order/uncertainty contract, and the
`no_kernel_cp_adoption_yet` source pin. `[V]`

**[A]** Presenter CP-ack adoption: `ScanoutPresenter::submit_present`
stages through `submit_with_head` and returns `ProgrammedFlip.became_head`
(no auto-ack); the caller/seat programs the head and calls
`ScanoutPresenter::note_program_accepted`, or refuses in the
program-pending window through `note_program_refused` (which returns the
`Complete{Cancelled}` + next-head `ProgramFlip` batch). A non-head token
is acked after the drain-batch `ProgramFlip` is consumed. The facade's
`on_vblank`/`drain_latch` no longer ack internally. Legacy `submit()`
Accepted staging is retained for pre-adoption presenter/sim compatibility
and is **still the live kernel path on this tree**:
`kernel-wddm/src/vblank_chain.rs:1004` (`note_flip`, S3) calls
`fc.submit(req)`, while the S4 `feed_flip_chain` (`:820-822`) only counts
`ProgramFlip` outcomes and does not program or ack the head. The
pre-adoption source pins (`no_kernel_cp_adoption_yet`,
`gate5_review.rs:1282`) enforce that no kernel file calls the ack APIs
yet. Removing the legacy path therefore requires the KMD S3/S4 adoption
to land first (kernel `submit_with_head` + caller-owned program/ack of
the head), then deleting the legacy flag/batch branch, making `submit()`
delegate to the ack-gated path (or removing it), replacing the legacy
golden, and adding the inverse "kernel never calls `submit()`" pin; the
caller census and sequencing will be recorded in the legacy-removal
design note once it lands. **[A]**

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

**[A]** S2 registration (Stage B plan section 8, branch
`wt/kmd-stageb-plan`; reconciled at `dfe3ac3`, proof/registration-ready
updates at `dedebda`/`d9bd451`/`820daa6`): the facade owns the
non-mutating half of the seat. `plan_registration_backing(alloc,
phys_base, backing_va, format)` derives the chain backing from a bound
`ScanoutAlloc`, pins `B8G8R8A8`, validates the physical base/range, and
rejects a zero or misaligned GMMU VA. `register_buffer` re-validates
pitch/frame/format, refuses an occupied/in-flight slot (`BufferInUse`),
duplicate VA/alloc/phys-range aliases (`AliasedBuffer`), and a
quarantined identity (`ProofPending` for same VA/alloc or overlapping
retired PA). `note_buffer_resident(true)` is called only after the
kernel's GMMU map and ISO ctxdma are live. `unregister_buffer` refuses
in-flight/on-screen slots, clears the session's latched address when it
named the buffer (forcing the source invisible), recomputes the
session-residency mirror, and returns a source-scoped
`ProofInvalidation { source_id, gpu_va, alloc_id, pa, size_bytes,
generation }`; same-VA reuse waits for
`note_proof_cleared(invalidation, ts_ns)`, and retraces stamped at or
before that fence are `StaleProof`. The fence and events share one
monotonic clock; a lost clear fails closed (the pending array is
`MAX_BUFFERS`, and the kernel teardown is its sole consumer). Kernel-side
`registration_ready` (C3 executor sole writer after steps 4-5, cleared
on teardown) gates the KMD submit predicate. Full teardown, format,
alias, and S1b text lives in
[`SCANOUT_SURFACE_MODEL.md`](SCANOUT_SURFACE_MODEL.md) ("S2
registration/residency contract"). **[A]**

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
drains close the gate until re-consult. S2 adds the registration
lifecycle (plan, register, resident, submit, latch, teardown, in-flight
and on-screen `BufferInUse` refusals), alias/format rejects, session
address clear + VA quarantine, the stale-retrace fence, occupied-slot
and PA-range/source-scoped certificate refusals, the full-array
fail-closed behaviour, and the last-buffer session residency drop. `[V]`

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
9. Kernel-side implementation of the S2 proof-clear certificate and
   `registration_ready` (the C3 executor's exact `note_source_address(0)`
   /snapshot publish/clear ordering and teardown write points) is
   UNVERIFIED until the C3b seat lands; the core model defines the
   required semantics only.

Open-source status for the UNVERIFIED items above: see
[OPEN_SOURCE_REFERENCES.md](OPEN_SOURCE_REFERENCES.md) rows 1–2, 12,
17–18 `[A]`.

## See also

- [`ACTIVATION_FAILURE_AUDIT.md`](ACTIVATION_FAILURE_AUDIT.md) — R1 root
  cause this model closes at the contract level. **[A]**
- [`SCANOUT_SURFACE_MODEL.md`](SCANOUT_SURFACE_MODEL.md) — session,
  residency, and ISO programming the latch outcome feeds. **[A]**
- [`PRESENT_MODEL.md`](PRESENT_MODEL.md) — blink rules and the presenter
  under the consumed vblank chain. **[A]**
- [`SCANOUT_KERNEL_WIRING_SPEC.md`](SCANOUT_KERNEL_WIRING_SPEC.md) — DDI
  wiring and the 5b hang discipline. **[A]**
