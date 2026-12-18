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
  become the primary binding. A candidate gate-5 readback is described
  in §6.3 as a **deny-by-default proposal only**: it is a live/hardware
  access, NOT approved, and must not be coded or scheduled without the
  orchestrator's explicit per-stage approval request to the user.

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

- Two serial baselines (OQ-W1 + G5-7 R2):
  - `last_flip_proof_count` (accepted): the `PRESENT_COUNT` of the last
    record that actually retired a flip (the chain accepted the retrace
    while a flip was pending). An equal record is a replay and sheds as
    `StaleNotifier`.
  - `last_observed_proof_count` (observed): the newest record seen while
    a flip was pending, including records later shed by the address,
    timestamp, or storm gates. A retry of the newest observed record is
    **fresh** (a shed must not burn the only proof); a count serial-older
    than it (distance ≥ 128) is stale. Advancing the observed baseline on
    sheds also keeps a >127 run of shed-but-genuine counts from making
    the next genuine proof look older.
- Gate order in `hardware_vblank_inner`: head/source → notifier
  `Finished` → (when pending) two-baseline freshness → address →
  timestamp → storm. Stale/invalid evidence is refused **before any
  counter advances or flip is consumed**. The accepted baseline moves
  only after the retrace passes every gate and the presenter accepts it;
  a shed leaves it unchanged and advances only the observed baseline.
  In the kernel path the `FlipChain` retires the flip after that
  acceptance (the chain's presenter is empty), so acceptance — not a
  local `CompleteFlip` — is the proof-consumption point.
- Both baselines are cleared by the new `note_notifier_rearmed()`
  (G5-7 R1: the S1b per-flip re-arm may restart `PRESENT_COUNT` at 0)
  and by `arm_head`; `disarm` alone preserves them. The pending
  override, the timestamp anchor, and the completed fence survive a
  re-arm.
- No pending flip: the count is not consulted and neither baseline
  moves. Idle retraces may reuse the last `Finished` record for the
  `CRTC_VSYNC` notify; a per-retrace freshness rule would starve DWM's
  vblank waits between presents.
- `presenter_has_pending_flip()` is **fail-closed by default**: unless a
  caller explicitly claims idle (`set_flip_retire_pending(false)`), the
  serial rule applies. The pure model claims its exact `Pending` state
  before every proof; the kernel seat claims
  `FlipChain::head_queued()` on every publish/replay. An unset feed
  (half-landed or regressed stack) therefore applies the serial rule
  and sheds replayed records instead of admitting them for a real
  queued flip — the KMD lead's defense-in-depth condition. This API is
  additive and source-compatible with the C1/C2 seats.

### 4.2 Serial order, wrap, and shed retry

`proof_count_fresh(count, accepted, observed)` (`vblank_notify_model.rs`,
`pub(crate)`; reused by `flip_completion_model`): a count equal to the
**accepted** record is stale (replay); otherwise it is fresh when it is
within the forward serial window of the **observed** record (distance
< 128, including 0 = a retry of the newest observed/shed record).
Distance ≥ 128 from the observed record is stale. 255 → 0 is a forward
step of 1. `None` accepts the first record of an epoch. Pinned by
`proof_count_fresh_rejects_replay_and_older_accepts_retry_and_wrap`,
`shed_retry_does_not_burn_the_proof_r2`,
`storm_shed_retry_does_not_burn_the_proof_r2`,
`notifier_rearm_resets_the_proof_epoch_r1`,
`rearm_starts_a_new_proof_epoch_and_wrap_is_forward`.

### 4.3 ISR pre-filter equivalence

`ProofSnapshot` gains `notifier_count_fresh: bool` and
`flip_retire_pending: bool`; `ProofSeqlock` publishes/reads both.
`isr_admit` mirrors the chain: after `notifier_finished`, a
`flip_retire_pending && !notifier_count_fresh` retrace sheds as
`IsrShed::StaleNotifier`. An unset feed publishes
`flip_retire_pending = true` (fail-closed). Admission is still not
completion: the DPC
replay is the sole authority and consumes the record. A republish after
each accepted completion keeps the pre-filter tight; without it the
ISR may over-admit and the DPC sheds it as a counted divergence
(fail-closed, never a false completion).

### 4.4 Model alignment

`flip_completion_model::proof_is_fresh` is flip-scoped identically and
now uses the same two baselines: `last_seen_count` (observed, advances
on fresh records including chain sheds) and `last_accepted_count`
(advances only when the chain plan retires a flip). Before every proof
the model claims its exact state to the chain
(`set_flip_retire_pending(has_pending_flip())`), so the chain's
fail-closed default never applies to the model. `note_notifier_rearmed()`
clears both model baselines. The A1 counterexample
(`stale_finished_notifier_must_not_authorize_a_second_flip`) still
passes; the R2 shed-retry tests (`shed_retry_same_record_completes_r2`)
and the two-queued-flip interleave pass; idle retraces with a reused
record are not stale-shed in the model, matching the chain's
explicit-idle path. The
fuzz shadows (`fuzz_flip_completion`, `fuzz_isr_handoff`) were updated
to the same rule and stay green.

### 4.5 Code map

| File | Change |
|---|---|
| `src/nvidia/src/gpu/display/vblank_notify_model.rs` | `ChainError::StaleNotifier`, `proof_count_fresh` (two baselines), `last_flip_proof_count`/`last_observed_proof_count`, `set_flip_retire_pending`, `note_notifier_rearmed` (R1), scoped gate in `hardware_vblank_inner`, `ProofSnapshot` fields + docs; `PresentCountEpoch` (`new`/`admit`/`note_accepted`/`note_rearmed`, `proof_count_fresh` stays `pub(crate)`) |
| `src/nvidia/src/gpu/display/evo_publish_ack.rs` | `observe_finished_records` requires caller-owned `&mut PresentCountEpoch`; core `PRESENT_COUNT` admit/note_accepted, stale/malformed/pending hold; window `Finished`-only |
| `kernel-wddm/src/vblank_chain.rs` | `VblankChainState::ack_count_epoch` owner field; initialized in `init_in_place`, reset on `clear_readiness`, successful `arm_head`, `note_notifier_binding`, not in `program_and_ack_head`; `ack_count_epoch(state)` accessor |
| `kernel-wddm/src/g5b_publish.rs`, `kernel-wddm/src/flip_program.rs` | `publish_interlocked_pair` takes required `&mut PresentCountEpoch` and passes it to `observe_finished_records` (never mints/resets); seat passes `ack_count_epoch(state)`; `call_program_seat` stays `None, None` |
| `src/nvidia/src/gpu/display/isr_handoff_model.rs` | `IsrShed::StaleNotifier`, `isr_admit` mirror, `ProofSeqlock` fields |
| `src/nvidia/src/gpu/display/flip_completion_model.rs` | shared `proof_count_fresh`, flip-scoped `proof_is_fresh` with observed/accepted baselines, `note_notifier_rearmed`, tracker reset on `arm_head` |
| `src/nvidia/src/gpu/display/vblank_notify_model/tests.rs` | rule/wrap, shed-retry (R2), storm-retry, re-arm (R1), kernel-override, steady-state, `PresentCountEpoch` admit/replay/distance/wrap/re-arm tests |
| `src/nvidia/src/gpu/display/evo_publish_ack/tests.rs` | replay hold/never-ack, forward wrap, serial-older hold, re-arm new-epoch tests |
| `src/nvidia/src/gpu/display/flip_completion_model/tests.rs` | shed-retry, model re-arm, two-queued-flip interleave with a shed, >127 observed gap |
| `src/nvidia/src/gpu/display/isr_handoff_model/tests.rs` | snapshot literals + `StaleNotifier` admission case |
| `src/nvidia/tests/flip_adversarial.rs` | un-ignored chain-level counterexample + guard |
| `src/nvidia/tests/fuzz_flip_completion.rs`, `fuzz_isr_handoff.rs`, `flip_fold_seqlock.rs` | two-baseline shadow, advancing/replayed records, snapshot fields |
| `src/nvidia/tests/fuzz_flip_mutation_pins.rs` | explicit idle claim for the latch coherence producer |
| `src/nvidia/tests/fuzz_evo_publish_ack.rs` | shared-epoch replay test `epoch_replay_never_acks_twice` |
| `tests/parity/test_flip5_c4_push.py`, `tests/parity/test_flip_program_seat.py` | epoch passthrough/no-mint/no-rearm/seat-arg/reset-site pins + `m_kmd_*` mutants |

### 4.6 Ack-path consumption (`PRESENT_COUNT` epoch)

The CP-3 ack path applies the same two-baseline rule to the core-channel
record: `evo_publish_ack::observe_finished_records` requires a caller-owned
`&mut PresentCountEpoch` (defined beside `proof_count_fresh` in
`vblank_notify_model.rs`: `new`, `admit`, `note_accepted`, `note_rearmed`)
and holds on a replayed (`accepted`-equal) or serial-older (distance >= 128)
core `PRESENT_COUNT` after both records decode `Finished`. The window record
stays `Finished`-only: no open source proves the two channels share a count
sequence, so no second epoch or pair-equality check is assumed. A stale
acknowledgement produces `HoldForQuiescence` (`Held` in the kernel), never
`Accepted` or a CP-3 refusal, and adds no stale-ack counter or klog site.
`proof_count_fresh` remains `pub(crate)`.

Kernel owner: `VblankChainState::ack_count_epoch: PresentCountEpoch` in
`kernel-wddm/src/vblank_chain.rs`. It is initialized in `init_in_place`
immediately after the `readiness` write, reset by `clear_readiness`,
successful `arm_head`, and `note_notifier_binding` (double reset on
stop/unbind is allowed), and deliberately NOT reset by
`program_and_ack_head`. `g5b_publish::publish_interlocked_pair` takes a
required `&mut PresentCountEpoch` and passes the caller epoch to
`observe_finished_records`; it never mints a fresh epoch or calls
`epoch.note_rearmed`. `flip_program::program_allow_path` passes
`ack_count_epoch(state)`.

P1 stays OPEN and probe-required: if hardware restarts `PRESENT_COUNT` at
0 across a re-arm, a genuine record holds (fail-closed); clearing only the
observed baseline is deliberately not done. `call_program_seat` remains
`None, None`, with no S2 caller and no opt-in; the publisher stays
unreachable and B1 remains open.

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
precedent, `evo_notifier.rs:126-134`), call the chain's new
`note_notifier_rearmed()` (G5-7 R1: clears both serial baselines while
keeping the pending override, timestamp anchor, and fence), and sample
the record per retrace (the wiring spec §3 already prescribes a DIRQL
read of the 16-byte record). That protocol alone is the open-code-proven
binding. The count rule is the software sequence that additionally
rejects a replayed *snapshot*; keep both: re-arm + resample is the
primary defence, the count gate is the secondary. If open sources later
show that `PRESENT_COUNT` survives a re-arm, `note_notifier_rearmed()`
can be a no-op; until then it is the conservative call.

