# Gate-5a RM-only dispatcher and persistent permit design (G-ACC-3)

**Status: design only `[A]`; no code path is enabled, no hardware write is added, and no VM/GPU action was run. This is the 5a subset of [GATE5_KERNEL_WIRING_DESIGN.md](GATE5_KERNEL_WIRING_DESIGN.md) and adopts the KMD lead's T-a seat design (`HANDOFF §0a187`, commit `fd2001f`).** Related: [GATE5_RM_SEQUENCE.md](GATE5_RM_SEQUENCE.md), [GATE5_ROLLBACK.md](GATE5_ROLLBACK.md), [GATE_ACCEPTANCE_AUDIT.md](GATE_ACCEPTANCE_AUDIT.md), [GET_ACTIVE_0X1F_ANALYSIS.md](GET_ACTIVE_0X1F_ANALYSIS.md).

## 0. Scope and non-goals

- **In scope `[A]`:** the exact-token stage `nvwin_g5_stage.txt` = `1` (`RmOnly`), the persistent opt-in/lock/progress/epoch/ack/journal state, the deny-before-first-mutation dispatcher, the 5a RM sequence (source-side `DP_CTRL` training, `DP_CONFIG_STREAM`, verify, undo), and the klog/journal evidence for one 5a transaction.
- **Out of scope `[A]`:** EVO channel allocation, NOP kick, bare UPDATE, scanout, hardware vblank, flip completion, 5b, and any AUX-only training. Gate 4a stays deny-only: AUX DPCD writes cannot train the source transmitter; `DP_CTRL` is a 5a call.
- **No KMD code is added by G-ACC-3** except the test-only guard that replaces the stale Z1 test. This document is the spec for the later implementation and for the orchestrator's go/no-go.

## 1. One predicate, stage + epoch (T-a alignment)

The KMD must not grow a second permission mechanism. The T-a design (`HANDOFF §0a187`, `fd2001f`) unifies the decision surface as follows `[A]`:

| Rule | 5a implementation | Existing source |
|---|---|---|
| Single predicate | `hw_gate::evaluate_gate5` is the stage policy; no caller passes the selector digit to `evaluate_gate` | `src/nvidia/src/hw_gate.rs` (`evaluate_gate5`, `Gate5Stage`) |
| Single state | `PresentGate` holds `{authorized_stage5, permit_epoch5}` beside `hw_kicks`, plus `current_epoch` | `kernel-wddm/src/dxgk/kmdod/present_gate.rs` |
| KMD delegation | `G5MutationPermit::consult` reads the persisted inputs and calls `evaluate_gate5`; the duplicate hard-coded decision is deleted at adoption | `kernel-wddm/src/gsp_session/ampere.rs` |
| Exact stage | Allow only when the requested stage equals the authorized stage; 5a (`RmOnly`, code 1) precedes 5b (`FullModeset`, code 2) | `evaluate_gate5` + the stage codes |
| Epoch | Allow only when `permit_epoch5 == current_epoch`; the epoch advances on stop/TDR/surprise/restart | `present_gate.rs` clear seats |
| Regression | A lower-stage request after a higher grant clears authorization and advances the epoch; it never inherits | T-a design |
| Lifetime | StartDevice is a fresh deny; `note_stop`, `note_tdr(true)`, `note_surprise`, and `reset_for_restart` clear the permit and advance the epoch | `present_gate.rs:312-346` and `:75` |
| Once per load | `attempted_this_load` is set before the first mutation; a second attempt in the same load denies | `evaluate_gate5` |
| Deny before write | Every seat consults the predicate before its first mutating RM call; a deny logs and returns with zero mutations | T-a seat list |

`evaluate_gate5` currently takes `completed_stage` / `attempted_this_load`, not an epoch. The T-a design puts the epoch comparison around the predicate in `PresentGate`; the implementation must either (a) add `permit_epoch`/`current_epoch` to `Gate5Inputs`, or (b) check the epoch in `consult_gate5` before calling `evaluate_gate5`. This choice is an open question (§7); it must be made once, not per seat.

## 2. Persistent state

The files are separate from the legacy EVO namespace (`nvwin_evo_gate.txt`, `nvwin_evo_kick_ok.txt`, `nvwin_evo_lock.txt`). The 5a dispatcher must never read the legacy `nvwin_evo_lock.txt` as its own lock `[A]`.

