# Mode-change flush wiring (F-A7) — design note `[A]`

**Status: INTERFACE OK (KMD lead rulings: Q1 current-timing getter,
Q2 confirm last after sampler, Q3 CommitVidPn-only, Q4 CommitVP `d`
counter, Q5 flush-on-deny); implementing core-first, then separated
kernel glue. Stack-only; lead rebases + runs the sole Windows gate.** Evidence: `[A]` static analysis of this tree
(`wt/kmd3-modechange` at `f812c120`) plus public Microsoft Learn WDK
docs `[D]` (fetched 2026-12-12, URLs below). No kernel file is touched
by this note. Stack-only; needs the KMD lead's Windows gate on the
exact final SHA. No `[VM]`/`[H]` claim anywhere in this lane.

## 1. Defect (pre-existing on main, found by Reviewer-3)

`kernel-wddm/src/vblank_chain.rs:1828` `flush_for_mode_change` and
`:1860` `confirm_mode_change` have **zero callers** in
`kernel-wddm/src/dxgk.rs` (grep-verified on this tree). The
CommitVidPn seat (`dxgk.rs:3302`, `dxgk_ddi_commit_vid_pn`) records
the commit and, on SUCCESS + gate-6a Allow + head 0 / `D3DDDI_ID_ALL`
+ awake readback, re-arms head 0 (`arm_head`, `set_head_running`),
then refreshes the notifier snapshot. Scenario: a flip token is
queued; a CommitVidPn changes topology/timing and succeeds; the arm
seat re-arms the head; the queued token still carries the old
timing/address; core `mode_change_pending` is never set, so
`stage_flip` keeps queueing behind the stale head
(`flip_chain_model.rs:639-641` is the `ModeChangePending` refusal that
never fires), and the old-mode token can complete `Flipped` on a
new-mode retrace proof. `docs/STAGE_B_FLIP_WIRING_PLAN.md` §1 S6 row
and commit C1 describe flush/confirm at this seat as part of the
stage, so the seat is missing work, not new scope.

## 2. Contracts

### 2.1 WDK `[D]`

- `DxgkDdiCommitVidPn` "makes a specified video present network
  (VidPN) active"; returns `STATUS_SUCCESS` on success, otherwise an
  appropriate NTSTATUS such as `STATUS_GRAPHICS_INVALID_VIDPN_TOPOLOGY`.
  IRQL: `PASSIVE_LEVEL`.
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_commitvidpn>
- `DXGKARG_COMMITVIDPN`: `AffectedVidPnSourceId` = one source, or
  `D3DDDI_ID_ALL` = "the entire new VidPN must be made active or the
  entire current VidPN must remain active" as a single transaction.
  Per-source: paths from other sources are unchanged and need not be
  inspected. `MonitorConnectivityChecks`: under `D3DKMDT_MCC_ENFORCE`
  with a disconnected output, leave the active VidPn in place and
  return `STATUS_GRAPHICS_INVALID_VIDPN_TOPOLOGY`.
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_commitvidpn>
- `DXGKARG_COMMITVIDPN_FLAGS` (already pinned in
  `src/common/abi/src/wddm_args.rs:143-146`): bit 0
  `PathPowerTransition`, bit 1 `PathPoweredOff`.
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_commitvidpn_flags>

Repo consequence `[A]`: the current variant never refuses CommitVidPn
(always SUCCESS from `kmdod::vidpn::commit_vidpn`, arm seat is
SUCCESS-no-arm on gate deny; B1/B2 refusal held out per G5-7, see
`dxgk.rs:3308-3323` comments and `stageb_c1_arm_seat_pinned`). This
design **does not change the returned status** — `st` is returned
unchanged on every path below.

### 2.2 Core flip-chain semantics `[A]` (`flip_chain_model.rs`)

- `flush_for_mode_change_into` (`:1179`): requires `Active` (else
  `Stopped`), `timing.valid()`, `ts_ns != 0`, monotonic ts — all
  checked **before any mutation**. On success: installs the new
  timing, marks queued tokens `SupersededPending`, deterministically
  emits every staged token now (A7 fix, stamped `ts_ns`; caller-cancelled
  keep `Cancelled`), clears on-screen/in-flight/programmed state,
  sets `mode_change_pending = true`. Irreversible by design: retired
  tokens cannot be un-retired.
