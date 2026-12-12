# DWM/Explorer Hang Investigation Hub

Hub `[O]` for the long-standing guest hang on the full-WDDM adapter: desktop visible, mouse input still responding, explorer reporting Application Hang (event 1002), no bugcheck and no TDR, with gate 1 not yet run in this sequence (reported at E8 dispatch; HANDOFF §0a172 shows gate 1 planned with the guest restart held for the user). This page is the single index: symptom timeline, guest evidence, ranked hypotheses with owners, discriminating klog counters, and the HANDOFF evidence review. Live gate state is in [GATE_STATUS.md](GATE_STATUS.md); the handoff log itself is [HANDOFF.md](../HANDOFF.md).

## Symptom and timeline

Timeline `[A]` from HANDOFF §0a154–§0a179 plus dispatch-reported guest evidence, oldest first:

- **Black desktop era [VM].** On full-WDDM builds the desktop routes to the NVIDIA path at boot; with the 3070 disabled in the guest the VGA desktop appears, with it enabled the NVIDIA target stays inactive and the screen is black (§0a154, §0a156 correction, §0a165). Earlier still, dwm crash-looped every 2–4 s because no NVIDIA UMD DLL existed on the target (§0a156 P1-3 record) — a different failure from today's hang, kept here only so the two are not conflated.
- **Lit monitor was the display-only build [A][O].** Builds #165–#167 that lit the monitor were display-only KMDOD builds whose PRAMIN present copy paints the desktop; the full-WDDM builds present nothing to the monitor yet (§0a162 finding). Much of the "black vs lit" confusion in §0a156 resolves once build mode is applied (see Review below).
- **Full-WDDM #169/#170 boots are responsive [VM].** #169 install: driver started, 3070 OK, explorer and dwm responsive, no hang or bugcheck in that boot (§0a163 RESULT). #170 gate-1/gate-2 runs completed with the guest up and kd attached (§0a167, §0a170–§0a171).
- **724f4a6 build defect [O].** The build packaged for the planned gate-1 run (§0a172: main tip plus formatting-only `724f4a6`) had an NVSA/std-allocation magic collision: all std allocations failed with `INVALID_PARAMETER`. Fixed on main by P-GLM-14 (`3267ef2`) `[A]`. Which recorded guest evidence below was taken on the collision build versus a fixed build is not stated in the dispatch report `[A]` — treat allocation-failure-shaped symptoms from that build with care.
- **Now: explorer hang, desktop visible [O].** Current report at E8 reinstatement: desktop visible, mouse input responding, explorer hung (Application Hang 1002), no bugcheck/TDR, gate 1 not yet run in this sequence (§0a172 planned, user-held restart). Guest evidence reported with the reinstatement (not yet entered in HANDOFF) `[O]`:
  - `SetVisN` 29,920 calls, all `visible=FALSE`.
  - 133 `FlipVis` requests with `req=0`.
  - `ControlInterrupt2` driven by a 60 Hz software CRTC_VSYNC timer with `PhysicalAddress 0x1000`.
  - ISR returns 0; `QueryCurrentFence` constant 0.
  - WER `LiveKernelEvent 193` dump `WATCHDOG-20261211-0318.dmp` exists and is **not analyzed** in the records reviewed here `[O]`.
- **Candidate deploys, no Explorer result yet [VM].** The GetScanLine nested-spinlock fix was deployed in place (§0a176–§0a177) and the no-fake-vblank/`QueryCurrentFence` candidate was deployed in place (§0a178–§0a179), both at gate-file ABSENT with hashes matching and no guest restart. In both deploys the target sat at sign-in with Explorer absent, so neither deploy retested the post-sign-in hang `[VM]` — no Explorer outcome can be claimed from either entry yet.
- **Shutdown side-history [VM].** #169 shutdown/restart hung ~4 minutes (QAI poll flood is the recorded suspect, not settled) (§0a163 finding); one timed #170 restart did not recur it (§0a166), and a later gate-2 restart took 9m11s past the poll deadline (§0a171). Shutdown latency and the current explorer hang may share a completion-blocking root or may be separate — unknown either way `[A]`.

## Known / unknown

Known `[A]` from the records above:

