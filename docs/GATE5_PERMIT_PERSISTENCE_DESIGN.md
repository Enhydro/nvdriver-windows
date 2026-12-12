# Gate-5 permit persistence / Allow-path design

**[A] DESIGN ONLY — no code.** Extends `GATE5A_DISPATCHER_DESIGN.md` §1–§3 with the persistence and Allow-path decisions the dispatcher left open (§7). Nothing here is implemented; the KMD seat today (`gate5a_executor.rs`, `ampere.rs` deny dispatch) denies unconditionally. Clean-room: open headers/nouveau + this repo's pure models only.

## Decision 1: epoch check placement (dispatcher §1 open choice)

**Chosen: (b) — epoch checked in the KMD consult wrapper, not inside `evaluate_gate5`.** Rationale: `evaluate_gate5` (`hw_gate.rs`) is a pure stage policy over `{opt_in, lock_clear, abrupt, ack, completed_stage, attempted, requested}` that is already pinned by exhaustive unit tests; epoch is *persistence* state (per-adapter lifetime + persisted progress file), owned by `PresentGate` per the T-a design. Putting epoch in `Gate5Inputs` would make the pure predicate depend on file-format details and churn its pinned tests. The wrapper `consult_gate5(stage, state)` in the KMD:

1. reads persisted state (below),
2. denies immediately if `state.progress_epoch != state.current_epoch` (stale authorization),
3. otherwise delegates to `evaluate_gate5(Gate5Inputs{…})`.

A gate-6 authorization (`consult_gate6`) must never satisfy this wrapper (G5-7 finding 1): the wrapper accepts only `Gate5Stage` values.

## Decision 2: persisted files (dispatcher §2, ratified)

| File | Format | Write timing |
| --- | --- | --- |
| `nvwin_g5_optin.txt` | exactly `1` (1 byte) | human only; never written by KMD |
| `nvwin_g5_lock.txt` | `B` busy / `D` done (1 byte) | `B` write-ahead before first mutation; `D` only after persist-completed |
| `nvwin_g5_ack.txt` | exactly `A` (1 byte) | human only, after abrupt boot |
| `nvwin_g5_progress.txt` | `G5P1` magic, version u8, completed_stage u8 (0/1/2), epoch LE32, CRC32 (LE32, over preceding bytes) | after successful stage completion + readbacks |
| `nvwin_g5_journal.txt` | bounded append records (intent/result, stage, epoch, step id, status, elapsed) | intent before each mutating step; result after |

Separate namespace from legacy EVO files; the dispatcher must never read `nvwin_evo_lock.txt` as its lock.

## Decision 3: Allow-path state machine

```text
StartDevice: state = read_all()          // absent/malformed => deny-shaped defaults
  opt_in=false, lock_clear=false, completed=0, epoch=fresh
selector != RmOnly  => Disabled (zero calls)
permit = consult_gate5(RmOnly, state)     // epoch check, then evaluate_gate5
permit != Allow     => log G5Deny; return // zero mutating calls, lock untouched

write lock 'B'                            // write-ahead
journal intent (stage=1, epoch)
attempted_this_load = true                // in-memory latch, set BEFORE first mutation;
                                            // excluded from per-step re-checks (see below)
for step in Gate5aRm-filtered plan:
    re-check epoch/stop against the CAPTURED initial Allow before EVERY
    step (attempted_this_load excluded from re-consult: evaluate_gate5
    denies attempted loads with OutOfOrder, so a literal re-evaluation
    would halt after step 1 — Hardening minor on fdbc10a)
    journal intent(step)
    issue(step) within step_budget
    journal result(step, status, elapsed)
    on failure/hang: rollback(completed_prefix); seal Held; STOP (lock stays 'B')
readbacks (GET_LINK_CONFIG + DPCD 0x202-0x204) must match requested config
persist progress {completed_stage=1, epoch}   // write-ahead rename, CRC last
write lock 'D'; journal done; seal Clean
```

Stage 2 (`FullModeset`) is the same machine with `completed_stage` required == 1 and the 5b envelope appended after the 5a sequence; it cannot be entered from stage 0 (evaluate_gate5 enforces).

## Decision 4: failure taxonomy (all fail-closed, no silent retry)

| Condition | Decision | Residue |
| --- | --- | --- |
| opt-in absent/malformed/too long | `Deny(NoOptIn)` | nothing written |
| lock `B` at load, no ack | `Deny(NeedAckCrash)` | human must clear/ack; KMD never auto-clears |
| progress absent/malformed/CRC-bad | stage 0 + fresh epoch ⇒ stage policy denies unless completed==0 cell | reported via klog `G5Deny` reason; never guessed |
| epoch mismatch (stale progress) | Deny before predicate | authorization dropped; epoch advances via clear seats |
| attempted_this_load already set | `Deny(OutOfOrder)` | once-per-load honored even if files look clean |
| step RM status != NV_OK / hung > budget | rollback prefix, seal Held, lock stays `B` | SOR assignment retained (no unassign exists) |
| write of lock/progress fails | treat as Deny before any mutation (lock) / Held after (progress) | never proceed on assumed persistence |

## Open questions (not guessed)

- **Atomic write primitive: RULED (KMD lead).** Temp-file + rename-overwrite: `ZwCreateFile(nvwin_g5_progress.tmp, GENERIC_WRITE, FILE_SHARE_READ, CREATE_ALWAYS)` → write fixed record (≤64 B stack buffer) → `ZwFlushFileBuffers` → close → `ZwSetInformationFile(FileRenameInformation, ReplaceIfExists=TRUE, same-directory)` (classic class 10). NTFS directory-entry swap is atomic: the name resolves to fully-written new or untouched old, never torn. CRC32 then guards corruption/bitrot (keep magic+version+exact-size+CRC validation on read). CRC-last in-place (option b) is rejected: it destroys the last-good record including the epoch high-water mark on exactly the crash case. Dual-slot (c) rejected as unnecessary complexity for a single-record file. Progress record: single-record replace (latest epoch/stage only); journal: single-record replace unless audit history is later required (then fixed ring, e.g. 64×64 B, per-record CRC+seq, torn slot malformed-skip, never unbounded append). First-ever boot: epoch=1 in memory, deny-all (no record validates), first authorization writes epoch=1 via rename; epoch 0 never validates.
- **Journal file growth:** bounded ring in file vs fixed-size records with wrap marker — dispatcher §2 says bounded append; exact capacity/rotation is a KMD storage decision (recommendation: fixed record size, wrap = new epoch segment, never overwrite unsealed tail).
- **Ack UX:** who writes `nvwin_g5_ack.txt` after an abrupt boot (operator via debugger share?) — process decision for the orchestrator, not code.
- `current_epoch` initialization: RULED epoch=1 first-ever boot (absent progress denies all; epoch 0 never validates). Remaining: epoch advance triggers at clear seats (stop/TDR/surprise/restart) per dispatcher §1 — no further ruling needed.

## Verification owed when implemented

Exhaustive state-machine tests over (optin × lock × ack × completed × attempted × epoch-match) in the pure core (`evaluate_gate5` wrapper mirror), file-format golden vectors (progress CRC), torn-write simulations (every prefix length of progress file ⇒ deny or old-valid, never new-invalid-accepted), and the gate-isolation audit proving permit-return dominates the executor seat.
