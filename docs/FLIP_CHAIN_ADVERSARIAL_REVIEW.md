# Flip-chain adversarial review (G5-7, gate-6 R1 completion)

**Status: `[A]` static review plus `[V]` failing counterexample tests. No VM, GPU or host action. Nothing here proves a live flip chain; it is an adversarial read of the reviewed tips.** This is the G5-7 adversarial leg, separate from Helper-2's interface-compat review (`GATE6_INTEGRATION_REVIEW.md`).

Reviewed tips:

- `flip_chain_model` on `main` `c26e361` + `105bbeb`.
- G5-4 `08c9c74` (`wt/g6-11-flip-fix`): kernel `vblank_chain` + core `ts_ns` proven path.
- G5-5 `75e564b`/`461fd35`/`54ba592` (`wt/g5-5-scanout-surface`): Stop-drain hardening, `ScanoutPresenter` facade/latch.
- Pi-K2 `2ade6a3`/`f626383`+`8367dd9`; `main`'s `1582280` is code-identical (the diff is docs/audits only).

Review tree: `wt/g-acc-6-flip-review` = `main` `a3c4574` + cherry-picks `461fd35`, `75e564b`, `54ba592`, `08c9c74`. Counterexamples live in [`src/nvidia/tests/flip_adversarial.rs`](../src/nvidia/tests/flip_adversarial.rs); each is `#[ignore]`d and **fails on these tips** (run with `-- --ignored`).

## Verdict

The chain is materially better than the old presenter path: the software-timer completion is a no-op, Stop is terminal, TDR drain is exactly-once, Immediate is denied, and the per-event proven-address/backwards-timestamp checks work. `[V]` The remaining problems are all **authority/binding** problems: several paths can complete or stall a token because a proof, address or timestamp is not bound to the specific flip. `[A]`

| Rank | Finding | Class | Counterexample |
|---|---|---|---|
| A1 | A stale `Finished` notifier is reusable as proof for a later flip; only `status` is checked, not `present_count`/address | HIGH: flip without a fresh UPDATE proof | `stale_finished_notifier_must_not_authorize_a_second_flip` |
| A2 | The kernel proves the **latest** `SetVidPnSourceAddress` (`tracked_address`), not the flip-chain queue head; a multi-flip queue stalls its head while the vblank still notifies | HIGH: lost/stalled token + notify without completion | `multi_flip_queue_must_prove_the_head_address`, `kernel_proven_address_comes_from_the_flip_chain_head` |
| A3 | `drain_to_notify` samples QPC once per DPC drain and gives every queued event the same `ts_ns`; the chain accepts equal timestamps and latches one flip per event, so a coalesced drain can flip twice at one vblank | HIGH: double-latch + wrong timestamps | `equal_timestamp_duplicate_events_must_not_flip_twice` |
| A4 | `AtomicVblankLatch::set` is an unauthenticated event source; `drain_latch` turns any latch + caller address into a completion | HIGH: synthetic vsync leak | `synthetic_latch_must_not_complete_a_flip` |
| A5 | No D3 drain for the new chain: `vblank_chain` has Stop/TDR only; `dxgk` D3 calls `present_gate.note_power`, not the flip chain | HIGH/MED: token survives D3, stale completion or stall on resume | code inspection |
| A6 | TDR restart reopens the flip chain but not the vblank chain: `tdr_reset` disarms `state.chain` and clears `notifier_valid`; `restart_after_tdr` does not re-arm, and `drain_one` sheds every event while `!notifier_valid` | MED/HIGH: no completions after TDR restart | code inspection |
| A7 | Mode-change flush marks queued flips `SupersededPending`, but they are emitted only at a later hardware event; if the head is off/no vblank follows, they stay pending | MED: token waits forever | code inspection |
| A8 | `flip_completion_model::disarm` moves Pending/Latched to `FailedHonest` but the OS wait stays open (`HeldSilentHang`); `DdiEvent` has no TDR-reset/stop/D3 event | MED: honest but unbounded wait | code inspection |
| A9 | First QPC sample returns `ts_ns = 0`; `wrapping_sub` has no reset/backwards guard | LOW: first notify timestamp 0; QPC reset mis-times | code inspection |

