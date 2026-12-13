# G5-7 design rulings — notifier proof, sampler refresh, IRQL, binding generation

**[A]** Hand-written design rulings for the four open questions left by
the G5-4 notifier-binding executor design
([`NOTIFIER_BIND_EXECUTOR_DESIGN.md`](NOTIFIER_BIND_EXECUTOR_DESIGN.md))
and the Stage B plan. Clean-room only: open-gpu-kernel-modules,
linux-nouveau, public Microsoft WDK/Learn, and this repository. No
`[VM]` or `[H]` evidence exists for any hardware behavior below; every
such fact is marked UNVERIFIED `[A]`. This document is a ruling, not a
kernel/code change.

## Four rulings (one line each)

1. **PRESENT_COUNT is required** as a flip-scoped *secondary* proof
   gate; the S1b arm/resample is the primary binding. Accepted/observed
   serial baselines gate only retraces with a pending flip; a replayed
   `Finished` record sheds `StaleNotifier`, never completes.
2. **Sampler refresh:** the §11.4 pre-mapped VA is primary, sampled
   inline after the push at submit-ahead and in the DPC drain-next
   before the proof gate; the ISR never samples. The OQ-W1
   CommitVidPn PASSIVE refresh is only the pre-C3 fallback.
3. **IRQL:** §11.5 is accepted. Slow executor/map/release/commit are
   PASSIVE; flip push, sampler reads, publish/ack and withdraw are
   ≤DISPATCH under `state_lock`. The non-waiting reading holds with a
   numeric GET bound (full ⇒ refuse), no RM/GSP/alloc/pageable/wait in
   the lock-held push.
4. **Epoch reuse is not safe across withdraw/rebind.** The withdraw
   clear + DPC replay shed is insufficient because the `u32` epoch
   zeroes on unbind and restarts at 1, so a stale ring entry can match
   a same-PA rebind. A monotonic, never-resetting binding generation
   (`u64`) is required as a follow-up, with the exact test list below.

## Sources and scope

- Record/field facts: `open-gpu-kernel-modules/src/common/sdk/nvidia/
  inc/class/clc67d.h:34-54`; in-tree decoder
  `src/nvidia/src/gpu/display/evo_notifier.rs:15-27,103-120`.
- Open-code arm/parse/stale behavior: `.../nvkms-sync.c:77-109` and
  `:111-140` (arm/reset and parse; PRESENT_COUNT is parsed but never
  compared); `.../nvkms-headsurface.c:1902-1919,1994-2004` (previous
  slot `BEGUN`); `.../corec37d.c:82-100` (reset-before-update, poll
  `FINISHED`).
- In-tree chain/count rule: `src/nvidia/src/gpu/display/
  vblank_notify_model.rs:177-185` (`proof_count_fresh`), `:268-280`
  (accepted/observed baselines), `:352-379` (re-arm/bind/unbind),
  `:241,304,465` (`ProofSnapshot` binding epoch);
  `src/nvidia/src/gpu/display/isr_handoff_model.rs` (`StaleNotifier`,
  `ProofSeqlock`, `isr_admit`); `src/nvidia/src/gpu/display/
  flip_completion_model.rs` (model baselines);
  `docs/OQ_W1_STALE_NOTIFIER_PROOF.md` §4.1-4.4, §6.1-6.2;
  `docs/OQ_W1_NOTIFIER_SNAPSHOT.md`.
- Seams/plan: `docs/STAGE_B_FLIP_WIRING_PLAN.md` §11.4, §11.5, F4b;
  `docs/PROOF_READINESS_SEAM.md` §2; `docs/NOTIFIER_BIND_EXECUTOR_
  DESIGN.md` §2-§6; `kernel-wddm/src/vblank_chain.rs:662,755-758,
  1490,1621-1626,1698`.
- WDK/IRQL: public Microsoft Learn `DISPATCH_LEVEL`, DPC and spinlock
  IRQL rules; in-tree `docs/WDK_COMPAT.md` and
  `docs/KERNEL_COMPAT.md`.

## Ruling 1 — PRESENT_COUNT proof comparison (OQ-W1 residual 1)

**Decision:** required as a **secondary** proof gate, adopted in the
form already implemented by
[`OQ_W1_STALE_NOTIFIER_PROOF.md`](OQ_W1_STALE_NOTIFIER_PROOF.md)
(`ChainError::StaleNotifier`, two serial baselines). It is not a
substitute for the S1b arm/resample protocol, which is the primary
open-code-proven binding.

**How it is bound to the flip:**

