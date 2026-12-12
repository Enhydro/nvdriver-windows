# Proof readiness seam and notifier binding epoch (C4)

**Status: core implemented `[A]`/`[D]`/`[V]`; the KMD adoption calls are
listed in §3 and are NOT applied here (no `kernel-wddm` edits). No VM
(`[VM]`) or hardware (`[H]`) evidence. Clean-room: this repo and the
public open sources only.**

Baseline: `wt/pik2-seam` off `wt/pik2-vblank cd15484` (which carries
the OQ-W1 R1/R2 fixes and the fail-closed unknown-pending default). This
seam closes the bounded stale-retrace window found in the C4 review and
moves the readiness/clear bits out of the kernel crate, which cannot
host-test (E0152). Related: `docs/OQ_W1_STALE_NOTIFIER_PROOF.md`,
`docs/FLIP_COMPLETION_CONTRACT.md`, plan s11 (`wt/kmd-s2`).

## 1. Why

Two gaps remained after OQ-W1:

1. **In-flight admit after a binding change.** The ISR admits a retrace
   from a published `ProofSnapshot` at DIRQL; the DPC replays it later
   under the lock. If the notifier binding changes in between (bind,
   **same-PA rebind**, unbind), the queued entry still described the old
   binding. Without a generation, the DPC cannot tell.
2. **Readiness/clear bits live in the kernel.** `program_flip_ready`,
   `registration_ready`, the notifier valid/words state, and the
   stop/TDR/restart clears were only source-pinned in `kernel-wddm/src`,
   which the host cannot behavior-test. A missed clear or a partial
   clear is a silent proof-path bug.

## 2. Notifier binding epoch (core)

`VblankNotifyChain` owns a nonzero generation:

- `note_notifier_bound() -> u32` — bind and **every same-PA rebind**
  (the class/PA may be identical; the record/base identity changed).
  Bumps the epoch (wraps 0 to 1; 0 is reserved for unbound), clears
  both OQ-W1 serial baselines via `note_notifier_rearmed()`, and keeps
  the pending override, timestamp anchor, and completed fence.
- `note_notifier_unbound()` — epoch 0, baselines cleared. The published
  snapshot then fails `isr_admit` (fail-closed).
- `notifier_binding_epoch() -> u32` — current value (0 = unbound).
- `note_notifier_rearmed()` (per-flip R1) does **not** change the
  epoch: the binding is unchanged, only the record was re-armed. This
  keeps the two concepts separate: binding generation vs. per-flip
  serial epoch.

`ProofSnapshot.notifier_binding_epoch` carries the value; the seqlock
publishes/reads it. `isr_admit` sheds `IsrShed::StaleBinding` when the
snapshot epoch is 0. For the queued entry, `HandoffRing` gained a
parallel epoch word and additive methods:

- `try_push_with_binding(entry, epoch)` / `pop_with_binding() ->
  Option<(HandoffEntry, u32)>` (the legacy `try_push`/`pop` remain for
  source compatibility; they carry/ignore epoch 0).
- `binding_is_current(entry_epoch, current_epoch)` — true only when
  both are nonzero and equal. The DPC replay must shed (counted, no
  flip feed) when false: the binding changed between admit and replay.
  A same-PA rebind bumps the epoch, so an in-flight entry from before
  the rebind is rejected even though the class/PA is unchanged.

Adoption ordering (kernel seat): bind/rebind → `note_notifier_bound()`
(store the returned epoch in `ProofReadiness::note_bound`) → publish →
ISR capture → DPC `pop_with_binding` + `binding_is_current` → replay.
On mismatch: no `HardwareVblank`, no flip retirement, counted as a
binding-stale shed.

## 3. Readiness/clear seam (core)

`src/nvidia/src/gpu/display/proof_readiness.rs`:

```text
ProofReadiness { program_flip_ready, registration_ready,
                 binding_epoch, notifier_valid, notifier_words,
                 notifier_class }   // all fields private
```

| Method | Semantics |
|---|---|
| `new()` | power-on: all false, epoch 0, record zeroed |
| `note_program_flip_ready(bool)` | S3/S4 program gate bit |
| `note_registration_ready(bool)` | S2 registration/residency bit |
| `note_bound(class, epoch) -> bool` | records the **chain-owned** epoch; every call clears the sampled record (same-PA rebind included); epoch 0 performs a full unbind |
| `note_snapshot(class, words, valid) -> bool` | accepted only while bound and for the bound class; `valid=false` or a mismatch clears the sample |
| `clear(reason)` | full zero for `Stop`, `TdrReset`, `Restart`, `Unbind`; never partial |
| `ready_to_program()` | both ready bits + nonzero binding (the sampler runs after the push, so no valid record required) |
| `proof_ready()` | nonzero binding + a valid sampled record |
| getters | read-only copies (class/words/epoch/valid/ready bits) |