## A1 — stale notifier proof is reusable (HIGH)

**Sequence `[A]`:** flip 1 completes with a `Finished` notifier (`present_count == 1`). Flip 2 is queued at a new address. If the notifier snapshot is not replaced (or the old snapshot is passed again), `hardware_vblank_proven` sees `status == Finished`, the address matches the new `expected_latch_address`, and flip 2 completes before its own EVO UPDATE has finished. The notifier record carries `present_count` (`evo_notifier.rs:114-119`), but `vblank_notify_model.rs:504-508` checks only `status`; `present_count`, the notifier timestamp and the class are not bound to the queued flip.

**Impact `[A]`:** a flip can complete without a fresh hardware UPDATE proof. On a two-buffer A→B→A chain the address check is no defense (the address repeats). This is the strongest "complete without hardware vblank" path because the retrace is still hardware, but the proof is stale.

**Test `[V]`:** `stale_finished_notifier_must_not_authorize_a_second_flip` — fails (`r2.completed == 1`).

**Minimal fix `[A]`:** bind the proof: require `notifier.present_count` to equal the queued flip's expected count (or carry a notifier generation/address in `NotifierState`), and invalidate/clear the snapshot when a new flip is queued. Keep the address and timestamp checks.

## A2 — proven address is the latest DDI address, not the queue head (HIGH)

**Sequence `[A]`:** queue flip A (buffer 0, VA0), then flip B (buffer 1, VA1). `SetVidPnSourceAddress` updates `vblank_chain::tracked_address` to VA1 (`vblank_chain.rs:687-705`). A valid retrace proves VA1. `drain_one` passes `state.tracked_address` to `hardware_vblank_proven_ts` and builds `HardwareVblank { proven_address: state.tracked_address }` (`vblank_chain.rs:388-413`). `FlipChain::on_hardware_vblank` compares that against the **head** record A (`flip_chain_model.rs:665-673`) and rejects with `NotHardwareVblank`; A stays queued, B waits behind it. The vblank chain has already accepted the retrace, so it still emits the `NotifyInterrupt` plan.

**Impact `[A]`:** a multi-flip queue can stall its head while dxgkrnl receives a vsync for an address that did not retire the token. `vblank_chain.rs:426-428` calls this an "honest stall", but the cause is a wrong address source, not a stopped/drained chain. `FlipChain::next_latch_address()` (`flip_chain_model.rs:379`) exists for exactly this and is not used.

**Tests `[V]`:** `multi_flip_queue_must_prove_the_head_address` (model sequence, fails with `NotHardwareVblank`) and `kernel_proven_address_comes_from_the_flip_chain_head` (source audit, fails).

**Minimal fix `[A]`:** in `drain_one`, prove and pass `fc.next_latch_address()` (falling back to `tracked_address` only when no flip is queued). Keep one address source for both the vblank chain and the flip chain; do not let `note_source_address` overwrite the head's proof.

## A3 — one QPC sample per DPC drain + equal timestamps accepted (HIGH)

**Sequence `[A]`:** the ISR ring can hold more than one head event (delayed DPC, coalesced retraces). `drain_to_notify` samples QPC once and applies the same `ts_ns` to every event (`vblank_chain.rs:349-374`, comment at `:352-354`). `FlipChain::on_hardware_vblank` rejects only `ts < last` (`flip_chain_model.rs:659-663`); equal timestamps are accepted. Each event latches at most one flip (`:686-723`), so two ring events with the same `ts_ns` complete two flips at one vblank and stamp both with the same completion time.

**Impact `[A]`:** at-most-one-flip-per-vblank is not enforced across a drain; frame timing/completion timestamps are wrong for all but one event. This is the "mis-converted QPC→ns" and "double-complete" path.

**Test `[V]`:** `equal_timestamp_duplicate_events_must_not_flip_twice` — the second same-ts event completes token 2 (test fails).

**Minimal fix `[A]`:** store a per-event timestamp/sequence in the ISR ring (or drain one event per DPC pass), and reject duplicate/equal timestamps in the chain once a flip has latched. A `vblank_seq` field in `HardwareVblank` would make the model independent of timestamp resolution.

