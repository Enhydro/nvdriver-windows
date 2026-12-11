# VM Run Protocol (manual-restart rule)

Standard protocol for every disposable-VM driver run. Evidence
tags used throughout: `[A]` static/offline analysis, `[V]` offline
test verification, `[VM]` observed on a disposable VM. Nothing in
past runs is claimed beyond its recorded evidence tag.

## The manual-restart rule (hard rule)

Agents **never** restart the guest VM. When a restart is needed
the agent stops, gives the user the exact steps below, and waits.
The user performs the restart; afterwards the agent only collects
results read-only. Agents also never restart/reboot/shut down the
host, and never touch any VM/GPU/PCI state from the host side
beyond read-only queries.

Protocol: **preflight → HANDOFF entry → USER STEPS → read-only
collect → verdict**.

## 0. Preflight (agent, read-only)

```bash
tools/vfio/preflight_host_safety.sh
python3 tools/host_safety_report.py --json
```

All scorecard rows must pass (previous boot clean or acknowledged,
`~/.nvdriver-hw-ok` present, launch gate satisfied, AER/link/IOMMU
readable) before anything is built or copied. Exit 2 means stop
and surface the scorecard to the user.

## 1. HANDOFF.md entry (agent, before the run)

Append the run entry to `HANDOFF.md` **before** asking the user to
restart anything, with exactly these fields:

```text
## <run-id> — <one-line purpose> [<evidence-tag-if-any>]

- Build SHA: <short sha of the tree being loaded>
- .sys SHA-256: <sha256 of target\package\nvdriver_wddm.sys>
- Gate file value: <gate marker file path + its SHA-256/GATE_EXIT value>
- Kick flag state: <kernel flag/variable state for this run, or "not set">
- Plan:
  1. <first change/step>
  2. <second change/step>
  3. <third change/step>
```

## 2. USER STEPS (paste-ready; the user performs any restart)

Give the user this exact block. Times are wall-clock expectations,
not guarantees — see slow-shutdown handling below.

```text
USER STEPS for run <run-id>:
1. On vm-debugger, confirm the package exists:
     dir C:\src\nvdriver-windows\target\package\nvdriver_wddm.sys
2. On vm-target (guest), install the driver:
     pnputil /add-driver C:\pkgtest\package\nvdriver_wddm.inf /install
3. Restart the guest VM now (your action; agents never restart it).
4. Wait for the guest desktop/login (typically 2-5 min; slow
   shutdowns/boot can take 9+ min — that is not a failure).
5. Reply "restarted" (or describe what you see). Do not force-reset
   a hung-looking guest without telling the agent first: a forced
   reset/power-cycle can wedge the GPU and may need a full host
   power cycle to recover. If it looks hung, note the time (t+N min
   since restart) and tell the agent instead.
```

## 3. Read-only collect (agent, after the user confirms restart)

```bash
# Poll (read-only ssh/journalctl/sysfs) until the boot marker changes:
python3 tools/vmrun/wait_and_collect.py \
    --host vm-target --deadline-seconds 600 --interval-seconds 15 --json
# Copy the klog dump read-only and analyze the run:
scp -F ~/VMs/ssh/config vm-target:'C:\Windows\Temp\nvwin_klog.txt' ./klog.txt
python3 tools/analyze_vm_run.py --klog klog.txt --expect <change-id>
python3 tools/klog_summary.py klog.txt
```

`wait_and_collect.py` classifies the outcome as `restarted_ok`,
`not_restarted_deadline_unresolved`, `hang_suspected`, or `error`.
Deadline expiry is **unresolved**, never “failed”: record
`t+N min` checkpoints, extend the deadline
(`--deadline-seconds`), and keep waiting on the human's state
report instead of assuming failure. Slow shutdown is normal.

### kd attach checklist

- [ ] kd attached over KDNET **before** the load (`Connected to
      target` in the kd log, automatic dumps enabled).
- [ ] Breakpoints for the run set and symbol path resolving.
- [ ] `g` issued to run the target; every test bounded by an
      explicit timeout.
- [ ] On bugcheck: capture `!analyze -v` output and the crash
      dump path, then stop — do not retry blindly.

## 4. Verdict (agent writes back to HANDOFF.md)

