# OQ-W1 — stale `Finished` notifier proof: evaluation and core tightening

**Status: core tightening implemented `[A]`/`[D]`/`[V]`; the kernel
seat that feeds it is still UNWIRED (`kernel-wddm` is owned by the KMD
lead; §6 is the seat spec). No VM (`[VM]`) or hardware (`[H]`)
evidence exists for the notifier's `PRESENT_COUNT` production rule —
that is the one assumption this tightening adds. Clean-room: open
sources only (`NVIDIA/open-gpu-kernel-modules`, `linux-nouveau`, this
repository); no proprietary NVIDIA code consulted.**

Ticket: KMD lead's OQ-W1 note (`wt/kmd-stageb-plan e4eaf1e`,
`docs/OQ_W1_NOTIFIER_SNAPSHOT.md` in that worktree) plus the
orchestrator's follow-up. Baseline: `main 6c16ec5`. No `kernel-wddm`
file is modified by this change.

## 1. Question and verdict

The KMD note pins *which* physical record S1b must sample (the
core-channel EVO UPDATE completion notifier) and flags one residual:
`VblankNotifyChain::hardware_vblank_inner` checks only `Finished`,
the expected address, and timestamp monotonicity; it never compares
the record's `PRESENT_COUNT`. A repeated `Finished` snapshot can
therefore authorize a later flip.

Verdict:

- **The residual is real at the chain**, which is the KMD's completion
  authority. The address the gate compares is the software-tracked
  expectation (the ISR-latched "address" admitted into the handoff ring
  is `snap.expected_address`), not a hardware readback tying the record
  to *that* flip's UPDATE. A later flip at a different address still
  passes the address check. The landed A1 gate
  (`flip_completion_model::proof_is_fresh`) closed this only for
  callers that go through the model; the KMD DPC calls the chain
  directly.
- **The minimal tightening is a flip-scoped one-shot count binding in
  the chain**: a retrace that would latch/retire a queued flip must
  carry a `Finished` record whose `PRESENT_COUNT` is strictly newer
  (RFC-1982 u8 serial order) than the newest count consumed while a
  flip was pending. Retraces with nothing to retire may reuse the last
  record, so enabled `CRTC_VSYNC` keeps flowing between updates.
  Implemented and pinned by an un-ignored counterexample.
- **`PRESENT_COUNT`'s hardware production rule is not proved by any
  open source surveyed** (§2.2). If the hardware does not advance it as
  assumed, the gate fails closed (`StaleNotifier`, no completion) —
  never a fake completion — and S1b's arm/resample protocol (§6) must
  become the primary binding. This is the first gate-5 readback to
  probe (two consecutive `FINISHED` records after two UPDATEs).

## 2. What the open record actually guarantees

### 2.1 Layout, arm/reset, and the open-code staleness defense

- 16-byte record. Dword 0: `PRESENT_COUNT` 7:0, `FIELD` bit 8,
  `FLIP_TYPE` bit 9, `STATUS` 31:30 (0 `NOT_BEGUN`, 1 `BEGUN`,
  2 `FINISHED`). Dwords 2/3: `TIMESTAMP_LO`/`TIMESTAMP_HI`.
  `clc67d.h:34-54`; `clca7d.h` is identical.
- NVKMS writes the status/timestamp words when it arms or resets a
  notifier (`nvkms-sync.c:77-109`) and parses the same four words
  (`nvkms-sync.c:111-140`). It never writes `PRESENT_COUNT`.
- NVKMS's headsurface flip-done predicate reads the *previous* slot
  and asks for `BEGUN` (`nvkms-headsurface.c:1902-1919`,
  `:1994-2004`). Nouveau's core-channel wait resets the record to
  `NOT_BEGUN` (`corec37d.c:94-100`) and polls `FINISHED`
  (`corec37d.c:82-92`).
- Consequence: the open-code-proven stale defense is the
  **reset-before-update protocol** — software resets the record, the
  hardware transitions it to `FINISHED` for *that* update. It is not a
  counter comparison.

### 2.2 `PRESENT_COUNT` has no proved producer or consumer

- `nvkms-sync.c:133` parses the field into
  `nvKmsParsedNotifier::presentCount`, and no open consumer compares it
  anywhere in the surveyed tree (a full-tree grep finds only the struct
  field and this assignment).
- The header names the field, but no open source states what value the
  hardware writes, whether it advances per interlocked UPDATE (and by
  how much), wraps at 8 bits, or resets when the record is re-armed.
- This corrects the OQ-W1 note's sentence "NVKMS sync uses it to reject
  stale records": the surveyed open tree parses the field but does not
  use it. `[A]`