## A4 — the latch is an unauthenticated event source (HIGH, latent wiring)

**Sequence `[A]`:** `AtomicVblankLatch::set` is public and stores only `ts`/`vsync_boundary` (`scanout_presenter.rs:93-104`). `ScanoutPresenter::drain_latch` turns any latch plus a caller-supplied `proven_address` into `HardwareVblank` (`scanout_presenter.rs:490-505`), and `on_vblank` completes if the gate is open (`:466-485`). A software timer, a test, or a future wiring mistake can call `set` and `drain_latch` without any `hardware_vblank_proven` call.

**Impact `[A]`:** a synthetic vsync can complete a flip. The doc's lock rule says the ISR is the only writer, but the type does not enforce it; the gate only controls opt-in, not provenance. This is the facade-level version of R1.

**Test `[V]`:** `synthetic_latch_must_not_complete_a_flip` — a latch set by the test completes a programmed flip (test fails).

**Minimal fix `[A]`:** make the drain path consume a proof-bearing type (e.g. a private `ProvenVblank` constructed only by the kernel chain) or keep `drain_latch` private to the kernel module and expose a test-only setter. Do not let a raw latch cross into the facade.

## A5 — no D3 drain for the new chain (HIGH/MED)

**Code path `[A]`:** `vblank_chain` has `stop_vblank` (`DrainReason::Stop`) and `tdr_reset` (`TdrReason::TdrReset`) only (`vblank_chain.rs:932-993`); `ScanoutPresenter` has `drain_for_tdr`/`drain_for_stop`/`dx_disable`, no D3 (`scanout_presenter.rs:532-556`). The D3 DDI calls `present_gate.note_power` (`dxgk.rs:3319-3325`), which drains the **old** `present_model` session (`present_model.rs:1100-1113`), not `flip_chain`/`vblank_chain`. `flip_chain_model::DrainReason` has no D3 variant.

**Impact `[A]`:** a queued token survives a D3 transition in the new chain. On resume it can be completed by a stale proven event (if the notifier/address state survives), or stall behind a state that no longer matches; the OS wait is unbounded. The old presenter's sleep does not cover it.

**Fix `[A]`:** add an explicit D3 drain (a `DrainReason::D3` or a `drain_for_d3` that emits cancellations and closes the gate) and call it from the power path before the adapter sleeps. Decide whether the scanout intent is preserved (old `present_model` does) or the session is torn down; the flip chain must not keep in-flight tokens across D3.

## A6 — TDR restart does not re-arm the vblank chain (MED/HIGH)

**Code path `[A]`:** `tdr_reset` drains the flip chain, then `state.chain.disarm()` and `notifier_valid = false` (`vblank_chain.rs:964-977`). `restart_after_tdr` only calls `fc.restart_after_tdr()` (`:985-993`); it does not `arm_head`, `control_interrupt`, or restore a notifier snapshot. `drain_one` sheds every event while `!notifier_valid` or `tracked_address == 0` (`:383-386`).

**Impact `[A]`:** after a TDR restart, flip submits reopen but no proven event can be accepted until the KMD separately re-arms the head and notifier. If the restart path does only what this function does, the first post-TDR flips stall.

**Fix `[A]`:** either re-arm in `restart_after_tdr` from preserved mode state, or make the restart contract explicitly require a re-arm and add a named "not re-armed" state/counter. Do not let a reopened flip chain sit behind a disarmed proof chain.

## A7 — mode-change flush depends on a future hardware event (MED)

**Code path `[A]`:** `flush_for_mode_change` marks queued records `SupersededPending` and clears the programmed surface, but emits nothing (`flip_chain_model.rs:787-820`). `on_hardware_vblank` emits those heads only when an event arrives (`:683-685`). If the mode change turns the head off and no further vblank arrives, the superseded tokens remain queued; `confirm_mode_change` only clears the flag (`:822-828`) and a later submit queues behind them.

**Impact `[A]`:** a mode change can leave a token waiting forever. The OS may cancel the wait on CommitVidPn, but the model has no bounded completion; it is a plausible stall.

**Fix `[A]`:** either emit supersede/cancel completions at flush time (with a drain timestamp) or require a bounded drain before `confirm_mode_change`; make the "no event after flush" state explicit.