The epoch is **owned by the chain**; the readiness struct mirrors it
through `note_bound`, so there is no second counter to drift. The
sampler-after-push ordering stays the KMD seat's duty: the seat pushes
the program, then samples, then calls `note_snapshot`; the chain's
per-flip re-arm (`note_notifier_rearmed`) is the first action after the
Allow decision, before encode/push.

### Adoption calls (KMD lead; small commits, same stack)

| Seat | Calls |
|---|---|
| S1b bind / same-PA rebind | `let e = chain.note_notifier_bound(); readiness.note_bound(class, e);` then publish |
| S1b per-flip re-arm | `chain.note_notifier_rearmed()` first, before encode/push; sampler after push → `readiness.note_snapshot(class, words, valid)`; publish |
| S2 registration | `readiness.note_registration_ready(true/false)` |
| S3/S4 program push | gate on `readiness.ready_to_program()`; after push success ack the chain; on refusal `note_program_refused` exactly once (G5-5's CP-3 API) |
| Stop | `chain.note_notifier_unbound(); readiness.clear(ClearReason::Stop);` |
| TDR reset | `chain.note_notifier_unbound(); readiness.clear(ClearReason::TdrReset);` |
| Restart | `readiness.clear(ClearReason::Restart);` then re-bind (`note_notifier_bound` + `note_bound`) |
| Unbind | `chain.note_notifier_unbound(); readiness.clear(ClearReason::Unbind);` |

The CP-3 ack/refusal API is G5-5's (`submit_with_head`,
`note_program_accepted`, `note_program_refused` → `Complete{Cancelled}`,
no `ProgramRefused` kind; see the arbitration). This seam only owns the
epoch/readiness inputs and the clear rules; it does not edit
`flip_chain_model.rs`.

## 4. Tests and mutants (`[V]`)

- `notifier_binding_epoch_bumps_on_rebind_and_zeroes_on_unbind`
  (`vblank_notify_model/tests.rs`): bind 1, same-PA rebind 2, unbind 0;
  the snapshot carries each.
- `isr_admit` unbound snapshot → `Shed(StaleBinding)`; the
  `binding_epoch_invalidates_in_flight_entries` ring test captures an
  entry under epoch 1 and asserts `binding_is_current(1, 2) == false`,
  including the legacy no-epoch round-trip.
- `proof_readiness/tests.rs`: unbound fail-closed; both ready bits +
  binding for the push gate; same-PA rebind clears the sample; wrong
  class rejected; invalid snapshot clears; **every** clear reason
  zeroes every field and a post-clear rebind works (no wedge);
  `proof_ready` requires a valid sample.
- Mutants: skip the rebind bump → the epoch test red; skip the
  `isr_admit` epoch check or `binding_is_current` → the in-flight test
  red; make `clear` partial → the clear-reason loop red; accept a
  wrong-class sample → the snapshot test red.
- The kernel-feed mutants from `0a50259` (drop-feed, fail-open pending)
  must stay green on the seam tip; the fail-closed unknown-pending
  default is unchanged by this seam.

## 5. Residual / UNVERIFIED

1. The epoch is a **software generation**; the hardware has no
   equivalent register. The seat must bump it on every bind and
   same-PA rebind; a missed call is a kernel-seat bug (pin it with the
   source needles / feed mutants on the KMD side).
2. The readiness struct mirrors the chain epoch; the two must be
   updated in the same locked section (the seat's existing publish
   path). A torn update is prevented by the caller's `state_lock`.
3. The CP-3 ack/refusal semantics are owned by G5-5's chain work; this
   seam only supplies the binding/ready inputs. Same-token
   Accepted→Refused is out of scope by the orchestrator's ruling:
   post-Accepted failures take the proof-shed/TDR/epoch path, never a
   refusal, and never un-Flip.
4. No VM/H evidence; the KMD adoption and its pins are the next
   same-stack step.

## 6. Evidence tags

`[A]` open-source/repo facts (epoch fields, clear paths, CP shape);
`[D]` the generation/clear design; `[V]` host tests above. No `[VM]` or
`[H]` claims.