- The hardware production rule is **UNVERIFIED**; it is also the open
  question already recorded in `FLIP_CHAIN_ADVERSARIAL_REVIEW.md`
  ("Open questions"). Using the field as a proof sequence is therefore
  a design choice `[D]`, chosen because it is the only in-record
  sequence that can distinguish a replayed snapshot; it stays
  fail-closed if the assumption is wrong.

## 3. The residual, exactly

Sequence on the pre-fix chain (`vblank_notify_model.rs`,
`hardware_vblank_inner`):

1. Flip A (`present_id 1`, VA0) is queued in the chain's presenter.
2. Retrace 1 carries the UPDATE-A record: `Finished`, `present_count 7`,
   timestamp 100, latched address VA0. `Finished` + address + ts pass;
   A retires and the plan emits `CompleteFlip{1, VA0}`.
3. Flip B (`present_id 2`, VA1) is queued. Its EVO UPDATE has not
   completed, so the record is still the *old* `Finished` count-7
   snapshot (the KMD's S1b seat currently refreshes only at commit; the
   record is not re-armed for B).
4. Retrace 2 arrives with the same words, timestamp 200, latched
   address VA1. `Finished` passes; `VA1 == expected_latch_address()`
   passes because the expectation itself is the queued head's address;
   `200 > 100` passes. B retires on A's UPDATE proof. The address check
   cannot help: a two-buffer A→B→A chain repeats addresses, and the
   latch address is software bookkeeping, not a hardware readback.

Proven by the counterexample (now un-ignored):
`src/nvidia/tests/flip_adversarial.rs`
`stale_finished_record_must_not_authorize_a_later_flip_at_the_chain`.
The companion guard
`completed_record_still_notifies_retraces_with_nothing_pending` pins
the steady state (same record still notifies when nothing is queued).

## 4. The implemented tightening (core)

### 4.1 Rule

In `VblankNotifyChain`:

- New `last_flip_proof_count: Option<u8>`: the newest `PRESENT_COUNT`
  consumed while a flip was pending. Cleared by `arm_head` (a re-armed
  head starts a new proof epoch); `disarm` alone preserves it.
- In `hardware_vblank_inner`, after the notifier decodes `Finished`:
  if a flip is pending (`presenter_has_pending_flip()`), the count must
  be RFC-1982-newer than `last_flip_proof_count`, else the retrace is
  refused with the new `ChainError::StaleNotifier` **before any counter
  advances or flip is consumed**. A fresh count is recorded immediately
  (A1 discipline): even if a later gate (address, timestamp, storm)
  sheds the retrace, the advance is kept, so a >127 run of
  shed-but-genuine counts cannot make the next genuine proof look
  older (false stale). This mirrors `proof_is_fresh`'s landed
  behaviour.
- If no flip is pending, the count is not consulted and the baseline is
  not moved: idle retraces may reuse the last `Finished` record for the
  `CRTC_VSYNC` notify. A per-retrace freshness rule would starve
  DWM's vblank waits between presents.
- `presenter_has_pending_flip()` is the chain's presenter queue for the
  pure model, or the additive kernel override
  `set_flip_retire_pending(bool)`. The KMD seat must feed it from
  `FlipChain::head_queued()`; without that feed the kernel path's
  flips live only in `FlipChain` and the chain sees "nothing pending"
  (§6.2). This API is additive and source-compatible with the C1/C2
  seats.

### 4.2 Serial order and wrap

`count_is_newer(count, reference)` (`vblank_notify_model.rs`,
`pub(crate)`; reused by `flip_completion_model`): wrapping distance
1..=127 is newer, 0 is an exact replay, 128..=255 is older (the
`fence_tracker` idiom). 255 → 0 is a forward step of 1. `None` accepts
the first record of an epoch. Pinned by
`count_serial_order_rejects_replay_and_older_accepts_wrap`,
`rearm_starts_a_new_proof_epoch_and_wrap_is_forward`.

### 4.3 ISR pre-filter equivalence

`ProofSnapshot` gains `notifier_count_fresh: bool` and
`flip_retire_pending: bool`; `ProofSeqlock` publishes/reads both.
`isr_admit` mirrors the chain: after `notifier_finished`, a
`flip_retire_pending && !notifier_count_fresh` retrace sheds as
`IsrShed::StaleNotifier`. Admission is still not completion: the DPC
replay is the sole authority and consumes the record. A republish after
each accepted completion keeps the pre-filter tight; without it the
ISR may over-admit and the DPC sheds it as a counted divergence
(fail-closed, never a false completion).