## A8 — `FailedHonest` leaves the OS wait open; no reset event in the model (MED)

**Code path `[A]`:** `FlipCompletionModel::disarm` moves Pending/Latched flips to `FailedHonest` (`flip_completion_model.rs:313-330`); `wait_verdict` treats `FailedHonest` as open and returns `HeldSilentHang` (`:662-694`). `DdiEvent` has no stop/TDR-reset/D3 event (`:204-240`), so the model cannot represent the kernel's `tdr_reset`/`stop_vblank`/D3 path. The contract calls this "honest"; the adversarial issue is that the OS wait is not bounded by the model, and the KMD has no modelled notification for a failed flip.

**Impact `[A]`:** on a TDR/Stop/D3 sequence the model's only outcome is a silent hang; if the KMD maps it to a real wait, the user sees the R1 symptom again. It is honest, but it is not a completion.

**Fix `[A]`:** add the reset/stop event to the model and decide the OS contract: either a fail notification (if dxgkrnl supports it) or an explicit "wait abandoned on reset" state with a counter. Keep `FailedHonest` terminal and bounded.

## A9 — QPC edge: first sample zero, no reset guard (LOW)

**Code path `[A]`:** `qpc_to_ns` returns `state.last_ts_ns` on the first sample (0) and uses `wrapping_sub` for the delta (`vblank_chain.rs:235-275`). A QPC reset/backwards sample becomes a huge forward jump; a first retrace stamps `ts_ns = 0`.

**Impact `[A]`:** first-notify timestamp 0 (may be rejected by a consumer) and a large timestamp jump after a counter reset. Low until a real reset is observed.

**Fix `[A]`:** anchor the first sample at a real ns conversion (or a boot offset), and reject a backwards count instead of wrapping it.

## Re-audit of the landed fixes (e188fd7 / c3971da / 8b4599f)

**Status `[A]`/`[V]`:** re-audited the two fix branches and the KMD adoption tip. A1–A9 are closed except one API-level A4 hole. The original ADV-2 counterexample was inverted (it expected a retrace proving the latest address to complete the queued head); the flip chain correctly refuses it, and the kernel now proves `next_latch_address` (`vblank_chain::proof_address`). The corrected G5-4 test `retrace_for_the_latest_address_must_not_complete_the_queued_head` passes; the old ADV-2 body is retired, not used as evidence.

| Finding | Status | Evidence |
|---|---|---|
| A1 stale notifier | **PASS** | `flip_completion_model::proof_is_fresh` / `last_seen_count` (`c3971da`, main `56d5395`); `stale_finished_notifier_must_not_authorize_a_second_flip` passes |
| A2 proven-address source | **PASS** | `vblank_chain::proof_address` uses `flip_chain.next_latch_address()` (`a86dfd8`); original ADV-2 assertion inverted/retired |
| A3 equal-ts double latch | **PASS** | `3ce4e9f`; `equal_timestamp_duplicate_events_must_not_flip_twice` passes |
| A4 synthetic latch | **PARTIAL** | `drain_latch` is token-gated (`7ef7790`/N2) and the ADV-4 test passes, but `ScanoutPresenter::on_vblank` remains `pub fn` taking a raw `HardwareVblank` (`e188fd7` `scanout_presenter.rs:524`): a caller can bypass the token and complete. Remaining hole. |
| A5 kernel head proof | **PASS** | `proof_address`/`next_latch_address` (`a86dfd8`); source needle present |
| A6 TDR restart re-arm | **PASS** | `vblank_chain.rs:1075-1100` proof chain first; `dxgk.rs:6926-6937` control intent after success |
| A7 mode-change flush | **PASS** | `c36a6b4`: `flush_for_mode_change(timing, ts)` returns a batch and retires staged tokens deterministically; `mode_change_flush_supersedes_and_gates` checks A7 |
| A8 FailedHonest | **PASS** | `465927f`/`c3971da`: `CompletionKind::FailedHonest` and `WaitVerdict::AbandonedOnReset`; gate6b tests pass |
| A9 QPC conversion | **PASS** | `qpc_counts_to_ns` (main `1a26629`): fixed base, backwards/base-equal -> 0, saturating; test `qpc_counts_to_ns_is_exact_total_and_saturating` |
| N2 ring latch | **PASS** | token-gated latch model (`7ef7790`); covered by A4's drain path |

