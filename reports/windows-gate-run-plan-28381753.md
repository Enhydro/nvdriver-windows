# Windows-gate run plan — composition tip 28381753 `[V]` Mode A

Status: **PROPOSED, not cleared for execution.** No command in this plan may run on
the debugger VM until (a) PKG-1's read-only prerequisite probe has reported back and
(b) B explicitly clears execution. This document is host-side preparation only.

Evidence class if executed as written: **`[V]` offline verification only** (Mode A).
No driver is loaded, no INF is installed, no hardware is touched. Results from this
run must never be reported as `[VM]` or `[H]`.

## 1. Pinned inputs (do not substitute)

| Item | Value |
|---|---|
| Code tip | `28381753d95610c79b7c7a35ebb8548a69571873` |
| Tree | `542251cd49d9acd9e690ef9a1e525e5fa8a0cd59` |
| Transfer archive (host-built) | `/home/pepe/.cache/nvdriver-28381753.tar.gz` |
| Archive SHA-256 | `de5f622d77f489bccb4d752ffa935ca5fdbec288d66eb95423063020c96efc82` |
| Archive size | 5,030,791 bytes |
| Sentinel file `tools\validate_all.ps1` SHA-256 at tip | `9bf5c66712d629bfefdc83026582bc25b2246300c4f432932fcd63de18d7028e` |
| VM endpoint | alias `vm-debugger` via `ssh -F /home/pepe/VMs/ssh/config` (127.0.0.1:2222) |
| VM work dir | `C:\nvdriver-gate-28381753` (fresh; must not pre-exist) |
| VM log dir | `C:\nvdriver-gate-28381753\gate-logs` |