- `stage_flip` (`:639`): while pending, submits refuse
  `Err(ModeChangePending)` — checked right after the `Stopped` check,
  before buffer/format checks.
- `confirm_mode_change` (`:1232`): `Active` only; clears the flag.
  Idempotent on an already-clear flag.
- `restart_after_tdr` (`:1153`) clears the flag; `drain_into`
  (Stop/TDR) clears programmed/on-screen state but does not touch the
  flag (state becomes `DrainedByTdr`/`Stopped`, submits refuse
  `Stopped` regardless).
- Kernel wrappers (`vblank_chain.rs:1828/1860`): flush stamps
  `now_ns(state)` (≥1 clamp, A9), uses the 776 B pool scratch via
  `*_into` (`#[inline(never)]`, never on stack), adds the retired
  count to `flip_retired`, then `publish(state)`. Confirm is a pure
  flag clear with codes 0/1/2. Both documented
  PASSIVE..DISPATCH under `state_lock`; pinned by
  `seat_flush_publishes_after_clear` in `gate5_review.rs`.

## 3. Proposed wiring (dxgk.rs CommitVidPn seat only)

One `state_lock` hold (existing `lock_raise_to_dpc()` at `dxgk.rs:3332`),
PASSIVE entry IRQL `[D]`, brief ≤DISPATCH hold per existing seat
discipline. Inside the existing `st == SUCCESS` + non-null guard
(unchanged), after parsing `DxgkArgCommitVidPn` (already done):

1. **Decide** (pure core function, §5) from: commit SUCCESS (true by
   guard), affected ∈ {0, `u32::MAX`}, gate-6a decision (existing
   consult), head-awake readback (existing), `PathPoweredOff` flag,
   flush code, arm/run codes.
2. **Flush before arm**: when the decision says flush, call
   `vblank_chain::flush_for_mode_change(&mut ctx.vblank_chain, timing)`
   *before* `arm_head`/`set_head_running`/`sample_notifier_snapshot`.
   Same lock hold; no nested lock acquisition; no allocation (pool
   scratch `*_into`); no blocking wait; no `MmMapIoSpaceEx` and no new
   unmap — flush performs zero MMIO. (The pre-existing sampler call in
   this seat is unchanged and untouched by this lane.)
3. **Arm as today** (existing awake/`set_head_running` branches,
   `note_arm_failure` on nonzero codes — unchanged).
4. **Sample as today** (`sample_notifier_snapshot`, unchanged).
5. **Confirm after success**: when the decision says confirm, call
   `vblank_chain::confirm_mode_change(&mut ctx.vblank_chain)` as the
   last step of the seat, still under the same hold, so submits
   reopen only once flush + arm + snapshot for the new mode are all
   done. Return `st` unchanged.

**Collision flags for the lead:** step 2/3 *does* touch the arm seat
block in `dxgk.rs` (insert before `arm_head`, confirm after
`set_head_running`/`sample_notifier_snapshot`); it does **not** need
`program_and_ack_head`, the submit seat, or `ampere.rs`. Expected
kernel diff: one hunk in `dxgk_ddi_commit_vid_pn` (~15 lines), one
counter + accessors in `vblank_chain.rs` near `arm_failures`
(§6, separate from the F-A2/A3/A5 functions), zero changes to the
flush/confirm wrappers themselves. Ready to rebase onto the lead's
fix-series tip; no shared-function edits.

## 4. Decision / failure table