**Remaining hole `[A]`:** A4 is only closed on the `drain_latch` path. `ScanoutPresenter::on_vblank(ev: HardwareVblank)` is public and still calls `FlipChain::on_hardware_vblank` directly, so a future KMD seat can complete from a constructed event without `accept_proven_vblank`/`claim`. Make `on_vblank` private (test-only via a `#[cfg(test)]` shim) or change it to take `&ProvenVblankToken`; the kernel path should use `drain_latch` only.

**Not separately enumerated:** N1/N3–N6 were not part of the provided flip tips; N2 is the token-gated latch above. No A-set counterexample remains besides the A4 direct-`on_vblank` API hole.

## What checked out `[V]`

- `SoftwareTimerTick` / `VblankNotifyChain::software_tick` is a `&self` no-op; the completion model's timer counter is ignored (`flip_completion_model.rs:600-610`).
- Immediate flips are denied at both the model and kernel edge (`FlipChainError::ImmediateNotAdvertised`, `flip_chain_model.rs:499-505`; `vblank_chain::note_flip` returns 3).
- Stop drain is terminal and idempotent (no counters moved on a second drain); TDR drain is exactly-once and restartable; token ids continue (unit tests in `flip_chain_model/tests.rs`, G5-5 `75e564b`).
- Wrong proven address and backwards timestamp reject before any counter/flip advance (`flip_chain_model.rs:659-674`, `vblank_notify_model.rs:510-518`).
- Notifier `InvalidStatus`/`NotBegun` reject with `UpdateNotComplete`; head-not-running/source-not-armed reject; storm shed freezes.
- `ScanoutPresenter` latch accounting (`sets == drained + dropped + pending`) and gate-closed zero-completion property tests pass.
- No `[H]`/`[VM]` claim was found in the reviewed chain.

## Recommended fix order

1. **A1** (bind the notifier proof) — it is the only path that completes a flip with no fresh update proof.
2. **A2** (one proven address source) — it is the direct multi-flip stall. `[A]`
3. **A3** (per-event timestamp/sequence) — it is the double-latch path.
4. **A4** (proof-bearing latch) — closes the synthetic-vsync API leak.
5. **A5/A6** (D3 drain, TDR re-arm) — lifecycle completeness before KMD wiring.
6. **A7/A8** (mode-change/`FailedHonest` bounds) — contract decisions, then tests.

## Reproduce

```sh
cargo test -p nv-win-core --test flip_adversarial -- --ignored
# 5 failures: ADV-1/2/3/4/5; each is the counterexample above.
cargo test -p nv-win-core --test flip_adversarial
# 0 passed, 5 ignored: normal suite stays green.
```

## Open questions (never guessed)

- Does the EVO notifier `present_count` increment per interlocked UPDATE on every supported class, and can it be used as the proof sequence? `[A]` UNVERIFIED against the hardware/DDK.
- Does dxgkrnl cancel a pending flip wait on CommitVidPn/mode change, TDR reset, and D3? `[A]` UNVERIFIED; the model currently assumes the wait remains.
- Is `vsync_boundary` a start-of-vblank or flip-latch flag, and should a false event still emit `NotifyVsync`? `[A]` not reviewed as a defect; the kernel always sets true.
- Should D3 preserve the scanout intent like `present_model::sleep` or tear the flip chain down? `[A]` design decision for the KMD lead.

## See also

- [`FLIP_CHAIN_MODEL.md`](FLIP_CHAIN_MODEL.md) — model contract and lifecycle.
- [`FLIP_COMPLETION_CONTRACT.md`](FLIP_COMPLETION_CONTRACT.md) — DWM wait contract and KMD wiring spec.
- [`GATE6_INTEGRATION_REVIEW.md`](GATE6_INTEGRATION_REVIEW.md) — Helper-2 interface-compat review (M1–M15).
- [`src/nvidia/tests/flip_adversarial.rs`](../src/nvidia/tests/flip_adversarial.rs) — the failing counterexamples.
