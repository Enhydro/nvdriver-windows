# KMD gate-6 adoption audit (G5-7, tip 45eccc7)

**Status: `[A]` static audit plus `[V]` source-level counterexamples. No VM, GPU or host action. This is the pre-run audit of the KMD adoption stack, not a readiness approval.** Reviewed tip: `wt/kmd-g6-adopt` `45eccc7`, worktree `/home/pepe/Projects/nvdriver-wt-g6-adopt`. Risky commits: `bac8b20` (Probe read-only path + flush + AND-delegation), `ac60d10` (gate-isolation needle), `f85a865` (drain seats). Related: [GATE1_RM_CONTROL_AUDIT.md](GATE1_RM_CONTROL_AUDIT.md), [SCANOUT_KERNEL_WIRING_SPEC.md](SCANOUT_KERNEL_WIRING_SPEC.md), [GATE6_INTEGRATION_REVIEW.md](GATE6_INTEGRATION_REVIEW.md).

## Verdict

The gate-1 **control** set is still read-only per `tools/audit_gate1_rm_controls.py` (PASS), the isolation baseline is empty/shrink-only, and Stop/TDR/Surprise/D3 seats are mostly in the checklist order. The blockers are teardown and proof-binding:

| Rank | Finding | Class | Evidence |
|---|---|---|---|
| K0 | The tip does not pass its own offline gate: `gate5_review.rs:368` still asserts the old no-arg `gate5_deny_dispatch()`; `cargo fmt --check` fails on two main files; 17 generated docs are stale | HIGH: first-run gate fails before any VM | `src/nvidia/tests/gate5_review.rs:368`; `flip_chain_model/tests.rs:421`; `fuzz_flip_chain.rs:366`; `generated_docs_fresh` 17 stale |
| K1 | `DxgkDdiRemoveDevice` never drains `vblank_chain` before the poller join/free; Stop and Surprise do | HIGH: pending flips/EN state survive remove-without-stop | `dxgk.rs:2366-2387`; `[V]` test |
| K2 | `DxgkDdiRestartFromTimeout` installs a fresh `VblankChainState` when `restart_after_tdr` refuses; checklist says restart_after_tdr only | HIGH: token/fence reset, can reopen a terminal chain | `dxgk.rs:6891-6895`; `[V]` test |
| K3 | Stop/TDR/Surprise clear the gate-6 permit before the drain seat consults it, so `stop_vblank(..., hw_permit)` can never clear the PDISP EN bit on those paths | HIGH (latent): an EN bit set under a gate-6 allow is never cleared by teardown | `present_gate.rs:290-350`; `dxgk.rs:2243-2253`, `:6833-6841`, `:7418-7423` |
| K4 | Gate-1 Probe is no longer in `experimental`, so it reaches `ampere_evo_gates`/`EvoRoot` without `G5MutationPermit`; the isolation audit's `mutation_permit_dominated` was text-order-only and passed for both Probe placements `[A]` | **FIXED tool-side in G5-7b**: structural `gate1_proof`; five allocations explicit/justified; new control/allocation fixtures fail; baseline empty | `audit_gate_isolation.py`; `tests/parity/test_audit_gate_isolation.py` |
| K5 | AND-delegation is strictly deny-more (safe) but not the single predicate: `evaluate_gate5` inputs are hard-coded false, so it will still deny after gate-6 persistence lands | MED (latent): duplicated policy, future deadlock | `ampere.rs:104-135` |
| K6 | The new flush-on-probe-complete is synchronous PASSIVE file I/O (`ZwCreateFile`/`ZwWriteFile`) with no timeout; it can extend StartDevice, and the blocking audit does not see through the helper `[A]` | MED: claim "cannot block StartDevice" is not proven | `ampere.rs:2815`; `klog.rs:188-230` |
| K7 | Gate 0 is not literally inert: it still runs the pre-existing display client/device/subdevice/display-common allocation + read-only discovery; it does not call `ampere_evo_gates` | LOW: wording ambiguity; no new mutation | `ampere.rs:2594-2700` |
| K8 | `gate5_deny_dispatch` logs `G5Deny` but does not return; with both selector files present the legacy path still runs (today the legacy permit denies mutating actions) | LOW: G5 selector is not a hard mask | `ampere.rs:2596-2618` |
| K9 | `ac60d10` itself does not weaken the selector/4a proof: baseline empty, old dispatch name re-added is flagged; the needle change is a signature update only | PASS | `audit_gate_isolation.py:374`; `[A]` |