### 4.4 Model alignment

`flip_completion_model::proof_is_fresh` was already the A1 gate; it is
now flip-scoped identically: it runs only when a `Pending` flip would
latch/retire, and its tracker clears on `arm_head`. The A1
counterexample (`stale_finished_notifier_must_not_authorize_a_second_flip`)
still passes; idle retraces with a reused record are no longer
stale-shed in the model, matching the chain. The fuzz shadows
(`fuzz_flip_completion`, `fuzz_isr_handoff`) were updated to the same
rule and stay green.

### 4.5 Code map

| File | Change |
|---|---|
| `src/nvidia/src/gpu/display/vblank_notify_model.rs` | `ChainError::StaleNotifier`, `count_is_newer`, `last_flip_proof_count`, `set_flip_retire_pending`, scoped gate in `hardware_vblank_inner`, `ProofSnapshot` fields + docs |
| `src/nvidia/src/gpu/display/isr_handoff_model.rs` | `IsrShed::StaleNotifier`, `isr_admit` mirror, `ProofSeqlock` fields |
| `src/nvidia/src/gpu/display/flip_completion_model.rs` | shared helper, flip-scoped `proof_is_fresh`, tracker reset on `arm_head` |
| `src/nvidia/src/gpu/display/vblank_notify_model/tests.rs` | rule, wrap, re-arm, kernel-override, steady-state tests |
| `src/nvidia/src/gpu/display/isr_handoff_model/tests.rs` | snapshot literals + `StaleNotifier` admission case |
| `src/nvidia/tests/flip_adversarial.rs` | un-ignored chain-level counterexample + guard |
| `src/nvidia/tests/fuzz_flip_completion.rs`, `fuzz_isr_handoff.rs`, `flip_fold_seqlock.rs` | scoped shadow, advancing/replayed records, snapshot fields |

## 5. Alternatives considered (and why not)

- **Per-retrace freshness (require every retrace to carry a newer
  count)**: starves `CRTC_VSYNC` whenever no new UPDATE has completed
  since the last flip. The record does not advance per retrace, so a
  static desktop (no presents) would lose its vblank notifications —
  the exact DWM-hang class this project is fixing. Rejected; the guard
  test pins the desired steady state.
- **Record timestamp > arm-time stamp**: requires a common clock
  between the notifier's device timestamp and the retrace's QPC counts.
  No open source proves the conversion or the hardware's timestamp
  write points; NVKMS's software `BEGUN` timestamp is not a device
  completion clock. `[A]` UNVERIFIED; rejected for now.
- **Clear the snapshot when a flip is queued**: the KMD would then shed
  every retrace until S1b resamples, and the record is not re-armed by
  the pure chain. This is effectively the S1b arm/resample protocol
  (§6.1), which belongs in the kernel seat, not a silent core reset.
- **Address binding only**: rejected in §3; the address is the
  software expectation, and two-buffer chains repeat addresses.

## 6. KMD seat requirements (C1/C2 coordination; nothing edited here)

### 6.1 S1b arm/resample protocol (the open-code-proven fallback)

The seat must make `Finished` belong to the current UPDATE: reset the
notifier record before submitting each flip's UPDATE (`arm_notifier`
precedent, `evo_notifier.rs:126-134`) and sample the record per retrace
(the wiring spec §3 already prescribes a DIRQL read of the 16-byte
record). That protocol alone is the open-code-proven binding. The
count rule is the software sequence that additionally rejects a
replayed *snapshot*; keep both: re-arm + resample is the primary
defence, the count gate is the secondary.

### 6.2 Wiring the scoped rule into `vblank_chain` (additive, no C1/C2 conflict)

Current anchors (`kernel-wddm/src/vblank_chain.rs`, main `6c16ec5`):

| Hook | Anchor | Required action |
|---|---|---|
| `publish()` | `:375` | After `proof_snapshot`, set `snap.flip_retire_pending = state.flip_chain.as_ref().is_some_and(\|fc\| fc.head_queued())` and `state.chain.set_flip_retire_pending(...)` before publishing; also force `snap.notifier_count_fresh = false` when `!state.notifier_valid` (belt and braces; `isr_admit` checks `notifier_finished` first) |
| `drain_one()` | `:683` | Refresh the override per entry with the live `fc.head_queued()` (like the address refresh) so a flip completed earlier in the drain moves the expectation |
| `note_flip()` / S3 Present seat | `:931`, `dxgk_ddi_present:4727` | After a successful `note_flip`, set the override true and republish; a refused submit leaves it unchanged |
| `note_notifier_snapshot()` / S1b | `:1102`, `dxgk_ddi_commit_vid_pn:3227` | Resample/re-arm per §6.1; republish after every sample and after each accepted completion |
| DPC accept / `flip_chain.on_hardware_vblank` | `drain_one` outcome | Republish after the flip-chain batch so the ISR pre-filter sees the new baseline and `head_queued()` |