| Case | Flush | Arm | Confirm | Rationale `[A]` |
|---|---|---|---|---|
| Commit ≠ SUCCESS | no | no (existing) | no | Contract: current VidPN remains active; old tokens still valid |
| Affected ∉ {0, ID_ALL} | no | no (existing) | no | Other-source paths unchanged `[D]`; single-source miniport |
| SUCCESS, head 0/ID_ALL, gate **deny** | **yes** | no (existing SUCCESS-no-arm) | **no** | New topology is active per dxgkrnl even though we do not arm; stale tokens must retire; pending fail-closes submits until an Allow commit confirms |
| SUCCESS, `PathPoweredOff` | **yes** | `set_head_running(false)` (existing) | **no** | Head off: no scanout; pending until a powered commit confirms |
| SUCCESS, Allow, awake, flush ok, arm+run ok | yes | yes | **yes** | Normal modeset completion (§3) |
| SUCCESS, Allow, awake, arm/run fail | yes (done) | attempted | **no** | Leave pending; counted via existing `note_arm_failure`; next SUCCESS commit re-flushes (idempotent, empty queue) → re-arm → confirm |
| SUCCESS, Allow, not awake | yes | `set_head_running(false)` (existing) | **no** | As powered-off |
| Flush rejects (code 1 no chain / 2 model reject) | attempted | per existing branch | **no** | Code 1: no chain, pending is moot. Code 2 (`Stopped`): submits refuse `Stopped` anyway. Counted (§6), never swallowed. Tokens (if any) were *not* mutated — core checks precede mutation (§2.2) |
| Confirm rejects (code 1/2) | yes (done) | yes | attempted | Counted (§6). `Stopped` refuses submits regardless; TDR restart clears pending (§2.2) |

Rollback: there is no token rollback — flush completion is
deterministic and irreversible (A7). The safe rollback state is
*pending*: submits refuse `ModeChangePending` (fail-closed) and the
next successful CommitVidPn retries flush→arm→confirm. CommitVidPn's
own status is never altered by flush/confirm outcomes (variant
never-refuse rule, §2.1), so a flush failure cannot wedge dxgkrnl's
topology transaction; it only keeps our fail-closed gate shut and is
counted.

TDR/stop interplay `[A]`: stop (`stop_vblank`) and TDR (`tdr_reset`)
drain under the same `state_lock`, so flush/arm/confirm can never
interleave mid-drain — ordering is lock-serialised. A flush issued
while `DrainedByTdr` rejects `Stopped` (code 2, counted, no confirm);
`restart_after_tdr` clears pending when it reopens submits, which is
correct because the mode change was already committed pre-TDR.
StopDevice after a flush with no confirm: chain is `Stopped`,
pending is inert, counted rejects only.

## 5. Core decision logic (test-first, nv-win-core)

New pure module in `src/nvidia/src/gpu/display/` (name for lead:
`mode_change_model.rs`, registered in `display/mod.rs`): a
table-driven `plan_commit_seat(...)` decision over plain inputs
(commit success, affected-is-head0-or-all, gate allowed, powered-off
flag, head awake, flush code, arm code, run code) returning an
ordered step enum (`SkipAll` / `FlushOnly` / `FlushArmConfirm` /
`FlushArmNoConfirm{reason}` …). Ordering invariant owned by the
model: flush strictly before arm, confirm strictly after arm success
and only on the Allow+awake+powered path. `FlipChain`-level sequence
tests (queued token → plan → flush → `ModeChangePending` refusal →
confirm → submit accepted; old token never `Flipped` after flush on
a later vblank) reuse the landed chain directly.

Named mutants (each RED for the right reason, restored after, tree
clean): M1 confirm-before-arm (ordering swap in the plan), M2
flush-on-failed-commit, M3 confirm-on-arm-failure, M4
confirm-on-powered-off, M5 flush-after-arm. ≥3 required; all five
listed for the lead to trim.