## K0 — the audited tip fails its own offline gate (HIGH)

**Evidence `[V]`:** on `45eccc7`, `cargo test --workspace` fails `x6_gate5_selector_is_a_distinct_deny_only_namespace` because `src/nvidia/tests/gate5_review.rs:368` still asserts `AMPERE_RS.contains("fn gate5_deny_dispatch()")`. `fdbc9dd` updated the `gate5_cross_model.rs` tripwire, but not this sibling. The test is stale, not the code; the fix is the prefix match `fn gate5_deny_dispatch(`.

`cargo fmt --check` also fails on `src/nvidia/src/gpu/display/flip_chain_model/tests.rs:421` and `src/nvidia/tests/fuzz_flip_chain.rs:366` (format-only). The generated-docs freshness audit reports **17 stale** docs on the tip (WDDM_STUB_INVENTORY, DISPLAY_DDI_AUDIT, KLOG_TAGS, MODEL_WIRING_AUDIT, KERNEL_STACK_FRAMES, BLOCKING_CALLS_AUDIT, KLOG_BUDGET, TEST_COVERAGE_MATRIX, UNSAFE_SAFETY_AUDIT, DISPLAY_TEST_COVERAGE_AUDIT, PCI_BUS_TOUCH_AUDIT, DEBUG_BREAK_AUDIT, KMD_WIRING_READINESS, IRQL_AUDIT, SYNTHETIC_EVENTS_AUDIT, GATE_ISOLATION_AUDIT, GATE_LEDGER). The audit branch fixes the test, formats the two files, and regenerates the 17 docs via their generators; the KMD lead must apply/cherry-pick those before the first run.

## K1 — RemoveDevice has no vblank drain (HIGH)

**Code `[A]`:** `dxgk_ddi_remove_device` stops the display-only timer, flushes, clears the active context, and joins the poller (`dxgk.rs:2366-2387`). It never calls `stop_vblank`/`vblank_chain::*`. Stop does drain before the join (`:2243-2255`); Surprise drains before clearing (`:7418-7424`). The wiring spec explicitly lists `RemoveDevice` and says "add a consult here; none exists today" (`SCANOUT_KERNEL_WIRING_SPEC.md:153`).

**Impact `[A]`:** on a remove-without-stop path, staged flip tokens are not retired, the chain is not disarmed, and a PDISP EN bit that was set cannot be cleared before the context is joined/freed. The completion poller join protects the poller, not the display ISR; the vblank chain state is dropped without a drain.

**Test `[V]`:** `remove_device_must_drain_vblank_chain_before_poller_join` fails on the tip.

**Fix `[A]`:** call `stop_vblank(&mut ctx.vblank_chain, &mut ctx.bar0_map, false)` (no MMIO on remove) **before** `clear_active_adapter_ctx`/`stop_hw_completion_poller`, matching the Surprise seat. If Remove always follows Stop, still make the seat idempotent and explicit.

## K2 — RestartFromTimeout replaces the chain (HIGH)

**Code `[A]`:** `dxgk_ddi_restart_from_timeout` calls `present_gate.note_tdr(false)` (which clears gate-6 permits) then `restart_after_tdr`; if it returns nonzero, the code installs `VblankChainState::new(0, 4, fw_flip_timing())` (`dxgk.rs:6887-6895`). The hardening checklist says Restart is **restart_after_tdr only**; the fresh chain resets `flip_chain.next_token` to 1, `last_emitted_token` to 0, counters, and the QPC anchor. It is `Active`, so a restart after Stop (terminal) can reopen submit/flip paths.

**Impact `[A]`:** an OS-visible fence can go backwards; a Stop-terminal chain can be silently re-armed; the TDR evidence counters are lost. The fresh chain also has no notifier/arm state, so it cannot complete a flip until separately re-armed.

**Test `[V]`:** `restart_from_timeout_must_not_replace_the_chain` fails on the tip.

**Fix `[A]`:** remove the `VblankChainState::new` fallback. Treat a wrong-state restart as an error (log a named `TdrPlan`/`TdrRst` code) and let the mode/start path build a fresh chain only at a real StartDevice. If a fresh chain is truly required, carry the fence/counter state and re-arm the proof path explicitly.