- The chain consults `PRESENT_COUNT` only when a flip is pending.
  `set_flip_retire_pending(...)` is fail-closed by default; the
  kernel publishes `FlipChain::head_queued()` before the snapshot and
  refreshes it per DPC entry.
- `last_flip_proof_count` (accepted) advances only when the retrace
  passes every gate and the pending flip is actually retired. A count
  equal to it is a replay and sheds before any counter/flip moves.
- `last_observed_proof_count` (observed) advances on records seen
  while pending, including later-shed records; a retry of the newest
  observed record is fresh, and a serial distance ≥128 is stale.
- `note_notifier_rearmed()` clears both baselines before the flip's
  UPDATE kick/arm; the first record of the new epoch is accepted. The
  re-arm is a separate concept from the binding generation (Ruling 4).
- With nothing pending, the count is not consulted and idle
  `CRTC_VSYNC` retraces may reuse the last `Finished` record.

**UNVERIFIED `[A]`:** the hardware's PRESENT_COUNT production rule
(whether it advances per UPDATE pair, by how much, wraps at 8 bits, or
resets on re-arm). The open tree parses the field but no open consumer
compares it. The count gate is a software sequence chosen to reject a
replayed snapshot; if the hardware does not advance it, the gate fails
closed (`StaleNotifier`, no completion), never a fake completion. The
open-code-proven fallback is reset-before-update + resample
(`nvkms-sync.c:77-109`, `corec37d.c:82-100`); S1b must implement it.

**Text that must change:** G5-4 §6.3 is no longer an open call (point
to this ruling/OQ_W1_STALE); OQ-W1 snapshot residual 1 closes (the
count is required as secondary; production remains UNVERIFIED).

## Ruling 2 — §11.4 vs OQ-W1 sampler refresh point

**Decision:** adopt **§11.4 pre-mapped inline as primary**:

- The C3 executor maps the 4 KiB record page once at bind (PASSIVE,
  outside `state_lock`) and publishes the mapped kernel VA via
  `note_notifier_mapped`; the sampler reads only that VA (4 volatile
  32-bit reads).
- Refresh points are the executor seats: **after a successful push at
  submit-ahead**, and **in the DPC drain-next before the proof gate**
  (`drain_one` under `state_lock`). The DPC tick refresh in the G5-4
  design is this drain-next, not a separate timer or ISR read.
- The ISR never samples; it latches/admits only from the published
  snapshot. The vblank proof (`hardware_vblank_proven`) consumes the
  refreshed snapshot in the DPC.
- The OQ-W1 seat's CommitVidPn PASSIVE refresh is only the pre-C3
  fallback; it must not become the completion authority once C3
  pre-mapping/binding lands. The deferred PASSIVE fallback in §11.4
  remains the rejected alternative.

**UNVERIFIED `[A]`:** the actual EVO `SET_CONTEXT_DMA_NOTIFIER` /
`SET_NOTIFIER_CONTROL` programming and page layout (gate-5/KMD work);
the MSI-X vector routing (runtime-learned, never invented); the
4 KiB page covering the 16 B record.

**Text that must change:** G5-4 §3 "conflict recorded, not resolved"
becomes "resolved: §11.4 primary; OQ-W1 CommitVidPn is the pre-C3
fallback"; G5-4 §6.6; plan §11.5 heading and any "pending G5-7
ruling" language; OQ-W1 seat-spec refresh points note the fallback
role.

## Ruling 3 — §11.5 executor IRQL split

**Decision:** accept §11.5 as written, with the split below. It is no
longer "proposed/pending".

| Work | IRQL / lock | Rule |
| --- | --- | --- |
| S2 slow executor, channel alloc, modeset core push, timeout polling, C3 map/unmap/release, CommitVidPn sampler fallback | PASSIVE, not under `state_lock` | RM/GSP RPCs, allocations, polling/waiting allowed here only |
| C4 flip push (per-flip) | ≤ DISPATCH, `state_lock` | two PUT writes (Core then Window), bounded GET reads; numeric bound with full ⇒ refuse, never spin; no allocation, pageable access, RM/GSP call, map/unmap, or `KeStallExecutionProcessor` |
| Sampler refresh | ≤ DISPATCH, `state_lock` | 4 volatile reads of the pre-mapped VA; decode + binding-generation check; publish |
| Publish/withdraw/ack | ≤ DISPATCH, `state_lock` | plain memory/atomic state; no wait |
| ISR | DIRQL/ISR-safe | claim/ack + snapshot read only; never samples, maps, allocates, or waits |