Kernel glue stays thin: the handler executes the plan's calls in
order; the plan is the only logic. Source pin in
`src/nvidia/tests/gate5_review.rs` (normalized-code pattern,
`normalized_code` `:1428`): within the normalized
`dxgk_ddi_commit_vid_pn` body, exactly one
`flush_for_mode_change(` call site and exactly one
`confirm_mode_change(` call site, with flush < `arm_head` < confirm;
and zero such calls elsewhere in `dxgk.rs`. **Known limits (honest):**
text pins are best-effort — normalization strips comments/strings so
needles cannot be smuggled in comments, but aliasing/indirection
could evade them, and the pin proves call-site presence/order in
source, not runtime reachability (gate/awake branch coverage is the
core decision tests' job). KNOWN LIMIT (Reviewer-3 L2): the pins
prove normalized source ORDER and single call sites, not brace
nesting or dominance — dedenting the arm call below the
`if gate_allows` block, or wrapping the flush call in a dead
branch, would keep the order needles passing; the core decision
tables remain the executable branch evidence. Runtime counter
behavior is likewise not text-pinned (a gate-denied flush wrongly
counted in `CommitVP` d, or a confirm placed under a dead
`false && should_confirm` branch, both survive the pins); the
behavioral proof for counting/reachability is the Windows gate.
The gate binding scan likewise cannot see rebinding via macros or
non-`let` patterns (e.g. match/if-let bindings or closures
capturing a shadow); behavioral proof is the Windows gate. A `SetTimingsFromVidPn` flush is **out of
scope** here: that DDI's per-path feedback semantics differ and its
handler decodes no timing today; flagged as follow-up if the lead
wants it (§7 Q3).

## 6. Timing source and klog (decisions requested)

**Timing argument.** `flush_for_mode_change` needs a `FlipTiming`.
No new timing is decodable at this seat today: the functional VidPn
handle is opaque, `kmdod::vidpn::commit_vidpn` parses no path/mode
data, and the chain's construction timing is the fixed firmware
raster (`fw_flip_timing()`, `dxgk.rs:300`, whose comment already
anticipates replacement "at modeset flush"). Completion proof never
depends on the timing value (scanline estimation only, §2.2 usage).
Two options:

- **(recommended) Pass the chain's current timing** — purely
  supersede + blank + pend, timing unchanged. Needs a core getter
  (`FlipChain::timing()`) + a thin kernel accessor
  (`current_flip_timing(state) -> Option<FlipTiming>` near the flush
  seat in `vblank_chain.rs`). When the gate-5 modeset executor lands
  EDID timing, the seat passes that instead — one-line change.
- Pass `fw_flip_timing()` — valid today, zero new accessors, but
  would *revert* the chain timing to the firmware raster after any
  future executor-installed timing.

**Klog.** No new tag (no growth). `CommitVP` fields are
a=arm_failures, b=unwind_count, c=s2_refusals, **d=0 (free)**.
Propose: new sticky `mode_change_failures` counter in
`VblankChainState` (flush-reject + confirm-reject increments, kernel
accessor beside `arm_failures()`), emitted in `CommitVP` d. Retired
superseded tokens already land in `flip_retired` via the existing
flush wrapper. Alternative: fold into `note_arm_failure` (zero new
counter) — less diagnosable; lead's call.

Also flag: kernel `confirm_mode_change` does not `publish(state)`
(unlike flush). Submit seats read the chain directly under
`state_lock`, so no proof-snapshot staleness arises `[A]`; leaving
the wrapper untouched unless the lead wants a publish added.

## 7. Questions for the lead's interface OK

- **Q1 (timing):** current-chain-timing accessor (recommended) or
  `fw_flip_timing()` pass-through?
- **Q2 (confirm placement):** after `sample_notifier_snapshot` as
  proposed (submits reopen only with refreshed snapshot), or
  immediately after `set_head_running`?
- **Q3 (scope):** CommitVidPn-only flush this lane (proposed), with
  `SetTimingsFromVidPn` as a flagged follow-up — or both now?
- **Q4 (klog):** `CommitVP` d = new `mode_change_failures` counter
  (proposed), or fold into `arm_failures`?
- **Q5 (gate-deny flush):** flush-on-deny leaving pending stuck until
  an Allow commit (§4) — accept, or flush only on the Allow path?

Implementation after OK, per brief: core decision + host tests +
mutants first (RED→GREEN), then thin separated kernel hunks + pin,
offline gate on my tip (fmt core, clippy, workspace tests, stack
audit, parity checks with loadavg guard), report tip SHA + tree to
lead/A/B. Lead integrates/rebases onto the fix-series tip and runs
the sole Windows gate.