## K3 — teardown EN clear is dead because the permit is cleared first (HIGH, latent)

**Code `[A]`:** `note_stop`, `note_surprise`, and `note_tdr` call `clear_gate6_permits` (`present_gate.rs:290-350`). Stop/TDR/Surprise then call `consult_gate6(FlipChain)` and pass the result as `hw_permit` to `stop_vblank` (`dxgk.rs:2243-2253`, `:6833-6841`, `:7418-7423`). `stop_vblank` only clears the PDISP `LAST_DATA` EN bit when `hw_permit` is true (`vblank_chain.rs:932-940`). Therefore the teardown seat can never clear the bit it is supposed to clear; `tdr_reset` has no permit/EN clear at all (`:964-977`).

**Impact `[A]`:** if a gate-6 allow ever set EN, a subsequent Stop/TDR/Surprise leaves the display interrupt enabled while the chain is disarmed/torn down. The ISR `claim_vblank_atomic` does not consult the chain state; it can still ack/ring after teardown. D3 uses `note_power`, which does **not** clear gate-6, so D3 may take the clear path today, but Stop/TDR/Surprise cannot.

**Fix `[A]`:** treat EN clear as a de-initialization, not a gate-6 mutation: clear it unconditionally on Stop/TDR (never on Surprise, where MMIO is forbidden), or sample the permit **before** `note_stop`/`note_tdr`/`note_surprise`. Add a klog field for "EN clear attempted/succeeded."

## K4 — Probe is not permit-dominated; the isolation audit cannot see it (MED, fixed tool-side)

**Code `[A]`:** `bac8b20` removes `EvoGateAction::Probe` from the `experimental` set (`ampere.rs:2612-2625`). The `if experimental && !mutation_allowed` return no longer covers Probe; the gate-1 path proceeds to the display client/device/subdevice/display-common allocations and `ampere_evo_gates` (`:2695`), which allocates the `0xc670` display root (`:2413-2430`, `:1668-1700`). The strict gate-1 audit still PASSes because its `MUTATING_IDS` list contains instance memory, channel pushbuffer, DFP/DP/EVO controls — not RM object allocations; `ampere_evo_root` is explicitly an audited gate-1 function.

**Audit proof `[A]`:** `audit_gate_isolation.py`'s `mutation_permit_dominated` only checks that a `return` appears before `ampere_display_instance_memory_setup`/`ampere_evo_gates` in the probe text (`:330-350`). I tested both variants on a temporary worktree: with `Probe` in `experimental` the audit PASSes; with `Probe` out (the current tip) it PASSes. The condition is not sensitive to the semantic change. The gate-1 control audit is the functional check and PASSes; the isolation audit's claim "deny before selector-controlled allocation/EVO paths" is no longer true for Probe.