### 6.2 Wiring the scoped rule into `vblank_chain` (additive, no C1/C2 conflict)

Current anchors (`kernel-wddm/src/vblank_chain.rs`, main `6c16ec5`):

| Hook | Anchor | Required action |
|---|---|---|
| `publish()` | `:375` | **Refresh the override BEFORE `proof_snapshot`** (single source): `state.chain.set_flip_retire_pending(state.flip_chain.as_ref().is_some_and(\|fc\| fc.head_queued()))`, then build the snapshot; it carries the same value (`ProofSnapshot.flip_retire_pending`). Do not overwrite the field after the snapshot (adopted `0a50259` order). The belt-and-braces `notifier_count_fresh = false` when `!notifier_valid` is not in the adoption and is harmless (`publish` forces `notifier_finished = false` and `isr_admit` checks it first). |
| `drain_one()` | `:683` | Refresh the override per entry with the live `fc.head_queued()` (like the address refresh) so a flip completed earlier in the drain moves the expectation |
| `note_flip()` / S3 Present seat | `:931`, `dxgk_ddi_present:4727` | After a successful `note_flip`, set the override true and republish; a refused submit leaves it unchanged |
| `note_notifier_snapshot()` / S1b | `:1102`, `dxgk_ddi_commit_vid_pn:3227` | Re-arm per §6.1: call `chain.note_notifier_rearmed()` before each flip's UPDATE kick, resample, republish after every sample and after each accepted completion |
| DPC accept / `flip_chain.on_hardware_vblank` | `drain_one` outcome | Republish after the flip-chain batch so the ISR pre-filter sees the new baseline and `head_queued()` |

