# Gate Acceptance Audit (G-ACC-1)

**Evidence class of this document: `[A]` static reading of repo docs and code, plus `[V]` existing offline test results cited from the repo. This audit ran no VM, no GPU and no host action. Every `[VM]` and `[O]` item below is quoted from the cited HANDOFF or doc entry; nothing here was re-observed.**

- Tree audited (G-ACC-1): `wt/g-acc-1` from `wt/g5-7-review` `5a7662f` (= `main` `97c6c70` plus the G5-7d review commit). **G-ACC-2 re-audit:** `wt/g-acc-2` on `main` `661a24d` (G-ACC-1 cherry-picked as `224ab01`); kernel source re-read there. `HANDOFF.md` now records the 17:13/17:25 facts in `§0a187`; the blocker table below is updated to current main.
- Evidence tags: `[VM]` = disposable VFIO Windows VM run (physical GPU passed through, not bare metal). `[O]` = observed or reported by a human or the orchestrator, not independently captured. `[H]` = bare-metal physical silicon, **as AGENTS.md §1 defines it**. `[A]` = static analysis. `[V]` = offline test. `[HOST]` = host-side preflight or journal.
- **Nothing mutating is approved by this document.** It is an audit and a go/no-go checklist only.

## 0. Headline

1. **Gate 1 and gate 2 have `[VM]` evidence on the RTX 3070 `GA104` VFIO guest (gate 1 #165 and #170, gate 2 #165 and repeated on #170).** Gate 3 has `[VM]` evidence (build #166 NOP consumed, build #167 interlock). Gate 4 has `[VM]` evidence but it is a **mutating legacy bare-UPDATE run** that the runbook now forbids. Gate 4a has no run at all. Gate 5 has no run and no KMD executor. Gate 6 does not exist as a runbook gate.
2. **The desktop is not presentable yet.** The latest `[VM]` observations (recorded in HANDOFF `§0a187`, consolidated in §5) show Explorer `AppHang` 1002 about 2m20s after enable, with DWM's token thread blocked and zero `nvdriver_umd64`/`D3DKMT` frames. That points at **no hardware flip or vblank-token completion** (R1). Nothing in the repo proves hardware-sourced flip completion today; the only vblank path that exists is a software or inferred one (§4).
3. **Several repo docs overstated evidence (corrected in G-ACC-2, see §4).** The largest were the `[H]` tags on VFIO-VM runs in `PARITY_AND_UNLOCKS.md`, the `on hardware` wording in `GATE_STATUS.md`, and an unreproducible "16-byte `GET_ACTIVE` buffer" defect in `GATE_STATUS.md`. §3 lists them with corrected tags.
4. **Both 5a and 5b are NO-GO.** For 5a the blocking items are a missing gate 4a deny-confirmation `[VM]`, no KMD dispatcher for the exact-token stage selector, the permit's persistent state not wired, and an unexplained `GET_ACTIVE` `0x1f`. **Z1, Z2, Z3 and Z4 are fixed on main `661a24d` (audit-time)** (Z1 by the independent `evaluate_gate5` policy, `6077c54`; Z2/Z3 by `4cf90ba`/`b4146e9`, vectors `(20, 947, 6796)`; Z4 by `22e1e00`/`b4146e9`, e2e uses `hardware_vblank_proven`). 5b inherits every 5a blocker plus the hardware-vblank source (OQ-2), scanout/alignment, notifier and rollback gaps. See §6 and §7.
5. **Gate 6 as proposed needs tightening** (§2). The most important changes: separate "scanout" from "presentation", name the observer evidence and the counter budgets before the run, and rename the gate because "gate 6" already means the PE hygiene gate in `GPU_BRINGUP_GUIDE.md` and HANDOFF.

## 1. Gate definitions in force

Authority: [GATE_ESCALATION_RUNBOOK.md](GATE_ESCALATION_RUNBOOK.md) §0 (digit table), §6 (4a and 5a/5b, proposed), and [GATE5_READINESS_REVIEW.md](GATE5_READINESS_REVIEW.md) Review 4.

| Gate | Selector | Meaning | Mutating? | Runbook status |
|---|---|---|---|---|
| 1 | `nvwin_evo_gate.txt` = `1` | class list, display root, root caps, head/display readback | read-only | runnable (§4 of runbook) |
| 2 | `2` | gate 1 + Core and one Window push-buffer/channel allocation, no submission | allocation (RM objects) | runnable (§5) |
| 3 | `3` + `nvwin_evo_kick_ok.txt`=`1` | gate 2 + one NOP kicked Core-first | **kick** | runnable (§5) |
| 4 | `4` | gate 2 + NOP **and bare UPDATE** | **mutating, legacy; never 4a** | forbidden (§0) |
| 4a | `5` on deny-only builds | deny-only isolation; no allocation, kick or UPDATE | none | not run |
| 5a | none assigned | RM-only link bring-up (`ASSIGN_SOR`, `DP_CTRL` train, `DP_CONFIG_STREAM`, verify) | RM mutating, no EVO | proposed (§6) |
| 5b | none assigned | EVO modeset, scanout, hardware vblank, flip | EVO mutating | proposed (§6) |
| 6 | none | proposed "desktop presents through full WDDM" (§2) | — | does not exist yet |

The `4` and `9` digits are forbidden on any build (runbook §0 and §2.1). Digit `5` only denies, and only on deny-only builds.

## 2. Gate 6: critique and tightened definition

The proposal (6a scanout, 6b flip chain with hardware flip tokens, 6c cursor/gamma/CSC/mode change, 6d lifecycle, 6e evidence packet) is the right shape. These problems need fixing before it can be accepted:

| # | Problem in the proposal | Tightened wording |
|---|---|---|
| C1 | "full scanout and display" conflates two claims: the surface reaches the panel (scanout) and DWM stays healthy (presentation). A panel can show a frame while DWM hangs. `[A]` | Split 6 into **6-S** (scanout: 6a and the static part of 6c) and **6-P** (presentation: 6b, the flip chain, and an AppHang-free desktop). Both must pass; 6-S alone is not "desktop works". |
| C2 | "hardware-sourced vblank" has no defined source for 6b. The repo's current answer is `vblank_notify_model` plus notifier `FINISHED` and `LAST_DATA` retrace inference, which is **not a hardware readback** (GATE5_READINESS_REVIEW Review 3, OQ-3). The OQ-2 vector (`NV2080_CTRL_CMD_INTERNAL_INTR_GET_KERNEL_TABLE`) is UNVERIFIED on GSP-RM. | 6-P requires the **flip-completion token to come from a hardware interrupt path whose source is named and probed** (OQ-2 vector or an explicitly accepted equivalent), and the run must record which path fired. An inference-only path is not enough for 6-P. |
| C3 | "no AppHang for ≥10 min under normal use" has no workload, no start event, and no counters. | Define: start = Explorer and DWM both responding after sign-in; workload = scripted, named (e.g. window drag, menu open, one `Win+D`); pass = zero Application 1002 events in the window, DWM not in a token wait for >5 s on any sample, and the workload completed. |
| C4 | Counters are thresholded or change-only. `0a179` already records that an absent `ScanC`/`QcfC`/`PresHwQ` record does **not** prove the DDI was never called. | Every 6-P counter must be unthrottled or carry a call count that is exact, with the budget written into the run plan before the run. Absence is evidence only when the count is exact. |
| C5 | 6c "other EDID modes" has no mode list and no rollback. | List the modes (1920×1080@60 first, then the panel's other preferred or standard modes from its EDID), and require a rollback to the last good mode after each change. |
| C6 | 6d says "returning cleanly to BasicDisplay". The Basic Display fallback is black when enabled from start (GATE_STATUS "Known defects"; orchestrator report), so the human cannot observe sign-in. `[A]` | Add a precondition: **the observation path works** (a visible sign-in on a configuration the operator has tested) before any 6e claim. Otherwise 6e is impossible. |
| C7 | 6e does not say who observes or how it is recorded. | Define the packet: photo or video of the panel at 1920×1080@60 at each step, the observer's name or role in the run record, the klog ring copy with the exact counters, the host AER/VFIO journal, and the guest event log. Tag as `[VM]` + `[O]`. Never `[H]` unless bare metal. |
| C8 | Missing: sleep/resume and TDR. Stop/restart is in 6d but power is not. | Add 6-L: S3/sleep and resume, one TDR injection (named, bounded), each returning to a presentable state with rollback. |
| C9 | Name collision: "gate 6" already means `PE hygiene gate 6/6` (`GPU_BRINGUP_GUIDE.md:5`, HANDOFF `0a…` offline gates). | Rename: use `G6` (or "desktop gate") in the runbook, and reserve "gate 6" for the digit ladder if ever needed. |
| C10 | Gate 6 presumes 5b, and 5b presumes 5a evidence (runbook §6 umbrella). | Gate 6 inherits all umbrella preconditions (a)–(f) of runbook §6, including gate 4a deny-confirmation `[VM]`. |

**Tightened gate 6 (proposed):** 6-S (scanout of the WDDM primary after `CommitVidPn` and `SetVidPnSourceAddress`, 1920×1080@60, hardware-sourced completion per C2) → 6-P (flip chain with named hardware completion source, AppHang-free under the C3 workload for ≥10 min) → 6-M (cursor, gamma/CSC, mode change over the C5 list with rollback) → 6-L (disable/enable, stop/restart, sleep/resume, one bounded TDR, each back to a presentable state, C8) → 6-E (C7 evidence packet). Every step is one gate run with its own HANDOFF entry (runbook §2.2).

## 3. Per-gate audit

### 3.1 Gate 1 — classes, root, caps, readback (digit `1`)

**(a) Acceptance:** RM `NV_OK` for the display root (`0xc670`) and caps; `SYSTEM_GET_ACTIVE` per head returns `NV_OK` with displayId 0 for an inactive head (`ctrl0073system.h:646-647`, `nvkms-rm.c:1337-1345`, cited in `kernel-wddm/src/gsp_session/ampere.rs:1985-1990`); connected displays and `DFP_GET_INFO` consistent with a DP-A sink on SOR. Evidence: `[VM]` klog, the `EvoGate`/`EvoRoot`/`EvoCaps` records. The `GET_ACTIVE` head check is the criterion the runbook currently cannot satisfy.

**(b) Evidence:**
- Root `0xc670` allocates, caps `0x24`, classes `0x1f` status with one `INVALID_ARGUMENT` `[VM]` — HANDOFF `§0a156` (gate 1 #165 result).
- #170 readback: supported `0x7f00`, connected `0x800`, DFP `0x0208001b` (DP link-BW code 4, link NONE) `[VM]` — HANDOFF `§0a170` (line 148) and `§0a169` (lines 164–166).
- `EvoAct` heads 0–3 return RM status `0x1f`, raw displayId 0, which is **not** the documented `NV_OK` empty-head result `[VM]` — HANDOFF `§0a169` (line 164).
- Open-source comparison: `nvkms-rm.c` sends the same 20-byte struct with `subDeviceInstance` 0 and flags 0 (`ampere.rs:1985-1990` comment) `[A]`.
- Encoder/codec: `src/nvidia/src/gpu/display/head_readback.rs:55` (`SYSTEM_GET_ACTIVE_SIZE = 20`), `:146` (short-output check) `[A]` `[V]`.

**(c) Overstatements:** see §4 rows O3 and O4 (the "16-byte" boot-probe claim).

**(d) Gate 1 blockers:**
- G1-B1 (`0x1f` unexplained): **open**, but G-ACC-3 re-ranked the leading hypothesis. The R570 nouveau header defines a **16-byte** `NV0073_CTRL_SYSTEM_GET_ACTIVE_PARAMS` (`NV: r570/nvrm/disp.h:213-219`), while our codec uses the 620.85 **20-byte** struct with `staleSorIndex` (`head_readback.rs:17,55`). The command ID (`0x73010c`) and the 0x18 RPC relay match R570; the params size does not. A 16-vs-20-byte read-only probe is the discriminator; the params-offset suspect (`0x18` vs `0x28`) remains secondary. See [GET_ACTIVE_0X1F_ANALYSIS.md](GET_ACTIVE_0X1F_ANALYSIS.md). Offline artefact: the 16-byte codec variant is added in `head_readback.rs` (not wired, default unchanged) and the exact read-only stage is [GET_ACTIVE_PROBE_STAGE.md](GET_ACTIVE_PROBE_STAGE.md); the KMD call site must not change until the probe returns.
- G1-B2 (**fixed in G-ACC-2**): `RM_DISPLAY_CTRL.md:73` says the diagnostic and REA paths both use the 20-byte buffer; `GATE_STATUS.md:37` said the boot-probe path used 16 bytes. That claim was removed: the encoder is 20 bytes at `ampere.rs:1984`–`2007`, and `head_readback.rs:1027` pins `SYSTEM_GET_ACTIVE_SIZE == 20` `[V]`. The only remaining `GET_ACTIVE` issue is G1-B1.

### 3.2 Gate 2 — channel allocation, no UPDATE (digit `2`)

**(a) Acceptance:** Core `NVC67D` and Window `NVC67E` allocate with status 0, push-buffer registration succeeds, PUT/GET both 0, no method submitted, teardown leaves no RM object. `[VM]` klog `EvoAlloc` stages.

**(b) Evidence:** build #165 gate 2 `[VM]`: Core PB register status 0, Core `NVC67D` status 0 in 4 ms, Window PB and `NVC67E` status 0, Core PUT/GET `0/0` — HANDOFF `§0a156`. Repeated on #170 `[VM]` — HANDOFF `§0a170`–`§0a171`. The `§0a171` gate-2 restart exceeded the poll deadline (9m11s), a separate defect (§4 O6).

**(c) Overstatements:** none found in `GATE_STATUS.md` row 2; its "Alloc itself is not blocked" is accurate for the observed runs.

**(d) Gate 2 blockers:** B-restart: the restart poll must key on the guest boot marker, per `GATE_STATUS.md` "Known defects". Offline artefact: a `[V]` test for the poll state machine (command accepted / shutdown observed / new boot observed / deadline expired, with no retry after deadline).

### 3.3 Gate 3 — one NOP kick, interlocked (digit `3`, plus `nvwin_evo_kick_ok.txt`=`1`)

**(a) Acceptance:** exactly one NOP consumed, Core first then Window, GET equal PUT, no fault, the interlock logs `EvoSafe` with `a=0`, and the lock file is persisted and cleared correctly. It proves consumption, **not** completion or scanout.

**(b) Evidence:**
- Build #166 `[VM]`: both channels consume a NOP, Core PUT 0→4 and GET 4, Window PUT 0→4 and GET 4 — HANDOFF `§0a156` (lines 266–270).
- Build #167 interlock `[VM]`: `EvoSafe a=0` (flag `1`, lock free, first run), then the NOP kick — HANDOFF `§0a159` (line 244).
- Code: `ampere.rs:165` `evo_kick_begin`, `ampere.rs:43` `evo_gate` (one byte) `[A]`.

**(c) Overstatements:** `GATE_STATUS.md:13` says "#167 interlock pass `EvoSafe a=0` **on hardware** `[VM]`". The run was a VFIO guest, not bare metal. Corrected: `in a VFIO VM [VM]`. See §4 O2.

**(d) Gate 3 blockers:** G3-B1: the evidence covers consumption only. Offline artefact: none needed for 3; completion evidence belongs to gate 5 (`GATE_STATUS.md` row 3).

### 3.4 Gate 4 — bare UPDATE (digit `4`): legacy, mutating, **forbidden**

**(a) Acceptance (historical):** none. The runbook says digit `4` is never written for 4a and the legacy bare UPDATE is not a valid step (runbook §0, §2.1).

**(b) Evidence:** `[VM]` on build #167: both channels consume NOP+UPDATE, GET `0xc` — HANDOFF `§0a160` (line 237), and the user then reports the monitor "stops showing an image" `[O]`.

**(c) Overstatements:** `GATE_STATUS.md` row 4 is correct to say "Diagnostic only" and "Do not repeat bare UPDATE". No overstatement, but the row shows a `[VM]` result for a run the runbook now forbids. Keep it as history; do not cite it as gate 4 progress.

**(d) Blockers:** none for gate 4 itself. The lesson stays: a digit-4 log can never be presented as 4a (runbook §6).

### 3.5 Gate 4a — DP training, deny-only isolation

**(a) Acceptance (runbook §6):** on a deny-only build, digit `5` records `Evo4a a=0x1` and reaches **no** allocation, kick or UPDATE; decoder `--expect 4a` gives WARN "deny-only confirmed; training NOT run". Any `EvoAlloc`/`EvoKick` in a digit-5 log is an isolation FAIL. **Umbrella precondition (a) for 5a and 5b is that this is recorded `[VM]` on the exact build lineage.** Training acceptance (trained and aligned on each lane, payload ≥ 3564 Mbps for 1920×1080@60 at 24 bpp) belongs to 5a.

**Why AUX-only 4a cannot produce training evidence `[A]`:** AUX/DPCD writes program the sink only. The source transmitter is programmed by RM `DP_CTRL` (`0x731343`), which is a 5a call; the AUX `dp_link_model` planner cannot train the source. A green 4a run is therefore isolation evidence, never training evidence. G5-3 tiers `DP_CTRL` as `Gate5` for the same reason.

**(b) Evidence:**
- Gate 4a has **not run** on any build `[VM]` — GATE_STATUS.md row 4a ("None").
- Offline: `tools/audit_gate_isolation.py` and `docs/GATE_ISOLATION_AUDIT.md` prove the dominance `[A]` `[V]`; `GATE5_READINESS_REVIEW.md` Review 4 row 2 says gate-9 legacy is removed `[V]`.
- Scripted-DPCD rehearsal in `first_modeset_model` `[V]`.

**(c) Overstatements:** none found, but `GATE_STATUS.md` row 4a's blocker text says "needs approved run after `GET_ACTIVE` semantics are resolved". That is correct and is the reason 4a cannot yet be scheduled.

**(d) Gate 4a blockers:**
- G4A-B1: the deny-only build is not deployed. Offline artefact: a `[V]` gate run and a deploy plan, to be reviewed by the orchestrator.
- G4A-B2: `GET_ACTIVE` `0x1f` unresolved (G1-B1).

### 3.6 Gate 5a — RM-only link bring-up (proposed; no EVO, no UPDATE)

**(a) Acceptance:** `SYSTEM_GET_ACTIVE` read and "no boot display active" recorded; `ASSIGN_SOR` (`0x731152`) readback gives SOR and protocol; `DP_CTRL` train (`0x731343`) with `NOTIFY_LT` (`0x73138f`); `DP_CONFIG_STREAM` (`0x731362`) with **computed** watermark and symbols; verify (`DP_GET_LINK_CONFIG` `0x731360` equals requested; DPCD `0x202`–`0x204` lane status CR, EQ, symbol lock and align on every active lane; payload ≥ 3564 Mbps); undo path (`DP_CTRL` lane count 0, stream disable, link down) at least planned. No EVO channel allocation, no kick, no UPDATE. Decoder `--expect 5a` FAILs on any `EvoAlloc`/`EvoKick`.

**(b) Evidence:** no `[VM]` run. The plan is `[A]` (`GATE5_RM_SEQUENCE.md`, `gate5_rm_sequence_model.rs`), the order and codecs are `[V]` (`GATE5_READINESS_REVIEW.md` Review 3 "Verified correct" list, carried into Review 4). Z1/Z2/Z3/Z4 are fixed on main `661a24d` (audit-time) `[V]`; they are no longer 5a blockers. The remaining 5a blockers are §6 rows 1–3 and 6–13. The focused dispatcher/permit spec is [GATE5A_DISPATCHER_DESIGN.md](GATE5A_DISPATCHER_DESIGN.md).

**(c) Overstatements:** none found in the gate 5 docs; they say "NO-GO" and "not runnable" explicitly. `GATE5_READINESS_REVIEW.md` Review 4 rows 7 and 3 (computed values, permit) are the honest status.

**(d) Gate 5a blockers:** see §6.

### 3.7 Gate 5b — EVO modeset, scanout, hardware vblank (proposed)

**(a) Acceptance:** after 5a evidence, Core and Window allocated under `NVC670`, the G5-2 method stream encoded, the G5-5 scanout session programmed (pinned VRAM, 1024-byte aligned, one format), the G5-4 latched vblank armed and proven (ISR-latched address matches before any counter advances), flip. Journal records `G5Jnl`/`G5Rb`/`G5Fail` present. Decoder caps at **WARN**. A PASS exists only as the runbook §8 conjunction: decoder not-FAIL, no hard stop, and a human `[VM]` observation of the panel at 1920×1080@60.

**(b) Evidence:** no run. Models and tests only `[V]` (G5-2, G5-4, G5-5, G5-6, `run_full_ladder_e2e` Y1–Y5 fixed; Z1–Z4 fixed on main `661a24d`; GET_ACTIVE `0x1f` open). The KMD does not issue any of it.

**(c) Overstatements:** O9 has been resolved in G-ACC-2: the e2e now calls the watermark calculator and uses `hardware_vblank_proven`; the wording was corrected to "new e2e path; the legacy rehearsal is unchanged and not wired" in `GATE5_READINESS_REVIEW.md`.

**(d) Gate 5b blockers:** N1 (hard-coded `INST_VRAM = 0x0200_0000` at `kernel-wddm/src/gsp_session/ampere.rs:2702`), X5 alignment (256 B in G5-2 vs 1024 B in G5-5, UNVERIFIED which hardware needs), OQ-2 probe, X9 handle agreement, K2 for HPD/`DP_IRQ`.

### 3.8 Gate 6 — desktop presents through full WDDM

**(a) Acceptance:** §2, 6-S / 6-P / 6-M / 6-L / 6-E.

**(b) Evidence:**
- Candidate deploys `[VM]`: GetScanLine self-deadlock fix (`§0a176`–`§0a177`) and no-fake-vblank / `QueryCurrentFence` (`§0a178`–`§0a179`). Both deployed in place; post-sign-in result not captured at the time of those entries.
- Synthetic 60 Hz timer removed from full WDDM `[A]` (`§0a178`, "Removed the `ControlInterrupt2` path"); the display-only `DISPLAYONLY_VSYNC` remains as the single allowlisted synthetic source (`SYNTHETIC_EVENTS_AUDIT.md`) `[A]` `[V]`.
- `§0a179` read-only events: Application 1002 count 0, System 1001 count 0, System 4101 count 0 over 20 minutes, with `CtrlInt2` ×4 and no `KdVsync` `[VM]` — this window ended at sign-in, before any Explorer session existed, so it proves nothing about presentation.
- Recorded in HANDOFF `§0a187` (17:13–17:20) `[VM]`: Explorer 1002 about 2m20s after enable, DWM Token thread blocked in `NtTokenManagerThread` waiting for kernel flip tokens, zero `nvdriver_umd64`/`D3DKMT` frames. Consolidated in §5 and `HANDOFF_PENDING_ENTRIES.md`.
- Recorded in HANDOFF `§0a187` (17:25–17:26) `[VM]`: build `1f7a96e5` (DbgBreakPoint-free, **no flip fix**) was enabled and Explorer AppHung/respawned within ~63 s; the user then set the standing rule **"only deploy with the flip fix"** `[O]`.

**(c) Overstatements:** `DWM_HANG_INVESTIGATION.md:48` says "Fixed offline (`1ab0dba`)". That is `[A]` `[V]` for the offline fix only; the in-place deploy result is unobserved. Correct wording: "fixed offline `[V]`; deployed in place `[VM]`; effect on presentation not observed `[VM]`".

**(d) Gate 6 blockers (ranked):**
1. **G6-B1 (R1): no hardware flip or vblank-token completion.** The only completion sources are software or inferred (`§0a178`, `vblank_notify_model` offline design not connected to an interrupt). Offline artefact: a `[V]` state machine that completes a flip token only from notifier `FINISHED` **and** a hardware-latched address, with the OQ-2 probe as its named source; then the KMD wiring commit that connects it (the tripwire forces re-review).
2. **G6-B2: no 5a/5b evidence.** Gate 6 inherits §6.
3. **G6-B3: counter design.** Thresholded counters (C4). Offline artefact: exact per-DDI call counts for the 6-P set, plus a `[V]` test that the counters are not throttled.
4. **G6-B4: observation path.** Basic Display black when enabled from start (C6). Offline artefact: a preflight that records which path is observable before a run; no offline fix for the panel itself.
5. **G6-B5: no post-sign-in evidence for a flip-fixed build.** The `0a179` lineage now has post-sign-in hang evidence (`§0a187`: 17:13 AppHang, R1), but no build with the flip fix exists to observe. Process blocker: needs a flip-fixed build plus an observed sign-in run, `[VM]` + `[O]`.
6. **G6-B6: shutdown hang on #169** (single #170 sample did not recur; `GATE_STATUS.md` "Known defects"). Not a gate-6 blocker by itself, but a 6-L blocker.
7. **G6-B7: restart poll** (9m11s, §3.2). Affects every run's evidence.

## 4. Overstatement register (corrected in G-ACC-2; kept as the audit trail)

Corrected tags follow §0 (`[VM]` for VFIO runs; `[H]` only for bare metal). File:line is the audit-time location; corrected docs may shift lines. The Status column records where each item was corrected; no item is left for a follow-up except the owner's HANDOFF consolidation.

| ID | File:line | Quote (abridged) | Problem | Corrected evidence tag / wording | Status (G-ACC-2) |
|---|---|---|---|---|---|
| O1 | `docs/PARITY_AND_UNLOCKS.md:29` | Blackwell 2 "Wave 16 Live Silicon Verified `[H]` (`0x2b85` RTX 5090)" | `reports/wave16-live-umd-bringup.md:6` describes a KVM/QEMU VM with the GPU passed through, so this is `[VM]`. | `[VM]` ("live silicon" = real GPU, VM run). | **Fixed**: all 21 `[H]` occurrences in the document → `[VM]`, with an evidence-tag note. |
| O2 | `docs/GATE_STATUS.md:13` | "#167 interlock pass `EvoSafe a=0` on hardware `[VM]`" | `on hardware` contradicts the `[VM]` tag and the VFIO setup. | "...in a VFIO VM `[VM]` (`§0a159`)". | **Fixed** at `GATE_STATUS.md:13`; pointer to this audit added. |
| O3 | `docs/GATE_STATUS.md:37` | "The boot-probe path sends a 16-byte buffer (`kernel-wddm/src/gsp_session/ampere.rs:2464`)" | Line 2464 is a scratch-copy loop. On `main` the encoder is 20 bytes (`ampere.rs:1984`–`2007`) into a 64-byte buffer. `RM_DISPLAY_CTRL.md:73` also says 20 bytes. Unreproducible on this tree. | Remove the claim; keep the G1-B1 suspect. | **Fixed (citation)**: the claim was removed from `GATE_STATUS.md:37`. G-ACC-3 re-opened the *size* question: R570 expects 16 B, our codec sends 20 B — see [GET_ACTIVE_0X1F_ANALYSIS.md](GET_ACTIVE_0X1F_ANALYSIS.md). |
| O4 | `docs/GATE_STATUS.md:37` | "The 16-byte path explains the boot-probe failure `[A]`" | Causal claim with no `[V]` test and no build identified. | Downgrade to "possible cause, UNVERIFIED `[A]`". | **Fixed**: paragraph rewritten; residual `0x1f` cause explicitly UNVERIFIED. |
| O5 | `docs/PARITY_AND_UNLOCKS.md:39`–`45`, `:51`, `:55`–`:60` | Many rows tagged `[H]` for VFIO runs (e.g. `:55` "Live Verified `[H]` on RTX 5090 ... 0 BSODs") | Same definition conflict as O1. | `[VM]` throughout, unless a bare-metal run is documented. | **Fixed**: `[H]` → `[VM]` throughout; no bare-metal run is documented. |
| O6 | `docs/PARITY_AND_UNLOCKS.md:59` | "WDDM 2.4 display DDIs live started `[H]`" | Display DDIs started in a VFIO VM. | `[VM]`. Keep "live monitor scanout is Wave 17" (accurate). | **Fixed**: row is now `[VM]`. |
| O7 | `docs/PARITY_AND_UNLOCKS.md` "Waves 21–27" section | "Live RTX 5090 silicon parity verified for Vulkan 1.4, OpenGL 4.6, D3D12 ..." (no tag) | Untagged "verified" claim; no run ID; no tag. | `[VM]` and the run/report reference. | **Fixed**: sentence now says `[VM]` and cites `reports/wave17-20-cuda-winml-strata-qwen4.md`. |
| O8 | `docs/DWM_HANG_INVESTIGATION.md:48` | "Fixed offline (`1ab0dba`) and deployed in place (§0a177)" | "Fixed" overstates an offline commit whose presentation effect is unobserved. | "Offline fix `[V]`; deployed in place `[VM]`; presentation effect not observed `[VM]`." | **Fixed** at `DWM_HANG_INVESTIGATION.md:48`; pointer to this audit added. |
| O9 | `docs/GATE5_READINESS_REVIEW.md:143` (Review 3, Y1 row) | "... on the path that replaced the legacy rehearsal" | At audit time Z3/Z4 were open, so "replaced" overstated the new path. Z3/Z4 are now fixed on main. | "New e2e path; the legacy rehearsal is unchanged and not wired." | **Fixed**: wording corrected, pointer added; Z3/Z4 fixed by `22e1e00`/`b4146e9`. |
| O10 | `HANDOFF.md` | No entry for the 17:13 AppHang / R1 observations (last entry was `§0a184` at 12:41) | Recorded only in the orchestrator message at audit time. | Owner adds a HANDOFF entry before a guest change. | **Recorded**: HANDOFF `§0a187` now has the 17:13–17:20 and 17:25–17:26 bullets. Paste-ready consolidation in [HANDOFF_PENDING_ENTRIES.md](HANDOFF_PENDING_ENTRIES.md). |
| O11 | `docs/PARITY_STATUS.md:11` | "WDDM DDI & Display Coverage | PASS | display slots wired=35/35 null=0" | "PASS" is a mechanical slot-wiring metric, not a working display; gates 5b/6 have no run. The dashboard's own caveat (`:117`) says offline green is not runtime verification. | Label the summary "slot wiring only; scanout/presentation `[VM]` pending". | **Fixed** in the generator input `tools/generate_parity_dashboard.py` and `docs/PARITY_STATUS.md` regenerated. |

Not overstated, checked: `GATE_STATUS.md` rows 1, 2, 4, 4a and 5 (their own blocker text is accurate); `PARITY_CHECKLIST.md:30` ("live monitor scanout still pending"); `GATE5_READINESS_REVIEW.md` Review 4 go/no-go verdicts; `PARITY_STATUS.md:3` and `:117` carry the correct offline-only caveat (O11 is about the row label, not the caveat).

## 5. Current `[VM]` and `[O]` facts (recorded in HANDOFF `§0a187`)

These are the facts the owner recorded; the consolidated paste-ready text is in [HANDOFF_PENDING_ENTRIES.md](HANDOFF_PENDING_ENTRIES.md).

- Boot to LogonUI and hot-enable at the desktop are clean on the USB3 enclosure, 0 storage events `[VM]` `[O]`. Earlier USB2-era storage resets were a separate masking cause.
- Explorer `AppHang` 1002 recurs about 2m20s after enable (17:13:14) `[VM]`. DWM Token thread blocked in `win32u!NtTokenManagerThread ← dwmcore!ProcessKernelTokens` awaiting kernel flip tokens; zero `nvdriver_umd64` and zero `D3DKMT` frames in the captured stacks `[VM]`. Reading: **R1, no hardware flip or vblank-token completion, is the hang mechanism** `[A]`, now the working attribution.
- The 17:25 post-deploy freeze: candidate `1f7a96e5` (without the flip fix) was enabled at 17:25:34; Explorer AppHung and respawned by 17:26:37 `[VM]`. **User rule: "only deploy with the flip fix"** — no further `.sys` deploys until the flip-completion chain is implemented and offline-verified `[O]`.
- Basic Display is black when the adapter is enabled from start, so sign-in cannot be seen `[O]`. The practical path is disable-at-login → visible sign-in → enable at desktop `[VM]` `[O]`; the adapter is currently disabled at the desktop.

## 6. Go / no-go for the next mutating VM step (5a RM-only)

**Nothing mutating is approved by this audit.** The next VM step must be read-only or a human-approved plan.

| Stage | Scope | Verdict | Why (ranked in §7) |
|---|---|---|---|
| **5a** | RM-only: `ASSIGN_SOR`, `DP_CTRL` train, `DP_CONFIG_STREAM`, verify, undo. No EVO allocation or kick. | **NO-GO** | Gate 4a deny-confirmation missing; no KMD stage dispatcher; persistent permit state not wired (Z1–Z4 fixed); `GET_ACTIVE 0x1f` unresolved; restart poll and preflight evidence |
| **5b** | EVO modeset: root/channels, G5-2 stream, G5-5 scanout, G5-4 hardware vblank, flip | **NO-GO** | All 5a blockers, plus no named/probed hardware vblank source (OQ-2), N1 instance memory, X5 alignment, X9 handle agreement, K2 HPD/RPC, no run |
| **Gate 6** | Desktop presentation, flip chain, mode changes, lifecycle, evidence packet | **NO-GO** | Inherits 5a/5b; R1 flip-token completion missing; observation path black; no post-sign-in evidence |

| # | Check | Status | Blocks 5a? |
|---|---|---|---|
| 1 | Gate 4a deny-confirmed `[VM]` on the exact build lineage (runbook §6 precondition a) | **not run** | yes |
| 2 | Exact-token stage selector `nvwin_g5_stage.txt` parsed and dispatched (KMD) | parser and deny-only namespace present; **no dispatcher** (tripwire `tripwire_kmd_has_no_gate5_dispatcher_yet` still in force) | yes |
| 3 | Permit ordering: one `G5MutationPermit` before any mutation; deny ⇒ zero mutating calls | ordering correct; `G5MutationPermit::consult` is a deny-all stub (`opt_in_present: false`); persistent state not wired | yes |
| 4 | Permit slot mapping valid on a fresh boot (Z1) | **fixed in code**: independent `evaluate_gate5`/`Gate5Stage` policy (`6077c54`); the old `z1` test is stale/ignored | no (persistence is row 3) |
| 5 | Watermark and blank symbols computed with the nouveau unit (Z2) and used by the e2e (Z3) | **fixed**: vectors `(20, 947, 6796)`; e2e calls `compute_dp_stream_watermark` + `apply_stream_params` (`4cf90ba`/`b4146e9`) | no |
| 6 | `GET_ACTIVE` `0x1f` root cause resolved (G1-B1) | **open**; leading hypothesis is the R570 16-byte vs our 620.85 20-byte params struct ([GET_ACTIVE_0X1F_ANALYSIS.md](GET_ACTIVE_0X1F_ANALYSIS.md)); the 16-vs-20 read-only probe is the discriminator | yes (runbook §6 5a precondition: "no boot display active" read) |
| 7 | `GET_ACTIVE` / buffer length consistent across call sites (G1-B2, O3) | **fixed**: code is 20 B at `ampere.rs:1984`–`2007`; the 16-byte doc claim was removed | no |
| 8 | Restart poll keyed on boot marker (§3.2) | defect open | yes (evidence hygiene) |
| 9 | Host preflight (`tools/vfio/preflight_host_safety.sh`) PASS, AER 0/0/0, IOMMU group 16, both functions on `vfio-pci` | last recorded PASS `§0a185` (15:20) `[HOST]`; the `§0a187` 16:47 relaunch used it again; must be redone for any run | yes, per run |
| 10 | HANDOFF entry written before the guest change (runbook §2.2) | `§0a187` records the 17:13/17:25 facts; a new entry is still required before a gate run | yes |
| 11 | Abrupt-boot and dirty-disk checks (runbook §2.1a, §2.1b) | latest host reset 16:03 (CF9); `qemu-img check` clean at 15:51 `[HOST]` (`§0a187`); redo per run | yes |
| 12 | Gate file and kick flag absent; no restart without user action (runbook §2.3) | standing rule | yes |
| 13 | Rollback path §2.4 rehearsed with the user | not done | yes |
| 14 | Observation path for the human (C6) | Basic Display black from start | yes for any 5b, not for 5a's SSH-only evidence |

## 7. Ranked open blockers and the offline artefact that closes each

| Rank | Blocker | Status on main `661a24d` | Offline artefact that closes it | Closes a VM run? |
|---|---|---|---|---|
| 1 | No hardware flip/vblank-token completion (R1) | **OPEN**: `hardware_vblank_proven` is offline; the KMD has no display-vblank/flip-completion wiring | `[V]` completion state machine (notifier FINISHED + hardware-latched address; OQ-2 named as source) and the KMD wiring commit | no, a VM run must observe it |
| 2 | Gate 4a deny-confirmation never run | **OPEN**: no `[VM]` run; AUX-only 4a cannot train the source (see §3.5) | deny-only build, `[V]` gate run, deploy plan for orchestrator review | yes (one VM run) |
| 3 | `GET_ACTIVE` `0x1f` | **OPEN**: leading hypothesis is R570 16-byte params vs our 620.85 20-byte codec; command/RPC header match R570; no new VM read | 16-byte codec + read-only 16-vs-20 probe; record status/reply per head ([GET_ACTIVE_0X1F_ANALYSIS.md](GET_ACTIVE_0X1F_ANALYSIS.md)) | no, then one read-only VM read |
| 4 | Exact per-DDI counters (C4) | **OPEN**: thresholded counters still do not prove an absent DDI | unthrottled call counts for the 6-P set, `[V]` test | no |
| 5 | Restart poll | **OPEN**: the 9m11s deadline defect is unchanged | `[V]` poll state machine test | no |
| 6 | Shutdown hang (#169, single sample) | **OPEN**: no repro plan yet | repro plan and counter set; no offline fix known | no |
| 7 | Scanout alignment 256 vs 1024 B (X5) | **OPEN**: UNVERIFIED which alignment the hardware needs | REA: record the programmed offset and required alignment | no |
| 8 | N1 hard-coded display instance memory | **OPEN**: `INST_VRAM = 0x0200_0000` at `kernel-wddm/src/gsp_session/ampere.rs:2702`; no RAMHT/ctxdma builder | carve-out and RAMHT/ctxdma producer (G5-1 design) | no |
| 9 | KMD stage dispatcher + persistent permit | **OPEN**: exact-token parser and deny-all `G5MutationPermit` exist; nothing can `Allow` | dispatcher + persistence per `G5_KERNEL_WIRING_DESIGN.md` | no |
| 10 | Z1 permit slot mapping | **FIXED** (`6077c54`/`7da1799`): independent `evaluate_gate5`/`Gate5Stage` policy; the old `z1` test is stale and still `#[ignore]`d | replace the stale `z1` test with a stage-policy guard; no code fix needed | no |
| 11 | Z2 watermark unit | **FIXED** (`4cf90ba`/`b4146e9`): nouveau symbol-rate unit, vectors `(20, 947, 6796)`; `z2` passes `[V]` | none | no |
| 12 | Z3/Z4 e2e values and latch | **FIXED** (`22e1e00`/`b4146e9`): e2e calls the calculator + `apply_stream_params` and uses `hardware_vblank_proven` | none | no |
| 13 | `[H]` vs `[VM]` tag conflation (O1, O5–O7) | **FIXED** in G-ACC-2: `[H]` → `[VM]` in `PARITY_AND_UNLOCKS.md` and the wave16 report, with notes | none | no |
| 14 | "gate 6" name collision (C9) | **OPEN**: proposal only | rename in the runbook | no |
| 15 | Basic Display black from start (C6) | **OPEN**: observation path is disable-at-login | preflight for an observable path; no offline panel fix | no |

## 8. Process notes

- G-ACC-1 registered this doc in the `AGENTS.md` docs pointer map. G-ACC-2 corrected the overstatement register in place and added [HANDOFF_PENDING_ENTRIES.md](HANDOFF_PENDING_ENTRIES.md) with paste-ready text for the KMD lead; `HANDOFF.md` itself was not edited.
- G-ACC-3 added the test-only gate-5 stage guard (replacing the stale Z1 test), the [Gate-5a dispatcher/permit design](GATE5A_DISPATCHER_DESIGN.md), and the [GET_ACTIVE 0x1f analysis](GET_ACTIVE_0X1F_ANALYSIS.md). G1-B1 now carries the R570 16-byte vs 620.85 20-byte hypothesis. No driver logic changed.
- The `[VM]` counts in this document come from the cited HANDOFF sections, not from a re-run. Current status was re-verified against `main` `661a24d`: Z1–Z4 fixed in code/tests, `GET_ACTIVE` `0x1f` still open, gate 4a still unrun, and no KMD gate-5 dispatcher.