No change to the C1 arm block or C2 disarm block is required by the
core rule itself; the override is an additive input. The KMD lead and
G5-5 should agree the exact publish points (the same-line risk is low:
this change touches no kernel file).

### 6.3 Counters, klog, audits

- The chain and ISR now have a named stale shed
  (`ChainError::StaleNotifier` / `IsrShed::StaleNotifier`). Add a
  shrink-only-safe klog/atomic counter at the DPC replay rejection site
  (the existing `divergence` counter already captures the DPC side; an
  explicit `stale_notifier_shed` makes the probe readable).
- No new notify site is added; `tools/audit_synthetic_events.py` and
  `tools/synthetic_events_baseline.json` are untouched (shrink-only
  rule preserved). `docs/SYNTHETIC_EVENTS_AUDIT.md` needs no
  regeneration.
- Gate-5 probe (read-only, VM): after two consecutive UPDATE
  completions, read the record twice and record
  `PRESENT_COUNT`, `STATUS`, timestamp. Expected under this design: the
  count advances; if it does not, file the finding and promote §6.1 as
  the sole binding (the count gate then sheds every second flip —
  fail-closed, bounded by TDR → `FailedHonest`, never a fake
  completion).

## 7. Residual / UNVERIFIED register

1. **Hardware `PRESENT_COUNT` production rule** — UNVERIFIED (§2.2).
   Probe in §6.3. The rule is `[D]` until then.
2. **Wrap/reset semantics across a re-arm/mode change** — the chain
   clears the baseline on `arm_head` so a reset count is accepted as a
   new epoch; if the hardware instead continues the count, the first
   proof of the epoch is still accepted (baseline `None`). No false
   completion either way; a stale record could be accepted for the
   first flip of an epoch if the record survived the re-arm — §6.1's
   reset-before-update closes that (the record would be `NOT_BEGUN`).
3. **Torn header reads** — `PRESENT_COUNT` shares dword 0 with
   `STATUS`; a torn read can pair `Finished` with an old count. Decode
   checks and timestamp monotonicity remain the backstops; the count
   gate rejects the replay, not a torn-but-newer header (no open
   evidence of such a combination; `[A]`).
4. **Kernel path not yet fed** — until S1b/S3 publish the override,
   the chain's presenter queue is empty in the KMD, so the kernel path
   behaves as before (the residual remains for it). This ticket closes
   the core-model/authority path; C1/C2 wiring is the KMD lead's.
5. **Multi-source/multi-head** — the count baseline is per chain
   (single source, one armed head). A future multi-source miniport
   needs a baseline per source/record; not modelled here.
6. **Model vs chain class independence** — the layout is identical for
   core/window and C67/Ca7 classes (`evo_notifier.rs:10-28`); the count
   rule is class-independent like the decode. No per-class count
   semantics are claimed.

## 8. Evidence and repro

`[V]` host tests (no VM, no hardware):

```sh
cargo test -p nv-win-core --lib \
  gpu::display::vblank_notify_model::tests \
  gpu::display::flip_completion_model::tests \
  gpu::display::isr_handoff_model::tests
cargo test -p nv-win-core --test flip_adversarial
cargo test -p nv-win-core --test fuzz_flip_completion
cargo test -p nv-win-core --test fuzz_isr_handoff
```

The counterexample fails on the pre-fix tree (`StaleNotifier` absent;
flip 2 completes) and passes with the binding. The guard
(`completed_record_still_notifies_retraces_with_nothing_pending`)
passes both before and after, pinning the steady state.

## 9. Coordination

- KMD lead (`016dbb2f-0053-4e28-a530-32883f64e793`) and G5-5
  (`mcp:c08627ea-9233-4e8c-86e9-cd8703f9aed2`): the core change is
  additive (`ChainError`/`IsrShed` variant, two `ProofSnapshot` fields,
  one chain setter). The C1 arm and C2 disarm bodies do not need to
  change; §6.2 lists the publish/override points for the Stage-B
  seats. If G5-5's token-gated latch later carries the notifier
  sequence directly, this count binding remains the chain-side proof.
- G5-7: this doc + the tests are the review surface. The counterexample
  is un-ignored in the fix commit, matching the A1 flow.