The archive is `git archive` of the pinned tip (tracked files only, no `.git`, no
`target\`). If the archive must be rebuilt, recompute its SHA-256 and record the new
value in the run report; never transfer an archive whose hash differs from the table
above without noting it.

## 2. Hard prohibitions (stop immediately if any becomes necessary)

- No driver load or install of any kind: no `pnputil`, no `devcon`, no INF install,
  no `sc`/`net start`, no test-signing or `bcdedit` changes, no Secure Boot changes.
  `infverif /v` is verify-only and read-only; it installs nothing.
- No reboot, shutdown, restart, or logoff (`Restart-Computer`, `shutdown /r`, …) —
  ever. A hung step is killed by PID (Section 6), never by rebooting.
- Do not touch `C:\kd-observe-r49-a4.log` (no read, write, rename, or delete),
  `kd.exe`, or anything reachable via `vm-target` / port 2223. The only endpoint is
  the `vm-debugger` alias above.
- No installs or environment surgery: no `winget`/`choco`/`rustup` component adds,
  no persistent `Set-ExecutionPolicy`, no registry edits. Session-scoped
  `$env:PATH` prepends are the only allowed adjustment (Section 3), and each must be
  written into the env log.
- No source edits inside the extracted tree. The VM copy is an evidence snapshot;
  a RED result is reported, not repaired in place.
- Per-invocation `-ExecutionPolicy Bypass` only (as in `tools\validate_all.ps1:37`
  itself). Never change the machine policy.

## 3. Preconditions — PKG-1 probe results (vm-debugger, read-only)

Probe confirmed: Windows 11 build 26300; `rustc`/`cargo` 1.100.1 with `rustfmt` and
`clippy`; Python 3.12.10 at `C:\Users\Makin\AppData\Local\Programs\Python\Python312\python.exe`;
MSVC 14.44.35207 (`Hostx64\x64`); Windows Kits 10.0.26100.0 tools including
`infverif.exe` at `C:\Program Files (x86)\Windows Kits\10\Tools\10.0.26100.0\x64\infverif.exe`
and x64 `signtool`; `Inf2Cat` x86 only; `cargo-wdk` absent (not needed — `build_sys.ps1`
uses plain `cargo build`) `[V]`.

Critical probe finding: a fresh SSH session does **not** inherit the interactive
user PATH. `python`, `cargo`, `llvm-dlltool`, `link`/`lib`, and `infverif` are
unreachable until prepended. **Every** PowerShell invocation in Sections 4-5 must
begin with this session-scoped prepend block (each `ssh` call is a fresh session),
and the resolved paths must appear in the env log:

```powershell
$msvcBin = (Get-ChildItem "C:\Program Files\Microsoft Visual Studio\2022\*\VC\Tools\MSVC\14.44.35207\bin\Hostx64\x64" -Directory | Select-Object -First 1).FullName
$env:PATH = "C:\Users\Makin\.cargo\bin;C:\Users\Makin\AppData\Local\Programs\Python\Python312;C:\Program Files\LLVM\bin;$msvcBin;C:\Program Files (x86)\Windows Kits\10\Tools\10.0.26100.0\x64;$env:PATH"
```

(If the MSVC glob resolves to nothing, STOP: BLOCKED-PREREQ. Record `$msvcBin` in the
env log.) This prepend is session-scoped only — no persistent PATH changes.

Abort conditions before Step 1: any of `rustc`, `cargo`, `rustfmt`, `cargo clippy`,
`python`, `llvm-dlltool`, `link`, `lib` fails to resolve after the prepend →
BLOCKED-PREREQ, stop, report. `infverif` is confirmed present by the probe `[V]`; if it
fails to resolve after prepend during Step 3, that is a CLI error under Section 7
(PATH fix, max 3 tries), not a silent skip.

`Inf2Cat` note: **no step in this plan calls Inf2Cat** (it is x86-only on this host,
and catalog signing via `tools\package_driver.ps1` is out of scope for this gate).
`signtool` is likewise not invoked. If B later wants packaging, that needs its own
plan revision and clear.

## 4. Transfer the pinned tree (host → VM), sha-verified

Host side (Linux, from the composition worktree `/home/pepe/nvdriver-wt/composition-landing`):

```bash
# Archive already built and pinned in Section 1. Rebuild ONLY if missing:
# git archive --format=tar.gz -o /home/pepe/.cache/nvdriver-28381753.tar.gz 28381753d95610c79b7c7a35ebb8548a69571873
sha256sum /home/pepe/.cache/nvdriver-28381753.tar.gz
# must print de5f622d77f489bccb4d752ffa935ca5fdbec288d66eb95423063020c96efc82
scp -F /home/pepe/VMs/ssh/config /home/pepe/.cache/nvdriver-28381753.tar.gz vm-debugger:C:/nvdriver-gate-28381753.tar.gz
```

VM side (PowerShell, stop on first mismatch):

```powershell
if (Test-Path C:\nvdriver-gate-28381753) { throw "work dir already exists - STOP" }
(Get-FileHash C:\nvdriver-gate-28381753.tar.gz -Algorithm SHA256).Hash.ToLower()
# must equal de5f622d77f489bccb4d752ffa935ca5fdbec288d66eb95423063020c96efc82
New-Item -ItemType Directory C:\nvdriver-gate-28381753, C:\nvdriver-gate-28381753\gate-logs | Out-Null
tar -xzf C:\nvdriver-gate-28381753.tar.gz -C C:\nvdriver-gate-28381753
Set-Location C:\nvdriver-gate-28381753
(Get-FileHash tools\validate_all.ps1 -Algorithm SHA256).Hash.ToLower()
# must equal 9bf5c66712d629bfefdc83026582bc25b2246300c4f432932fcd63de18d7028e
```

Any hash mismatch = transfer failure. Report it; do not proceed on an unverified tree.
Record both hashes and byte counts into `gate-logs\01-transfer-verify.txt`.

## 5. Ordered gate steps (VM side, PowerShell, from `C:\nvdriver-gate-28381753`)

Every block below starts with the Section 3 prepend block. Every step writes its full
output to its log file and its exit code to its `.exit.txt` file. Host-side, wrap each
`ssh` invocation in `timeout <step-limit + 60>` so the host can never hang forever.

### Step E — environment capture (timeout 120 s) → `gate-logs\00-env.txt`

```powershell
<Section 3 prepend block>
$PSVersionTable.PSVersion.ToString()
[System.Environment]::OSVersion.VersionString
"MSVC_BIN=$msvcBin"
rustc --version; cargo --version; rustfmt --version; cargo clippy --version
python --version
where.exe llvm-dlltool; where.exe link; where.exe lib; where.exe infverif
```

Abort check: if `rustc`, `cargo`, `rustfmt`, `cargo clippy`, `python`,
`llvm-dlltool`, `link`, or `lib` does not resolve → BLOCKED-PREREQ, stop.

### Step 1 — `tools\validate_all.ps1` (timeout 1800 s) → `gate-logs\02-validate_all.log` (+ `.err.log`, `.exit.txt`)

The gate definition itself, unmodified. Internally it runs: fmt (workspace), fmt
(kernel-wddm), clippy `-D warnings`, `cargo test --workspace`, offline INF lint
(`tools\check_inf_lint.py` on `packaging\inf\nvdriver_wddm.inf`), `tools\build_sys.ps1`
(release build → `target\wddm\nvdriver_wddm.sys`), then the PE check plus gate
self-tests. Success marker in the log: `=== ALL 7/7 VALIDATION GATES PASSED ===` `[V]`
(at the pinned tip `28381753`).

```powershell
<Section 3 prepend block>
$p = Start-Process powershell.exe -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-File','.\tools\validate_all.ps1' -WorkingDirectory (Get-Location).Path -RedirectStandardOutput .\gate-logs\02-validate_all.log -RedirectStandardError .\gate-logs\02-validate_all.err.log -PassThru -NoNewWindow
if (-not $p.WaitForExit(1800000)) {
  Get-CimInstance Win32_Process -Filter "ParentProcessId=$($p.Id)" | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
  $p.Kill()
  "TIMEOUT 1800s pid=$($p.Id)" | Out-File .\gate-logs\02-validate_all.exit.txt
  exit 124
}
"exit=$($p.ExitCode)" | Out-File .\gate-logs\02-validate_all.exit.txt
```

Timeout = FAIL-TIMEOUT, reported as such. Never reboot to clear a hung step.

### Step 2 — PE gate, explicit rerun on the built `.sys` (timeout 300 s each)

Only if Step 1 produced `target\wddm\nvdriver_wddm.sys` (otherwise NOT-RUN, report).

```powershell
<Section 3 prepend block>
python tools\check_kernel_module.py target\wddm\nvdriver_wddm.sys   # -> gate-logs\03-pe-check.log
python tests\kernel-module-gate\test_pe_gate_cases.py -v            # -> gate-logs\03-pe-gate-tests.log
python tests\kernel-module-gate\test_g5b_executor_contract.py       # -> gate-logs\03-executor-contract.log
(Get-FileHash target\wddm\nvdriver_wddm.sys -Algorithm SHA256).Hash.ToLower()  # -> gate-logs\03-sys-hash.txt
```

Record each exit code beside its log. The `.sys` hash must also match the
`Built … SHA-256:` line printed by `build_sys.ps1` inside the Step 1 log.

### Step 3 — `infverif /v` (timeout 120 s) → `gate-logs\04-infverif.log` (+ exit code)

```powershell
<Section 3 prepend block>
& "C:\Program Files (x86)\Windows Kits\10\Tools\10.0.26100.0\x64\infverif.exe" /v packaging\inf\nvdriver_wddm.inf
```

Verify-only; installs nothing. Probe confirmed `infverif` present `[V]`, so a
command-not-found here is a CLI error under Section 7 (PATH fix only), not SKIPPED.
No step calls `Inf2Cat` or `signtool`.

## 6. Timeouts at a glance

| Step | Limit | On expiry |
|---|---|---|
| E env capture | 120 s | kill tree, report TIMEOUT |
| 1 validate_all | 1800 s | kill tree (Section 5 snippet), report TIMEOUT |
| 2 each PE command | 300 s | kill that process, report TIMEOUT |
| 3 infverif | 120 s | kill, report TIMEOUT |

Kill means only the recorded PID tree (`ParentProcessId` children of the started
process). Never kill `sshd`, never reboot, never broaden the kill set.

## 7. Three-tries rule (CLI errors only)

- Retry budget: **max 3 attempts per step**, attempts counted in the report.
- Retryable: CLI invocation errors only — command-not-found, PATH resolution,
  argument typos, transient SSH drops before the command started.
- A retry may fix PATH/arguments only. It must be the same check, same flags,
  same tree. Every attempt (including failed ones) goes in the logs and report.
- **Never retry**: a RED gate result (clippy/test/PE/infverif failure), a timeout,
  or a hash mismatch. Those are findings to report, not obstacles to route around.
- Changing flags, skipping sub-checks, or editing source on the VM to reach green
  voids the run. Any such need = stop and report to A/B for a plan revision.

## 8. Artifacts and harvest

VM-side artifacts (all under `C:\nvdriver-gate-28381753`):

- `gate-logs\00-env.txt`, `01-transfer-verify.txt`, `02-validate_all.log`,
  `02-validate_all.err.log`, `02-validate_all.exit.txt`, `03-pe-check.log`,
  `03-pe-gate-tests.log`, `03-executor-contract.log`, `03-sys-hash.txt`,
  `04-infverif.log` (+ exit codes recorded with each)
- `target\wddm\nvdriver_wddm.sys`

Host-side harvest (after all steps, whatever their results):

```bash
mkdir -p /home/pepe/.cache/gate-logs/win28381753
scp -F /home/pepe/VMs/ssh/config "vm-debugger:C:/nvdriver-gate-28381753/gate-logs/*" /home/pepe/.cache/gate-logs/win28381753/
scp -F /home/pepe/VMs/ssh/config vm-debugger:C:/nvdriver-gate-28381753/target/wddm/nvdriver_wddm.sys /home/pepe/.cache/gate-logs/win28381753/
sha256sum /home/pepe/.cache/gate-logs/win28381753/nvdriver_wddm.sys
# must equal the VM-reported hash in 03-sys-hash.txt and the build_sys.ps1 log line
```

Leave the VM work dir and archive in place until A/B accept the report. Delete
nothing on the VM before harvest, and nothing at all without an explicit instruction.

## 9. Report template (to A and B, evidence tag `[V]`)

```
Windows gate run — tip 28381753 / tree 542251cd — Mode A [V], no driver loaded
Transfer: archive sha256 PASS/FAIL (value), sentinel sha256 PASS/FAIL (value)
Step E env: PASS/BLOCKED-PREREQ (missing: none|names); MSVC_BIN=<resolved path>
Step 1 validate_all: PASS/FAIL/TIMEOUT, exit=<n>, attempts=<n>, marker present=?
Step 2 PE check: ... exit=<n> attempts=<n>
Step 2 PE gate tests: ...   Step 2 executor contract: ...
.sys: size=<n> sha256=<value> (VM) == (host after harvest)? 
Step 3 infverif /v: PASS/FAIL, exit=<n>, attempts=<n>
Deviations from plan: none | list (each deviation is stated, none hidden)
Artifacts: /home/pepe/.cache/gate-logs/win28381753/ (+ VM paths)
```

## 10. Standing reminders

- This plan authorizes nothing by itself. Execution waits for PKG-1 probe review
  and B's explicit clear.
- `[V]` only. A green run here says the gate passes on a Windows host with the
  documented toolchain; it says nothing about VM or hardware behavior, because no
  driver was loaded and no device was touched.
- Windows version at probe time: Windows 11 build 26300. If the VM image changes
  before execution, the env step (Step E) is the detection point — investigate
  mismatches there before trusting later steps.

## 11. B CLEAR addendum (execution authorization, supersedes conflicting plan text)

B cleared the Windows Mode A gate on `vm-debugger` for exact tip
`28381753d95610c79b7c7a35ebb8548a69571873` / tree `542251cd49d9acd9e690ef9a1e525e5fa8a0cd59`,
tagged `[V]`, with these conditions that override earlier sections where they differ:

- Set `NV_FULL_WDDM=1` in the session environment before running the gate
  (`build_sys.ps1` then builds with `--no-default-features`, the full WDDM miniport).
- PATH prepend (session-scoped, before any `cargo`/`python`): Python 3.12 dir,
  `C:\Program Files\LLVM\bin`, `%USERPROFILE%\.cargo\bin`. The fuller probe-based
  prepend in Section 3 (adds MSVC `Hostx64\x64` and Kits Tools x64) is retained as a
  superset; every resolved path is logged in Step E.
- Run `tools\validate_all.ps1` **once**. It already runs `build_sys.ps1` and the PE
  gate internally. Then run `infverif.exe /v` on `packaging\inf\nvdriver_wddm.inf`
  **only**.
- Therefore Section 5 Step 2 (explicit PE rerun) is **not executed** in this run;
  the PE evidence is the copy inside the single `validate_all.ps1` run. Capturing
  the built `.sys` size + SHA-256 (read-only `Get-FileHash`) is still required for
  the report.
- Do not run `package_driver.ps1`, `gate-and-package.sh`, or `test_sign.ps1`.
  Do not load the driver, no `pnputil`, no `vm-target`/port 2223, no KD commands,
  no touch of `C:\kd-observe-r49-a4.log`, no reboot. Leave `r15` and the debugger
  running. Leftover `pkg1_probe` scripts may stay.
- Inf2Cat: neither `validate_all.ps1` nor `build_sys.ps1` calls it; no script change
  is required. (`package_driver.ps1` would take the first `inf2cat.exe` with no x64
  filter; that x86 binary is not part of this run.)
- Report: `.sys` size and SHA-256, `validate_all` exit, `infverif` exit. This is not
  a main fast-forward.

Execution order under this clear: transfer+verify (Section 4) → Step E env capture
with abort check → Step 1 `validate_all.ps1` once with `NV_FULL_WDDM=1` → `.sys`
size/hash capture → Step 3 `infverif /v` → harvest (Section 8) → report (Section 9).
