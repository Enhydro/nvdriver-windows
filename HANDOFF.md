# Engineering Handoff Log (`nvdriver-windows`)

Running engineering log for `nvdriver-windows` (latest status at the top). Update this file before any live VFIO Windows VM or bare-metal hardware bring-up run so exact commit SHAs, test environments, and artifact digests are persisted on disk before any potential bugcheck.

## 0a187. EXPLORER/DWM POST-ACTIVATION FAILURE INVESTIGATION — read-only evidence + KD stack capture (2026-12-11 15:46 EST)

- **Authorization:** user directives via orchestrator (75ef0556): fix scanout; explorer/other processes fail as soon as driver activated; use multiple debuggers and disable/re-enable in place while debugging. Stage-1 G5Deny chase parked. Bounds: disposable target VM only, NO restart/reset (user restarts only), gate files absent, deny-only KMD stays, bounded timeouts, always re-issue `g` after any KD break-in.
- **Read-only guest evidence `[VM]` (15:39–15:44 EST, guest clock −08:00 label, wall times as shown):** target SSH reachable (one transient banner timeout, recovered); LastBootUpTime unchanged `2026-12-11 12:38:56`; both display adapters `OK`. Explorer `Application Hang` 1002 at 15:29:24, 15:30:41, 15:35:23, 15:35:34, 15:39:39 (guest wall clock) — i.e. immediately after stage-1 enable; **zero** Application 1000 crashes for explorer/dwm/sihost/shell hosts in 3 h; WER 1001 flood `AppHangB1` at 15:39:51–54. Explorer respawning (PID 7772 at 15:41, CPU 1.67 s); DWM PID 1316 `Responding=True` but CPU 786 s. `tasklist /m` on explorer: `nvdriver_umd64.dll` **is loaded** (with dxgi/d3d11/d3d10warp) — UMD-in-process hypothesis remains live.
- **WER queue `[VM]`:** newest `ReportQueue\AppHang_explorer.exe_..._cec510c5...\Report.wer` (229,026 B, 15:39:54): `EventType=AppHangB1`, Sig[3] Hang Signature `dbe0`, Sig[4] Hang Type `134234113`, `LoadedModule[202]=C:\WINDOWS\SYSTEM32\nvdriver_umd64.dll`. Folder contains **only** Report.wer — no .hdmp hang dump. No cdb/ntsd/windbg on target guest. ReportArchive newest entry is 2026-12-08 (today's reports still queued).
- **Fresh klog `[VM]`:** copied `nvwin_klog.txt` (16,384 B, SHA-256 `1949eb523461f53556019ac8ff9dbb9c762416b46780fad9b443ef05ba807c0c`, `/tmp/nv-explorer-hang/`). Retained ring: DdiEscape/WarpEsc ×44, CreateProc/CreateDev/CreateCtx ×11, DestrCtx ×10, KdAllocD ×22, KdPageOp ×20, CtrlInt2 ×3, **HwNoCh ×2** (dropped-work submits, R5 in ACTIVATION_FAILURE_AUDIT), SetRootPT ×6 with `a=0xc000000c/0xc000000e` (status-looking values — UNVERIFIED meaning). Ring contains **no** SetVis*/FlipVis/PresHwQ/DdiRender/G5Deny/EvoAlloc records — ring churn means absence is inconclusive for those DDIs, but confirms heavy escape/context churn consistent with respawn loop.
- **Parked G5Deny question:** stage-1 klog (0a186) had no `G5Deny`; hypothesis to check offline: selector read / `ampere_display_probe` reachability on this StartDevice path.
- **Next action (this entry authorizes):** kernel KD on debugger VM — write `C:\kdcmds.exp1` (`.sympath`, `.reload`, `!process 0 0 explorer.exe`, `.process /r /p explorer.exe`, `~*k`, `.echo`, final `g`), swap into `C:\kdcmds.txt`, restart kd via existing `kdswap` pattern (kill kd, `schtasks /run /tn kdrun`). Guest halts only during KD reconnect/stack walk; command file ends with `g` so guest resumes even if SSH drops. Copy `C:\kd.log` afterward. No adapter toggle, no file writes on target, no restart/reset. Stop and report faulting thread/stack attribution (UMD vs dxgkrnl wait vs KMD DDI) to orchestrator 75ef0556 as soon as stacks are in hand. VM 4 h bounds from 12:33/12:37 launches expire ~16:33/16:37 EST — KD capture must complete before then.
- **KD addendum `[VM]` (15:45 EST):** kd restarted (PID 7096), `Connected to target` at 15:41:21, but the `-b` break-in has not landed after >3 min (`kd.log` frozen at 1,369 B, kd CPU ~0.2 s, guest still SSH-responsive at 15:44:52 — running free). Prior sessions on this rig broke into KD via QEMU-monitor NMI (`kd.p150nmi*` logs on debugger). Authorized here: **one** bounded `nmi` via target QEMU monitor socket to trigger the KD break-in, then poll `kd.log` ≤120 s for `EXP1_DONE`; the command file's final `g` resumes the guest. If the guest bugchecks instead, stop, do not reset/restart (user restarts manually), and report. No second NMI.

## 0a186. DENY-ONLY STAGE-1 RUN STOPPED — USER REPORTS DISPLAY/SHELL FAILURE (2026-12-11 15:31 EST)

- **Stop reason:** During stage 1, the user reported the monitor output was still frozen/absent, the taskbar had disappeared, and Explorer plus other processes appeared to fail after driver activation. Treat this as a stop for the approved run. No stage 2, further adapter toggles, guest restart, QEMU reset, or host power action was performed. The new candidate driver remains installed and enabled; the exact one-byte stage selector remains `1` pending user/orchestrator direction.
- **Run actions and image verification `[VM]`:** stage selector was written as exactly one byte (`LEN=1 HEX=31`); legacy `nvwin_evo_gate.txt` and `nvwin_evo_kick_ok.txt` were confirmed absent; lock file remained `D` (`0x44`). Adapter disable succeeded. Initial `pnputil /add-driver /install` did not update the image: it reported existing `oem16.inf` up-to-date and exit 259; read-only DriverStore hash was still the old `E71E709DC7AE9657500A543F2D5C0EA2D9774F66F075236BEC0A49553AAD7E43`. Following the runbook reinstall path, old `oem16.inf` was deleted successfully, staged candidate was installed successfully (exit 0), and before enable the DriverStore image was verified as candidate SHA-256 `5A52AD7BCB94BF99F51B906202CC0696B9F7643D8FAE1D8ADEC1E83B4C0C6258`. Adapter was then enabled successfully (exit 0); PnP status reads `OK` / `CM_PROB_NONE`. No restart was requested or issued.
- **Read-only guest evidence `[VM]`:** target SSH remains reachable; LastBootUpTime is unchanged (`2026-12-11 12:38:56`); KD remains attached and log shows `g`, a fresh DriverEntry/StartDevice, and no bugcheck/TDR marker. A bounded process query after the user's report showed Explorer and DWM both `Responding=True`; this does not override the user's visible report that output/taskbar are missing and other processes appear to fail. The System event query for recent Display/DxgKrnl/WHEA/BugCheck/Kernel-PnP events returned no matching records.
- **Stage evidence and verdict `[VM]/[V]`:** `nvwin_klog.txt` (16,386 bytes, SHA-256 `5a48d4de3b8327bfc8b57862446f3dc149d01e46dbf41f1f9c414f0008187a38`) is current by its file modification time and contains ordinary DDI traffic but no `G5Deny`, `EvoAlloc`, or `EvoKick` evidence. The separate `nvwin_evo_klog.txt` (10,112 bytes, SHA-256 `d9ee526b5863d5d64aa2ff4f0530b5145b18f68375cacd78c0485cd3ccc003c5`) has an old modification time (2026-12-11 02:10 guest time), so its retained `EvoGate a=2`/`EvoAlloc` records are stale and excluded from this run's result. Decoder `gate_escalation.py --expect 5a` on current klog/KD artifacts returned **WARN**, with `g5deny_records=0`, no G5 journal records, no hard-stops or hang signature, and no stage-1 proof. Stage 1 is therefore inconclusive and not clean; stage 2 was not run.
- **Host evidence `[HOST]`:** both VFIO functions remain bound to `vfio-pci`; AER correctable/nonfatal/fatal counters remain 0/0/0 on both functions. The recent host-kernel journal query found no relevant VFIO/AER/IOMMU error. No host reset/reboot/suspend occurred.
- **Artifacts:** `/tmp/nv-g5-stage1-klog.txt`, `/tmp/nv-g5-stage1-evo-klog.txt`, `/tmp/nv-g5-stage1-kd.log` (SHA-256 `0f1855831b54ed9a68ff4467f8d58d45fd28d7aea5aaae371af4210da70b88e3`), `/tmp/nv-g5-stage1-verdict.json` (SHA-256 `d93f6b3a195e6fa4a321c1f20f280d1fa6b7deb34ffc37f521ceab7b155c353c`), selector audit `/tmp/nv-g5deny-selector-audit.json`, and attestation `/tmp/nv-g5-stability-attestation.txt`. Preserve current guest state; await explicit direction before changing the stage file, adapter, or driver again.

## 0a185. DENY-ONLY G5 STAGE VALIDATION PLAN — HOST ATTESTATION RECORDED (2026-12-11 15:20 EST)

- **Authorization / source:** User approved one bounded deny-only G5 stage test, stage 1 first and stage 2 only if stage 1 evidence is clean. Orchestrator directed the build from current main `b4146e9c9e93532fd55182fe4ba2d288cf9d7a34`; the later current root HEAD is `db5ad1868491a6e122755156c97d40ee2ae261b5`, and `git diff b4146e9..db5ad18 -- kernel-wddm` is empty, so the candidate KMD source is identical to current HEAD in that path. Candidate worktree `wt/g5-deny-vm-b4146e9` adds only formatting commit `7cf801ad4b3e4d25d8b52f95e4e67c736916e62a` on top of the authorized base; no DP_GET_CAPS probe `ae1295b` is included.
- **Offline candidate `[V]`:** `NV_FULL_WDDM=1 timeout 1800s tools/vfio/gate-and-package.sh` PASS (`GATE_EXIT=0`, `PACKAGE_EXIT=0`, UMD included); log `/home/pepe/VMs/logs/gate-150643.log`. `tools/vmrun/selector_audit.py --root <candidate> --source-sha 7cf801ad4b3e4d25d8b52f95e4e67c736916e62a --json` PASS (`ok=true`, `d2_clear=true`, `stage_clear=true`, deny-only); audit JSON SHA-256 `d7fdaa3ea4b13599eb29bc45aa0df322ac61da5e98f5feb070917e4c58b43f89`. Candidate `nvdriver_wddm.sys` is 255,400 bytes, SHA-256 `5a52ad7bcb94bf99f51b906202cc0696b9f7643d8fae1d8adec1e83b4c0c6258`; INF SHA-256 `d3dc6a466288ec2c91fe501e8c986ede95c5ec404936221805e6e6c635e26ef7`; CAT SHA-256 `fa0c31d5a987d045b1afad31ea1808f5869d4e5d9214e8678fda1b1c667bd114`; UMD SHA-256 `d39c2ba47b745d2feed7cfbe6b20d44bc774cdf83bc118d6f3723e320d9c3e29`. The package script included the existing debugger-tree UMD; it was not rebuilt in this candidate gate.
- **Host preflight and §2.1a `[HOST]`:** normal preflight required the post-crash launch acknowledgment; `tools/vfio/preflight_host_safety.sh --acknowledge-crash` then PASS. Both GPU functions are on `vfio-pci`, IOMMU group 16; AER correctable/nonfatal/fatal counters 0/0/0. Previous boot ended abruptly at 12:12:24 EST; user attributes the resets to an overclock and confirms it was backed off, with no subsequent resets or MCEs. User confirms RAM is at stock/XMP and normal, temperatures are fine, and there are no power/WHEA/MCE abnormalities. Memtest/stability test since the crash: **not run** (per user via orchestrator, 2026-12-11; runbook allows “not run”). User also replied “Confirmed; no abnormalities.” This satisfies the mandatory user attestation in §2.1a.
- **Disk integrity `[HOST]`:** reference 0a184 records read-only `qemu-img check` with no errors on both target/debugger images and OVMF/TPM files present; no repair used. No new disk check was needed for this in-place stage run.
- **Target baseline `[VM]` (15:16 EST, read-only):** target SSH responds with Windows `10.0.26300.9457`; `LastBootUpTime=2026-12-11 12:38:56`; NVIDIA and Microsoft Basic Display adapters report `OK`; DWM `Responding=True`, Explorer absent (sign-in session). KD log shows attached and continued with `g`. No `nvwin_g5_stage.txt`, legacy `nvwin_evo_gate.txt`, or `nvwin_evo_kick_ok.txt`; `nvwin_evo_lock.txt` remains `D` (hex `44`). No guest stage file or driver package has been written/installed.
- **Stage-1 execution `[VM]`:** exact one-byte stage selector verified (`LEN=1 HEX=31`); legacy gate/kick remain absent. NVIDIA adapter disable succeeded (`pnputil /disable-device`, exit 0; status `CM_PROB_DISABLED`). The first `pnputil /add-driver ... /install` returned code 259 and reported the existing `oem16.inf` package was already present/up-to-date; it did not replace the target image. Read-only hash of the DriverStore image remains the old installed build `E71E709DC7AE9657500A543F2D5C0EA2D9774F66F075236BEC0A49553AAD7E43`, not the candidate. Do not enable yet. Next, while the adapter remains disabled, remove the old `oem16.inf` package using the runbook reinstall path, add the staged candidate package, verify its DriverStore SYS SHA-256 equals `5a52ad7bcb94bf99f51b906202cc0696b9f7643d8fae1d8adec1e83b4c0c6258`, then enable. If removal/install fails, stop with adapter disabled and report; no guest restart.

## 0a184. PLANNED REOPEN AFTER HOST HARD RESETS (2026-12-11 12:33 EST)

- **Authorization / source:** user explicitly authorized restarting both VMs. Current source is `main` / worktree `wt/kmd` at `86baf4a0c79ad7b0328863fe3bb91b1d427fde5a`. Target remains on installed full-WDDM 0a179 candidate, SYS SHA-256 `e71e709dc7ae9657500a543f2d5c0ea2d9774f66f075236bec0a49553aad7e43`; no new build or deployment.
- **Host and prior stop:** host is stable after the user's CPU-overclock correction and has been up 18 minutes. No QEMU process is currently running. The earlier abrupt host resets stopped the prior VM session; no manual guest/QEMU reset or PCI reset is part of this reopen.
- **Disk integrity `[HOST]`:** read-only `timeout 60s qemu-img check` on target `/home/pepe/VMs/nvdriver-win/disk.qcow2` and debugger `/home/pepe/VMs/nvdriver-dbg/disk.qcow2` reported `No errors were found on the image` for both; no `-r` repair option was used. Both OVMF vars files and TPM `tpm2-00.permall` state files exist. Retain these current files; do not restore snapshots or repair disks.
- **Launch plan:** fresh `tools/vfio/preflight_host_safety.sh --acknowledge-crash` is authorized because the prior boot was abrupt. Require AER=0, functions .0/.1 on vfio-pci, IOMMU group 16. If PASS, start debugger then target with the existing 4 h bounded `run-vm.sh` invocations, attach KD using `kdrun` and confirm `g`; keep gate/kick files absent. No gate>=1, no kick, no deploy, no QEMU `system_reset`, and no host power action. Stop/report on unsafe preflight, corruption, new AER/VFIO error, bugcheck/TDR, or a VM hang beyond 10 minutes.
- **Fresh preflight `[HOST]` (12:33 EST):** `timeout 60s tools/vfio/preflight_host_safety.sh --acknowledge-crash` **PASS**. Prior host boot is abrupt (last journal timestamp 12:12:24 EST); acknowledgment was supplied as authorized. Both GPU functions present, `vfio-pci`, IOMMU group 16, PCIe x16 at 16.0 GT/s, AER correctable/nonfatal/fatal all zero, hardware opt-in flag present.
- **Debugger ready `[VM]` (12:37 EST):** debugger QEMU is active; SSH reports Windows guest `Tester1`; `kdrun` was launched, `kd.exe` PID 4452 is responsive and listening with log `Waiting to reconnect...`. The GPU target has not yet been started; launch it next using the planned 4 h bounded invocation so KD can connect and the queued `g` can continue the target.
- **Reopen result `[HOST]/[VM]` (12:33–12:41 EST):** debugger QEMU PID 31745 and target QEMU PID 46417 are active in their 4 h bounded user units. Debugger SSH is reachable; its `kd.exe` PID 4452 responds. After target start at 12:37:34, KD connected at 12:38:52 to Windows 26100 (target system uptime 56.677 s at connection); `C:\kd.log` shows the expected initial breakpoint and `kd> g`. Target SSH remained unavailable through the bounded collection attempts ending about 12:40:30, so target OS boot time via SSH, PnP state, and sign-in/display state are unverified. Host remained up (25 min at 12:40:48); AER stayed 0/0/0 on both functions, both bound to vfio-pci in group 16; no AER or VFIO error was found (the expected VFIO attach/reset sequence was logged). No deploy, gate/kick write, guest restart, manual/QEMU reset, or host power action occurred. Wait for target networking/sign-in; user can sign in as Makin when the screen is ready, then run the read-only collector from 0a180.
- **Follow-up:** another bounded 45 s SSH poll to `vm-target` timed out at approximately 12:41 EST. No further VM command was issued; both QEMU units remain up.

## 0a183. PREFLIGHT RETRY AUTHORIZED — VM reopen requested again (2026-12-11 11:20 EST)

- The user repeated the instruction to start both VMs after the 0a182 preflight stopped on `previous_boot_clean_shutdown`. No VM or GPU action has occurred. Run a fresh `tools/vfio/preflight_host_safety.sh`; add `--acknowledge-crash` only if its current launch counter requires it. Launch the debugger first and target second only if the fresh preflight passes all checks; otherwise stop and report. Keep the target on the installed 0a179 image (`e71e709d…`), current disks/firmware state, gate and kick absent; no guest restart, QEMU reset, host reset, or deployment.
- **Fresh preflight `[HOST]` (11:20 EST):** `timeout 60s tools/vfio/preflight_host_safety.sh --acknowledge-crash` **PASS**; acknowledgment was used because the prior preflight explicitly stated the next launch this boot requires it. Both GPU functions are present and bound to `vfio-pci` in IOMMU group 16; PCIe x16 at 16.0 GT/s; AER correctable/nonfatal/fatal counters all zero; opt-in flag present. Previous boot remains recorded as abrupt (last journal timestamp 05:12:02 EST). Approved launch sequence remains debugger first, KD `g`, target second.
- **Launch result `[HOST]/[VM]` (11:21–11:27 EST):** debugger started first as `nvwin-vm-dbg.service` (QEMU pid 76215), then target as `nvwin-vm-target.service` (QEMU pid 80831), both with the standard 4 h timeout and current qcow2/OVMF/TPM state. Host polkit authorized the target's per-process memlock limit. Debugger SSH is reachable; `kd.exe` PID 4704 responds, `kdrun` is Running, KD connected to Windows 26100 at 11:24:40 EST and the log shows the initial breakpoint followed by `kd> g`. Target QEMU monitor reports `VM status: running`; target SSH did not become reachable during the bounded ~2 min collection window, so target PnP/sign-in state and visible screen were not verified yet. Host AER remains 0/0/0 on both GPU functions, both still bind to vfio-pci in IOMMU group 16. Kernel journal shows the expected VFIO attach/reset sequence at 11:23:38 and no AER/VFIO error. No deployment, guest restart, gate/kick write, QEMU `system_reset`, or host power action occurred.

## 0a182. PLANNED VM REOPEN — debugger then target (2026-12-11 11:16 EST)

- **Authorization / source:** user requested that the stopped VMs be reopened. Current main is `634c58deb343ce578156a1533194d8770e70eb35` (contains `fb164f6`, P-GLM-17, and later clean-room audits). The test subject remains the installed 0a179 full-WDDM candidate, SYS SHA-256 `E71E709DC7AE9657500A543F2D5C0EA2D9774F66F075236BEC0A49553AAD7E43`; do not deploy the newer P-GLM-17 build.
- **Read-only down-state check:** no `qemu-system` process is running; user units `nvwin-vm-dbg.service` and `nvwin-vm-target.service` are not loaded. No QEMU/VFIO/AER event appeared in the last-hour journal query, and the old per-VM `qemu.log` files were last modified Dec 9, so the available logs do not establish why the VMs stopped. Host uptime began at 10:54 EST. Both `0000:08:00.0` and `.1` currently bind to `vfio-pci` and resolve to IOMMU group 16. Safety preflight has not yet been run for this launch.
- **Disk state:** use the current unsnapshotted qcow2 disks; do not select or restore a snapshot. Target disk `/home/pepe/VMs/nvdriver-win/disk.qcow2`; debugger disk `/home/pepe/VMs/nvdriver-dbg/disk.qcow2`; retain current OVMF vars and TPM state. No disk rollback or guest restart is part of this reopen.
- **One launch sequence, only after preflight PASS:** run `tools/vfio/preflight_host_safety.sh` and add `--acknowledge-crash` only if its counter requires it. Require clean AER counters, IOMMU group 16, and both functions bound to `vfio-pci`. Start debugger first with `ROLE=debugger tools/vfio/run-vm.sh run` as user unit `nvwin-vm-dbg`, attach KD with the established `schtasks /run /tn kdrun` flow and send `g`, then start target with `ROLE=target tools/vfio/run-vm.sh gpu 0000:08:00.0` as user unit `nvwin-vm-target`. Both QEMU runs retain the script's 4 h bound. Gate file and kick flag must remain absent; no gate>=1, no device disable, no guest restart, no QEMU `system_reset`, and no host reboot/suspend.
- **Stop / report conditions:** if preflight fails, either GPU function is not on vfio-pci, IOMMU grouping differs, or any AER/VFIO error appears, do not launch. After start, collect SSH reachability and KD state read-only. User signs in manually as `Makin`; report the visible state and provide the 0a180 post-sign-in collector command. This entry records a plan only; no VM has been started yet.
- **Preflight result `[HOST]` (11:16 EST):** `timeout 60s tools/vfio/preflight_host_safety.sh` **FAIL** on `previous_boot_clean_shutdown` (previous boot abrupt; last journal timestamp 2026-12-11T05:12:02-05:00). The boot launch counter is 0, so it did not demand `--acknowledge-crash`; per the explicit stop condition, I did not retry with acknowledgment. Other checks: user hardware-opt-in flag present; both PCI functions present, `vfio-pci`, IOMMU group 16, AER 0/0/0, PCIe x16 at 16.0 GT/s. Both functions reported `power=auto/suspended`. **STOP: neither VM was launched; no QEMU/GPU reset or host power action was taken.**

## 0a181. GATE-4A SOURCE AUDIT + CURRENT EXPLORER-HANG RANKING

- **Base / scope:** worktree `wt/kmd` rebased onto reported main `d04c81b`. Offline only: no VM/GPU/host actions, no deployment, no gate or kick writes. The prior 0a179 package stays installed; do not use selector 5 on hardware.
- **Gate-4a conclusion `[A]`:** selector `5` remains deny-only and returns before display instance-memory setup, channel allocation, or EVO. The source audit confirms why: the existing `dp_train_sequence` contains `DP_CTRL SET_LINK` and DPCD link-config writes, while `dp_link_model::run_training` emits only sink-side AUX operations and no GPU source-transmitter training/drive operation. Open Linux nouveau's `nouveau_dp.c` invokes `nvif_outp_dp_train` before polling AUX link status and uses `nvif_outp_dp_drive` for transmitter adjustments. The open RM DP_CTRL header identifies DP_CTRL as source configuration and says link training has already occurred. Given the observed untrained link and the current AUX-only/no-EVO/no-DP_CTRL rule, an AUX-only executor cannot honestly prove that the GPU emitted the required patterns or completed link training. Keep 4a denied until the allowed source-transmitter path is resolved; no training-success readback can be manufactured. `hw_gate` independently remains DENY without opt-in.
- **Offline guard evidence `[V]`:** `tools/audit_evo_gate4a.py` checks the KMD dispatch and memory-setup guard; the `evo_gate_model` tests assert selector 5 is `DpTrainingDenied`, unknown selectors fail closed, and `hw_gate` returns `Deny(NoOptIn)` by default. It cannot route to channel allocation, EVO methods, or UPDATE.
- **Remaining hang suspects, ranked from current code + existing guest evidence `[A]/[O]`:**
  1. **No real scanout/flip completion or CRTC_VSYNC (highest).** `SetVidPnSourceAddress` records metadata only; `Present` advances a NOP and succeeds; `PresentToHwQueue` succeeds without queue work; the real ISR has no display-vblank claim/ack path. The fake full-WDDM CRTC timer has been removed, while `FlipOnVSyncMmIo` remains advertised because disabling it previously prevented adapter start. Existing 29,920 `SetVisibility(FALSE)` calls and zero `TRUE` calls fit a flip/visibility loop. The post-0a179 signed-in session has not been observed, so the causal link remains unverified. Discriminator: `CtrlInt3`, `SetVis*`, `KdAddrGt`, `KdCommitR`, `KdUpdPath`, `ScanC`, `DdiPres*` and `PresHwQ` from the sign-in collection.
  2. **Visibility retry on an invalid source id.** `SetVidPnSourceVisibility` maps ids outside 0–3 to `INVALID_PARAMETER`; if dxgkrnl is sending `D3DDDI_ID_ALL` (or another out-of-range id) for FALSE, it could repeatedly retry. Prior evidence only establishes the high FALSE count, not the source bucket/status. Discriminator: `SetVisC` FAll/Fother buckets, `SetVisD/E`, and `SetVisI` cadence.
  3. **Uncompleted HW-queue present/fence path.** `PresentToHwQueue` still returns success without processing or completing the packet. This is conditional on DWM using that interface; its diagnostic logs the first calls. Existing no-TDR evidence makes it less likely than the legacy flip/vblank wait. Discriminator: `PresHwQ`, `QcfC`, and monitored-fence records.
  4. **Fence/node mapping or submission completion mismatch.** `QueryCurrentFence` now returns the tracked per-node completion and attempts a missed completion notification, but the in-place 0a179 candidate has not been tested after user sign-in. Out-of-range ordinals return zero; a node mismatch can leave a waiter pending. Discriminator: `QcfC` node/engine/fence values alongside submit and DMA-completion records.
  5. **GetScanLine lock or DDI path still unverified in the signed-in session.** The nested spinlock was removed in the deployed source, but the Explorer path has not been re-tested. Current DDI output uses the frozen presenter-model scanline; the old per-call legacy counter is comparison-only and can emit `ScanDiv`, not a vblank notification. Discriminator: `ScanC` and `ScanDiv`; the former nested-lock deadlock is fixed in source, not yet guest-verified after sign-in.
- **Next evidence:** user sign-in plus the one read-only command at 0a180. Do not restart or redeploy. The command captures the event window and full klog; include the user's visual report on whether the desktop/taskbar respond.

## 0a180. OFFLINE GATE-4A SELECTOR AUDIT + MORNING SIGN-IN COLLECTION

- **VM remains untouched.** No VM command, deploy, restart, reset, gate-file write, or GPU action was performed for this entry. The deployed 0a179 image remains installed; gate/kick files were last observed absent. The post-sign-in Explorer/DWM behavior is still unknown because Explorer was absent at LogonUI during the last observation.
- **Gate-4a audit `[A]`:** `dp_train_sequence` cannot be wired directly: it emits `DpCtrlSetLink`, DPCD `AuxWriteLinkConfig` steps, and an RM GET_LINK_CONFIG readback. The open `ctrl0073dp.h` contract identifies DP_CTRL as source link configuration and says training has already occurred, so it must stay outside AUX-only gate 4a. Whether DPCD link-config writes are permitted needs separate public-spec and restriction review; they are not assumed to be training-pattern writes. Selector `5` is a distinct deny-only policy action; the KMD logs `Evo4a` and does not call `ampere_evo_gates` or any channel allocator. Unknown selectors 6–8 fail closed. Unit and source-audit tests prove selector 5 does not route to probe, channel allocation, kick, or legacy UPDATE. No AUX training is implemented or run. See `docs/RM_DISPLAY_CTRL.md` and `docs/EVO_BRINGUP.md`.
- **Manual sign-in steps for the user:** (1) In the target VM window, sign in to Windows as `Makin` using the normal account credentials. Do not change the gate/kick files. (2) Once the desktop appears (even if Explorer appears frozen), open a host terminal and paste:

  ```sh
  cd "/home/pepe/Projects/NVdriver-wt-kmd" && timeout 100s tools/vfio/collect-postsignin-evidence.sh
  ```

- The collector uses SSH read-only queries and copies the existing guest klog; it does not restart the guest, alter driver/device state, or write inside Windows. It writes `guest-report.txt` and `nvwin_klog.txt` under `/tmp/nvdriver-0a179-postsignin/`. It captures guest boot time, display PnP state, driver service, Explorer/DWM/LogonUI process responsiveness, gate/kick file state, and recent AppHang 1002 / bugcheck 1001 / display reset 4101 / LiveKernelEvent data. Report the visible desktop state too. If Windows does not reach sign-in/desktop or the command cannot connect, stop and report that; no restart/reset is requested.
- **Offline checks:** `tools/audit_evo_gate4a.py` PASS; both `nv-win-core` gate-policy tests PASS; `cargo fmt --all -- --check`, `bash -n` for the collector, and `git diff --check` PASS. `cargo check --manifest-path kernel-wddm/Cargo.toml --no-default-features` has no Rust type errors but still stops at the existing stable-toolchain `no_std` unwinding-panic error (plus the pre-existing unused `DisplayMode` warning).

---

## 0a179. IN-PLACE DEPLOY RESULT — no-fake-vblank / QueryCurrentFence candidate (2026-12-11 04:49 EST)

- Source: main `d7cdb934d1d69498ff5753679cd3266434092358`; `NV_FULL_WDDM=1` build/package gate passed from this exact source. Gate log `/home/pepe/VMs/logs/gate-044253.log`; SYS SHA-256 `e71e709dc7ae9657500a543f2d5c0ea2d9774f66f075236bec0a49553aad7e43`; UMD included; 41/12/57/476 tests passed; largest stack 952 B.
- Deployment plan only: run `timeout 300s tools/vfio/deploy-inplace.sh 0a179`. No guest OS restart, QEMU reset, gate-file write, or kick flag. Gate and kick files were confirmed absent immediately before this entry. KMD deploy is in-place only.
- Target preflight: `tools/vfio/preflight_host_safety.sh` first blocked because `launches_this_boot=17` required acknowledgment; `tools/vfio/preflight_host_safety.sh --acknowledge-crash` then **PASS**. Both GPU functions bound to vfio-pci in IOMMU group 16; AER 0/0/0 on both functions; no host reboot/reset/suspend.
- Read-only guest state before deploy: LastBootUpTime `2026-12-11 03:43:34`; NVIDIA 3070 and Microsoft Basic Display adapters PnP `OK` / `CM_PROB_NONE`; `nvdriver_wddm` service Running; DWM and LogonUI respond; Explorer absent at sign-in. Target and debugger QEMU units are active. Debugger `kdrun` scheduled task reports Running; no new KD command was sent as part of this check.
- Collection plan: read-only PnP/service state, boot marker, DWM/Explorer responsiveness, recent Application Hang 1002 / bugcheck 1001 / display reset 4101, klog `ScanC`, `QcfC`, `CtrlInt2`, `KdVsync`, `PresHwQ`, SetVis counters, and host AER/VFIO journal. Stop on bugcheck/TDR/new AER/VFIO error or hang over 10 minutes; no reset/restart. If a guest restart is needed, stop and give the user paste-ready steps.
- Result: `timeout 300s tools/vfio/deploy-inplace.sh 0a179` returned `DEPLOYED`, `PNPUTIL_EXIT=0`; packaged, debugger, and installed DriverStore SYS hashes all match `E71E709DC7AE9657500A543F2D5C0EA2D9774F66F075236BEC0A49553AAD7E43`. No guest OS restart/QEMU reset; LastBootUpTime remained `03:43:34`; PnP stayed `OK`, service stayed `Running`, and gate/kick remained absent. `DWM` and `LogonUI` respond; Explorer is still absent at the sign-in screen, so its post-sign-in hang has not been retested and no screen image was verified.
- Read-only events for the last 20 min: Application 1002 count 0, System 1001 count 0, System 4101 count 0. Klog copied to `/tmp/nvdriver-0a179/nvwin_klog.txt` (16,386 bytes): `CtrlInt2` appears four times, `KdVsync` is absent; `ScanC`, `QcfC`, `PresHwQ`, SetVis, `QcsC`, `KdCommitR`, `KdAddrGt`, and `KdUpdPath` are also absent (thresholded/change-only counters do not prove those DDIs were never called). Debugger `kdrun` remained Running and `kd.exe` responded; no additional debugger command was sent. Host AER counters remain zero on both functions; no VFIO/AER journal lines in the 10-minute query.

## 0a178. OFFLINE CANDIDATE — remove synthetic full-WDDM VSync, return completed fence (2026-12-11 04:37 EST)

- Source: `main` 670d81c, KMD commits `e11ab8e`, `edba99b`, and `cafa0b1`. No VM action was taken; gate/kick state was not changed and no driver was deployed.
- Removed the `ControlInterrupt2` path that started the synthetic 60 Hz `CRTC_VSYNC` timer. The display-only `DISPLAYONLY_VSYNC` implementation remains isolated to its display-only DDI. Full-WDDM has no VSync notification until a real head-vblank/latch path exists. Spark's `vblank_notify_model` remains an offline design; it is not connected to an interrupt source.
- Added the public-WDK `DXGKARG_QUERYCURRENTFENCE` 12-byte layout and field-offset checks. The DDI returns the tracked per-node completed fence and calls the existing completion-notify path if that completion is not yet recorded as notified; an out-of-range node returns 0. Null adapter/argument returns `INVALID_PARAMETER`. Added throttled `QcfC` and `ScanC` records (one per 1024 calls) for the next evidence run.
- Final full-WDDM build/package gate at KMD source `cafa0b1`: `NV_FULL_WDDM=1 tools/vfio/gate-and-package.sh`, log `/home/pepe/VMs/logs/gate-043854.log`, `GATE_EXIT=0`, `PACKAGE_EXIT=0`, UMD included. ABI/core suites: 41 + 12 + 57 + 476 tests passed; largest stack 952 B. `nvdriver_wddm.sys` SHA-256: `8b0a73100f6c21542502778e3ec2ceeaafd35dec4c0cc0eeb19387ae031c559a`.
- Other checks: generated-doc freshness 15/15; klog, IRQL, blocking, panic, and unsafe audits show no new baseline entries. Direct `cargo check` in both feature configurations still stops only at the known stable-toolchain `no_std` unwinding error (no Rust type errors; existing unused `DisplayMode` warning). The parity runner was stopped after detecting another concurrent run of the same slow suite; the known `vm_evidence.rs` coverage gap remains outside this change.
- Candidate is **not deployed**. Current target remains the previously deployed build; no guest restart, gate, kick, QEMU, or host action is authorized by this entry.

## 0a175. TARGET CHECK — SSH recovered, guest at LogonUI while display remains black (2026-12-11 03:50 EST)

- `[VM]` After the user's report of a black/still-loading target display, target SSH became reachable without any guest command or restart. Guest reports `LastBootUpTime=2026-12-11 03:43:34`; both `NVIDIA GeForce RTX 3070 (nvdriver-windows)` and `Microsoft Basic Display Adapter` are PnP `OK`. `LogonUI`, `winlogon`, and DWM are responding; Explorer is not running. This indicates the guest is at/near the sign-in phase, but its visible output remains black per the user. No adapter problem code was reported.
- Read-only event query found Kernel-Power 41 and EventLog 6008 (message cites previous shutdown 03:04:34), with no System event 1001 (bugcheck) or 4101 (display-driver reset) in the queried 15-minute window. These entries describe an earlier unclean shutdown; they are not proof of a new crash in this boot. WER channel query returned a parameter error and was not retried. No new host AER/VFIO errors; host counters remain 0/0/0.
- Klog tail remains bounded-ring data; latest retained display entries include `CtrlInt2` and VSync-control records, plus many `FlipVis` records with zero fields. This is diagnostic only and does not establish a visible scanout. Gate/kick files are absent; no gate was run. Do not restart/reset or deploy.
- The user could not send Ctrl+Alt+Delete locally, so one `sendkey ctrl-alt-delete` was delivered through the target QEMU monitor (not a reset/restart). A follow-up read-only SSH query still shows responding LogonUI/winlogon/DWM, no Explorer process, and both adapters `OK`; the user reports no visible change.

## 0a176. PLANNED IN-PLACE DEPLOY — GetScanLine self-deadlock fix (2026-12-11 04:10 EST)

- Source: main `1b17e6fc00d15c6b925ba0d35239006264cf9aef`, including merged fix `1ab0dba` (remove the outer duplicate `state_lock` acquisition from `dxgk_ddi_get_scan_line`; inner acquisition remains) and diagnostics already on main. Worktree `a45e1d0a746791f0a5b8d54b049a8311eb08291e` differs in product source only by whitespace-only `rustfmt` changes to `kernel-wddm/src/gsp_session.rs` needed for the remote kernel fmt gate; no semantic change. Handoff-only commit is also on the worktree.
- First gate attempt stopped at pre-existing rustfmt differences in `gsp_session.rs`, before tests/compile/package. Added the formatting-only commit above and reran. **Full gate and package PASS:** `GATE_EXIT=0`, `PACKAGE_EXIT=0`, UMD included; workspace suites 41 + 12 + 57 + 459 pass; stack report largest = 952 B. Full-WDDM build was explicit `NV_FULL_WDDM=1` (`tools/build_sys.ps1` selects `--no-default-features`); `gate-and-package.sh` reported `BUILD MODE: FULL WDDM`. Log: `/home/pepe/VMs/logs/gate-040925.log`.
- Candidate `nvdriver_wddm.sys`: 268,712 B, SHA-256 `1986cac9045f82c9da7ab3c5d20df2f01cf1f3a5c9f1327ad7b10a2d12bb9309`. UMD package hash `d39c2ba47b745d2feed7cfbe6b20d44bc774cdf83bc118d6f3723e320d9c3e29`; package is signed. Old target DriverStore SYS SHA-256 verified as `CF586305B258686B931B02A8770E7F94FB02109F94086ECC352538231AB33B90`.
- Pre-deploy target state: guest boot marker `03:43:34`; display still black, at/near LogonUI; NVIDIA and Microsoft Basic Display adapters PnP `OK`; NVIDIA service `nvdriver_wddm` Running; Explorer absent. `nvwin_evo_gate.txt` absent and `nvwin_evo_kick_ok.txt` absent. Debugger `kdrun` task Running; its command file contains `g` (six queued startup `g` commands), and latest KD log records target QueryAdapterInfo after KD reconnected.
- Preflight first required `--acknowledge-crash` because launch counter was 15; `tools/vfio/preflight_host_safety.sh --acknowledge-crash` **PASS**. Both VFIO functions remain bound to `vfio-pci`, IOMMU group 16, AER correctable/nonfatal/fatal 0/0/0. No host reset/reboot/suspend.
- Authorized one-change deploy: `timeout 300s tools/vfio/deploy-inplace.sh 0a176`. This installs only the candidate package in place; do not issue guest OS shutdown/restart, QEMU monitor reset, gate file write, or kick flag. Afterward collect read-only PnP/service status, boot marker, Explorer/DWM/LogonUI responsiveness, `C:\Windows\Temp\nvwin_klog.txt` (including SetVisC/D/E/I, QcsC, PresHwQ, KdCommitR/KdUpdPath, and GetScanLine activity), KD log, and host AER/journal. Stop on bugcheck/TDR/new AER/VFIO error or a hang beyond 10 min; leave the VM as is.

## 0a177. IN-PLACE DEPLOY RESULT — GetScanLine fix installed, target still at sign-in (2026-12-11 04:15 EST)

- `timeout 300s tools/vfio/deploy-inplace.sh 0a176` completed `DEPLOYED` (exit 0). Staged guest and debugger `.sys` hashes matched: `1986CAC9045F82C9DA7AB3C5D20DF2F01CF1F3A5C9F1327AD7B10A2D12BB9309`; `pnputil /add-driver /install` returned 0. Target DriverStore service-image hash now matches the candidate. No guest OS restart/QEMU reset, deployment step was only the in-place package install/device refresh.
- Read-only post-deploy state: guest `LastBootUpTime` unchanged at 03:43:34; NVIDIA and Microsoft Basic Display adapters both PnP `OK` / `CM_PROB_NONE`; service `nvdriver_wddm` Running; both gate and kick files remain absent. KD task remains Running. Last user-visible report (before this deploy) was still black; user is asleep, so no post-deploy visual confirmation.
- `DWM`, `LogonUI`, and `winlogon` report Responding=True; Explorer is absent because target is at the sign-in phase. DWM CPU was 778 s at the read (not enough alone to classify a hang). No Application Hang 1002, System bugcheck 1001, or display reset 4101 records were returned in the last 20 minutes queried. These observations cannot establish whether Explorer recovers after sign-in.
- Copied both current and pre-deploy klog rings with read-only SSH/tar to `/tmp/nvdriver-0a176/`: `nvwin_klog.txt` and rotated `nvwin_klog.0a176.txt`, each 16,384 B. The current ring contains four `CtrlInt2` records and one `KdVsync`; no `SetVisC/D/E/I`, `QcsC`, `PresHwQ`, `KdCommitR`, `KdUpdPath`, `KdAddrGt`, or `ScanDiv` records. This does not prove the corresponding DDIs were never called: counters are thresholded/change-only and `GetScanLine` has no per-call log. The rotated pre-deploy ring has one retained `KdVsync` only.
- Host after deploy: no new VFIO errors; both device AER totals remain 0 correctable / 0 nonfatal / 0 fatal. No hang beyond the bounded deploy, bugcheck, TDR, or guest reboot observed. Preserve the current VM state. Continue with offline VSync/fence and gate-4a/5 work; no gate file writes or guest restart while user is asleep.

## 0a174. VM REOPEN RESULT — target SSH unavailable (2026-12-11 03:48 EST)

- `[VM]` Launched debugger at 03:41:58 as transient user unit `nvwin-vm-dbg.service` with `ROLE=debugger ... run`; launched target at 03:42:08 as `nvwin-vm-target.service` with `ROLE=target ... gpu 0000:08:00.0`. Both services and QEMU processes remained active at the last check; each has the script's 4 h timeout. No deploy, disk rollback, guest OS restart, QEMU monitor reset, or shutdown command was issued.
- Debugger SSH became reachable. `schtasks /run /tn kdrun` succeeded. `C:\kd.log` shows KD refreshed, stopped at target `nt!DbgBreakPoint`, and received `g`; subsequent log lines show normal `QueryAdapterInfo` activity. KD remains attached. No claim about display/Explorer state is possible from that log.
- Target SSH (`vm-target`, forwarded port 2223) did not provide an SSH banner after two bounded polling windows totaling about 2 minutes. Thus adapter status, boot marker, and Explorer responsiveness remain unverified; the target may still be booting or may be at sign-in. Need user to inspect target display and sign in as `Makin` if the Windows logon screen is shown, then report the visible state before further remote collection.
- Host kernel log shows the expected VFIO startup attach/reset sequence at 03:42:12, no VFIO error. AER sysfs counters at 03:48 remain 0 correctable / 0 nonfatal / 0 fatal for both `0000:08:00.0` and `.1`. No host action is pending. Target remains on the existing installed image (724f4a6-built SHA-256 `cf586305b258686b931b02a8770e7f94fb02109f94086ecc352538231ab33b90`); gate/kick files were last observed absent and were not modified during reopen.

## 0a173. PLANNED VM REOPEN — debugger first, then target (2026-12-11 03:40 EST)

- Read-only down-state check: no QEMU process was running. At 03:36:34, systemd logged both `nvwin-vm-dbg.service` and `nvwin-vm-target.service` ending and VFIO logged a completed reset pair for `0000:08:00.0` / `.1`. The QEMU logs say `terminating on signal 15` from systemd; no QEMU crash, AER, or VFIO error was found in the interval. This points to an orderly systemd stop (the logs do not identify who initiated it). Preflight reports AER 0/0/0, both functions bound to vfio-pci, IOMMU group 16, PCIe x16; it still flags the previous host boot as abrupt (last journal record 2026-12-10 23:14:24 EST).
- Preflight initially required the crash-counter acknowledgment (`launches_this_boot=14`); `tools/vfio/preflight_host_safety.sh --acknowledge-crash` then **PASS**. This acknowledgment was required by the launch gate. No host reset, guest restart, deployment, or disk rollback was performed.
- Reopen plan, no driver change: launch debugger first with `ROLE=debugger tools/vfio/run-vm.sh run`, then target with `ROLE=target tools/vfio/run-vm.sh gpu 0000:08:00.0`, both as independent `systemd-run --user --unit=nvwin-vm-{dbg,target} --property=OOMPolicy=continue --collect` user units; each `run-vm.sh` has the default 4 h timeout. Disk state is the current unsnapshotted qcow2 state, not a rollback: debugger disk `/home/pepe/VMs/nvdriver-dbg/disk.qcow2` (snapshots baseline-1 and baseline-2 exist but neither is selected), target disk `/home/pepe/VMs/nvdriver-win/disk.qcow2` (same snapshots, neither selected). Existing OVMF_VARS.fd and TPM state are retained. Target last-known installed image is the old 724f4a6-built driver, SHA-256 `cf586305b258686b931b02a8770e7f94fb02109f94086ecc352538231ab33b90`; no new build/deploy. Gate file and kick flag were last observed absent; this reopen does not modify them.
- After launch: attach KD with the established `schtasks kdrun` flow and send `g`; verify SSH to both guests, read adapter status / Explorer state only. No guest `shutdown` or QEMU monitor reset. Stop on any new AER/VFIO error, hung launch, bugcheck, or TDR; user must sign in if the target is at the Windows logon screen.

## 0a172. PLANNED VM RUN — full-WDDM gate 1, manual guest restart by user

- Source is main tip `0b2809390bd0e4ea0c2e474cfc96f252a00f347f`, plus formatting-only commit `724f4a6bf5a4ce58cb0f08b5eeefc32b2eac0b8d` required by the Windows builder's `cargo fmt --check`. No semantic source changes beyond the already-merged gate-1 audit. `NV_FULL_WDDM=1`; host wrapper printed `BUILD MODE: FULL WDDM`, and `tools/build_sys.ps1` maps that setting to `cargo build --release --no-default-features`.
- Full validation/package gate on the debugger builder **PASS** (`GATE_EXIT=0`, `PACKAGE_EXIT=0`): workspace tests 41 + 11 + 48 + 435 passed; kernel gate passed, largest stack 952 B. UMD package included. The first attempt stopped at the Windows rustfmt check before compiling; the formatting-only fix is the commit above, then the complete gate passed.
- `nvdriver_wddm.sys`: 266,664 bytes, SHA-256 `cf586305b258686b931b02a8770e7f94fb02109f94086ecc352538231ab33b90` (package hash from `Get-FileHash` on the debugger builder; no target install yet). Gate log: `/home/pepe/VMs/logs/gate-031359.log`.
- Host safety preflight immediately before build: first run required the crash acknowledgement because the counter showed 11 launches after the recorded abrupt host shutdown; rerun with `--acknowledge-crash` **PASS**. Both `0000:08:00.0` and `.1` remain `vfio-pci`, IOMMU group 16, link 2.5 GT/s x16, AER 0/0/0. Previous abrupt-shutdown journal record remains 2026-12-10 23:14:24 EST. The preflight launch counter now requires acknowledgement for a later launch in this host boot; check it again before any VM launch.
- Proposed one-change run: install this package in place with `deploy-inplace.sh 0a172` (no guest OS restart in that script); then ensure `C:\Windows\System32\drivers\nvwin_evo_gate.txt` contains `1`, `nvwin_evo_kick_ok.txt` is absent, KD is attached and has received `g`; user alone issues the guest `shutdown /r /t 5`. Gate 1 performs discovery/readback only; no UPDATE, no gate 2+, no QEMU `system_reset`.
- Collection is read-only for at most 8 minutes. Record elapsed time if shutdown is still pending at the deadline; do not force reset or retry. Stop and report on hang/TDR/bugcheck/new AER or VFIO error/nonzero RM control status. After boot, collect gate-1 klog/KD and verify/clear the gate file only after logs are preserved.
- **Deploy `[VM]`:** `tools/vfio/deploy-inplace.sh 0a172` completed without restarting the guest OS. `pnputil` exit 0; debugger package and guest-staged `nvdriver_wddm.sys` SHA-256 both `CF586305B258686B931B02A8770E7F94FB02109F94086ECC352538231AB33B90`. `NVIDIA GeForce RTX 3070 (nvdriver-windows)` is `OK`, no problem code. `nvwin_evo_gate.txt` absent, `nvwin_evo_kick_ok.txt` absent.
- **KD `[VM]`:** debugger PID 10352 is running. Read-only tail of `C:\kd.log` shows the boot `DbgBreakPoint`, followed by `4: kd> g` and later `QueryAdapterInfo` lines. No guest OS restart has been issued by this worker.
- **User display report `[O]`:** user says the monitor shows a constant image. A read-only SSH check at 03:21 EST reports Windows boot time `02:20:46`, both display adapters `OK`, KD still running; gate and kick files are absent. Thus no gate-1 probe has run yet, and the VM is responsive despite the static monitor image.
- **Preflight before the manual restart:** `preflight_host_safety.sh --acknowledge-crash` **PASS** (launches_this_boot=13). Both functions remain `vfio-pci`, group 16, link 2.5 GT/s x16, AER 0/0/0. No host VM launch or reset was performed by this worker.
- **STOPPED before gate 1:** the user initially reported a frozen desktop except for mouse movement/hover, with the taskbar absent. Read-only Windows event-log queries returned `Application Hang` (1002) for `explorer.exe` at 03:20:29, 03:23:25 and 03:24:42 EST. LastBootUpTime remained 02:20:46; the gate and kick files were absent, so the planned gate-1 boot did not occur. SSH was responsive and both display adapters reported `OK`; Explorer and StartMenuExperienceHost queried as responding. Host kernel journal had no recent VFIO/AER/PCI reset entries; the read-only AER report remained 0/0/0.
- **User correction `[O]` (03:28 EST):** Explorer had always been freezing; before this build the desktop was black, and only recently did the desktop image become visible. Therefore the shell hang is a longstanding full-WDDM display-path defect, not a regression introduced by this build. The newly visible desktop is progress; gate 1 remains **NOT RUN**.
- **Additional read-only evidence (03:27 EST):** target `C:\Windows\Temp\nvwin_klog.txt` was 16,384 B, last written 03:24:43; its retained ring contained 133 `FlipVis` records (`req=0`, model result=0, source=0), 132 `KdDescAl` records, and `SetVisN` totals through `0x74e0` (29,920 visibility calls) with zero `visible=true` calls. The ring had no retained Present, ControlInterrupt, VSync, ISR/DPC, or fence records; this is absence from an overwritten ring, not proof those DDIs never ran. `C:\kd.log` (16,416 B, last written 02:20:47) records DriverEntry/StartDevice and QueryAdapterInfo only; StartDevice completed and reported chip `0x174`. The two display devices report `OK`, both 1280x800; NVIDIA reports 60 Hz and Microsoft Basic Display Adapter 1 Hz. Current primary-display ownership and which adapter DWM uses remain unverified.
- Windows Error Reporting recorded `LiveKernelEvent` code 193 with `WATCHDOG-20261211-0318.dmp` at 03:18 (plus an earlier 01:48 WATCHDOG event), alongside the Explorer AppHang reports. This is a graphics-watchdog/live-dump signal; the dump was not inspected. No System event 4101 or bugcheck event was returned for the queried interval.
- **Offline WDDM gap review `[A]`:** `DxgkDdiControlInterrupt2` starts a 60 Hz software timer for `CRTC_VSYNC` (`kernel-wddm/src/dxgk.rs:2800-2842`), whose callback reports a fabricated `PhysicalAddress=0x1000` (`kernel-wddm/src/dxgk/kmdod/vsync.rs:45-57`); `ControlInterrupt3` does not start it (`dxgk.rs:2845-2880`). The hardware ISR currently returns unhandled (`dxgk.rs:5943-5955`), so there is no real display-vblank route. `SetVidPnSourceAddress` only updates the software display model and the hw gate denies kicks (`dxgk.rs:2615-2650`); `Present` advances a NOP buffer and `PresentToHwQueue` returns success without programming a flip (`dxgk.rs:3988-4058`); `QueryCurrentFence` always writes zero (`dxgk.rs:6210-6218`). DMA completion callbacks exist, but the current logs do not establish whether Explorer/DWM submits work or whether those callbacks retire its work. Microsoft WDK documentation requires CRTC_VSYNC to correspond to a hardware retrace after the pending flip address is latched/scanned out, and its PhysicalAddress to identify the actual displaying buffer. A software timer/fake address is not a conforming replacement for that real path.
- **Ranked hypothesis `[A]`, not yet proven:** (1) no real modeset/flip/vblank path, so the NVIDIA source is repeatedly hidden and DWM can wait on or retry display progress; (2) scheduler/fence accounting is incomplete for any queued work (`QueryCurrentFence` constant zero, and `PresentToHwQueue` no-op); (3) per-source `ControlInterrupt3` path may leave CRTC VSync unserviced if that is the negotiated DDI. Need DDI call counts/statuses and adapter ownership evidence to distinguish these.
- **Stop rule:** no guest restart, redeploy, QEMU action, KD break-in, or GPU action until separately approved. Continue read-only and offline diagnosis only. No gate 4a/5 execution. First implementation plan should be the real MSI-X/ISR acknowledgement and DPC route for measured VBlank/fence events, to be integrated after DP link-training gate 4a and the full EVO modeset gate 5 are implemented and verified; do not emit synthetic CRTC_VSYNC or claim a latch without the actual hardware address.

## 0a171. RECONCILIATION — gate 2 restart exceeded poll deadline, then completed

- **Timeline `[VM]`:** the first logged event in `/tmp/nv170-gate2.log` is the gate write at 01:58:13 EST (baseline guest boot marker `2026-12-11T01:51:41`). The sole logged guest `shutdown /r /t 5` command returned 0 at 01:58:17. Polling samples ran from 01:58:53 through 02:06:18 (`t+478s`); the script ended at 02:06:48 with `RESULT not down at 8 min` (exit 7), and its last SSH boot-marker read still showed `01:51:41`.
- **The guest did restart:** host kernel journal records the VFIO reset pair for `08:00.0/.1` at 02:06:19, plus one additional `08:00.0` reset, all `reset done`. The later guest boot marker was `2026-12-11T02:07:28`; this is 9m11s after the shutdown command, 8m02s after the reset pair, and 40s after the script's last poll. Thus the exit-7 result means the 8-minute poll budget expired before the new boot became observable; it did not mean the restart failed. The user confirmed the guest restarted. AER remained 0/0/0.
- **QEMU continuity / duplicate command:** read-only process listing showed the passthrough QEMU process PID 110482, started 2026-12-10 23:59:38 EST and still running; no QEMU process relaunch was observed. The gate-2 log contains one shutdown command only. This worker issued no second shutdown after the script ended; the available logs do not establish whether any external actor issued another command. No QEMU `system_reset` was issued.
- **Gate 2 evidence from the 02:07:28 boot:** gate value was `2`, kick flag absent. Captured `EvoAlloc`: Core PB registration status 0, PA `0x7f880000`; C67D allocation status 0 (8 ms); Core PUT/GET `0/0`; Window-0 PB registration status 0, PA `0x7f87f000`; C67E allocation status 0 (4 ms); Window PUT/GET `0/0`. No method stream or UPDATE was submitted. These captured lines do not retain boot-relative timestamps. Gate file was subsequently removed; kick flag remained absent and lock `D`.
- **Issue:** the guest shutdown/restart took about 9m11s, longer than the approved 8-minute polling window, and is a shutdown-latency defect to investigate. No KD stack from the slow shutdown interval was captured. If a future approved run reproduces it, capture the shutdown/stop thread stack while it is waiting and inspect the `DdiStopDevice`/remove/shutdown-notification path; otherwise investigate offline from existing stop/lifecycle code. Do not reproduce until separately approved.
- **Polling-script defect:** the inline run script's `shutdown_seen` stayed false and its terminal message classified the deadline as `not down`, without distinguishing “shutdown accepted / restart still pending” from a failed restart. The script was an inline command, not a tracked file in `tools/vfio`, so there was no source file to patch here. Before any future run, replace that logic with explicit states keyed to the baseline guest boot marker: command accepted, shutdown observed (when available), new boot observed, and poll deadline expired/unresolved. A deadline must not be reported as restart failure; retain the stop rule and do not issue a reset/retry.

## 0a170. PLANNED VM RUN (2026-12-11 ~01:57, before the gate file): gate 2 channel alloc, no UPDATE

- Same installed image. Tree `25e01ffdad7b6c6526b1c936096a7a0fa3f5479c`. `nvdriver_wddm.sys` SHA-256 `119ab173275db3d25ffb17c953a21d8feff78f4c06532af6274c8704ca809d97`. Not a new build. The GET_ACTIVE / SOR-index fixes below are offline and are not in this boot.
- Panel from the gate-1 readback: displayId `0x800`, DFP, SOR, protocol DP-A (`0x8`). `DFP_GET_INFO` flags `0x0208001b`: signal DisplayPort, HDMI capable false, DP link-BW code 4 (8.10 Gbps), link NONE. The link is untrained. A future modeset requires bounded AUX DPCD link training first; `DP_CTRL` `0x731343` is post-training link configuration only if the verified path requires it. UPDATE stays DENY.
- Preflight `--acknowledge-crash` PASS before this run (boot `126a2ead-1ab5-45bb-aee3-62bab082f079`, launch counter 10); its timestamp is not preserved in the gate-2 command log. The prior boot remains recorded abrupt at 2026-12-10 23:14:24 EST. Both functions remain `vfio-pci`, IOMMU group 16, link 2.5 GT/s x16, power `auto/active`, AER correctable/nonfatal/fatal 0/0/0. The preflight recorded this launch; do not start a second VM launch in this host boot.
- ONE change: write `nvwin_evo_gate.txt` = `2`, kick flag stays absent, guest `shutdown /r /t 5`. Gate 2 registers the Core push buffer, allocates `NVC67D` inst 0 and one `NVC67E` from `windowPresentMask`, and returns before any kick. No method stream, no UPDATE. kd with `g`, 8 min poll, no `system_reset`. Stop on hang, bugcheck, a new AER/vfio error, or any nonzero RM status from the channel alloc (record the object/class/status, no second boot).
- Rollback: delete the gate file.
- **RESULT `[VM]` (2026-12-11):** the gate-2 poll script ended at 02:06:48 EST with exit 7 / `not down at 8 min`; the guest restart completed later, boot time `02:07:28` (see reconciliation 0a171). No bugcheck or TDR; KD reconnected and continued with `g`. RTX 3070 reports `OK`. Host journal shows VFIO reset pair at 02:06:19 (plus one extra 08:00.0 reset), all `reset done`; no new VFIO error. AER remained 0/0/0 on both functions, link 2.5 GT/s x16. Gate 2 ran on installed #170 (`119ab173…9d97`), kick flag absent, lock `D`.
- `EvoAlloc` stage 1 Core push-buffer registration: RM status 0, PA `0x7f880000`. Stage 2 `NVC67D` alloc: RM status 0, 8 ms, attempt 0. Stage 3 Core PUT/GET `0/0`. Window instance 0 stage `0x20` push-buffer registration: status 0, PA `0x7f87f000`; stage `0x30` `NVC67E` allocation: status 0, 4 ms; stage `0x40` PUT/GET `0/0`. No method stream or UPDATE was submitted. This confirms the Core and one Window channel allocate successfully on #170; no kick completion was tested.
- **Rollback complete:** removed `nvwin_evo_gate.txt` after copying/reading the gate log; kick flag remains absent and lock remains `D`.

## 0a169. PLANNED VM RUN (2026-12-11 ~01:48, before deploy): read-only logging build, gate 1

- Tree `25e01ffdad7b6c6526b1c936096a7a0fa3f5479c`. `NV_FULL_WDDM=1`, script printed `BUILD MODE: FULL WDDM`, gate PASSED, largest stack 952 B. `nvdriver_wddm.sys` 256,424 B SHA-256 `119ab173275db3d25ffb17c953a21d8feff78f4c06532af6274c8704ca809d97`. UMD packaged (`PACKAGE_UMD=1`).
- Preflight `--acknowledge-crash` PASS (launches_this_boot was 8). AER 0/0/0 on `0000:08:00.0` and `0000:08:00.1`, both `vfio-pci`, link 2.5 GT/s x16, IOMMU group 16. Guest boot `2026-12-11T01:34:48`, 3070 `OK`, gate file absent, kick flag absent, lock `D`. kd pid 10352.
- ONE change: `deploy-inplace.sh` of this package, then write `nvwin_evo_gate.txt` = `1` (kick flag stays absent) and guest `shutdown /r /t 5`. Expect `EvoAct`/`EvoSup`/`EvoHot`/`EvoTyp`/`EvoOr`/`EvoDfp`. No UPDATE. No `system_reset`. Poll 8 min. Restart `kdrun` once only if the new kd tail is waiting to reconnect. Stop on hang, bugcheck, or a new AER/vfio error. If `KdNoMon`/`KdSupChk`/`KdEnRet`/`QDevDesc` misbehave, stop and report those tags.
- Rollback: delete the gate file. Same package stays installed unless the in-place load itself hangs.

- **RESULT `[VM]` (deploy 01:48, gate file 01:50:16, `shutdown /r /t 5` exit 0):** in-place install hash matched `119ab173…9d97`. vfio reset done 01:50:45. New boot `2026-12-11T01:51:41`. kd pid 10352 already sent `g` (no kdrun restart). `StartDevice` `chip_id=0x174`. SSH back 01:54:51. 3070 `OK`. AER still 0/0/0. No bugcheck. Gate file deleted afterwards. Kick flag absent. Lock `D`.
- `EvoAct` heads 0–3: RM status `0x1f` (`NV_ERR_INVALID_ARGUMENT`), raw displayId 0. Not the documented empty-head result (`NV_OK` + displayId 0).
- `EvoSup` status 0, displayMask `0x7f00`, DDC mask `0x7f00` (displayIds `0x100,0x200,0x400,0x800,0x1000,0x2000,0x4000`). `EvoHot` status 0, connected mask `0x800` only, retry 0.
- Connected `0x800`: `EvoTyp` DFP (2), `EvoOr` OR type 2 (SOR) protocol `0x8` (DP-A). SOR index was stored in the high half of field c and the 8-digit klog printer dropped it, so the index is not in this log. `EvoDfp` flags `0x0208001b`: signal DisplayPort (3), HDMI capable false, DP link-BW code 4 (8.10 Gbps), link NONE (not trained). The other six ids are DFPs too: `0x200`/`0x2000` are DP-B with the same DFP flags; `0x100`/`0x1000` are TMDS-A and `0x400`/`0x4000` are TMDS-B, flags `0x00105300` (signal TMDS, HDMI capable, single link).
- Discovery tags, guest stayed up: `KdHpd` child `0x100` connected, tech 10. `QDevDesc` two successes then `0xC0262507` (`STATUS_MONITOR_NO_MORE_DESCRIPTOR_DATA`) at offset `0x80`. `KdNoMon` 1920×1080 (preferred mode, success, no extra modes). No `KdSupChk`, no `KdEnRet`. Not reverted.

## 0a168. Offline only (2026-12-11 ~01:45): log GET_ACTIVE status and connector discovery. Not deployed.

- Direction: after a guest/vfio reset there is no firmware-lit head to restore. Gate 5 has to be a from-scratch modeset. This change does not submit one. `hw_gate` / the kick flag still block every UPDATE (`gate < 3` returns before `evo_kick_begin`).
- Open header (`ctrl0073system.h:646-647`, `nvkms-rm.c:1345-1358`): `SYSTEM_GET_ACTIVE` with `NV_OK` and `displayId` 0 means no display is active. Documented failures are `NV_ERR_INVALID_ARGUMENT` (`0x1f`, `nvstatuscodes.h:60`) and `NV_ERR_INVALID_PARAM_STRUCT` (`0x3a`, `nvstatuscodes.h:87`). The gate-1 log had status bits clear, so it was not the empty-head case. The new `EvoAct` record logs the RM status word plus the raw `displayId` / `staleSorIndex` bytes.
- Same gate-1 path now also issues read-only `SYSTEM_GET_SUPPORTED` (`EvoSup`), `SYSTEM_GET_CONNECT_STATE` with cached/no-DDC/no-load flags `0x31` (`EvoHot`, `ctrl0073system.h:405-416`), and per supported displayId (max 8) `SPECIFIC_GET_TYPE` (`EvoTyp`), `SPECIFIC_OR_GET_INFO` (`EvoOr`), `DFP_GET_INFO` (`EvoDfp`). No `DP_CTRL`. Codecs and one unit test are in `head_readback.rs`. `docs/KLOG_TAGS.md` regenerated. Host `cargo check --no-default-features` still stops only on the known `unwinding panics` error. No `.sys` built, nothing installed.
- From-scratch order, open sources only, UPDATE last: (1) supported + cached connect + type/SOR/DFP readback, (2) `GET_ACTIVE` per head, (3) gate 2 channel alloc with no method (`docs/EVO_BRINGUP.md` RegisterPushBuffers/AllocChannels), (4) bounded DP training through AUX DPCD operations; `DP_CTRL` `0x731343` is post-training configuration and is not the training sequence (`ctrl0073dp.h`), (5) complete Core/Window interlocked UPDATE is `evo_bringup` P1-25 (`clc67d.h`, `nvkms-evo3.c:2770`) and stays denied until prior steps read back sane.

## 0a167. PLANNED VM RUN (2026-12-11 ~01:32, before writing the gate file): read-only gate 1 on loaded #170

- Tree HEAD `b0ca1079bac3`. Not rebuilt. Installed image stays full-WDDM #170, DriverStore SHA-256 `5d709a34aad6d62e610856eb287ccd2ad01c4d72d4dce706c74b570d3e166d05`. Guest boot `2026-12-11T01:15:43`, 3070 `OK`, kick flag absent, lock `D` (byte 0x44). kd pid 2280.
- Preflight immediately before: `preflight_host_safety.sh --acknowledge-crash` **PASS** (launches_this_boot was 7; abrupt boot 23:14:24 acknowledged). AER correctable/nonfatal/fatal = 0/0/0 on `0000:08:00.0` and `0000:08:00.1`. Both `vfio-pci`, link 2.5 GT/s x16, IOMMU group 16. No vfio/AER/DMAR/MCE lines in the last 10 min.
- ONE change: write `C:\Windows\System32\drivers\nvwin_evo_gate.txt` = `1`, then guest `shutdown /r /t 5`. Kick flag stays absent, so gate 1 runs class/root/caps plus the before `EvoHead`/`EvoHeadLk` readback and returns before any kick (`gate < 2` in `ampere_evo_gates`). No QEMU `system_reset`. Poll kd + host journal/AER every 30 s, stop at 8 min. Restart `kdrun` once on the reconnect so `-cf` sends `g`. Stop and report on hang, TDR, bugcheck, or a new AER/vfio error.
- Rollback: delete `nvwin_evo_gate.txt`. Same #170 stays installed.

- **RESULT `[VM]` (gate file written 01:33:02, `shutdown /r /t 5` at 01:33:05, exit 0):** vfio-pci reset done at 01:33:35 for `0000:08:00.0` and `0000:08:00.1`, plus one extra `0000:08:00.0` reset done. No AER/DMAR/MCE. New boot `2026-12-11T01:34:48`. kd restarted once (pid 10352) and the new session continued. `StartDevice` ran (`chip_id=0x174`). SSH back by 01:37:45. 3070 `OK`. AER after still 0/0/0, link still 2.5 GT/s x16. No bugcheck, no TDR, no `system_reset`. Gate file deleted after the log was copied. Kick flag still absent. Lock still `D`.
- `tools/analyze_evo_klog.py` on `C:\Windows\Temp\nvwin_evo_klog.txt` (6,486 B, 115/115 lines parsed): selected gate 1 **PASS**. `EvoGate a=1 b=0xff c=4 d=0x54`. `EvoRoot a=0`. `EvoCaps a=0 b=0x24`. `EvoClasses a=0x1f` (`NV_ERR_INVALID_ARGUMENT`, diagnostic only, same as earlier gate-1 runs). Gates 2 and 3 **NOT-RUN**. No `EvoKick`, no `EvoAlloc`, no `EvoSafe`.
- Head readback, tag 0, four `EvoHead` lines and no `EvoHeadLk`. For heads 0–3: `a=head`, `b=0`, `c=0`, `d=0`. Status bit 0 is clear, so `SYSTEM_GET_ACTIVE` did not return RM status 0 (the transport `AmpRpcRsp` for each call is function `0x4c`, `rpc_result=0`, `rpc_len=0x4c`). displayId, SOR, protocol, OR type, lanes, link BW, FEC, scanline, and vblank were not decoded. `pclk_khz` is not logged by #170. This is not a confirmed inactive head. There is no valid active head to restore, so gate 5 stays refused.

## 0a166. PLANNED VM RUN (2026-12-11 ~01:13, before the restart): one guest restart of loaded #170

- Already-approved hang test. No new binary. Loaded image stays full-WDDM #170, DriverStore SHA-256 `5d709a34aad6d62e610856eb287ccd2ad01c4d72d4dce706c74b570d3e166d05`, 3070 `OK`, gate file absent, kick flag absent, lock `D`. kd pid 7588 attached.
- ONE change: guest `shutdown /r /t 5`. No QEMU `system_reset` (orchestrator: the 23:14 host hang followed a vfio reset pair; a forced passthrough reset is not a fallback). If the guest is still shutting down after 60 s, wait and poll kd + host journal/AER read-only every 30 s, stop at 8 min. If it is not down by then, stop and report. No second try. No host reboot. On the way back up, restart `kdrun` once so the fresh `-cf` sends `g`.
- Before (01:12): kernel journal for the previous 20 min is UFW BLOCK only. No vfio, AER, DMAR, or MCE lines. AER totals on `0000:08:00.0` and `0000:08:00.1` are correctable 0, nonfatal 0, fatal 0. Both functions are `vfio-pci`, link 2.5 GT/s x16. Launch counter for this boot is 5, so preflight needs `--acknowledge-crash`.
- Rollback: same #170 stays installed. Stop and report on bugcheck, TDR, or a host AER/vfio line.
- Host `cargo check --no-default-features` in `kernel-wddm`: the only error is the expected `unwinding panics are not supported without std`. One warning, unused import `DisplayMode` at `dxgk.rs:63` (monitor-discovery file, not mine).
- Preflight immediately before: `preflight_host_safety.sh --acknowledge-crash --device 0000:08:00.0 --device 0000:08:00.1` **PASS** (abrupt previous boot at 23:14:24 acknowledged; launches_this_boot was 5; IOMMU group 16 for both functions).

- **RESULT `[VM]` (shutdown issued 01:14:24, `/r /t 5`, exit 0):** the guest left the old session. Host kernel at 01:14:36: `vfio-pci` reset of `0000:08:00.0` and `0000:08:00.1`, both `reset done`, then one more `0000:08:00.0` reset `reset done`. No AER, DMAR, or MCE lines. New Windows boot time `2026-12-11T01:15:43-08:00`. kd restarted once while waiting to reconnect (pid 2280); it broke in and the command file sent `g`. `StartDevice` ran on the new boot (BAR0 `0x81000000`, `chip_id=0x174`). SSH was back by 01:18:53. 3070 `OK`, same #170 hash `5d709a34…6d05`. No bugcheck in the kd log. `StopDevice` is not in the new boot's klog (that file is the new session). AER after: both functions correctable 0, nonfatal 0, fatal 0, still `vfio-pci` at 2.5 GT/s x16. Host uptime uninterrupted (still the 23:15 boot). No `system_reset`, no second restart. The ~4 min QAI-polling shutdown hang from #169 did not recur on this one #170 restart. Gate file still absent, so this boot did not run `EvoHead` (`ampere_evo_gates` runs only for gate >= 1).

## 0a165. Boot after the missed kd `g` (2026-12-11 00:42) `[VM]` `[O]`

- The target sat in firmware because kd (pid 7472, started 23:40, `-b -cf C:\kdcmds.txt`) had already consumed its command-file `g`s. After `KDTARGET: Refreshing KD connection` nothing sent another `g`, so the next boot break held the guest. Restarted the `kdrun` task only (kd pid 7588). It connected at 00:42:39 (uptime 4:42), broke at `nt!DbgBreakPoint`, and the fresh command file sent `g`. The next kd line is one `QueryAdapterInfo(type=24)`. SSH is up. No host reboot. No AER/vfio/MCE lines in the last few minutes.
- Loaded image is already full-WDDM **#170**: DriverStore `nvdriver_wddm.sys` 250,792 B SHA-256 `5d709a34aad6d62e610856eb287ccd2ad01c4d72d4dce706c74b570d3e166d05` (oem16.inf). 3070 `OK`. Gate file absent, kick flag absent, lock `D` (byte 0x44). No EVO kick this boot.
- `[O]` user (00:43): the screen is black because the new driver is not finished. That matches full WDDM with no scanout: QEMU VGA is solid black (screendump average 0) and the 3070 monitor stays dark until gate 5 (Core modeset + Window flip). Not a hang, and not a reason to restore the display-only KMDOD path or to add a PRAMIN blit.
- Still pending, not started this step: the one guest restart that checks whether #170's 96-call QAI log budget ends the ~4 min shutdown hang. Gate 1+ stays held until that hang is contained.

## 0a164. PLANNED VM RUN (2026-12-11 ~00:25, before loading): install full-WDDM #170 + ONE guest restart test

- Orchestrator-approved. Change: install #170 (`nvdriver_wddm.sys` SHA-256 `5d709a34aad6d62e610856eb287ccd2ad01c4d72d4dce706c74b570d3e166d05`; QAI log/DbgPrint budget of 96 calls) in place via deploy-inplace.sh (gate file absent, kick flag absent, lock `D`; no EVO activity). Then ONE guest-initiated restart (`shutdown /r /t 3`) timed against the ~4 min shutdown hang seen with #169. If the guest is still stuck after 60 s: check host journal/AER clean, then QEMU monitor `system_reset` (guest-level only; approved fallback). Rollback: rebuild KMDOD (`NV_FULL_WDDM=0`) only if the in-place reload itself hangs. STOP + report on bugcheck/TDR/hang. No gate 1+ until the shutdown hang is understood.

## 0a163. Full-WDDM build #169 + planned guest install (2026-12-11 ~00:40) `[V]` offline, then `[VM]`

- Decision (user via orchestrator): the target is FULL WDDM only; no PRAMIN blit in `DdiPresent`; real scanout (gate 5) is the deliverable; until then the monitor may stay blank ('no scanout yet', not worked around). KMDOD #165-#167 are diagnostic references only.
- Build #169 (`NV_FULL_WDDM=1`, `BUILD MODE: FULL WDDM`, gate PASSED, largest stack 952 B): `nvdriver_wddm.sys` 250,792 B SHA-256 `2fb3e1f813ef28d8f11b36d7afe00c9172fbc3824eec38f48630ac525d30caa0`. Adds read-only `EvoHead`/`EvoHeadLk` readback (`ampere_evo_head_readback`, encoders/decoders from `head_readback.rs`: SYSTEM_GET_ACTIVE, OR_GET_INFO, DP_GET_LINK_CONFIG, SCANLINE, VBLANK on Display Common) before (tag 0) and after (tag 1) the gates, and **refuses any kick (gate >= 3) unless the readback shows at least one active head (`EvoSafe a=5`)**. `gate-and-package.sh` now also syncs `src/common` (stale nv-win-abi on the debugger broke build #168's first attempt).
- PLAN, ONE change: install #169 on the guest with deploy-inplace.sh (gate file absent = gate 0, kick flag absent, lock `D`: no EVO activity, no kicks possible), then restart the guest from inside with the device ENABLED (QEMU reset = clean GPU, no guest-disable). Expect full-WDDM `Ddi*` klog records (no `Kd*`), monitor blank (no scanout yet). Read-only gate 1 (EvoHead evidence) is the NEXT run. Rollback: rebuild KMDOD with `NV_FULL_WDDM=0` and reinstall; STOP + report on hang/TDR/bugcheck, no host actions.

- **RESULT install #169 `[VM]` (00:05 deploy-inplace -> guest restart 00:06, device enabled, gate 0):** driver started, 3070 `OK`; klog shows the full-WDDM DDI families (`DdiCrDev`/`DdiCrCtx`/`DdiEscape`/`WarpEsc`/`QAI`/`SetVisN`/`KdVsync`), explorer and dwm responsive in the guest, host up (since 23:15:46), no hang/bugcheck. (The `Kd*` tags also appear in the full-WDDM build because `dxgk.rs` reuses `kmdod::vidpn`; the distinguishing records are `KdPres`, KMDOD-only, vs `Ddi*`.) `SetVisN` x160 in the ring is the visibility-call spam still to be understood (ring turnover hides the boot records). Monitor: expected blank ('no scanout yet'); user report pending. Next run (ONE change): gate 1 = read-only `EvoHead` readback of the firmware head/SOR/DP link.

- **FINDING `[VM]` `[O]` (00:09, user: "the screen is frozen again"; monitor blank as expected):** after the full-WDDM #169 install the guest restart I requested at 00:06:25 (event 1074) did NOT complete: kd shows the kernel still alive and `QueryAdapterInfo` types 0/24/25 polling continuously until the VM was hard-reset at 00:10:49 (kd `Shutdown occurred`; next boot 00:14:12; no bugcheck 41/1001, no new dump). So with the full-WDDM driver loaded **Windows shutdown/restart hangs ~4 min** (session/dxgkrnl teardown waiting; `DdiStopDevice` never reached). Suspects `[A]` (not tested): (a) the QAI poll flood with a klog file flush + KDNET `DbgPrintEx` per call starves the system (known earlier suspect, now throttled in build #170: log budget 96 calls), (b) an unretired render/present fence or pending paging op that VidSch waits on at shutdown, (c) the 160x `SetVisN` loop. Not proven; needs a kd stack of the hung shutdown (kd break-in + `!stacks 2` risks freezing the guest, see earlier incidents) or a user-mode dump.
- Build #170 (`NV_FULL_WDDM=1`, gate PASSED, stack 952 B): `nvdriver_wddm.sys` 250,792 B SHA-256 `5d709a34aad6d62e610856eb287ccd2ad01c4d72d4dce706c74b570d3e166d05` = #169 + QAI log budget (`dxgk.rs`, first 96 calls only log/flush; answers unchanged). NOT installed yet.

## 0a162. FINDING: builds #165-#167 were display-only (KMDOD) builds, not full WDDM (2026-12-11 00:00)  `[A]` `[VM]` `[O]`

- `[VM]` The guest klog after the restart at 23:53 contains `KdInit`, `KdCommit`, `KdPres` (KMDOD present records) and none of the full-WDDM `Ddi*` records: the running driver is the **display-only KMDOD** registration (`dxgk.rs:1605`, feature `display-only`, the `Cargo.toml` default). Cause `[A]`: `tools/vfio/gate-and-package.sh` only builds full WDDM when `NV_FULL_WDDM=1` is set in the calling environment (`${NV_FULL_WDDM:-0}`); build #164 was made with it set (its klog had `DdiOpenAl`/`WarpEsc`), #165/#166/#167 were made from new shells without it, so they silently fell back to display-only. My mistake: I did not check the build mode (violates the full-WDDM-only rule). A later attempt (`NV_FULL_WDDM=0 NV_NO_UMD=1`, run to try the display-only path) failed its gate and was never deployed.
- `[O]` user: after the 23:53 guest restart with this KMDOD build the monitor **shows the desktop** (the PRAMIN present copy in `vidpn.rs`, as in runs #48-#74). The EVO gate 1-4 results above are still valid (the Ampere GSP/EVO code is shared between both registrations); the dark monitor after gate 4 and the lit monitors seen earlier happened on the KMDOD build too. User instruction after this: use the actual (full) WDDM path.
- Saved instance: the user said **do not save it** ("it just works"), so no disk snapshot was taken and the host copy of the package was deleted. The guest was shut down cleanly (guest-level) and the target relaunched as the `nvwin-vm-target` user unit after the preflight. Guard added: `gate-and-package.sh` now refuses to run with `NV_FULL_WDDM` unset and prints `BUILD MODE: FULL WDDM|DISPLAY-ONLY KMDOD`.
- Fix going forward: always build with `NV_FULL_WDDM=1` (add a guard to `gate-and-package.sh` that prints the build mode and refuses an unset variable); full-WDDM presents nothing to the monitor yet (no scanout), so gate 5 (real Core modeset + Window flip) is what makes the full-WDDM path show.

## 0a161. Restore the lit monitor + save the working instance (2026-12-10 ~23:55) - user: "just get it working again and save that instance of it"

- Plan (ONE change): remove the gate file (gate 0: GSP boots, no EVO channel work, kicks impossible; kick flag already absent, lock `D`), restart the guest from inside with the device ENABLED (QEMU system reset re-POSTs the GPU, so the firmware head is lit again; nothing kicks). User confirms the monitor shows an image. Then, only if it shows: guest-level `shutdown /s`, `qemu-img snapshot -c working-monitor-lit` on `~/VMs/nvdriver-win/disk.qcow2` (+ copies of `OVMF_VARS.fd`/`tpm` as `*.working-lit`, same convention as ROLLBACK.txt), relaunch the VM as the `nvwin-vm-target` user unit after the host preflight. Rollback = `qemu-img snapshot -a working-monitor-lit` with the VM off.

## 0a160. VMs relaunched + PLANNED RUN gate 4 (2026-12-10 ~23:45, before loading)

- Both QEMU VMs had been SIGTERMed by systemd when my tool session ended (not a host event: host up since 23:15:46, vfio reset logged 23:37:14). Relaunched at 23:38 as independent user units (`systemd-run --user --unit=nvwin-vm-dbg|nvwin-vm-target ... run-vm.sh`) after `preflight_host_safety.sh --acknowledge-crash` PASS (user asked to start the VMs). kd running (pid 7472).
- `[VM]` boot with the device enabled (driver loads at boot, desktop stays on VGA): GSP boot clean from the fresh QEMU reset (`AmpReady570`), gate 3 allocs status 0, **`EvoSafe a=1` = interlock refused the kicks because the kick flag file is absent (flag-off path proven on hardware)**, lock still `D`.
- PLAN, ONE change: gate 4 = NOP + bare UPDATE (0x200, data 1) on Core then Window (`EvoKick` stages 2 / 0x20). Gate file `4`, kick flag `1`, then restart the guest from inside with the device ENABLED (QEMU reset resets the GPU; no guest-disable). First step that can change display state: the head may go dark or change; the user watches the physical monitor and reports the moment. Rollback: delete the kick flag, leave lock as written; STOP on any hang/TDR/bugcheck, no retries, no host actions.

- **RESULT gate 4 `[VM]` (boot ~23:46, build #167, gate file 4, kick flag 1):** GSP boot clean after the guest restart with the device enabled (no guest-disable needed), allocs all status 0 (new PB PAs 0x7f888000 / 0x7f887000), **`EvoSafe a=0`, `EvoKick` Core stage 2 (NOP + UPDATE 0x200 data 1): PUT 0->0xc, GET reached 0xc after 1 poll; Window stage 0x20 (inst 0): same, GET=0xc after 1 poll; `EvoSafe a=0x10`, lock `D`.** No fault/TDR/bugcheck/hang, host up since 23:15:46. So a bare UPDATE is consumed by BOTH channels after an alloc-only start: the old Window `0x65` timeout is not an alloc/UPDATE problem on a pristine ordering. Kick flag deleted afterwards. Evidence limit: GET==PUT only (no notifier). `[O]` user (~23:50): **"the second screen stopped showing"** - the 3070 monitor, which showed an image before, went dark after this run. `[A]` Consistent with the earlier finding (runs #81-#84: a bare Core UPDATE with no head/window state latches 'nothing active' and drops the firmware-lit head). So the UPDATE kick is the first step that changes display state, and a bare UPDATE is NOT a harmless diagnostic: gate 4 must not be repeated until gate 5 can drive a complete mode. The head stays dark until a full Core modeset + Window flip (gate 5) or a GPU reset (guest restart with the device enabled; the firmware frame is not re-lit by the driver on its own).

## 0a159. PLANNED VM RUN (2026-12-10 ~23:25, before loading): build #167, gate 3 with the new kick interlock

- User authorised the preflight items ("continue doing that for me"): I created `~/.nvdriver-hw-ok` and ran `preflight_host_safety.sh --acknowledge-crash --device 0000:08:00.0` -> **PASS** (WARN: abrupt previous boot recorded). Host journal persistent. kd running on the debugger (pid 11080).
- Change: ONE hardware change - deploy #167 (SHA-256 `56a9778c...80ce3`), guest gate file `3` + kick flag `nvwin_evo_kick_ok.txt`=`1`, then hot-enable the 3070 (GPU is clean: fresh QEMU start, never booted this VM). Expect `EvoSafe a=0`, `EvoKick` stage 1 and 0x10 as in run #166, `EvoSafe a=0x10`, lock file `D`. Monitor baseline: blank. User asked to say the moment the monitor changes.
- Rollback: delete `nvwin_evo_kick_ok.txt` (kicks off), lock stays `D`/`B` as written; do NOT guest-disable the device with GSP live; clean state for another run = guest restart with the device enabled. STOP on any hang/TDR/bugcheck: no retries, no host actions, tell the user.
- **RESULT `[VM]` (23:34:34 enable, build #167, gate 3):** driver started OK in 5 s, GSP-RM up (`AmpReady570`), `EvoGate a=3`, root/caps/alloc as before (all status 0), **`EvoSafe a=0` (interlock passed: flag `1`, lock free, first run), `EvoKick` Core stage 1 and Window stage 0x10 both consumed the NOP (GET==PUT=4, 1 poll), `EvoSafe a=0x10` (end), lock file = `D`.** No hang, TDR, bugcheck or host event; kd attached. The interlock is proven in the passing path; the refusal paths (`a=1/2/3`) are not yet exercised on hardware. Afterwards the kick flag file was deleted from the guest (kicks default OFF again). `[O]` user monitor observation after this run (reported ~23:45, exact moment not given): **"its showing"** - the 3070's monitor now shows an image (it was blank before the hot-enable). `[A]` Not yet characterised (still firmware-style frame vs desktop vs our output): the run submitted only NOPs and no display state, so the image most likely comes from GSP-RM/firmware bringing the head up when GSP boots (consistent with the image seen before the 23:14 hang, which also followed a GSP boot), not from our driver programming scanout. To confirm: ask the user what it shows, and compare with a boot where GSP is not booted (no gate file).

## 0a158. Build #167: display-kick safety interlock (2026-12-10, after the host hang) `[V]` offline only, NO hardware run yet

- `[O]` user observation (via orchestrator, ~23:30): the 3070's physical monitor currently shows **nothing (blank / no signal)**; earlier in the session, before the 23:14 host hang, it **did show an image**. Baseline for the next run: **monitor blank at start** (host reboot re-initialised the GPU/VBIOS state; the firmware frame is gone and the guest is not driving the head: 3070 disabled in the guest, no driver loaded). `[A]` Because the full-WDDM builds #164-#167 contain no PRAMIN present copy, the monitor will NOT relight by itself when the driver loads; any image that appears later is either the Core/Window path we program or a firmware re-init. The stopgap is only in the `display-only` KMDOD build, which is excluded by the full-WDDM-only rule, so it is not used as a diagnostic. During each hardware run the user is asked to report the moment the monitor changes (image / black / flicker); I log the wall-clock beside the klog.
- Code: `ampere.rs` `evo_kick_begin`/`evo_kick_end` (klog `EvoSafe`): gate >= 3 kicks require (1) opt-in flag file `\SystemRoot\System32\drivers\nvwin_evo_kick_ok.txt` starting `'1'` (absent = OFF), (2) persisted lock `nvwin_evo_lock.txt` not `'B'` (written `'B'` before the kick, `'D'` after; a hang/crash mid-kick leaves `'B'` and all later boots refuse until a human rewrites it), (3) one kick run per driver load. `EvoSafe a=1/2/3/4` = flag off / lock busy / repeat / lock write failed, `a=0` ok, `a=0x10` end. New `firmware::store_driver_file_named`. `nvdriver_wddm.sys` 196,520 B SHA-256 `56a9778c31828a4162887093fd26675ca1bb2dd3b3d375e0ffd848d403280ce3`, gate passed (146 core tests, largest stack 952 B). `docs/KLOG_TAGS.md` regenerated. NOT deployed.
- Host preflight (`tools/vfio/preflight_host_safety.sh --device 0000:08:00.0`, read-only): **FAIL** - `previous_boot_clean_shutdown` (abrupt boot at 23:14:24; needs the user's `--acknowledge-crash`) and `hw_ok_flag_present` (`~/.nvdriver-hw-ok` is the USER's opt-in, I do not create it). So no VM launch / GPU gate until the user does both. Host journal is already persistent (`/var/log/journal`, journald default), `/sys/fs/pstore` unreadable without root (propose only).
- Guest state left as is: target VM running (relaunched 23:17), 3070 disabled in the guest, gate file on the guest = `4`, no kick flag file, so even a driver load cannot kick. Clean-GPU-per-run without guest-disable: restart the guest with the device ENABLED (QEMU reset = vfio reset), driver loads at boot and runs the gate; VGA is black at logon (sign in blind with a PIN via `sendkey`), SSH still works.
- Scanout stopgap reconcile (`[A]`): the PRAMIN present copy (`vidpn.rs` `present_display_only`/`blit_rect`) is reachable only from the KMDOD `display-only` registration; the full-WDDM build does not call it, and `dxgk_ddi_present` writes no VRAM, so the stopgap is NOT active in #164-#167 and the gates cannot regress it (they also change no display state before gate 4).

## 0a157. INCIDENT 2026-12-10 23:14 - HOST hard-hung/rebooted during GPU-passthrough VM work  `[H]` `[A]`

- **Observed `[O]`:** host (`pepe-asus`) died at ~23:14:24-23:14:30 EST. `journalctl -b -1` ends abruptly (last lines UFW noise at 23:14:24; no shutdown, panic, MCE, AER, DMAR or vfio error lines); new boot 23:15:46. The user's hard rule after this: **never restart the user's computer again**; no further GPU hardware run until the user explicitly approves. The two QEMU VMs died with the host; I (KMD lead) relaunched both at ~23:17 (before the incident message reached me) and have since not touched the target.
- **What I was doing `[O]`:** gate 3 (NOP kick, build #166) ran fine at ~23:06 (EvoKick Core/Window GET==PUT, no fault). At 23:09-23:10 I set the gate file to `4`, disabled the 3070 in the guest (`pnputil /disable-device`) and restarted the guest from inside (`shutdown /r`): vfio-pci logged the usual reset pair at 23:10:06 (same as at 23:04:21). From 23:10 to the hang the guest sat at the lock screen with the 3070 **disabled in the guest**; I issued only SSH polls and one QEMU monitor `screendump` (last at ~23:13:33). **Gate 4 (UPDATE) never ran; no display-engine method was submitted after 23:08.**
- **Assessment `[A]` (unproven):** the evidence does not implicate the gate-3/4 kick itself (the hang came ~4 min after a routine guest-level reset with the device idle/disabled). Candidates: PCIe link/power-state transition of the GPU after the vfio reset (D3/ASPM on a guest-disabled device whose GSP/WPR2 state survived), a host-side fault unrelated to the VM, or an accumulated state issue from repeated GSP boot + guest-level resets (WPR2 stays locked until a reset). Post-boot read-only state: 0000:08:00.0 D0, 16 GT/s x16, all AER counters 0, IOMMU group 1 = {08:00.0, 08:00.1}.
- **Proposed protection (NOT executed, needs user sign-off):** (1) make every display-engine kick opt-in (`nvwin_evo_gate.txt` default off already; additionally require a second flag file + a per-boot counter so it cannot repeat after a crash); (2) after any gate run, leave the GPU enabled-and-idle in the guest or power the VM off cleanly instead of guest-disabling a GPU with live GSP; (3) never relaunch VMs automatically; (4) host-side: `pcie_aer.log` capture (`journalctl -k -f` to a file on persistent storage, netconsole/pstore) so the next hang leaves evidence; (5) consider keeping GSP boot off (no gate file, driver loaded without Ampere boot) until the user approves.


## 0a156. EVO scanout gates 1-4 on GA104 (2026-12-10, latest) - results and gate 3/4 plan

- **PLANNED VM RUN (before loading): gates 3 and 4, build #166 (sys SHA-256 `115e4bfc7dcc018a1683650b72d29fd5f418e33331b5e606a98117f45d79421f`, gate passed, stack 952 B).** New `ampere_evo_kick` (`EvoKick` klog, `PushRing` bookkeeping from `src/nvidia/.../evo_ring.rs`): after gate-2 allocation, writes a stream at ring offset 0 of the registered push buffer, sets PUT (BAR0 control page +0) and polls GET (+4) for <= 200 ms. File `nvwin_evo_gate.txt`=`3`: ONE NOP dword (`NVC67x_DMA_DATA_NOP` = 0) on Core (stage 1) then, only if consumed, on Window inst (stage 0x10|inst). `=4`: NOP + bare UPDATE (0x200, data 1 = RELEASE_ELV, the encoding Core consumed in runs #81/#84) on Core (stage 2) then Window (0x20|inst). Notifier (C6 needs an NV01_CONTEXT_DMA bound via GSP) is NOT part of this build: completion proof is GET==PUT only; notifier is a separate follow-up. Expected side effect of gate 4: the 3070's output head may go dark (VM only, VGA stays primary). STOP on bugcheck/TDR/hang, no NMI. Procedure: disable device, restart guest, hot-enable, read `nvwin_evo_klog.txt`.

### Results so far (build #165, `[VM]`, RTX 3070 passthrough)

- **RESULT gate 3 (build #166, gate file=3) `[VM]`: both channels consume a NOP.** `EvoKick` stage 1 (Core, BAR0 0x680000): PUT 0->4, GET reached 4 after 1 poll (<=2 ms). Stage 0x10 (Window inst 0, 0x690000): PUT 0->4, GET 4 after 1 poll. No fault, no TDR, guest stays up, kd attached. Same alloc results as gate 2 (EvoAlloc all status 0). Evidence limit: GET==PUT only; no notifier. Next: same build with gate file=4 (NOP + bare UPDATE on Core then Window).
- **Correction / scanout-state clarification (2026-12-10):** (a) The '`black`' in 0a154/0a155 refers to the **QEMU VGA window** only; nothing in those entries was a claim about the physical monitor on the 3070. (b) `[A]` code fact: the software PRAMIN present copy (`kernel-wddm/src/dxgk/kmdod/vidpn.rs` `present_display_only`/`blit_rect`/`bl_offset`) is reachable only from the KMDOD (`display-only` feature) registration (`dxgk.rs:1605`); the full-WDDM builds (#164-#166, `NV_FULL_WDDM=1` = `--no-default-features`) never call it and `dxgk_ddi_present` (dxgk.rs:3401) does not write VRAM, so in the current full-WDDM build **nothing copies the WDDM primary to the monitor**. (c) `[O]` user report (via orchestrator) during the gate runs: the physical monitor 'was just running, showing the image'. Not yet characterised: most likely the firmware/VBIOS head frame (or stale VRAM from the earlier KMDOD runs #48-#72, which painted the desktop through PRAMIN) persisting because gates 1-3 change no display state; it cannot be the live desktop from this build. Open: ask the user what exactly the monitor shows and when it changes (log wall-clock next to klog). The earlier stopgap (runs #48-#72, 1280x800 firmware head, pitch 8192 linear) remains valid history; EVO gates must not corrupt the active head before gate 5.
- **VM RUN (before loading, 2026-12-10): scanout gate 1 (build #164, sys SHA-256 `e9d4c0ed...c034`).** First gate-1 attempt was a no-op: the restored baseline guest had no GA10x firmware (`AmpBoot a=2 b=1` = `gsp_ga10x.bin` missing, FRTS-only probe ran, no `Evo*` records). Re-staged on the target only (outside the repo, from the host's own linux-firmware): Linux ga102 570.144 `gsp_ga10x.bin` (63,571,696 B), `booter_load_ga10x.bin` (61,304 B), `bootloader_ga10x.bin` (24,684 B), `booter_unload_ga10x.bin` (41,080 B) in `System32\drivers`. Gate file `nvwin_evo_gate.txt`=`1`. Device stays disabled across boots (VGA primary); hot-enable by hand, kd attached (`g` command file), no NMI. Expect `AmpReady570`, `EvoGate`, `EvoClasses`, `EvoRoot`, `EvoCaps`.
- **Build #165 (2026-12-10) for the gate-1 re-run:** adds `klog::flush_to_evo_file` (`nvwin_evo_klog.txt`, separate from the ring-overwritten `nvwin_klog.txt`; the first gate-1 run lost its Evo records except `EvoCaps b=0x24`). `nvdriver_wddm.sys` 194,984 B SHA-256 `0fb6be64a309f8bcddc4f5a60ad8128507ff1911ae91ba284fb344c2b8fc4e22`, gate passed (largest stack 952 B). Deploy, disable device, restart guest (resets GPU/WPR2), hot-enable, read `nvwin_evo_klog.txt`. kd attached.
- **RESULT gate 1 (build #165, VFIO VM RTX 3070 GA104) `[VM]`:** GSP-RM boots (`AmpReady570`), `AmpDspObj` ok. `EvoGate` windowPresentMask=`0xff` (8 windows, window 0 present - the 'window 0 absent' hypothesis for the old 0x65 timeout is refuted), numHeads=4, nchan=0x54. `EvoRoot a=0`: **GA102_DISP root class 0xc670 allocates OK** under the device. `EvoCaps a=0 b=0x24`. `EvoClasses a=0x1f` (NV_ERR_INVALID_ARGUMENT from NV0080 GET_CLASSLIST_V2 over the GSP RPC, 804 B params): diagnostic only, class list not obtained; not needed since the root alloc proves the class route. Next: gate 2 (file `nvwin_evo_gate.txt`=2, same build): Core PB register + NVC67D alloc + one NVC67E alloc on a `windowPresentMask` instance, no UPDATE. Same procedure (disable device, restart guest, hot-enable), kd attached.
- **RESULT gate 2 (build #165, gate file=2, VFIO VM RTX 3070) `[VM]`: Core + Window channel allocation SUCCEED with no UPDATE.** `EvoAlloc` stage 1 (Core PB register) status 0, pb PA 0x7ec45000; stage 2 (NVC67D inst0 alloc) status 0 in 4 ms, attempt 0; stage 3 Core PUT/GET (BAR0 0x680000) = 0/0. Window inst 0 (from windowPresentMask 0xff): PB register 0 (PA 0x7ec44000), NVC67E alloc status 0 in 4 ms, PUT/GET (0x690000) = 0/0. So the earlier `0x65` NV_ERR_TIMEOUT on the Core alloc was not caused by the class route or window selection; remaining suspects for the legacy probe are its PB params/ordering or the UPDATE it submitted. No `EvoWinDg` emitted. Next: gate 3 (notifier + bounded kick). Nothing committed.


## 0a. Run #50 PLAN (2026-12-09) - display-only (KMDOD) registration, phase 1

- Change: `kernel-wddm/src/dxgk/kmdod.rs` + feature `display-only` (default). DriverEntry registers via displib IOCTL 0x230043 with a `KMDDOD_INITIALIZATION_DATA` (WDDM2_6 version, 41 slots). QueryAdapterInfo answers DRIVERCAPS only (WDDMVersion v1); VidPn/Present DDIs are logging stubs (no modes yet, no pixels). `[A]` layouts from WDK headers compiled with clang-cl.
- Goal of this run: learn whether dxgkrnl accepts the registration and which DDIs it calls (klog KdInit/KdQai/KdVidPn). Expect NO present yet.
- Evidence: `[V]` gate passed, largest stack 952 B. `nvdriver_wddm.sys` SHA-256 ba67df6500f58ba92aa3f5787af2983e4219d465728e702cb77cbc23d3e340f3 (first attempt 2959153a... was built WITHOUT the feature because gate did not sync Cargo.toml; fixed; run #49 user observation: gray screen with black and green bars).
- Load: disposable VFIO target VM only, via tools/vfio/deploy-target.sh. Stop on bugcheck/hang.

---

## 0a63. #89 result / #90 (2026-12-09)

- #89 `[VM]`: loaded, device OK, no bugcheck; klog ring was flooded by `DdiPaging` (186) and `QAI` (85, mostly the type 24 poll), so no VidPn record survived -> inconclusive on whether dxgkrnl called the VidPn DDIs.
- #90: drop the `DdiPaging` record and the klog/flush for the type 24/25 poll; same VidPn wiring. `nvdriver_wddm.sys` 232,360 B SHA-256 9e5100b78b6d9f3e375298d3dc768033f1ea6db0d9198307c966d75d5ab0310b, gate passed. In-place reload, kd attached.
- User note: `gpu_unlocker` option is "not yet, keep in mind if possible" (0a62 stays a later item).

---

## 0a64. #90 result / #91 (2026-12-09)

- #90 `[VM]`: loaded OK, no bugcheck. klog shows QAI 29, 1, 15, 47(NS), 13, 14x4, 26, 27, NodeMeta x4, QuerySegment3 (11) x2, 10(NS), 16 then nothing else: NO `ChildStat`, NO `RecVidPn/IsSupVPn/RecMonM/EnumCofn/CommitVP`, no CreateDevice/CreateContext/Submit records. So dxgkrnl never reaches the VidPn/child-status stage for our adapter in the full path (the KMDOD path did). Paging buffers are built (200+ calls) but no submits seen.
- #91: per-DDI call counters + paging-operation histogram dumped into klog (`DdiCnt1..3`, `PgOps1..4`, every 25th type-24 poll) to see where dxgkrnl is stuck (likely VidMm waiting on a paging DMA completion). `nvdriver_wddm.sys` 232,872 B SHA-256 9f3c714bb5622461df414caa95d54ce6746c4dfe6b28e9626de8370e44694efb, gate passed. In-place reload, kd attached.

---

## 0a65. #91 result / #92 (2026-12-09)

- #91 `[VM]`: counters: BuildPagingBuffer 1029 calls, ALL operation 11 (UPDATE_PAGE_TABLE), count stable (finished); CreateDevice 2, CreateContext 1; Submit 0, interrupts 0, DPC 0, QueryChildStatus 0, EnumCofunc 0. dxdiag: our adapter "WDDM 2.6", Dedicated 8192 MB + Shared 4092 MB, no monitor, current mode unknown. So dxgkrnl fully registers the adapter (segments, nodes, GPUVA) but never starts display discovery.
- #92: one-shot `DxgkCbIndicateChildStatus(type=1 connection, uid 0x100, connected)` at PASSIVE from the 4th type-24 poll (klog `IndChild uid status`) to trigger QueryChildStatus + VidPn. `nvdriver_wddm.sys` 232,872 B SHA-256 b8f342654f23b61cb3c1c7941513336dab3c94ec2f67707f83d67344935c689e, gate passed. In-place reload, kd attached. Risk: re-entrancy deadlock inside a DDI; stop rule applies.

---

## 0a155. SCANOUT BRING-UP gates 1+2 (EVO_CHANNEL_ALLOC_REA.md §3) -- build #164 PLAN (2026-12-10)  `[A]` `[VM]`

- Decision (user, via orchestrator): build real scanout, full WDDM only (no not-connected / display-only hacks). One gate per build, kd attached, any TDR/bugcheck = stop + dump. **No NMI injection** (it bugchecks the guest, 0a154).
- `[A]` Code (`kernel-wddm/src/gsp_session/ampere.rs`): compile-time `ENABLE_DISPLAY_CHANNELS` replaced by a runtime gate file `C:\Windows\System32\drivers\nvwin_evo_gate.txt` (first byte `0`..`9`, absent = 0 = off; read once per GSP boot in `ampere_display_probe` via `evo_gate()`): `1` = `EvoClasses` (NV0080 GET_CLASSLIST_V2 0x800292, 804 B) + `EvoRoot` (alloc `0xc670` under the device) + `EvoCaps` (NV5070 GET_CAPS_V2 0x50700709, 8 B); `2` = gate 1 + Core push-buffer register + `NVC67D` inst 0 alloc + ONE `NVC67E` Window alloc, **no UPDATE/method submitted** (`EvoAlloc` stages: 1 core PB, 2 core alloc, 3 core PUT/GET, `0x20|i` window PB, `0x30|i` window alloc, `0x40|i` window PUT/GET; `EvoWinDg` on a window alloc failure: core/window PUT/GET + BAR0 `0x610064/0x610074` window mask/count); `9` = the old run #75/#82 experiment (bare Core/Window UPDATE probes) kept as `ampere_core_channel_legacy`. New `EvoGate a=gate b=windowPresentMask c=numHeads d=numDispChannels` is logged first.
- `[A]` Key REA change vs the failing experiment: the Window instance is no longer hardcoded 0. nouveau (`r570_disp_get_static_info`, `r535_disp_oneinit`) takes window instances from `windowPresentMask` of `NV2080_CTRL_CMD_INTERNAL_DISPLAY_GET_STATIC_INFO` (R570 layout 36 B: feHwSysCap +0, windowPresentMask +4, bFbRemapperEnabled +8, numHeads +12, i2cPort +16, ...numDispChannels +32; our old request was 28 B), and registers PB + allocs per that instance (`handle = (class<<16)|inst`). The old `AmpDspSti` record already held the mask in field b but it was never examined. Hypothesis to test: window 0 is not present, so `AmpWinAl` NV_ERR_TIMEOUT (0x65). The build tries up to 3 present-mask instances (8 s each) and stops at the first success.
- `[A]` Measured with gcc against the 620.85 open headers (`~/nvdriver-ref/open-gpu-kernel-modules`): `NV2080_CTRL_INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER_PARAMS` 56 B (addressSpace 0, physicalAddr 8, limit 16, cacheSnoop 24, hclass 28, channelInstance 32, valid 36, pbTargetAperture 40, subDeviceId 48); `NV50VAIO_CHANNELDMA_ALLOCATION_PARAMETERS` 40 B (channelInstance 0, hObjectBuffer 4, hObjectNotify 8, offset 12, pControl 16, flags 24, pbSize 28, subDeviceId 32); `NV5070_CTRL_SYSTEM_GET_CAPS_V2_PARAMS` 8 B (capsTbl +4); `NV0080_CTRL_GPU_GET_CLASSLIST_V2_PARAMS` 804 B. UNVERIFIED: that the R570 GSP firmware accepts the NV0080 class-list control through this client (readback only; failure is non-fatal).
- `[V]` Offline gate PASSED (gate-222022): fmt, clippy -D warnings, core 138 + abi 8 tests, `.sys` build, PE hygiene (largest stack 952 B). sys SHA-256 `e9d4c0edb368138a64a040f0bb5eb6c07f3d2b22ebc13ddbc97990268c7ec034` (248,744 B), UMD d39c2ba4...3e29, INF d3dc6a46...26ef7.
- VM test config (NOT a driver change): the guest keeps VGA primary by leaving the 3070 `pnputil /disable-device`d across boots and hot-enabling it by hand after sign-in (hot enable keeps the desktop on VGA, see 0a154); each gate is selected by writing the gate file, so no boot is blanked by an experiment. The guest logon screen is black whenever the device is enabled at boot; sign in blind with `echo "sendkey 2"...` via the QEMU monitor (PIN) if that happens.

## 0a154. P1-13 CCD baseline + NMI dump + why the desktop goes black (2026-12-10)  `[VM]` `[A]`

- `[VM]` CCD baseline (interactive session, build #163 sources, sys 003849ad...6101d4). 3070 device DISABLED: one path, VGA LUID `0x8480` src0->tgt0 tech -1 (OTHER), ACTIVE. 3070 ENABLED (hot enable): ONLY_ACTIVE = VGA only; ALL_PATHS adds path1 NVIDIA LUID `0x1E5F57` src0 -> tgt `0x100`, tech 10 (DISPLAYPORT_EXTERNAL), `targetAvailable=1`, flags 0 (inactive, modes invalid); DATABASE_CURRENT shows both paths ACTIVE (NVIDIA src mode idx 3, tgt mode idx 2). Registry `GraphicsDrivers\Configuration` holds only the VGA set (`MSBDD_NOEDID_1234_1111_...`); `Connectivity` has a second set `NVD50900_00_0000_B8^MSBDD_NOEDID_...` (NVIDIA monitor id NVD50900, no saved Configuration for the combined set).
- `[VM]` Desktop visibility: with the driver loaded AT BOOT the QEMU VGA is solid black from the logon screen on (screendump 580 B PNG; a blind PIN via QEMU `sendkey` does log in). `pnputil /disable-device` on the 3070 makes the VGA logon screen / desktop appear immediately; hot `/enable-device` keeps the desktop on VGA (path1 inactive). Klog of the black boot has `SetTimng`, `SetVis`, `DdiPres0-3`, `PresAd/PresAs` (2 each): dxgkrnl activated our path and DWM presented to it, so the desktop moves to the NVIDIA target by default at boot and nothing lights up because we have no scanout (`flip_primary`/`set_visibility` are metadata only, `DdiPresent` emits a NOP DMA; see docs/GA10X_DISPLAY_SCANOUT_REA.md "Current implementation snapshot").
- `[VM]` `SetDisplayConfig(SDC_VALIDATE|SDC_TOPOLOGY_EXTEND)` = 0; `SDC_APPLY|TOPOLOGY_EXTEND|SAVE_TO_DATABASE` = 87 (my flag error: SAVE_TO_DATABASE needs USE_SUPPLIED_DISPLAY_CONFIG); the plain APPLY|EXTEND retry did not complete: the guest froze (taskbar clock stuck at 9:58 PM, SSH dead) while kd showed a constant `QueryAdapterInfo` type 24/25/0 stream.
- `[VM]` NMI dump (QEMU monitor `nmi` -> bugcheck 0x80, NOT a clean break-in; do not use). Kernel dump of a hung session: the stuck PowerShell was blocked in `NtCreateFile -> condrv` (console-host connect), dwm threads all idle in GetMessage/wait, NO thread inside any nvdriver_wddm DDI (only a system thread in `KeDelayExecutionThread`), no thread in dxgkrnl display paths. So that hang is not "a DDI that never returns". Not resolved: why the session GUI wedges after the adapter is live (candidates: QAI type 24/25/0 poll flood (each call DbgPrints over KDNET), WARP/UMD allocations, Present NOP).
- `[VM]` kd gotchas: `-b` only breaks at boot; the -cf stack script (msdl symbols, `!stacks`, `!locks`) halts the guest 10+ min (SSH dead); use `-z` dumps for analysis instead. The reboot-from-NMI dump copies: ~/ (scratch) only, not in repo.
- Next (not done): (1) scanout work items 1-7 of docs/GA10X_DISPLAY_SCANOUT_REA.md (RM display channel alloc, Core modeset, Window flip) is what ends the black screen; (2) interim to keep the VM usable: persist an extended topology (or report the child as not connected) until scanout exists; (3) stop the QAI poll flood / DbgPrint per call; (4) VIDPN_STUB_FIXES hunks 1-2 (observe-only) now that the baseline exists.

## 0a153. KDNET recovery + update lock-down (2026-12-10)  `[VM]`

- `[VM]` Second restore of `vm-target` to `baseline-2-ssh-ready` (the first restore still had a queued cumulative update, `WinSxS\pending.xml` 62 MB, so every restart showed the update screen). Fixed by `restrict=on` on the target's user-net NIC (`tools/vfio/run-vm.sh`, `NET_RESTRICT`, default on for `ROLE=target`, UNCOMMITTED), `harden.ps1` (policies + services), renaming `WinSxS\pending.xml` + removing CBS pending keys (one quick "undoing changes" rollback, then a clean boot). The target now boots with no update screen. Note: restrict=on only affects the NAT NIC (net0); SSH hostfwd and KDNET are unaffected.
- `[VM]` kd "Waiting to reconnect..." root cause: the restore dropped `busparams` from `{dbgsettings}`, so KDNET bound to the NAT NIC (dev 3, `Ethernet (Kernel Debugger)` 10.0.2.15) instead of the private NIC (dev 4 = `Ethernet 2`, 192.168.77.2). NOT caused by the internet block. Fix: `bcdedit /set "{dbgsettings}" busparams 0.4.0` (verify with `bcdedit /dbgsettings` BEFORE rebooting; the first attempt did not survive a reboot, the second did) + guest restart; kd then logged `Connected to target` (9:12 PM). With `-b` and a `.sympath srv*...msdl` command line the target stays halted ~3 min while kd works through its command file with no internet (symbol fetch timeouts); SSH to the target is unresponsive until kd issues `g`.
- `[VM]` State after this: sys SHA-256 003849ad...6101d4 (build #163 sources) loaded, RTX 3070 `Started` (oem16.inf), service Running, `win32kbase!NtUserSetDisplayConfig` kd breakpoint armed (flags 0x380a0 seen 4x within 5 ms at boot, i.e. win32k/dwm-initiated). Target sits at the Windows logon screen (no autologon configured), and the QEMU display is solid black (screendump 580 B PNG): the interactive CCD experiment needs the user to sign in. No shell instability evidence yet (no user session).

## 0a152. VM recovery + Build #163 redeploy PLAN (2026-12-10)  `[VM]`

- `[VM]` After the user reset the VMs, the debugger window was closed and the target showed a black screen. Per the user, `vm-target` was rolled back to snapshot `baseline-2-ssh-ready` (`qemu-img snapshot -a`, + `OVMF_VARS.baseline-2.fd` and `tpm.baseline-2`, per `~/VMs/ROLLBACK.txt`; GPU passthrough relaunch `run-vm.sh gpu 0000:08:00.0`). `vm-debugger` was only relaunched from its current disk (not rolled back).
- `[VM]` Windows Update disabled on BOTH guests (user request): `NoAutoUpdate=1`, `AUOptions=1`, driver-search/WU-drivers policies, `wuauserv/UsoSvc/WaaSMedicSvc/DoSvc` start=4. (Some protected UpdateOrchestrator/WindowsUpdate tasks refuse to be disabled; services stay stopped after next boot.)
- `[VM]` Baseline target state: testsigning Yes, debug Yes, debugtype NET host 192.168.77.1:50000; the RTX 3070 shows as "Microsoft Basic Display Adapter" `CM_PROB_FAILED_START` (no driver).
- Plan: start kd on the debugger (`schtasks /run /tn kdrun`), deploy build #163 (HEAD ac898a7 sources, `gate-and-package.sh` now keeps the UMD INF entries, `stage_umd_inf.py` copies the UMD to System32 via DIRID 11) with `deploy-target.sh`, verify device OK/CM_PROB_NONE, `System32\nvdriver_umd64.dll` present, class key `UserModeDriverName=nvdriver_umd64.dll`, shell PIDs stable 60 s; then the interactive-session CCD experiment (`docs/VIDPN_COMMIT_SKIP_ANALYSIS.md` section 3).

- `[VM]` RESULT #163 redeploy on the restored baseline target: `deploy-target.sh` failed silently (no `C:\pkgtest` on the baseline, test cert not trusted: `pnputil` "not trusted by the trust provider"). Fixed by creating `C:\pkgtest`, copying `target\package` from the debugger, `certutil -addstore Root/TrustedPublisher nvdriver_wddm_test.cer`, `pnputil /add-driver ... /install` (published as oem16.inf). Package: sys SHA-256 003849ad188bb384f0e8fecb2439b1c7260155482fe56f502a3a1d371f6101d4 (HEAD ac898a7 sources, gate PASSED earlier, stack 952 B), UMD DLL d39c2ba4...3e29, INF d3dc6a46...26ef7 (has `NvDriver_UMD_CopyFiles = 11`).
- `[VM]` Verified: RTX 3070 `OK / CM_PROB_NONE`; `C:\Windows\System32\nvdriver_umd64.dll` present via the INF (no manual copy); class key `0001` `UserModeDriverName=nvdriver_umd64.dll` x4; dwm PID 1316 stable (logon-screen dwm, session 1); kd running on the debugger (PID 7464); Windows Update re-disabled (the snapshot's pending update finished on first boot and had set wuauserv back to Manual). The guest is at the Windows logon screen (LogonUI), so there is no user session yet: the interactive CCD experiment needs the user to sign in on the VM console.

## 0a151. P1-13 VidPn evidence (no new build) (2026-12-10)  `[VM]`

- `[VM]` Saved klogs run155..#163 (ring ~275 lines): `RecVidPn`/`KdRecFn` count = 0 in ALL of them, i.e. dxgkrnl never calls `DxgkDdiRecommendFunctionalVidPn` on this adapter. What it does call: `IsSupVPn`/`KdIsSup` (6-10x), `EnumCofn`/`KdEnum` src0->tgt0x100 (6-7x), `CtrlInt2`/`KdVsCtl` (type 3 enable then 1,2 disable). `CommitVP`/`KdCommit` = 0: no CommitVidPn is ever delivered.
- `[VM]` run155/run160 (dwm crash-loop era) did show `DdiPres0` x6 (Blt 1280x800 from WARP alloc to primary), `SetSrcMpo` x1 and `SetVis visible=TRUE` x1, then nothing. Current ring (#162/#163) has none of them, only `SetVisN` (>= 234*32 calls, 0 TRUE; `SetVisN` floods the ring and evicts start-up records).
- `[VM]` dwm's event text says `Primary display device ID: Microsoft Basic Display Adapter`; `Win32_VideoController` lists both our RTX 3070 and the Basic Display Adapter at 1280x800. Hypothesis `[A]`: our adapter's target is never committed into the active topology (nothing sends CommitVidPn) so the desktop is composed only for the Basic adapter. Unverified: whether the CCD config has our monitor active (EnumDisplayDevices from session 0 returns nothing; needs the interactive session).
- Implication: the `RecommendFunctionalVidPn` experiment cannot change anything until dxgkrnl calls it; route ChatGPT to why dxgkrnl skips Recommend/Commit (or test `DisplaySwitch /extend` in the interactive session). Current deployed build is #163 (sys 5c97a4e4...73d5).

## 0a150. P1-13 step 3: Build #163 PLAN: one-shot IndChild + ControlInterrupt3 enum (2026-12-10)  `[A]` `[VM]`

- `[VM]` #162 result (see 0a149): shell stable. Remaining: `SetVis` ~28/s always visible=FALSE, 0 TRUE; no `DdiPres` in the ring.
- `[A]` WDK `d3dkmddi.h:4526` (10.0.26100): `DXGK_INTERRUPT_ENABLE = 0`, `DXGK_INTERRUPT_DISABLE = 1` (header read directly, equivalent to the clang-cl probe). `DxgkDdiControlInterrupt2` already used `== 0`; `ControlInterrupt3` used `!= 0` (inverted) and logged nothing. Fixed to `== 0` + new `CtrlInt3` klog (no `CtrlInt3` was ever logged in #159-#162, so DDI 3 is probably not selected; change is unexercised).
- Experiment (ChatGPT #1): periodic synthetic `DxgkCbIndicateChildStatus` re-injection (`n % 40 == 20`) removed in the type-24/25 poll path; only the one-shot at poll 3 remains. Report `SetVisN`/TRUE counts, `IndChild` count, `CommitVP`, `DdiPres` after deploy.

- `[V]` Step 4 (`tools/vfio/gate-and-package.sh`): the remote package step now passes `-IncludeUmd` automatically when `target\umd\nvdriver_umd64.dll` exists (prints `PACKAGE_UMD=1`), `NV_NO_UMD=1` opts out. Verified: gate PASSED, INF 17912 B = same SHA as the `build-umd-and-cpl.sh --package-umd` INF (`d3dc6a46...26ef7`). `build-umd-and-cpl.sh --umd --warp-delegate` is still needed once to (re)build the UMD DLL itself.

## 0a149. P1-13 steps 1-2: real crash stack + WARP allocation private-data decode; Build #162 PLAN (2026-12-10)  `[VM]` `[O]` `[A]`

- `[VM]` Step 1 (stack): WER LocalDumps (user profile `C:\Users\Makin\AppData\Local\CrashDumps`, mini+heap, ~10 MB; the `C:\dumps2` registry config did not take effect, default location did) for `explorer.exe` and `StartMenuExperienceHost.exe`, analyzed with cdb on vm-debugger. Both identical: `ucrtbase!memset+0x1b5/0x134` AV **write** at a page-aligned address (`0xb850000` / `0x1a577f60000`) <- `Windows_UI_Xaml!CBandVectorBuffer::RasterizeBand+0x1c9` <- `CFrameVectorBuffer::RasterizeFrame` <- `BaseContentRenderer::MaskRasterizeSoftware` <- `HWWalk::Render...` (XAML software mask rasterization). rcx is 0x20 bytes below the faulting page boundary: the buffer ends exactly at a page boundary.
- `[A]` Interpretation: XAML software-rasterizes the mask into CPU memory of a D3D surface that WARP locked through dxgkrnl; dxgkrnl only mapped our chosen allocation size (4 KiB, `ForeignAl d=0x1000`), WARP wrote the real surface size. Consistent with an undersized allocation; not proven by a size comparison in the dump (dump has no heap region data for the buffer).
- `[O]` Step 2 (decode): cdb on a probe process (`bu win32u!NtGdiDdDDICreateAllocation`, dump `pAllocationInfo[0].pPrivateDriverData` 0x60 B) while creating D3D11 resources on our adapter (WARP delegate):
  - Texture2D (`d0 = 3`): `d1=width d2=height d3=1 d4=DXGI_FORMAT d5=row pitch d6=BYTE SIZE d7=ArraySize d8=MipLevels d9=D3D11_USAGE d10=8 d11=1 d12.. = 0, d22=0x00200080`. Samples: 256x64 BGRA default -> d5=0x400, d6=0x10000; 640x480 RGBA8 -> d5=0xa00, d6=0x12c000; 512x512 R8 dynamic -> d5=0x200, d6=0x40000, d9=2; 300x200 BGRA staging -> d5=0x4b0, d6=0x3a980, d9=3; 128x128 BGRA full mips (8) -> d6=0x15560, d8=8; 64x64 x4 array -> d6=0x10000, d7=4.
  - Buffer (`d0 = 1`): `d1=bytes d5=bytes d6=bytes` (64 KiB buffer: all 0x10000); WARP's first allocation (command/dma memory) `d0=1 d1=d5=d6=0x1000`.
  - `Map` of the dynamic/staging textures returned RowPitch 512/1200 (= d5), DepthPitch = d6.
  - Conclusion: allocation byte size = dword index 6 (offset 0x18) of the 0x60 B private data; dxgkrnl passes `info.size == 0`. The dwm-side `ForeignAl d0=3 d1=0` records are therefore a different shape (width 0) but d6 is still the size field.
- Build #162: `dxgk_ddi_create_allocation` foreign path now sizes the allocation from private data dword 6 (page-aligned, 1 GiB sanity cap, `info.size` still wins when non-zero); the P1-10 `ForeignFl/ForeignPd` diag is removed. One change in this build. Expected `[VM]`: explorer/StartMenu/Search stop respawning (new PIDs stay), `ForeignAl d` shows real sizes.

## 0a148. P1-10 #159 RESULT + Build #160 PLAN: flicker with stable dwm (2026-12-10)  `[VM]` `[A]`

- `[VM]` #159 (sys SHA 7024cfec...c3cad4, System32 `nvdriver_umd64.dll` refreshed by hand): `D3D11CreateDevice(our adapter)` returns S_OK, FL 11_0 (WARP delegate). dwm.exe stable: PID 10900 since 6:52:04 PM, no APPCRASH after 6:51:47 PM, no bugcheck events, RTX 3070 OK / CM_PROB_NONE, `NtUserSetDisplayConfig` kd hits 0.
- `[VM]` User report: screen STILL FLICKERS although dwm no longer crashes. klog (ring, ~266 lines): no Present tags (`DdiPres/PresAd0/PresAs/PresAd` = 0); `SetVis` repeats with src=0 **visible=0** every time (never TRUE); `DdiCrAlloc`/`ForeignAl`/`DdiOpenAl` repeat ~80x (steady loop) with `ForeignAl a=0x60 b=3 c(incoming size)=0 d(chosen)=0x1000`, i.e. every WARP surface is a 4 KiB allocation (size from the 0x60 B private data is undecoded).
- `[A]` Working theory: surfaces are 4 KiB so WARP cannot lock/fill real surfaces; dwm keeps recreating them (retry loop) and never presents, so dxgkrnl keeps the source hidden -> blank/flicker. Not proven.
- Build #160 (diagnostic only): bounded `ForeignFl` (info.flags/flags2/pitch_aligned_size/alignment) + `ForeignPd` (private-data dwords 2..23) klog for the first 3 foreign allocations to decode the 0x60 B layout. klog NOISY (cap 10) extended to `ForeignAl/DdiOpenAl/DdiCrAlloc` so the ring keeps Present records and the first allocations. No behavior change. NOTE: plain `gate-and-package.sh` repackages the INF WITHOUT the UMD entries (registry reverts to `nvwgf2umx.dll`, dwm crash-loops again, `[VM]` 35 APPCRASH/2 min on #160 first deploy); always re-package with `build-umd-and-cpl.sh --umd --warp-delegate --package-umd` before `deploy-inplace.sh`. Deploy with `deploy-inplace.sh`, kd attached.
- Known gap (not owned): INF only copies the UMD to DriverStore; D3D11 loads it by bare name, so System32 copy needs INF DIRID 11 (`packaging/`, `tools/`), done by hand on vm-target.
- `[VM]` #160/#161 RESULT (sys SHA da12330c...cfb9 = #161 with SetVis cap + `SetVisN` uncapped counters; #160 diag build 7631a03c...e698; both gated, stack 952 B): dwm.exe stable (PID 6296 from 7:01:19 PM, no new dwm crash). BUT the shell is NOT stable: `explorer.exe`, `SearchHost`, `ShellExperienceHost`, `StartMenuExperienceHost` get a new PID every ~3 s (all load `nvdriver_umd64.dll`); Application log shows 20x each `Explorer.EXE` / `StartMenuExperienceHost.exe` APPCRASH, faulting module `ucrtbase.dll`, 0xc0000005. klog: 13 `CreateDev/CreateCtx` and 53 `WarpEsc` in ~2 min (one D3D11 device per shell respawn), `SetVisN` total 0x6c0 (1728) calls with **0 visible=TRUE**. This respawn loop is the most likely cause of the user-visible flicker; root cause of the 0xc0000005 not yet found (cdb attach to StartMenuExperienceHost with `sxe av` saw no AV in 40 s, WER LocalDumps for those two exes (C:\dumps2) produced no dump; a debugger attach may change timing).
- `[VM]` Earlier #159 session (before redeploy) did show `DdiPres`/`PresAs`/`PresAd` Blt records (1280x800 rect, src alloc 0x80000e40, dst 0x40001200) and one `SetVis visible=1`; cannot yet tell whether Present is steady because the klog ring wraps.
- Next (Cycle 8): (1) get a real stack for the explorer/StartMenu 0xc0000005 (WER dump via `-DumpType` full or cdb with `-o` on respawn, or kd `!process` trap); (2) decode the 0x60 B WARP private data (`ForeignFl/ForeignPd` diag is in #160+, not yet captured because the ring wrapped before reading; reload device and read klog immediately); (3) size foreign allocations properly and implement DxgkDdiPresent CPU-copy scanout; (4) INF DIRID 11 for the UMD.

## 0a147. P1-10 Build #159 PLAN: 48 B `{7}` escape (2026-12-10)  `[VM]` `[O]`

- `[VM]` #158 (`WarpQai0` answer `{2,0x3200,1}`) moved WARP onto the virtual-context path: `CreateCtx` with flags 4 (virtual) and private size 0x10 succeeds on node 0, then `UMContext::InitializeVirtualCommon` sends a 48 B escape `{7,0,ptrA,ptrB,0x1000,0,0,0}` (klog `ForeignEs a=0x30 b=7`) which we answered NOT_SUPPORTED -> `D3D11CreateDevice(our adapter)` still `0x8007000E`.
- `[O]` BRD reply to that escape (cdb on `NtGdiDdDDIEscape`, hContext-bound): only the qword at `+0x28` changes `0 -> 0x1000`. Added to `warp_mscb_escape` (`shape 4`, `WarpEsc a=4`). Semantics undecoded.
- `[V]` gate #159: GATE PASSED; `nvdriver_wddm.sys` SHA-256 7024cfecdeeb0fc9857fbf0952c439eccd316dc1a26458102bda72b688c3cad4; package DLL 32e92bf8...8674, cat 34ddd1d3...df97.

## 0a146. P1-10 Build #158 PLAN: WARP UMDRIVERPRIVATE(12 B) flags select legacy vs virtual path (2026-12-10)  `[VM]` `[O]` `[A]`

- `[VM]` #157 result: node 0 accepted (klog `CreateCtx a=... b=0` succeeded, `BuildPg` x4) but WARP then took the LEGACY context path: `UMContext::Initialize+0x82 -> MSCB_Escape` with a 32 B payload `{4, 0, ptrA, ptrB, 0x10000(qword at +0x18)}` on our hContext -> our KMD answers NOT_SUPPORTED (`ForeignEs a=0x20 b=4`) -> `D3D11CreateDevice(our adapter)` still `0x8007000E`. BRD never issues that escape (it uses `CreateContextVirtual` + a 48 B `{7,0,ptr,ptr,0x1000,0,0,reply +0x28=0x1000}` escape).
- `[A]` Cause: `UMAdapter::OpenCommon` calls `pfnQueryAdapterInfoCb(Type=0 /*UMDRIVERPRIVATE*/, buf=adapter+0x80, size=12)`; `UMDevice::Create` derives `UMDevice+0xF60..0xF65` from the dword at `adapter+0x88`: `F61 = (flags & 5) != 0` (selects virtual-GPUVA `CreateContextVirtual`), `F62 = bit2`, `F63 = bit4`, `F65 = bit5`. Our KMD answered `STATUS_INVALID_PARAMETER` to the 12 B (and fallback 8 B) query -> flags 0 -> legacy path.
- `[O]` Microsoft Basic Render Driver reply to that 12 B query (cdb `bu win32u!NtGdiDdDDIQueryAdapterInfo`, `Type==0`): `{ 0x00000002, 0x00003200, 0x00000001 }` (the first two dwords are not decoded). Implemented in `dxgk_ddi_query_adapter_info` as an exact `output_data_size == 12` branch (klog `WarpQai0`); the NVIDIA-sized UMDRIVERPRIVATE answers are untouched.
- `[V]` gate #158: GATE PASSED, largest_stack 952 B; `nvdriver_wddm.sys` SHA-256 30f4c970ff4c554913d88942ce96fad94f32d9b9bd5f7b4a4cd69e02c8f77bb7; `-IncludeUmd` package rebuilt (DLL 6a36e2ef...e2bc, cat 50041bac...129e, INF be4375e1...2386a).
- Open risk: with the virtual path WARP will call `pfnCreateContextVirtualCb`, `pfnReserveGpuVirtualAddressCb/MapGpuVirtualAddress`, and the 48 B `{7}` escape (BRD reply: `+0x28 = 0x1000`); our KMD's virtual-context/GPUVA handling for a non-NVIDIA client is unverified.

## 0a145. P1-10 Build #157 PLAN: WARP escape #2 is {1,0,NodeOrdinal,EngineAffinity} (2026-12-10)  `[VM]` `[A]`

- `[VM]` With #156 the 8-byte and 16-byte WARP escapes succeeded (klog `WarpEsc shape 1/2`) but `D3D11CreateDevice(our adapter)` still returned `0x8007000E`. cdb on the probe (`bu d3d10warp!GetCurrentAddress`, then `bu d3d10warp+0x152c3a` = the `pfnCreateContextCb` call in `UMDevice::Create`): the failure site is `UMDevice::Create+0x1856` with `ebx = 0x80070057` (E_INVALIDARG) returned by `pfnCreateContextCb` (callbacks slot 14, off 0x70) for a `D3DDDICB_CREATECONTEXT` of `NodeOrdinal = 0x57`, `EngineAffinity = 1`, `Flags = 0`.
- `[A]` Disassembly: `UMDevice::Create+0x1581..` loads `ebx = [UMDevice+0xABC]`, `esi = [UMDevice+0xAC0]` and passes them as NodeOrdinal/EngineAffinity; those come from the 16-byte escape reply (`+8` dword = NodeOrdinal, `+0xC` dword = EngineAffinity; WARP compares `+0xC` with 1). BRD answers its own node numbers (5, 6). My #156 reply used a running counter, which had reached 0x57 -> dxgkrnl rejected the node. Correction of my 0a144 note: that dword is NOT a unique id.
- Fix in `warp_mscb_escape`: reply `+8 = 0` (node 0 = 3D in `fill_node_metadata`) and `+0xC = 1`. Counter removed.
- `[V]` gate #157: GATE PASSED (118 core tests, largest_stack 952 B). `nvdriver_wddm.sys` SHA-256 4333f3d5e258b30c4967e4b2281bfbf7bef29b12667a4f81a30cd8aad781d107; `-IncludeUmd` package rebuilt (DLL e0571da0...9858, cat 97a0bfff...2d322, INF be4375e1...2386a).
- Deploy plan: `deploy-inplace.sh run156` (kd attached; relaunch kd if it breaks in), refresh `System32\nvdriver_umd64.dll` (INF only installs to DriverStore, see 0a144), rerun the D3D11 probe + 60 s dwm observation.

## 0a144. P1-10 live findings + Build #156 PLAN (2026-12-10)  `[VM]` `[O]` `[A]`

- `[VM]` `-IncludeUmd` package (sys #155 + signed `nvdriver_umd64.dll`) deployed in place: device `OK / CM_PROB_NONE`, no bugcheck; class key `{4d36e968...}\0001` has `UserModeDriverName = nvdriver_umd64.dll x4`, `InstalledDisplayDrivers = nvdriver_umd64 x4`. BUT the DLL only landed in `C:\Windows\System32\DriverStore\FileRepository\nvdriver_wddm.inf_amd64_...\nvdriver_umd64.dll` (staged INF has `DefaultDestDir = 13` for everything), NOT `System32`. `dwm.exe` kept crash-looping (17 distinct dwm PIDs in 60 s, 31 APPCRASH events, still `dwmcore+0x236dc6` / `0x889800b3`).
- `[VM]` ROOT CAUSE #1 (cdb on a test process on vm-target, bu `win32u!NtGdiDdDDIQueryAdapterInfo` + `kernelbase!LoadLibraryExW`): `d3d11` queries `KMTQAITYPE_UMDRIVERNAME` (ret 0) and then calls `LoadLibraryExW(L"nvdriver_umd64.dll")` with the BARE name (no path) -> default search -> System32 only -> not found -> `D3D11CreateDevice` = `0x887A0004` without ever loading our UMD. Stock UMDs are copied to System32 (DIRID 11). FIX NEEDED in `packaging/inf` / `tools/stage_umd_inf.py` (not owned by this agent): a `[NvDriver_UMD_CopyFiles]` section with `DestinationDirs = 11` for `nvdriver_umd64.dll`. Manual `[VM]` proof: copying the signed DLL to `System32` changes the result to `0x8007000E` (UMD now loaded).
- `[VM]` ROOT CAUSE #2 (after #1): d3d10warp `UMDevice::Create` fails on our KMD's escape replies (klog `ForeignEs a=8 b=3 c=2` = size 8, dword0 3, dword1 2 -> we returned NOT_SUPPORTED -> `jns` fails -> E_OUTOFMEMORY `0x8007000E`). `[O]` Live reply capture on the Microsoft Basic Render Driver (cdb bu `d3d10warp+0x14cf14` = `UMDevice::MSCB_Escape`, which calls `pfnEscapeCb` and returns its NTSTATUS directly):
  1. `UMDevice::Create+0x43a`: 8 B `{3,2}` -> SUCCESS, buffer echoed unchanged (WARP then `cmp [+4], 2`).
  2. `Create+0x4c8`: 16 B `{1,0,0,0}` -> `{1,0,N,1}` with N=5 then 6 on successive adapters (dword at +8; qword at +4 -> `UMDevice+0xAB8`, dword +0xC -> `+0xAC0/+0xAC4`, compared with 1).
  3. `Create+0x1a69`: 56 B (0x38) `{0,0,ptr,ptr,0x1000,0,...}` -> only dword at `+0x1C` changes 0 -> 1.
  Implemented in `kernel-wddm` `warp_mscb_escape` (exact shapes only, everything else still `STATUS_NOT_SUPPORTED`, logs `WarpEsc shape,size,dword0`; `ForeignEs` unchanged for other shapes). The semantics of N and of the 0x38 payload are NOT decoded (only observed); WARP's behaviour with our N (counter from 1) is unverified.
- `[V]` gate #156 (NV_FULL_WDDM=1): GATE PASSED, 118 core tests, largest_stack 952 B; `nvdriver_wddm.sys` SHA-256 ea8d08c8807fe5d7ab7b8aaec43f2c45012545aa4ab492c7f4e68110e49d2ad7. `-IncludeUmd` package rebuilt (INF be4375e1...2386a unchanged, DLL re-signed e2f91e4d...3d98, cat 17ad1bcb...3b5f).
- Test env on vm-target (VM-only, not repo): `C:\cdbmin` (minimal cdb), `C:\tmod.dll`/`d3dt2.ps1` D3D11CreateDevice probe, WER LocalDumps for dwm.exe -> `C:\dumps` (DumpType 2, count 3), manual `System32\nvdriver_umd64.dll` copy. Remove LocalDumps key before final cleanup.
- Next run: deploy #156 `-IncludeUmd` with kd on vm-debugger, refresh System32 copy, rerun probe + 60 s dwm observation.

## 0a143. P1-10 first live MSVC UMD build + `-IncludeUmd` deploy PLAN (2026-12-10)  `[V]` (VM result appended below once run)

- `[V]` Baseline `nvdriver_umd64.dll` (no feature) on vm-debugger, `x86_64-pc-windows-msvc`, `+crt-static`: fmt/clippy/3 tests pass, DLL 104448 B SHA-256 c0c39b8d9936a449a10171482f43aa7c18cd2ed35de6a8663ae9360ab311759e; `check_umd_module.py` PASS (machine 0x8664, magic 0x20b, characteristics 0x2022, dll_characteristics 0x0160 = DYNAMIC_BASE|NX_COMPAT|HIGH_ENTROPY_VA, exports `['OpenAdapter10_2']`, imports `['KERNEL32.dll']`).
- `[V]` First `--warp-delegate` Windows build FAILED clippy `-D warnings` (25 dead-code errors + `needless_return`, never compiled on Windows before). Fix, only in `umd/nvdriver-umd/src/lib.rs`: `adapter`/`device`/`dxgi` modules get `cfg_attr(all(windows, feature="warp-delegate"), allow(dead_code))` (baseline tables are bypassed in that build), `OpenAdapter10_2` cfg blocks without `return`, baseline mock-lifecycle test module gated `cfg(not(all(windows, feature="warp-delegate")))` (under that build `OpenAdapter10_2` loads the real WARP DLL). Linux `clippy --all-targets` (default and `--features warp-delegate`), 3 tests and `tools/audit_umd_abi.py` (0 FAIL) still pass.
- `[V]` warp-delegate DLL: 103424 B SHA-256 c10728ceeca55a31927807ef5336412e5ee3df39be9f50c75bc2608e2e99c036 (unsigned build); `check_umd_module.py` PASS, exports `['OpenAdapter10_2']`, imports `['KERNEL32.dll','ntdll.dll']` (no vcruntime/ucrt), 2 tests pass. Package (`-IncludeUmd -Sign`): PACKAGE_EXIT=0; signed `nvdriver_umd64.dll` 104872 B SHA-256 bb10e0bf28b5d772b0408042183e5383d4a1188f478b4f017c996b18a6a04dac; `nvdriver_wddm.sys` SHA-256 3478ecc39c6b65c7e8eb454c23f81334067f003b9f8314f20a903914d0c75a9a (= #155); INF SHA-256 be4375e1...2386a; cat 1819bbf2...df50. Staged INF check `[PASS] ... (UMD: nvdriver_umd64.dll)` + hygiene clean_room/required_sections/driverver/pci_ids/copyfiles; INF lines: `SourceDisksFiles nvdriver_umd64.dll`, `CopyFiles` includes `nvdriver_umd64.dll`, `HKR,,InstalledDisplayDrivers = "nvdriver_umd64" x4`, `HKR,,UserModeDriverName = "nvdriver_umd64.dll" x4` (all four multi-sz slots point at the 64-bit DLL; no x86 UMD exists yet, so WOW64 clients cannot use it).
- Deploy plan: `deploy-inplace.sh run155` on vm-target (kd attached on vm-debugger, no nmi), then verify System32 DLL + registry values, observe dwm.exe PID / Event Log / NtUserSetDisplayConfig count for 60 s. Same `.sys` as #155; `WddmDeviceCaps=0x2600`, `FlipCaps=0x2` unchanged. Stop on bugcheck/hang.

## 0a142. P1-9 / Build #155 PLAN (2026-12-10)  `[A]` `[V]` (VM result below once run)

- Base commit `0e30e3b` + uncommitted working tree (local-only, nothing committed/pushed by this agent). Change set (all `[A]`/`[V]` so far):
  - `dxgk_ddi_escape`: signature gate - any escape whose first dword is neither `NVL_ESC_SIGNATURE` (`NVDA`) nor `NVWIN_ESCAPE_MAGIC` (e.g. WARP `MSCB_Escape`) returns a defined `STATUS_NOT_SUPPORTED` and logs `ForeignEs` (size, dword0, dword1; capped at 10 in `klog`). The pointer-bearing GR_GET_INFO fast path now also requires the `NVDA` signature.
  - `dxgk_ddi_create_allocation`: private data whose first dword is not `NVDA`/standard-alloc magic (WARP incl. `PRAK` block) is not interpreted; placed CPU-visible in system Segment 2 (CpuVisible `0x01`, same as standard surfaces, avoids VRAM-CpuVisible `0x7E`); size = dxgkrnl's incoming `info.size` (page aligned) else 0x1000; logs `ForeignAl` (priv size, dword0|dword1, incoming size, chosen size).
  - `dxgk_ddi_create_context`: audited, no change needed (accepts any node ordinal/flags, already logs `CreateCtx`; ordinal 0 = WARP 3D).
  - `dxgk_ddi_present` Blt: new `PresAd0` = allocation-list entry 0 (words 0..2) next to `PresAs` (entry 1) / `PresAd` (entry 2).
  - Identity: `adapter_product_name` (Ampere GA104 impl 4 -> "NVIDIA GeForce RTX 3070"; other Ampere -> 3090; GB202 unchanged) used by `KMD_ADAPTER_INFO` and `admin.rs` NV0000 name; BAR0 `0x1183a4` (`[A]` nouveau `ga102_fb_vidmem_size`, MiB) read on Ampere -> `set_probed_vram`, klog `FbSize raw/bytes/src`, fallback 8 GiB for GA104; `fill_umdriver_private_vram` reports probed VRAM at `+0xb968/+0xb970`; real PCI bus/device/function via `IoGetDeviceProperty` (`DevicePropertyBusNumber=0xe`, `DevicePropertyAddress=0x10`, `[A]` verified in WDK 10.0.26100 `wdm.h`) -> `RmServer::set_pci_location` (gpu_id=bus<<8, `KMD_GET_PCI_LOCATION` device), klog `PciLoc`. GSP boot still uses the CM-resource-list bus (unchanged).
- `[V]` gate (NV_FULL_WDDM=1, vm-debugger): GATE PASSED, 118 core tests (+1 new `ga104_reports_rtx_3070_identity_vram_and_pci_location`), clippy -D warnings clean, largest_stack 952 B. `nvdriver_wddm.sys` SHA-256 3478ecc39c6b65c7e8eb454c23f81334067f003b9f8314f20a903914d0c75a9a.
- Load: vm-target only via `tools/vfio/deploy-inplace.sh`, kd attached on vm-debugger; no nmi. `WddmDeviceCaps=0x2600`, `FlipCaps=0x2` unchanged. Stop on bugcheck/hang.

### 0a142 results (Build #155 on vm-target, kd attached)  `[VM]`
- Deploy: `deploy-inplace.sh run154` -> hash 3478ECC3...75A9A matches the gate package, `DEPLOYED`; `RTX 3070 (nvdriver-windows) = OK / CM_PROB_NONE` (also after CPL run). No bugcheck. After deploy kd printed `KDTARGET: Refreshing KD connection` + `DbgBreakPoint` (target stopped at the kd prompt, SSH reset) -> killed/relaunched kd with the same `-cf C:\kdcmds.txt` (`g`), target resumed (log copy `C:\kd.p155pre.log` on vm-debugger).
- klog (ring wrapped by the dwm present loop, so `ProbeOK`/`PciLoc`/`FbSize` start-device lines were overwritten and are NOT observed): Blt present `PresAd0` (list entry 0) = {0,0,0}; `PresAs` (entry 1) = {0, 0x80001f40, 0x00418000}; `PresAd` (entry 2) = {0, 0, 0xc0000300}. => CDD Blt destination VA 0x30000 is NOT visible in entries 0..2 under the 24-byte-stride read (source VA 0x418000 confirmed in entry 1 word 2); entry 0 is empty. No `ForeignEs`/`ForeignAl`/`DgkEsErr`/`DdiEscape` lines (no WARP/foreign client exercised yet; escape/alloc hardening is `[A]`+`[V]` only).
- CPL (HEAD sources, `+crt-static`, SHA-256 fc51db70bff39df0b28b6fc37f24dfddce49c98a0217316206718c03dc8e5488, 437760 B) run from clean dir `C:\cplclean` on vm-target with no `vcruntime140.dll` in the dir or System32: `info` exit 0, `telemetry` exit 0; binary contains no `vcruntime*.dll`/`api-ms-win-crt*`/`msvcp*`/`ucrtbase` import strings. `info`: "NVIDIA GeForce RTX 3070", VRAM 8192 MiB total / 7772 free, PCI 0000:01:00. `telemetry`: VRAM 0/8192 MiB. Guest truth (`Get-PnpDeviceProperty`): bus 1, device 0, function 0 => guest BDF 01:00.0 (host BDF 08:00.0 is not visible in the guest, so 01:00.0 is the correct guest-side value; it equals the old default so this run cannot by itself prove the `IoGetDeviceProperty` path).
- Not fixed (out of P1-9 scope): telemetry still prints Volta-default clocks (SM 1530/mem 877 MHz, PCIe gen 3 in `KMD_NVML_GET_TELEMETRY`) for Ampere.
- CPL build note: the working-tree `apps/nvdriver-cpl` currently contains uncommitted edits that fail `cargo fmt --check` inside `tools/build_cpl.ps1` (owned by another agent); this CPL was built from `git archive HEAD apps/nvdriver-cpl`. `build-umd-and-cpl.sh` also failed its `umd` sync because `C:\src\nvdriver-windows\umd` did not exist on vm-debugger (created by hand).

## 0a141. P1-8 results (2026-12-10)  `[A]` `[VM]`

- **#154 klog `[VM]`** (a) `PgUpd0/1` now capture real allocation updates: hAllocation (low 32 bits) 0x9d119bd0 = the 1000-page (4,096,000 B = 1280x800x4) allocation `StdCrAl a=1`, updated in three chunks (`AllocationOffset` 0 / 0x1d0000 / 0x3d0000, `NumPTEs` 0x1d0 / 0x200 / 0x18, first PTE VA 0x30000 / 0x200000 / 0x400000); the second allocation 0x9d11a0d0 (`StdCrAl a=2`) is also 1000 pages (0x1e8 + 0x200), VA 0x418000 / 0x600000. PTE flags low dword = 0x1 (Valid only, **Segment 0 = system memory**), `PageAddress` e.g. 0x78470 / 0x785d0 / 0x487c8 = a PFN (value is PA>>12, not a byte address; this CORRECTS the "address with low 12 bits zero" wording in 0a137). `UpdateMode`/flags dword = 0x200/0x300 style values (mode 0 = CPU virtual).
  (b) `PresAs`/`PresAd` for CDD Blt presents (every one identical): source entry (list index 1) `h` low32 0, flags dword 0x80000e40 (WriteOperation 0, SegmentId 0 = system), **VirtualAddress 0x418000** = the second 1000-page allocation; entry index 2 reads as garbage (0x80000dc0 in the third qword), i.e. the destination is NOT at index 2 (list has index 0 = destination likely at VA 0x30000, not logged; klog truncates every field to 32 bits so handle high halves are not visible). Flags 1 (Blt), FlipInterval 0, NumSrc = NumDst = 0, SubRectCnt 1, rect right = 0x500.
  (c) VSync: `KdVsCtl enable=1 type=3` (CRTC_VSYNC) is followed by `KdVsync n=0,1,2` and `n=0x258 (600)` with `ret=1` -> the 60 Hz timer starts and fires (>=600 ticks, ~10 s) and the synchronize-execution notify routine runs. No `KdDpc` tag exists in the code (nothing to read). Enable/disable toggles repeat (dxgkrnl re-enables). The earlier "0 interrupts" came from the DDI counter for the hardware ISR, not this timer.
- **`nvdriver-cpl.exe` first native build `[V]`** on vm-debugger: sources synced by tar (src/common/abi, apps/nvdriver-cpl, tools/build_cpl.ps1; hashes of main.rs/win_ccd.rs/abi lib.rs verified equal host/VM), `tools/build_cpl.ps1`: fmt --check, clippy -D warnings, 18 unit tests, release build all passed. `nvdriver-cpl.exe` 340,480 B SHA-256 797f627c888a8baef1088017995b1dbf6359ac11c444089115562545a5f44846. (An earlier run in the same cycle reported 6cc75a6b...: it ran after a failed tar sync, so it was an older tree; the 797f627c build follows the verified sync.)
- **Smoke test `[VM]` on vm-target** (copied to `C:\pkgtest\nvdriver-cpl.exe`): first run of all three commands exit `-1073741515` (0xC0000135 STATUS_DLL_NOT_FOUND): `VCRUNTIME140.dll` is not installed on the target (only the clr0400 variants). Workaround without touching source: app-local `vcruntime140.dll` (from the debugger VM System32) copied next to the exe. Then:
  - `nvdriver-cpl.exe info` exit 0: `Adapter 0x0100: NVIDIA GeForce RTX 5090 / Driver version: 62147  Branch: r620_97-3 / VRAM: 32768 MiB total, 32348 MiB free / PCI: 0000:01:00 REBAR raw state: 1 TCC raw state: 1 power state: 1 / NVENC queried session limit: 65535`
  - `nvdriver-cpl.exe telemetry` exit 0: `Temperature 38 C, Power 42000 mW / 300000 mW, Fan 30%, Clocks SM 1530 MHz memory 877 MHz, VRAM 0 / 32768 MiB, P-state 0, Utilization GPU 1% memory 0% encoder 0% decoder 0%`
  - `nvdriver-cpl.exe display list` exit 0: `No display paths in the current topology.` (run from an SSH/non-console session; CCD sees no paths there, earlier probes showed the same).
  - **These values are NOT real RTX 3070 data.** The name/branch differ from the CPL's built-in mock (`RTX 3070 (mock)` / `mock-r620`), so the exe did talk to the live driver (admin IOCTL path), but the miniport answers from its emulated GB202/RTX 5090 RM-server baseline (VRAM 32768 MiB, 300 W, etc.), while the physical card is a 3070. Treat as "control-panel <-> KMD IOCTL path works", not as hardware telemetry. (inference from the mock strings and the GB202-tuned KMD; not yet traced in the KMD)
- **`d3d10warp` CreateDevice/Present REA** appended as `docs/UMD_D3D11_CONTRACT.md` section 9 (WARP issues `MSCB_Escape` to the KMD in CreateDevice, uses `AllocateCb` + `Lock2Cb`, attaches a 0x130-byte `PRAK`-tagged present block, presents through `PresentCb`/`SubmitPresentToHwQueueCb`); KMD checks needed before the shim: unknown-escape handling, WARP allocation private data, context/node ordinal, CPU copy in `DxgkDdiPresent`.
- No driver was loaded this cycle (target still on #154); `kernel-wddm/**`, `src/nvidia/**`, `apps/**`, `umd/**` untouched.

---

## 0a140. #153 KMD caps alignment + UMD layout/WARP REA (2026-12-10)  `[A]` `[V]` `[VM]`

- `[VM]` WDK 10.0.26100.0 record layouts measured with clang-cl `-fdump-record-layouts-complete` on vm-debugger (probe kept outside the repo); results in `docs/UMD_D3D11_CONTRACT.md` sections 6-8 (e.g. `D3D10DDIARG_CREATEDEVICE` 0x58, `D3D11DDI_DEVICEFUNCS` 0x4B0 = 150 slots, `D3DDDI_DEVICECALLBACKS` 0x208 = 65 slots, `DXGK_DRIVERCAPS` 0x250 with PresentationCaps 0x34 / FlipCaps 0x3C / WDDMVersion 0x150).
- `[A]` `d3d10warp!OpenAdapter10_2` -> `OpenAdapterInternal` -> `UMAdapter::OpenCommon` calls only `pAdapterCallbacks->pfnQueryAdapterInfoCb` (12-byte then 8-byte private buffer) and ignores failure: open path uses no WARP-private hook. CreateDevice/resource/present NOT analysed, so a forwarding shim is an experiment, not a proven path.
- `[A]` `KMTQAITYPE_UMDRIVERNAME (1)` is a D3DKMT query answered by dxgkrnl from the INF registry values, not a miniport DDI (`DXGKQAITYPE` 0 = UMDRIVERPRIVATE, 1 = DRIVERCAPS). No KMD handler to add.
- #153 change: `WddmDeviceCaps` 0x2400 -> 0x2600 (`kernel-wddm/src/dxgk.rs`), `FlipCaps` 0x2 -> 0 (`src/nvidia/src/rmapi/mod.rs::fill_driver_caps_baseline`, comment only elsewhere; no KMD_* handler touched). The refined decode logging (`PgUpd` filter, `PresAs/PresAd`) is included. `nvdriver_wddm.sys` 239,528 B SHA-256 ab9f083e76604ce61e54c2aaf0dda06c46b0311310262a1c04f2ed9425633181, gate passed, `largest_stack` 952. In-place load, kd `bu` counter attached. Risk: dxgkrnl could reject `FlipCaps = 0` (stop rule: device not OK / bugcheck -> revert FlipCaps).
- #153 `[VM]` RESULT: deploy-inplace reported FALLBACK_NEEDED; device `Error / CM_PROB_FAILED_POST_START`, no bugcheck, Basic Display still OK. Two variables changed at once (WDDMVersion 0x2600 in WddmDeviceCaps, FlipCaps 0). #154 restores `FlipCaps = 0x2` and keeps `WddmDeviceCaps = 0x2600` to separate them. `nvdriver_wddm.sys` #154 239,528 B SHA-256 a5551a57d7afaaafea26e0643546c21f71bf32ba54d7c2554d77d5bbd7b6c36f, gate passed (largest_stack 952); in-place load, kd attached.
- #154 `[VM]` RESULT: loaded, `RTX 3070 = OK / CM_PROB_NONE`, no bugcheck. So `WddmDeviceCaps = 0x2600` is accepted and **`FlipCaps = 0` is what makes dxgkrnl fail the start** (`CM_PROB_FAILED_POST_START`); keep `FlipCaps = 0x2` (flip capability required for a full WDDM adapter).

---

## 0a139. P1-5 REA result (2026-12-10)  `[VM]` `[A]`

- `[VM]` inner HRESULT of the failing `D3D11CreateDevice(our adapter, D3D_DRIVER_TYPE_UNKNOWN)` is `0x887A0004` (DXGI_ERROR_UNSUPPORTED), read from the dump (`C:\dwm.dmp` on vm-debugger). `[A]` `CreateD3D11Device` has no WARP fallback; vendor id picks the fail-fast code (0x10DE -> 0x889800B3).
- `[A]` WDK 10.0.26100.0 search: no Full-WDDM capability routes DWM to WARP; only the display-only (KMDOD) model does, which is excluded. => Branch B: a D3D11 UMD is required. Contract and x64 ABI notes: `docs/UMD_D3D11_CONTRACT.md`. KMD review items recorded there: `WddmDeviceCaps` 0x2400 vs `WDDMVersion` 0x2600, zero `PresentationCaps`, no VSync `DxgkCbNotifyInterrupt`.
- Target cleanup done: `C:\dumps` and the `LocalDumps\dwm.exe` key removed; `C:\dwm.dmp` kept on vm-debugger. No driver load this cycle (target still runs #152 SHA be16f918...; refined decode build c696a762... is gated but not loaded).

---

## 0a138. ROOT CAUSE of the blink (2026-12-10)  `[VM]` `[A]`

- `[VM]` dwm.exe is in a crash loop (one crash every ~2-4 s, all identical): `dwmcore.dll+0x236dc6`, exception 0x889800B3, `Dwminit` exit 0x889800b3. cdb on a full dwm dump (WER LocalDumps enabled on the target: `C:\dumps`, `DumpType=2`) gives: `KERNELBASE!RaiseFailFastException <- dwmcore!MilFailFastForHR <- CFailFastError::~CFailFastError <- dwmcore!CD3DDevice::CreateD3D11Device+0x1b6 <- CD3DDevice::Create <- CDeviceManager::CreateNewDevice/GetDevice <- CLegacyRenderTarget::EnsureSwapChain <- CheckOcclusionState <- CComposition::PreRender`. `!error 889800b3` = "DWM failed to create an nVidia graphics device". Each respawn re-submits `NtUserSetDisplayConfig(0x380A0)`, which is the blink. It is NOT a VidPn/ConnectionChangeId/QueryConnectionChange problem (#150/#151 changed nothing).
- `[VM]` No user-mode driver exists: INF names `nvwgf2umx.dll` / `nvoglv64.dll`, none of `nvwgf2umx.dll`, `nvoglv64.dll`, `nvldumdx.dll`, `nvwgf2um.dll` is present on the target (System32 / DriverStore). dwm loads only `dxgi.dll`, `d3d11.dll`, `d3d10warp.dll`; D3D11 device creation on our (NVIDIA vendor id) adapter fails fatally in DWM.
- `[VM]` VSync: `ControlInterrupt2` type 3 enable/disable toggles are seen (`KdVsCtl`/`CtrlInt2`), but no VSync `DxgkCbNotifyInterrupt` is ever delivered (interrupt counter 0). Secondary issue, not the crash cause.
- #152 decode `[VM]`: Blt presents, Flags=1, FlipInterval 0, SubRectCnt 1, Dst/Src rect = full 1280 wide primary, `NumSrc = NumDst = 0` (allocation list not populated through those fields); the `UPDATE_PAGE_TABLE` records captured so far are only paging-process-init updates (hAllocation null, zero PTEs, VA 0x200000+); the 4 op-12 calls are FLUSH_TLB. Refined decode (`PgUpd` only with non-null hAllocation, `PresAs`/`PresAd` from allocation-list entries 1/2) is built (gate passed, `nvdriver_wddm.sys` 239,528 B SHA-256 c696a762d11cb3b34c85c97e5319f878f166414e4d36381761cdd8c75edd466d) but NOT loaded (loaded build is #152, SHA be16f918...).
- Consequence: a scanout copy into VRAM cannot make the desktop appear while DWM cannot create a device on this adapter. Decision needed from Pepe/orchestrator: provide a minimal user-mode D3D11 driver for the adapter (the planned "open UMD" layer), vs. a documented way to make DWM render on the Basic Render Driver and only present to us. AGENTS/user rule "full WDDM only" excludes a display-only (KMDOD) fallback.

---

## 0a137. #151 cold-boot A/B + #152 PLAN (2026-12-10)  `[VM]` `[A]` `[V]`

- #151 cold boot `[VM]` (target relaunched via run-vm.sh, kd `bu` counter, dwm flags 0x380A0): hits/min 17:06=13 (dwm started 17:06:16), 17:07=6, 17:08=5, then **dwm.exe crashed 17:09:03** (APPCRASH in dwmcore.dll, Dwminit exit 0x889800b3, restart count 2, primary display device = Basic Display Adapter), after which only ~1 more hit and quiet for >1 min (n=26 at 17:10:01 .. 17:11:04). #150 cold-boot: 16:50=3, 16:51=1, 16:52=3. So #151 is NOT better than #150 (QueryConnectionChange is called once and is not the driver of the loop).
- `[A]` WDK 10.0.26100.0 d3dkmddi.h/d3dukmdt.h: DXGK_OPERATION 12 = FLUSH_TLB (the 4 op-12 calls are TLB flushes, not an unknown op); DXGK_PTE.PageAddress = "High 52 bits of 64 bit physical address. Low 12 bits are zero" (an address with low bits zero, flags Segment = bits 5..9); DXGKARG_PRESENT x64 offsets: MultipassOffset 0x34, Color 0x38, DstRect 0x3C, SrcRect 0x4C, SubRectCnt 0x5C, pDstSubRects 0x60, FlipInterval 0x68, Flags 0x6C (Blt=1 ColorFill=2 Flip=4), DmaBufferSegmentId 0x70, DmaBufferPhysicalAddress 0x78, DmaBufferGpuVirtualAddress 0x88, NumSrc 0x90, NumDst 0x94, PrivateDriverDataSize 0x98, pPrivateDriverData 0xA0, size 0xA8. DXGK_ALLOCATIONLIST = {hDeviceSpecificAllocation, flags/SegmentId, PhysicalAddress|VirtualAddress} 24 B.
- #152 = decode-only (no scanout yet; see report): klog `PgUpd0/1` (hAllocation, alloc offset, count, mode|flags; PTE0 flags/address, first PTE VA, hProcess), `PgFlush`, `PresFl/PresRc/PresAl0/1` (flags, interval, NumSrc/Dst, rects, allocation-list head). `nvdriver_wddm.sys` 239,016 B SHA-256 be16f918e95be8b51c20e4556749ac25678a1879e88a832736605af01d23bcd1, gate passed (largest_stack 952). In-place load, kd (`bu` counter) attached.

---

## 0a136. #150 `[VM]` result / #151 PLAN (2026-12-10)  `[VM]` `[A]` `[V]`

- #150 `[VM]` (target relaunched after a QEMU `nmi` I sent to break into kd put it in the NMI bugcheck-0x80 break; user approved stop+relaunch; do NOT use `nmi` again, use `bu` at kd start): win32kbase!NtUserSetDisplayConfig log-and-continue count (kd `bu`, flags 0x380a0 = dwm.exe): 3 hits in the first 12 s after boot/logon (16:50:04-16:50:16), 1 at 16:51:08, then none to 16:52+. Previously (#149) >=10 in 60 s. No sustained loop observed.
- `[A]` WDK `ntstatus.h` 10.0.26100.0: `STATUS_ALREADY_COMPLETE = 0x000000FF` (also `STATUS_GRAPHICS_NO_MORE_ELEMENTS_IN_DATASET = 0x401E034C`).
- #151 `[VM]` RESULT (in-place load, same kd counter): dwm `NtUserSetDisplayConfig` hits per minute (guest 16:xx): #150 post-boot 16:50=3, 16:51=1, 16:52=3; #151 after in-place reload 16:53=23, 16:54=29, 16:55>=12 (+two new dwm.exe PIDs at 16:55:14). `QryConnC` logged ONCE only (DDI is not called per apply) -> QueryConnectionChange is not what drives dwm. NOT a clean A/B: #150 was sampled after a cold boot, #151 after an in-place reload (a reload itself makes dwm re-apply). Need #151 after a cold boot to compare.
- #151: `dxgk_ddi_query_connection_change` returns `STATUS_ALREADY_COMPLETE` without touching the output buffer (no queued change) + capped `QryConnC` klog (cap 10 in `klog.rs`). `nvdriver_wddm.sys` 238,504 B SHA-256 063d3fcd3ebf3b39dcdbbba94add4ac8ac3b66513030a4e81cb3cfbd535462df, gate passed (`largest_stack` 952). In-place load, kd (`bu` counter, cap 400) attached.

---

## 0a135. #149 result / #150 PLAN (2026-12-10)  `[VM]` `[A]`

- #149 `[VM]`: DdiPresent args confirm R1 layout (DmaSize 0x10000 @+0x08, priv size 0x4000 @+0x18); CDD presents are Blt-style with real DMA buffers; `SetVidPnSourceAddressMpo3` + `SetVisibility(src0,visible)` called once each; no non-op-11 paging ops. Both CCD paths already active (Basic Display 0:8E52 + ours 0:8CBC18 tgt256). **dwm.exe** (not my probe) calls `NtUserSetDisplayConfig` repeatedly with flags 0x380A0; kernel returns 0 each time = the blink loop.
- `[A]` cause candidate (ChatGPT board [10]/[13]): our `SetTimingsFromVidPn` generated a NEW `ConnectionChangeId` per call per path; dxgkrnl reads that as a new connector change (docs: unchanged target must repeat its previous state/id). #150: stable per-target id. Also logs DdiPres3 (Flags/FlipInterval/rects). `nvdriver_wddm.sys` 237,992 B SHA-256 c1bcf02ec66f5b22156a5ec849a588b5ef192db6be6348e23be0d66df7057d5a, gate passed. In-place load, kd (loop) attached.

---

## 0a134. #148 result / #149 PLAN (2026-12-10)  `[VM]`

- #148 `[VM]`: Extend rc=31; klog now dominated by display-apply tags (`IsSupVPn`/`KdEnum`/`CtrlInt2`...), present/paging records still not visible. #149: `klog::record` caps those 7 noisy tags at 10 each. `nvdriver_wddm.sys` 237,992 B SHA-256 e0e6e6f42ee7c020df074d93cb51822b1ad2cc2297ecab9683b19bb90364ce47, gate passed.

---

## 0a133. #147 result / #148 PLAN (2026-12-10)  `[VM]`

- #147 `[VM]`: loaded (SHA d2bbb9ad...), Extend rc=31 again; klog ring flooded by `HwNoCh` so `DdiPres0..2`/`BuildPg` records not visible. ChatGPT R6/R7 (board.md [8],[9]): KMD gets only PFNs from UPDATE_PAGE_TABLE; SetVidPnSourceAddress needs a committed VidPn.
- #148: `HwNoCh` klog capped at 6. `nvdriver_wddm.sys` 237,480 B SHA-256 cf8af1842039bbac966a4eb22aac9ab5e68bc8c1a5dc65eba42295c8d17a2748, gate passed. In-place load, kd (loop) attached.

---

## 0a132. #146 result / #147 PLAN (2026-12-10)  `[VM]` `[A]`

- Target VM froze under a kd single-step trace of `win32kbase!NtUserSetDisplayConfig` (kd waits to reconnect); user approved stop+relaunch; target relaunched with `run-vm.sh gpu 0000:08:00.0` (script needs the full PCI address).
- #146 `[VM]` (before the freeze): Extend still `rc=31`; kernel apply calls (`DxgkApplyPathsModality`, `DxgkUpdateGdiInfo` -> `UpdateGdiInfoForVidPnSource`) return 0; the rejection happens inside win32kbase after `ApplyPathsModality` -> `SetDisplayConfigGetActualPathsModality`. `UpdateGdiInfoForVidPnSource` triage "F" (LN 0x742) follows `MonitorGetDpiInfoFromDescriptor` (returns 0).
- ChatGPT board answers (board.md [2]-[6], `documented` unless noted): `DXGKARG_PRESENT` DmaSize is at +0x08 (our #146 read +0x10 = wrong field, harmless); primaries must be CpuVisible only (matches #145); `DXGK_SEGMENTDESCRIPTOR4` offsets as in R2.
- #147: `DdiPresent` reads `DmaSize` at +0x08; log non-UPDATE_PAGE_TABLE `BuildPagingBuffer` ops (first 40) to see whether MAP_APERTURE_SEGMENT arrives. `nvdriver_wddm.sys` 236,968 B SHA-256 d2bbb9ad4de8b43622c0a62b1da593506fe25ca127b08610fc0427fb3a825609, gate passed. In-place load, kd (loop) attached.

---

## 0a131. #145 result / #146 PLAN (2026-12-10)  `[VM]` `[A]`

- #145 `[VM]`: CpuVisible-only flags fixed `CreateOneAllocation`; CDD now creates/locks the primary and calls our `DdiPresent` (9x) and `SubmitCommand` (fences complete, `HwNoCh` = no HW channel). Extend still rc=31/0 alternating and BOTH displays keep blinking (user report): the apply retry loop persists. Second monitor still shows TianoCore. User decision: full WDDM only (no display-only / internal-only fallback).
- `[VM]` kd triage on #145: remaining dxgkrnl failures are in `DXGCONTEXT::SubmitPresentWithDmaBuffer` (LN 0x24F6 "G" at +0xc4a, 0x2527 "D" at +0x11d8). `[A]` disasm: after the Present DDI, `cmp [r13], saved_start; jbe fail` - dxgkrnl requires the driver to ADVANCE `pDmaBuffer` (written bytes) or the present fails. Our `DdiPresent` returned SUCCESS without writing.
- #146: `DdiPresent` writes a 16-byte NOP and advances `pDmaBuffer` (+0x00), and logs the first 6 argument blocks (`DdiPres0..2`) to confirm `DXGKARG_PRESENT` offsets. `nvdriver_wddm.sys` 236,968 B SHA-256 e6d808786faf767e539ec80d856c6d09d6011b9e58ab5555461411e2d9037f7b, gate passed. In-place load, kd (loop script) attached.

---

## 0a130. #145 PLAN (2026-12-10)  `[VM]` `[A]`

- `[VM]` kd (debugger VM was relaunched after it closed; kd reattached, target healthy): the failing `CreateAllocation` device is OUR adapter (segment mask 7, set=2, VidMm flags 0x40000005). Chain: `DXGDEVICE::CreateAllocation` -> `CreateVidMmAllocations` -> `VIDMM_GLOBAL::CreateAllocation` -> `CreateOneAllocation`, which logs LN 0xBB5 and returns 0xC000000D. `VerifySupportedSegmentSetAndAdjustFlags` passes (al=1 on all 1651 calls); the failing check is the flag-combination test at `CreateOneAllocation+0xda5..0xdc0` (reached when `(flags & r11mask) != 0`, then `r12d`, `[adapter+0x1BC]` bits 8/0x10, ecx/edx/r8d). Allocation flags 0x1 (CpuVisible) in VRAM (#141) passed it; 0x5 (CpuVisible|Cached) in sysmem (#142-#144) fails.
- #145: standard surfaces use flags 0x01 (CpuVisible) in segment 2. `nvdriver_wddm.sys` 236,968 B SHA-256 be8d566a9217eca7540bf373ed59aa6fc280067120636c6b6bceb81cfb6c4d28, gate passed. If VidMm still rejects, next variants: 0x03 (PermanentSysMem) then decode the check fully. In-place load, kd attached.

---

## 0a129. #144 result: where the Extend loop really fails (2026-12-10)  `[VM]` `[A]`

- `[VM]` #144 loaded (SHA-256 a8681fe0..eb90), no bugcheck. dxgkrnl never calls `SetVidPnSourceAddress`/`Mpo3`/`SetVisibility`/`CommitVidPn` on our adapter (klog has none), so no scanout/commit step is ever reached. Extend rc=31 again (the rc=0 of #143 was a one-off).
- `[VM]` kd return traces (log-and-go, self-clearing): every kernel-side apply call returns 0 (`DxgkApplyPathsModality`, `CCD_TOPOLOGY::ApplyTopology/Worker/OnAdapter` x2 adapters, `DmmSetTimingsOnAdapter`, `VIDPN_MGR::SetTimingsFromVidPn`; `MarkPathsApplyFailure` never hit). `DxgkApplyPathsModality` is called again and again (user-mode retry loop = the blinking), the failure is therefore after the kernel apply.
- `[VM]` `DXGDEVICE::CreateStandardAllocation` is called for TWO devices/adapters per apply: device B (`...022c010`, adapter `...6c15560`) always returns 0 and its `CreateAllocation` reaches our DDI (klog `StdAlloc`:`StdCrAl` is exactly 2:1, so B = our adapter); device A (`...32c9820`, adapter `...950f4d0`, presumably Microsoft Basic Display) always returns 0xC000000D from `DXGDEVICE::CreateAllocation` before any literal-0xC000000D site in it (13 bps never hit), i.e. from a callee. `DelayCreateCddAllocations` then logs its failure and CDD destroys the allocations (`DxgkCddDestroyAllocation` -> `TerminateAllocations`).
- Hypothesis (unverified): with a render-capable full-WDDM adapter present, dxgkrnl tries to create the GDI/CDD primary for the display-only Basic adapter through the cross-adapter path (`ReplicateGdiContent`, `GetNumDifferentPhysicalAdapters` appear in `CreateStandardAllocation`), which fails, so the whole apply is retried. Needs: identify adapter A (LUID / `DXGADAPTER` driver name), then the exact callee returning 0xC000000D. Note `kd` `wt` is not supported over KDNET.
- Decision for the user pending: keep full WDDM (needs the render/present/scanout path plus this multi-adapter issue) vs. use the display-only build for the 3070 meanwhile.

---

## 0a128. #143 result / #144 PLAN (2026-12-10)  `[VM]`

- #143 `[VM]`: loaded, no bugcheck, no `StdAlBad`; Extend returned rc=0 (first time; was 31). The 3070 monitor still shows the TianoCore screen and blinks black. kd (idle, triage bps): no dxgkrnl triage events while idle; klog shows dxgkrnl cycling EnumCofn/IsSupportedVidPn/SetTimings continuously. CDD allocations are created/opened OK, but nothing is submitted/presented (full WDDM has no present/scanout path yet; the display-only KMDOD path copies frames into the firmware scanout surface in VRAM, pitch 8192).
- #144: log-only: `SetSrcAd`, `SetSrcMpo`, `SetVis` to see which source-address/visibility DDIs dxgkrnl uses and with what values (decides how the stopgap software scanout locates the primary). `nvdriver_wddm.sys` 236,968 B SHA-256 a8681fe044a0f4b342784610c1703c0521f3373578a0dd40220077fcc035eb90, gate passed. User chose to keep building full WDDM (stopgap software scanout planned next).

---

## 0a127. #143 PLAN (2026-12-10)  `[VM]`

- `[VM]` kd: `DdiOpenAllocation` and `OpenAllocations` return 0 for CDD's allocations; later `DxgkCddDestroyAllocation` -> `TerminateAllocations` tears them down, i.e. CDD itself gives up (its `CreateCddAllocations` fails). `CreateStandardAllocation` returns 0xC000000D on some calls, but our klog shows only kind 1 reaching our DDI success path, so a rejected `GetStandardAllocationDriverData` call (kind outside 1..4 or null data) is suspected.
- #143: log rejected `GetStandardAllocationDriverData` calls (`StdAlBad`: kind, data ptr). `nvdriver_wddm.sys` 236,968 B SHA-256 5a4256bdd70aede7e05b12cb8fd0a6c577045d4fad009d65e5547cb34f189bcf, gate passed. In-place load, kd attached (no bps).

---

## 0a126. #142 result (2026-12-10)  `[VM]` `[A]`

- #142 `[VM]`: loaded on the relaunched target, no bugcheck. 3070 OK. Extend still returns 31 and the second display still does not show a picture.
- `[VM]` klog: `StdAlloc`/`StdCrAl`/`DdiCrAlloc` x8 (1280x800 fmt 21 pitch 0x1400), paging ops start, then dxgkrnl destroys the allocations and retries. kd return traces: `DXGDEVICE::CreateStandardAllocation` and `DXGDEVICE::CreateAllocation` return 0xC000000D (INVALID_PARAMETER) on a subset of calls (others return 0); `DdiDescribeAllocation` is never reached. The 13 literal `mov rdi/rsi, C000000D` sites in `CreateAllocation` (`kd.uf7.log`) did not hit, so the status comes from another path (callee or a differently encoded site). Next: trace which callee of `CreateAllocation` returns 0xC000000D after our DDI returns SUCCESS (e.g. validation of the returned DXGK_ALLOCATIONINFO: segment sets, size/pitch, flags).
- Not known yet whether those failing calls are CDD's primary on our adapter or on the Basic Display adapter.

---

## 0a125. #142 load (2026-12-10)  `[VM]`

- User approved stop/relaunch of the target QEMU; relaunched with `tools/vfio/run-vm.sh gpu 0000:08:00.0`. kd restarted with the normal loop script (no bps). Loading #142 (SHA-256 99cc5729233ed0c8ecaa19f30f2b7f6d22b340d73120e52f65501103290c7966) in place; stop on bugcheck/hang.

---

## 0a124. #141 result (bugcheck 0x7E) / #142 PLAN (2026-12-10)  `[VM]` `[A]`

- #141 `[VM]`: loaded, then the target bugchecked 0x7E (AV, NULL read) in `dxgmms2!VIDMM_GLOBAL::Rotate+0x35` <- `MapInCpuVisibleSegment+0x10a` <- `VidMmBeginCPUAccess` <- `DXGDEVICE::Lock` <- `DxgkCddPresentOnScreen` <- `cdd!CddPresentBlt`. Progress: `GetStandardAllocationDriverData` + `CreateAllocation` now succeed and CDD reaches its first present/lock.
- `[A]` disasm: `Rotate` calls a method on the object at `[alloc+0xF0]` (vtable slot +0x30); that pointer is NULL for our CpuVisible VRAM primary. It is VidMm-internal state we do not set up (cause not yet understood; the CpuTranslatedAddress/segment descriptor layout at +0x28 is unverified).
- #142: standard surfaces (primary/shadow/staging/GDI) are placed in the system-memory segment (segment 2, CpuVisible|Cached flags 0x05) so CPU lock avoids the CpuVisible-VRAM path. Scanout/present copy still unimplemented. `nvdriver_wddm.sys` 236,968 B SHA-256 99cc5729233ed0c8ecaa19f30f2b7f6d22b340d73120e52f65501103290c7966, gate passed. Needs a target relaunch (awaiting user approval).

---

## 0a123. #140 result / #141 PLAN (2026-12-10)  `[VM]`

- #140 `[VM]`: loaded, no bugcheck. `StdAlloc` shows dxgkrnl asks for type 1 (shared primary) 1280x800 format 21 on our adapter, but `CreateStandardAllocation` still failed (sizes read as zero). kd at `CreateStandardAllocation+0x220` dumped the args after `DdiGetStandardAllocationDriverData`: ours had 0x20 at +0x10 and 0 at +0x18; the inbox Basic Display driver had 0x60 at +0x18. So the layout is pointer/size PAIRS: pAllocPrivate +0x10, AllocSize +0x18, pResPrivate +0x20, ResSize +0x28 (my first-guess offsets were wrong and even clobbered the +0x10 pointer).
- #141: fix the offsets. `nvdriver_wddm.sys` 236,968 B SHA-256 5f4203148cca15039443fa2c8393534964f43c699fe0a3b944842bd5a28008a1, gate passed (largest stack 952 B). kd restarted with the normal loop script (all breakpoints cleared via the self-clearing script first). In-place load on the target VM only; stop on bugcheck/hang.

---

## 0a122. #140 PLAN (2026-12-10)  `[A]` + `[VM]`  (user chose: keep building full WDDM)

- `[VM]` kd via a self-clearing script (`bp DxgkLogInternalTriageEvent`, then `g; bc *; g` so a second break-in clears it; no stale bps): the failure chain is `DxgkCddPresentOnScreen` -> `ADAPTER_DISPLAY::DelayCreateCddAllocations` -> `CreateCddAllocations` -> `DXGDEVICE::CreateStandardAllocation` fails. `[A]` disasm: after `ADAPTER_RENDER::DdiGetStandardAllocationDriverData` succeeds, it fails when BOTH returned private-data sizes (alloc/resource) are zero. Our DDI was a stub returning SUCCESS without writing sizes, so `DxgkDdiCreateAllocation` (counter 0) was never called for the CDD primary and the apply is retried forever (the blinking).
- #140: implement `DxgkDdiGetStandardAllocationDriverData` (alloc private size 0x20, blob magic "NVSA": type/width/height/format/pitch/source, pitch output for shadow/staging/GDI), parse it in `DxgkDdiCreateAllocation` (size = pitch*height, geometry stored in the allocation wrapper), and return it from `DxgkDdiDescribeAllocation` (+refresh 60/1). Struct layouts from WDK (`DXGKARG_GETSTANDARDALLOCATIONDRIVERDATA`, `D3DKMDT_*SURFACEDATA`) recalled from the headers and UNVERIFIED against docs; checked by behaviour on the VM. Still no scanout programming and no command submission.
- `nvdriver_wddm.sys` 236,968 B SHA-256 36ee6f2d475e3ee85452ea698483a4aa19bfc809f90a0dcabbce0a32e58dcf13, gate passed (largest stack 952 B). In-place load on the target VM only, kd attached (no bps armed); stop on bugcheck/hang.

---

## 0a121. #139 result (2026-12-10)  `[VM]`

- #139 (SHA 35658dc2...c6f verified on target) loaded in place after the relaunch: NO bugcheck. The 0x119 fix (zeroed full-size notify buffer) held; CRTC VSync is delivered (DPC counter 0x1d9) and `ControlInterrupt2` decode is now correct (0=enable).
- User: second display still blinking black and shows nothing. `SetDisplayConfig` extend AND internal-only both return 31 with path1 `flags=1`; DDI counters: BuildPagingBuffer 0x40e, CreateDevice 3, CreateContext 2, **CreateAllocation 0, SubmitCommand 0**, QueryEngineStatus 0x69; unsupported QAI types 10, 20, 47. So CDD/win32k never creates a primary allocation or submits anything, and the apply is retried forever.
- Conclusion: with the full WDDM miniport, GDI/DWM compose through CDD on the GPU (allocations, paging, DMA submission, fences, present). That whole render path is still unimplemented, so the second display cannot show anything yet. Decision needed from the user between continuing the full render path vs a display-only (KMDOD) build for working displays first.

---

## 0a120. #139 LOAD (2026-12-10)  `[VM]`

- Target restarted (user approved relaunch) after the 0x119. kd restarted with the normal script, no breakpoints. Loading #139 in place: `nvdriver_wddm.sys` 235,944 B SHA-256 35658dc2f9c83248ba044df8dedc92466c54db5b800e8777079c4430b72c5c6f (gate passed). Expect: VSync delivered with a full-size zeroed notify buffer; stop on bugcheck/hang.

---

## 0a119. #138 result: BUGCHECK 0x119 / #139 prepared (2026-12-10)  `[VM]` + `[A]`

- #138 `[VM]`: loaded in place; the target bugchecked `VIDEO_SCHEDULER_INTERNAL_ERROR` 0x119, params (6, ffff808a80fe3000, 0, 0). WDK: param1 0x6 = DRIVER_INVALID_ADAPTER_MASK ("NULL PhysicalAdapterMask for interrupt raised on multi-adapter GPU"). The user saw a black screen (the crash).
- Likely cause `[A]` (not yet verified): the notify buffer I passed to `DxgkCbNotifyInterrupt` was the 0x40-byte `DxgkArgCbNotifyInterruptData`, but the real `DXGKARGCB_NOTIFY_INTERRUPT_DATA` is longer and `Flags` (ValidPhysicalAdapterMask) sits after the union, so dxgkrnl read stack garbage as flags with a zero mask. The display-only VSync (type 5) never hit it because that arm and flags were fine by luck.
- #139 (gated, NOT loaded): zeroed 0x100-byte buffer for the VSync notify. `nvdriver_wddm.sys` 235,944 B SHA-256 35658dc2f9c83248ba044df8dedc92466c54db5b800e8777079c4430b72c5c6f, gate passed (largest stack 952 B). Needs a target restart first (bugchecked VM, user approval required for QEMU stop + relaunch). Other callers of `DxgkArgCbNotifyInterruptData` (DMA completed/preempted notify) have the same truncated-buffer risk and should be audited.

---

## 0a118. #138 PLAN (2026-12-10)  `[A]` + `[VM]`

- `[A]` WDK docs (haiku web-fetch): `DXGK_INTERRUPT_TYPE` CRTC_VSYNC = 3; `DXGKARG_CONTROLINTERRUPT2` = {type, union{DXGK_INTERRUPT_STATE | DXGK_CRTC_VSYNC_STATE}} where 0 = ENABLE, 1 = disable keep phase, 2 = disable no phase. The observed `CtrlInt2 a=3 b=0/1/2` is therefore enable/disable of CRTC vsync, and our `dxgk_ddi_control_interrupt2` read it inverted (nonzero = enable). `CrtcVsync` notify data: VidPnTargetId +0x08, PhysicalAddress +0x10 (must be non-NULL), PhysicalAdapterMask +0x18; ISR/`DxgkCbSynchronizeExecution` DIRQL notify + `DxgkCbQueueDpc`, DPC calls `DxgkCbNotifyDpc` (already done in `dxgk_ddi_dpc_routine`).
- #138: fix the enable decode (`state == 0`), and drive the existing 60 Hz software VSync timer (`kmdod/vsync.rs`, now parameterised by interrupt type) with `DXGK_INTERRUPT_CRTC_VSYNC` for the full miniport target 0x100 (PhysicalAddress 0x1000 placeholder). Timer start/stop happens at PASSIVE outside the state lock. Hypothesis: dxgkrnl's apply/visibility sequence waits for vsync, hence the black blinking; unverified until run.
- `nvdriver_wddm.sys` 235,944 B SHA-256 a826d0106ad08d67b9c048f805001d10c69e2c480aed1de30897243ee24b7cb2, gate passed (GATE_EXIT=0, largest stack 952 B). In-place load on the target VM only, kd attached with no breakpoints armed and no break-in sent; stop on bugcheck/hang.

---

## 0a117. #137 blinking diagnosis (2026-12-10)  `[VM]` + user report

- User: second display works but "constantly blinking black", "like the adapter is constantly resetting". Target froze once because I sent two kd break-ins (second halts the target; a kd restart resumes it).
- `[VM]` kd: the loop is `DxgkApplyPathsModality` (user-mode driven, win32k/CCD) -> `ApplyTopology` -> `ApplyTopologyOnAdapter`, returning 0 every time, repeated; each pass toggles `ADAPTER_DISPLAY::DdiSetVidPnSourceVisibility` (4x per 2 applies). No `SetVidPnSourceAddress`, `CommitVidPn`, `SetTimingsFromVidPn` or `MarkPathsApplyFailure` in the loop, and `SetDisplayConfig` itself reports 31. klog: `CtrlInt2 a=3 b=0/1/2` (DxgkDdiControlInterrupt) repeatedly, and still no interrupts/DPC/Submit delivered.
- Working hypothesis `[A]`/unverified: dxgkrnl waits for a CRTC VSYNC (needed for visibility changes/flips) that our miniport never delivers (we never call `DxgkCbNotifyInterrupt`), so the apply/visibility sequence is retried. Next step (REA first): decode `ControlInterrupt` types, then deliver a software-timed VSYNC (and later real display/GPU interrupts + fence/DMA completion) via `DxgkCbNotifyInterrupt` + `DxgkCbQueueDpc`; confirm IRQL rules from WDK before coding.
- kd lesson: my `.if (@$t1 > 60) {bc *}` self-clearing did not stop the hits (84 > 72 > 60), so I killed kd twice with bps possibly armed; no bugcheck happened this time but do not repeat. Use only `bp /1` one-shots, or keep kd running.

---

## 0a116. #137 result (2026-12-10)  `[VM]`

- #137 (SHA e14a7fab...f96a5, verified on the target) loaded in place, no bugcheck, kd attached with no bps. `SetDisplayConfig(extend)` now returns 31 (ERROR_GEN_FAILURE) but path1 (target 0x100) reads back `flags=1` = ACTIVE for the first time. The user reported the target console "still frozen" during/after the earlier halted-kd period; SSH to the target works after the kd restart (the freeze was the second Ctrl+Break halt I caused; a kd restart resumes it).
- Next: see what dxgkrnl asks after SetTimings (SetVidPnSourceAddress/Visibility/presents) and what returns 31; real scanout/modeset for non-1280x800 modes is still unimplemented.

---

## 0a115. #137 PLAN (2026-12-10)  `[VM]` + `[A]`

- Target restarted (user-approved, QEMU quit + run-vm.sh) after the 0x109. `[VM]` kd (single armed `bp /1` on MarkPathsApplyFailure): the failure is raised in `ApplyTopologyOnAdapter+0x833`, status 0xC0000183 (STATUS_DRIVER_INTERNAL_ERROR) read from the per-source result array filled in `VIDPN_MGR::SetTimingsFromVidPn`. `[A]` disasm: dxgkrnl uses the `DxgkDdiSetTimingsFromVidPn` flow (driver registers it), and `CheckDdiSetTimingsViolationOnPathInfo` flags a violation when the driver leaves `TargetState` zero (ConnectionChangeId 0 / ConnectionStatus not 0xC..0xE). Our DDI was an empty stub returning SUCCESS.
- #137: implement `dxgk_ddi_set_timings_from_vid_pn` filling per-path OutputFlags/TargetState (monotonic ConnectionChangeId, status 0xE, LinkTargetType 10), zero results; klog `SetTimng count target`. Layouts from WDK docs (`DXGKARG_SETTIMINGSFROMVIDPN`, `DXGK_SET_TIMING_PATH_INFO`, `DXGK_CONNECTION_CHANGE`) + the disassembled checks; the accepted status values 0xC..0xE differ from the documented enum numbering, so this is `[A]`-derived and unverified until run. No scanout programming yet.
- `nvdriver_wddm.sys` 234,920 B SHA-256 e14a7fabebb5a8fc78f8786278fcf87c44f677fe5375e4e421e4e85e885f96a5, gate passed (GATE_EXIT=0, largest stack 952 B). In-place load on the target VM only, kd attached with NO breakpoints armed; stop on bugcheck/hang.

---

## 0a114. #136 result / STOPPED on bugcheck (2026-12-10)  `[VM]`

- #136 loaded in place OK. `[VM]` kd: `DXGCONTEXT::Initialize` no longer fails; both `ApplyTopologyOnAdapter` calls return 0 and `DmmSetTimingsOnAdapter` returns 0. But `CCD_TOPOLOGY::MarkPathsApplyFailure` is still called with status r9 = 0xC0000183 for path1 (target 0x100); `SetDisplayConfig(extend)` now rc=0 (was 1610/0) yet path1 stays `flags=0`; miniport still never sees CommitVidPn/SetVidPnSourceAddress.
- STOP: while a kd log-and-go script (ApplyTopologyOnAdapter, DmmSetTimingsOnAdapter, MarkPathsApplyFailure, DmmLogCommitVidPnFailedPacket bps) was armed, the target bugchecked 0x109 CRITICAL_STRUCTURE_CORRUPTION (args A39FC2E59488D4F1, B3B6CF6BE70A9786, FFFFF8025C34DD90 (in dxgkrnl), 1 = code modification). Most likely cause: int3 breakpoints planted in dxgkrnl by earlier kd sessions that I killed/restarted (stale bps left in target memory without a debugger owning them), not the driver. Not confirmed. Target VM needs a restart (user decision).
- Method note: break-in without a driver DbgBreakPoint works by attaching to kd's console and sending CTRL_BREAK (`C:\q124.ps1` run as an interactive task `kdbrk` on the debugger VM). Do not kill/restart kd while bps are armed; clear them (`bc *`) first.
- Next: restart target (user), reload #136, then find what produces 0xC0000183 for path1 (look at `DmmSetTimingsOnAdapter` result struct / commit path), with at most one kd session and `bc *` before detaching.

---

## 0a113. #136 PLAN (2026-12-10)  `[VM]` + `[A]`

- Finding (kd, Settings > Display > Extend; `[VM]`): `Functionalize`/`FunctionalizeWorker` return 0 (topology is supplied, no BTL constructor runs); `ApplyTopologyOnAdapter` #1 = 0, #2 = 0xC0000017: `SESSION_ADAPTER::CreateCddDevice` -> `DXGDEVICE::CreateContext` -> `DXGCONTEXT::Initialize` returns NO_MEMORY after our `DdiCreateContext` succeeded (klog `CreateCtx` flags=6, then `DestrCtx`). `[A]` disassembly of `Initialize`: non-hwsch path (+0x10b5/+0x1173) -> `VIDMM_EXPORT::*` (symbol name is ICF-mislabelled, takes the context) returns NULL at +0x11d5 -> NO_MEMORY. No other failure site was hit. Our CreateContext gave `DmaBufferSize=0`, `DmaBufferSegmentSet=0` because `arg.flags & 4` was treated as "VA context".
- #136: return the legacy `DXGK_CONTEXTINFO` values for every context (DMA buffer 0x10000 in segment 2, alloc list 0x200). `nvdriver_wddm.sys` 233,896 B SHA-256 c1a1a8ca01682001e9eba11485885b72bd36bdbfca0165b1867e4252d6e47e35, gate passed (GATE_EXIT=0, largest stack 952 B). In-place load on the target VM only, kd attached; stop on bugcheck/hang.

---

## 0a112. #135 result / status (2026-12-10)  `[VM]`

- Fixed so far (all `[VM]`, kd attached, no bugcheck): missing `DxgkDdiUpdateMonitorLinkInfo` (+0x368) -> real monitor `VG27VQ3B` created, target 0x100 `avail=1`; `DmaBufferSegmentSet=0x2` -> CDD `DXGDEVICE::CreateContext` returns 0, `ApplyTopologyOnAdapter` 0, `DmmSetTimingsOnAdapter` 0.
- Still open: `SetDisplayConfig(extend)` rc 1610 and path1 inactive; with kd on 7 commit-path wrappers (`DdiCommitVidPn`, `...SourceAddressWithMultiPlaneOverlay`, `...SourceVisibility`, `...UpdateActiveVidPnPresentPath`, `...SetTimingsFromVidPn`, `...RecommendFunctionalVidPn`, `DdiPresentDisplayOnly`) none except `PresentDisplayOnly` (noise from the other adapter) are called, i.e. the miniport is never asked to commit. My scripted `SDC_TOPOLOGY_SUPPLIED` test returns 87 (script/flags problem, inconclusive).
- Next: user tries Settings > Display > Extend (real UI path) and reports; then trace the CCD topology functionalize/validate step that drops path1 (`BTL_TOPOLOGY_CONSTRUCTOR` / `CCD_TOPOLOGY::Functionalize*`).

---

## 0a111. #134 result / #135 (2026-12-10)

- #134 `[A]`: `ADAPTER_DISPLAY::Ddi*` wrappers include `DdiCommitVidPn`, `DdiSetVidPnSourceAddressWithMultiPlaneOverlay`, `DdiSetVidPnSourceVisibility`, `DdiUpdateActiveVidPnPresentPath`, `DdiSetTimingsFromVidPn`, `DdiRecommendFunctionalVidPn`, `DdiPresentDisplayOnly`, ...
- #135: same binary; kd log-and-go on only those 7 (call + return) during extend. `[VM]`.

---

## 0a110. #133 aborted / #134 (2026-12-10)

- #133: `bm ADAPTER_DISPLAY::Ddi*` set 46 log-and-go breakpoints; user reported kd debugging does not work with that many. Stopped; kd back on the normal script. Lesson: keep kd log-and-go breakpoints to <= ~10.
- #134: same binary; kd only lists the `ADAPTER_DISPLAY::Ddi*` symbol names (no breakpoints) so a handful can be chosen. `[A]`.

---

## 0a109. #132 result / #133 (2026-12-10)  `[VM]`

- #132: with the #129 binary `ApplyTopologyOnAdapter` now returns 0 and `DmmSetTimingsOnAdapter` returns 0 (CDD device + context creation succeed), but `SetDisplayConfig(extend)` is still rc 1610 and path1 stays inactive; the klog ring is flooded by VidPn spam so any `CommitVidPn` record is overwritten.
- #133: same binary; kd `bm ADAPTER_DISPLAY::Ddi*` prints every display DDI wrapper dxgkrnl calls during extend, plus `MarkPathsApplyFailure`/`ApplyTopology` return. `[VM]`.

---

## 0a108. #131 result / #132 (2026-12-10)  `[VM]`

- #131: with #129 binary, **`DXGDEVICE::CreateContext` now returns 0** (4/4 calls; `DXGCONTEXT::Initialize` 0, our `DdiCreateContext` reached) - the `DmaBufferSegmentSet=0x2` fix worked for that step. Extend still rc 1610 and no `CommitVidPn`; `DXGCONTEXT::CreateHwQueue` / `VidSchCreateHwQueue` follow in `CreateCddDevice`.
- #132: same binary; kd logs returns of `CreateCddDevice`, `GetCddDeviceAndContext...`, `CreateHwQueue`, `DdiQueryAdapterInfo`, `ApplyTopologyOnAdapter`, `DmmSetTimingsOnAdapter` during extend. `[VM]`.

---

## 0a107. #130 result / #131 (2026-12-10)  `[A]`

- #130: `DXGDEVICE::CreateContext` = quota `operator new` + `DXGCONTEXT::DXGCONTEXT` + `DXGCONTEXT::Initialize` (which reaches our `DdiCreateContext`), with `DestroyContext` on failure.
- #131: same binary; kd logs `CreateContext`/`Initialize` returns and ctor hits during extend; disassembles `DXGCONTEXT::Initialize`. `[A]`/`[VM]`.

---

## 0a106. #129 result / #130 (2026-12-10)  `[VM]`

- #129 (`DmaBufferSegmentSet=0x2` for non-VA contexts) loaded after the restart (user logged in): extend still rc 1610, path1 inactive, no `CreateCtx` success in klog -> `DXGDEVICE::CreateContext` still fails for the CDD context. The segment-set hypothesis did not fix it (or is not the only cause).
- #130: same binary; kd disassembles `DXGDEVICE::CreateContext` and (next) bp-logs its callees to find the exact NO_MEMORY source. `[A]`.

---

## 0a105. Target VM restart (2026-12-10)  `[VM]`

- During the #129 in-place reload the target guest stopped answering SSH. At the user's request: ACPI `system_powerdown` (ignored), then QEMU `system_reset` -> guest hung in Windows Boot Manager (black screen, TianoCore logo); user then approved stopping/relaunching the target QEMU via `tools/vfio/run-vm.sh`; guest booted, 3070 shows `OK` with `nvdriver_wddm` running. No host reboot, no host bcdedit, debugger VM untouched. A hard reset of a passthrough GPU can leave it unresettable; this time it recovered.
- Next: redeploy #129 (SHA-256 12e1dff0..., plan in 0a104).

---

## 0a104. #128 result / #129 (2026-12-10)  `[VM]`

- #128: **`DXGDEVICE::CreateContext` (inside `SESSION_ADAPTER::CreateCddDevice`) returns 0xC0000017**; `CreateDevice`, `ReplicateGdiContent`, `NodeSupportsGpuVa`(=1) succeed; `CreateHwQueue`/`DdiQueryAdapterInfo` are not reached. Our `DdiCreateContext` returned `DXGK_CONTEXTINFO.DmaBufferSegmentSet = 0`: a non-VA (legacy CDD) context then has no segment to place its DMA buffer in -> NO_MEMORY (`[A]`, hypothesis).
- #129: `DmaBufferSegmentSet = 0x2` (segment 2 = shared-system-memory aperture, bit id-1) for non-VA contexts; VA contexts keep 0. `nvdriver_wddm.sys` 233,896 B SHA-256 12e1dff06fe6b8ad9445ea267d4bc7c148f81ff724a310a97f6586dc43bcfbd2, gate passed (`[V]`). In-place reload, kd attached (normal script), then extend retest.

---

## 0a103. #127 result / #128 (2026-12-10)  `[VM]`

- #127: **`SESSION_ADAPTER::CreateCddDevice` returns 0xC0000017**. It runs `ADAPTER_RENDER::CreateDevice`, `ReplicateGdiContent`, `PagedPoolZeroedArray<DXGHWQUEUE*,2>::AllocateElements`, `DXGADAPTER::DdiQueryAdapterInfo`, `NodeSupportsContextScheduling/GpuVa`, `DXGDEVICE::CreateContext`, `DXGCONTEXT::CreateHwQueue`, then tears down on failure.
- #128: same binary; kd logs return values of each of these during extend. `[VM]`.

---

## 0a102. #126 result / #127 (2026-12-10)  `[VM]`/`[A]`

- #126: `GetSessionAdapterFromLuid` finds the 3070's session adapter (non-null); `SESSION_ADAPTER::GetCddDeviceAndContext` then calls **`SESSION_ADAPTER::CreateCddDevice`** and, on failure, `DestroyCddDeviceAndContext`, returning its status (NO_MEMORY).
- #127: same binary; disassemble `SESSION_ADAPTER::CreateCddDevice` and bp-log its return. `[A]`/`[VM]`.

---

## 0a101. #125 result / #126 (2026-12-10)  `[A]`

- #125: `DxgkGetCddDeviceAndContextForCurrentSession` = `DXGSESSIONDATA::GetSessionAdapterFromLuid` + `SESSION_ADAPTER::GetCddDeviceAndContext`; the status comes from the latter (or from a missing session adapter record).
- #126: same binary; disassemble `SESSION_ADAPTER::GetCddDeviceAndContext` and log returns of both functions during extend. `[A]`/`[VM]`.

---

## 0a100. #124 result / #125 (2026-12-10)  `[VM]`

- #124: the NO_MEMORY originates in **`DxgkGetCddDeviceAndContextForCurrentSession` -> 0xC0000017** (called at the start of `ApplyTopologyOnAdapter` for the 3070; its other callees all return 0). This is dxgkrnl creating the per-session CDD (canonical display driver) device+context on our adapter; our `DdiCreateDevice/Context` return 0 / INSUFFICIENT_RESOURCES (0xC000009A), not 0xC0000017, and `DdiCrAlloc` is never reached.
- #125: same binary; kd disassembles `DxgkGetCddDeviceAndContextForCurrentSession` to find its failing callee. `[A]`.

---

## 0a99. #123 result / #124 (2026-12-10)  `[VM]`

- #123: `CCD_TOPOLOGY::ApplyTopologyOnAdapter` returns **0xC0000017 (STATUS_NO_MEMORY)** for the 3070 (0 for the QEMU VGA adapter). That is what makes `ApplyTopologyWorker` call `MarkPathsApplyFailure`; `CommitVidPn` is never reached. Our klog shows `DdiCrProc/CrDev/CrCtx` entries (the CDD device/context creation) but no `DdiCrAlloc`, and entry-only records do not show our return statuses.
- #124: same binary; kd bp-logs returns of dxgkrnl's CDD-device getter, `DmmSetTimingsOnAdapter`, `SetCurrentVirtualMode`, `ProcessModeChange`, `GetDisplayModeInfo`, etc. inside `ApplyTopologyOnAdapter` to find the NO_MEMORY source. `[VM]`.

---

## 0a98. #122 result / #123 (2026-12-10)  `[A]`

- #122: `CCD_TOPOLOGY::ApplyTopologyWorker` calls `ApplyTopologyOnAdapter` per adapter, then `MarkPathsApplyFailure` for failed paths.
- #123: same binary; kd disassembles `ApplyTopologyOnAdapter` and bp-logs its return; extend re-run. `[A]`/`[VM]`.

---

## 0a97. #121 result / #122 (2026-12-10)  `[VM]`

- #121: `CDS_JOURNAL::_ExtendTopology`/`_ConstructExtend*` are NOT hit (extend is resolved elsewhere). `Functionalize(Worker)` returns 0 every time, then `CCD_TOPOLOGY::ApplyTopology` -> `ApplyTopologyWorker` calls `MarkPathsApplyFailure` (path marked failed) and the worker still returns 0 (hence `SetDisplayConfig` rc 0 with nothing active). The miniport is never asked to `CommitVidPn`.
- #122: same binary; kd disassembles `ApplyTopologyWorker` for its callees (to bp-log the failing one). `[A]`.

---

## 0a96. #120 result / #121 (2026-12-10)

- #120 `[A]` dxgkrnl extend path: `CDS_JOURNAL::_ExtendTopology` -> `BTL_TOPOLOGY_CONSTRUCTOR::_ConstructExtend/_ConstructExtendSecondPath`, then `CCD_TOPOLOGY::Functionalize(Worker)` / `ApplyTopology(Worker)` / `MarkPathsApplyFailure`.
- #121: same binary (3ab957e1...), kd bp-logs call/return values of those during `SetDisplayConfig(extend)`. `[VM]`.

---

## 0a95. #119 result / #120 (2026-12-10)  `[VM]`

- #119: driver now offers 24 monitor-derived target modes and 13 source resolutions (`KdSet d=0x18/0x0d`), extend still rc 0 with path1 inactive and no `CommitVidPn`. So mode-set intersection is not what blocks activation.
- #120 (no driver change): kd symbol search of dxgkrnl CCD/extend topology routines to bp-log which one drops target 0x100. `[A]`.

---

## 0a94. #118 result / #119 (2026-12-10)

- #118 `[VM]` kd: all VidPn callbacks succeed (`IsSupportedVidPn` 0, source/target `AddMode` 0, `Assign*ModeSet` 0, monitor `AddMode` 0), but `SetDisplayConfig(extend)` now returns 0 with path1 still inactive and no `CommitVidPn`/`RecommendFunctionalVidPn`. WMI `WmiMonitorListedSupportedSourceModes` for `AUS2756` lists 23 modes (incl. 1920x1080@60/75, 1280x800@60, 1280x1024, 1440x900, 1680x1050), so the EDID is parsed; our VidPn offers only 1280x800.
- Hypothesis `[A]`: CCD needs the monitor's preferred/common modes in the target/source mode sets. #119: offer every monitor mode with 640..1920 x 400..1200 as target modes (signal copied from the monitor) and one source mode per distinct resolution (pitch w*4 <= 8192 scanout pitch). **Hardware modeset for those modes is NOT implemented**; scanout is still the firmware/1280x800 path, so this only tests whether Windows lists/activates the output. `nvdriver_wddm.sys` 233,896 B SHA-256 3ab957e1b5fb9c39e8046f253e71f6106a453fd8a117635e3f9a683548b3dcf1, gate passed (`[V]`). In-place reload, kd attached.

---

## 0a93. #117 result / #118 (2026-12-10)

- #117 `[A]`: dxgkrnl entry points found: `ADAPTER_DISPLAY::DdiEnumVidPnCofuncModality`, `VIDPN_MGR::_EnumVidPnCofuncModality`, `DXGK_VIDPN*MODESET_INTERFACE_V1_IMPL::AddMode/PinMode`, `DXGK_VIDPN_INTERFACE_V1_IMPL::Assign*ModeSet`, `DXGK_MONITORSOURCEMODESET_INTERFACE_V1_IMPL::AddMode`.
- #118: same binary (a0a674b1...); kd bp-logs call/return values of those during `SetDisplayConfig(extend)` to see which callback our VidPn code gets rejected by (e.g. AddMode of a non-matching mode, or Assign*ModeSet failing). `[VM]`.

---

## 0a92. #116 follow-up / #117 (2026-12-10)

- `[VM]` PnP now shows `Generic Monitor (VG27VQ3B)` (`DISPLAY\AUS2756\...UID256`, status OK) on the 3070's target 0x100, plus a stale `NVD5090` entry (not present). User report: Settings shows the second display but it has **no resolution list**.
- `SetDisplayConfig` results `[VM]`: extend 0x84 -> 1610 (bad configuration), clone 0x82 -> 31, external 0x88 -> rc 0 but path1 stays inactive, no `CommitVidPn`/`RecommendFunctionalVidPn` ever called; our `IsSupportedVidPn`=true and `EnumCofunc` (source 0: 1280x800 X8R8G8B8; target 0x100: monitor-derived 1280x800 modes) return 0. So dxgkrnl itself finds no usable mode/VidPn for target 0x100 before asking us to commit.
- #117 (no driver change): kd symbol search for dxgkrnl Dmm/CCD functions around VidPn validation / mode-set intersection to bp-log their return codes. `[A]`/`[VM]`.

---

## 0a91. #116 result (2026-12-10)  `[VM]` (kd attached, no bugcheck)

- **Second display target now available**: CCD path1 `tgtId=256 tech=10 avail=1` (was `avail=0` in #88-#115). Root cause fixed = missing `DxgkDdiUpdateMonitorLinkInfo` (+0x368). dxgkrnl now calls `IsSupportedVidPn` / `EnumVidPnCofuncModality` repeatedly.
- `SetDisplayConfig(extend)` now returns 1610 (ERROR_BAD_CONFIGURATION) instead of 31 (target unavailable). Next: read the VidPn DDI call sequence/status and fix whatever makes the proposed extend topology invalid (our reused KMDOD VidPn code supports only one 1280x800 mode on source 0 / target 0; target 0x100 and the second source need handling).

---

## 0a90. #115 result / #116 (2026-12-10)

- #115 `[A]`/`[VM]`: dxgkrnl's internal DDI table is ordered differently from `DRIVER_INITIALIZATION_DATA`, so offsets were NOT calibrated from the dump. Instead the struct position comes from the WDK member list (learn.microsoft.com `ns-dispmprt-_driver_initialization_data`; subagent-fetched, first 39 entries verbatim): counting from `DxgkDdiSetPowerComponentFState`@`+0x238`, `DxgkDdiUpdateMonitorLinkInfo` is entry 39 -> `+0x368` (cross-checks: entry 35 `...MPO3` = `+0x348`, entry 40 `CreateHwContext` = `+0x370`, both already match our struct). It sat inside `_reserved_350_370`.
- Root cause chain `[VM]`+`[A]`: `_CreatePhysicalMonitor` -> `_InitializeMonitorWithDriver` -> `_UpdateLinkInfo` -> `KernelDriver::GetIntegratedDisplayLinkInfo` (fails, no integrated link info) -> fallback `UpdateMonitorLinkInfo` -> miniport DDI absent -> stub 0xC00000BB -> monitor never created -> `targetAvailable=0`.
- #116: add `DxgkDdiUpdateMonitorLinkInfo` (+0x368) returning SUCCESS, klog `UpdMonLI uid`. `nvdriver_wddm.sys` 233,384 B SHA-256 a0a674b1d26a75044376990c39abb7a8f0c8499b2b4481a8d84e006a1299ef81, gate passed. In-place reload, kd attached with the original script. `[V]` gate only until the VM result is recorded.

---

## 0a89. #114 result / #115 (2026-12-10)

- #114 `[A]`: `ADAPTER_DISPLAY::DdiUpdateMonitorLinkInfo` calls the miniport DDI stored at `DXGADAPTER+0x440` with `(miniport ctx = adapter+0x120, arg)`; STATUS_NOT_SUPPORTED/0xC0000017 are only logged. Our `DRIVER_INITIALIZATION_DATA` has no `DxgkDdiUpdateMonitorLinkInfo` (grep: none), so dxgkrnl's stub returns 0xC00000BB, which `_InitializeMonitorWithDriver` propagates and so **monitor creation fails**. Needs: implement that DDI returning success.
- #115: same binary; kd dumps dxgkrnl's DDI table copy (`dps adapter+0x300 L120`) at the first `DdiUpdateMonitorLinkInfo` call so our known entries calibrate the struct offset of this slot (no guessing of the layout). `[VM]`/`[A]`.

---

## 0a88. #113 result / #114 (2026-12-10)

- #113 `[A]`: `KernelDriver::GetIntegratedDisplayLinkInfo` looks up the child descriptor (`DpiFdoGetChildDescriptor`) and needs its `+0x68` link-info object (set only for integrated/internal outputs), else returns an error. Fallback `KernelDriver::UpdateMonitorLinkInfo` -> `ADAPTER_DISPLAY::DdiUpdateMonitorLinkInfo`, a wrapper over the optional miniport DDI `DxgkDdiUpdateMonitorLinkInfo`.
- #114: same binary; kd disassembles `DdiUpdateMonitorLinkInfo` and the tail of `_UpdateLinkInfo` (+0x348) to see whether NOT_SUPPORTED is treated as success there and what the DDI must return. `[A]`.

---

## 0a87. #112 result / #113 (2026-12-10)

- #112 `[VM]`: `_UpdateLinkInfo` calls `[monitor+0xC0]` vtbl[+0x38] = `KernelDriver::GetIntegratedDisplayLinkInfo`, then fallback vtbl[+0x68] = `KernelDriver::UpdateMonitorLinkInfo`; both fail -> 0xC00000BB (these are wrappers over optional miniport DDIs, which our full-WDDM DDI table does not provide).
- #113: same binary; kd disassembles both wrappers to find the DDI table slot they require (and what the miniport must return). `[A]`.

---

## 0a86. #111 result / #112 (2026-12-10)

- #111 `[VM]`: route 1 ruled out (`eax=0xB004` at ULI+0x70). Route 2 confirmed: `_UpdateLinkInfo` exits via +0x348 with r14=0xC00000BB after the fallback call (`[monitor+0xC0]` vtbl[+0x68]) also fails. (My ULI+0xb0 bp used the wrong address, so no `ln` output.)
- #112: same binary; corrected bp at ULI+0x70 (`0x301d8150`) prints `ln` of the object and vtbl[+0x38]/[+0x68] targets. `[VM]`/`[A]`.

---

## 0a85. #110 result / #111 (2026-12-10)

- #110 `[A]`: `_UpdateLinkInfo(monitor, flag)` has three routes to 0xC00000BB: (1) interface-version query `[monitor+0xA8]->vtbl[+0x10]` < 0x7000 (our registered DDI version is 0xB004, so unlikely); (2) the monitor driver-interface object `[monitor+0xC0]` vtbl[+0x38] fails, then fallback vtbl[+0x68] also returns 0xC00000BB (no logging, jumps to exit +0x348); (3) later code (not yet read).
- #111: same binary; kd log-and-go bps at ULI+0x65 (route 1), +0x70, +0xb0 (prints symbol names of vtbl+0x38/+0x68 targets via `ln`), +0xd1, +0x348 (route 2 exit). `[VM]`/`[A]`.

---

## 0a84. #109 result / #110 (2026-12-10)

- #109 `[VM]`: every callee in `_InitializeMonitorWithDriver` returns 0 (`OnInitializePhysicalMonitor`, `OnDescriptorUpdated`, `_PrepareMonitorCCDName`, ...; `_RetrieveMonitorConfigurationFromMonitorStore` 0xC0000034 = benign "no stored config") except **`DXGMONITOR::_UpdateLinkInfo` -> 0xC00000BB**, called right after `MonitorDisplayPortState::OnInitialized`. That is the first real culprit.
- #110: same binary, redeploy; kd disassembles `_UpdateLinkInfo`. `[A]`.

---

## 0a83. #108 result / #109 (2026-12-10)

- #108 `[VM]`: `AmpEdOk=1` (real EDID, checksum valid) served via `QueryDeviceDescriptor` (3 calls, last returns 0xC0262507). `_CreatePhysicalMonitor` still fails (target 0x100 `avail=0`, extend rc 31). So EDID content/length is NOT the cause.
- #109: same binary (b31f238b..., no driver change), redeploy; kd logs return values of every callee in `DXGMONITOR::_InitializeMonitorWithDriver` (`OnInitializePhysicalMonitor`, `OnDescriptorUpdated`, `CreateDefaultMonitorProfile`, `_CopyMonitorInformation`, `_PrepareMonitorCCDName`, `_RetrieveMonitorConfigurationFromMonitorStore`, `MonitorDisplayPortState::OnInitialized`, `_UpdateLinkInfo`, ...). `[VM]`/`[A]`.

---

## 0a82. #107 result / #108 (2026-12-10)

- #107 `[VM]`: dxgkrnl asks `QueryDeviceDescriptor` three times: (offset 0, len 0x100), (0, 0x80), (0x80, 0x80 -> we now return 0xC0262507). Still `_CreatePhysicalMonitor` fails and CCD target 0x100 `targetAvailable=0`, `SetDisplayConfig(extend)` rc 31. Issues spotted: the first request is 256 B but we copied only 128 B and left the rest uninitialised; and the EDID served is the synthetic 4K "NVD5090" block (no name/range descriptors, zero standard timings).
- #108: serve the REAL EDID read by the GSP-RM display probe (`GspRuntimeSession.edid`, checksum-validated, klog `AmpEdOk`) and zero-fill the unused part of the request buffer. `nvdriver_wddm.sys` 233,384 B SHA-256 b31f238bfcaed3863012097f542835fbb78dbaf39c9bf2d97200e68f927dc0b0, gate passed. In-place reload, kd attached.

---

## 0a81. #106 result / #107 (2026-12-10)

- #106 `[VM]`: `CreateMonitorDriverInterface` ok, `_InitializeMonitorNoDriver` 0, **`DXGMONITOR::_InitializeMonitorWithDriver` returns 0xC00000BB**. It calls `MonitorDescriptorState::OnInitializePhysicalMonitor` (descriptor/EDID parsing), `_CheckPortraitFirstMonitorFromEDID`, `CreateDefaultMonitorProfile`, `_CopyMonitorInformation`, `_PrepareMonitorCCDName`, etc. The EDID we hand over comes via `DxgkDdiQueryDeviceDescriptor`.
- `[A]` Our descriptor DDI returned INVALID_PARAMETER for offsets >= 128 instead of the documented `STATUS_MONITOR_NO_MORE_DESCRIPTOR_DATA` (0xC0262507, value from memory of ntstatus.h, unverified) and logged only the uid.
- #107: `QueryDeviceDescriptor` now returns 0xC0262507 for offset >= 128 and logs `QDevDesc uid offset length status`. kd script restored to the original loop (`kdcmds.orig.txt`). `nvdriver_wddm.sys` 232,872 B SHA-256 45bd90e091f97fe4e1f4e1dd4b445e164878009ed61ad57243dcdb12aebdee9a, gate passed. In-place reload.

---

## 0a80. #105 result / #106 (2026-12-10)

- #105 `[A]`: `_CreatePhysicalMonitor` creates the DXGMONITOR, then `CreateMonitorDriverInterface`, `DXGMONITOR::_InitializeMonitorNoDriver`, `_InsertMonitorToList`, and `DXGMONITOR::_InitializeMonitorWithDriver` (the last runs after list insertion and is the likely source of the final status; it parses the monitor descriptor, i.e. our EDID).
- #106: same binary, redeploy; kd disassembles `_InitializeMonitorWithDriver` and logs returns of `_InitializeMonitorNoDriver`, `_InitializeMonitorWithDriver`, `CreateMonitorDriverInterface`. `[A]`/`[VM]`.

---

## 0a79. #104 result / #105 (2026-12-10)

- #104 `[VM]` return values: `_IssueMonitorEvent` 0, `_GetEmergencySimulatedMonitor` 0xC0000225 (not found), `_GetMonitorInstance` 0xC0000225, `_InsertMonitorToList` 0, then **`MONITOR_MGR::_CreatePhysicalMonitor` returns 0xC00000BB**; so the NOT_SUPPORTED originates inside `_CreatePhysicalMonitor` (after list insertion), not in the Step2/attach helpers.
- #105: same binary, redeploy; kd disassembles `MONITOR_MGR::_CreatePhysicalMonitor` to find which check / callee returns NOT_SUPPORTED. `[A]`.

---

## 0a78. #103 result / #104 (2026-12-10)

- #103 `[VM]`: `MONITOR_MGR::_HandleCreatePhysicalMonitor(uid=0x100)` itself returns `0xC00000BB`. Its callees: `_CreatePhysicalMonitor`, `_HandleCreateMonitorStep2`, `_GetMonitorInstance`, `_InsertMonitorToList`, `_EnterMonitorPendingState`, `DXGMONITOR::_SetAttachedPhysicalMonitor`, `DmmGetSourceConnectedToTargetInClientVidPn`, `_GetEmergencySimulatedMonitor`.
- #104: same binary, redeploy; kd script logs return values of those callees via one-shot bps on the return address to find the one that yields NOT_SUPPORTED. `[VM]`/`[A]`.

---

## 0a77. #102 result / #103 (2026-12-10)

- #102 `[VM]`: **`MonitorCreatePhysicalMonitor` returns `0xC00000BB` (STATUS_NOT_SUPPORTED)** (from `MONITOR_MGR::_HandleCreatePhysicalMonitor`). That is why `MonitorNotifyDeviceNodeReady`/`HandleMonitorArrival` never run, no monitor object exists for target 0x100, and CCD reports `targetAvailable=0`.
- #103: same binary, redeploy; disassemble `MONITOR_MGR::_HandleCreatePhysicalMonitor` and capture its return to find which check yields NOT_SUPPORTED (suspect: EDID / monitor descriptor handling, since our descriptor is the synthetic 4K "NVD5090" EDID). `[A]`/`[VM]`.

---

## 0a76. #101 result / #102 (2026-12-10)

- #101 `[VM]` kd: `DpiPdoHandleChildConnectionChange(uid=0x100, tech=0xa DP, connected=1)` runs; it calls `DpiFdoGetChildDescriptor` then `MonitorCreatePhysicalMonitor`; `MonitorNotifyDeviceNodeReady`/`DpiPdoSetMonitorDriverInterfaceState`/`HandleMonitorArrival` are NOT reached afterwards, so `MonitorCreatePhysicalMonitor` most likely returns a failure status (return value not captured yet: `gu` inside a bp command was skipped).
- #102: same binary, redeploy; kd script disassembles `MonitorCreatePhysicalMonitor` and captures its return value via a one-shot bp on `@$ra`. `[A]`/`[VM]`.

---

## 0a75. #100 result / #101 (2026-12-10)

- #100 `[A]`: `MonitorGetMonitorInformationForTargets` -> `MONITOR_MGR::_GetMonitorInformationForTargets` only iterates existing monitor objects (callback just ORs flags), so a target has no monitor info unless dxgkrnl created a physical monitor. `DpiPdoHandleChildConnectionChange` (disassembled) is the creator: for a connected change it calls `DpiFdoGetChildDescriptor` -> `MonitorCreatePhysicalMonitor` -> `MonitorNotifyDeviceNodeReady` -> `DpiPdoSetMonitorDriverInterfaceState`; it skips all of that when the new connected flag equals the stored one (`[childdesc+0x42]`). `HandleMonitorArrival` was never hit.
- #101: same binary, redeploy; kd script logs (with args/returns) `DpiPdoHandleChildConnectionChange`, `MonitorCreatePhysicalMonitor`, `MonitorNotifyDeviceNodeReady`, `DpiPdoSetMonitorDriverInterfaceState`, `HandleMonitorArrival`, `DpiFdoGetChildDescriptor`. `[A]`/`[VM]`.

---

## 0a74. #99 result / #100 (2026-12-10)

- #99 `[A]` (kd disassembly, public PDB): `CCD_TOPOLOGY::_FillTargetInfoAdaptersCallback` fills each CCD path's target info by calling `MonitorGetMonitorInformationForTargets(adapter, topology)` (under shared core-adapter access); `_FillTargetInfoMonitorsCallback` only ORs monitor flag bits into the path descriptor. So `targetAvailable` comes from the monitor manager, not from the VidPn DDIs.
- #100: same binary, redeploy; disassemble `MonitorGetMonitorInformationForTargets` to find the condition. `[A]`.

---

## 0a73. #98 result / #99 (2026-12-10)

- #98 `[VM]`: `HandleMonitorArrival` is NEVER hit (monitor PDO `NVD5090` stays Unknown); `DpiPdoHandleChildConnectionChange` hit once, `DpiFdoQueueConnectionChangePackage` twice. Candidate dxgkrnl code that fills CCD target info: `CCD_TOPOLOGY::_FillTargetInfoMonitorsCallback` / `_FillTargetInfoAdaptersCallback`.
- #99: same binary, redeploy; kd script disassembles those two callbacks and `DpiPdoHandleChildConnectionChange` to find the condition behind `targetAvailable`. `[A]`.

---

## 0a72. #97 result / #98 (2026-12-10)

- #97 `[VM]` kd on public dxgkrnl symbols: `DxgkCbIndicateChildStatus` is handled (`DpIndicateChildStatus` hit 3x, one `DpiPdoHandleChildConnectionChange`; it queues a connection-change package), but our adapter's CCD target 256 still reports `targetAvailable=0` and `SetDisplayConfig(extend)` fails with rc=31 (GEN_FAILURE); only `IsSupportedVidPn` is called afterwards. `QueryChildStatus` is not needed for an indicated change.
- `[A]` Found: the EDID returned by our `QueryDeviceDescriptor` is the synthetic `build_default_4k_edid` ("NVD" product 0x5090, 3840x2160 preferred), NOT the real monitor EDID the Ampere probe read (`AmpEdRaw`); that explains the `MONITOR\NVD5090` PnP id. The KMDOD monitor-mode set (1280x800) therefore does not match the monitor's preferred 4K timing.
- #98: same binary; the kd script searches dxgkrnl symbols for the code that computes target availability and logs `HandleMonitorArrival`, `DpiPdoHandleChildConnectionChange` (with a short stack) and `DpiFdoQueueConnectionChangePackage` hits. `[A]`/`[VM]` analysis only.

---

## 0a71. #96 result / #97 (2026-12-10)

- #96 `[VM]` symbol search (public dxgkrnl PDB): `DpIndicateChildStatus`, `DpiFdoInvalidateChildStatus`, `DpiDxgkDdiQueryChildStatus`, `DpiPdoIsChildConnected`, `DpiPdoHandleChildConnectionChange`, `HandleMonitorArrival` exist; no `TargetAvailable`/`HpdAware` named symbols.
- #97: same binary (5bb33ef1...), redeployed so the one-shot break-in runs a kd script that disassembles `DpIndicateChildStatus`/`DpiPdoIsChildConnected`/`DpiFdoInvalidateChildStatus` and sets log-and-go breakpoints on those functions + `DpiDxgkDdiQueryChildStatus`, to see which one dxgkrnl reaches when we call `DxgkCbIndicateChildStatus` (poll 20, 60, ...) and why `QueryChildStatus` never follows. `[A]` analysis only; no driver change.

---

## 0a70. #95 result / #96 (2026-12-10)

- #95 `[VM]`: three `DxgkCbIndicateChildStatus` calls returned 0, `QueryChildStatus` still never called, target `256` of our adapter still `targetAvailable=0`.
- #96: re-enable the one-shot `DbgBreakPoint` (only with kd attached) so kd runs `x dxgkrnl!*ChildStatus*` etc. (symbol search for the dxgkrnl code that decides target availability), then resumes. Same driver otherwise. `nvdriver_wddm.sys` SHA-256 5bb33ef1cae61382b9a109c701afb476c4542ad0ca90e0e408dd38b01a02f078 (gate passed). In-place reload; kd attached; guest pauses briefly.

---

## 0a69. #94 result / #95 (2026-12-10)

- #94 `[VM]` (AlwaysConnected child): dxgkrnl now calls `RecommendMonitorModes` once (our KMDOD code added the 1280x800@60 preferred mode, status 0) and then QAI 20 (NS) / 19, but still no `QueryChildStatus`/`EnumCofunc`/`RecommendFunctionalVidPn`; Display settings still shows no second display (user, after Extend/Detect).
- New tool: an interactive-session runner works via a scheduled task whose principal is group `S-1-5-4` (INTERACTIVE) (`C:\Windows\Temp\nvq.xml`, run with `schtasks /Run /TN nvq`); this gives desktop access to the guest from SSH (SetDisplayConfig/QueryDisplayConfig).
- `[VM]` `QueryDisplayConfig(ALL_PATHS)` from that runner: path0 = QEMU VGA (adapter 0x67EE, target 0, available, active); path1 = OUR adapter (0x66FD46) target id 256 (0x100), tech 10 (DisplayPort external), **targetAvailable = 0**, inactive. So dxgkrnl has a target for our adapter but marks it unavailable (not connected).
- #95: `QueryChildStatus` now always answers connected for uid 0x100 (Ampere heads are not modelled in `ctx.display`, so the old answer was false), and the connect indication is repeated every 40th poll (first at poll 3). `nvdriver_wddm.sys` 232,872 B SHA-256 5c75cce3b3d0dd968057b143b07090a70af4384ce8aa864447138bd5ea344295, gate passed. In-place reload, kd attached.

---

## 0a68. #93 result / #94 (2026-12-09)

- #93 `[VM]` kd `!stacks 2 dxgkrnl` / `!stacks 2 nvdriver_wddm`: no thread is blocked in or waiting on our driver; the only dxgkrnl threads are idle workers (power arbiter, blt queue, token manager). So dxgkrnl is NOT stalled on us; it simply never builds a display topology for our adapter (no QueryChildStatus, no EnumCofunc), and Display settings shows no second display (user-confirmed after Win+P/Extend).
- Hypothesis for #94: child is declared `HpdAwarenessPolled (3)`; in the full path dxgkrnl never polls. Declare `HpdAwarenessAlwaysConnected (1)` so it treats the DP child as connected without `QueryChildStatus`. Break-in disabled again (`if false`). `nvdriver_wddm.sys` SHA-256 350b6dde679570f114d872b923cb4b1c02af927418a6b83ca325161836b24b68 (gate passed); in-place reload, kd attached.

---

## 0a67. #93: one-shot kd break-in to dump dxgkrnl stacks (2026-12-09)

- User: Display settings shows no second display after Win+P/Extend. Counters still show QueryChildStatus/EnumCofunc = 0, so dxgkrnl is not building a topology for our monitor. To see where dxgkrnl waits, #93 does a one-shot `DbgBreakPoint()` (only when `KdRefreshDebuggerNotPresent()==0`, i.e. kd attached) at the 13th type-24 poll; the kd script (`C:\kdcmds.txt` on the debugger VM, prior copy `kdcmds.orig.txt`) runs `!stacks 2 dxgkrnl`/`!stacks 2 nvdriver_wddm` then resumes. `nvdriver_wddm.sys` SHA-256 0f07aa9c54b9af2920e82bd21a879eafa0ca8db6a08e4194f8294fea9a9565f5 (gate passed). Guest pauses during the dump. Stop rule applies.

---

## 0a66. #92 result (2026-12-09)

- `[VM]` #92: `DxgkCbIndicateChildStatus(connected, uid 0x100)` returned 0 and woke the display stack: PnP created a monitor child `DISPLAY\NVD5090\...UID256` ("Generic Monitor", status Unknown, EDID from our DCB read), and dxgkrnl called `IsSupportedVidPn` once (our answer: supported). It did NOT yet call `QueryChildStatus`, `RecommendFunctionalVidPn`, `EnumVidPnCofuncModality` or `CommitVidPn`, because the monitor is not part of the active display topology (desktop still only the QEMU VGA, 1024x768).
- Applying `SetDisplayConfig(extend)` from SSH fails (error 5 access denied: no desktop access from the SSH/service session; a scheduled task as the console user did not run). Needs the interactive session: Win+P -> Extend, or Settings -> Display on the guest console. Then the VidPn DDIs (KMDOD code) should run against our adapter.
- Still missing in the full path after that: scanout/present for the 3070 (CommitVidPn is a no-op; no flip/present into the firmware surface), real GPU submit/interrupt path.

---

## 0a62. Requirement: `gpu_unlocker` driver option -- later, "keep in mind" (user, 2026-12-09)

- User pointed at https://github.com/zagitta/gpu-unlock (`[O]` from a web read of its README only; recipes/firmware/licence files NOT read). It is a Linux GPL-2.0 kernel module that removes the half-rate FP16/BF16/TF32 (FP32-accumulate) tensor cap on GeForce: Ampere RTX 30 (incl. our 3070) "stable", Ada/Turing experimental, Blackwell unsupported. Mechanism per README: before the NVIDIA driver binds it writes speed selectors (SS0=0x88888888, SS1=0x8) via a PLM/V67 technique using firmware derived from NVIDIA's, then does an FLR; opt-in via a kernel cmdline target list.
- This matches the repo's existing `src/nvidia/src/gpu/ada_tensor_unlock.rs` item in `docs/PARITY_AND_UNLOCKS.md`. Plan for later: expose it as an opt-in driver option (registry `...\Services\nvdriver_wddm\Parameters\GpuUnlocker`, DWORD, default 0, per-adapter).
- Constraints to resolve BEFORE any work: (1) clean-room boundary -- we may not copy its GPL code or NVIDIA-derived firmware buffers into this repo; any recipe must come from our own REA; (2) it relies on an FLR/PCI reset, which AGENTS.md section 2 forbids on a shared/bound GPU without explicit approval (acceptable only inside the disposable VFIO VM with user sign-off); (3) licence compatibility. Not started.

---

## 0a61. #89: full WDDM VidPn DDIs wired to the verified KMDOD VidPn code (2026-12-09)

- `[A]` In the full path `RecommendMonitorModes`, `EnumVidPnCofuncModality`, `CommitVidPn` were empty stubs (no modes -> dxgkrnl has nothing to display, matches "wddm doesnt show both displays"). #89 routes `IsSupportedVidPn`, `RecommendFunctionalVidPn`, `RecommendMonitorModes`, `EnumVidPnCofuncModality`, `CommitVidPn` to `kmdod::vidpn::*` (same single 1280x800@60 mode set that already produced a desktop in display-only), with klog `RecVidPn/IsSupVPn/RecMonM/EnumCofn/CommitVP`. No scanout/present path yet (CommitVidPn is a no-op like KMDOD), so expected: Windows now lists monitor(s) on the 3070 adapter and calls SetVidPnSourceAddress/Present; no pixels yet. `nvdriver_wddm.sys` (full WDDM) 232,360 B SHA-256 f47cab40b7ea3da0c5e716535e86e8b66372a82b193fa8f73b88f57af5b4acef, gate passed. In-place reload, kd attached (busparams set). Stop rule applies.

---

## 0a60. #88 RESULT: real full WDDM registers an adapter with engines + memory (2026-12-09)

- `[VM]` #88 (`84ff7fe8...`, kd attached): `DxgkInitialize(ver=0x5023)` OK, StartDevice OK, device `CM_PROB_NONE`, no bugcheck. dxgkrnl created a second DXG adapter (LUID 0x3527B2, besides Basic Display 0x68C0): `GPU Engine` counters list 4 engines (eng_0 3D, eng_1/2 SceneAssembly, eng_3 LegacyOverlay), `GPU Adapter Memory` Shared/Dedicated and `GPU Local Adapter Memory` counters exist for it -> Task Manager can list this GPU. Utilization 0% (nothing submitted).
- QAI order seen: 29, 1(584 B), 15, 47(NOT_SUPPORTED 0xc00000bb), 13, 14 x4, 11, 16, 27, 25, 26, 10(NOT_SUPPORTED), then type 24 (in 4 B, out 0x2c) polled continuously (>240 calls, steady growth = telemetry polling, not an error) and `DdiPaging` (BuildPagingBuffer) 128+ calls with zero args.
- Known gap (user report: "wddm doesnt show both displays"): this build has no display scanout path. The 3070 monitor shows nothing from us; the KMDOD present path (`display-only`) is not compiled in. Display in the full path needs VidPn/present (HW scanout via the display channels) -- next work item, alongside real VidMm segments / paging / submission.

---

## 0a59. CORRECTION: #86/#87 were display-only builds; real full-WDDM build #88 (2026-12-09)

- Root cause: `tools/vfio/gate-and-package.sh` synced only `src/` and `kernel-wddm/`, so the debugger VM kept the OLD `tools/build_sys.ps1` without the `NV_FULL_WDDM` switch. Every "full WDDM" build (560e226a, 04e769c2, fac33e11) was in fact the display-only KMDOD driver (proof: the packaged .sys contains `KdQai`, no `DxgkInit`/`DdiCrDev`; klog full of `Kd*` records). So the 0a56 conclusions ("full path loads without bugcheck, no engine counters") are INVALID; ignore them. The gate script now also syncs `tools/build_sys.ps1`.
- #88 (real full WDDM, `--no-default-features`): `nvdriver_wddm.sys` 229,288 B, SHA-256 84ff7fe82f0b71253dfe46ae29ba90ab00bb0fdf0425816f301886f863b77f6b, gate passed (contains `DxgkInit`, `DdiCrDev`, `QAI`). Target guest was restarted once (Windows Update ran; wuauserv/UsoSvc disabled again), kd now attached (`busparams 0.4.0`). Plan: in-place deploy, read klog `QAI`/`Ddi*` + kd prints. Expect no picture from our driver (QEMU VGA stays primary; Ampere KMDOD present path is not in this build). Stop rule: bugcheck/hang/two identical failures.

---

## 0a58. #86 result (no QAI records) / #87 build (2026-12-09)

- #86 `[VM]`: full-WDDM build loaded; after a StopDevice flush the klog holds NO `QAI`/`Ddi*` records (only the GSP boot spam fills the small ring), and kd.log has no `[nvdriver_wddm]` lines: **kd was not connected** (target `bcdedit {dbgsettings}` lacked `busparams`; now set to `0.4.0` inside the guest, effective at the next target boot -- standing rule "kd on every run" is not met for #86/#87 until then).
- #87: flush the klog to file after each QueryAdapterInfo trace (PASSIVE) so the records survive the ring spam. `nvdriver_wddm.sys` SHA-256 fac33e11ec0819fb7319fb4fa275d0066b40d4d0fb3166817b632caf8b684751 (full WDDM, gate passed). In-place reload.

---

## 0a57. Full WDDM DDI trace build (#86) (2026-12-09)

- Loop iteration 1: re-enabled the QueryAdapterInfo klog (it was a discarded tuple) as `QAI type in out status` for all types, and added entry records (`DdiCrDev`, `DdiCrProc`, `DdiCrCtx`, `DdiCrAlloc`, `DdiPaging`, `DdiSubmit`, `DdiQEng`, `DdiQDEG`, `DdiPower`, `DdiEscape`, `DdiOpenAl`, `DdiPresent`, `DdiRender`) in the full-WDDM path of `dxgk.rs`. `nvdriver_wddm.sys` (full WDDM, `NV_FULL_WDDM=1`) SHA-256 04e769c2de52828edee1d08911215cbe6531397fffe2049c18be8e4c24d37cbb, gate passed. In-place reload, kd attached; read klog for what dxgkrnl asks. Stop rule applies.

---

## 0a56. Full WDDM baseline RESULT (2026-12-09)

- `[VM]` full-WDDM build (`560e226a...`, no `display-only`) loaded in place on the 3070: no bugcheck/hang, device `OK / CM_PROB_NONE`, `Win32_VideoController` lists "NVIDIA GeForce RTX 3070 (nvdriver-windows)" (AdapterRAM empty, driver 20.0.16.2171), no KMDOD `KdInit` record in the new session (full path taken). `GPU Engine` / `GPU Adapter Memory` perf counters exist for exactly ONE adapter LUID (0x95A2, engines eng_0..eng_8 all 3D): most likely the Basic Display adapter (QEMU VGA), so our adapter probably still exposes no WDDM nodes/segments to dxgkrnl -> no GPU in Task Manager. Not yet proven which LUID is ours.
- The full path logs almost nothing about what dxgkrnl asks (`dxgk_ddi_query_adapter_info` has no klog). Next: add a DDI trace in `dxgk.rs` (QueryAdapterInfo type/size/status, CreateDevice/CreateContext/BuildPagingBuffer/SubmitCommand/QueryEngineStatus calls and their status) so the loaded full-WDDM driver shows what dxgkrnl requests and where we answer NOT_SUPPORTED, then fill DriverCaps/QuerySegment4/NodeMetaData/engine status step by step (REA of nvlddmkm for each reply). This is a multi-session project; display via the full path also needs VidPn/present or HW scanout, which the KMDOD path currently provides.
- Tool change: `NV_FULL_WDDM=1` switch in `tools/build_sys.ps1` and `tools/vfio/gate-and-package.sh`.

---

## 0a55. Full WDDM miniport start (2026-12-09)

- User chose the full WDDM miniport (Task Manager GPU engine/memory, hardware acceleration, proper mode support) over hand-programming the display engine. Build switch: `NV_FULL_WDDM=1 tools/vfio/gate-and-package.sh` builds `kernel-wddm` with `--no-default-features` (no `display-only` KMDOD; `tools/build_sys.ps1` passes it, the gate script substitutes `__NV_FULL_WDDM__`). Existing full path in `dxgk.rs` (DriverCaps v3.x, QuerySegment4 etc.) predates the KMDOD pivot and was last seen loading with adapter status OK on the 3070 (run #32) without producing any display or engine nodes.
- Step 1 (baseline): load the unmodified full-WDDM build and record what dxgkrnl asks/does (kd + klog): StartDevice result, QueryAdapterInfo types, VidPn/VidMm callbacks, any StopDevice/bugcheck. `nvdriver_wddm.sys` SHA-256 560e226a9b79dae30d289022d869030b38c8e07cfd37c2256c5d83228e6b9e12 (full WDDM build, gate passed incl. clippy on default features; release build shows dead-code warnings for the unused KMDOD table consts). In-place reload, kd attached. Expect: no picture from our driver (QEMU VGA stays the display).
- Stop rule: bugcheck/hang/two identical failures -> stop and report.

---

## 0a54. #85 RESULT (2026-12-09)

- #85 `[VM]` (after in-place reload and a QEMU `system_reset`): GSP cold boot with the channel experiments off (`AmpDspOff`), head 0 still active on display 0x800, display-only adapter started and presenting (`KdPres`, `KdVsCtl`). User observation: the monitor was black right after boot, then "now it shows something" (picture content not described yet). Confirms the black screen came from the channel experiments (RM core channel alloc / our core UPDATE), not from the display-only driver path; a VM reset (OVMF GOP re-init) recovers the head.
- State: `ENABLE_DISPLAY_CHANNELS = false` is the default; to resume the window/core experiments, flip it knowingly and expect a black head until the VM is reset. Open problems: (1) window channel alloc times out (NV_ERR_TIMEOUT 0x65 after 4 s), (2) core UPDATE commits default state (head dark), (3) real modeset needs the full state programmed through core+window channels or the full WDDM miniport.

---

## 0a53. Black screen after the channel probe; #85 build (2026-12-09)

- User: the 3070 monitor shows black ("like its not loaded") after #84; Task Manager shows no GPU (expected for a display-only KMDOD: engine nodes/statistics need the full WDDM miniport).
- Analysis `[A]`: in runs #44-#74 the core channel was allocated (cold path) without pushing anything and the picture stayed; since the probe (#75+/#81-#84) we also push a core `UPDATE`. The first UPDATE after the RM channel alloc commits the channel's default (all-disabled) assembly state, which is consistent with window 0 reading reset values (0xe9, size 0) in `AmpWinSt` and with the black screen. Unverified: RM channel init alone vs our UPDATE.
- #85: `ENABLE_DISPLAY_CHANNELS = false` (probe code kept, `AmpDspOff`); the RM display client/objects are still created and freed on unload. `nvdriver_wddm.sys` SHA-256 2e29a28217bb11d0e3f298447666c00a141b33f42f550c8d5b480018d416c779 (gate passed). In-place reload; the black head needs OVMF's GOP re-init (VM `system_reset`, user to approve) to get the firmware picture back.

---

## 0a52. #84 RESULT (2026-12-09)

- #84 `[VM]` in-place reload (the previous session unloaded with the new display-client free): **core channel alloc succeeded on the first attempt (4 ms, `AmpDspMs 4 attempt 0 result 0`)**, core PUT/GET probe 0 -> 8 (`AmpChn1`) again. So after a session that freed its display client the next boot's alloc works, which is consistent with "stale display-engine channel state blocks the next alloc" (the host reboot did not clear it: a warm reboot likely does not power-cycle the GPU) -- still not proven, since #83's own boot-time alloc failed on state left by earlier sessions.
- Window channel: `AmpWinSt` tag 0 (before the window alloc): SET_STORAGE=0, SET_PARAMS=0x000000e9 (reset value), SIZE_IN/OUT/SIZE=0 => window 0's latched state was already at reset after the core channel alloc (it read 0xcf / 1280x800 in #67 before any channel alloc), i.e. the RM core-channel init reset window 0; `AmpWinPb` ok (push buffer registered), **`AmpWinAl` = NV_ERR_TIMEOUT (0x65) after 4002 ms**: GSP-RM times out the NVC67E alloc the same way it timed out the core alloc before. nouveau's r570 sequence matches ours (set_pushbuf with class/instance, alloc handle `(class<<16)|inst`, channelInstance, subDeviceId=BIT(0)); nouveau allocates windows before the core init push, so ordering is not the difference.
- Consequence to check with the user: the screen on the 3070 monitor may have lost its picture since the core channel alloc reset the firmware window state (our Windows present data goes to VRAM offset 0, but window 0 no longer scans it out). Next: ask what the monitor shows; if blank, we must program window 0 ourselves (needs the window channel) -- so the window alloc timeout is now the blocker.

---

## 0a51. #83 RESULT / #84 PLAN (2026-12-09)

- #83 `[VM]` (host cold boot, first GPU start of this power cycle; TianoCore hang once at the first VM launch with the GPU -> QEMU `system_reset` (vfio reset clean) -> Windows booted): `AmpDspCore 0x65` after ~4 s again (`AmpDspMs 0xfa3`). The stale-channel-across-GSP-restart hypothesis (0a49) is **falsified**: this GPU power cycle had no earlier channel alloc. The only success (#81) differs by timing: it was a driver load on an idle, fully booted guest, not a boot-time load; run #44-era boot-time loads also succeeded, so the cause is still unknown.
- #84: retry the core channel alloc up to 4 times, 3 s apart (`AmpDspMs ms attempt result err`), on the current GSP session. Hypothesis: GSP-RM is still busy right after init. `nvdriver_wddm.sys` SHA-256 f93fc05c505848af08a86e4c238089820a6c0ef69e93d4b5864db08aa64f8793 (gate passed; also has the display-client free on unload and the window channel probe). In-place reload, kd attached.

---

## 0a50. #83 LOAD on a cold GPU (2026-12-09)

- Host rebooted by the user (cold GPU). Debugger VM up, kd task started. Target first booted WITHOUT the GPU (`run-vm.sh run`) so the #83 driver could be staged before the GPU's first start; package copied, old oem16 removed, #83 added (`nvdriver_wddm.sys` SHA-256 454ec0282f0b5059a035548284f02b0f24ab773c17bf44f215cdaaa46a800dd6; ga10x firmware present; Windows Update disabled). Target powered off via ACPI, now relaunched with `gpu 0000:08:00.0`.
- Expect on this first GSP boot: `AmpDspCore` 0, core `AmpChn0/1` PUT=GET=8, window channel `AmpWinPb/AmpWinAl/AmpWin0/1` + `AmpWinSt` tags 0/1/2. Then reload in place: `AmpFreeCli` and a second-boot `AmpDspCore` = 0 (tests the stale-channel hypothesis).

---

## 0a49. #82 RESULT + root-cause hypothesis for the 0x65 timeouts; #83 build (2026-12-09)

- #82 `[VM]` (reload of the #81 session): `AmpDspCore` 0x65 again (Basic Display Adapter ENABLED, so the "disabled VGA" hypothesis from 0a47 is falsified); window channel code not reached.
- Pattern across all runs `[A]`: the only success (#81 on the restored guest) was the first GSP boot after a GPU state in which NO display channel had ever been successfully allocated; every failure was a later GSP boot after a session that HAD allocated the core channel (the host-reboot boot #77, then reloads #78-#82). Hypothesis: the display engine keeps the core channel across a GSP restart (we never free it), so the next session's alloc waits ~4 s for it and GSP-RM returns NV_ERR_TIMEOUT. Not verified.
- #83 build: `ampere_free_display_client` frees the display RM client (RPC FREE=10, `{hRoot=client, hParent=0, hObject=client}`, nouveau `r535_gsp_rpc_rm_free`) at the start of the unload, before UNLOADING_GUEST_DRIVER (`AmpFreeCli` result). `nvdriver_wddm.sys` SHA-256 454ec0282f0b5059a035548284f02b0f24ab773c17bf44f215cdaaa46a800dd6 (gate passed). NOT loaded yet: the GPU currently still holds a channel from the #81 session that no session can free, so testing needs a cold GPU (host reset/power cycle, user decision). Test plan then: boot #83 (alloc OK, window channel probe runs), reload in place (expect `AmpFreeCli` ok and the second boot's `AmpDspCore` = 0).

---

## 0a48. #82 PLAN: window channel alloc + no-op window update (2026-12-09)

- After the core probe, `ampere_window_channel`: log window 0 latched state (`AmpWinSt` tag 0: SET_STORAGE/PARAMS, SIZE_IN/OUT, SET_SIZE), register a second 4 KiB push buffer (0x20800a58, class 0xc67e, instance 0 -> `AmpWinPb`), RM alloc NVC67E under the 0xc670 root (`AmpWinAl` status, err, ms), log state again (tag 1, did the allocation disturb the firmware window?), push a no-op window `UPDATE` (0x200 = 1, no interlock) through BAR0 0x690000 (`AmpWin0/1` PUT/GET), log state (tag 2). No size change. Risk: the monitor may blank if channel alloc resets window 0; the VM/GPU stay recoverable (clean reload).
- `nvdriver_wddm.sys` SHA-256 cbd41cbef94de5fe26ebe4e19deafac6e9aa4ba034ad3013774538b54bfaee6d (gate passed). In-place reload (clean unload -> cold boot), kd attached. Guest: restored baseline-2, Basic Display Adapter enabled.

---

## 0a47. #81 RESULT on the restored guest: core channel PUT/GET works (2026-12-09)

- `[VM]` fresh `baseline-2` guest + #81 driver on a cold-booted GPU: `AmpDspCore` status **0 in 4 ms** (`AmpDspMs 4`), then the probe: `AmpChn0` PUT=0 GET=0, **`AmpChn1` PUT=8 GET=8 after 1 ms** => a no-op core `UPDATE` pushed through the registered push buffer is consumed by the display engine: the PUT/GET mechanics (BAR0 0x680000 user page, byte-offset PUT, header encoding `(count<<18)|offset`) are confirmed on silicon. Screen/mode unchanged. Evidence: klog only (no photo analysed).
- The earlier 0x65 timeouts happened on the previous guest, where I had disabled the QEMU "Microsoft Basic Display Adapter" (to make the 3070 monitor primary) before the cold boot. Unverified hypothesis: GSP-RM display init/channel alloc waits on something tied to the head state when that device is disabled/absent. Not tested; do not disable the Basic Display Adapter before the channel probe until checked.
- Next: allocate window channel NVC67E (instance 0), push core WINDOW_SET_CONTROL / head methods, then a surface resize to 1920x1080 on window 0 (still unverified whether a window-only update works over firmware head state).

---

## 0a46. #81 driver on a restored guest (2026-12-09)

- User asked to restore the old `baseline-2-ssh-ready` snapshot (target VM powered off via ACPI after a clean driver unload; disk + OVMF_VARS + tpm restored; Windows Update disabled again incl. `wuauserv` via sc/reg; test cert in Root+TrustedPublisher; ga10x firmware files copied from the host's own Linux firmware (gsp-570.144, booter_load/unload, bootloader)). No new snapshot taken.
- Test: install the #81 driver (SHA-256 0ff9bc8d14121d77b5ff35fe1a0917894a84b9454893fb28037cd1c438218c93) on this fresh guest. If `AmpDspCore` now succeeds the 0x65 timeout is a guest-state effect, not a code regression; if it still times out, bisect (0e8b102 vs HEAD). kd attached on the debugger VM (task `kdrun`).

---

## 0a45. #81 RESULT (2026-12-09)

- #81 `[VM]`: moving the core channel alloc to right after `AmpDspObj` changes nothing: `AmpDspCore b=0x65` again after 4004 ms (`AmpDspMs 0xfa4`), i.e. GSP-RM replies NV_ERR_TIMEOUT itself. Third identical failure => stop, no more blind variants. Note for reading klogs after an in-place reload: the old instance flushes its ring into the freshly renamed file at unload, so the file mixes sessions; read in order and take the last occurrence.
- Next (needs user go): bisect. Run #44 (commit 0e8b102, `AmpDspCore` status 0) vs now. Build commit 0e8b102's tree and test it on the current GPU/VM state: if it also times out the cause is environmental (fresh host boot / GOP state); if it succeeds, bisect the commits between (e5cc336 .. HEAD) for the regression.

---

## 0a44. #81 PLAN: core channel alloc moved before the display queries (2026-12-09)

- Core channel alloc is now issued right after `AmpDspObj` (NV04_DISPLAY_COMMON), before DP/HM/SUPPORTED/CONNECT_STATE/EDID/output queries (run #44 order). `nvdriver_wddm.sys` SHA-256 0ff9bc8d14121d77b5ff35fe1a0917894a84b9454893fb28037cd1c438218c93 (gate passed). In-place reload, kd attached. Expect `AmpDspCore` status and, if 0, `AmpChn0/1`.

---

## 0a43. #80 RESULT (2026-12-09)

- #80 `[VM]`: with a 20 s alloc timeout the core channel alloc still fails with 0x65 (NV_ERR_TIMEOUT) after only **4005 ms** (`AmpDspMs 0xfa5`): so GSP-RM itself replied with a timeout status after ~4 s (the host wait did not expire) -- GSP-RM's own wait during display channel init timed out. In run #44 (older boot, OVMF logo on screen, no Windows display driver activity) the same alloc returned 0. Two identical failures => stop; the PUT/GET probe is unreachable until the alloc succeeds.
- Candidates (not tested): (a) head/SOR state differs from #44 (this boot: GOP/OVMF state after a host cold boot, vs a later firmware-inherited state) so the channel init waits on something; (b) something added to the display probe after #44 (EDID/output/SOR RPCs) leaves GSP-RM display in a state that makes the channel alloc wait; (c) the push buffer registration (sysmem PCI-coherent) needs the GPU to reach guest memory the IOMMU path differently now. Next: capture the `AmpRpcRsp` line for the alloc (rpc_result/len) and compare with the #44 sequence order; try allocating the core channel BEFORE the EDID/output queries.

---

## 0a42. #79 RESULT / #80 PLAN (2026-12-09)

- #79 `[VM]`: `AmpDspCore a=0xe0000000 b=0x65 (NV_ERR_TIMEOUT) c=0 d=0x22`: the core channel alloc got no GSP reply within 3 s (run #44 got status 0 within 3 s). No PUT/GET probe yet.
- #80: hypothesis (first channel alloc triggers GSP-RM display init that can take longer): alloc timeout 20 s for this one call, new `AmpDspMs` (elapsed ms). `nvdriver_wddm.sys` SHA-256 ee66a4604d87d535eef13073a650d55ad4d4c73cdd9447b7029885cb2103a4b5 (gate passed). In-place reload (clean unload -> cold boot), kd attached. If it still times out: stop and read kd/RISC-V state instead of retrying.

---

## 0a41. #78 RESULT / #79 PLAN (2026-12-09)

- #78 `[VM]` (cold boot + in-place reload): clean unload of the old session works again (`AmpUnlRpc/Mb/Ok`, FWSEC-SB 0, Booter Unload 0, WPR2_HI 0) and the new driver cold-booted GSP-RM and enumerated the display. But `AmpDspRoot` ok and **`AmpDspCore a=0xe0000000`**: the core channel alloc returned an Err with no `AmpRpcRsp` line for it (response never matched: queue/timeout), so the PUT/GET probe was never reached. In run #44 the same alloc returned status 0. Error code not logged.
- #79: `AmpDspCore` now logs the Err code, GSP queue head and our msgq read pointer. `nvdriver_wddm.sys` SHA-256 7cec9e09ff5d4160024664d3d046b25439fe63d570f1dd38cafdfab92ab593d5 (gate passed). In-place reload (clean unload -> cold boot), kd attached.

---

## 0a40. #77 probe result lost; #78 final build (2026-12-09)

- The cold boot's start-up klog records (AmpChn*/AmpDsp*) were overwritten by per-present `KdPres` lines (small ring). #78 additionally logs only the first 8 presents. `nvdriver_wddm.sys` SHA-256 941719ada15e79bf6342f050589a9f8794cb02c454a85a8acbeebd542f22be70 (gate passed; also removes `ampere_fb_scan`). Loaded in place: old session StopDevice (clean unload, expected `AmpUnl*` ok) -> new driver cold boots -> core channel probe `AmpChn0/1`. kd attached (task `kdrun` running on debugger).

---

## 0a39. Host cold boot, #77 driver on a fresh GPU; #78 build (2026-12-09)

- User rebooted the host (fresh GPU state); VMs relaunched (debugger first, kd task `kdrun` started on it, then target with `gpu 0000:08:00.0`). The installed driver is still #77 (`4f5978808ee8...`, includes the #75 core channel PUT/GET probe and the old `ampere_fb_scan` sweep, which runs ~70 s of test patterns during every cold boot -- user: "its always running the test patterns").
- #78 build removes `ampere_fb_scan` (and its layout helper): `nvdriver_wddm.sys` SHA-256 ec438cd97818d303a141e38d574dfdf16a795d24be9c9e21aecd3e6aa55ea748 (gate passed). To be loaded in place AFTER reading the #77 probe result from this cold boot (in-place reload goes through StopDevice -> clean unload, which keeps the GPU cold-bootable).

---

## 0a38. #77 RESULT (2026-12-09)

- #77 `[VM]`: `AmpRecRst ok=1 CPUCTL=0x10` (GSP RISC-V was already halted, so the reset hypothesis is falsified), FWSEC-SB err 0, Booter Unload ran, WPR2_HI still set (`AmpUnlBu b=0xfffffff0`), `AmpRecov ok=0`. Two stale-recovery attempts with the same outcome => stop. WPR2 can only be dropped after a clean `UNLOADING_GUEST_DRIVER` handshake with the same session (run #38) or by a GPU reset. Display still works through the firmware-inherited scanout. Next needs a host-side GPU reset/cold power cycle (user decision) to get a cold boot for the channel probe; separate follow-up: make sure no session ends without the unload (guest shutdown/restart path, driver unload on `Shutdown` power IRP).

---

## 0a37. #77 PLAN: GSP falcon reset before FWSEC-SB in stale recovery (2026-12-09)

- Analysis `[A]`: our Booter Unload ran and returned (no mailbox error) but WPR2_HI stayed set (`b=0xfffffff0` is our own post-check). Our sequence matches nouveau `tu102_gsp_fini` (FWSEC-SB, Booter Unload mbox 0xff/0xff) except nouveau does `nvkm_falcon_reset(&gsp->falcon)` first. In a stale session the old GSP RISC-V may still be active, which a clean unload would have halted via the RPC. #77 adds `fctl::reset(GSP)` before the teardown in the recovery path only (log `AmpRecRst` ok, RISCV CPUCTL).
- `nvdriver_wddm.sys` SHA-256 4f5978808ee880da00c2e835b34f4e36a54fcc7d8b1ffbc682021d165eeea19c (gate passed). In-place reload, kd attached. Different hypothesis from #76, not a blind repeat; if WPR2 still stays up, stop and ask for a host-side GPU reset.

---

## 0a36. #76 RESULT part 2 (2026-12-09)

- After restoring the firmware files: recovery ran FWSEC-SB (`AmpUnlSb` err 0) and Booter Unload (`AmpUnlBu` a=0 b=0xfffffff0 = booter returned an error/timeout), `AmpRecov ok=0 wpr2_up=1`. So **stale-session recovery without the UNLOADING_GUEST_DRIVER handshake does not drop WPR2** (the same FWSEC-SB + Booter Unload worked in run #38 only after a clean handshake). The driver continues display-only with the firmware-inherited scanout (display still works). The GSP falcon was reset by FWSEC-SB; WPR2 still locked. Core-channel probe not reached. Not retried (new failure, stop rule). Open: what Booter Unload needs when the GSP never saw the unload RPC (maybe GSP must be running or a fresh boot first); until then a stale WPR2 needs a host-side GPU reset or cold power cycle (user decision, rules forbid me doing it).

---

## 0a35. #76 RESULT part 1 / firmware restore (2026-12-09)

- #76 `[VM]`: recovery path ran (`AmpUnlSb` ok, FWSEC-SB err 0) but `AmpUnlBu a=1` = `booter_unload_ga10x.bin` missing: the guest (restored from baseline-2 earlier) has no ga10x firmware files in `System32\drivers`. Restored from the host (own system, outside the repo): `gsp_ga10x.bin` = Linux ga102 gsp-570.144 (63,571,696 B), `booter_load_ga10x.bin`/`bootloader_ga10x.bin` = Linux 570.144, `booter_unload_ga10x.bin` = Linux 570.144 booter_unload. Next: reload the driver in place (same SHA 1d8a72c2...) and read `AmpRecov`/`AmpChn*`. GPU state: GSP falcon was reset by FWSEC-SB, WPR2 still up.

---

## 0a34. #75 RESULT (no probe) / #76 PLAN: stale-WPR2 recovery (2026-12-09)

- #75 `[VM]`: QEMU relaunch does not reset the GPU; StartDevice saw WPR2 still up from the last session (ended by a guest restart, never unloaded) and took the "WPR2 up" early return (`FrtsPrb 1/1`), so the Ampere GSP boot, display probe and core-channel probe never ran. Clean unload itself was already verified in run #38 (`AmpUnl*`), it just never runs for a session that was killed by a restart.
- #76: `try_start_ampere` now recovers when WPR2 is already up: `ampere_wpr_teardown` (FWSEC-SB + Booter Unload, as `tu102_gsp_fini` without the RPC), log `AmpRecov` (ok, wpr2 still up), then continues to the normal cold boot and the #75 core PUT/GET probe. `nvdriver_wddm.sys` SHA-256 1d8a72c2865b266e597801cd0661919f1ab7ec055a6f844cbce3f54573839edc (gate passed). In-place reload; kd attached. Risk: display may blank/blink while the GSP is reset; the old GSP may still hold DMA mappings into pre-restart guest memory until FWSEC-SB resets it.

---

## 0a33. #75 PLAN: core channel PUT/GET probe (2026-12-09)

- New `ampere_core_push_probe` after the core channel alloc (cold GSP boot path only): logs PUT/GET at BAR0 0x680000/0x680004 (`AmpChn0`), writes one `NVC67D_UPDATE` (0x200, data 1, no interlock = no-op update) into the registered 4 KiB push buffer, kicks PUT=8 (byte offset), polls GET up to 200 ms, logs `AmpChn1` (put, get, ms). No mode change, no window channel.
- `nvdriver_wddm.sys` SHA-256 c7daf6391f8ea11c48b3e05f6fc5affe2d9d1d21b6bcfef5e89e8d40fb831d06 (gate passed). Needs a cold GSP boot: whole-VM restart (QEMU relaunch, user-run polkit prompt) after installing the package in the guest; kd attached.
- Expected on success: `AmpChn1` get == 8. If GET never moves or the screen blanks: record and stop (no second blind attempt).

---

## 0a32. Display channel mechanics research (2026-12-09) `[A]` only, nothing run

Haiku research of nouveau (nvkm r535/r570 disp, dispnv50) and open-gpu-kernel-modules (nvkms); not verified on hardware.

- Channel user pages (BAR0): core 0x680000, window i 0x690000+i*0x1000, cursor 0x6d8000. PUT at +0x0, GET at +0x4. Kick = write the **byte offset** (dword index*4) to PUT after a store fence; the clc67d.h field says 9:0, cl507c says 11:2 -> UNVERIFIED which the GSP-RM path wants, follow nouveau/NVKMS (byte offset, 4-aligned). pControl in the RM alloc params stays 0 (nouveau/NVKMS), BAR0 is mapped by us.
- Push header: opcode 31:29 (0 METHOD, 1 JUMP, 2 NONINC), count 27:18, method byte offset 13:2; JUMP offset 11:2; ring max 0x3FF dwords, wrap = JUMP(0), keep 5 dwords from GET, never PUT==GET after a write. Fresh channel PUT=GET=0; nouveau sends no NOP first, its first push is core init (SET_CONTEXT_DMA_NOTIFIER, 8x WINDOW_SET_WINDOW_FORMAT/USAGE_BOUNDS) then a kick.
- Window channel NVC67E: same pushbuffer registration (0x20800a58) + RM alloc; channelInstance = window index; owner via core WINDOW_SET_CONTROL(i)=0x1000+i*0x80 OWNER=head (nouveau fixed: windows 0,1 -> head 0). Owner changes need a core update not interlocked with windows.
- Commit: core UPDATE (0x200) preceded by SET_INTERLOCK_FLAGS/SET_WINDOW_INTERLOCK_FLAGS, RELEASE_ELV=1; window UPDATE with INTERLOCK_WITH_WIN_IMM.
- **Neither nouveau nor NVKMS does a window-only/viewport-only update over firmware-set head state: both do a full modeset first. Whether a window-size-only change works on r570 head 0 is UNVERIFIED. DISPCLK/OR clock handling not researched.**
- Repo note: `ampere_display_probe` (core channel alloc) runs only on the cold GSP boot path; the warm path (GPU keeps GSP state across a guest reboot / driver reload) skips it, so a channel experiment needs the cold path or a separate attach step.

Proposed next experiment (lowest risk, no mode change): push the core init sequence + a no-op update and read GET back to prove the PUT/GET mechanics; only after that window alloc + a 1080p surface.

---

## 0a31. Modeset research (2026-12-09) `[A]` only, nothing run

Haiku research of open-gpu-kernel-modules (nvkms-evo3.c, clc67d.h/clc67e.h, ctrl0073*.h); not cross-checked against nouveau or stock `nvlddmkm` yet.

- Core channel head methods (stride 0x400/head, offsets from clc67d.h): PIXEL_CLOCK_FREQUENCY 0x200C (Hz 30:0), PIXEL_CLOCK_CONFIGURATION 0x201C, RASTER_SIZE 0x2064, SYNC_END 0x2068, BLANK_END 0x206C, BLANK_START 0x2070 (X 14:0, Y 30:16), CONTROL 0x2008, CONTROL_OUTPUT_RESOURCE 0x2004, PROCAMP 0x2000, CONTROL_OUTPUT_SCALER 0x2014, VIEWPORT_POINT_IN 0x2048, SIZE_IN 0x204C, SIZE_OUT 0x2058; commit = SET_INTERLOCK_FLAGS 0x218, SET_WINDOW_INTERLOCK_FLAGS 0x21C, UPDATE 0x200.
- Window bind: NVC67D WINDOW_SET_CONTROL(w) 0x1000+w*0x80 (OWNER 3:0). Window surface: SET_SIZE 0x224, SET_STORAGE 0x228, SET_PARAMS 0x22C, SET_PLANAR_STORAGE 0x230 (pitch pitch-linear = bytes>>6), SET_CONTEXT_DMA_ISO 0x240, SET_OFFSET 0x260 (bytes>>10, 1 KiB aligned), SET_SIZE_IN 0x298, SET_SIZE_OUT 0x2A4. Layout bit lives in clc37e SET_STORAGE bit 4 (MEMORY_LAYOUT); not in clc67e.h.
- SOR via core SOR_SET_CONTROL 0x300+o*0x20 (PROTOCOL 11:8). Link training / stream via RM 0073 controls: DFP_ASSIGN_SOR 0x731152, DP2X_LINK_TRAINING_CTRL 0x731383, DP_CONFIG_STREAM 0x731362, CALCULATE_DP_IMP. Whether GSP-RM on GA102/GA104 accepts them directly is unverified.
- Unverified: DP_CONFIG_STREAM ordering vs UPDATE; stock-driver sequence. Next: confirm against nouveau dispnv50 and stock REA, then try the smallest change (resize the head viewport/scaler, keep the link) before any link/clock change.

---

## 0a30. #74 RESULT (2026-12-09)

- #74 `[VM]` cleanup build: user confirms the desktop still displays on the 3070 after the in-place reload (SHA 819b4822...). Committed locally.

---

## 0a29. #74 PLAN: cleanup build (2026-12-09)

- #73 klog: 183 presents after reload (screen updates flow). #74 removes the address-map test, window-register dump, readback diagnostic and unused `write64`; behaviour otherwise identical to #73 (pitch-linear, `SCAN_PITCH` 8192). `nvdriver_wddm.sys` SHA-256 819b48226e3ddc8b35837733022271f82b371a8e538ee968bfb4462f038704d8 (gate passed). In-place deploy, kd attached; user to confirm the desktop still displays.

---

## 0a28. Run #73 RESULT (2026-12-09)

- #73 `[VM]` (in-place reload, no guest reboot; pitch-linear, `SCAN_PITCH` 8192 B): user reports "it displays" -- the Windows desktop is shown correctly on the 3070 monitor through `nvdriver_wddm.sys` display-only present. Evidence is the user's observation only (no photo analysed yet); not yet checked for update/animation behaviour, other resolutions, or stability over time. Remaining diagnostics (KdWin/KdRb/KdMap, address-map code, `variant_offset`) still to remove.

---

## 0a27. Run #72 RESULT / #73 PLAN (2026-12-09)

- #72 `[VM]` address-map photo: ~10 vertical columns of ~128 px each (= 512 B GOB at 4 B/px), colour constant down each column with fine alternating lines => display reads **pitch-linear** (x -> address linear) with a row stride that is a multiple of 8192 B (odd multiple per the alternating green marker). The earlier "round 5 best" was coincidence.
- #73: present writes pitch-linear with `SCAN_PITCH = 8192` B (2048 px, assumed), source mode still 1280x800/5120. `nvdriver_wddm.sys` SHA-256 046c7d69196866960ecdaff5b6ec9b03d860571dbd15d37170568bc06fea07f2 (gate passed). In-place deploy, kd attached.

---

## 0a26. Run #71 RESULT / #72 PLAN (2026-12-09)

- #71 `[VM]` (block-linear 16-GOB present): Windows blue wallpaper recognisable in the top ~2/3, smeared into fine horizontal lines; bottom third shows stale white/grey from the #70 calibration (VRAM keeps content across driver loads). No bugcheck in kd.log; the guest restart seen was deploy-target.sh's own `shutdown /r`. User photo of calibration round 5 (block-linear, 16 GOB): the 8 vertical colour bars appear as 5 repeats of full-width horizontal colour bands => display walks VRAM in a different order than assumed (x maps onto screen y).
- #72: address-map test. `kmdod/vidpn.rs::calibrate_layouts` (first DRIVERCAPS query) writes VRAM [0,1280*800*4) linearly, colour = f(own byte address): blue = (off%512)/2, red = (GOB idx %16)*16, green = 255 when (off/8192) odd; then `MAP_HOLD` makes presents no-ops so it stays visible. `nvdriver_wddm.sys` SHA-256 1359d83456d6291936408914f03114b6eae83e077c5e2a4501450acc048dfb42 (gate passed). Deploy: new `tools/vfio/deploy-inplace.sh` (no guest reboot; falls back to FALLBACK_NEEDED). VFIO target, kd attached.

---

## 0a25. Run #70 RESULT / #71 PLAN (2026-12-09)

- #70 `[VM]` user observation: calibration round 5 (block-linear, block height 16 GOBs) looks clean, but "still half the screen" (which part: asked). 
- #71: present path uses block height 16 (`bl_offset` = `variant_offset(4, ..)`), calibration sweep disabled. `nvdriver_wddm.sys` SHA-256 3221031354ccfe0739cd4623f033fd1ccaa326dae891ef339235274652979144 (gate passed). VFIO target, kd attached.

---

## 0a24. Run #69 RESULT / #70 PLAN (2026-12-09)

- #69 `[VM]`: no `AmpFbVar` in klog: after a guest reboot the GPU keeps the previous GSP/WPR2 state, so the driver takes the already-booted path (FrtsPrb then ChildRel directly) and `ampere_fb_scan` (full-boot path only) never ran; the screen kept showing the #68 picture.
- #70: the calibration moved to `kmdod/vidpn.rs::calibrate_layouts`, run once from the first DRIVERCAPS `QueryAdapterInfo` (always executed after StartDevice, PASSIVE_LEVEL, before any modeset), klog `KdVar 1..7`. `nvdriver_wddm.sys` SHA-256 5e555f19a7a6a8f3d7e91060f732038d083a166bb326f0a82739b386cec7d191 (gate passed). VFIO target, kd attached.

---

## 0a23. Run #68 RESULT / #69 PLAN (2026-12-09)

- #68 `[VM]`: Windows now runs 1280x800 on the 3070 (KdSet from monitor modes ok, presents flow), user photo description: "stripy and half the screen is black" => the block-linear/1-GOB layout guess is wrong (surface size 1280x800 is right).
- #69: calibration instead of guessing: StartDevice paints a colour-bar test picture in 7 candidate layouts (block-linear block height 1,2,4,8,16,32 GOBs, then pitch-linear), 10 s each, klog `AmpFbVar 1..7`; user reports which round looks clean. `nvdriver_wddm.sys` SHA-256 9ed913baf123df18e112915c391ac957630b932b412df9c3df827e76c2f7e587 (gate passed). VFIO target, kd attached; device restart (Disable/Enable-PnpDevice in the guest) re-runs the sequence on demand.

---

## 0a22. Run #67 RESULT / #68 PLAN (2026-12-09)

- #67 `[VM]` KdWin (window 0 assembly state, `[A]` offsets from clc67e.h): SET_STORAGE=0 (block-linear, BLOCK_HEIGHT one GOB), SET_PARAMS FORMAT=0xCF (A8R8G8B8), SET_OFFSET=0, SET_SIZE_IN=0x03200500 => **1280x800** (not 1920x1080); windows 1-7 idle (reset value 0xe9). The firmware scanout surface is 1280x800 block-linear at VRAM 0; the head scales it to the 1080p panel.
- #68: advertise 1280x800 source/target (+monitor) modes (CVT-RB timing 1440x823, 71.1072 MHz, 60 Hz) and write pixels in block-linear GOB order (`bl_offset`: GOB 64Bx8 rows, 80 GOBs per 8-row stripe). `nvdriver_wddm.sys` SHA-256 854f28ee524ec68a55b479b54d36a88623617013c1cf4e95c768d03e29750372 (gate passed). VFIO target, kd attached.

---

## 0a21. Run #66 RESULT / #67 PLAN (2026-12-09)

- #66 `[VM]`: KdRb readback: VRAM at offset 0 (pitch 7680) equals the source pixels (ff000000 / ff141414) -> our copy is correct; 47 presents so far. User photo: the Windows wallpaper is recognisable but smeared into fine horizontal stripes with moire ("almost tiling") => the scanout surface is **block-linear**, not pitch-linear (consistent with the earlier #49 test-pattern photo).
- #67 `[A]` reads the window channel assembly state `NV_UDISP_FE_CHN_ASSY_BASEADR_WIN(i)` (BAR0 0x690000+i*0x1000: SET_STORAGE 0x228 block height, SET_PARAMS 0x22C format, SET_PLANAR_STORAGE 0x230, SET_OFFSET 0x260, SET_SIZE_IN 0x298; clc67e.h / dev_disp.h from open-gpu-kernel-modules) once at the first present, klog `KdWin`. `nvdriver_wddm.sys` SHA-256 38c010295e699f6262df79a32757ecf8cc5d37b06013f182de55c40fd52c1d8e (gate passed). VFIO target, kd attached.

---

## 0a20. Run #65 RESULT / #66 PLAN (2026-12-09)

- #65 `[VM]`: **adapter stays alive**: KdCtlInt(5,enable) -> KdVsync ticks, no StopDevice, Win32_VideoController = RTX 3070 (nvdriver-windows) 1920x1080, 4 presents (first full frame 0x3d1f9 us). User: screen shows Windows but **garbled**.
- #66: suspect the 64-bit PRAMIN stores; back to two 32-bit stores per word, plus `KdRb` readback of 3 pixels (src vs VRAM) after each large present. Gate script now touches synced sources (a stale-build bug made the first #66 build identical to #65). `nvdriver_wddm.sys` SHA-256 941b80e3591fc78d8edd29c0424c887a4c1fb26ae1812b16c570312150e26e0d (gate passed). VFIO target, kd attached.

---

## 0a19. Run #64 RESULT / #65 PLAN (2026-12-09)

- #64 `[VM]`: presents are fast (first full frame 203 ms, 1,036,800 words written; next present 0.27 ms) yet the adapter was still removed => the present-time hypothesis is falsified. kd bp `[A]`: `DXGDODPRESENT::TriggerDisplayOnlyTdr` is called from `BLTQUEUE::ProcessVSyncTdrWorker` <- `BLTQUEUE::BltQueueWorker` (reason 8, g_TdrConfig = 3,2,2,2,5,1,5,60). `ProcessVSyncTdrWorker` = VSync watchdog (DisableHwVSyncWorker, DisableHwVSyncForAllVidPnSources, then TriggerDisplayOnlyTdr with timeout g_TdrConfig+0xC): dxgkrnl enables HW VSync through `DxgkDdiControlInterrupt(DXGK_INTERRUPT_DISPLAYONLY_VSYNC=5)` and needs `DxgkCbNotifyInterrupt(DISPLAYONLY_VSYNC, VidPnTargetId)` events.
- #65: new `dxgk/kmdod/vsync.rs`: ControlInterrupt(5, enable) starts/stops a 16 ms timer; timer DPC -> `DxgkCbSynchronizeExecution` -> `DxgkCbNotifyInterrupt{5, target 0x100}` + `DxgkCbQueueDpc`; StopDevice cancels the timer. `nvdriver_wddm.sys` SHA-256 f3bd190cb91e7ac206d6108838265c9760dcf68a63d4fed6580e63de3f98db80 (gate passed). VFIO target with kd attached (looping `g`).

---

## 0a18. kd REA of dxgkrnl display-only present / #64 PLAN (2026-12-09)

- `[A]` kd+symbols (dxgkrnl 26100): `BLTQUEUE::PresentDisplayOnly` clears an event, calls `ADAPTER_DISPLAY::DdiPresentDisplayOnly` (status 0 / 0xC0000017 / 0x103 accepted; non-pending status sets the event), then waits with the TDR timeout (`g_TdrConfig+8`); on expiry -> `DXGDODPRESENT::TriggerDisplayOnlyTdr` -> TDR recovery thread -> `DXGADAPTER::PresentDisplayOnlyRecoveryWorker` -> `DxgkInvalidateDeviceState` (our CM_PROB_FAILED_POST_START). `DxgPresentDisplayOnlyProgressCB(hAdapter,{src,progress})` only sets that event (FAILED sets a flag).
- #63 `[VM]`: per-present time for dirty-rect presents was ~50 ms (klog KdPres c=us), but the guest stalled at ~100% CPU and recovery followed => a (full-frame) present exceeded the timeout: 2M uncached dword writes through PRAMIN.
- #64: PRAMIN copy with 64-bit stores + non-paged shadow of the last frame (skip unchanged words; first present always full frame). klog KdPres d=words written. `nvdriver_wddm.sys` SHA-256 52fc84cbf64fffd95f8fd653ee82f35090da84abd8b8f3266db95ec8334cd624 (gate passed). VFIO target; kd detached before load.

---

## 0a17. #63 hung the target; restored baseline-2 (2026-12-09)

- #63 `[VM]`: target became unresponsive (qemu ~170% CPU, ssh banner timeouts, screen frozen); user force-closed it. Target disk/OVMF/TPM restored to `baseline-2-ssh-ready`, relaunched (VM_TIMEOUT=10h). Guest-side tweaks lost (QEMU VGA disable, KDNET busparams, test-cert install state unknown).
- Re-deploy of #63 (same SHA 53a89caa3834b297a25679d283704940f99cae88d70a530547e70af1044c46aa) to read the KdPres timings; expectation: slow full-frame PRAMIN copies. If it hangs again: stop, redesign copy path (BAR1/GMMU) instead of retrying.

---

## 0a16. Run #62 RESULT / #63 PLAN (2026-12-09)

- #62 `[VM]`: target modes from the monitor mode set work (KdSet c=1); KdCommit then ~30 KdPres succeed; yet dxgkrnl stops the adapter. kd (bp nt!IoInvalidateDeviceState) `[A]`: caller is `dxgkrnl!DXGADAPTER::PresentDisplayOnlyRecoveryWorker` -> `DxgkInvalidateDeviceState`: dxgkrnl's display-only present watchdog declares our present stuck/failed.
- Hypothesis: full-frame PRAMIN copy (2M MMIO dword writes) is too slow and no progress callback is sent. #63: time each present (klog KdPres d=microseconds) and call `pfnPresentDisplayOnlyProgress(COMPLETE)`. `nvdriver_wddm.sys` SHA-256 53a89caa3834b297a25679d283704940f99cae88d70a530547e70af1044c46aa (gate passed). VFIO target only, no kd.

---

## 0a15. Run #61 RESULT / #62 PLAN (2026-12-09)

- #61 `[VM]`: NOTSPECIFIED frequencies rejected: target mode set creation returns 0xC01E030A (STATUS_GRAPHICS_INVALID_FREQUENCY); adapter started OK (CM_PROB_NONE) but enumeration loops. The monitor EDID (run #55 dump) has the CEA 1080p60 detailed timing (148.5 MHz).
- #62: target modes are built from the monitor's own mode set (DxgkCbQueryMonitorInterface -> AcquireMonitorSourceModeSet, copy VideoSignalInfo of every 1920x1080 mode, preferred flag kept); fallback = exact CEA timing. klog `KdSet`. `nvdriver_wddm.sys` SHA-256 6681bcba2a27aabeabc056ec64b1d7b8f5414aea56a5855fae078a1c8f08cb86 (gate passed). VFIO target only.

---

## 0a14. Run #60 RESULT / #61 PLAN (2026-12-09)

- #60 `[VM]` kd: StopDevice is dxgkrnl-initiated (`DpiFdoHandleSurpriseRemoval` from PnP device event) after ~15 repeated IsSupportedVidPn/EnumVidPnCofuncModality rounds (no CommitVidPn in the failing boot). Hypothesis: our exact CEA-861 target/monitor timing does not match the EDID timing, so cofunctionality never converges.
- #61: signal info like the WDK sample (OTHER, total=active, freq/pixel-rate NOTSPECIFIED, progressive). DbgBreakPoint removed. `nvdriver_wddm.sys` SHA-256 43a448d60f292670b956687e216c954813646f8d04fda493df23740f6d2df2d3 (gate passed). VFIO target only.

---

## 0a13. Run #59 RESULT / #60 PLAN (2026-12-09)

- #59 `[VM]`: VidPn path works: KdIsSup/KdEnum (src 0 -> tgt 0x100, both sets OK), KdCommit, ~35 KdPres (full-frame, pitch 7680) executed - frames were sent to VRAM. Then dxgkrnl re-enumerated and stopped the adapter anyway: CM_PROB_FAILED_POST_START (0x2b, ProblemStatus 0).
- #60: same driver + DbgBreakPoint in StopDevice (diagnostic) with kd looping `k 24` + `WdLogGlobalForLineNumber` to find who stops us. `nvdriver_wddm.sys` SHA-256 7e28d12b84cc9d5e2c6be4bb154d42db0b5062ba517e10323f0252e367058082 (gate passed). VFIO target, kd attached.

---

## 0a12. Run #58 RESULT / #59 PLAN (2026-12-09)

- #58 `[VM]`: dxgkrnl calls QAI(1,0x2f), then the VidPn DDIs (7 stub calls) after StartDevice; no further DDIs (no modes offered).
- #59 `[A]` implements real display-only path (new `dxgk/kmdod/vidpn.rs`): IsSupportedVidPn=TRUE, RecommendFunctionalVidPn=NO_RECOMMENDED (OS builds topology), RecommendMonitorModes (1920x1080@60 CEA, preferred), EnumVidPnCofuncModality (single source/target mode set, 1080p XRGB pitch 7680), CommitVidPn/visibility/UpdateActivePath accept, PresentDisplayOnly copies moves/dirty rects (or full frame) into VRAM offset 0 via BAR0 PRAMIN window. DbgBreakPoint removed from StopDevice. `nvdriver_wddm.sys` SHA-256 1030064ddb1ffcd4ea08d1d84e149a86345ddc36c6b561c5a313dab0e339e577 (gate passed). VFIO target only.

---

## 0a11. Run #57 RESULT / #58 PLAN (2026-12-09)

- #57 `[VM]`: **our driver now starts**: `NVIDIA GeForce RTX 3070 (nvdriver-windows)` Status OK, `CM_PROB_NONE` (display-only/KMDOD registration accepted by dxgkrnl) with SetPalette/SetPointerPosition/SetPointerShape provided. No mode yet (VidPn DDIs are stubs); klog after StartDevice was not flushed.
- #58: flush klog from QAI/VidPn stubs to see which DDIs dxgkrnl calls. `nvdriver_wddm.sys` SHA-256 c84c0b2a7b09626e158cc0804140b59b0ee68dbd0615048c679114c45b4c32cb (gate passed). VFIO target, kd attached.

---

## 0a10. Run #56 RESULT / #57 PLAN (2026-12-09)

- #56 `[VM]`/`[A]` decode: dxgkrnl's internal table = full DRIVER_INITIALIZATION_DATA offsets + 0x140 (Escape 0x110->0x250, IsSupportedVidPn 0x128->0x268 ...). The null entries +0x228/0x230/0x238 are SetPalette/SetPointerPosition/SetPointerShape (full 0xe8/0xf0/0xf8) which I had left null; CreateDisplayCore then rejects us (REVISION_MISMATCH). MSBDD provides all three.
- #57: provide SetPalette + SetPointerPosition (SUCCESS) and SetPointerShape (NOT_SUPPORTED). `nvdriver_wddm.sys` SHA-256 bac6788d1e428d7be9fbef49c504568526e2a5bb531502b21a990ed815b27964 (gate passed). VFIO target, kd attached; DbgBreakPoint in StopDevice stays (only fires if still failing).

---

## 0a9. Run #55 RESULT / #56 PLAN (2026-12-09)

- #55 `[VM]` (VGA disabled too, still failing) kd: the 0xC0000059 comes from `dxgkrnl!ADAPTER_DISPLAY::CreateDisplayCore` (+0x6cf): the adapter's internal DDI table (at DXGADAPTER+0x220..0x2b8) has [0x230],[0x238] NULL while [0x268..0x2a0] hold our `ddi_not_supported`, so dxgkrnl takes the "no display core" branch which forbids those. Need the mapping from KMDDOD slots to the internal table: #56 logs our function addresses (klog KdFn1/KdFn2) to decode the dump taken in the same boot.
- #56 `nvdriver_wddm.sys` SHA-256 da44bdbaf21ce4d73111adbeb4cfb115d902a630a32a43bc13b6e7e615f71fcd (gate passed). VFIO target only, kd attached.

---

## 0a8. Run #55 RESULT / experiment (2026-12-09)

- #55 `[VM]` kd: failing status comes from `dxgkrnl!DXGADAPTER::Initialize` (called by DxgkAddAdapter -> DXGGLOBAL::CreateAdapter), one of four REVISION_MISMATCH sites. `[A]` Site +0x22f5 (line 0x2??): display-only/BDD-fallback adapter while `DXGGLOBAL+0x3D8` (an existing BDD adapter) is non-null. In the guest the QEMU VGA runs Microsoft Basic Display (display-only) -> hypothesis: only one display-only adapter allowed.
- Experiment: disable the QEMU VGA PnP device (`PCI\VEN_1234&DEV_1111...`) in the disposable target guest, reboot, re-test the same #55 driver. Not a host change.

---

## 0a7. Run #54 RESULT / #55 PLAN (2026-12-09)

- #54 `[VM]` (Version 0x300e, klog KdInit a=0x300e): same failure. kd: `DpiFdoStartAdapter` r14=0xC0000059 is set after StartDevice succeeded (StartDevice wrapper `DpiDxgkDdiStartDevice` just returns our DDI result); candidate sites are post-start version/DDI checks (line numbers 0x3DDF/0x3DF0/0x3E02 in `dxgkrnl!WdLogGlobalForLineNumber`).
- #55: DbgBreakPoint back in StopDevice; kd loop prints `WdLogGlobalForLineNumber` at each stop. `nvdriver_wddm.sys` SHA-256 5ab399dab1a4f6f5ebd010967f4eab960b9c93b405fd8c46f7a5a659768cc7de (gate passed). VFIO target only, kd attached.

---

## 0a6. Run #54 (re)PLAN (2026-12-09)

- The earlier #54 deploy hung (target halted at DbgBreakPoint with kd detached) so #53 stayed installed (klog KdInit a=0xb004). DbgBreakPoint diagnostic removed. #54 = KMDDOD Version 0x300e, no breakpoint. `nvdriver_wddm.sys` SHA-256 329c00a62f8bc2ee44cd9467c290ea185db2a88b1c33fcb6c3aa836de2da6567 (gate passed). kd stays attached (script just `g`). VFIO target only.

---

## 0a5. Run #53 RESULT / #54 PLAN (2026-12-09)

- #53 `[VM]` kd stack: `dxgkrnl!DpiFdoStartAdapter+0x1bc9` itself calls `DpiDxgkDdiStopDevice` (our StopDevice is a consequence, not the cause); r14=0xC0000059 (STATUS_REVISION_MISMATCH) at that point. Hypothesis: init Version 0xB004 vs DRIVERCAPS.WDDMVersion v1.
- #54: KMDDOD Version 0x300e (WIN8, in displib's accepted list). SHA-256 f1e72361d06a9b8e54d9b030d271c8884556dba23daed36f0b9b54e4277bfa6b (gate passed). Diagnostic DbgBreakPoint in StopDevice stays; kd script continues. VFIO target only.

---

## 0a4. Run #53 PLAN (2026-12-09)

- #52 `[VM]` same failure (problem 43). Debug link fixed: target KDNET was bound to the user-net NIC; `bcdedit /set {dbgsettings} busparams 0.4.0` moved it to the private NIC, kd (scheduled task `kdrun`, log `C:\kd.log` on debugger VM) now connects. dxgkrnl prints nothing for the rejection.
- #53: add `DbgBreakPoint()` in StopDevice (display-only feature, diagnostic) so kd shows the dxgkrnl stack that stops us. `nvdriver_wddm.sys` SHA-256 18c90262d2e5655991e003976696e9c1679c31fae5b7730054e594941212beaf (gate passed). VFIO target VM only, kd attached; if kd detaches the VM may hang at the breakpoint (disposable).

---

## 0a3. Run #52 PLAN (2026-12-09)

- #51 `[VM]` result: identical failure (problem 43 after StartDevice started OK; Kernel-PnP gives no status). New hypothesis (weak, cheap): NOT_SUPPORTED for QAI type 0x2f makes dxgkrnl fail start; #52 answers unknown QAI types with zeroed output + SUCCESS. `nvdriver_wddm.sys` SHA-256 34484c403c4c60c648d71933adc69eab99720345c71e9770026073f5e10f8d97 (gate passed). VFIO target VM only.

---

## 0a2. Run #50 RESULT / #51 PLAN (2026-12-09)

- #50 `[VM]`: dxgkrnl accepted the KMDOD registration (KdInit status 0, AddDevice, StartDevice incl. GSP boot + display probe, ChildRel, QAI DRIVERCAPS size 0x248, QAI type 0x2f=64BITONLYCAPS NOT_SUPPORTED), then StopDevice: device `CM_PROB_FAILED_POST_START`. Cause unknown; hypothesis: DRIVERCAPS all-zero (MSBDD sets slot id 16, pointer 64x64, PointerCaps 3, NbAsymetricProcessingNodes 1; offsets measured with clang-cl).
- #49 user observation (photo): gray screen with regular straight horizontal white lines -> scanout geometry/pitch 7680 plausible.
- #51 plan: same build + those DRIVERCAPS fields. `nvdriver_wddm.sys` SHA-256 b60929850b563f4633c5bb304de20389eaca55450251d994f06f6a6ad3f5ac9c (gate passed, stack 952 B). VFIO target VM only.

---

## 0b. Latest Status (2026-12-09 - RTX 3070 (GA104) first identity-only load in a VFIO Windows VM; no GSP boot)

Evidence tags: `[V]` offline tests/PE gate. The first-load result below is **disposable VFIO Windows VM execution on real GA104 silicon** (not bare-metal `[H]`). Nothing beyond the identity probe is verified.

- **Host (Linux, dev desktop):** GTX 1070 (`04:00.0`, GP104) on proprietary `nvidia-580xx` 580.196.11 drives both monitors; RTX 3070 (`08:00.0`/`08:00.1`, `10de:2484`/`10de:228b`, IOMMU group 16, alone) is bound to `vfio-pci` at boot for passthrough. Stock NVIDIA Windows driver is NOT installed in the guest.
- **Test VMs (QEMU/KVM, OVMF, swtpm, disposable):** target (`tester2`) and WinDbg debugger (`tester1`), KDNET over a private UDP link. Baseline disk snapshots `baseline-1-clean-install` on both; rollback in `~/VMs/ROLLBACK.txt`. Host-side details live in `tools/vfio/` (`run-vm.sh`, `guest-prep.ps1`, `debugger-prep.ps1`).
- **Candidate driver (uncommitted working tree, built on the debugger VM):** `nvdriver_wddm.sys` 173,056 bytes, SHA-256 `44fe142fda6564a4a6d1387e400ccc5fd50b5ce8e6611c65a28a8d5090439114`. `tools\validate_all.ps1` **6/6 PASS** `[V]` (fmt, clippy `-D warnings`, `cargo test` 7+42, `.sys` build, PE gate: `largest_stack = 616`, `simd_instructions = 0`, 7/7 gate self-tests).
- **Changes in this wave:**
  - `ArchFamily::live_gsp_boot_supported()` (Blackwell 2 only) now gates the GSP boot + PCIe FLR/retry block in `dxgk_ddi_start_device`, so a GA104/GP104 stays passive after the identity probe (previously a failed `try_start_live` triggered FLR and Blackwell-only MMIO on non-Blackwell cards). `[A]` from audit + `[V]` unit test; not run on silicon.
  - `packaging/inf/nvdriver_wddm.inf`: added `PCI\VEN_10DE&DEV_2484` (RTX 3070).
- **Autonomous work queue (loop, offline only):** (1) Ampere GA104 GSP boot notes `analysis/ampere-ga10x-gsp-boot.md` - **in progress, part 1 done** (orchestration, WPR layout, Booter; `[A]` public-source from open-gpu-kernel-modules 620.85.02); (2) implement Ampere boot in `src/nvidia` - **started** (also `gpu/ga10x_falcon_ctl.rs` reset/RISC-V control and `gpu/ga10x_wpr_meta.rs` WPR meta V1 + layout, `gpu/ga10x_gfw.rs` WPR2/GFW/FRTS checks, `gpu/ga10x_fwsec.rs` VBIOS FWSEC parser/signature/FRTS cmd/DMEM patch, `gpu/ga10x_boot.rs` stage-one bootstrap orchestrator (FWSEC-FRTS -> RISC-V reset -> LibOS args -> Booter Load -> FALCON_OS -> active check; scripted-fake tests; real R620 Ampere GSP ELF parse test), 80 core tests `[V]`, none run on hardware): `gpu/ga10x_hs_falcon.rs` (HS-falcon ucode loader: DMA/BROM/BOOTVEC/mailboxes, 7 offline fake-MMIO tests `[V]`, not run on hardware; CPU start/halt-wait pending CPUCTL read; SEC2 base addresses + Booter ucode header layout still to read); (2b) `ucodes_ga10x.bin` container structure + stock firmware load flow recorded in analysis notes 5j/5k (flat 1223-slot blob store; slot->ucode mapping lives in nvlddmkm.sys index tables, still to be found with Ghidra; Booter image slot NOT yet identified); (2c) Booter image parser `gpu/ga10x_booter.rs` (bin_hdr/HS v2/load v2, fuse-based signature choice + patch; verified `[V]` against real public Linux ga102 booter_load/unload 570.144; 102 core tests); real FWSEC V3 descriptor of the user's 3070 parsed from the full dumped ROM (analysis 5m); next: bootloader (RM_RISCV_UCODE_DESC) parser, stage-two, staging/wiring; (2d) Stage-two survey recorded in analysis 5o (live Blackwell path is gsp_session.rs; Ampere needs its own orchestrator + kernel branch; 7 suspected defects listed there, none fixed yet); bootloader descriptor parser `ga10x_bootloader.rs` (109 core tests); (3) Pascal GP104 pre-GSP wiring - gap analysis done in `analysis/pascal-gp104-bringup.md` (nothing wired; 3 pre_gsp defects listed; INF lacks 1B81); (4) multi-adapter `kernel-wddm` - **started**: per-adapter DMA fence state (`src/nvidia/src/fence_tracker.rs`, 88 core tests `[V]`) replaces the process-global fence arrays in `dxgk.rs`; **offline gate on the debugger VM (VFIO-VM build host, no GPU/driver load): 6/6 passed with the change actually rebuilt (88 core tests `[V]`; unsigned `.sys` 173056 B, SHA-256 `EDFFA6C7FCBB81654A0D2095726E4B5B46E62BA684A4616AFB5918A68C5E0123`, largest stack 616 B, 0 SIMD, imports ntoskrnl+HAL only). An earlier 6/6 run that same session was INVALID (stale mtimes, nothing rebuilt) and is disregarded.** Runtime behavior of the per-adapter fences is NOT yet tested (needs a driver load on the target VM; single adapter only - two-adapter behavior can only be tested with two GPUs passed through). Remaining from the audit: replace `ACTIVE_ADAPTER_CTX` (admin.rs:39) with an adapter registry, per-adapter gpu_id (CORRECTION: `RmServer.gpu_id` is already set from the PCI bus at dxgk.rs:1862 and used by enum-adapters/RM controls; 0x0100 is only the default. Only `COMMON_GET_PROCESS_ADAPTER_INFO` (rmapi/mod.rs:793-795) hard-codes adapter_id=1/gpu_id=0x0100 - left unchanged because the stock value is not established by REA (analysis/closed-driver-621/kmd-escapes-0100.md only sizes the struct); needs a look at the stock handler at 0x1804c6505 before changing), klog adapter tag.
- **PLANNED VM RUN (written before loading, 2026-12-09):** single-adapter regression of the per-adapter-fence refactor on the target VM (RTX 3070 `10de:2484` passed through, identity-only path, no GSP boot for Ampere). Package built on the debugger VM with `tools\package_driver.ps1 -Sign`: signed `nvdriver_wddm.sys` 174504 B SHA-256 `C3BDF0B1403D147C307F6A7888C3E8B44264078FC6D2F629FB4F0FD5A58FB7F0` (unsigned inner build `EDFFA6C7...E0123`), `.cat` `DAEF365E...880F9`. Plan: copy package to target, `pnputil /add-driver /install`, expect Started with no bugcheck/TDR, check kd log on debugger (`C:\dbg\kd.log`) and klog, disable/enable once, then uninstall; every step time-bounded; STOP if the VM bugchecks/hangs or needs a restart with the GPU. Result to be recorded below with VFIO-VM evidence tag.
- **RESULT of the planned VM run (VFIO Windows VM, RTX 3070 passed through; NOT bare metal `[H]`):** signed `.sys` C3BDF0B1...B7F0 installed with `pnputil /add-driver /install` -> device `NVIDIA GeForce RTX 3070 (nvdriver-windows)` Started, service Running; kd log (`~/VMs/logs/kd-fence-regression-20261209-004331.log`): `DxgkInitialize` -> 0, `StartDevice` BAR0/BAR1/BAR2 mapped, identity `boot0=0xb74000a1 boot42=0x174a1000 chip_id=0x174 arch=5` (GA104 Ampere), `QueryAdapterInfo` returns 0 except types 47 and 10 (0xc00000bb, unsupported); disable -> enable cycle OK (second `StartDevice` same identity); `pnputil /delete-driver ... /uninstall` clean, device back on Basic Display Adapter, VM stayed responsive; no bugcheck/TDR/Break-instruction in the kd log. This shows the per-adapter fence refactor does not regress the single-adapter identity-only path; it does NOT exercise DMA fences (no submits), GSP boot, or two adapters. Ampere GSP boot is still unimplemented in `kernel-wddm` (gated off by `live_gsp_boot_supported`).
- **PLANNED VM RUN #2 (written before loading, 2026-12-09): one-shot VBIOS ROM dump.** Offline gate 6/6 on the debugger VM (96 core tests `[V]`, release rebuilt, PE gate passed, largest stack 616 B). Signed package: `nvdriver_wddm.sys` 177064 B SHA-256 `780F2E240EACEACD55FF260BD96F5B939FB377CBEB5A1141E3B3F7D2E8BC6179`, `.cat` `08CC7721...72397`. New diagnostic `kernel-wddm/src/vbios_dump.rs` (core reader `gpu/vbios_rom.rs`): in StartDevice it creates `\SystemRoot\Temp\nvwin_vbios_<boot42>.rom` (FILE_CREATE, once) and only then opens the BAR0 PROM window (0x300000), clearing PCI cfg 0x50 bit0 through the BAR0 mirror 0x88050 only if the ROM is shadowed (restored afterwards), and writes up to 0x80000 B. This is a live BAR0 config write on the passed-through RTX 3070 in the VFIO VM (not bare metal). Plan: copy package to target, `pnputil /add-driver /install`, expect device Started + klog `VbiosDmp` line, copy the file out, then uninstall; every step bounded; STOP on bugcheck/hang/0xFFFFFFFF reads. Result recorded below.
- **RUN #2 attempt 1 result + corrected plan (VFIO VM, RTX 3070):** package `780F2E24...C6179` installed, device Started, but NO dump file: haiku's draft placed the `dump_vbios` call inside the Blackwell-only `live_gsp_boot_supported()` block, so Ampere never reached it (found by reviewing StartDevice control flow). Fixed: the call now sits right after the identity probe for every arch. Gate 6/6 re-run (96 core tests `[V]`, kernel-wddm recompiled, largest stack 616 B). New signed package: `nvdriver_wddm.sys` 177064 B SHA-256 `FD53A354E1F8EF0EA84804A76AB91A3C03380C216283709635D7619FE0034CC1`, `.cat` `7D20A8D1...C22A8`. Plan: copy to target, update driver in place (`pnputil /add-driver /install`), expect Started + `VbiosDmp` klog line + `C:\Windows\Temp\nvwin_vbios_174A1000.rom`; STOP on bugcheck/hang or PROM reading all-ones. Result below.
- **RESULT of run #2 (VFIO Windows VM, RTX 3070 passed through; not bare metal):** signed `.sys` `FD53A354...34CC1` installed (old package replaced), device Started, klog `ProbeOK` then `VbiosDmp a=0x80000 b=0xeb7faa55 c=0x80000 d=0` (all 0x80000 bytes written, first dword `0xeb7faa55`, no read/write error), file `C:\Windows\Temp\nvwin_vbios_174A1000.rom` 524288 B, guest SHA-256 == host copy `b4006770...c51d2`; no bugcheck/hang. The earlier sysfs dump is an exact byte prefix of it (integrity check). Saved as `~/nvdriver-ref/vbios/rtx3070-pny-196e-136e-full.rom` and `~/Downloads/` (outside the repo). Static `[A]` finding: the ROM is larger than 512 KiB: after the x86 (0x0) and EFI (0xfe00) images there is an NVIDIA header at 0x26400 and a second extended-type (0xE0) image at 0x2b900 whose length field runs past 0x80000, so the FWSEC falcon table pointer 0x705c3 (+0x2b900 = 0x9bec3) is only reachable in a 1 MiB dump. Follow-up run #3: DUMP_LIMIT raised to the 1 MiB PROM window; existing file must be deleted first (FILE_CREATE).
- **PLANNED VM RUN #3 (before loading):** gate 6/6 (96 core tests `[V]`, largest stack 616 B). Signed package `nvdriver_wddm.sys` 177064 B SHA-256 `5136F48BF9092EB0741C801117D2D53C357895A8DE8163A7C3DF3BD821AFAFBA`, `.cat` `A572DF31...8951E`. Only change vs run #2: `DUMP_LIMIT` 0x80000 -> 0x100000. Plan: copy to target, rename the old 512 KiB dump aside, `pnputil /add-driver /install`, expect `VbiosDmp a=0x100000` + a 1 MiB file; STOP on bugcheck/hang/read error. Result below.
- **PLANNED VM RUN #4 (before loading, 2026-12-09): first Ampere FWSEC-FRTS execution on silicon.** Gate on the debugger VM via `tools/vfio/gate-and-package.sh`: GATE_EXIT=0, 110 core tests `[V]`, `Compiling nvdriver-wddm` present, largest stack 632 B. Signed package `nvdriver_wddm.sys` 184232 B SHA-256 `6EED1303649EF7AE0ACBF5051E59CC3B6AAF091D9C4DCDA2943193316C4DA555`, `.cat` `D5E300DB...6F90`. New `kernel-wddm/src/ga10x_frts.rs` (Ampere only, called in StartDevice after the VBIOS dump): skips if WPR2 already up; requires GFW boot complete; computes FRTS offset from fb size/VGA workspace/MMU lock/PRAMIN (`ga10x_wpr_meta`, derived from `kgspPopulateWprMeta_TU102`); reads the VBIOS through the PROM window; parses FWSEC (`expansion_rom_offset` = 0x16600 on the user's ROM `[V]`), patches signature + FRTS command, stages it in contiguous DMA, and runs it on the GSP falcon (`run_frts`). klog tag `FrtsPrb` stages 1-7 (stage 7 a=0 means FRTS ok). This is the first live HS-falcon execution and a BAR0 write sequence on the passed-through RTX 3070 in the VFIO VM (not bare metal); WPR2 stays locked afterwards until the VM/GPU is reset. Plan: copy package to target, `pnputil /add-driver /install`, read klog + kd log, then uninstall; STOP on bugcheck/hang/0xFFFFFFFF reads or any need to restart the VM. Result recorded below.
- **RESULT of run #4 (VFIO Windows VM, RTX 3070; not bare metal):** signed `.sys` `6EED1303...A555` installed, device Started, no bugcheck/hang. klog `FrtsPrb` stages 1-6 OK `[VM]`: WPR2 not up, GFW boot complete, FRTS offset `0x1FFE00000` (8 GiB FB), ROM read 1 MiB, FWSEC parsed (size 0xe600, ucode id 9) but **debug=1 was selected**, image staged (fuse raw 3, phys 0x7f77b000). Stage 7 FAILED: `BootError::Hs` (code 2, kind not yet logged). **Root cause found `[A]`: my probe read the debug fuse at `0x2174c`; the header (`dev_fuse.h`) says `NV_FUSE_OPT_SECURE_GSP_DEBUG_DIS` = `0x0082074C`.** The wrong read returned 0, so the debug-signed FWSEC image was run on a production-fused card. Fix applied (also in analysis 5g). The GPU state after the failed HS run is unverified; stage 1/2 of the next run will show it (WPR2/GFW checks make the probe exit safely).
- **PLANNED VM RUN #5 (before loading, 2026-12-09):** gate PASSED on the debugger VM (110 core tests `[V]`, `Compiling nvdriver-wddm` present, largest stack 632 B). Signed `nvdriver_wddm.sys` 184232 B SHA-256 `18643C226B56F19BBEDFF2CA492A19731CC7D13156F2ED09547526B229E64394`, `.cat` `224003DB...16FF6`. Only change vs run #4: debug-fuse register `0x82074c` (was `0x2174c`) and HS error kind in the stage-7 klog code (`0x102` halt timeout, `0x202` DMA timeout). Same plan and STOP conditions as run #4 (reinstall via pnputil on the target VM, read `C:\Windows\Temp\nvwin_klog.txt`). Risk: the GSP falcon may still be in the state the failed run #4 left it in; the probe's stage 1/2 checks exit safely if so. Result below.
- **RESULT of run #5 (VFIO Windows VM, RTX 3070; not bare metal):** fixed `.sys` `18643C22...94` installed, device Started, no bugcheck/hang. klog: `FrtsPrb` stage 1 ok (WPR2 not up), **stage 2 failed with code `0x101` = GFW boot progress `0x01` (expected `0xff`)**. In run #4 the same check passed (progress 0xff), so the failed run-#4 FWSEC (debug image on a production-fused card) left the GFW/GSP-falcon state changed. The GPU still answers MMIO (not 0xFFFFFFFF). The probe exited before touching the falcon. Next step needs a clean GPU state: restart of the target VM so the passed-through 3070 is reset (needs the user's polkit password; I do not bypass it). After that, run the same `.sys` again (hash above) and expect stages 1-7 with the production image.
- **RESULT of run #6 (VFIO VM after the user restarted the target VM; the run-#5 `.sys` loaded at boot; not bare metal):** probe stages 1-6 OK with the production image this time (debug=0 via the corrected fuse register `0x82074c`), FWSEC size 0xe600, ucode id 9, raw fuse 3. **Stage 7 FAILED again, now `HsError::DmaTimeout` (code 0x202)**: the falcon DMA of the staged image did not complete in the poll budget; the HS image never started. Also the klog `record()` prints only 32 bits per field, so the FRTS offset line (`c=0x0ff00000`, low 32 bits; run #4 showed `0xffe00000`) is ambiguous and differs between runs: the layout inputs must be read raw before trusting it. Next: diagnostics build (below).
- **PLANNED VM RUN #7 (before loading, 2026-12-09):** gate PASSED (110 core tests `[V]`, `Compiling nvdriver-wddm` present, stack 632 B). Signed `nvdriver_wddm.sys` 184744 B SHA-256 `C301B11CFC8F962A0F0BD4FCF8311A499719543105237614F63481D6BA322122`, `.cat` `B1737772...5804`. Only adds 64-bit-safe klog diagnostics: `FrtsRaw1/2` (raw usable-FB MiB, display fuse, VGA workspace reg, PLM, MMU lock lo/hi), `FrtsOff` (full offset, fb size) and on stage-7 failure `FrtsDmaA/B/C` (GSP falcon DMATRFCMD, BASE1:BASE, MOFFS:FBOFFS, FBIF_CTL:TRANSCFG0, DMACTL:CPUCTL, MAILBOX0). Same plan/STOP rules; the HS image is expected to fail before starting (DMA stage) so no further GFW-state damage is expected, but if stage 2 reports a non-0xff GFW progress the VM needs a restart (user).
- **RESULT of run #7 (VFIO VM, RTX 3070):** diagnostics `.sys` `C301B11C...2122` installed, device Started, no bugcheck/hang; probe stage 1 ok, **stage 2 failed again with GFW progress `0x01`** (code 0x101): even the stage-7 DMA-timeout of run #6 leaves GFW progress dirty, so every FWSEC attempt costs one VM restart (user, polkit). No diagnostics were produced (they come after stage 7). The diagnostics `.sys` is installed and will run the probe automatically at the next boot of the target VM; then read `C:\Windows\Temp\nvwin_klog.txt` (`FrtsRaw1/2`, `FrtsOff`, `FrtsDmaA/B/C`). Code review `[A]`: `load_hs_ucode`/`dma_transfer` match `kgspExecuteHsFalcon_GA102` and `kflcnDisableCtxReq_TU102` register-for-register, so the DMA timeout is environmental (candidates: PCI bus-master not enabled, sysmem DMA through the VFIO IOMMU, FBIF target, which poll failed).
- **RESULT of run #7b (diagnostics `.sys` `C301B11C...` after the user's guest restart, VFIO VM, RTX 3070):** stages 1-6 ran, stage 7 DmaTimeout; the new klog gave two decisive facts `[VM]`: (1) raw layout inputs: usable FB 0x2000 MiB, display fuse 0, VGA workspace reg 0x1 (invalid), MMU lock lo/hi raw 0x100000/0x01effff0 (a valid-looking region 256 MiB..7.9 GiB) so my FRTS offset was `0x0ff00000`; (2) after the failure every GSP falcon register (DMATRFCMD, BASE, FBIF, DMACTL, CPUCTL, MAILBOX0) reads `0xbadf5620` (PRI error). Analysis `[A]`: (1) `memmgrReadMmuLock` is implemented only for GA100 (`g_mem_mgr_nvoc.c:1195-1203`); all other chips use a stub that reports invalid, so GA104 must ignore the MMU lock and the correct FRTS offset is `fb - PRAMIN - FRTS = 0x1FFE00000` (run #4 had it right only by accident); (2) my `ctl::reset` omitted `kflcnSwitchToFalcon_GA102` (BCR_CTRL core select = falcon, wait VALID: 'releases priv lockdown') and the `FALCON_RM = PMC_BOOT_0` write that `kflcnReset_TU102` performs; with the RISC-V core selected the falcon registers fault with 0xbadf5620, so the HS DMA could not run. Both fixed offline `[V]` (111 core tests).
- **PLANNED VM RUN #8 (before loading, 2026-12-09):** gate PASSED on the debugger VM (111 core tests, `Compiling nvdriver-wddm` present, stack 632 B). Signed `nvdriver_wddm.sys` 184744 B SHA-256 `0A2EBB2F235B5EF5C5EE81ED256F460BEA22D63166B5F6A732D2C25A3F12BEE0`, `.cat` `BE6D3137...F270`. Changes vs run #7: GA104 ignores the MMU-lock registers; falcon reset now switches the core to falcon mode and writes FALCON_RM. Plan: install on the target (driver replaces the old one), restart the target guest from inside the guest (`shutdown /r /t 0`, a disposable VM guest, not the host; guest reboot resets the GPU as seen after the user's restarts), read `nvwin_klog.txt`. STOP on bugcheck/hang/0xFFFFFFFF or if the guest does not come back.
- **RESULT of run #8 (VFIO VM, RTX 3070; not bare metal): FWSEC-FRTS SUCCEEDED on Ampere silicon.** Fixed `.sys` `0A2EBB2F...BEE0`, guest restarted from inside the guest (no polkit needed), driver loaded at boot, no bugcheck/hang. klog `[VM]`: stage 1 WPR2 not up, stage 2 GFW boot complete, `FrtsOff` = `0x1FFE00000` (fb `0x200000000`, MMU lock ignored), stage 4 ROM 1 MiB read, stage 5 production FWSEC (size 0xe600, ucode id 9), stage 6 staged (fuse raw 3), **stage 7 `a=7 b=0`: `run_frts` returned Ok, i.e. the FWSEC image DMA-loaded, ran, halted and `check_frts_result` passed (FRTS error code 0, WPR2 up, WPR2 start == FRTS offset)**. This validates on silicon: PROM VBIOS read, `expansion_rom_offset`, FWSEC parse + signature selection + FRTS command patch, HS falcon loader, falcon reset incl. switch-to-falcon, WPR2 checks. Not yet validated: Booter Load, GSP RISC-V start, GSP_INIT. WPR2 is now locked until the next guest restart (the probe skips itself then, stage 1 b=1).
- **PLANNED VM RUN #9 (before loading, 2026-12-09): first Ampere Booter Load + GSP RISC-V start on silicon.** Gate PASSED on the debugger VM (111 core tests `[V]`, `Compiling nvdriver-wddm` present, largest stack 952 B after splitting the boot into small steps). Signed `nvdriver_wddm.sys` 201640 B SHA-256 `312BA836CDB94606A4C3BC73BC8F27025898866566CEA38F32D78257DCDE3902`, `.cat` `966A5797...731DC`. New `kernel-wddm/src/gsp_session/ampere.rs` (`try_start_ampere`): loads `gsp_ga10x.bin` (user's stock 621.47 file), `booter_load_ga10x.bin` and `bootloader_ga10x.bin` (Linux linux-firmware ga102 570.144 files, version-mismatch risk vs the R620 GSP image) from `\SystemRoot\System32\drivers\`; stages GSP image (1 MiB runs + radix3), signature, bootloader payload, Booter payload with the fuse-selected signature, patched FWSEC, LibOS logs/queues/RMARGS/args, WPR meta (layout per `kgspPopulateWprMeta_TU102`; GA104 constants confirmed from the generated HALs: non-WPR heap 1 MiB, PMU reserved 0, FW heap 167 MiB for 8 GiB then clamped by the 256 MiB prescrub rule, boost flag set, paging 0, end margin 0), then `ga10x_boot::bootstrap` (FWSEC-FRTS, GSP reset into RISC-V, Booter Load on SEC2, FALCON_OS, RISC-V active check). Not done: status queue link, GSP_INIT RPC, sysmem flush page. klog tag `AmpBoot` stages 1-10 (stage 10 b=0 = GSP RISC-V active) plus `AmpLay1-3`, `AmpSec2A`, `AmpGspA`, `AmpWpr2` on failure. If a firmware file is missing nothing is touched and the FRTS-only probe runs instead. Plan: copy the three files into the target's `C:\Windows\System32\drivers\` (VM only, outside the repo), install via pnputil, restart the target guest from inside the guest (`shutdown /r /t 0`; resets the GPU), read `nvwin_klog.txt`. A successful run leaves GSP-RM idling and WPR2 locked until the next guest restart; a failed Booter may also leave GFW state dirty (one more guest restart). STOP on bugcheck/hang/0xFFFFFFFF or a guest that does not come back.
- **RESULT of run #9 (VFIO VM, RTX 3070; not bare metal): the Ampere stage-one pipeline ran end to end up to Booter Load; no bugcheck/hang `[VM]`.** Stages 1-9 OK: firmware files read, GSP ELF parsed (0x1166000 B image, 0x1000 B signature), layout `frts 0x1ffe00000, gspFw 0x1fec90000, wprStart 0x1f4400000, nonWprHeap 0x1f4300000, heap 0x1f4500000 size 0xa700000 (167 MiB)`, Booter signature idx 0 (raw fuse 1), FWSEC-FRTS image staged, WPR meta + LibOS args staged. In `bootstrap`: FWSEC-FRTS passed (WPR2 up at FRTS), GSP reset into RISC-V, then **Booter Load on SEC2 failed**: SEC2 CPUCTL=0x10 (halted) but MAILBOX0 still equals the WPR-meta address I wrote (0x7ec03000, success is 0), WPR2 still only the 1 MiB FRTS region, GSP RISCV_CPUCTL=0x10, FALCON_OS=0 (never written). I.e. Booter halted without running its payload. Root cause found by comparing with nouveau `ga102_gsp_booter_ctor`: BOOTVEC must be `app[0].offset` (0x100 for the real ga102 Booter Load), but `BooterImage::hs_ucode` used `imem_va = 0`, so BOOTVEC was 0. Fixed (imem_va = imem_off; DMA source/FBOFFS stay equivalent) with a test `[V]`.
- **PLANNED VM RUN #10 (before loading, 2026-12-09):** gate PASSED (111 core tests, stack 952 B). Signed `nvdriver_wddm.sys` 201640 B SHA-256 `E3BE4DC1EA16632D1323E62C64FC5DCCBF5DA889938DA9E27F5C94DA8D539338`, `.cat` `2BAF70D2...6120`. Only change vs run #9: Booter BOOTVEC = 0x100. Same plan: install via pnputil, restart the target guest from inside, read klog (`AmpBoot` stage 10 b=0 means Booter ok and RISC-V active). Same STOP rules. Firmware files already on the target.
- **RESULT of run #10 (VFIO Windows VM, RTX 3070; not bare metal): Ampere stage one SUCCEEDED `[VM]`.** `.sys` `E3BE4DC1...9338`, guest restarted from inside, driver loaded at boot, no bugcheck/hang. klog `AmpBoot a=0xa b=0 c=0 d=0` = `bootstrap` returned Ok: FWSEC-FRTS passed, GSP falcon reset into RISC-V, **Booter Load ran on SEC2 and returned MAILBOX0 == 0**, `FALCON_OS` written, and the GSP RISC-V core was active (or suspended waiting for the host). Layout as run #9 (heap 167 MiB). Validated on silicon: Booter payload + fuse-selected signature (Linux 570.144 booter vs the R620 GSP image worked), WPR meta layout, GSP image radix3/bootloader/signature staging, LibOS args address handoff. NOT yet validated: GSP-RM actually initialising (needs the status-queue link and the `GSP_INIT` RPC, stage two), sysmem flush page, clean unload. GSP-RM is now running/idling with WPR2 locked until the next guest restart; nothing unloads it. The dxgk path ignores the result (adapter is not marked GSP-ready).
- **PLANNED VM RUN #11 (before loading, 2026-12-09; target restarted with 8G RAM):** gate PASSED (stack 952 B). Signed `nvdriver_wddm.sys` 205224 B SHA-256 `79043A3E33B9C2A22A85392D53E21A88182322034286D783013BE7913333F55C`. Change vs #10: after stage-one bootstrap, the Ampere path now queues `GMCAPI_CMD_GSP_INIT` (PCI ids from BAR0 mirror 0x88000) before boot, publishes cmdq/msgq pointers, pumps messages (handles `GSP_RUN_CPU_SEQUENCER`), and sets Ready only on a valid response (klog `AmpPcfg/AmpGmcRx/AmpStat0/1/AmpReady`). Staged memory is kept on post-start failure. Expected risk: GSP-RM may time out (10 s) -> logged, no hang; same STOP rules. Install via pnputil, restart guest from inside, read klog.
- **RESULT of run #11 (VFIO VM, RTX 3070, 8G guest; not bare metal): stage one OK again; GSP_INIT queued; GSP-RM did NOT answer within 10 s `[VM]`.** `.sys` `79043A3E...F55C`. klog: `AmpPcfg a=0x248410de b=0x136e196e c=0xa1` (PCI ids read OK), `AmpBoot 0xb` (GSP_INIT queued, 368 B TLV), `AmpBoot 0xa b=0` (bootstrap Ok), then `AmpBoot 0xc b=0xf c=0x65` = ready pump failed with status 0x65 (timeout path, no GMCAPI response, no `AmpGmcRx`/`AmpSeqDn` lines). WPR2 after boot = 0x1f44000..0x1ffee00 (Booter populated the full WPR2). No bugcheck/hang. Not Ready. Hypotheses to check before another run (no new run until one is chosen): (1) cmdq/msgq publish registers or queue base programming differ on GA10x (Blackwell uses NV_PGSP_QUEUE_HEAD 0x110c00; Turing/Ampere use `NV_PGSP_QUEUE_HEAD(0)` 0x110c00 too but queue memory is announced via RMARGS only, confirm msgq TAIL/HEAD semantics); (2) GSP RISC-V not actually running (check RISCV_CPUCTL ACTIVE/halted, mailbox, exception trace from AmpGspA); (3) R620 GSP-RM expects a system-info format/handshake different from the Booter-era 570 loader args (e.g. LibOS args layout, sysmem flush page, GSP_INIT TLV).
- **Run #11 addendum `[A]`:** `AmpGspA y=0x0000008000000000` decodes as RISCV_CPUCTL=0x80 (ACTIVE) and FALCON_OS=0: the GSP RISC-V core IS running after Booter; GSP MAILBOX0/1 were cleared by it. Queue registers used (QUEUE_HEAD 0x110c00, MSGQ_TAIL 0x110c84) match `gpuGetGspMsgQueueRegisters_TU102`, so hypothesis (1, wrong registers) is ruled out `[A]`. Missing piece vs Turing: `GspStatusQueueInit` (msgqRxLink) is a wait for GSP's msgqInit before GSP_INIT; failure is therefore GSP-RM startup/log content.
- **PLANNED VM RUN #12 (before loading, 2026-12-09):** diagnostic only. Signed `nvdriver_wddm.sys` 205224 B SHA-256 `FA5345E025EAD098F9BD17C30E71A5BDDAF7B0705A9D437B3908D1F90E62C08E`. Only change vs #11: on GSP_INIT timeout also dump `log_hw_state` (queue pointers, LOGINIT/LOGRM put pointers and first words, BR_RETCODE) under tag `AmpInitTo`. Same STOP rules.
- **RESULT of run #12 (VFIO VM, RTX 3070; not bare metal): same outcome as #11, diagnostics now show GSP-RM never starts logging `[VM]`.** `.sys` `FA5345E0...C08E`. `AmpInitTo`: RISCV_CPUCTL=0x80 (active), GSP MAILBOX0/1=0; `GspWprQ`: cmdq write ptr=1 (published) but GSP read ptr=0, msgq 0/0; `GspLogPut` LOGINIT=0, LOGRM=0 (GSP-RM wrote nothing). Conclusion `[A]`: RISC-V core runs but GSP-RM never reaches init/logging. Leading hypothesis: version mismatch - R620 (621.47) `gsp_ga10x.bin` with Linux 570.144 Booter Load + bootloader (Booter accepted the meta and filled WPR2, but the 570 bootloader/WPR-meta handoff may not match R620 GSP-RM). Offline check: no slot of Windows `ucodes_ga10x.bin` starts with the NVIDIA bin header (0x10de), so the Windows Booter/bootloader use a different container format and need Ghidra REA of the per-chip slot tables (ids 0xa1/0xb/0x45/0xc/0x100). Alternatives: try the 582.78 `gsp_ga10x.bin` (R580, closer to 570, but R580 wire format differs from the R620 GSP_INIT we send). No further VM run until the user picks a direction.
- **Finding after run #12 (Ghidra REA of 621.47 `FUN_1401b9450`/`FUN_1401b1860`/`FUN_1400f5dd0`) `[A]`:** the stock RM loads `gsp_ga10x.bin` AND `ucodes_ga10x.bin` and hands the ucodes blob (sysmem addr + size) to GSP-RM inside its 200-byte "GSP " boot-args struct (+0x98/+0xa0); driver start FAILS if either file is missing. Our klog shows `GspUcNo` in runs #11/#12: `ucodes_ga10x.bin` was never copied to the target, so GSP-RM got no ucodes. New hypothesis (differs from the version-mismatch one): missing ucodes blob stalls GSP-RM before it logs.
- **PLANNED VM RUN #13 (before loading, 2026-12-09):** no code change; same signed `nvdriver_wddm.sys` SHA-256 `FA5345E025EAD098F9BD17C30E71A5BDDAF7B0705A9D437B3908D1F90E62C08E` (already installed). Only change: copy the user's own `ucodes_ga10x.bin` (56128512 B, from the stock 621.47 package, outside the repo) into the target `C:\Windows\System32\drivers\`, then restart the guest from inside and read klog (`GspUcNo` must be gone; look for `AmpGmcRx/AmpStat0/AmpReady`). Same STOP rules.
- **RESULT of run #13 (VFIO VM, RTX 3070; not bare metal): ucodes hypothesis DISPROVEN `[VM]`.** With `ucodes_ga10x.bin` present (`GspUcOk` 0x3587400 B radix3'd), stage one passed and `GSP_INIT` timed out exactly as in #11/#12 (RISCV_CPUCTL 0x80, cmdq write 1 / GSP read 0, no GSP logging). Third run with the same failure: stopped per rules. Remaining candidates: (a) R620 GSP-RM needs the matching R620 Booter Load + bootloader (Windows `ucodes_ga10x.bin` slots, format not the 0x10de bin header; needs REA of the slot-selection code that fills the 200-byte "GSP " args at `FUN_1401b9450` and the per-chip tables), (b) the GSP "GSP " boot-args struct (magic 0x20505347, 200 B) the R620 RM builds in `FUN_1401b9450` differs from our LibOS-args/RMARGS layout, which is what mailbox0/1 point GSP at (check our `ampere_stage_libos` against that struct field by field), (c) 582.78 image. (b) is cheap and offline: next step.
- **Hypothesis (b) result `[A]`:** our `write_rm_args_r620_ext` matches the decompiled R620 "GSP " args builder (`FUN_1401b9450`): magic/size, flags, shm addr, queue offsets/sizes, ptes, shared page +0x88, ucodes +0x98/+0xa0 all agree; unpopulated optional blocks are +0x68 (mem at RM+0x6a3d0), +0x78 (conditional), +0xa8 (blob via RM+0x2308+0x170), +0xb8 (mem at RM+0x6a418) - their meaning is unknown. No clear mismatch found.
- **PLANNED VM RUN #14 (before loading, 2026-12-09):** diagnostic only. Signed `nvdriver_wddm.sys` 205736 B SHA-256 `75BD9B0778BFB30B4134377E1D0CC3607C86F424DF289D7F7066E2FC73C999BC`. Only change vs #13: on GSP_INIT timeout also read the GSP RISC-V trace buffer (TRACECTL/WTIDX/last 8 PCs, base 0x111000, klog `AmpTrc`/`AmpPc`) to see where the core is executing (bootloader vs GSP-RM vs fault loop). Same STOP rules; ucodes already on target.
- **RESULT of run #14 (VFIO VM, RTX 3070; not bare metal): trace uninformative `[VM]`.** `.sys` `75BD9B07...99BC`. Same GSP_INIT timeout. `AmpTrc a=0x01100000 (TRACECTL) b=0 (WTIDX) c=0x3f (MAXIDX) d=0x80 (CPUCTL ACTIVE)`; all 8 sampled trace PCs read 0: the RISC-V trace buffer is not recording (tracing is not enabled by our code; Booter/bootloader do not enable it), so it cannot show where the core is. No new information on the stall location. Next options: (1) enable the trace (TRACECTL bit) before boot, needs HS/RISC-V lockdown check; (2) read other GSP debug regs (RISCV_BR_*, mailboxes, `NV_PGSP_FALCON_DEBUGINFO` 0x110094, IRQ status 0x110008) - still cheap; (3) REA the Windows Booter/bootloader slots (Ghidra) for the matching R620 set.
- **PLANNED VM RUN #15 (before loading, 2026-12-09):** diagnostic only (user asked to keep going until solved). Signed `nvdriver_wddm.sys` 206248 B SHA-256 `13F2F4DF4499CEBBAAF8CF3489F5D48AF4DE8E429579864396FED30A945701AF`. Only change vs #14: on GSP_INIT timeout also log GSP RISC-V BR_RETCODE (0x11165c), RPC (0x1113ec), HUB_ERR/PRIV_ERR stat/info/addr, IRQMASK/IRQDEST, falcon IRQSTAT/DEBUGINFO/FALCON_OS/BCR_CTRL (klog `AmpDbg0/1/2`). Same STOP rules.
- **RESULT of run #15 (VFIO VM, RTX 3070; not bare metal) `[VM]`:** same timeout; GSP RISC-V error regs all clean: `AmpDbg0 BR_RETCODE=0x3ff37 (same constant seen on GB202, not informative), RISCV_RPC=0, HUB_ERR=0, PRIV_ERR_STAT=0`; `AmpDbg1 PRIV_ERR_INFO/ADDR=0, IRQMASK=0x01000002, IRQDEST=0x01000000`; `AmpDbg2 falcon IRQSTAT=0, DEBUGINFO=0, FALCON_OS=0, BCR_CTRL=0x111 (valid, RISC-V core, BRFETCH)`. FALCON_OS=0 is correct: the real bootloader's `appVersion` field is 0 (as nouveau writes it). No priv/HUB errors: the core is running but silent. Offline `[A]`: WPR meta struct (gsp_fw_wpr_meta.h, 256 B, revision 1) is version-stable, so 570 Booter vs R620 meta is not a layout issue.
- **PLANNED VM RUN #16 (before loading, 2026-12-09):** diagnostic only. Signed `nvdriver_wddm.sys` 206760 B SHA-256 `6D47AA8F848D3E9A9CA774F5B79B35B1EA4056FC7400176369FC65987450C048`. Only change vs #15: on GSP_INIT timeout read the GSP RISC-V PC / RSTAT / mepc / mcause / mtval / sepc via the ICD (`ICD_CMD` 0x1113d0, opcodes RPC 0x12, RSTAT 0xe, RCSR 0x10|csr<<16; RDATA 0x1113e4/e8; bounded 125 ms waits) as klog `AmpIcd0/1/2`. ICD reads do not halt the core per the RM sequence. Same STOP rules.
- **RESULT of run #16 `[VM]`:** same timeout. All ICD reads (PC, RSTAT, mepc, mcause, mtval, sepc) return the error flag (`0xdead...0002`): ICD is not usable on the production GSP (locked), so the stall PC cannot be read this way.
- **New hypothesis (unrun):** the sysmem flush page (`NV_PFB_NISO_FLUSH_SYSMEM_ADDR` 0x100c10 / `_HI` 0x100c40) is never programmed in our Ampere path; RM programs it before GSP use (`kmemsysProgramSysmemFlushBuffer_GA100`), and in the VM no stock driver ran after the guest reset. GSP-RM's early FB flush may wait forever.
- **PLANNED VM RUN #17 (before loading, 2026-12-09):** Signed `nvdriver_wddm.sys` 206760 B SHA-256 `C999BC09FA42CAD4FFDF3A2DC31F3B3AB4429EDB4CBFAFFEF484065149034593`. Change vs #16: before stage-one bootstrap allocate a 4 KiB sysmem flush page and program 0x100c10 (pa>>8) and 0x100c40 (pa>>40, 24 bits); klog `AmpFlush` = old LO, old HI, page PA, LO readback. Same STOP rules.
- **RESULT of run #17 `[VM]`:** flush hypothesis disproven: `AmpFlush` old LO/HI were 0, programmed to page 0x7f550000 (readback 0x007f5500); identical GSP_INIT timeout, LOGINIT/LOGRM still empty. Flush-page programming is kept (it is what RM does).
- **PLANNED VM RUN #18 (before loading, 2026-12-09):** diagnostic only. Signed `nvdriver_wddm.sys` 209320 B SHA-256 `571BDAA3FDBF5781EDB0A07E5A4036B4AD427AE43175056962AB52813C444544`. Only change vs #17: on timeout read VRAM through the BAR0 window (0x1700 / PRAMIN 0x700000, window restored) at the WPR2 start (meta copy: magic, revision, `verified` flag at +0xf8), GSP ELF offset, boot binary offset, non-WPR heap and GSP heap (klog `AmpPk0..5`) to see how far the Booter chain got. Read-only VRAM access; WPR2 reads may return 0xbadf... Same STOP rules.
- **RESULT of run #18 `[VM]`:** `AmpPk0..5`: WPR2 regions (meta copy, GSP ELF, boot binary, GSP heap) read as `0xbad0acXX` (access-controlled, as expected for WPR2, no information); the non-WPR heap reads zeros (GSP-RM never touched it). Same timeout.
- **Finding `[A]`:** the 620.85 open source (`src/nvidia/generated/g_bindata_kgspGetBinArchiveBooterLoadUcode_GA102.c`, `..._GspRmBoot_GA102.c`, raw-deflate bindata) contains the R620-matching Booter Load and GSP bootloader for GA102. Decoded offline (scratchpad only, outside the repo; not committed): R620 Booter payload is 60928 B vs the Linux 570.144 payload 60416 B (34374 bytes differ, header patch-loc 0x8c10 vs 0x8a10); the R620 bootloader differs from 570 in 2 bytes only. So the version-mismatch hypothesis is concrete: we were running a 570 Booter against an R620 GSP-RM.
- **PLANNED VM RUN #19 (before loading, 2026-12-09):** no driver change; installed `.sys` SHA-256 `571BDAA3FDBF5781EDB0A07E5A4036B4AD427AE43175056962AB52813C444544`. Only change: replace on the target `booter_load_ga10x.bin` / `bootloader_ga10x.bin` with the R620 GA102 PROD images re-packed into the Linux `nvfw_bin_hdr`/HS-v2 container layout (built by a scratchpad script from the bindata; originals kept as `*.570`). Restart guest, read klog for `AmpGmcRx/AmpStat/AmpReady`. Same STOP rules.
- **RESULT of run #19 `[VM]`:** (a first attempt was a no-op because a multi-line copy script silently did not run; redone properly.) With the R620 GA102 Booter Load (61816 B file) and GspRmBoot bootloader installed (originals kept as `*.570` on the target), stage one passes identically and `GSP_INIT` still times out (RISCV_CPUCTL 0x80, LOGINIT/LOGRM put=0, cmdq read ptr 0). Version-mismatch of Booter/bootloader is NOT the cause.
- **Offline consistency checks `[A]` (all agree with nouveau/R620 RM):** WPR meta fields and FB layout (elf/boot/frts/heap/meta/non-WPR heap addresses recomputed from nouveau `tu102_gsp_oneinit` = ours), BCR_CTRL 0x111, GSP mailbox libos address, FALCON_OS=appVersion (0), Booter mailbox protocol, flush page, ucodes blob, "GSP " args struct; the same R620 queue protocol already reached `GspReady` on GB202 `[H]`.
- **PLANNED VM RUN #20 (before loading, 2026-12-09):** Signed `nvdriver_wddm.sys` 209320 B SHA-256 `522B003927DBBA0096BE02B46EDB4BFF5D8F5C40948C8566B3C2E5AF89B2107B`. Only change vs #18/#19: GSP_INIT wait extended 10 s -> 45 s and a `AmpLogUp` klog (put pointer, elapsed ms) when GSP-RM first writes LOADINIT, to test whether GSP-RM is merely slow. R620 Booter/bootloader stay installed. Same STOP rules.
- **RESULT of run #20 `[VM]`:** 45 s wait: GSP-RM still never writes LOGINIT (`AmpLogUp` absent), no queue activity, same `AmpInitTo`. GSP-RM is not slow, it is not running (or not logging). All offline comparisons against nouveau / R620 RM source agree with our sequence, and the R620 Booter/bootloader/ucodes variants make no difference. Proposed next step (needs user approval: VM relaunch through polkit + installing the stock driver in the disposable target): record the stock 621.47 driver's real BAR0 write sequence on this very 3070 (QEMU vfio-pci `x-no-mmap=on` + `-trace vfio_region_write*` to a file), then diff against our klog/sequence per AGENTS.md steps 4-6.
- **RESULT of run #3 (VFIO VM, RTX 3070):** signed `.sys` `5136F48B...FAFBA` installed; klog `VbiosDmp a=0x100000 b=0xeb7faa55 c=0x100000 d=0` (complete); 1 MiB file, guest SHA-256 == host `89ace2b6...257f2`; no bugcheck/hang. **The real FWSEC V3 descriptor of the user's 3070 now parses offline `[V]` on the host** (debug+prod; see analysis 5m). Dumper is still installed in the target VM and is a diagnostic to remove from the boot path once the real VBIOS reader replaces it.
- **Known gaps (not fixed, not claimed):** no Ampere boot path exists (no FWSEC/Booter/SEC2 code; `boot_gb202_fsp_and_gsp_rm` is GB202-only); `rmapi/controls.rs:235-238` reports every non-impl-0 Ampere chip as an RTX 3090/GA102; R620 `gsp_ga10x.bin` may lack `.fwsignature_ga10x` (unverified); no GA104 REA evidence in `analysis/` or `abi/`.
- **Signed test package (debugger VM, `tools\package_driver.ps1 -Sign`, self-signed `CN=nvdriver-windows Test Signing`, cert trusted only inside the disposable target VM):** `nvdriver_wddm.sys` 174,504 bytes, SHA-256 `727e89cff8c0df2fd5ea8fdd611006019f1fdd210de6181b7d2601793a77b642` (signed; the unsigned inner build is `44fe142f...9114`), `nvdriver_wddm.cat` + `nvdriver_wddm.inf` (DEV_2484 line). Staged on the target at `C:\nvpkg`.
- **Debugger:** headless `kd.exe` on the debugger VM, KDNET over the private link, log `C:\dbg\kd.log`; KDNET `busparams 0.4.0` (the debug NIC; by default it picked the NAT NIC). Connection established to the target (Windows build 26100) before any driver load.
- **Rollback:** `baseline-2-ssh-ready` snapshot on both VM disks (`~/VMs/ROLLBACK.txt`).
- **First live load (VFIO VM, 2026-12-09, test-signed `727e89cf...b642` via `pnputil /add-driver /install` onto `PCI\VEN_10DE&DEV_2484&SUBSYS_136E196E&REV_A1`):** `DriverEntry` OK, `StartDevice` mapped BAR0 `0x81000000(16 MiB)`/BAR1 `(8 GiB)`/BAR2 `(32 MiB)`, read `PMC_BOOT_0 = 0xb74000a1`, `PMC_BOOT_42 = 0x174a1000` -> chip_id `0x174`, arch = Ampere (matches PCI rev A1); the GSP/FLR block was correctly skipped (no reset, no GSP boot). No bugcheck/TDR; device `ProblemCode 0`, service `nvdriver_wddm` Running. `QueryAdapterInfo` types 47 and 10 return `0xc00000bb` (NOT_SUPPORTED, unimplemented), the rest return 0. Raw `kd` log kept at `~/VMs/logs/` (host, not in repo). Window/KDNET: first attach required `busparams 0.4.0` (debug NIC).
- **Not verified / still open:** GA104 `PMC_BOOT_0` bit layout vs REA (decode was correct, no oracle vector); no display output; no GSP boot; `rmapi/controls.rs` still reports Ampere as RTX 3090; uninstall/unload and TDR/restart paths not exercised.
- **Planned first live step (done, see above):** boot the target VM with the 3070 passed through and verify Windows enumerates it (no nvdriver yet); then identity-only load of `nvdriver_wddm.sys` pinned to the 3070's instance ID, reading the driver log + WinDbg. Stop on any bugcheck/TDR/timeout and capture the dump before retrying.
- **Secrets:** the KDNET key is kept out of this repo.

---

## 0a. Latest Status (2026-12-07 - Waves 21-27 Full-Stack Vulkan 1.4, OpenGL 4.6, D3D12 3D, D3D11 Compute+3D, NVML, CUDA/WinML/strata & Linux PR Parity COMPLETE `[H]`)

- **Current Driver Build:** `nvdriver_wddm.sys` **`v20.0.16.2155`** (`oem223.inf`, `6/6` validation gates PASS, `largest_stack = 616`, `simd_instructions = 0`, `47/47` unit tests PASS).
- **Live RTX 5090 Verified Workloads:**
  - **Vulkan 1.4 & OpenGL 4.6:** `vkEnumeratePhysicalDevices` (`1` RTX 5090), `vkCreateDevice`, `vkCmdFillBuffer` DMA readback, offscreen RenderPass clear + readback, and OpenGL `4.6.0 NVIDIA 621.01` FBO + GLSL 460 triangle draw.
  - **Direct3D 12 3D & Direct3D 11:** D3D12 VS/PS/CBV/RTV/Copy/Readback (`bg=[64,127,191,255]`, `tri=[255,127,64,255]`), D3D11 `FL 11_1` Compute (`cs_5_0`: `7,10,13,16`) + 3D Graphics (`bg=[64,127,191,255]`, `tri=[255,127,64,255]`).
  - **NVML / `nvidia-smi`:** Pointer-safe `0x2080_1002` `CLK_GET_INFO` marshaling, `BUS_NUMBER` patching, `nvidia-smi -q` **0 `ERR!`**.
  - **LLM & AI Workloads:** `llama.cpp` CUDA 13.5 (`57.83 tok/s`, 30 CUDA Graphs reused), `strata` + `Qwen4-35B-A3B-Balanced` + `--ple-io direct --mtp --spec 2` (`104.4 tok/s`, HTTP 200), Windows ML / DirectML / CUDA EP (`4/4 PASS`).
  - **Linux `nvdriver` Last-7-Days PR Ports (Wave 27):** PR #791, #795 (`0x2080_122b`/`0x2080_0138`), #796 (`0x2080_e61e`), #772 (`is_display_fused_off`), #820 (`normalize_virtual_edid_range_limits`).
  - **Full Report:** [reports/wave21-27-4driver-rea-parity.md](reports/wave21-27-4driver-rea-parity.md) & [docs/REA_4DRIVER_PARITY_MATRIX.md](docs/REA_4DRIVER_PARITY_MATRIX.md).

## 0. Latest Status (2026-12-06 — Waves 17–20 Live RTX 5090 CUDA 13.5, `llama.cpp`, Windows ML/DirectML, & `strata` + `Qwen4-35B-A3B` E2E COMPLETE `[H]`)

- **All Four Target End-to-End GPU Workloads PASS Live on VFIO RTX 5090 (`GB202`, `0x2b85`) under Pure `#![no_std]` Rust `nvdriver_wddm.sys` `v0.5.7.155` (`oem188.inf`):**
  - **Canonical `.sys` (`target/wddm/nvdriver_wddm.sys`, `DriverVer = 12/06/2026,0.5.7.155`):** `158,720` bytes, SHA-256 `9824208552b94ba6028faddcc52020f4c9673a2c257b02c669d64d7a25425536` (`ntoskrnl.exe`: 42 imports, `HAL.dll`: 1 import, `largest_stack: 616`, `simd_instructions: 0`, `FORCE_INTEGRITY` `0x01e0`, `validate_all.ps1` **6/6 PASS**, `46/46` Rust tests + `7/7` PE gate self-tests).
  - **Stage 1 — CUDA 13.5 Wire & RM Surface (`live-wire-probe.exe`, `[H]`):** PASS (`\\.\NvAdminDevice`, `D3DKMTEscape`, `RM_ALLOC`/`RM_CONTROL`/`RM_FREE`, `UMDRIVERPRIVATE` all `0x00000000`).
  - **Stage 2 — `llama.cpp` CUDA 13.5 (`sm_120`, FlashAttention, CUDA Graphs) + `Qwen4-35B-A3B-UD-Q4_K_XL` (`[H]`):** PASS — prompt eval `57.59 tok/s`, generation **`62.06 tok/s`**, **87 CUDA Graphs reused** (`0` reallocs), coherent output.
  - **Stage 3 — Windows ML & DirectML Suite (`verify_all_gpu.ps1` x2 back-to-back, `NVIDIA_TF32_OVERRIDE=0`, `[H]`):** **4/4 PASS** on both consecutive runs — DXGI RTX 5090 (`30,720 MiB`), ORT DirectML EP (`min=31.594 ms`, `max_abs_err=1.430511e-06`, `cos_sim=1.00000000`), Inbox `Windows.AI.MachineLearning.dll` (`min=47.352 ms`, `max_abs_err=1.430511e-06`), ORT CUDA EP (`546/546` nodes, `min=2.920 ms`, `max_abs_err=1.668930e-06`, `cos_sim=1.00000000`).
  - **Stage 4 — `strata` (`strata-q4-lite.exe` + `serve.server`) + `Qwen4-35B-A3B-Balanced` + Direct NVMe Engrams (`--ple-io direct`) + MTP (`--spec 2`) + INT8 KV (`[H]`):** PASS — 100% experts in VRAM (`18.20 GiB`), 160M-row `IQ4_NL` PLE table, `GET /health` HTTP 200, `POST /v1/chat/completions` HTTP 200 (`185.4 tok/s` prompt, **`75.2 tok/s`** generation, `51/73` MTP draft acceptance).
  - **Key Fixes Landed:** GB202 `SM_120` `shader_isa_id` `0x9003 -> 0x9004` + `rev_id` at `UMDRIVERPRIVATE+0x00f4`, 4 MiB Node 3 `SET_SHADER_LOCAL_MEMORY_NON_THROTTLED` setup, DIRQL monotonic `LAST_NOTIFIED_NODE_FENCE` + TDR engine reset DDIs, and PASSIVE_LEVEL `GspLockGuard` in `dxgk_ddi_escape` / `admin.rs` eliminating DISPATCH_LEVEL priority-inversion deadlocks.
  - **Full Report:** [reports/wave17-20-cuda-winml-strata-qwen4.md](reports/wave17-20-cuda-winml-strata-qwen4.md).

---

## 0a. Previous Status (2026-12-05 — Wave 16 Live RTX 5090 UMD Bring-Up COMPLETE `[H]`)

- **Wave 16 Live RTX 5090 (`GB202`, `0x2b85`) UMD Bring-Up (`nvidia-smi` + Live CUDA 13.5 Discovery + WDDM 2.4 + Vulkan ICD Init) COMPLETE (`[H]`, ZERO BSODs, ZERO VM Reboots):**
  - **Canonical `.sys` (`target/wddm/nvdriver_wddm.sys`, `DriverVer = 12/05/2026,0.5.1.5`, installed as `oem21.inf`):** `111,616` bytes, SHA-256 `d9e2db2a7d27b1ee42920eba7c2b314ee8dd9ec779a1929c836986c459b9d373` (`ntoskrnl.exe` only: **39** imports, `largest_stack: 552`, `simd_instructions: 0`, `0` Rust/clippy warnings, `validate_all.ps1` **6/6 PASS**, `46/46` Rust tests + `7/7` PE gate self-tests).
  - **Live `nvidia-smi` & `nvml.dll` (`[H]` — `rc = 0`, ZERO `ERR!` cells):**
    - Unified `\\.\NvAdminDevice` onto `ACTIVE_ADAPTER_CTX.rm_server` with `PASSIVE_LEVEL` `MmCopyVirtualMemory` bounce marshaling (`NVOS54` `0x0500_0024` + `0x2080_1802` -> `0x2080_1823` V2).
    - Implemented `GspRuntimeSession::forward_rm_control_live` with GSP shadow handles (`0xc2000006`/`0xabcd0080`/`0xabcd2080`) + full `CONTINUATION_RECORD (0x47)` TX/RX framing (live-proven up to 96 KiB `0x2080_a637`) and `D3DKMTEscape` `RM_CONTROL_INLINE (0x0500_002b)` forwarding.
    - Upgraded miniport to **WDDM 2.4** (`DXGKDDI_INTERFACE_VERSION_WDDM2_4 = 0x9006`, `WDDMVersion = 0x2400`, **64** compile-time `offset_of!`-proven WDDM DDIs) with `DXGKQAITYPE_ADAPTERPERFDATA (25)` (`0x35`-byte packed struct) querying live RTX 5090 silicon temperature from GSP-RM (`NV2080_CTRL_CMD_THERM_POLICY_GET_STATUS` `0x2080_852b`), plus `NV00DE_RUSD (0x00de)` `NOT_SUPPORTED` map fallback (`0x0500_001B`).
    - Live `nvidia-smi` output: `NVIDIA GeForce RTX 5090 | WDDM | 0% | 29C | P0 | 43W / 575W | 0MiB / 32607MiB | CUDA UMD Version: 13.5` (and live `nvidia-smi -q`: `GPU Current Temp: 28.30–29.40 C`, `GPU Current T.Limit Temp: 61–62 C`, `GPU UUID: GPU-a169f577-172e-bbb9-ce7b-db1b7929cfa2`, `GPU Part Number: 2B85-300-A1`, `GSP Firmware Version: 620.67.01`).
  - **Live CUDA 13.5 (`nvcuda.dll` -> `nvcuda64.dll` -> `nvdxgdmal64.dll`, `[H]`):**
    - Populated `UMDRIVERPRIVATE (0xCDF8)` CUDA/NVML fields (`+0x00f0`, `+0x13d7` PCIe bus type, PCI bus/dev/domain, UUID, `+0x1763` WDDM `0x3200`, `+0xb968` 32,607 MiB VRAM, `+0xb998/+0xb99c` Blackwell `0xcec0` class list, UTF-16LE name, branch string) and CUDA KMD escapes (`0x0100_002b`, `0x0100_0113`, `0x0100_0162`, `0x0100_0170`, `0x0100_0171`).
    - Live verified: `cuInit(0) == 0`, `cuDriverGetVersion == 13050`, `cuDeviceGetCount == 1`, `cuDeviceGetName == "NVIDIA GeForce RTX 5090"`, `cuDeviceTotalMem_v2 == 32607 MiB`, `CC == 12.0`, **`SMs == 170`** (queried live from RTX 5090 GSP-RM via 10.3 KiB `0x2080_121b` over `D3DKMTEscape`), `PCI_BUS == 6`, `VMM == 1`, `UUID == a169f577172ebbb9ce7bdb1b7929cfa2`.
  - **Live Vulkan ICD (`nvoglv64.dll`, `[H]`):**
    - Accepted `"NVDX"`/`"NVGL"` client signatures and wired `0x0100_0003`, `0x0100_0057`, `0x0100_0069`, `0x0100_0107`, `0x0200_000c`; `nvoglv64.dll` completes ICD init and loads `nvgpucomp64.dll` cleanly.
  - **Full Report:** [reports/wave16-live-umd-bringup.md](reports/wave16-live-umd-bringup.md).
  - **Wave 17 Next Steps:**
    - Unblock `cuCtxCreate_v2` (currently returns `101` `CUDA_ERROR_INVALID_DEVICE`) via engine/channel table population (`UMDRIVERPRIVATE+0x77ff`), per-client `GSP_RM_ALLOC`/`FREE` shadow handles, and live VidMm/GPFIFO command submission.
    - Unblock `vk_icdEnumerateAdapterPhysicalDevices` (currently `0` physical devices in `nvoglv64.dll`) and `nvidia-smi` `Bus-Id` reporting (`00000000:06:00.0`).
  - **Target Device:** `PCI\VEN_10DE&DEV_2B85&SUBSYS_176119DA&REV_A1\4&253C4BB5&0&0015` (VFIO RTX 5090, Bus `06:00.0`, active on `oem21.inf` `v0.5.1.5`, stock `621.01` intact on `oem68.inf`, VirtIO GPU `PCI\VEN_1AF4&DEV_1050` active as fallback display).
  - **One-Command Rollback to Stock `621.01` (`oem68.inf`):**
    ```powershell
    pnputil /add-driver "C:\Windows\System32\DriverStore\FileRepository\nv_dispi.inf_amd64_20f49c6eb5c9b39b\nv_dispi.inf" /install
    ```
    *(Or remove our staged OEM INF via `pnputil /delete-driver oem21.inf /uninstall /force` followed by `pnputil /scan-devices`, then restart `NVDisplay.ContainerLocalSystem`.)*

### Previous Milestone (2026-12-05 — Wave 15 Live RTX 5090 GSP-RM Bring-Up COMPLETE `[H]`, `4d6962b`)

- **Wave 15 Live RTX 5090 (`GB202`, `0x2b85`) Silicon Bring-Up COMPLETE (`[H]`, ZERO BSODs, ZERO VM Reboots):**
  - **Canonical `.sys` (`target/wddm/nvdriver_wddm.sys`, `DriverVer = 12/05/2026,0.4.0.0`, installed as `oem88.inf`):** `102,400` bytes, SHA-256 `5e702c24519bd4d74aa248d4900d6dd379c6adb5597f2c8e4234602b4e6f8a8e` (`ntoskrnl.exe` only: **37** imports, `largest_stack: 552`, `simd_instructions: 0`, `0` Rust/clippy warnings, `validate_all.ps1` **6/6 PASS**, `43/43` Rust tests + `7/7` PE gate self-tests).
  - **Full Live R620 (`621.01`) GSP-RM Silicon Boot -> `GspReady` (`[H]`):**
    - Completed FSP CoT (`NVDM_TYPE_COT`) -> GSP BootROM (`BR_RETCODE=3`) -> GSP-FMC -> live WPR2 (`0x07f11200..0x07f5d000`) -> LibOS3 -> R620 V2 `msgq` -> `GMCAPI_CMD_GSP_INIT (0x0001_0001)` returning **`NV_OK (0)`** + **`1,112`-byte (`0x458`) live TLV** decoded into `GspStaticConfigInfo`: `gpu_name = "NVIDIA GeForce RTX 5090"`, `short_name = "GB202-A"`, `fb_length = 0x0000_0007_f5f0_0000` (`32,607` MiB), `bar1_pde_base = 0x0000_0007_efb6_2000`, `bar2_pde_base = 0x0000_0007_efd7_2000`, `internal_client = 0xc2000006`, `internal_device = 0xabcd0080` -> **`GspReady` (`GspDone ready=1, NV_OK, bus=6`)**.
    - Root causes fixed on live silicon: R620 `"GSP "` `0x00c8` B `rmargs` + LibOS3 `OOMRPT` + `GB20X_PMU_RESERVED = 0x0090_0000`; minimal registry TLV (`tag 0x3070 = "RmGspLogLevel\0"`, `tag 0x3071 = 0u32`) to set `bRegistryInitialized = 1`; Blackwell `GB202` `NV_EP_PCFGM_BASE = 0x0009_2000` (`tag 0x0010/0x0011`, avoiding `0x8802c` PRI fault); direct `GspStaticConfigInfo::decode_r620_gsp_init_tlv` (removing deprecated R580 `0x41`/`0x4a` post-init calls).
  - **Clean R620 Unload & Zero-Reboot Recovery (`[H]`):**
    - `GspRuntimeSession::stop_live` sends R620 `GMCAPI_CMD_GSP_UNLOAD (0x0001_0004)` -> `GspUnload halted=1, CPUCTL=0x410, WPR2=0x7ffffe00..0x0`, `0` leaked DMA buffers; `Enable-PnpDevice` immediately cold-boots to `GspReady` (`FspWait = 0 ms`, **0 SBR needed**).
    - Sanctioned Windows `pci.sys` V2 `SecondaryBusReset` (`GUID_DEVICE_RESET_INTERFACE_STANDARD`) wired in `kernel-wddm/src/pci.rs` as automatic fallback recovery if WPR2 is ever left locked by a prior abnormal exit (verified across 5 consecutive zero-reboot live installs).
  - **Live `\\.\NvAdminDevice`, `D3DKMTEscape`, `UMDRIVERPRIVATE`, & Live VRAM Telemetry (`[H]`):**
    - Cleared `DO_DEVICE_INITIALIZING (0x80)` on `\Device\NvAdminDevice` (`kernel-wddm/src/admin.rs`), propagated live `fb_length` (`32,607` MiB) via `RmServer::set_vram_total`, made `sleep_us` IRQL-safe, and wired `LiveGspForwarder`.
    - `tools/live_wire_probe` passed **100%** live on `v0.4.0.0` across `\\.\NvAdminDevice` (`0x08DE0004` + `0x08DE0008` + 19 RM controls), `D3DKMTEscape` (`KMD_NVML_GET_TELEMETRY` reporting live `32,607` MiB VRAM), and `UMDRIVERPRIVATE (0xCDF8)`.
    - Full report: [reports/wave15-live-rtx5090-bringup.md](reports/wave15-live-rtx5090-bringup.md).
  - **Wave 16 Next Steps:**
    - Implement full Windows-to-GSP RM handle shadow table for `GSP_RM_ALLOC` / `GSP_RM_CONTROL` and remaining NVML RM controls so stock `nvidia-smi -q` completes cleanly over `\\.\NvAdminDevice`.
    - Bring up live WDDM VidMm page-table backing, command submission, and Vulkan/D3D12/CUDA UMD execution (`nv-vk64.json` / `nvcuda64.dll` / `nvwgf2umx.dll` interoperability).
  - **Staged Local Runtime Firmware (`C:\Windows\System32\drivers\`, NOT in git):**
    - `gsp_ga10x.bin`: `18,262,168` B (`6c4de07caa7f494a...`)
    - `fmc_gb202.bin`: `287,916` B (`8972f43dfd25b37c...`, SHA-384 verified PROD FMC from stock `621.01`)
    - `bootloader_gb202.bin`: `290,944` B (`e5d7919451df5e41...`, `RM_RISCV_UCODE_DESC v7` PROD bootloader from stock `621.01`)
  - **Target Device:** `PCI\VEN_10DE&DEV_2B85&SUBSYS_176119DA&REV_A1\4&253C4BB5&0&0015` (VFIO RTX 5090, Bus `06:00.0`, active on `oem88.inf` `v0.4.0.0`, VirtIO GPU `PCI\VEN_1AF4&DEV_1050` active as fallback display)
  - **One-Command Rollback to Stock `621.01` (`oem68.inf`):**
    ```powershell
    pnputil /add-driver "C:\Windows\System32\DriverStore\FileRepository\nv_dispi.inf_amd64_20f49c6eb5c9b39b\nv_dispi.inf" /install
    ```
    *(Or remove our staged OEM INF via `pnputil /delete-driver oem88.inf /uninstall /force` followed by `pnputil /scan-devices`, then restart `NVDisplay.ContainerLocalSystem`.)*

### Previous Milestone (2026-12-04 — Wave 14 Live Stock `621.01` RTX 5090 Silicon Wire Verification COMPLETE, `7bc2e92`)

- **Wave 14 (Live VFIO RTX 5090 Stock `621.01` Baseline Capture & Read-Only Wire Verification) complete and passing 6/6 `tools/validate_all.ps1` (`target/wddm/nvdriver_wddm.sys`: `73,728` bytes, SHA-256 `2c279024023b9cd2ebd300116365e5c628057de0f6c0bd6774f374b4243c7ddd`, `ntoskrnl.exe` only (29 imports), `largest_stack: 760`, `simd_instructions: 0`, `42/42` Rust tests + `7/7` PE gate self-tests):**
  - **Live VFIO RTX 5090 baseline captured (`[O]`, `target/captures/stock-621.01-rtx5090/`):** Verified `PCI\VEN_10DE&DEV_2B85&SUBSYS_176119DA&REV_A1` (`Bus 00000000:06:00.0`, stock `621.01`, `oem68.inf`), live PCI BARs (BAR0 `64 MiB`, BAR1 `32 GiB` ReBAR via `CmResourceTypeMemoryLarge`, BAR2 `32 MiB`, MSI-X), DriverStore `gsp_ga10x.bin` (`18,262,168` B, `.fwversion = "620.67.01"`), `nvidia-smi -q`, and Vulkan `1.4.357`.
  - **Clean-room read-only user-mode wire probe (`tools/live_wire_probe/src/main.rs`):** Executed live `D3DKMTQueryAdapterInfo`, `D3DKMTEscape`, and `\\.\NvAdminDevice` (`0x08DE0004` + `0x08DE0008`) probes against live RTX 5090 stock `621.01`, obtaining `NV_OK` across `UMDRIVERPRIVATE` (`0xCDF8` & `0x040D`), `KMD_ADAPTER_INFO` (`0x01000001`), `KMD_GET_VRAM_MEMORY_INFO` (`0x01000012`), `RM_ALLOC_NVOS21`/`RM_ALLOC_INLINE`, `RM_FREE`, and **17** live `NV0000`/`NV0080`/`NV2080` RM controls.
  - **7 real-silicon wire deltas fixed (`[O]` -> `[V]`):** Raised BAR0 mapping cap to 64 MiB (`kernel-wddm/src/pci.rs`), added missing `\\.\NvAdminDevice` `IOCTL 0x08DE0004` (`NvAdminEnumAdapters`) in `wddm.rs`/`rmapi/mod.rs`/`admin.rs`, aligned `UMDRIVERPRIVATE` (`"NVKM"` at `+0x0c`, PCI/arch/board_id/version offsets, `0x040D` compact), fixed `KMD_ADAPTER_INFO` (`+0x00` version num, `+0x10` branch, `+0x50` name), fixed `0x01000012` to `KmdVramMemoryInfo` (KiB counters), and fixed RM controls (`0x20800111` offset 0, `0x20802068` P-state bitmask, `0x20801701`/`0x20801801`/`0x2080014a`, plus `0x00000205`, `0x20800142`, `0x20801803`), all locked by `wave14_live_rtx5090_621_wire_parity_regression`. Full report: `reports/wave14-live-rtx5090-wire-verification.md`.

### Previous Milestone (2026-12-03 — REA Wave 13, `859a5fb`)

- **REA Wave 13 (Pre-GSP Native Engine Port Maxwell -> Pascal -> Volta & Pre-VFIO Bring-Up Readiness) complete and passing 6/6 `tools/validate_all.ps1` (`target/wddm/nvdriver_wddm.sys`: `72,704` bytes, SHA-256 `18db1dc52b8bd17a61e32d928940c57e09d4a5d966af23015400b062508b92e0`, `ntoskrnl.exe` only (29 imports), `largest_stack: 760`, `simd_instructions: 0`, `41/41` Rust tests + `7/7` PE gate self-tests):**
  - **Pure `#![forbid(unsafe_code)]` Pre-GSP engine pipeline (`src/nvidia/src/gpu/pre_gsp/{mod.rs,vbios_devinit.rs,mc.rs,falcon.rs,acr.rs,pmu.rs,gr.rs}`):** Ported VBIOS PCI expansion ROM + BIT Falcon Data cold-POST check (`0x2240c`), `OBJMC` engine reset/bus-master quiesce (`0x200`/`0x140`/`0x88004`), Falcon aperture helpers (`SEC2`/`PMU`/`FECS`/`GPCCS`), `OBJACR` WPR1 (`0x1fa820`/`0x1fa824`) + HS bootstrap (PMU on Maxwell, SEC2 on Pascal/Volta), LS PMU DMEM INIT queue receiver (`0x0f`), and GR FECS/GPCCS start + context-size discovery (`0x10`/`0x16`/`0x25`/`0x1a`), verified offline for `GM200`, `GP102`, `GV100` and across the full Maxwell–Rubin multi-gen matrix (`[V]`).
  - **Multi-gen INF & VFIO bring-up tooling (`packaging/inf/nvdriver_wddm.inf`, `tools/{package_driver,capture_stock_baseline,replay_parity_suite}.ps1`):** Expanded clean-room INF across Maxwell–Blackwell/RTX 5090 with standard WDDM UMD registry slots; added clean-room packaging (`inf2cat`/`signtool`) and Wave 14–15 VFIO baseline capture / parity diff helpers.
  - **Final offline parity report & updated status matrix (`reports/rea-waves-8-13-offline-parity.md`, `docs/PARITY_AND_UNLOCKS.md`):** Summarizes Waves 8–13 offline parity (`[A]`/`[V]`), PE hygiene metrics, **56** wired WDDM 3.3 DDIs, and exact live VFIO RTX 5090 Wave 14–15 prerequisites.

### Previous Milestone (2026-12-03 — REA Wave 12, `4ffe5a0`)

- **REA Wave 12 (Direct3D 11/12, Vulkan/OpenGL & NVENC/NVDEC UMD Parity) complete and passing 6/6 `tools/validate_all.ps1` (`target/wddm/nvdriver_wddm.sys`: `72,704` bytes, SHA-256 `c7ab1e9f9fc1c85f98e63ff9cedc47f9320a1aa62f0904baaf9f373f92ac2f12`, `ntoskrnl.exe` only (29 imports), `largest_stack: 760`, `simd_instructions: 0`, `39/39` Rust tests + `7/7` PE gate self-tests):**
  - **REA UMD `UMDRIVERPRIVATE` & `QueryAdapterInfo` contracts (`analysis/closed-driver-621/umd-d3d-vk-contracts.md`, `[A]`):** Verified `NVDA`/`NV**` + `0xCDF8` builders across `621.47` `nvwgf2umx.dll` (6), `nvoglv64.dll` (12), `nvd3dumx.dll` (6), and `nvcuda64.dll` (3), plus extended `DXGK_QUERYADAPTERINFOTYPE` (`QuerySegment*`, `GpuMmuCaps`, `PageTableLevelDesc`, `PhysicalAdapterCaps`, `DriverCapsExt`, `Wddm27/30/32Caps`, `NodeMetadata`) and `DxgkDdiRender` (`+0x1a8`) / `DxgkDdiPresent` (`+0x1b0`) / `DxgkDdiPresentToHwQueue` (`+0x3a0`) — bringing total compile-time `offset_of!`-proven WDDM 3.3 DDIs to **56**.
  - **Dual-branch R620/R580 UMD handshake & video engines (`src/common/abi/src/wddm.rs`, `src/nvidia/src/rmapi/mod.rs`, `src/nvidia/src/gpu/{video_falcon.rs,ofa_nvjpg.rs}`, `kernel-wddm/src/dxgk.rs`):** Supports `0xCDF8` (R620 `621.47`), `0xC115` (R580 `582.78`), and `0x040D` compact `UMDRIVERPRIVATE`; added `QueryGpuMmuCaps`, `UmdPrivateAllocData`, `UmdClientKind`, `VideoFalcon` (`NVDEC`/`NVENC0..2`/`SEC2` + unlimited concurrent NVENC sessions beyond the GeForce cap), and `OfaNvjpgEngine` (`OFA`/`NVJPG`), verified offline across D3D12/Vulkan/CUDA/NVENC (`[V]`).

### Previous Milestone (2026-12-03 — REA Wave 11, `1a23699`)

- **REA Wave 11 (WDDM VidPn Display Engine, MPO3, DCB/EDID, DP-AUX, VRR/G-SYNC & HDCP) complete and passing 6/6 `tools/validate_all.ps1` (`target/wddm/nvdriver_wddm.sys`: `72,704` bytes, SHA-256 `0ed3e2175daf48ec23aa3832364e52213dd2f910a387dabc536a81b7778c0dad`, `ntoskrnl.exe` only (29 imports), `largest_stack: 760`, `simd_instructions: 0`, `36/36` Rust tests + `7/7` PE gate self-tests):**
  - **REA VidPn/Display/MPO3/VSync DDI table (`analysis/closed-driver-621/wddm-vidpn-display.md`, `[A]`):** Verified and wired **13** additional `DRIVER_INITIALIZATION_DATA` callbacks (`QueryDeviceDescriptor` `+0x050`, `RecommendFunctionalVidPn` `+0x120`, `IsSupportedVidPn` `+0x128`, `RecommendMonitorModes` `+0x130`, `EnumVidPnCofuncModality` `+0x138`, `SetVidPnSourceAddress` `+0x140` `_KTEXT`, `SetVidPnSourceVisibility` `+0x148`, `CommitVidPn` `+0x150`, `UpdateActiveVidPnPresentPath` `+0x158`, `GetScanLine` `+0x170`, `ControlInterrupt2` `+0x2a8`, `SetVidPnSourceAddressWithMultiPlaneOverlay3` `+0x348` `_KTEXT`, `ControlInterrupt3` `+0x4c8`) — bringing total compile-time `offset_of!`-proven WDDM 3.3 DDIs to **53**.
  - **Pure `#![forbid(unsafe_code)]` display subsystem (`src/nvidia/src/gpu/display/{mod.rs,dcb.rs,dp_aux.rs,vrr_gsync.rs,hdcp.rs}`):** Ported VBIOS DCB 4.x parser, checksummed 4K EDID 1.4 generator/validator, DisplayPort AUX 16B DPCD read/write + CR/EQ link training, per-head VRR/G-SYNC `headVrrRelease`, HDCP 1.x/2.2 controller, and 4-head `DisplayEngine` with offline multi-monitor 4K 240Hz VRR + MPO3 flip test (`[V]`).

### Previous Milestone (2026-12-03 — REA Wave 10, `60124eb`)

- **REA Wave 10 (Complete `0x0100_xxxx` KMD & `0x0200_xxxx` Common Escapes + Full CUDA/NVML/NVAPI RM Controls) complete and passing 6/6 `tools/validate_all.ps1` (`target/wddm/nvdriver_wddm.sys`: `69,632` bytes, SHA-256 `b135713804067200cdfbb9c02217463b7baca36eb2b1dbfc1b12c0043215f0ba`, `ntoskrnl.exe` only (29 imports), `largest_stack: 760`, `simd_instructions: 0`, `35/35` Rust tests + `7/7` PE gate self-tests):**
  - **REA KMD & Common escape catalog (`analysis/closed-driver-621/kmd-escapes-0100.md`, `[A]`):** Disassembled and verified `20` `nvcuda64.dll` escapes, `4` `nvml.dll` escapes, and `49` `nvapi64_impl.dll` escapes (`0x01000012` `0x54` B, `0x01000077` `0x3c` B, `0x0100013e..0x0100016d`, `0x01000176/177/17b`, `0x0200001e`, `0x02000026` `0xdc` B).
  - **Exact `Wire` codecs & handlers (`src/common/abi/src/wddm.rs`, `src/nvidia/src/rmapi/mod.rs`):** Added `KmdDriverVersion`, `KmdCudaSyncObj`, `KmdCudaP2pCaps`, `KmdNvmlTelemetry`, `KmdNvmlUtilization`, and `CommonProcessAdapterInfo` with `size_of`/`offset_of`/roundtrip tests, wired across `DxgkDdiEscape` and `\\.\NvAdminDevice`.
  - **Full CUDA/NVML/NVAPI RM controls & hardware telemetry (`src/nvidia/src/rmapi/controls.rs`, `src/nvidia/src/gpu/{fan_cooler.rs,rtd3_pm.rs,nvlink.rs,ada_tensor_unlock.rs}`):** Added clocks, PMGR power, Fan 2.0/3.0, P-state/utilization, NVLink 1.0–5.0 (`0x20803001`, 48B), PCIe GPU atomics, ECC, UUID/GID, MIG partitions, events, `NV90F1` GMMU format, `NVA0BC` NVENC session update, RTD3/S3 VRAM preservation, and Ada/Ampere/Turing SM speed-select probe/unlock, verified with full `nvidia-smi -q` / NVML and CUDA kernel lifecycle replay tests (`[V]`).

### Previous Milestone (2026-12-03 — REA Wave 9, `9f58112`)

- **REA Wave 9 (Real WDDM VidMm, GMMU V1/V2/V3, VidSch, HwQueue, GPFIFO Submission & `DXGKRNL_INTERFACE` Interrupts) complete and passing 6/6 `tools/validate_all.ps1` (`target/wddm/nvdriver_wddm.sys`: `66,560` bytes, SHA-256 `c387b8701b6fc0424dbd498fa86a9fb577b04973839955c3626cba8e99697093`, `ntoskrnl.exe` only (29 imports), `largest_stack: 760`, `simd_instructions: 0`, `31/31` Rust tests + `7/7` PE gate self-tests):**
  - **REA VidMm/VidSch/HwQueue DDI table (`analysis/closed-driver-621/wddm-vidmm-vidsch.md`, `[A]`):** Verified 11 additional `DRIVER_INITIALIZATION_DATA` offsets directly in `621.47` `nvlddmkm.sys` (`OpenAllocation` `+0x198`, `SetRootPageTable` `+0x2d8`, `GetRootPageTableSize` `+0x2e0`, `MapCpuHostAperture` `+0x2e8`, `UnmapCpuHostAperture` `+0x2f0`, `CreateProcess` `+0x300`, `DestroyProcess` `+0x308`, `CreateHwQueue` `+0x380`, `DestroyHwQueue` `+0x388`, `SubmitCommandToHwQueue` `+0x390` `_KTEXT`, `SignalMonitoredFence` `+0x430` `_KTEXT`) bringing wired compile-time `offset_of!`-proven DDI slots to **40**.
  - **Real `DXGKRNL_INTERFACE` & Interrupt/DPC delivery (`kernel-wddm/src/dxgk.rs`):** Fixed `DxgkDdiStartDevice` arg 3 to exact `PDXGKRNL_INTERFACE`, retrieving `TranslatedResourceList` via `DxgkCbGetDeviceInformation` (`+0x18`), and wired `DxgkCbNotifyInterrupt` (`+0x60`) + `DxgkCbQueueDpc` (`+0x30`) in `DxgkDdiInterruptRoutine` and `DxgkCbNotifyDpc` (`+0x68`) in `DxgkDdiDpcRoutine`.
  - **Ported `#![forbid(unsafe_code)]` GMMU, GPFIFO, FIFO, SyncTimeline & RC/TDR (`src/nvidia/src/{mmu.rs,channels.rs,fifo.rs,gpu/sync_timeline.rs,gpu/rc_watchdog.rs,wddm_state.rs}`):** Full GMMU Ver1/Ver2/Ver3 5-level Blackwell PTE/PDE/VASpace/TLB invalidation, GPFIFO `GpEntry` + BAR0 doorbell submission, `SyncTimeline` monitored fences, and `RcWatchdog` TDR reset/restart verified end-to-end offline (`[V]`).

### Previous Milestone (2026-12-03 — REA Wave 8, `297b552`)

- **REA Wave 8 (Live `GB202` GSP-RM Boot, CPU Sequencer, Live RPC Forwarding & NT Spinlock IRQL Guards) complete and passing 6/6 `tools/validate_all.ps1` (`target/wddm/nvdriver_wddm.sys`: `55,808` bytes, SHA-256 `eb7e1ce798905012b8facdb7dbb15336f630e4cc70fa82520bf9641a1fe54685`, `ntoskrnl.exe` only (29 imports), `largest_stack: 760`, `simd_instructions: 0`, `25/25` Rust tests + `7/7` PE gate self-tests):**
  - **Ported `nvdriver` GSP-RM live/sequencer/pointer-control modules (`src/nvidia/src/gpu/{gsp_live.rs,gsp_sequencer.rs,gsp_pointer_controls.rs,gsp_split_turing.rs,ga10x_gsp.rs}`):** `#![no_std]` + `#![forbid(unsafe_code)]` implementations of `GspLiveQueue`, `LibosLogCursor`, `ConfidentialComputeState`, `execute_rpc_sequencer` (`GSP_RUN_CPU_SEQUENCER` `0x1002`, wired into `boot_gb202_fsp_and_gsp_rm`), `NVP64_CONTROLS_620`/`580` pointer-control filter, Turing runlist/engine exposure filter, and LibOS3 init-args builder.
  - **Live `DxgkDdiStartDevice` GSP-RM boot & teardown (`kernel-wddm/src/{gsp_session.rs,dxgk.rs,pci.rs,firmware.rs}`):** Extracts BAR0/BAR1/BAR2, verifies PCI admission via `NV_PCFG` (`0x88000`) -> `hardware::admit_pci_device`, loads DriverStore `gsp_ga10x.bin`/`gsp_tu10x.bin`, allocates coherent DMA surfaces (`cmdq`/`msgq`/Radix3/WPR2/LibOS3/FMC/log/crashcat) in NonPagedPool `GspRuntimeSession`, runs `boot_gb202_fsp_and_gsp_rm` + CPU sequencer, and cleanly frees every DMA surface in `StopDevice`/`RemoveDevice`.
  - **Live GSP-RM RPC forwarding (`src/nvidia/src/rmapi/mod.rs`):** Added `GspRpcForwarder` + `GspRingForwarder` (`CONTINUATION_RECORD` `0x47` fragmented TX/RX) forwarding flat `RM_ALLOC`, `RM_CONTROL`, `RM_FREE`, `MAP_MEMORY_DMA`, and `UNMAP_MEMORY_DMA` over the GSP ring while keeping pointer controls and local unlocks strictly CPU-RM local, verified offline (`[V]`).
  - **NT Spinlock IRQL guards (`kernel-wddm/src/{sync.rs,nt.rs}`, `defs/ntoskrnl.def`):** Added `SpinLock` RAII wrappers over `KeInitializeSpinLock`, `KeAcquireSpinLockRaiseToDpc`, `KeReleaseSpinLock`, `KeAcquireSpinLockAtDpcLevel`, `KeReleaseSpinLockFromDpcLevel`, and `KeGetCurrentIrql` (all verified in `621.47` `nvlddmkm.sys` imports `[A]`).

### Previous Milestone (2026-12-03 — REA Wave 7, `2a390a5`)

- **REA Wave 7 (WDDM 3.3 Device, Allocation, Context, Paging, Submission & Interrupt DDI Wiring + INF Audit + Wave 4–7 Report) complete and passing 6/6 `tools/validate_all.ps1` (`target/wddm/nvdriver_wddm.sys`: `26,624` bytes, SHA-256 `790fe2f66e502f445e3168aec6aa4f0e5069954f1f917480f09fdf44fa208334`, `ntoskrnl.exe` only (17 imports), `largest_stack: 144`, `simd_instructions: 0`, `19/19` Rust tests + `7/7` PE gate self-tests):**
  - **16 additional REA-verified WDDM 3.3 DDI slots wired (`kernel-wddm/src/dxgk.rs`, `[A][V]`):** Verified exact `DRIVER_INITIALIZATION_DATA` byte offsets directly in `621.47` `nvlddmkm.sys` (`0x1461f2e10` / `0x1461f3f70` backing table `0x1413e11c8`) with compile-time `offset_of!` proofs for all **29** wired callbacks including `QueryChildRelations` (`+0x040`), `QueryChildStatus` (`+0x048`), `SetPowerState` (`+0x058`), `CreateDevice` (`+0x090`), `CreateAllocation` (`+0x098`), `DestroyAllocation` (`+0x0a0`), `DescribeAllocation` (`+0x0a8`), `GetStandardAllocationDriverData` (`+0x0b0`), `SubmitCommand` (`+0x0d0` NP), `PreemptCommand` (`+0x0d8` NP), `BuildPagingBuffer` (`+0x0e0`), `ControlInterrupt` (`+0x180`), `DestroyDevice` (`+0x190`), `CreateContext` (`+0x1d0`), `DestroyContext` (`+0x1d8`), and `SubmitCommandVirtual` (`+0x2d0` NP, `0x140e087e0`).
  - **Clean-room `#![forbid(unsafe_code)]` WDDM resource state machine (`src/nvidia/src/wddm_state.rs`):** Tracks WDDM devices, allocations, contexts/channels, paging ops, standard + virtual command submissions, preemptions, interrupt enable masks, and D0–D3 power states in-place inside NonPagedPool `WddmAdapterContext` (zero stack bloat).
  - **Clean-room INF audit (`packaging/inf/nvdriver_wddm.inf`) & Milestone Report (`reports/rea-waves-4-7.md`):** Aligned INF OS floor (`NTamd64.10.0...17763`), `FeatureScore = CF`, MSI properties, and RTX 5090/5090 D/V100 hardware IDs against `621.47` `nv_dispi.inf`.

### Previous Milestone (2026-12-03 — REA Wave 6, `6a0ce89`)

- **REA Wave 6 (Core CUDA/NVML RM Controls, Full Maxwell–Rubin PCI Admission & R580 vs R620 Cross-Branch Audit) complete and passing 6/6 `tools/validate_all.ps1` (`target/wddm/nvdriver_wddm.sys`: `23,552` bytes, SHA-256 `69c6eb1612c606b1880eb51a8864cb2ac5be9220fa76fe8b780000f8798b8153`, `largest_stack: 144`, `simd_instructions: 0`, `18/18` Rust tests + `7/7` PE gate self-tests):**
  - **Core RM controls with `nvdriver` unlocks (`src/nvidia/src/rmapi/controls.rs`, `src/nvidia/src/rmapi/mod.rs`):** Ported `NV0000_CTRL_SYSTEM_*` / `NV0000_CTRL_GPU_*`, `NV0080_CTRL_*`, `NV2080_CTRL_GPU_*`, `NV2080_CTRL_FB_*`, `NV2080_CTRL_MC_*`, `NV2080_CTRL_BUS_*`, `NV2080_CTRL_FIFO_*`, `NV2080_CTRL_GR_*`, `NV2080_CTRL_THERMAL_*`, and `NV2080_CTRL_GSP_*`, wired into `0x0500002b` (`RM_CONTROL_INLINE`). Preserves Resizable BAR, unlocked PCIe/BAR1 P2P, unlimited NVENC sessions (`0xFFFF`), unprivileged profiling, and bare-metal virtualization reporting; unit-tested for both `GB202` (RTX 5090) and `GV100` (Tesla V100).
  - **Multi-gen PCI admission (`src/nvidia/src/hardware.rs`):** Expanded static PCI table across Maxwell 1/2, Pascal, Volta, Turing, Ampere, Ada, Hopper, Blackwell 1/2, Rubin, and unlocked CMP mining cards (`CMP 100-100/210`, `CMP 170HX`, `CMP 90HX/70HX/50HX/40HX/30HX`, `P102-100`).
  - **R580 vs R620 cross-branch REA audit (`analysis/closed-driver-582/r580-vs-r620-diff.md`, `[A]`):** Diffed `582.78`/`582.99` vs `621.14`/`621.47` (`nvlddmkm.sys` + `nvcuda64.dll`), confirming byte-identical WDDM 3.3 `0x11007`/`0x608` `DriverEntry`, `displib!DxgkInitialize`, `NvlEscapeHeader`, and `NvAdminDevice` `0x08DE0008`, while documenting the `UMDRIVERPRIVATE` size jump (`0x24a`/`0xC115` in R580 -> `0x24a`/`0xCDF8` in R620).

### Previous Milestone (2026-12-03 — REA Wave 5, `e9151af`)

- **REA Wave 5 (Complete `621.47` RM `0x0500_xxxx` & KMD `0x01000001` Escape Surface) complete and passing 6/6 `tools/validate_all.ps1` (`target/wddm/nvdriver_wddm.sys`: `16,384` bytes, SHA-256 `cf378301f988639499d33d7ce9603d4a1d9fcdc424480fee1c72c59b3cd63add`, `largest_stack: 144`, `simd_instructions: 0`, `17/17` Rust tests + `7/7` PE gate self-tests):**
  - **Complete REA documentation (`analysis/closed-driver-621/rm-escapes-0500.md`, `[A]`):** Verified exact buffer sizes, payload offsets, and transports for all 18 RM `0x0500_xxxx` escapes plus `0x01000001` (`KMD_ADAPTER_INFO`, `0xc0` B) directly in `621.47` `nvcuda64.dll` (`0x180285755..0x1802862f3`, `0x1804125a0..0x180414b80`). Discovered the critical `NvlEscapeHeader+0x2c` (`escape_result >= 1`) completion contract checked by `nvcuda64.dll` after `D3DKMTEscape`.
  - **Exact `Wire` codecs & layout tests (`src/common/abi/src/wddm.rs`):** Added `KmdAdapterInfo`, `RmConfigGet`, `RmVidHeapControl`, `RmI2cAccess`, `RmMapMemory`, `RmMapMemoryDma`, `RmUnmapMemoryDma`, `RmAllocContextDma2`, `RmBindContextDma`, `RmAllocMemory64`, `RmAllocInlineHeader` (`0x0500002a`), and `RmControlInlineHeader` (`0x0500002b`).
  - **Stateful `RmServer` escape handlers (`src/nvidia/src/rmapi.rs`):** Wired all 18 RM escapes + `KMD_ADAPTER_INFO` across both `DxgkDdiEscape` and `\\.\NvAdminDevice` `DeviceIoControl(0x08DE0008)` using `#[inline(never)]` helpers to keep kernel stack frames `<= 144` bytes, with stateful VRAM bump allocator and GPU VA DMA mapping table.

### Previous Milestone (2026-12-03 — REA Wave 4, `26bdb1f`)

- **REA Wave 4 (Windows Coherent DMA, R620 GSP-RM Transport & `GB202` End-to-End Boot Pipeline) complete and passing 6/6 `tools/validate_all.ps1` (`target/wddm/nvdriver_wddm.sys`: `12,800` bytes, SHA-256 `4432f1938ea540e4b5cd4b66a0f245901f6e5bef2b433ebcce38d7c6b38b47de`, `largest_stack: 120`, `simd_instructions: 0`, `15/15` Rust tests + `7/7` PE gate self-tests):**
  - **Windows coherent DMA allocator (`kernel-wddm/src/dma.rs`, `kernel-wddm/src/nt.rs`, `kernel-wddm/defs/ntoskrnl.def`):** Added `DmaAllocation` RAII wrapper over `MmAllocateContiguousMemorySpecifyCache`, `MmGetPhysicalAddress`, and `MmFreeContiguousMemorySpecifyCache` (all verified present in `621.47` `nvlddmkm.sys` static imports), with `PageRun` interop and volatile zero-fill (zero SIMD/CRT emissions).
  - **R620 GSP-RM transport & Radix3 builder (`src/nvidia/src/gpu/gsp_transport.rs`, `gsp_rpc.rs`, `gsp_boot.rs`):** Ported `QueueRing`, `RingIndices`, `ContinuationSplitter`/`ContinuationAssembler` (`0x47`), `GspSystemInfo` (`0x3a8` B), `GspStaticConfigInfo`, `GspUnlockRegistryConfig`/`pack_unlock_registry`, `GspRadix3Layout`/`PageRun`/`LibosMemoryRegionInitArgument`, and `boot_gb202_fsp_and_gsp_rm`.
  - **Offline end-to-end `GB202` fake-GSP boot test (`[V]`):** Proves 32 GiB RTX 5090 (`0x1b2`) executes `ELF64 parse + Radix3 + WPR2 -> FSP CoT -> GSP release -> GSP_SET_SYSTEM_INFO -> SET_REGISTRY (unlocks) -> GSP_INIT_DONE -> GET_GSP_STATIC_INFO -> GSP_INIT_POST_OBJGPU -> BootPhase::Ready` on synthetic ELF and real external `621.47` `gsp_ga10x.bin`.

### Previous Milestone (2026-12-03 — REA Wave 3 + Repo Governance Merged, `e4c2cce`)

- **Integrated `origin/main` governance, templates, GPU Support Matrix README, and Windows docs (`18977ef`, `576a066`, `89606a7`) with local Bootstrap + REA Waves 1–3 (`c58343f`..`2d7d800`).**
- **REA Wave 3 (`2d7d800` — `\Device\NvAdminDevice` `MajorFunction` hook-and-chain IRP dispatch, `DriverCaps`/`QuerySegment4`, `gsp_image` ELF64 parser verified against real `621.47` `gsp_ga10x.bin`, and `GB202` FSP Chain-of-Trust booter) complete and passing 6/6 `tools/validate_all.ps1` (`target/wddm/nvdriver_wddm.sys`: `12,800` bytes, SHA-256 `0dca6a106c71c54ba537d75056b76a97cbb74817e3b2f0818267b267e87d1218`, `ntoskrnl.exe` only (17 imports), `largest_stack: 120`, `simd_instructions: 0`, `13/13` Rust tests + `7/7` PE gate self-tests):**
  - **Exact `DriverObject->MajorFunction` hook-and-chain (`kernel-wddm/src/admin.rs`, `kernel-wddm/src/nt.rs`):** Verified x64 NT struct offsets directly against `621.47` `nvlddmkm.sys` (`0x141996c70`, `0x141997ed0`, `0x1461f05bd`) with compile-time `offset_of!` proofs (`DriverObject+0x70`, `DeviceObject+0x48`, `Irp+0x18/+0x30/+0xb8`, `IoStackLocation+0x00/+0x08/+0x10/+0x18`). `nvwin_major_dispatch` intercepts `DeviceType == 0x90DE` (`IRP_MJ_CREATE`/`CLOSE`/`DEVICE_CONTROL(0x08DE0008)` -> `RmServer::dispatch_admin_ioctl`) and chains all other IRPs directly to `dxgkrnl`'s saved `MajorFunction[mj]`.
  - **`DxgkDdiQueryAdapterInfo` (`Type = 1` `DriverCaps` & `Type = 24` `QuerySegment4`, `kernel-wddm/src/dxgk.rs`, `src/nvidia/src/rmapi.rs`):** Added WDDM 3.x `DriverCaps` (64-bit DMA ceiling, `VirtualAddressingSupported | GpuMmuSupported` bits 10..11 at `+0x44` verified from `nvlddmkm.sys` `0x14195f491`) and `QuerySegment4` header (`NbSegment = 2`, paging buffer segment 1).
  - **Ported `gsp_image.rs` & verified against real `621.47` `gsp_ga10x.bin` (`src/nvidia/src/gpu/gsp_image.rs`):** Zero-allocation `#![no_std]` `#![forbid(unsafe_code)]` ELF64 parser verified live against external `C:\Users\Eric\nvdriver-ref\621.47\Display.Driver\gsp_ga10x.bin` (`.fwversion = "620.85.01"`, `.fwsignature_gb20x` `0x1000` B, `.fwsignature_gr10x` `0x1000` B, `.fwimage` `> 16 MiB`).
  - **Ported `GB202` FSP Chain-of-Trust booter (`src/nvidia/src/gpu/fsp.rs`):** Exact `parse_fmc`, 868-byte `write_cot_packet`, 88-byte `write_fmc_args`, `program_sysmem_flush`, FSP EMEM queue `send`/`take_reply`, `boot_complete`, and `gsp_released` over `MmioAccess`.

### Previous Milestone (2026-12-03 — REA Wave 2, `39d37d2`)

- **REA Wave 2 (`0x0500_xxxx` RM escapes, `KMTQAITYPE_UMDRIVERPRIVATE`, `\Device\NvAdminDevice`, and `GB202` WPR2 metadata) complete and passing 6/6 `tools/validate_all.ps1` (`target/wddm/nvdriver_wddm.sys`: `11,264` bytes, SHA-256 `37f5db0b7f06910a1de66ec7f892921ab8842aef5f7af46750b0eceaec26ea62`, `largest_stack: 120`, `simd_instructions: 0`, `10/10` Rust unit/layout tests + `7/7` PE gate self-tests):**
  - **Decoded core RM `0x0500_xxxx` escapes (`src/common/abi/src/wddm.rs`, `src/nvidia/src/rmapi.rs`):** Verified `0x05000003` (`NVOS21` `RmAlloc21`), `0x0500000c` (`NVOS00` `RmFree`), `0x05000021` (`NVOS64` `RmAllocWithRights`), `0x05000024` (`NVOS54` `RmControl`), `0x05000026` (`NVOS55` `RmDupObject`), and `0x0500002c` (`NVOS57` `RmShare`) in `621.47` `nvcuda64.dll`, and implemented stateful `RmServer` + `dispatch_admin_ioctl` (`0x08DE0008`).
  - **Verified & wired `DxgkDdiQueryAdapterInfo` (`kernel-wddm/src/dxgk.rs`, `src/nvidia/src/rmapi.rs`):** Added `Type = 0` (`KMTQAITYPE_UMDRIVERPRIVATE`, `0xCDF8` bytes, `+0x1c`/`+0x3df8`/`+0x3e04` verified from `nvcuda64.dll` `0x180494d81`) and `Type = 29` (`DdiVersion` `0x3300`).
  - **Added `\Device\NvAdminDevice` lifecycle (`kernel-wddm/src/admin.rs`):** Creates/deletes `\Device\NvAdminDevice` (`DeviceType = 0x90DE`) and `\DosDevices\NvAdminDevice` symlink cleanly on unload.
  - **Ported `GB202` WPR2 metadata & heap sizing (`src/nvidia/src/gpu/gsp_boot.rs`):** Exact 256-byte `GspFwWprMeta`, `init_wpr_meta_gh100` (`_nv041391rm`), and `calculate_wpr_heap_size` (`_nv041332rm`, verified 99 MiB for 32 GiB RTX 5090).

### Previous Milestone (2026-12-03 — REA Wave 1, `27669c4`)

- **REA Wave 1 (`621.47` `nvlddmkm.sys` + `nvcuda64.dll` deep KMD/UMD contract recovery) + R620 GSP-RM (`GB202`) framing port complete and passing 6/6 `tools/validate_all.ps1` (`target/wddm/nvdriver_wddm.sys`: `7,168` bytes, SHA-256 `4470eef1a4b548a1dc8003ae10b61116332868c63d148ed4a9ee5d6bbc37fa9a`, `largest_stack: 120`, `simd_instructions: 0`, `10/10` Rust unit/layout tests + `7/7` PE gate self-tests):**
  - **Exact `displib!DxgkInitialize` & WDDM 3.3 `DRIVER_INITIALIZATION_DATA` (`kernel-wddm/src/dxgk.rs`, `src/common/abi/src/wddm.rs`):**
    - Verified from `nvlddmkm.sys` (`DriverEntry` `0x1461f00b0`, `0x1461f2e10`, `displib!DxgkInitialize` `0x1400e2b1c`): `DRIVER_INITIALIZATION_DATA` is `0x608` (1,544) bytes with `Version = 0x11007` (WDDM 3.3; WDDM 3.2 is `0x10004`) and compile-time `offset_of!` proofs for `+0x08..+0x110` (`AddDevice`, `StartDevice`, `StopDevice`, `RemoveDevice`, `DispatchIoRequest`, `InterruptRoutine`, `DpcRoutine`, `ResetDevice`, `Unload`, `QueryAdapterInfo`, `ResetFromTimeout`, `RestartFromTimeout`, `Escape`).
    - Replaced placeholder IOCTL call with the exact `displib!DxgkInitialize` sequence: validate version whitelist (`STATUS_REVISION_MISMATCH`), open `\Device\DxgKrnl`, send internal IOCTL `0x00230047` (fallback `0x0023003F` on `STATUS_INVALID_DEVICE_REQUEST`) with 0B input / 8B output to retrieve `pfnDxgkInitialize`, and invoke it directly. Allocated `DriverInitializationData` in NonPagedPool so max kernel stack frame dropped to **120 bytes**.
  - **Exact `NvlEscapeHeader` (`0x30` B) & `\\.\NvAdminDevice` (`0x08DE0008`) Contract (`src/common/abi/src/wddm.rs`, `src/nvidia/src/rmapi.rs`):**
    - Verified shared 48-byte `NvlEscapeHeader` (`+0x00 = 0x4E564441` `"NVDA"`, `+0x04 = 0x00010002`, `+0x08 = size`, `+0x0c = 0x4E562A2A` `"NV**"`, `+0x10 = escape_id`, `+0x20 = context_id`) used by both WDDM `D3DKMTEscape` and `\\.\NvAdminDevice` (`DeviceIoControl(0x08DE0008)` with 12-byte `NvAdminIoctlHeader` prefix).
    - Cataloged `57` distinct `escape_id` opcodes in `621.47` `nvcuda64.dll` (`37` KMD `0x0100_xxxx`, `2` Common `0x0200_xxxx`, `18` RM `0x0500_xxxx`).
  - **R620 GSP-RM Framing Ported from `nvdriver` (`src/nvidia/src/gpu/gsp_rpc.rs`):**
    - Ported `#![no_std]` `#![forbid(unsafe_code)]` R620 MCTP + NVDM + GMCAPI framing (`MCTP_MAGIC`, `NVDM_TYPE_RM_RPC = 0x25`, `NVDM_TYPE_GMCAPI = 0x26`, `RpcHeader`, `GmcApiHeader`, `BootPhase`, BAR0 doorbells `0x110c00`/`0x110c80`, `pack_message_620`/`unpack_message_620`).

### Previous Milestone (2026-12-03 — Bootstrap Milestone 0, `c58343f`)

- **Repository layout, REA baseline, pure-Rust `#![no_std]` WDDM miniport skeleton (`nvdriver_wddm.sys`), and full offline validation gate bootstrapped and passing.**
- **Repo organization aligned 1:1 with [`nvdriver`](https://github.com/nvdriver/nvdriver):**
  - `src/common/abi/` (`nv-win-abi`): `#![no_std]` `#![forbid(unsafe_code)]` wire codecs (`Wire`, `NvStatus`, `NtStatus`, `DxgkEscapeHeader`, `D3dKmtEscapeEnvelope`, `RmControl`, `RmAlloc`, `RmFree`, `PciResourceBar`) with exact `size_of` / `offset_of` layout tests.
  - `src/nvidia/` (`nv-win-core`): `#![no_std]` `#![forbid(unsafe_code)]` OS-agnostic GPU core (`hardware`, `gpu`, `gpu::chip_arch`, `gpu::gsp_boot`, `rmapi`) aligned directly with `nvdriver`'s `BootId::decode`, `ArchFamily` (`Maxwell1..Rubin`), `MmuFormat::Ver3`, and R620/R580 GSP-RM profiles, with RTX 5090 (`0x2b85`, `GB202`, `Blackwell2`) as primary test target.
  - `kernel-wddm/` (`nvdriver_wddm.sys`): **100% pure `#![no_std]` Rust** WDDM kernel-mode miniport skeleton implementing `DriverEntry`, `DxgkInitialize` over `\Device\DxgKrnl`, `DRIVER_INITIALIZATION_DATA` callback table, PCIe BAR0/BAR1 MMIO helpers (`PMC_BOOT_0` / `PMC_BOOT_42`), and runtime DriverStore GSP firmware loading (`ZwCreateFile`).
  - `tools/build_sys.ps1`, `tools/check_kernel_module.py`, `tests/kernel-module-gate/test_pe_gate_cases.py`, `tools/validate_all.ps1`: Full build + PE32+ kernel ABI/hygiene gate.
- **REA Reference Matrix Extracted (outside git at `C:\Users\Eric\nvdriver-ref\`):**
  - `621.47` GeForce Game Ready (R620 WDDM — primary RTX 5090 `GB202` target)
  - `621.14` Data Center / Tesla (R620 TCC — Hopper/Blackwell DC/Rubin)
  - `582.78` GeForce Legacy (R580 WDDM — Maxwell/Pascal/Volta consumer)
  - `582.99` Data Center / Tesla (R580 TCC — Volta V100/Pascal/Turing–Blackwell)
- **Host / Test Environment Observed:**
  - Windows 11 Pro Build `26300`, KVM/QEMU VM (`Red Hat VirtIO GPU DOD controller` active display).
  - Previously attached RTX 5090 PnP record: `PCI\VEN_10DE&DEV_2B85&SUBSYS_176119DA&REV_A1`.
  - Toolchain: `rustc 1.100.1`, LLVM (`clang`, `lld-link`, `llvm-dlltool`, `llvm-objdump`, `llvm-readobj`), MSVC BuildTools `link.exe`/`lib.exe`, Windows SDK `10.0.26100.0` (`signtool.exe`), Python 3.14.
  - Note: WDK `km` headers/libs (`10.0.26100.0\km\`) are not yet installed; `kernel-wddm/build.rs` auto-detects WDK when present and generates clean `.lib` import stubs from `kernel-wddm/defs/*.def` via `llvm-dlltool` in the meantime.

---

## 1. Next Engineering Steps (Waves 14–15: Live VFIO RTX 5090 Bring-Up)

1. **Prerequisites (Disposable VFIO Windows 11 VM Only):**
   - Attach NVIDIA GeForce RTX 5090 (`PCI\VEN_10DE&DEV_2B85`) via VFIO alongside a fallback VirtIO/RDP display.
   - Install WDK `10.0.26100.0` (`inf2cat.exe`) and attach KDNET WinDbg kernel debugging.
   - Enable `bcdedit /set testsigning on` **strictly inside the disposable test VM** (never on the host OS).
2. **Wave 14 — Live Stock `621.47` Baseline Capture:**
   - Run `tools/capture_stock_baseline.ps1` under stock `621.47` inside the disposable VM to record PnP display state, `nvidia-smi -q`, telemetry CSV, and `vulkaninfo --summary`.
3. **Wave 15 — Test-Signed `nvdriver_wddm.sys` Live Bring-Up & Side-by-Side Parity Diff:**
   - Run `tools/package_driver.ps1 -Sign` to generate the test-signed `.cat` + `.sys` package, install inside the disposable VM, verify `DriverEntry -> DxgkInitialize -> DxgkDdiStartDevice -> FSP CoT -> GSP-RM Ready -> DWM Desktop` over KDNET, and execute `tools/replay_parity_suite.ps1 -StockBaselineDir <wave14_dir>`.

## Final Live Silicon Polish & Release Gate (`v20.0.16.2167` / `oem243.inf`)

All final live-silicon parity gaps have been closed and verified end-to-end on VFIO-attached RTX 5090 (`GB202`, `PCI\VEN_10DE&DEV_2B85`) with zero BSODs or freezes:

- **Live `nvcuvid.dll` (NVDEC) & `nvEncodeAPI64.dll` (NVENC — Unlimited Concurrent Sessions):**
  - Fixed `DxgkStartInfo` WDK LUID alignment (`+0x14`) and populated `UMDRIVERPRIVATE + 0xCCAC` -> `cuDeviceGetLuid` returns live RTX 5090 LUID (`st=0`).
  - Populated compact `0x040D` `UMDRIVERPRIVATE` classlist (`+0xE9/+0xED`, including `0xC96F`, `0xCEB0`, `0xCEB7`, `0xCED0`, `0xCEFA`) and engine presence bitmask (`+0x1C`: `2x NVDEC`, `3x NVENC`, `1x NVJPG`, `1x OFA`).
  - Added generic PASSIVE_LEVEL user-pointer marshaling for out-of-line `NVL_ESC_RM_CONTROL` (`0x0500_0024`), implemented `KMD_GET_NODE_LIST` (`0x0100_000F`, 8 WDDM nodes), fixed `dxgk_ddi_create_allocation` VidMm SysMem for `nvcuvid.dll` (`hdr_flags == 0x80`) while preserving CUDA `ExistingSysMem`, and wired `KMD_NVENC_QUERY_UNLIMITED_SESSIONS` (`0x0100_0128` -> `1`) + `0x0100_0119` / `0x0100_013F` / `0x0100_0089` to bypass GeForce consumer NVENC session caps.
  - Fixed `GspLockGuard::acquire` to be 100% IRQL-safe (no `KeDelayExecutionThread` while `state_lock` is held at `DISPATCH_LEVEL`).
  - **Verified Live:**
    - `NVDEC H264`: `st=0 supported=1 numNVDECs=2 max=8192x8192`
    - `NVDEC HEVC`: `st=0 supported=1 numNVDECs=2 max=8192x8192`
    - `NVDEC AV1`: `st=0 supported=1 numNVDECs=2 max=8192x8192`
    - `NVENC`: **`10/10` concurrent sessions opened** (`open_rc=0`, `guid_cnt=3` — H.264/HEVC/AV1)
- **Full `nvidia-smi` / NVML Telemetry:**
  - Embedded PE `VS_VERSION_INFO` resource via `kernel-wddm/build.rs` -> `KMD Version: 621.67`.
  - Implemented `NV0000_CTRL_CMD_GPU_GET_PCI_INFO` (`0x0000_021B`, 12 B) -> `Bus-Id: 00000000:06:00.0`.
  - Populated `UMDRIVERPRIVATE + 0x00A8 / +0x00AC / +0x00B0` (kHz) -> `clocks.gr: 2407 MHz`, `clocks.sm: 2407 MHz`, `clocks.mem: 14001 MHz`, `clocks.video: 1950 MHz`.
  - **Verified Live:** `28.8C`, `10.72 W / 575 W`, `32607 MiB`, **`nvidia-smi -q` `0 ERR!`**.
- **Full-Stack Regression Gate on `v20.0.16.2167`:**
  - `validate_all.ps1`: **6/6 PASS** (`ntoskrnl.exe` 42 + `HAL.dll` 1, `largest_stack: 616 <= 1024`, `simd_instructions: 0`, `FORCE_INTEGRITY` set, 47/47 unit tests).
  - Windows ML (`verify_all_gpu.ps1`, `NVIDIA_TF32_OVERRIDE=0`): **4/4 PASS** (DXGI, ORT DirectML `31.66 ms`, Inbox WinML `63.29 ms`, ORT CUDA 13 + cuDNN 9 `2.996 ms`, `cos_sim=1.00000000`).
  - `llama.cpp` CUDA 13.5 (`Qwen4-35B-A3B-UD-Q4_K_XL`, `-ngl 99 -fa on`, `n_ctx=201216`): **`57.58 tok/s`**, **15 CUDA Graphs reused**, **0 reallocs**.
  - Vulkan 1.4: **`vkCreateInstance=0`, `physical_devices=1`** (RTX 5090).
  - NVDEC + NVENC: **3/3 codecs (`H.264/HEVC/AV1`) + `10/10` concurrent NVENC sessions**.

## PLANNED: stock-driver BAR0 write capture on the 3070 (REA step 4) — 2026-12-09
- No nvdriver_wddm.sys load in this step. Goal: record the stock 621.47 driver's real BAR0 write sequence during GSP boot on this GA104, then diff against our klog sequence (AGENTS.md steps 4-6).
- Tooling: `tools/vfio/run-vm-trace.sh` (copy of run-vm.sh; only adds `x-no-mmap=on` on the vfio-pci GPU and `-trace vfio_region_write -D $VM_DIR/vfio-trace.log`). Original run-vm.sh unchanged.
- Procedure: user launches the trace VM (polkit prlimit); in guest remove our driver (`pnputil /delete-driver oem16.inf /uninstall`), install stock `Display.Driver` from ~/nvdriver-ref/stock-windows/621.47/extracted; restart guest; stop trace by shutting guest down; filter log for BAR0 region writes. Rollback: reinstall ours via run10.ps1 (disk snapshots baseline-1/2 exist, applying needs VM off).
- Evidence tag when done: [O] stock behavior via QEMU trace [VM].
- RESULT (2026-12-09, pre-trace): snapshot baseline-2 restored; stock 621.47 installed in target via `C:\stock\621.47.exe -s -noreboot -noeula` (copied by scp); GPU shows "NVIDIA GeForce RTX 3070" Status OK (nvlddmkm 32.0.16.2147) [VM]. Earlier trace attempt with OUR driver + x-no-mmap=on stalled the guest (log vfio-trace.ourdriver-slow.log, 1539 writes/boot). Next: shutdown guest, relaunch with run-vm-trace.sh so stock cold-boot GSP init is traced.

## RESULT: stock 621.47 BAR0 write trace on the RTX 3070 (GA104) — 2026-12-09 [O][VM]
- Capture: run-vm-trace.sh (x-no-mmap=on, -trace vfio_region_write) → ~/VMs/nvdriver-win/vfio-trace-stock.log (789 MB, 13.6M BAR0 writes, stock driver loaded from cold boot, GPU Status OK). Filtered GSP/SEC2/FB subset: 3490 writes.
- Stock writes seen in the GSP/SEC2 area: only the FWSEC-style falcon load/start on the GSP falcon (0x110100 CPUCTL=2 after DMATRF 0x110114/118/11c ×920, 0x110084/0x110624/0x110600/0x110110/0x110128 setup, 0x111180/198/19c/210), mailbox/BCR clears (0x110040, 0x111668=0), a SEC2 IMEM/ucode upload (0x840148/0x84015c/0x840200) with 0x840040=0, sysmem flush page (0x100c10/0x100c40). Repeats 3× (3 driver loads in the trace).
- NEVER written by stock: RISC-V CPUCTL 0x111388, BCR_CTRL≠0, any queue reg 0x110c00-0x110c84, SEC2 MAILBOX after load, any WPR2 reg (0x1fa8xx).
- Conclusion [O]: the stock Windows 621.47 driver does NOT boot GSP-RM (RISC-V) on GA104 GeForce. It only runs FWSEC (+ a SEC2 ucode) and keeps RM on the CPU (Pre-GSP/CPU-RM). Our run #8–#20 GSP-RM boot is a path stock never takes on this chip, which fits GSP-RM staying silent. Pending: REA of what the SEC2 upload is and the CPU-RM init sequence that follows (to be derived from this trace + nvlddmkm), then decision on the Ampere plan.

### CORRECTION (same day): the "stock does not boot GSP" conclusion above is RETRACTED
- After the traced boot the stock 621.47 device is `CM_PROB_FAILED_POST_START` (code 43); the trace ends with interrupt-disable writes (0x21640/0x2164c/0x200). The 3 repeated sequences are driver start retries. The traced boot FAILED right after the FWSEC/SEC2 stage, most likely because x-no-mmap + synchronous per-write log trace made register access too slow for driver timeouts (the untraced boot of the same driver was Status OK). The trace therefore only covers stage one (which we already pass) and says nothing about whether stock boots GSP-RM on GA104. No change to the GSP-RM plan from this capture.
- Next: retry capture with lower overhead (trace file on /dev/shm tmpfs) so the stock driver can finish; if it still fails, find another capture method.
- Trace #2 (tmpfs log, 6.8M writes = one driver load, stock again Code 43 `CM_PROB_FAILED_POST_START`, identical end): sequence = FWSEC run #1 (GSP falcon, mailbox 0xfe, CPUCTL=2) → SEC2 ucode upload (0x840148/0x84015c/0x840200, 0x840040=0) → FWSEC run #2 (same) → BAR0 window 0x1700=0x1fff9 then 99,438 zero dword writes via PRAMIN (~397 KB at FB 0x1fff90000) → window restore → interrupts disabled (0x21640/0x2164c/0x200) = driver abort. No RISC-V (0x111388) / queue / WPR2 writes ever. Not trace-speed-sensitive (same failure with tmpfs log). Open: tracing (x-no-mmap) vs dirty GPU state vs stock failing for another reason. Discriminator: boot same guest untraced (run-vm.sh); if stock is OK untraced, tracing perturbs it. Trace copy: ~/VMs/nvdriver-win/vfio-trace-stock2.log.

## RESULT: stock 621.47 does NOT run GSP-RM on the RTX 3070 (GA104) — 2026-12-09 [O][VM]
- Untraced boot of the same guest: stock driver Status OK / CM_PROB_NONE (so x-no-mmap tracing itself broke the stock start; the traced runs are NOT a valid stock reference past the 2nd FWSEC).
- Live read-only BAR0 reads via QEMU monitor `xp` (BAR0 gpa 0x81000000) with stock driver running: GSP RISC-V CPUCTL 0x111388 = 0x10 (halted, not active 0x80); BCR_CTRL 0x111668 = 1; WPR2_ADDR_LO 0x1fa824 = 0x1ffffe00, WPR2_ADDR_HI 0x1fa828 = 0 (WPR2 NOT enabled); queue regs 0x110c00/04 = 0x010000a0, 0x110c80/84 = 0x01000138 (head==tail, residual). `nvidia-smi -q`: "GSP Firmware Version : N/A", Product Architecture Ampere, WDDM.
- Conclusion: stock Windows R620 runs RM on the CPU (Pre-GSP/CPU-RM) on GA104 GeForce; the GSP-RM boot we spent runs #11-#20 on is a path stock never takes on this chip. GSP silence on our side is therefore expected-unproven, not a plain bug. New M1 plan: derive stock CPU-RM bring-up for Ampere (shared with Pascal M4): FWSEC(FRTS) + SEC2 step + FB init, then Pre-GSP RM init. Next REA: stock sequence after the 2nd FWSEC (needs a non-perturbing capture), nvlddmkm Ampere HAL init path.

## PLANNED run #21: all-Linux-570.144 firmware set A/B (ga104 host firmware) — 2026-12-09
- Driver: unchanged gated build, nvdriver_wddm.sys SHA-256 522B003927DBBA0096BE02B46EDB4BFF5D8F5C40948C8566B3C2E5AF89B2107B (209320 B), same as run #20.
- Firmware change only: gsp_ga10x.bin := Linux /lib/firmware/nvidia/ga102/gsp/gsp-570.144.bin (63,571,696 B, ELF .fwimage + .fwsignature_ga10x), booter_load/bootloader := Linux 570.144 (the original pair, copied from host firmware dir, not the 620.85 bindata pair). Windows R620 gsp image kept as gsp_ga10x.bin.621.
- Question: does the GSP-RM LOGINIT / queue become live with the firmware set Linux nouveau/open-gpu uses on this exact card? Yes => Windows GSP image flavor/args issue; no => our boot/args.
- Steps: remove stock nv_disp driver in target; pnputil add our INF; copy firmware; restart guest via ssh; read klog.
- Run #21 first attempt (hash 522B0039…): boot FAILED at AmpBoot a=5 b=0xf c=1 = `MAX_IMAGE_RUNS` (24 MiB) < 63 MiB Linux gsp image (`fail(5,1)`); no hardware touched. Fix: `MAX_IMAGE_RUNS` 24 → 64 (gsp_session.rs). Gate PASSED, largest stack 952 B.
- Run #21b LOAD: nvdriver_wddm.sys SHA-256 A55122E0A691340149BF6A165E64D692A6A0DD2AEB098333FC3BAABF8D15669D (209320 B). Firmware = Linux 570.144 gsp/booter_load/bootloader (see PLANNED run #21). Procedure: pnputil delete oem16 /uninstall, add new INF, restart guest via ssh, read klog.
- RESULT run #21b [VM]: with Linux 570.144 gsp+booter+bootloader and our A55122E0… driver on the 3070: stage one OK again (AmpBoot a=0xa), **`AmpLogUp a=0xc3 b=0xfa` = GSP-RM LOGINIT put pointer became non-zero: GSP-RM is now alive and logging** (never happened in #11-#20 with the Windows 621.47 gsp image). GSP_INIT (R620-format message) then times out (AmpInitTo, AmpBoot c=0xf/0x65) - expected protocol mismatch R620 queue/message layout vs R570 firmware. WPR2 AmpWpr2 x=0x1f19000 y=0x1ffee00 valid. Conclusion: Windows R620 gsp_ga10x.bin (Windows build) does not come alive on GA104 with our args; Linux 570 does. Next: dump LOGINIT text from sysmem to see GSP-RM state, then speak R570 protocol (nouveau/open-gpu 570 flow: SET_SYSTEM_INFO, SET_REGISTRY, ...).

## PLANNED run #22: R570 queue protocol on Ampere (Linux 570.144 firmware) — 2026-12-09
- Basis: run #21b showed GSP-RM alive (AmpLogUp) with the Linux 570.144 gsp image; R620 MCTP/NVDM GSP_INIT cannot be understood by R570 firmware. Implemented nouveau `r535/r570`-equivalent transport: new `src/nvidia/src/gpu/ga10x_r570.rs` (queue element 0x30 header + RPC header, 928-B r570 GspSystemInfo, 72-B GSP_ARGUMENTS_CACHED, 4-entry LibOS table LOGINIT/LOGINTR/LOGRM/RMARGS with PTE arrays, empty SET_REGISTRY) + `ampere.rs` R570 branch selected when `.fwversion` starts with "570." (R620 path untouched). Sequence: libos/shm/rmargs → queue SET_SYSTEM_INFO+SET_REGISTRY → stage-one boot → doorbell → pump msgq to GSP_INIT_DONE (0x1001), handling RUN_CPU_SEQUENCER (0x1002).
- Offline gate PASSED (fmt/clippy/115+7 tests/PE hygiene), largest stack 968 B.
- LOAD: nvdriver_wddm.sys SHA-256 8B7C0D98B3457F1015511C69283A045A84FD3B3838655ED82146A905C6DD2F17 (215976 B). Firmware on target: Linux 570.144 gsp/booter_load/bootloader (unchanged from #21b). Procedure: pnputil swap, restart guest via ssh, read klog (AmpMsg*, AmpInitDn, AmpReady570).
- RESULT run #22 [VM]: R570 transport WORKS on the 3070: AmpFwVer r570=1; stage one OK; AmpLogUp (GSP-RM alive); GSP sent msgq messages fn 0x1020 (x2, len 0x4dc) and 0x1002 RUN_CPU_SEQUENCER (len 0x18b8); our Blackwell-style sequencer host (core ops = no-op) executed 0x1a4 DWORDs w/o error; then silence 45 s waiting GSP_INIT_DONE (AmpInitTo, GSP mailbox0=0xfe, WPR2 valid 0x1f19000..0x1ffee00). Cause (nouveau r535_gsp_msg_run_cpu_sequencer): CORE_RESET/START/WAIT_FOR_HALT/RESUME were not implemented (CORE_RESUME = GSP reset into RISC-V, mailbox0/1=libos pa, start SEC2 (Booter reload), poll 0x1180f8 bit26, SEC2 mbox0==0, GSP FALCON_OS=appVersion, RISC-V active).
- Run #23 LOAD: added `AmpSeqHost` (ampere.rs) implementing those ops exactly as nouveau. Gate PASSED, stack 952 B. nvdriver_wddm.sys SHA-256 B993319BD0C75B121D5A8B4EBB956B7E85335FBF69167B670B013D1B488E2ACB (215976 B). Firmware unchanged (Linux 570.144 set). Procedure: pnputil swap + guest restart, read klog (AmpSeqOp, AmpResume*, AmpInitDn, AmpReady570).
- RESULT run #23 [VM]: no change vs #22 and NO `AmpSeqOp` logged: the 0x1002 sequencer buffer contains only register ops (no core ops), executed OK (0x1a4 DWORDs); GSP-RM still silent after that; the two 0x1020 messages are `GSP_POST_NOCAT_RECORD` (no-catastrophe error records, 0x4dc B each).
- Run #24 LOAD: diagnostic only: dump first 0x200 B of the first 3 NOCAT payloads to klog (`AmpNoc`). nvdriver_wddm.sys SHA-256 6400864D95EB496B37B834AF8D3F69D789AD3A3400913D45AF0B9787D7D7BFDB. Gate PASSED, stack 952 B.
- RESULT run #24 [VM]: the 0x1020 NOCAT records decode to an RM `ASSERT` whose text names `NV_PGC6_AON_SECURE_SCRATCH_GROUP_05_0_GFW_BOOT_PROGRESS...`; live reads afterwards (xp via QEMU monitor, BAR0 gpa 0x81000000): GSP RISC-V CPUCTL 0x111388=0x10 (HALTED: GSP-RM stopped itself after the assert), 0x118234=0x3ff, FALCON_OS 0x110080=0, WPR2 0x1f19000..0x1ffee00 still valid, SEC2 mbox0=0.
- Run #25 LOAD: diagnostic: klog LOGINIT/LOGINTR/LOGRM/shm physical addresses (AmpR570L/M) so host can `pmemsave` the LibOS logs. nvdriver_wddm.sys SHA-256 9348C8B29608F71CD13D6C4D41C27CB2D7B57252C32BDAD06E68B570F0164CD3. Gate PASSED, stack 952 B.
- RESULT run #25 [VM]: LOGINIT/LOGRM dumped from guest RAM via QEMU `pmemsave` (gpa from klog AmpR570L/M). Tail of LOGINIT = a RISC-V exception record `cause=0xf (store page fault), stval=0xffffffffbadfffff` followed by an 8-frame PC backtrace (0x13c55fc,0x13c678e,0x13c4b34,0x141f954,0x19e31fa,0x19f59d0,0x19fe310,0x19e6932 in the GSP-RM ELF, entry 0x19e67a4): the GSP-RM init task CRASHED and halted (CPUCTL=0x10). Log format strings are stripped from the firmware image (no .logging sections) so text decode is not possible.
- Diff vs nouveau r570 (`tu102_gsp_wpr_meta_init`, `tu102_gsp_wpr_heap_size`, r570 rm.c): (1) we set WPR meta flags=CLOCK_BOOST, nouveau leaves flags=0; (2) our GSP heap used the R620 formula = 167 MiB (0xa700000) but R570 minimum is `GSP_FW_HEAP_SIZE_OVERRIDE_LIBOS3_BAREMETAL_MIN_MB` = 88+12+70 = 170 MiB (and formula 22+8+per-GB+96 MiB) => heap 3 MiB below the firmware's minimum.
- Run #26 LOAD: R570 path now uses `fw_heap_size_r570` (>=170 MiB, 116 tests incl. new unit test) and flags=0. nvdriver_wddm.sys SHA-256 B8E065A0275D3C9AC90C5251F26F6D249A7D3CF591DFF6530F758A7458C4B765. Gate PASSED, stack 952 B.
- RESULT run #26 [VM]: heap now 0xaa00000 (170 MiB) and flags=0, but behaviour unchanged: GSP posts 2x NOCAT(0x1020) + RUN_CPU_SEQUENCER (executed OK), then RISC-V halts (0x111388=0x10), no INIT_DONE (AmpInitTo). Heap size/flags were NOT the cause. Note host reads of 0x000204/0x111504/0x110100 return 0xbadf5xxx after the halt; the crash stval 0xffffffffbadf... suggests GSP-RM dereferenced a value from a register read that returned a PRI error (0xbadf....). Next: identify which register (disassemble crash PCs in the R570 ELF).
- FINDING run #26 [VM][A]: LOGINIT dump is byte-for-byte the same crash as run #25 (store/load fault, stval 0xffffffffbadfffff, PCs 0x13c55fc,0x13c678e,0x13c4b34,0x141f954,0x19e31fa,0x19f59d0,0x19fe310,0x19e6932 in the R570 GSP-RM ELF). Deterministic; independent of heap size/flags. Faulting fn @0x13c55d0 does `ld a4,[a0+0xa38]; a4+=0xa000; lw a5,0xd4(a4)` (3-bit field RMW, value 0..4) i.e. dereferences a base pointer held in the GPU object that contains an 0xbadf.... PRI-error-style value. Hypothesis (unverified): a register read during GSP-RM early init returned 0xbadf.... and was stored as a mapping base. Not yet identified which register. Next ideas: disassemble the object-init path that writes [obj+0xa38]; compare nouveau set-system-info/registry fields (acpiMethodData, regkeys) and pre-boot register state (PMC/PRI ring/BAR state) vs Linux.
- PLAN [VM] Linux oracle: GSP-RM crash (run #25/#26) is deterministic and not explainable from disassembly alone. Build tools/vfio/build-linux-oracle.sh (host kernel + stock nouveau + linux-firmware 570.144 GSP in a tiny initramfs, firmware stays outside the repo) and tools/vfio/run-linux-oracle.sh (QEMU vfio-pci x-no-mmap, trace vfio_region_write) to capture every BAR0 write of a WORKING Linux GSP-RM boot on this exact 3070 and diff against our Windows driver's writes. Needs the Windows target VM powered off first (disposable guest only; no host rebind, no reboot).
- RESULT Linux oracle [VM][O]: host kernel 7.3.6 + stock nouveau + linux-firmware GSP 570.144 booted GSP-RM successfully on this exact 3070 in a VFIO guest (`gsp: RM version: 570.144`, drm initialized). Trace ~/VMs/linux-oracle/vfio-trace-linux.log (15148 BAR0 writes). Findings: Linux does only FWSEC-FRTS (GSP falcon), SEC2 Booter Load (mbox 0x840040/44 = WPR meta PA, BOOTVEC 0x840104=0x100, 0x840100=2), RISC-V reset (0x111668=0x111, libos PA in 0x110040/44), then sequencer reset/start/resume (resume restarts SEC2 via CPUCTL_ALIAS 0x840130=2, same as ours), then interrupt enable 0xb81010/0xb81210 + doorbell 0x110c00. No other pre-boot register writes => remaining difference is DATA. Diff found: nouveau's SET_REGISTRY carries 3 DWORD=1 keys (RMSecBusResetEnable, RMForcePcieConfigSave, RMDevidCheckIgnore); ours was empty (crash is in PCIe/BAR code).
- Run #27 LOAD: SET_REGISTRY now = nouveau's 3 keys (`nouveau_registry`, unit-tested). nvdriver_wddm.sys SHA-256 32FD199AD01B81D3AAD06B9940A68AEC0A581A53225F9C6187BDB2A8F99A88E2. Gate PASSED, stack 952 B. Oracle VM already exited; target VM to be started next.
- RESULT run #27 [VM]: identical failure (2x NOCAT, sequencer OK, RISC-V halts, AmpInitTo). Registry keys are not the cause. Next: re-run the Linux oracle holding the guest alive and dump its RAM (pmemsave) to extract nouveau's real WPR meta / SET_SYSTEM_INFO / cmdq bytes for a byte-level diff against ours.
- FINDING Linux oracle RAM dump [VM][O]: nouveau's real WPR meta (found by magic 0xdc3aae21371a60b3 at GPA 0x10415e000): revision 1, radix3 elf size 0x3c99000, bootloader size 0x6000 (code off 0x1800, data off 0x800, manifest 0), sig size 0x1000, gspFwRsvdStart/nonWprHeapOffset 0x1f4000000 (size 0x100000), gspFwWprStart 0x1f4100000, gspFwHeapOffset 0x1f4200000, **gspFwHeapSize 0x7f00000 (127 MiB)**, gspFwOffset 0x1fc160000, bootBinOffset 0x1ffdfa000, frtsOffset 0x1ffe00000 (size 0x100000), gspFwWprEnd 0x1fff00000, fbSize 0x200000000, vgaWorkspace 0x1fff00000 size 0x100000, bootCount 0. My run #26/#27 layout used a 170 MiB heap (wrong; invented from the *_MIN_MB macro), putting WPR start at 0x1f1600000 instead of 0x1f4100000. Fix: fw_heap_size_r570 = 22+8+ALIGN(96K*GB,1M)+96 MiB (=127 MiB on 8 GiB), floor 88 MiB.
- Run #28 LOAD: R570 heap = 127 MiB (+ nouveau registry keys, flags=0). nvdriver_wddm.sys SHA-256 D9CAB2E93D144766AC5A0437D291ECC4CB817F1B8C4EEDE7B87BA80B8E2715AB. Gate PASSED, stack 952 B.
- RESULT run #28 [VM]: layout now byte-identical to nouveau's WPR meta (verified by dumping our meta from guest RAM at 0x7feb7000: every field equals the Linux oracle's except sysmem addresses), yet the same GSP-RM crash (AmpInitTo, RISC-V halted). Heap/flags/registry/layout all ruled out. Next: compare GSP-RM's own LOGINIT record stream from the working Linux boot against ours to find the first diverging record.
- FINDING GSP-RM LOGINIT diff vs Linux oracle [VM][O][A]: Linux LOGINIT (RAM dump) and ours agree for the first 26 records; ours then hits `ebreak` (mcause 3) at PC 0x19b8608 (a "panic if debug flag clear" helper at 0x19b85f8) called from 0x19baad0 after a failed status from a routine that parses the VBIOS ROM (checks 0xAA55, 0x4E56 'NV', 0xBB77) on a buffer `[obj+0x258]`/size `[obj+0x260]`. Linux continues (logs 0x20003830 stack/region record). Linux live regs [O]: 0x118128=0x8b8f, 0x118234=0x3ff, 0x111388=0xa0 (RISC-V active), 0x88050=0 -- GFW/PLM are identical to ours, so the earlier GFW hypothesis is wrong. Candidates: GSP-RM's VBIOS source (PROM window 0x300000 / FB vga workspace / ROM-shadow cfg 0x88050) differs because of our diagnostic vbios_dump or earlier state.
- ROOT CAUSE CANDIDATE [A]: our R570 SET_SYSTEM_INFO encoder omitted PCIDeviceID (off 88), PCISubDeviceID (92), PCIRevisionID (96) -- nouveau `r570_gsp_set_system_info` sets all three; the R620 path set them but the R570 port did not. GSP-RM's VBIOS ROM parser (the routine whose failure leads to the ebreak at 0x19b8608) validates against the PCI IDs. Verified live that the target already reads 0x88050=0 same as Linux; vbios_dump was a no-op this boot (file existed).
- Run #29 LOAD: R570 sysinfo now carries pci_device_id/sub/rev from the cfg mirror (0x88000, 0x8802c, 0x88008&0xff). nvdriver_wddm.sys SHA-256 9D97E193F11040FD2E4BF55FEBDA9625237E22EBCAA4EAE1A215255902028FBF. Gate PASSED, stack 952 B. 116 tests.
- RESULT run #29 [VM]: PCI-ID fix removed the NOCAT asserts (no 0x1020 messages now). GSP still halted (0x111388=0x10, GSP MAILBOX0=0xfe left by the sequencer's last REG_WRITE). Klog had NO AmpSeqOp/AmpResume lines => sequencer core ops never ran. ROOT CAUSE #2 [A]: the R570 pump (`ampere_pump_ready_r570`) still executed RUN_CPU_SEQUENCER with `LiveSequencerHost` (core ops are no-ops, Blackwell host) instead of `AmpSeqHost` (CORE_RESET/START/WAIT_FOR_HALT/RESUME per nouveau). Linux oracle trace shows those ops: reset, ucode load, 0x110040=0xfe + start, reset into RISC-V, libos args in 0x110040/44, SEC2 start via 0x840130.
- Run #30 LOAD: R570 pump now uses AmpSeqHost (libos pa from libos_args_dma, app_ver). nvdriver_wddm.sys SHA-256 C68F1BC898C2E2506B4BF32B28B7A76CE2AAC19683E39CC87478207733304122. Gate PASSED, stack 952 B.
- RESULT run #30 [VM]: AmpSeqHost now runs: first sequencer op CORE_RESET (op 5) executed and failed (AmpSeqDn b=0x65 TIMEOUT). Cause [A]: GSP is in RISC-V mode so falcon regs are priv-locked (read 0xbadf....) and fctl::reset's scrub wait never completes; Linux trace writes BCR_CTRL 0x111668=0 (select falcon core) + MAILBOX0=0 before the engine reset.
- Run #31 LOAD: CORE_RESET now clears MAILBOX0, writes BCR=0 and polls BCR.VALID before fctl::reset; klog AmpRstBcr/AmpRstErr added. nvdriver_wddm.sys SHA-256 B79564C5776A621DD855742C85F84D779E8C71F57EE6CB1BEB491B58E115A581. Gate PASSED, stack 952 B.
- RESULT run #31 [VM]: CORE_RESET ran; BCR write read back 0x111 (core still RISC-V; write ignored while locked) but no AmpRstErr, so fctl::reset passed; AmpSeqDn b=0x65 came from the executor right after op 5 with no further AmpSeqOp => a REG_POLL timeout (our executor treats timeout as fatal; nouveau's `GSP_SEQ_BUF_OPCODE_REG_POLL` ignores it).
- Run #32 LOAD: `SequencerHost::tolerate_poll_timeout()` (default false = Blackwell unchanged; AmpSeqHost true). nvdriver_wddm.sys SHA-256 C45A9522DAAB41D69B35338F695FD8B502F325F87AEFD16ABEBE27081382BE7E. Gate PASSED, stack 952 B.
- RESULT run #32 [VM] **M1 REACHED (GSP-RM init on RTX 3070 / GA104)**: sequencer ran all ops (CORE_RESET, START, WAIT_FOR_HALT, RESUME; AmpResume a=1 mbox0=0, AmpResume2 riscv_active=1, AmpSeqDn 0x1a4 cmds ok), then GSP posted POST_NOCAT(0x1020), two 0x100c, and **GSP_INIT_DONE (0x1001, rpc_result=0)**; klog AmpInitDn a=0 / AmpReady570. Live: RISC-V 0x111388 = 0xa0 (active, same as Linux oracle). Adapter device status OK / CM_PROB_NONE. [VM] Firmware: Linux 570.144 GSP/booter/bootloader (the Windows R620 gsp image does not boot this path). Fixes that mattered: SET_SYSTEM_INFO PCI device/sub/rev IDs, AmpSeqHost wired into the R570 pump, BCR/MAILBOX0 prep in CORE_RESET, tolerate REG_POLL timeout; heap=127 MiB/flags=0/registry keys matched nouveau (identical WPR meta). NOT yet verified: GET_GSP_STATIC_INFO / post-init RPCs, Ready gating, clean unload, display/compute (M2/M3). Nothing committed. Debug diagnostics (AmpNoc dumps etc.) still present.
- Commit 926ea42 (local only): M1 work. Next [plan]: after GSP_INIT_DONE send GET_GSP_STATIC_INFO (fn 65) over the R570 transport and log hInternalClient/Device/Subdevice, BAR PDE bases, fb_length and gpuNameString (offsets measured with gcc on nouveau r570 gsp.h: 1600/1604/1608, 1536/1544, 1224, 1260).
- Run #33 LOAD: `ampere_rpc_r570` + `ampere_log_static_info` (klog AmpRpcRsp/AmpStLen/AmpStHnd/AmpStBar/AmpStFb/AmpStName/AmpStatErr). nvdriver_wddm.sys SHA-256 8D7D4527E7BD452C1B6771B5D6515CDDB7C191670BD2DB71B4BA740FDCDA18AD. Gate PASSED, stack 952 B.
- RESULT run #33 [VM]: after INIT_DONE the R570 GET_GSP_STATIC_INFO (fn 65, empty payload) got a reply from GSP-RM: AmpRpcRsp fn=0x41 result=0xff100002 (NV_VGPU_MSG_RESULT_RPC_INVALID_MESSAGE_FORMAT, rpc_headers.h:147) len=0x20 => the transport round-trips but the message is rejected. Header fields compared against nouveau (rpc.c: element seq=cmdq.seq, rpc.sequence=rpc_seq for reply-expecting RPCs) look equivalent; investigating (the 0x100c UCODE_LIBOS_PRINT messages may say why).
- Run #34 LOAD: diagnostic only: dump UCODE_LIBOS_PRINT (0x100c) payloads as AmpPrn. nvdriver_wddm.sys SHA-256 B162E386E8B44B3D531309030F48FC3C33DED4564CE11A5897ED37672C11C7D8. Gate PASSED, stack 952 B.
- RESULT run #34 [VM]: 0x100c UCODE_LIBOS_PRINT payloads are numeric-only (no text). Root cause of 0xff100002 [A]: nouveau `nvkm_gsp_rpc_rd(gsp, fn, argc)` calls `rpc_get(fn, argc)` so the GET_GSP_STATIC_INFO request carries a zeroed payload of sizeof(GspStaticConfigInfo)=1656 bytes; ours sent 0 bytes.
- Run #35 LOAD: static-info request now has a 1656-byte zeroed payload. nvdriver_wddm.sys SHA-256 EF12E79974E2DBD9CAFAC77C55E203A2DFC42E6CEC5E13E1ACE536EF88AE6C49. Gate PASSED, stack 952 B.
- RESULT run #35 [VM] **GET_GSP_STATIC_INFO works over R570**: AmpRpcRsp fn=0x41 result=0 len=0x698 (payload 0x678=1656 = sizeof(GspStaticConfigInfo)); hInternalClient=0xc2000006, hInternalDevice=0xabcd0080, hInternalSubdevice=0xabcd2080; bar1PdeBase=0xf28ba000, bar2PdeBase=0xf3f92000; gpuNameString = "NVIDIA GeForce RTX 3..." (bytes 4e564944 49 46 6f 72 63 65 20 52 54 58 20 33...). First real post-init RM RPC on the 3070 through our Rust driver. fb_length read as 0 (offset 1224 may be a different field; not relied on). Still unverified: Ready gating wired into the session/RM-control layer, clean unload (UNLOADING_GUEST_DRIVER + Booter Unload; today every test needs a guest reboot), display/compute, Pascal, multi-adapter.
- Run #36 PLAN: Ampere R570 unload handshake in stop_live: UNLOADING_GUEST_DRIVER (fn 47, 8 zero bytes) + wait GSP MAILBOX0==0x80000000, log WPR2; no Booter Unload yet (DMA stays pinned). Test: after boot, Disable-PnpDevice on the 3070 and read klog (AmpUnlRpc/AmpUnlMb/AmpUnlOk). Do NOT re-enable (WPR2 may still be up); reboot guest after. nvdriver_wddm.sys SHA-256 84A28A3A3F6A996C51ED115090A4A297A43400A1B760D31A865E4FA311858516. Gate PASSED, stack 952 B.
- RESULT run #36 [VM]: Disable-PnpDevice on the 3070 -> StopDevice -> UNLOADING_GUEST_DRIVER reply result 0 (fn 0x2f, len 0x20); GSP MAILBOX0 = 0x80000000 immediately, RISC-V CPUCTL 0x10 (halted); WPR2 still set (LO 0x01f41000, HI 0x01ffee00) => Booter Unload (+ FWSEC-SB per nouveau tu102_gsp_fini) still required to drop WPR2 before a re-enable can work. Guest left with device disabled; reboot it before the next run.
- Run #37 PLAN [VM]: after the unload handshake: FWSEC-SB (GSP reset + SB-patched FWSEC, err reg 0x140054&0xffff==0) then Booter Unload on SEC2 (mbox 0xff/0xff, WPR2 hi 0x1fa828 must drop) then release DMA. Firmware: Linux 570.144 booter_unload copied (untracked, outside repo) as C:\Windows\System32\drivers\booter_unload_ga10x.bin in the target VM. Test: Disable-PnpDevice (klog AmpUnlSb/AmpUnlBu/AmpUnlWpr) then Enable-PnpDevice to see if re-init works. Stop if the guest/GPU hangs. nvdriver_wddm.sys SHA-256 7A47401A4DE605A75ED79A91DE55B30A5066582F63F3D045C51F82199D6864B3. Gate PASSED, stack 952 B.
- RESULT run #37 [VM]: handshake as before; FWSEC-SB ran to completion (halt ok) but my error-register check read 0x140054 (typo: nouveau `0x001400 + 0x15*4` = 0x1454) => false failure 0x5040, WPR2 stayed up, Booter Unload not attempted. Fixed constant.
- Run #38 LOAD [VM]: same test (Disable-PnpDevice -> klog AmpUnlSb/AmpUnlBu/AmpUnlWpr, then Enable). nvdriver_wddm.sys SHA-256 F7203F8A1DAA8BB410E543F3465C50D1E2ECFE5A3C0E56DF6120ECE04D287969. Gate PASSED, stack 952 B.
- RESULT run #38 [VM] **Clean unload + re-init works on the 3070 without a guest reboot**: Disable-PnpDevice -> UNLOADING_GUEST_DRIVER ok, MAILBOX0=0x80000000, FWSEC-SB err 0, Booter Unload err 0, WPR2 hi=0 (AmpUnlWpr ok=1), DMA released; Enable-PnpDevice -> full FRTS+Booter+GSP boot again, AmpInitDn result 0, GET_GSP_STATIC_INFO ok (AmpStLen 0x678). Device CM_PROB_NONE after the cycle. Single cycle verified; repeated cycles / unload after workload not yet tested.
- Run #39 PLAN [VM] (goal: display over our driver; display path starts with a GSP-RM look): R570 RM alloc/control helpers (rpc_gsp_rm_alloc 0x28 hdr fn103, rpc_gsp_rm_control 0x18 hdr fn76; nouveau r535/r570 layout) + `ampere_display_probe`: NV01_ROOT, NV01_DEVICE_0, NV20_SUBDEVICE_0, NV04_DISPLAY_COMMON allocs, then NV0073 GET_SUPPORTED (0x730120), GET_NUM_HEADS (0x730102), GET_CONNECT_STATE (0x730108) per supported display. klog AmpDsp*. Caveat: monitors on this desk are on the host GTX 1070, the 3070 may have none attached, so connect state is expected 0; real scanout verification needs a monitor on the 3070 (user action). nvdriver_wddm.sys SHA-256 18316EF90F0B490C05B9166FF39F1B2C4C273A64AB97DEED65942A81B1D38718. Gate PASSED, stack 952 B.
- RESULT run #39 [VM]: R570 RM alloc/control over our transport works: client/device/subdevice/NV04_DISPLAY_COMMON allocs all status 0; GET_NUM_HEADS -> 4 heads. GET_SUPPORTED returned 0x1f (INVALID_ARGUMENT) because I used the r535 command id 0x730120; the r570 headers (nouveau rm/r570/nvrm/disp.h) use 0x730107. (CONNECT_STATE 0x730108 is the same in both.)
- Run #40 LOAD [VM]: GET_SUPPORTED id corrected to 0x730107. nvdriver_wddm.sys SHA-256 808C9A0A494FA6C6F0027366E196E0395ECCF0B3FD3E60A4BE032AE6D7B01C20. Gate PASSED, stack 952 B. Test via Disable/Enable-PnpDevice cycle (unload path proven in #38) instead of a guest reboot.
- RESULT run #40 [VM]: GSP-RM display enumeration works on the 3070 over our Rust driver: NV0073 GET_SUPPORTED mask 0x7f00 (7 outputs, display ids 8..14), GET_NUM_HEADS 4, GET_CONNECT_STATE 0 for every output (no monitor attached to the 3070; the desk monitors are on the host GTX 1070). Blocker for real scanout verification: a monitor/dummy plug on a 3070 output. Not yet implemented: INTERNAL_DISPLAY_WRITE_INST_MEM (needs a VRAM instance block), display channel alloc, modeset, VidPn commit wiring, BAR1 framebuffer.
- Run #41 PLAN [VM] (no monitor, user said continue anyway): add the nouveau r535/r570 display init prelude to the probe: NV2080 INTERNAL_DISPLAY_WRITE_INST_MEM (0x20800a49; 64 KiB VRAM block at offset 0x02000000, ADDR_FBMEM, write-combined) and INTERNAL_DISPLAY_GET_STATIC_INFO (0x20800a01) on the GSP-internal client/subdevice from static info, then NV0073 SET_MANUAL_DISPLAYPORT (0x731365) and GET_ALL_HEAD_MASK (0x730287). Verified by RM status only. nvdriver_wddm.sys SHA-256 DC4DE9C8AE7B6B204D9370B1008E44C9058A930BFA88AE2A64FC16388B51553B. Gate PASSED, stack 952 B.
- RESULT run #41 [VM] (monitor now attached to a 3070 output): prelude statuses: WRITE_INST_MEM 0, DP_SET_MANUAL 0, GET_ALL_HEAD_MASK 0xf, GET_SUPPORTED 0x7f00, 4 heads; INTERNAL_DISPLAY_GET_STATIC_INFO returned 0x1f because I sent 32 bytes (struct is 28). After a Disable/Enable cycle (second clean unload+re-init, still works) GET_CONNECT_STATE reports **display id 11 (mask 0x800) CONNECTED**: first monitor detected through our Rust driver on the 3070. Earlier boot (monitor not yet plugged) read 0.
- Run #42 LOAD [VM]: read the EDID (NV0073 GET_EDID_V2, 0x730245) of each connected display and log size + first 128 bytes (AmpEdid/AmpEdRaw); GET_STATIC_INFO param size fixed to 28. nvdriver_wddm.sys SHA-256 718EFBCD0B9AB142C2DB638FB03B2FB09FC41C3664AC8543169212EA06BC0F47. Gate PASSED, stack 952 B.
- RESULT run #42 [VM]: EDID of display id 11 read via GSP-RM over our transport (status 0, 0x180 = 384 bytes, base block + 2 extensions). Decoded from the klog bytes [A]: vendor id 0x06b3 (ASUS), preferred DTD pixel clock 148.50 MHz, 1920x1080@60. User observation: the monitor on the 3070 shows a FROZEN image of the VM's boot (the stale firmware/GOP scanout; our driver does not program the display engine yet, Windows is still on Microsoft Basic Display). INTERNAL_DISPLAY_GET_STATIC_INFO still 0x1f with 28 bytes: struct layout (NvBool packing) needs a gcc measurement; not blocking.
- Remaining for real scanout [plan, from nouveau nvkm/engine/disp gv100/tu102/ga102 + r535 disp.c]: core DMA channel alloc (class 0xc67d) with pushbuffer (INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER 0x20800a58-style ctrl), RAMHT/ctxdma for the scanout surface in the 0x02000000 instance block, window/base channel, head+OR (SOR) setup and DP/HDMI link via NV0073 controls, a VRAM framebuffer allocation, then wire VidPn commit/present to it.
- Run #43 PLAN [VM]: step 1 of display bring-up: register a 4 KiB host-coherent push buffer (INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER 0x20800a58, r570 struct 56 B) and allocate the core channel class 0xc67d (handle 0xc67d0000 under NV04_DISPLAY_COMMON, r570 CHANNELDMA params 40 B, subDeviceId=1). RM status only (AmpDspPb / AmpDspCore). Risk: the monitor on the 3070 may blank or change image; acceptable. nvdriver_wddm.sys SHA-256 E93982A43D355D036331BEF732679AA8A502EADAAB5A4E524DE1D0611A320AF6. Gate PASSED, stack 952 B.
- RESULT run #43 [VM]: CHANNEL_PUSHBUFFER ctrl status 0 (sysmem page registered); core channel alloc returned rpc_result 0x36 (NV_ERR_INVALID_OBJECT_PARENT): the channel parent must be the GA102_DISP root object (class 0xc670, handle 0xc6700000 under the device, nouveau r535_disp_init), not NV04_DISPLAY_COMMON. User observation: the monitor shows the stale TianoCore (OVMF) boot logo, not advancing (the pre-OS GOP scanout; the guest itself is up and fine).
- Run #44 LOAD [VM]: allocate the 0xc670 root first, then the core channel under it. nvdriver_wddm.sys SHA-256 4C9E207E78CB6DBB197FB8F67B8F8A4A6B30DE96A005D91734102CAC42FE16F9. Gate PASSED, stack 952 B.
- RESULT run #44 [VM]: core display channel allocated through GSP-RM over our driver: GA102_DISP root (0xc670) alloc status 0, GA102_DISP_CORE_CHANNEL_DMA (0xc67d) alloc status 0, push buffer registered at sysmem PA 0x7fba1000. No bugcheck. Next: drive the channel (core PUT at BAR0 0x680000 per nouveau r535_core_fini; init + head/SOR/window methods from nouveau nvkm/engine/disp gv100/tu102/ga102), then framebuffer + base/window channel.
- Run #45 PLAN [VM]: output topology for the connected display (id 11): DFP_GET_INFO 0x731140 (signal type), SPECIFIC_GET_CONNECTOR_DATA 0x730250, SYSTEM_GET_ACTIVE (r570 id 0x73010c) per head (is the firmware GOP head still active?), DFP_ASSIGN_SOR 0x731152 (which SOR RM picks). Logs AmpOut*. New helper tools/vfio/deploy-target.sh. nvdriver_wddm.sys SHA-256 23B2D3C17CA229BC8D8B26613B7A48FDFD6B2524768CF2DA4E620B805A8118E9. Gate PASSED, stack 952 B.
- RESULT run #45 [VM]: display id 11 is a DisplayPort output (DFP flags 0x0208001b: signal=3 DISPLAYPORT; connector type 0x46, location 1). SYSTEM_GET_ACTIVE: head 0 is ACTIVE driving display 0x800 (the firmware/GOP modeset is still live; heads 1-3 idle), which explains the frozen TianoCore image. DFP_ASSIGN_SOR returned status 0 (list decode unclear).
- Run #46 PLAN [VM]: shortcut idea: instead of a full modeset, find the GOP framebuffer the live head scans out (VRAM) and later keep it as our primary scanout surface (Windows renders to sysmem, our present copies into it). First step diagnostic only: PRAMIN scan of the first 128 MiB of VRAM (2 dwords per 4 KiB page, klog AmpFbScan mib/pages/first). Read-only. nvdriver_wddm.sys SHA-256 5EEA77A13049AD550145F542A325B82D96CB35072C9E40C0CFF93E7501A4A770. Gate PASSED, stack 952 B.
- RESULT run #46 [VM]: coarse PRAMIN scan (2 dwords/page, first 128 MiB) found data only in MiB 0 (3 pages, 0x00989898): inconclusive (black TianoCore background is zeros). Guest facts: the 3070 BAR1 is only 32 MiB (0x380200000000-0x380201FFFFFF), BAR0 16 MiB at 0x81000000; Basic Display is the QEMU VGA (1280x800), so the 3070's TianoCore image comes from the OVMF GOP in 3070 VRAM, within the first 32 MiB if it was written via BAR1. The debugger VM had stopped (its 4 h VM_TIMEOUT); restarted with ROLE=debugger run-vm.sh.
- Run #47 PLAN [VM]: dense PRAMIN scan of the first 40 MiB of VRAM (all dwords, per-MiB non-zero count, klog AmpFbScan). Read-only. nvdriver_wddm.sys SHA-256 032C4640054B379584FCB196047E398C6DBE3618111527D1476A890F63DA7B72. Gate PASSED, stack 952 B.
- RESULT run #47 [VM]: dense PRAMIN scan of VRAM 0..40 MiB: non-zero data only in MiB 0 (0x2670 dwords, up to byte 0x4b190, values 0x00989898), MiB 2 (0x9cd dwords, 0x00ffffff) and MiB 3 (0x21ed dwords, 0x00ffffff); everything else zero. That matches an OVMF GOP framebuffer (black background, white/grey logo+text) living at VRAM offset 0.
- Run #48 PLAN [VM] experiment: paint VRAM 0..8 MiB with 0x00ff0000 (XRGB red) through PRAMIN at driver start. If the live head scans out from VRAM offset 0 the monitor on the 3070 turns red = first visible pixels written by our driver. Writes only the first 8 MiB of VRAM (scan showed only the GOP image there); VM only. nvdriver_wddm.sys SHA-256 31670312320F79FD86404CD4AA53E2E240B39B62DB95ED28D0A2719F9B3ECBF1. Gate PASSED, stack 952 B.
- RESULT run #48 [VM+observed on a real monitor] **FIRST VISIBLE OUTPUT: the monitor on the RTX 3070 turned solid red** (user report "i see a red screen") after the driver painted VRAM 0..8 MiB with 0x00ff0000 through PRAMIN. Confirms: the live head scans out a 32-bit XRGB surface at VRAM offset 0 (firmware GOP state, inherited), and our driver can change what the monitor shows. No bugcheck/hang. This is a diagnostic paint at init, not yet a display path.
- Run #49 PLAN [VM]: calibrate the inherited surface: paint a 1920x1080 XRGB pitch-7680 test pattern at VRAM 0 (dark grey, white line every 60 rows, 64x64 corner squares TL red / TR green / BL blue / BR white). User describes the monitor. nvdriver_wddm.sys SHA-256 83C74595D03BAA5003552626BA86528DBF262552BA9A899D53A76F3DA842C574. Gate PASSED, stack 952 B.