No change to the C1 arm block or C2 disarm block is required by the
core rule itself; the override is an additive input. The KMD lead and
G5-5 should agree the exact publish points (the same-line risk is low:
this change touches no kernel file). The binding generation and the
readiness/clear struct are specified in
[`PROOF_READINESS_SEAM.md`](PROOF_READINESS_SEAM.md).

**Landing gate / fail-closed default (KMD lead condition, confirmed).**
An unset feed is fail-closed: `presenter_has_pending_flip()` returns
`true`, so the serial rule applies and a replayed `Finished` sheds
(`StaleNotifier`) instead of authorizing a real queued flip. Only an
explicit `set_flip_retire_pending(false)` claims idle reuse. A
half-landed or regressed stack therefore cannot admit a stale record
for a real flip; the cost is that without the exact feed, vblank
notifications may stop after the first same-count retrace (fail-closed,
not a false completion). The same-stack rule still stands: ship the
core and the feed (S1b/S3: `note_flip` sets pending true,
`drain_one` refreshes it from `fc.head_queued()` before replay,
completion republish clears it) as one stack, or land the feed first.
The KMD lead's mutation pin (drop the feed => source needle red) is the
enforcement, and the feed restores idle reuse by claiming false.

### 6.3 Counters, klog, audits

- The chain and ISR now have a named stale shed
  (`ChainError::StaleNotifier` / `IsrShed::StaleNotifier`). Add a
  shrink-only-safe klog/atomic counter at the DPC replay rejection site
  (the existing `divergence` counter already captures the DPC side; an
  explicit `stale_notifier_shed` makes the probe readable). A
  `StaleNotifier` shed mints no latch token and must never wedge the
  queue (`accept_proven_vblank` already treats any `ChainError` as
  "mint nothing").