| File | Format | Writer | Reader / failure behavior |
|---|---|---|---|
| `nvwin_g5_optin.txt` | exactly one byte `1` | human/operator | absent, empty, longer, or not `1` ⇒ `Deny(NoOptIn)` |
| `nvwin_g5_lock.txt` | exactly one byte `B` (busy) or `D` (done) | dispatcher | `B` at load ⇒ `Deny(NeedAckCrash)` until a human clears it; `D`/absent ⇒ lock clear |
| `nvwin_g5_ack.txt` | exactly one byte `A` | human after an abrupt boot | only consulted when the previous boot was abrupt; absence keeps `NeedAckCrash` |
| `nvwin_g5_progress.txt` | magic `G5P1`, version, `completed_stage` (0/1/2), `epoch` (LE32), CRC32 | dispatcher, write-ahead | absent/malformed/CRC-bad ⇒ stage 0 + fresh epoch (deny) |
| `nvwin_g5_journal.txt` | append-only bounded records: intent/result, stage, epoch, step id, status, timestamp | dispatcher | absent ⇒ no completed transaction; malformed tail is ignored, never guessed |

- **Write-ahead `[A]`:** write the lock `B` and the journal intent before the first mutating call; write the journal result and the progress file only after the step and its readback succeed. A crash leaves `B`, so the next boot denies until the human acts.
- **Atomicity `[A]`:** the implementation must use bounded, non-paged file I/O at PASSIVE_LEVEL and a write-through/rename pattern that cannot leave a half-written progress file that validates. The exact WDK primitive is an open question (§7); do not use a paged allocation on a DPC/ISR path.
- **Epoch `[A]`: `current_epoch` is per adapter lifetime, initialized on StartDevice, advanced by the clear seats, and persisted in the progress file so a restart cannot make an old authorization current again. A progress file with an older epoch is stale and denies.
- **No silent retry `[A]`:** a stale `B`, a bad CRC, or an epoch mismatch is a stop-and-report condition, not a retry.

## 3. Dispatcher flow (pseudocode)

```text
StartDevice:
  state = read_g5_files()                 // opt-in, lock, ack, progress, journal tail
  selector = exact_token(nvwin_g5_stage.txt)   // '1' = RmOnly, '2' = FullModeset, else Disabled
  if selector != RmOnly: return Disabled
  permit = consult_gate5(RmOnly, state)   // evaluate_gate5 + epoch
  if permit != Allow: log G5Deny; return  // zero mutating calls

  if state.previous_boot_abrupt && !state.ack_present: log G5Deny; return
  write_lock('B'); journal_intent(stage=5a, epoch)
  set_attempted_this_load()
  plan = plan_sequence_with_options(GSP_RM) filtered to Gate5aRm
  if plan contains any Gate5bRm step: fail_closed (design assertion)

  for step in plan:
      if consult_gate5(RmOnly, state) != Allow: rollback(completed_prefix); Held; return
      status = issue(step, budget(step))
      journal_result(step, status)
      if status != NV_OK: rollback(completed_prefix); Held; return

  readback = DP_GET_LINK_CONFIG; require requested lane/BW
  dpcd = read 0x202-0x204; require CR/EQ/symbol-lock/align per active lane
  persist_completed_stage(1); write_lock('D'); journal_done()
```

The trigger is a bounded PASSIVE_LEVEL G5 transaction, not `SetVidPnSourceAddress` at DIRQL and not the ISR `[A]`. The 5a run does not allocate EVO channels, does not publish a method stream, and does not touch scanout or vblank.

## 4. 5a seat table

Every row is `consult gate5 BEFORE the first mutating write`; the budget and the rollback step come from [GATE5_RM_SEQUENCE.md](GATE5_RM_SEQUENCE.md) and [GATE5_ROLLBACK.md](GATE5_ROLLBACK.md) `[A]`.

| Step | Control | Mutation | Permit seat | Budget | Undo on failure |
|---|---|---|---|---|---|
| `GetActive` precondition | `0x73010c` | read-only | consult before any 5a write | 50 ms | — |
| `AssignSor` | `0x731152` | SOR route assignment | yes | 250 ms | no unassign; journal the assignment |
| `AuxSinkPowerD0` (conditional) | AUX `DP_AUXCH_CTRL` `0x731341` | sink DPCD power | yes | 150 ms | AUX D3 (`0x600=2`) |
| `NotifyLtStart` / `NotifyLtEnd` | `0x73138f` | LT bracket | yes | 50 ms | re-issue end if start completed |
| `DpCtrlTrain` | `0x731343` | source training (RM) | yes | 2000 ms/attempt, ≤3 | `DP_CTRL` lane 0 / disable |
| `DpConfigStream` | `0x731362` | stream params (computed) | yes | 50 ms | re-issue with `bEnableOverride=0` |
| `VerifyLinkConfig` | `0x731360` | read-only | no new mutation, still inside the permit | 50 ms | — |
| `AuxPostLtAdjust` (conditional) | `0x731341` | sink adjust | yes | 200 ms | reverse the AUX writes |
| Undo path | per row | reverse completed prefix | yes (undo is mutating) | per step | leave `B` + Held if undo fails |