**Impact `[A]`:** if root/display-object allocation is allowed at gate 1 (the gate-1 audit's policy), there is no functional mutation; if the intent is "no RM allocation before the permit," it is a high gate-1 isolation regression. The audit must state which it is. The first real run's gate-1 readbacks therefore rely on the gate-1 control audit, not the isolation dominance check.

**Fix `[A]`:** either (a) keep Probe in `experimental` and accept that gate-1 readbacks do not run (contradicts `bac8b20`), or (b) split `ampere_evo_gates` into a read-only gate-1 prefix and a permit-gated gate-2 body, and make the isolation audit assert the prefix cannot reach a mutating call. Do not leave the textual check as the proof.

**G5-7b resolution `[V]`:** `tools/audit_gate_isolation.py` now carries a structural `gate1_proof`:
- It imports the gate-1 control audit's `GATE1_FUNCTIONS` and `MUTATING_IDS`, checks every 0x... literal in those functions, and rejects any control in the mutating set.
- It parses every `ampere_rm_alloc_r570` call in the gate-1 function set and requires an exact `(function, class)` entry in `GATE1_ALLOWED_ALLOCS`, with a justification. The five entries are the four display-discovery setup objects and the `0xc670` display root; the root is the only display-class allocation.
- It checks the instance-memory guard and the `gate<2`/`gate<3` dominance.
- It walks the probe's same-file reachable set and requires every named function to be in `GATE1_FUNCTIONS` or an explicit `GATE1_REACHABLE_ALLOW` entry with a reason; a new helper is a failure until reviewed.
- Fixtures: Probe in/out of `experimental` both PASS (the path is read-only either way); re-adding `ampere_gate5_dispatch` FAILS; a new mutating control in `ampere_log_output` FAILS; a new allocation in `ampere_evo_root` FAILS. The baseline stays `{"gaps": []}`.
- The KMD code is unchanged; the root/setup allocations are now explicitly allowlisted instead of being invisible to the proof.

## K5 — AND-delegation is safe but not the single predicate (MED, latent)

**Code `[A]`:** `G5MutationPermit::consult` computes `evaluate_gate5` with hard-coded `opt_in_present: false`, `lock_clear: false`, `completed_stage: 0`, `attempted_this_load: false`, then ANDs it with `present_gate.consult_gate6` (`ampere.rs:104-135`). The old permit (8e4d3dc) delegated only to `consult_gate6`.

**Impact `[A]`:** the AND can only deny more: `evaluate_gate5` returns `NoOptIn` unconditionally, so no input can make the result more permissive than the g6 half. That is safe. But it is not the T-a "single predicate": the g5 half is hard-coded and will keep denying after gate-6 persistence lands, so the first allowed 5a/5b stage is impossible until the duplicate is removed. The reason precedence also reports the g5 `NoOptIn` and hides the g6 reason.

**Fix `[A]`:** either remove the g5 half and map the 5a/5b stage onto the one persisted predicate, or replace the hard-coded `Gate5Inputs` with the same persisted opt-in/lock/progress/epoch read by `PresentGate`. Add a truth-table test: for every combination, `new_decision == Allow` implies `old_decision == Allow`.

## K6 — flush-on-probe-complete can block StartDevice (MED)

**Code `[A]`:** `ampere_display_probe` ends with `unsafe { klog::flush_to_evo_file() }` (`ampere.rs:2815`). `flush_to_evo_file` calls `flush_to_path`, which uses `ZwCreateFile(FILE_SYNCHRONOUS_IO_NONALERT)` and `ZwWriteFile` at PASSIVE (`klog.rs:188-230`). It has no timeout. The `at_or_above_dpc` guard only prevents the call at elevated IRQL; it does not make the I/O non-blocking. The call is once per probe (StartDevice), but `ampere_evo_gates` already flushes at each phase (`ampere.rs:2428-2477`), so the overall StartDevice does several synchronous writes.

**Audit `[V]`:** `tools/audit_blocking_calls.py --strict` PASSes with `new=0`, but it does not see the `flush_to_evo_file` helper as a blocking call; the "cannot block StartDevice" claim is therefore not established by the audit. Stop does not call the evo flush; Remove calls `flush_to_file` (a similar helper) at `dxgk.rs:2375`.

**Fix `[A]`:** bound the flush (e.g., a `StopBudget` phase/timeout or a deferred worker), or state the accepted StartDevice I/O latency explicitly. If the flush is only for evidence retention, move it after the gate-1 run's collection point or make it optional.

## K7 — gate 0 "inert" is narrower than literal (LOW)

**Code `[A]`:** with `gate = 0`, `action_for_gate(0)` is `Off`; the probe still allocates the display client/device/subdevice/display-common and runs the read-only discovery (`ampere.rs:2594-2700`), but it does not call `ampere_evo_gates` (the `Off` match arm only logs when `gate != 0`). `AmpDspIns` logs `u64::MAX` to prove instance memory is skipped. This is unchanged from before `bac8b20`.

**Impact `[A]`:** "inert" is true for instance memory/channel/EVO/PDISP; it is false for RM object allocation and read-only queries. The gate-1 audit's policy allows those allocations. If the operator expects zero RM objects at gate 0, the claim is wrong.

**Fix `[A]`:** state the meaning in the runbook ("no EVO/instance/channel/PDISP; pre-existing display discovery allocations remain"), or move the discovery allocation behind a separate read-only flag.

## K8 — G5Deny is logged, not enforced (LOW)

**Code `[A]`:** `ampere_display_probe` calls `gate5_deny_dispatch(present_gate)`, logs `G5Deny` on `Denied`, then continues to the legacy `evo_gate()` action (`ampere.rs:2596-2618`). The G5 selector is a separate namespace; it does not mask the legacy selector. Today the legacy mutating paths are still behind `evo_mutation_permit` (deny-all), so there is no mutation; the G5 denial is observational only.

**Impact `[A]`:** if both files are present, the G5 stage file does not disable the legacy selector. That is acceptable while the legacy permit denies, but the namespace interaction should be documented (or the G5 selector should early-return `Denied` when set).

## K9 — `ac60d10` does not weaken the proof (PASS)

- Baseline `tools/gate_isolation_baseline.json` is `{"gaps": []}`; the commit changes no baseline entry.
- The needle changes `fn gate5_deny_dispatch()` to `fn gate5_deny_dispatch(` because the function now takes `present_gate`; this is a signature update, not a relaxation of a semantic predicate.
- The audit still requires the separate selector file, `Gate5Selector` RmOnly/FullModeset, `evaluate_gate5(&Gate5Inputs`, `completed_stage: 0`, `requested_stage`, `G5Disposition::Denied`, and `ampere_gate5_dispatch` absent. Re-adding the old dispatch name in a temporary worktree produced `[NEW] g5_selector_alias_or_enabled` and exit 1; the current tip PASSes with `gate4a_present=False candidates=0 violations=0 new=0`.
- The 4a-selector unreachability is still proven by the selector mapping/model checks; no executor path was added. `[A]`

**Caveat:** the legacy `mutation_permit_dominated` text-order check remains, but it is no longer the only proof; the structural `gate1_proof` closes the K4 gap. `ac60d10` itself is not the cause.

## Drain-seat order vs the hardening checklist

| Checklist | Seat | Result |
|---|---|---|
| ResetFromTimeout before fence fixup | `tdr_reset` at `dxgk.rs:6833-6841` before the `hw_exec` fence loop | PASS |
| Stop before poller join | `stop_vblank` at `:2253` before `stop_hw_completion_poller` at `:2255` | PASS (EN clear caveat K3) |
| Surprise before clear | `stop_vblank` at `:7423` before `clear_active_adapter_ctx` at `:7424` | PASS (no poller join in this path; no MMIO permit) |
| D3 drain + fresh chain | `stop_vblank` at `:3402`, D0 fresh chain at `:3404` | PASS (fresh chain resets fence; confirm OS contract) |
| Restart restart_after_tdr only | `restart_after_tdr` plus fresh-chain fallback at `:6891-6895` | **FAIL** (K2) |
| Remove drain | no `stop_vblank` in `dxgk_ddi_remove_device` | **FAIL** (K1) |

## Reproduce

```sh
cargo test -p nv-win-core --test kmd_adoption_audit -- --ignored
# 2 failures: K1 RemoveDevice, K2 Restart fallback.
cargo test -p nv-win-core --test kmd_adoption_audit
# 0 passed, 2 ignored: normal suite stays green.
python3 tools/audit_gate1_rm_controls.py --strict   # PASS (9 functions)
python3 tools/audit_gate_isolation.py --strict       # PASS, baseline empty
python3 tools/audit_blocking_calls.py --strict       # PASS, new=0 (does not see the flush helper)
python3 -m unittest discover -s tests/parity -p 'test_audit_gate_isolation.py'  # 14 tests, gate-1 fixtures
```

## Re-audit of 4f46c3f (rebase on main 1a26629)

**Status `[V]`:** re-audited the KMD lead's tip `4f46c3f` with the K4 tool-side proof applied (`5692b70` in this branch). The K0 counterexamples now pass; K1/K2 review tests pass; the remaining notes are caveats, not blockers.

**Content-equivalence check `[A]`:** `git diff 3b0c443 4f46c3f -- kernel-wddm` and `-- tools` are **empty**, so the KMD adoption code and the audit tools are byte-identical. `git diff 3b0c443 4f46c3f -- src/nvidia` is **not empty**: 12 files (flip_completion_model + tests, modeset_transition_executor, present_model/vblank_notify tests, fuzz suites, gate5_executor_rehearsal, gate6b_chain). Those are main's A1/A8/modeset/fuzz changes already present on `main`, not adoption edits; the orchestrator's "only generator docs differ" is accurate for `kernel-wddm`/`tools` but not for `src/nvidia`. Audit the 4f46c3f behavior as the combined tree.

| Item | Status | Evidence |
|---|---|---|
| K0 | **PASS** | `gate5_review.rs` prefix fix; `kmd_adoption_audit` 2 tests pass `--ignored`; full workspace gate below |
| K1 | **PASS** | `dxgk.rs:2380-2384`: Remove drains `stop_vblank(..., false)` before `stop_hw_completion_poller`; test passes |
| K2 | **PASS** | `dxgk.rs:6920-6938`: `restart_after_tdr` only; no `VblankChainState::new` fallback; test passes |
| K3 | **PASS (caveat)** | Stop `:2250` true, D3 `:3401` true, TDR `control_vblank(..., false, true)` `:6863` before `tdr_reset`, Surprise `:7466` false, Remove `:2384` false. `stop_vblank`/`control_vblank` write EN only when the source is `HardwareHead` (`vblank_chain.rs:932-940`, `:720`); with no source the driver cannot have set it. |
| K4 | **PASS (tool side)** | `tools/audit_gate_isolation.py` structural `gate1_proof`; five allocations allowlisted with justifications; Probe in/out PASS; new mutating control/allocation FAIL; 14 parity tests; baseline empty |
| K5 | **PASS (caveat)** | `ampere.rs:101-120`: single `present_gate.consult_gate6`; no `evaluate_gate5` in KMD; audit needle `76ba693`/`771179a` follows it. The needle no longer asserts the stage mapping or `consult_gate6`'s deny-default; the deny-only `Gate5Disposition`/`gate5_deny_dispatch` type is unchanged and no executor exists. Add a mapping test if the permit ever executes. |
| K6 | **PASS (census caveat)** | `KLOG_CAP = 16384`; `flush_to_path` has the `at_or_above_dpc` guard, `FILE_SYNCHRONOUS_IO_NONALERT`, one `ZwWriteFile` of `min(total, KLOG_CAP)`; the K6 comment documents one <=16 KiB write. `tests/parity/test_gate1_flush_census.py` records the sites. The blocking audit still does not see the helper; this census is the tool-side visibility. |
| K8 | **PASS** | `ampere.rs:2594-2600`: a presented G5 stage file returns immediately after `G5Deny`; no legacy path runs |
| C-2 QueueDpc | **PASS** | `vblank_chain.rs:424`: `queue_dpc_at_dirql` runs after the admitted retrace loop and before `return 1`; `admit_one` may notify first, then the DPC is queued before TRUE |
| A6 re-arm | **PASS** | `vblank_chain.rs:1075-1100`: `restart_after_tdr` arms the proof chain/control first, then `flip_chain.restart_after_tdr`; `tdr_head` remembers the armed head; notifier stays invalid; `dxgk.rs:6926-6937` restores control intent after success |
| 6f8ac1e | **PASS** | `drain_to_notify` caps the pop loop at `HANDOFF_CAP`, the ring capacity (`isr_handoff_model.rs:42-43`); a quiescent ring drains identically, and a concurrent producer leaves the remainder for the next DPC instead of extending the loop. No behavioural loss. |

The K4 fix is in this branch as `5692b70`; the KMD tip does not include it yet. The K5 audit needle (`76ba693`) does not weaken the deny-only isolation proof, but the stage mapping is now only in the code comment/`G5MutationPermit::consult`, not in the audit.

## What this audit does NOT claim

- No VM, GPU or host run; gate 1 was not executed.
- No claim that the gate-1 readbacks are safe on silicon; the control audit is static.
- No full parity scorecard was run; the landing helpers run the batch gate.
- D3 fresh-chain fence continuity and the `flush_to_evo_file` latency are **UNVERIFIED**; the first run should record them.

## See also

- [GATE1_RM_CONTROL_AUDIT.md](GATE1_RM_CONTROL_AUDIT.md) — gate-1 read-only control table.
- [SCANOUT_KERNEL_WIRING_SPEC.md](SCANOUT_KERNEL_WIRING_SPEC.md) — power/TDR/stop join rules.
- [GATE6_INTEGRATION_REVIEW.md](GATE6_INTEGRATION_REVIEW.md) — Helper-2 interface-compat review.
- [`src/nvidia/tests/kmd_adoption_audit.rs`](../src/nvidia/tests/kmd_adoption_audit.rs) — the two failing source counterexamples.