**Does the non-waiting reading hold?** Yes for the landed push design:
the EVO method stream publishes two PUTs without polling between them;
completion is proven later by the notifier, not by a synchronous wait.
The GET reads are bounded (the G5-2 publish/receipt contract's numeric
ceiling; full ⇒ `HoldForQuiescence`/refuse) and the push path must pass
the blocking/IRQL/stack/synthetic audits with no wait/alloc/pageable/
RM/GSP tokens. If an open source later proves a required wait in the
PUT/GET path, the push moves to PASSIVE and this split must be
revisited; that is a design change, not a silent exception.

**UNVERIFIED `[A]`:** actual hardware push timing, GET completion
latency, and the exact numeric GET ceiling (a test-contract ceiling,
not a hardware-derived timing guarantee).

**Text that must change:** plan §11.5 heading and the "proposed
resolution, pending G5-7 ruling" sentence; G5-4 §6.6; any table row
that still calls the split proposed.

## Ruling 4 — epoch reuse across withdraw/rebind

**Decision:** the current withdraw-time clear + DPC replay shed is
**not sufficient** across a full withdraw/rebind. A **monotonic,
never-resetting binding generation** is required as a chain follow-up
before C3/C4 are enabled on any live image (matching plan F4b residual
(b)'s "required follow-up" status).

**Why the current epoch is not enough:**

- `note_notifier_unbound()` sets the `u32` epoch to 0
  (`vblank_notify_model.rs:377-379`); the next `note_notifier_bound()`
  starts at 1 (`:363-370`). The G5-4 executor's rebind is
  withdraw-first, so a stale ring entry captured under the previous
  binding at epoch 1 can match the new binding's epoch 1.
- The withdraw clear invalidates the sampler/readiness, but the
  in-flight handoff ring can still hold an entry; the DPC
  `binding_is_current(entry_epoch, current_epoch)` sees 1 == 1 and
  replays it against the new binding. The address check is the
  software expectation (two-buffer chains repeat addresses), and the
  OQ-W1 count gate is secondary; the bounded concurrent-ISR window can
  admit one old retrace. A monotonic generation closes this
  structurally; the withdraw clear remains required but is mitigation,
  not closure.
- The `u32` wrapping add also reuses 1 after 2^32-1 binds; the
  generation must not wrap/reuse.

**Exact follow-up chain change:**

1. Add `binding_generation: u64` owned by `VblankNotifyChain`; it
   increments on every bind/withdraw and is never reset except chain
   recreation. 0 is reserved for never-bound/chain-invalid.
2. `note_notifier_bound() -> u64` returns it; `note_notifier_unbound()`
   clears the bound state but does **not** reset the generation; the
   next bind increments. At `u64::MAX`, refuse the bind (fail closed,
   no wrap).
3. Carry it in `ProofSnapshot.binding_generation`, the `HandoffRing`
   entry word, `ProofSeqlock`, `ProofReadiness`, and the kernel
   `vblank_chain` `try_push_with_binding`/`pop_with_binding`/
   `binding_is_current`; widen the epoch word to `u64`.
4. `note_notifier_rearmed()` resets only the PRESENT_COUNT serial
   baselines (Ruling 1), never the binding generation.
5. Keep the `u32 notifier_binding_epoch` only as a compatibility alias
   during the transition, or remove it with the generation change;
   every new site must use the full generation.

**Exact test list (follow-up; core host `[V]`, kernel source pins
`[A]`, fuzz `[V]`; no hardware):**

- `binding_generation_monotonic_across_bind_withdraw_rebind`
- `binding_generation_zero_only_before_first_bind`
- `binding_generation_exhaustion_refuses_bind` (u64::MAX, no wrap)
- `same_pa_withdraw_rebind_stale_ring_entry_shed_by_generation`
- `isr_admit_old_generation_shed`
- `dpc_replay_old_generation_is_counted_shed`
- `sampler_invalid_on_withdraw_and_not_stale_valid`
- `readiness_binding_generation_matches_chain`
- `rearm_does_not_reset_binding_generation`
- `two_buffer_address_alias_with_stale_finished_sheds`
- `snapshot_carries_full_binding_generation`
- `ring_push_pop_binding_generation_full_width`
- `fuzz_binding_generation_monotonicity_and_shed` (seeded fuzz)
- kernel `vblank_chain_binding_generation_needles` (source pin; host
  kernel tests remain E0152-blocked)

**UNVERIFIED `[A]`:** the hardware race window between publish and
ISR capture; the one-spurious-notify bound; the EVO notifier
programming. No `[VM]`/`[H]` behavior is claimed.

**Text that must change:** G5-4 §2 ("epoch restarts at 1 ... safety
rests on withdraw clear") and §5/§6.5 ("not taken here"); plan §11.4
("binding carries a generation ... closes the same-PA rebind
residual") must say monotonic-never-reset and point to this follow-up;
plan F4b residual (b) gets the exact test list above;
`PROOF_READINESS_SEAM.md` §2 (`u32` generation/epoch wording) must
distinguish the compatibility epoch from the u64 generation;
`OQ_W1_STALE_NOTIFIER_PROOF.md` §4.3/§6.2 and `ProofSnapshot`
`notifier_binding_epoch: u32` note the follow-up. The PRESENT_COUNT
rule in OQ_W1_STALE is otherwise adopted unchanged.

## Reconciliation — text that must change

| Source | Current text | Required change |
| --- | --- | --- |
| `NOTIFIER_BIND_EXECUTOR_DESIGN.md` §2 | same-PA rebind "epoch restarts at 1 ... safety ... withdraw-time clear" | point to Ruling 4; the u32 epoch is not a monotonic generation; generation follow-up required |
| `NOTIFIER_BIND_EXECUTOR_DESIGN.md` §3 | "Conflict recorded, not resolved" | Resolved by Rulings 1-3: §11.4 primary; OQ-W1 CommitVidPn pre-C3 fallback; §11.5 accepted |
| `NOTIFIER_BIND_EXECUTOR_DESIGN.md` §6.3 | present-count "G5-7/orchestrator's call" | required secondary; OQ_W1_STALE rule adopted; production UNVERIFIED |
| `NOTIFIER_BIND_EXECUTOR_DESIGN.md` §6.5 | epoch alias "not taken here" | Ruling 4 follow-up + tests before C3/C4 |
| `NOTIFIER_BIND_EXECUTOR_DESIGN.md` §6.6 | §11.5 "ruling pending" | accepted (Ruling 3) |
| `STAGE_B_FLIP_WIRING_PLAN.md` §11.4 | "generation incremented ... closes the same-PA rebind residual" | monotonic-never-reset generation; the current u32 epoch does not close it; follow-up |
| `STAGE_B_FLIP_WIRING_PLAN.md` §11.5 heading | "proposed resolution, pending G5-7 ruling" | accepted (Ruling 3) |
| `STAGE_B_FLIP_WIRING_PLAN.md` F4b residual (b) | "required follow-up ... not implemented now" | add the exact Ruling 4 test list and the before-C3/C4 gate |
| `OQ_W1_NOTIFIER_SNAPSHOT.md` residual 1 | present-count "core-model question" | closed as required secondary (Ruling 1; production UNVERIFIED) |
| `PROOF_READINESS_SEAM.md` §2 | u32 "generation" / epoch wording | distinguish compatibility epoch from the u64 monotonic generation; follow-up |
| `OQ_W1_STALE_NOTIFIER_PROOF.md` §4.3/§6.2 | `notifier_binding_epoch: u32` / "binding generation" | note the u64 generation follow-up; count rule unchanged |

## What does not change

- The PRESENT_COUNT core rule and its tests in
  `OQ_W1_STALE_NOTIFIER_PROOF.md` are adopted as-is; no kernel edit in
  this ruling.
- The §11.4 pre-mapped 4 KiB lifetime/clear rule, the F-A3 VA clear,
  the Pi-K2 re-arm single-call-site rule, and the CP-3 ack/refusal
  contract stay as landed.
- The binding-generation change is a follow-up, not this docs commit;
  no hardware, VM, or deploy is authorized.

## See also

- [`OQ_W1_STALE_NOTIFIER_PROOF.md`](OQ_W1_STALE_NOTIFIER_PROOF.md),
  [`OQ_W1_NOTIFIER_SNAPSHOT.md`](OQ_W1_NOTIFIER_SNAPSHOT.md),
  [`PROOF_READINESS_SEAM.md`](PROOF_READINESS_SEAM.md),
  [`NOTIFIER_BIND_EXECUTOR_DESIGN.md`](NOTIFIER_BIND_EXECUTOR_DESIGN.md),
  [`STAGE_B_FLIP_WIRING_PLAN.md`](STAGE_B_FLIP_WIRING_PLAN.md),
  [`GATE6_INTEGRATION_REVIEW.md`](GATE6_INTEGRATION_REVIEW.md).