No row in this table is an EVO allocation, a kick, an UPDATE, or a scanout write `[A]`. `GET_ACTIVE` is the precondition that proves "no boot display active"; it is currently blocked by G1-B1 (see [GET_ACTIVE_0X1F_ANALYSIS.md](GET_ACTIVE_0X1F_ANALYSIS.md) and the exact read-only stage in [GET_ACTIVE_PROBE_STAGE.md](GET_ACTIVE_PROBE_STAGE.md)).

## 5. Failure, rollback, and crash

- **Deny `[A]`:** zero mutating calls, `G5Deny` with stage and reason, no lock write, no journal mutation.
- **Step failure `[A]`:** stop the plan, run the undo of exactly the completed mutating prefix via `rollback_plan`, keep the lock `B` if the prefix is not proven clean, and report `G5Fail`/`G5Rb`. Do not blind-retry a synchronous control; the `OverBudgetSaturated` rule from [GATE5_RM_SEQUENCE.md](GATE5_RM_SEQUENCE.md) applies.
- **Timeout `[A]`:** mark Held, leave `B`, and let a human decide. A late completion must not be treated as success for the next step.
- **Crash `[A]`:** `B` persists; the next StartDevice sees `previous_boot_abrupt`/`lock_clear=false`, requires `nvwin_g5_ack.txt`, and denies otherwise. The progress file's epoch prevents a pre-crash authorization from becoming current.
- **Stop/TDR/surprise/restart `[A]`:** `note_stop`/`note_tdr(true)`/`note_surprise`/`reset_for_restart` clear `authorized_stage5`, advance `current_epoch`, and persist the new epoch. A 5a permit is never inherited across one of these events.
- **Exactly-once finalization `[A]`:** the journal `done` record and the progress write happen once, after verify; a replay of the journal tail must not mark a failed step complete.

## 6. Klog and evidence

- Extend the existing change-only `GateKick` record with `stage` and `epoch`; do not add a new tag in this design `[A]`.
- Keep `G5Deny` (stage/reason), `G5Jnl` (intent/result), `G5Rb` (undo), `G5Fail` (stop), and the existing `EvoSafe` path. The klog budget audit must stay shrink-only.
- A 5a PASS is `[VM]` only after a real run with the decoder not FAIL and the readback recorded. This document itself is `[A]`/`[V]`; it is not evidence that 5a works.

## 7. Implementation order and open questions

Proposed order `[A]`:

1. **Offline guard (G-ACC-3, done):** replace the stale Z1 test with `guard_gate5_stage_policy_is_independent_and_ordered`; test-only, no gate code change.
2. **Epoch decision:** add epoch inputs to `Gate5Inputs` or check epoch in `consult_gate5`; add property tests for stale epoch/regression.
3. **Persistent codecs:** bounded file readers/writers and CRC tests; deny-all if any file is malformed.
4. **Dispatcher behind the exact token:** still deny-all until persistence is wired; a tripwire test fails when it lands.
5. **5a executor:** only `Gate5aRm` steps; assert no `Gate5bRm` step and no EVO call; real rollback.
6. **GET_ACTIVE discriminator:** the 16-byte R570 read (see analysis doc); this is a read-only VM probe and needs approval.
7. **Gate 4a deny run:** the umbrella precondition; then a 5a VM run.

Open questions that must be answered before code `[A]`:

- Should `evaluate_gate5` take the epoch, or should `PresentGate` compare it? One predicate, one place.
- Which Windows kernel file primitive gives bounded atomic write-through/rename at PASSIVE_LEVEL, and what is the maximum journal size?
- Does a clean StopDevice write `D` or leave `B`? T-a says stop clears authorization; the spec must state the lock byte on a clean stop.
- Is `attempted_this_load` persisted, or is the lock `B`/journal the only crash evidence?
- Does 5a allocate the `NVC670` display root, or reuse the gate-1 read-only root? The current audit assumes RM-only 5a; the seat must be explicit.
- Does `ASSIGN_SOR` before any EVO core-channel allocation trigger the `nvkms-evo.c:5562` resume hang on a GPU with a boot display? The GET_ACTIVE "no active display" precondition is the mitigation until OQ-4 is settled.
- What is the exact 5a completion definition: `DP_CTRL` status only, `DP_GET_LINK_CONFIG` equality, and/or DPCD `0x202-0x204` lane status? The audit requires all three; the executor must record which one failed.
- Which journal record ordering proves "exactly once" across a crash: intent before write, result after readback, `done` after progress? Define the replay rule.

## 8. Go/no-go summary

**NO-GO for 5a implementation today `[A]`.** The blockers are gate 4a never run, GET_ACTIVE `0x1f` unresolved, no persistent state code, no dispatcher, no crash-ack path, and no 5a VM evidence. This design closes the "what to build" question; it does not close any of those blockers by itself.