```text
## <run-id> result [<VM>]

- Outcome: <restarted_ok|not_restarted_deadline_unresolved|hang_suspected|error>
- Build SHA / .sys SHA-256: <as preflighted>
- Boot marker: <before> -> <after> (t+N min recorded)
- AER delta (correctable/nonfatal/fatal): <delta from wait_and_collect>
- klog census highlights: <top tags + last records file>
- Criteria judgement (human/agent, from the change row): <met / not met / inconclusive, citing the seen evidence>
- Artifacts: <kdlog path, klog path, crash dump path if any>
```

## Stop / abort criteria (stop immediately, record, do not retry)

- Hang: guest unresponsive past the agreed window with no boot
  marker change and no user-visible progress.
- Bugcheck (`*** Fatal System Error`, any stop code).
- TDR (`VIDEO_TDR_FAILURE`, stop `0x116`/`0x117`), including
  repeated TDR recoveries.
- New AER errors during the wait (nonfatal/fatal delta > 0).
- vfio errors in the host kernel journal (reset failures,
  AER-forwarding failures, IOMMU faults).
- Any nonzero RM status that the change did not predict.

On any stop signal: preserve the kd log and klog dump paths in
HANDOFF, state the risk before any further VM action, and wait
for explicit user direction.

## Hang evidence collection (explorer/DWM hang)

When the guest desktop is visible but `explorer.exe`/`dwm.exe`
hang (mouse works, Application Hang 1002, no bugcheck/TDR), do
not improvise guest commands ad hoc. Collect one timestamped
evidence bundle read-only instead:

```bash
python3 tools/vmrun/collect_hang_evidence.py \
    --host vm-target --out-dir ~/VMs/logs/hang-<run-label>
python3 tools/vmrun/collect_hang_evidence.py --json   # summary only
```

The bundle (`summary.json` + `raw/*.txt` under the output dir)
contains, all via read-only queries: guest boot time; Application
Hang 1002/1001, Display, dxgkrnl, Kernel-PnP, WER LiveKernelEvent,
and Dwm-Core event extracts; `explorer,dwm,csrss,winlogon`
process state (Responding/CPU/StartTime/threads); `Win32_VideoController`
adapters (ours present, OK-status primary candidates — WMI exposes
no definitive primary flag, so none is guessed); `driverquery`
rows for our driver; kd.log tail plus Kd*/Evo* tag grep; deployed
package hashes; gate/kick file presence (`nvwin_evo_gate.txt`,
`nvwin_evo_kick_ok.txt` under `\SystemRoot\System32\drivers`);
the on-guest klog file `C:\Windows\Temp\nvwin_klog.txt` copied out
over ssh and SHA-256-verified against the guest-side hash (so ring
overwrites cannot lose it); WATCHDOG dump metadata (names, sizes,
times only — dumps are never analyzed by this tool); and host-side
`journalctl -k -b` vfio/AER/reset lines, sysfs AER counters, and
the per-boot launch counter.

Classification is mechanical: `explorer_hung` when an explorer
row reports `Responding=False`, otherwise `not`. The collector
never dumps processes, breaks into the guest, restarts services,
writes the registry, or changes VM/driver state — its only writes
are the evidence files under `--out-dir`. Feed the bundle's
`guest.klog_capture` copy into `tools/klog_summary.py` /
`tools/analyze_vm_run.py` for tag-level analysis, and record the
out-dir path in the HANDOFF result entry.

## Post-sign-in one-command recipe

After the user signs in to the target guest and the desktop is
visible (the hang symptom window), the user runs exactly **one**
read-only command on the host and pastes back its first line:

```bash
python3 tools/vmrun/collect_hang_evidence.py
```

That prints the `classification:` line (e.g.
`classification: explorer_hung (collectors_ok=18/18) -> /home/.../VMs/logs/hang-20261211-033000`)
and writes the full evidence bundle to that timestamped
`~/VMs/logs/hang-<timestamp>` directory, including the copied and
hash-verified on-guest klog with vm_evidence-style decoding
(DDI-tag counts/last fields/identical-run maxima, `KdVsync`
events, `ScanC`/`QcfC`/`PresHwQ` highlights, `SetVis*` visibility
counters). The agent then analyzes the bundle read-only
(`summary.json`, `raw/guest_klog_copy.txt` via
`tools/analyze_vm_run.py --expect <change-id>`); the user never
needs to improvise guest commands or restart anything for
evidence collection.