- No new notify site is added; `tools/audit_synthetic_events.py` and
  `tools/synthetic_events_baseline.json` are untouched (shrink-only
  rule preserved). `docs/SYNTHETIC_EVENTS_AUDIT.md` needs no
  regeneration.
- **Candidate probe — NOT APPROVED, deny-by-default (specification
  only; do not code or schedule).** A future gate-5/live probe could
  read the record after two consecutive UPDATE completions and record
  `PRESENT_COUNT`, `STATUS`, timestamp (twice). Expected under this
  design: the count advances; if it does not, file the finding and
  promote §6.1 as the sole binding (the count gate then sheds every
  second flip — fail-closed, bounded by TDR → `FailedHonest`, never a
  fake completion). This is a hardware access at the gate-5/live
  level: it requires the orchestrator's explicit per-stage approval
  request to the user with an exact description before any code,
  scheduling, or execution. Until then it is documentation only.

### 6.4 ISR capture vs DPC replay (G5-5 wiring notes)

- `flip_retire_pending` is part of the **ISR-captured**
  `ProofSnapshot` (published under `state_lock` before the ISR reads
  it). Do not recompute it at DPC time for the admission decision: a
  flip queued between capture and drain must not retroactively change
  what the ISR admitted. The DPC replay is a separate, later proof:
  `drain_one` refreshes the chain's override from the live
  `fc.head_queued()` per entry (like the A2 address refresh), so the
  authoritative replay proves the head as it is at replay time; a
  mismatch is the existing counted divergence, never a false
  completion.
- The kernel must call `set_flip_retire_pending(FlipChain::head_queued())`
  before the proven call on both the capture/publish path and the
  reject path; a `StaleNotifier` shed is counted and mints nothing. It
  must not wedge the queue: the flip stays pending and is bounded by
  TDR/stop drains.

## 7. Residual / UNVERIFIED register

**Open-source status for these residuals: see [OPEN_SOURCE_REFERENCES.md](OPEN_SOURCE_REFERENCES.md) rows 1–3 `[A]`.**

1. **Hardware `PRESENT_COUNT` production rule** — UNVERIFIED (§2.2).
   The candidate probe in §6.3 is a deny-by-default proposal only (not
   approved, not coded, not scheduled). The rule is `[D]` until then.
2. **Wrap/reset semantics across a re-arm/mode change** — the S1b
   per-flip re-arm calls `note_notifier_rearmed()`, which clears both
   serial baselines while keeping the pending override; `arm_head`
   clears them for a new source epoch. If the hardware instead
   continues the count, the first proof of the epoch is still accepted
   (baseline `None`). No false completion either way; a stale record
   could be accepted for the first flip of an epoch if the record
   survived the re-arm — §6.1's reset-before-update closes that (the
   record would be `NOT_BEGUN`). If open sources later prove the count
   survives re-arm, the hook can be a no-op.
3. **Torn header reads** — `PRESENT_COUNT` shares dword 0 with
   `STATUS`; a torn read can pair `Finished` with an old count. Decode
   checks and timestamp monotonicity remain the backstops; the count
   gate rejects the replay, not a torn-but-newer header (no open
   evidence of such a combination; `[A]`).
4. **Kernel path not yet fed** — until S1b/S3 publish the override,
   the unset default is fail-closed: the serial rule applies and a
   replayed record sheds, so no stale completion can be admitted for a
   real flip. Without the exact pending feed, idle retraces may be
   treated as flip-retiring and vblank notifications may stop after the
   first same-count retrace; the same-stack feed restores idle reuse by
   claiming false. This ticket closes the core-model/authority path;
   C1/C2 wiring is the KMD lead's.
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
