# HANDOFF Pending Entries (paste-ready for the KMD lead)

**Purpose:** exact, paste-ready `HANDOFF.md` text for the two 2026-12-11 events that the gate acceptance audit flagged as unrecorded at audit time. The KMD lead owns `HANDOFF.md`; this file does not edit it. Evidence tags follow `AGENTS.md`: `[VM]` = disposable VFIO VM, `[O]` = human/orchestrator report, `[A]` = static analysis. No VM, GPU or host action was run to write this file.

**Dedupe note:** `HANDOFF.md` on main `661a24d` already records these facts in `§0a187` (the "Hang recurrence + dump attribution" and "Post-deploy freeze + user deploy rule" bullets). Use this file only if the owner wants a single consolidated entry, or to correct/expand those bullets. Do not paste a duplicate if the facts are already present.

## 0a188 (proposed). EXPLORER/DWM HANG AT 17:13 — R1 FLIP/TOKEN ATTRIBUTION (2026-12-11 17:13–17:20 EST)

- `[VM]` After the hot re-enable at the desktop (`17:10:55` guest), Explorer raised Application Hang 1002 at `17:13:14` (about 2m20s after enable), then respawned (`5524`→`8768`). The taskbar was absent and context menus were blank while icons and wallpaper still rendered (screendump-confirmed). `STORAGE_SINCE_ENABLE=0` on the USB3 enclosure; the earlier USB2-era storage resets were a separate masking cause.
- `[VM]` Hang-state dumps were captured with `comsvcs.dll MiniDump`: Explorer 430,675 B (`ff3543f6…`), DWM 159,440 B (`284c00ca…`), WER `Report.wer` `11b63b29…`. Offline `kd -z` analysis found **zero `nvdriver_umd64` frames and zero `D3DKMT` frames across all dumped threads**. Explorer's Taskbar thread was blocked in `Taskbar!CreationThreadDispatcher::RunSync → combase!SendReceive → NtWaitForMultipleObjects` (synchronous RPC); DWM's Compositor was idle in `CScheduler::WaitForWork`; the **DWM Token thread was blocked in `win32u!NtTokenManagerThread ← dwmcore!ProcessKernelTokens`, waiting for kernel flip tokens that never arrive**.
- `[A]` Attribution: **R1 — no hardware flip or vblank-token completion — is the hang mechanism.** `FlipOnVsyncMmIo` is advertised, but `SetVidPnSourceAddress` never notifies `CRTC_VSYNC`; the UMD and the USB3 storage path are exonerated for this round. The causal chain is still analysis until a discriminating counter run, but this is the working attribution.
- `[VM]` Recovery: the NVIDIA adapter was disabled at the desktop at `17:15` and the taskbar returned; the adapter was left disabled. No reset or restart was issued by the agent.

## 0a189 (proposed). POST-DEPLOY FREEZE — BUILD `1f7a96e5` WITHOUT THE FLIP FIX; USER DEPLOY RULE (2026-12-11 17:25–17:26 EST)

- `[VM]` Candidate `nvdriver_wddm.sys` 255,912 B SHA-256 `1f7a96e591587afcf34b93af240dfdc22243cc58fa5ebc57e8c483e5a8e2d34c` was installed in place and the DriverStore hash was verified (`1f7a96e5…`). It was enabled at `17:25:34` guest. By `17:26:37` Explorer had AppHung once and respawned (`8768`→`7844`); the user reported freezing again.
- `[A]` This is the predicted R1 recurrence: build `1f7a96e5` removes the `DbgBreakPoint` halt and includes the D18/D19 fixes, but it has **no flip/vblank-completion fix**.
- `[O]` **User directive (standing rule): "only deploy with the flip fix."** No further `.sys` deploy until the Stage B / gate-6 flip-completion chain is implemented and offline-verified; every deploy still requires the HANDOFF-first record, a clean offline gate, and orchestrator/user approval.
- `[VM]` The installed `1f7a96e5` image remains in the DriverStore (inert while the adapter is disabled). The adapter was disabled immediately to restore usability; KD stayed detached; no gate/stage files were written. No further enables or deploys without the flip fix.