- Symptom class is a hang, not a crash: no bugcheck, no TDR, input still responding, desktop still visible `[O]`.
- The visibility path is being hammered with FALSE: ~29,920 `SetVisN` calls at `visible=FALSE` and 133 `FlipVis req=0` in the reported guest evidence `[O]`.
- In the pre-candidate build the only vsync source was the 60 Hz software timer reporting a constant `PhysicalAddress 0x1000`, the ISR path returned 0, and fence queries were stuck at constant 0 `[O]` — present/flip completion had no hardware-driven progress signal in that evidence `[A]`. The current candidate removes the software timer and returns the tracked completed fence `[A]` (§0a178), deployed in place with no Explorer result yet `[VM]` (§0a179).
- The driver in this sequence is full-WDDM #170-lineage with no scanout (gate 5 not run), so a lit desktop is not evidence our present path drew it `[A]` (§0a165).
- Gate 1 (read-only discovery) is planned but not yet run for this boot sequence (§0a172) `[A]`.
- Explorer crash-looping with `0xc0000005` in `ucrtbase.dll` occurred earlier on #160/#161 — a respawn loop with fresh PIDs, distinct from a single hung explorer instance `[VM]`.

Unknown `[A]` — no evidence recorded yet for any of these:

- Which thread(s) wait, and on what: a DDI completion, a fence retirement, a present/vblank signal, a UMD callback, or a session/winlogon transition. The WER watchdog dump above is the unnamed witness — unanalyzed in the records reviewed here `[O]`.
- Whether dwm itself is responsive while explorer hangs, or both wait on the same completion; whether the current candidate changes the post-sign-in hang at all (no signed-in sample exists yet) `[VM]` (§0a177, §0a179).
- Whether the hang correlates with the known shutdown-latency path (`DdiStopDevice` never reached in the #169 hang) or is independent.
- Which DDI was last entered/completed before the hang, and which recent build (collision build `724f4a6` vs P-GLM-14-fixed) produced each reported evidence number `[A]`.

## Ranked hypotheses

Ranked `[A]` synthesis from the linked sibling audits — each row names the file that carries the full argument; this hub does not re-derive them:

| Rank | Hypothesis | Owner / file | Status |
|---|---|---|---|
| 1 | Flip/vblank silent hang: fake `CRTC_VSYNC` (constant `0x1000`, wrong target, CI3 starts no timer) plus no latched scanout, so DWM's flip wait never completes and no TDR fires because no GPU work pends — [DWM_SESSION_MODEL.md](DWM_SESSION_MODEL.md) ranks this first (ranks 1–2) and [PRESENT_HANG_AUDIT.md](PRESENT_HANG_AUDIT.md) gives the code-level causal chain (F1–F3) `[A][V]` | Spark (present/vblank design) — [PRESENT_HANG_AUDIT.md](PRESENT_HANG_AUDIT.md); Pi-2 session framing — [DWM_SESSION_MODEL.md](DWM_SESSION_MODEL.md) | Candidate fix deployed in place (§0a179, no-fake-vblank); Explorer result pending `[VM]` |
| 2 | SetVisibility(FALSE) retry loop: (a) blanking `D3DDDI_ID_ALL` rejected `INVALID_PARAMETER`, (b) vsync enable via v1 `ControlInterrupt` never starts the timer, (c) fence stall cycles blank/commit — [SETVIS_LOOP_ANALYSIS.md](SETVIS_LOOP_ANALYSIS.md) H1–H3 with cadence discriminator H5 `[A]` | GLM (VidPn/SetVisibility loop) — [SETVIS_LOOP_ANALYSIS.md](SETVIS_LOOP_ANALYSIS.md) | Observability counters landed (P-GLM-16); discriminating run pending |
| 3 | `GetScanLine` nested spinlock self-deadlock on first DXGI/DWM call — [UMD_HANG_AUDIT.md](UMD_HANG_AUDIT.md) H1 `[A]` | UMD lane / KMD lead | Offline fix `[V]` (`1ab0dba`); deployed in place `[VM]` (§0a177); presentation effect not observed `[VM]` (Explorer result pending; see [GATE_ACCEPTANCE_AUDIT.md](GATE_ACCEPTANCE_AUDIT.md) O8) |
| 4 | UMD present stream fills after ~64 presents, then every Present fails `E_OUTOFMEMORY` forever — [CAPS_HANDSHAKE_AUDIT.md](CAPS_HANDSHAKE_AUDIT.md) H1 `[A][V]` | UMD lane — [CAPS_HANDSHAKE_AUDIT.md](CAPS_HANDSHAKE_AUDIT.md) | UMD-side fix in audit; bites only if our UMD is the loaded one (Pi-1 check below) |
| 5 | `PresentToHwQueue` stub drops presents/fences, and hw-queue/monitored-fence completion never advances — [UMD_HANG_AUDIT.md](UMD_HANG_AUDIT.md) H2, [CAPS_HANDSHAKE_AUDIT.md](CAPS_HANDSHAKE_AUDIT.md) H3 `[A]` | KMD lead (submit/fence fixes + klog markers) | Diagnostic `PresHwQ` record added; next signed-in boot discriminates |
| 6 | Caps invite uncompletable waits: `FlipOnVSyncMmIo` advertised with no hardware flip completion, hw-queues/preemption accepted on hope — [CAPS_HANDSHAKE_AUDIT.md](CAPS_HANDSHAKE_AUDIT.md) H2/H4 `[A]` | UMD lane (caps handshake) — [CAPS_HANDSHAKE_AUDIT.md](CAPS_HANDSHAKE_AUDIT.md); KMD lane decides caps | Proposal only (minimal-honest caps); note `FlipCaps=0` breaks adapter start (#153 trap), so zeroing caps is not available `[A]` |
| 7 | Blocking-call culprits on DDI paths: unbounded loops in cofunc-modality enumeration and root-page-table setup, timer-DPC loop, stub-success handlers — [BLOCKING_CALLS_AUDIT.md](BLOCKING_CALLS_AUDIT.md) ranked table `[A]` | Auditors (D16) — [BLOCKING_CALLS_AUDIT.md](BLOCKING_CALLS_AUDIT.md); Ember B2 census — [STOP_DEVICE_LATENCY.md](STOP_DEVICE_LATENCY.md) | Static audit landed; shutdown-path suspects ranked in STOP_DEVICE_LATENCY |
| 8 | Wrong/no UMD loaded: registry names the stock UMD, no loadable UMD, or baseline scaffold instead of warp-delegate — [UMD_HANG_AUDIT.md](UMD_HANG_AUDIT.md) H3/H4 `[A]` | Pi-1 (INF/UMD loading) — [UMD_HANG_AUDIT.md](UMD_HANG_AUDIT.md) §§H3–H4 | Read-only registry check discriminates; no-UMD INF recommendation is report-only |

## Discriminating klog counters

Counters `[A]` for the next signed-in boot (from [SETVIS_LOOP_ANALYSIS.md](SETVIS_LOOP_ANALYSIS.md) instrumentation and §0a176–§0a179 collection lists; absence in the sign-in samples proves nothing — counters are thresholded/change-only `[VM]` §0a177):

| Counter | Discriminates |
|---|---|
| `SetVisC` FAll bucket growing while F0/F1 stay flat | Rank 2a: blanking with `D3DDDI_ID_ALL` is being rejected and retried |
| `CtrlInt` type-3 enables present, `CtrlInt2` type-3 absent; `SetVisI` gaps at a timeout/vsync cadence | Rank 2b: vsync enable arrives on the v1 path, which never started the (now removed) timer |
| `SetVisI` gap buckets (<1ms spin / 1–16ms vsync-paced / 17–100ms / >100ms) | Rank 2c cadence: tight spin vs vsync-paced vs timeout-paced retry |
| `SetVisE` CommitTotal vs total | Whether each blank is paired with a commit (loop shape) |
| `QcsC` disc growing | Child-status flap (rank 2d — weakened a priori: primary-uid answers are structurally stable) |
| `KdAddrGt` present | A source address was latched after a commit — commit→address→visible order is alive, loop is downstream |
| `KdCommitR` ready field | Commit-readiness data (latched address), explicitly data and never a gate |
| `KdUpdPath` | First present-path fields as seen by `UpdateActiveVidPnPresentPath` |
| `ScanC` / `QcfC` (1 per 1024 calls) | GetScanLine / QueryCurrentFence activity on the candidate build |
| `PresHwQ` present | Hw-queue present path is taken at all (rank 5) |
| `CtrlInt2` / `KdVsync` | Timer activity on pre-candidate boots; on the candidate, full-WDDM emits no software-timer vsync by design (§0a178) `[A]` |

## HANDOFF §0a156–§0a172 review: contradictions and tag gaps

Review `[A]` (read-only; HANDOFF itself is not edited by this page). "Resolved" means a later entry in the range settles it; the lesson is to read the range newest-first, as the file header claims:

1. **Build-mode context missing from gate results (resolved by §0a162).** §0a156 records gate 1/2/3 results on builds #165/#166 tagged `[VM]`, and §0a160 records gate 4 on #167 `[VM]` — all three were display-only KMDOD builds (guard variable unset), not full WDDM (§0a162 finding `[A][VM][O]`). The GSP/EVO alloc-and-kick evidence stands because that code is shared `[A]`, but any reading of §0a156/§0a160 as full-WDDM scanout progress is wrong; the lit monitor in those runs was the KMDOD PRAMIN present copy `[O]`.
2. **Monitor-image interpretation superseded (§0a156(c) → §0a162).** §0a156 attributes the lit physical monitor during gate runs to the firmware/VBIOS frame (`[O]` observation with `[A]` speculation); §0a162 settles it as the KMDOD desktop for those builds `[O]`. The observation was accurate; the interpretation was not.
3. **Gate-1 "PASS" vs head readback (§0a167).** The analyzer verdict is gate-1 PASS `[VM]` while `EvoHead` status bits are clear and `SYSTEM_GET_ACTIVE` did not return status 0 `[VM]`. Both are recorded in the same entry; PASS scopes to the class/root/caps gate criteria only — reading it as "head state known" contradicts the entry's own next bullet.
4. **Gate-2 deadline wording (§0a170 → §0a171).** §0a170 RESULT carries poll exit 7 / "not down at 8 min" beside completion evidence from the later boot; §0a171 `[VM]` timeline reconciles it (restart completed 02:07:28, after the deadline). Resolved — but only because §0a171 was written; the poll-script defect it names is still open `[A]`.
5. **Restart fallback reversed (§0a164 → §0a166).** The §0a164 plan approves a QEMU `system_reset` fallback; §0a166 records the orchestrator ruling that a forced passthrough reset is not a fallback after the 23:14 host hang. The later instruction controls; §0a164 read alone would mislead.
6. **`GET_ACTIVE` logging vs fixes (§0a169 vs §0a170).** §0a169 (newer logging build deployed 01:48) records `EvoAct` status `0x1f` on all heads `[VM]`; §0a170 says "the GET_ACTIVE / SOR-index fixes are offline and are not in this boot" — accurate for the SOR-index fix, ambiguous for the logging itself, which was in the boot. Wording gap, not a data conflict `[A]`.
7. **"Responsive" vs shutdown hang (§0a163).** The #169 install RESULT `[VM]` says explorer/dwm responsive with no hang, two bullets above the finding that the same boot's shutdown hung ~4 min `[VM][O]`. Consistent only if "responsive" is scoped to the running session; shutdown completion is a separate path — the same scoping question now applies to today's hang.
8. **Tag gaps (minor).** §0a168's offline header-citation claims carry no `[A]` tags; §0a171's journal/user-confirmation bullets after the first carry no `[VM]`/`[O]` tags though the evidence class is the same; §0a172 plan bullets are untagged (plan text, acceptable, but its `BUILD MODE` and gate-PASS claims are the load-bearing facts and deserve tags when the RESULT lands) `[A]`. No claim was found asserting `[VM]`/`[H]` evidence that its own entry contradicts — the issues above are scope, context, and tagging, not invented runs `[A]`.

## Rules for this investigation

Rules `[A]` — the standing hard rules (§6/§7 of [ORCHESTRATION_PLAN.md](ORCHESTRATION_PLAN.md)) plus hang-specific discipline:

- **The user holds guest actions.** Guest restarts and installs happen only by the manually approved sequence in §0a172; agents poll read-only and never issue resets, retries, or second boots (§0a171 poll defect is the cautionary tale).
- **No fakes.** No invented stacks, dumps, timings, or tag upgrades: every claim carries its evidence class, and "unknown" stays labelled unknown. A deadline expiry is reported as unresolved, never as failure or success.
- **Stop rules stand.** Any hang/TDR/bugcheck/new AER or VFIO error stops collection and is reported before any retry is even proposed (§0a172).
- **Host safety first.** Preflight PASS (with crash acknowledgement when required) precedes any launch; the host is never restarted by agents, full stop.
