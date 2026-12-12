# Staged Hardware-Escalation Runbook (Gates 1 → 2 → 3 → 4a deny-only → 5a/5b (true, deny-only today) → 6a–6d (proposed tokens, fail closed))

**[A]** Protocol specification only (2026-12-11, ticket G5-8;
updated after the host-crash follow-up: 4a deny-only is final,
gate 5 (true) split as 5a (RM training) / 5b (modeset) with a
live exact-token stage selector (deny-only today), plus §2.1a
host-stability and §2.1b dirty-disk preconditions; reconciled
with G5-5/G5-6/G5-7 and the G5 kernel wiring design on main
(X6 digit namespaces, D2 retired, journal rollback). No VM
was launched, no guest was touched, and no gate below was run to
write this document. Every command is paste-ready for the operator
and the user; every expected value is cited to its source in this
repository. Companion documents:
[HOST_SAFETY_PREFLIGHT.md](HOST_SAFETY_PREFLIGHT.md),
[GATE1_RM_CONTROL_AUDIT.md](GATE1_RM_CONTROL_AUDIT.md),
[GATE_ISOLATION_AUDIT.md](GATE_ISOLATION_AUDIT.md),
[FIRST_MODESET_MODEL.md](FIRST_MODESET_MODEL.md),
[GATE5_READINESS_REVIEW.md](GATE5_READINESS_REVIEW.md),
[GATE5_RM_SEQUENCE.md](GATE5_RM_SEQUENCE.md),
[GATE5_ROLLBACK.md](GATE5_ROLLBACK.md),
[SCANOUT_SURFACE_MODEL.md](SCANOUT_SURFACE_MODEL.md),
[EVO_KLOG_ANALYZER.md](EVO_KLOG_ANALYZER.md),
[KLOG_TAGS.md](KLOG_TAGS.md),
[GPU_BRINGUP_GUIDE.md](GPU_BRINGUP_GUIDE.md), and the unmerged
`wt/vmproto` VM-run protocol / hang-evidence collector (host-side
tooling named `tools/vmrun/collect_hang_evidence.py` there; this
tree adds `tools/vmrun/gate_escalation.py`, see §7).

**[A]** Evidence tags in this runbook follow `AGENTS.md` §1: `[A]`
static/offline analysis, `[V]` offline test verification, `[O]`/`[T]`
observed stock behavior, `[VM]` observed on a disposable VM, `[H]`
bare-metal silicon. A gate result may only be booked at the tag its
evidence actually supports (§8); this document itself claims `[A]`
only.

## 0. What the gates are, and are not, on the current tree

**[A]** The KMD selector is the single first byte
(`'0'..='9'`) of `C:\Windows\System32\drivers\nvwin_evo_gate.txt`,
read once per GSP boot in `evo_gate()`
(`kernel-wddm/src/gsp_session/ampere.rs:28`), so **changing the gate
digit takes effect only at the next guest boot**, and that restart
is always the user's action (§2.3). Digit meanings on this tree:

| Digit | Meaning on this tree `[A]` | Ladder step |
|---|---|---|
| absent/0 | EVO gates off (AmpDspIns only) | — |
| 1 | class list + display root + root caps + head/display readback | Gate 1 |
| 2 | Gate 1 + Core and one Window pushbuffer/channel allocation, no submission | Gate 2 |
| 3 | Gate 2 + one NOP dword kicked Core-first, then Window if consumed | Gate 3 |
| 4 | Gate 2 + NOP **and bare UPDATE** (`LegacyBareUpdate`; **MUTATING** display-engine kick) | legacy — **never 4a**, never write `4` for 4a |
| 5 | on deny-only builds: `DpTrainingDenied` (no executor) | Gate 4a (deny-only builds only) |
| 6–8 | unsupported on deny-only builds (fail closed); bare-UPDATE path on this tree | legacy — do not use |
| 9 | `LegacyExperimentDenied` (retired, fail-closed; formerly the D2 bare-UPDATE path) | **never write `9`**; §2.1 audit pins this |

**[A] X6 namespace warning (G5-7): gate numbers alias across
three namespaces — only the first is ever written to the guest
file.** Model-internal numbers must never be copied into
`nvwin_evo_gate.txt`:

| Namespace | `4` means | `5` means | Source |
|---|---|---|---|
| KMD selector digit (this table) | legacy bare UPDATE (mutating) | deny-only 4a stub | `evo_gate_model.rs` `action_for_gate` |
| G5-3 `RmGate` enum (model only) | `Gate4a` tier | `Gate5` tier | `gate5_rm_sequence_model.rs:86` |
| `hw_gate` slot (model only) | kick-count slot 4 (`GATE4A_SLOT`, `OutOfOrder` on fresh boot) | kick-count slot 5 | `first_modeset_model.rs:63`, `hw_gate.rs` |

**[A]** An operator following G5-3 vocabulary ("write 4 for
gate 4a") would arm a bare display UPDATE on the KMD. X6 is
resolved by a **separate exact-token stage file**
(`nvwin_g5_stage.txt`: `1`=5a, `2`=5b — §1/§6), outside all
three namespaces above; its `1`/`2` are not legacy digits.
Digit `5` remains the deny-only 4a stub and digits 4/9 remain
forbidden writes.

**[A]** Two consequences the operator must not miss:

1. **[A] Digit `5` is not gate 5, and on this tree it is not even
   4a.** The deny-only 4a selector (digit 5 → `DpTrainingDenied`,
   `Evo4a a=1`, no allocation reachable) exists only on the
   unmerged `wt/vmproto`-adjacent commits (`19d8da9`, `ea86d71`).
   Before any 4a run, the deployed `.sys` provenance SHA recorded
   in HANDOFF (§2.2) must be a tree containing
   `src/nvidia/src/gpu/display/evo_gate_model.rs`; on any other
   build, digit 5 submits the bare UPDATE path. Gate 5 (true)
   has **no KMD executor yet**: its selector is the separate
   exact-token stage file (§1/§6, deny-only today) and the
   training/modeset work exists only as offline models
   ([FIRST_MODESET_MODEL.md](FIRST_MODESET_MODEL.md)).
2. **[A] Gate 2 allocation resets firmware window 0 and the
   monitor went black in run #84** (comment at
   `ampere.rs:30`). Gates 2+ boots must be run with the §2.4
   Basic-Display fallback already understood by the user, because
   the guest desktop may be unreachable on the NVIDIA target while
   SSH and KD still work.

**[A]** The real ladder is **1 → 2 → 3 → 4a (deny-only) → 5a →
5b**: gate 4a is an isolation proof, not a training step. Gate
5 (true) is the umbrella for the remaining work, split per
G5-7's recommendation (§6): **5a** is RM-only link bring-up
(`ASSIGN_SOR`, `DP_CTRL` train, `DP_CONFIG_STREAM`, verify,
undo — no EVO channel allocation, no UPDATE) and **5b** is the
EVO modeset. Both stages now have a selector (exact-token
`nvwin_g5_stage.txt`, §1) but **no executor — dispatch is
deny-only today** (`G5Deny` records, §6); selecting a stage
proves denial, never training. AUX writes alone
cannot train the link: DP training is an RM source-side
sequence (Display Common controls such as `DP_CTRL` /
`DP_AUXCH_CTRL` / `DP_GET_LINK_CONFIG`, audited as mutating
gate-2+ controls in
[GATE1_RM_CONTROL_AUDIT.md](GATE1_RM_CONTROL_AUDIT.md), with
trained+aligned readback as the accept condition in
[FIRST_MODESET_MODEL.md](FIRST_MODESET_MODEL.md)) — poking AUX
bytes without that RM sequence and readback proves nothing about
the link. There will therefore be **no AUX-only training gate**:
4a deny-only confirms the selector cannot reach allocation,
kick, or UPDATE, and training lives in 5a.

**[A]** The ladder is strict: a step may start only after the
previous step's verdict (§7 decoder + §8 bookkeeping) is recorded
in HANDOFF. Gate 4a requires gate 3 recorded; 5a requires
gate 4a recorded as deny-confirmed `[VM]` on the exact build
lineage (§6) — there is no separate gate-4a training PASS to
require, because 4a by design trains nothing; 5b requires 5a
evidence first.

## 1. Selector files (exact contents and locations)

**[A]** All selector files live in `\SystemRoot\System32\drivers\`,
are read by first byte only (`load_driver_store_named`), and are
written by the operator over SSH **before** the user restarts the
guest. Write exactly one byte, no newline assumptions, no BOM.

| Guest file | Content for the step | Read by |
|---|---|---|
| `C:\Windows\System32\drivers\nvwin_evo_gate.txt` | `1` / `2` / `3` per step, `5` for gate 4a on deny-only builds only; absent means 0 (off) — never `4` or `9` | `evo_gate()` at GSP boot |
| `C:\Windows\System32\drivers\nvwin_g5_stage.txt` | exact single token `1` = 5a (RM-only), `2` = 5b (full modeset); proposed `3`=6a, `4`=6b, `5`=6c, `6`=6d (§6, fail closed today); absent/anything else (incl. extra bytes) = Disabled; deny-only today | `gate5_selector()` at GSP boot |
| `C:\Windows\System32\drivers\nvwin_evo_kick_ok.txt` | `1` required for gate 3; **absent for gates 1, 2, 4a** | `evo_kick_begin()` gate ≥ 3 only |
| `C:\Windows\System32\drivers\nvwin_evo_lock.txt` | absent or `D` before a kick; driver writes `B` before / `D` after | `evo_kick_begin()` / `evo_kick_end()` |

**[A]** Kick interlock deny reasons (`EvoSafe a=<reason>` in klog):
1 = kick file absent or not `'1'`; 2 = lock already `'B'`;
3 = second kick in the same driver load; 4 = lock write failed;
5 = no active head (`heads_before == 0`). After a hang, bugcheck,
or host crash mid-kick the lock stays `'B'` and every later boot
refuses until a **human** deletes or rewrites that file (code
comment, `ampere.rs:55`). Agents must never clear a `'B'` lock as
part of a retry.

## 2. Universal preconditions (every step, in order)

### 2.1 Host preflight and offline gate

**[A]** Nothing below starts until both pass. Print the scorecard;
exit 2 from preflight is a stop, not a retry prompt.

```bash
tools/vfio/preflight_host_safety.sh
# Only if the scorecard shows the post-abrupt-boot launch counter
# AND the §2.1a host-stability confirmation is recorded (a human
# has reviewed that abrupt boot and confirmed CPU/RAM stability):
#   tools/vfio/preflight_host_safety.sh --acknowledge-crash
NV_FULL_WDDM=1 timeout 1800s tools/vfio/gate-and-package.sh
```

**[A]** Required observations before proceeding: preflight PASS
(AER counters readable on both functions `0000:08:00.0` / `.1` —
record the three values as the run baseline, IOMMU group and
`vfio-pci` binding as shown); gate log ends `GATE_EXIT=0` and
`PACKAGE_EXIT=0` with `PKG nvdriver_wddm.sys <bytes> <sha256>`
printed (per `tools/vfio/README-gate.md`; if the log lacks the
`Compiling nvdriver-wddm` line, the build was stale and the run is
void). The `timeout 1800s` bound is the outer guard only; the
script's own gate is authoritative. (Lane fast gate vs landing
full gate, incl. the `--skip-cargo` scorecard path: see
[OFFLINE_TESTING.md](OFFLINE_TESTING.md) "Fast gate vs full
gate" — lanes do not run the 15–20 min full scorecard per
ticket; landing helpers run one full gate per batch.)

**[A] D2 precondition (blocks any VM run, G5-7):** digit `9`
formerly reached `ampere_core_channel_legacy` (Core+Window
UPDATE without the `evo_kick_begin` interlock,
[GATE5_READINESS_REVIEW.md](GATE5_READINESS_REVIEW.md) D2); on
current trees it is retired to `LegacyExperimentDenied`. The
check is a command, run against the exact source tree being
deployed (read-only):

```bash
python3 tools/vmrun/selector_audit.py --root . \
  --source-sha "$(git rev-parse HEAD)" --json > selector-audit.json
# exit 0 / ok=true required; exit 1 = NO-GO (record findings verbatim)
```

**[A]** The audit pins digit semantics against
`evo_gate_model.rs` (§0 X6 table), proves the digit-9 path is
retired/interlocked (D2), checks the `DpTrainingDenied` arm
stays deny-only, and verifies the stage selector is exact-token
with a deny-only dispatch (§6). **On current main it passes**
(`ok=true`, `d2_clear=true`, `stage_clear=true` — digit 9 maps
to `LegacyExperimentDenied` with no legacy dispatch arm); a
NO-GO verdict on the deployed tree blocks every step in this
runbook. Record the
artifact hash in HANDOFF (§2.2); the decoder consumes it as a
hard stop (§7). The gate file must never contain `9` (or `4`)
in any run; verify by read-back (§2.5 copies) every run.

### 2.1a Host stability (mandatory, user-confirmed)

**[A]** A preflight PASS is necessary but not sufficient: the
host itself must be stable enough that a crash during the run
can be attributed to the driver, not the machine. (Recorded
precedent: the host crashed during this program from a user CPU
overclock and was fixed by the user; such a boot must never be
mistaken for a driver result.)
**No step may start when any of these holds:**

- The previous host boot ended abruptly (preflight check 1) and
  the cause has not been reviewed with the user.
- The user has not confirmed CPU/RAM stability for this host
  boot (overclock state, memory configuration/XMP, and any
  stability testing since the last crash). `--acknowledge-crash`
  never substitutes for this confirmation.
- The current boot's kernel journal shows machine-check errors
  (read-only probe below; any hit is a stop for user review).

**[A]** Paste-ready host probes (read-only; run by whoever drives
the run, results recorded in HANDOFF §2.2):

```bash
tools/vfio/preflight_host_safety.sh          # previous-boot + flag + counter + AER/link
journalctl -k -b -1 --no-pager | tail -n 50   # how the previous boot actually ended
journalctl -k -b --no-pager | grep -iE 'mce:|hardware error|whea|machine check' || echo "no MCE/WHEA lines this boot"
```

**[A]** Paste-ready user confirmation (the user answers in their
own words; record date/time and the substance, not just "yes"):

```text
HOST STABILITY CONFIRMATION for run <run-id> — please confirm:
1. CPU: stock clocks, or the exact overclock in effect; if a
   recent crash was overclock-related, what changed since?
2. RAM: configuration/XMP state and any memtest/stability run
   since the last crash or config change (or "not run" — say so).
3. Thermals/power: anything abnormal (shutdowns, WHEA/MCE
   reports, PSU/cooling work) since the previous boot?
4. Previous boot: understood to have ended <cleanly | abruptly
   at <timestamp, cause>> — agreed?
Agents record this confirmation in HANDOFF; without it, the run
does not start even if preflight passes.
```

**[A]** Stability is user-attested, never agent-proven: no
offline tool run by an agent proves CPU/RAM stability, and this
runbook does not ask agents to stress, reboot, or power-cycle
the host to find out.

### 2.1b Dirty guest disk check (after abrupt host death)

**[A]** If the host died abruptly (or rebooted unclean) while a
VM was running — and before the first launch after any such
event — check both guest disks structurally, read-only, before
anything boots from them. `qemu-img check` without `--repair`
does not write to the image; `--repair`, snapshot reverts, and
disk conversion are user-decided actions, never agent steps.

```bash
# Target and debugger disks (VM_DIR defaults in tools/vfio/run-vm.sh):
qemu-img info --output=json ~/VMs/nvdriver-win/disk.qcow2
qemu-img check --output=json ~/VMs/nvdriver-win/disk.qcow2
qemu-img check --output=json ~/VMs/nvdriver-dbg/disk.qcow2
```

**[A]** Record per disk, in HANDOFF (§2.2): `errors` count
(must be 0 to proceed), leaked clusters, and corrupt entries.
Leaked clusters with zero errors are a WARN to surface to the
user, not an automatic stop; any error/corrupt entry, a missing
`qemu-img`, or a check that cannot complete is a **stop**: give
the user the output verbatim and wait for their decision (their
options may include a user-run `qemu-img check --repair` or a
snapshot decision — agents do not run them). This check proves
only qcow2 structural integrity; it says nothing about the
guest NTFS state inside, which remains UNVERIFIED (§UNVERIFIED).

### 2.2 HANDOFF entry (before any guest change)

**[A]** Append the entry to `HANDOFF.md` **before** deploying or
writing any selector file, with exactly these fields (harmonized
with the `wt/vmproto` run protocol):

```text
## <run-id> — gate <step> <one-line purpose>

- Source SHA: <git rev-parse HEAD of the tree that was built>
- .sys SHA-256: <hash printed by gate-and-package.sh>
- Gate/kick/lock before: <first bytes or "absent" for each file>
- Host AER baseline (correctable/nonfatal/fatal, .0/.1): <values>
- Host stability (§2.1a): <previous boot clean|abrupt+cause;
  user CPU/RAM confirmation substance + date/time; MCE/WHEA hits>
- Guest disk check (§2.1b): <not required (clean host boot) |
  target errors=<n> leaked=<n>; debugger errors=<n> leaked=<n>>
- Selector audit (§2.1 D2): <ok=true | NO-GO finding ids;
  selector-audit.json sha256=<hash>>
- Guest LastBootUpTime before: <value or "guest down">
- KD state before: <attached + g issued | not attached>
- Plan: deploy-inplace (label <run-id>), write gate=<digit>
  kick=<absent|1>, USER restarts guest, collect <= 8 min after
  boot marker, decode with tools/vmrun/gate_escalation.py
- Abort: bugcheck/TDR/new AER/vfio error/hang > 10 min → stop,
  preserve kd.log + klogs + hashes, no reset, no retry
```

**[A]** Update the same entry with the result (§8) before any
follow-on step. Committing HANDOFF is the orchestrator's/user's
act; this runbook does not authorize agents to push anything.

### 2.3 VM launch, KD attach, and the restart rule

```bash
# Debugger first, then target (each run-vm.sh run is bounded by
# VM_TIMEOUT, default 4 h; never raise it for a gate step):
ROLE=debugger tools/vfio/run-vm.sh run
ROLE=target   tools/vfio/run-vm.sh gpu 0000:08:00.0
# Attach KD on the debugger guest (established kdrun flow):
ssh -F ~/VMs/ssh/config vm-debugger 'schtasks /run /tn kdrun'
```

**[A]** KD is considered attached only when the debugger's
`C:\kd.log` shows the target `DbgBreakPoint` stop **and** a later
`g` (the queued command flow issues it; verify the `g` line in the
log, do not assume it), followed by normal target traffic. If KD
has not issued `g`, the target is frozen at the breakpoint and
every timeout below will mislead.

**[A] Restart rule (hard): agents never restart the guest, never
issue `system_reset`, guest `shutdown`, or host power actions.**
Deploy with `timeout 300s tools/vfio/deploy-inplace.sh <run-id>`
(no guest restart inside). When the gate digit changes, the agent
stops and gives the user this paste-ready block, then waits:

```text
USER STEPS for gate <step> run <run-id>:
1. Confirm SSH to vm-target works and the desktop/logon state is
   as expected. Note the wall-clock time.
2. Restart the guest yourself (Start menu > Restart, or in an
   elevated guest shell: shutdown /r /t 5). Do not use a QEMU
   reset/power-cycle.
3. Wait for sign-in reachable over SSH. Slow shutdown is normal
   (the recorded slow stop path took ~9 min once); note t+N min
   checkpoints instead of forcing anything.
4. Reply "restarted t+<N>min" (or describe what you see). If it
   looks hung past 10 min, say so with the elapsed time — do not
   force-reset; a forced cycle can wedge the passed-through GPU.
```

**[A]** Do **not** use `tools/vfio/deploy-target.sh` for gate runs:
its final step restarts the guest from inside, which is exactly
what this protocol forbids for agents. `deploy-inplace.sh` is the
only deploy path here.

### 2.4 Rollback without a guest restart (Basic Display fallback)

**[A]** First resort for any bad gate boot, while the guest is
still SSH-reachable: disable the NVIDIA device in the guest. The
Microsoft Basic Display / QEMU VGA path takes the desktop with
**no guest restart** (recorded precedent: `pnputil /disable-device`
on the 3070 immediately restored the VGA logon/desktop, and a
later hot `/enable-device` kept that desktop). Paste-ready in the
guest (elevated PowerShell):

```powershell
$id = (Get-PnpDevice -Class Display |
  Where-Object FriendlyName -match 'nvdriver-windows').InstanceId
pnputil /disable-device "$id"
Get-PnpDevice -Class Display | Format-Table FriendlyName, Status
```

**[A]** Companion rollback actions that never need a restart:
delete the kick file (stops any later kick this boot is already
prevented by the once-per-load interlock, but protects the next
boot), and copy out all selector files + both klogs + `kd.log`
with hashes before changing anything. Deleting the gate file only
takes effect at the next boot — it does not un-ring a gate that
already ran.

**[A]** Gate 5 (true) variant (G5-6, [GATE5_ROLLBACK.md](GATE5_ROLLBACK.md)):
once the write-ahead journal has sealed `Clean` or `LeakedSafe`,
use the journalled sequence instead of bare disable — stop the
device stack (`pnputil /stop-device <instance-id>`, bounded by
the stop budget), remove the package (`pnputil /delete-driver
nvdriver_wddm.inf /uninstall`), rescan (`pnputil /scan-devices`;
inbox Basic Display binds with no reboot), verify, and collect
klog + journal dump before any reinstall. If the journal is
`Held`, do **not** pull the driver under a held engine: take the
user confirmed-reset/power-cycle path below first. The
disable-device quick fallback above remains the gates 1–3 path
(no journal exists there); both end at Basic Display with no
guest restart.

**[A]** Restart-unavoidable rollback (guest unreachable, device
not OK, or lock `'B'` must be cleared by a human): the agent
stops, preserves whatever artifacts exist, and gives the user
this block; the user performs every step:

```text
USER ROLLBACK for run <run-id>:
1. If the guest desktop is black but SSH works, first try the
   disable-device commands above (no restart) and confirm the
   Basic Display desktop appears. Stop there if it does.
2. Otherwise note the time, then restart the guest yourself
   (Start > Restart or shutdown /r /t 5 in an elevated shell).
   Never use a QEMU reset/power-cycle.
3. After sign-in on Basic Display, confirm the 3070 is disabled
   or absent from Display devices, and tell the agent the
   elapsed time and what the screen showed.
4. Do not re-enable the 3070, delete nvwin_evo_lock.txt, or
   re-run any gate until the agent records the failure in
   HANDOFF and the orchestrator/user explicitly authorizes it.
```

### 2.5 Collection (read-only, bounded)

**[A]** Start the clock at the user's restart. Poll SSH/boot
marker read-only; collect within **8 minutes of the new boot
marker**; a guest still unresponsive at **10 minutes is a hard
stop** (§3), not a reason to extend silently — record t+N
checkpoints and surface them.

```bash
ssh -F ~/VMs/ssh/config vm-target \
  '(Get-CimInstance Win32_OperatingSystem).LastBootUpTime'
scp -F ~/VMs/ssh/config vm-target:'C:\Windows\System32\drivers\nvwin_evo_gate.txt' ./gate.txt
scp -F ~/VMs/ssh/config vm-target:'C:\Windows\System32\drivers\nvwin_evo_kick_ok.txt' ./kick.txt
scp -F ~/VMs/ssh/config vm-target:'C:\Windows\System32\drivers\nvwin_evo_lock.txt' ./lock.txt
scp -F ~/VMs/ssh/config vm-target:'C:\Windows\System32\drivers\nvwin_g5_stage.txt' ./stage.txt
scp -F ~/VMs/ssh/config vm-target:'C:\Windows\Temp\nvwin_evo_klog.txt' ./nvwin_evo_klog.txt
scp -F ~/VMs/ssh/config vm-target:'C:\Windows\Temp\nvwin_klog.txt' ./nvwin_klog.txt
scp -F ~/VMs/ssh/config vm-debugger:'C:\kd.log' ./kd.log
# Host-side run artifacts (§2.1a/§2.1b), saved at preflight time:
tools/vfio/preflight_host_safety.sh --json > preflight.json
qemu-img check --output=json ~/VMs/nvdriver-win/disk.qcow2 > qemu-target.json
qemu-img check --output=json ~/VMs/nvdriver-dbg/disk.qcow2 > qemu-debugger.json
sha256sum nvwin_evo_klog.txt nvwin_klog.txt kd.log preflight.json qemu-target.json qemu-debugger.json selector-audit.json
python3 tools/vmrun/gate_escalation.py --klog ./nvwin_evo_klog.txt \
  --kdlog ./kd.log --expect <1|2|3|4a|5|5a|5b> \
  --gate-file ./gate.txt --kick-file ./kick.txt --lock-file ./lock.txt \
  --selector-audit-json ./selector-audit.json \
  --preflight-json ./preflight.json \
  --qemu-img-check ./qemu-target.json --qemu-img-check ./qemu-debugger.json \
  --stability-attestation ./stability.txt \
  --json > verdict-g<step>.json
```

**[A]** A missing selector file copy is data (record "absent");
`scp` failing on it must not abort collection of the klogs.
Prefer `nvwin_evo_klog.txt` (per-gate flush survives ring
overwrite); fall back to `nvwin_klog.txt` and discount saturation
(see the decoder's `truncated` / ring notes).

## 3. Hard-stop signals (all steps, immediate, no retry)

**[A]** Stop the step, preserve artifacts and hashes, write the
HANDOFF result entry, and wait for explicit user/orchestrator
direction on any of:

- Bugcheck in `kd.log` (`*** Fatal System Error`, any stop code)
  or TDR (`VIDEO_TDR_FAILURE`, `0x116`/`0x117`).
- New AER errors: correctable/nonfatal/fatal counters on either
  function increased versus the §2.2 baseline, or vfio/AER error
  lines in the host journal during the run.
- vfio error (reset failure, IOMMU fault, AER-forwarding failure)
  in the host journal.
- Guest hang: no boot-marker change / no SSH / no user-visible
  progress past the user restart for **> 10 minutes**, or the
  vm_evidence hang signature in the collected klog (decoder
  `hard_stops` names it).
- Kick lock reads `'B'` after a gate ≥ 3 boot.
- Any nonzero RM/NV_STATUS the step did not predict (§4–§6).

**[A]** On a hard stop: capture `!analyze -v` output from the
existing KD session if it is still attached (read-only), copy any
crash dump **path/size** (do not analyze dumps here), and never
rebind the GPU to a stock driver or force a PCI reset to
"recover" — that decision is the user's, with the state recorded.

## 4. Gate 1 — read-only readback (digit `1`)

**[A]** Purpose: prove GSP-RM display discovery and the read-only
control set (`docs/GATE1_RM_CONTROL_AUDIT.md`: root/caps, active/
supported/hotplug masks, per-display type/OR/DFP info for
displayId `0x800`) with no channel allocation and no kick. Files:
gate `1`, kick **absent**, lock irrelevant (no kick path).

**[A]** Guest writes (after §2.1–§2.3, before the user restart):

```powershell
Set-Content -NoNewline -Path C:\Windows\System32\drivers\nvwin_evo_gate.txt -Value '1'
Remove-Item C:\Windows\System32\drivers\nvwin_evo_kick_ok.txt -ErrorAction SilentlyContinue
```

**[A]** Expected klog (`EvoGate a=gate b=windowPresentMask
c=numHeads d=numDispChannels`; statuses are NV_STATUS, `0` = OK):

| Tag | Expected |
|---|---|
| `ProbeOK` | `c=0x174` (GA104 chip id) `[A]` |
| `EvoGate` | `a=0x1` |
| `EvoRoot` | `a=0x0 b=0x0` |
| `EvoCaps` | `a=0x0` |
| `EvoAct`/`EvoSup`/`EvoHot` | masks recorded; `EvoHot b` includes `0x800` when the DP-A sink is connected `[A]` |
| `EvoTyp`/`EvoOr`/`EvoIdx`/`EvoDfp` | one `a=0x800` record per tag, `b=0x0` status |
| absent | no `EvoAlloc`, no `EvoKick` |

**[A]** PASS (decoder `--expect 1`): `EvoRoot`+`EvoCaps` present
with status 0 and no hard stop — this mirrors
`vm_evidence::derive_gates` gate 1 exactly. FAIL: any nonzero
root/caps status. WARN/inconclusive: missing tags without a
recorded failure (saturated ring first suspect — re-collect the
evo flush before concluding anything). Rollback: §2.4; gate 1 is
read-only, so a failure here is a GSP-RM/control-contract finding,
not a display-state change to undo.

## 5. Gate 2 — allocation (digit `2`) and Gate 3 — NOP kick (digit `3`)

**[A]** Gate 2 purpose: gate 1 plus retain/register the Core push
buffer, allocate Core and one Window channel, and read back
PUT/GET — nothing submitted. Files: gate `2`, kick **absent**.
Because allocation resets firmware window 0 (§0), warn the user
the NVIDIA-target desktop may go black at this boot; KD/SSH are
the observation path, and §2.4 fallback must be ready **before**
the user restarts.

**[A]** Gate 2 expected klog (on top of gate 1; `EvoGate a=0x2`):

| `EvoAlloc a=` | Meaning | Expected |
|---|---|---|
| `0x1` | Core PB registration | `b=0x0` status |
| `0x2` | Core channel alloc (retries logged; final decides) | `b=0x0` |
| `0x3` | Core PUT/GET readback | `b == c` |
| `0x20\|inst` | Window PB | `b=0x0` |
| `0x30\|inst` | Window channel alloc | `b=0x0` |
| `0x40\|inst` | Window PUT/GET readback | `b == c` |
| `EvoWinDg` | window diagnostics | absent (present ⇒ failure path) |

**[A]** PASS (decoder `--expect 2`): full Core mask (stages
1/2/3) **and** one complete Window tuple, gate 1 PASS, no hard
stop — again mirroring `vm_evidence::derive_gates` gate 2. Any
stage failure is FAIL. Rollback: §2.4 disable-device (no restart
needed to regain Basic Display); the allocation itself dies with
the driver load, so no device-state cleanup exists to undo.

**[A]** Gate 3 purpose: gate 2 plus exactly one NOP dword through
the Core channel, then — only if Core consumed its stream — the
Window channel. Files: gate `3`, kick file content `1`, lock
absent or `D` (a `'B'` lock is a §3 hard stop before the run even
starts). Guest writes additionally:

```powershell
Set-Content -NoNewline -Path C:\Windows\System32\drivers\nvwin_evo_kick_ok.txt -Value '1'
```

**[A]** Gate 3 expected klog (`EvoGate a=0x3`; fields are the low
8 hex digits only — high halves are discarded by the klog format):

| Tag | Expected |
|---|---|
| `EvoSafe` | `a=0x0` (interlock granted), later `a=0x10 b=0x1` (lock written `D`) |
| `EvoKick` Core | `a=0x1` (stage 1 = Core NOP), `d` = poll count, bits 16.. = 0 (no ring error) |
| `EvoKick` Window | `a=0x10\|inst` only after a consumed Core kick |
| `EvoSafe a=1..5` | absent (any occurrence is a denial — see §1 table) |
| lock file after | `D` |

**[A]** Verdict cap: the decoder reports **WARN at best** for
gate 3, mirroring `vm_evidence` (kick attempts are *reported, not
proven*: PUT/GET high halves and the `done << 32` bit are lost in
truncation, so a refusal record `d=1<<63` and a success can both
surface as small `d`). "Consistent" (WARN + sub-checks: EvoSafe
0 → kick → EvoSafe `0x10`, no ring-error codes `0x7d/0x7e/0x7f`
in bits 16.., kick file `1`, lock `D`) plus a human `[VM]`
observation that the device stayed `OK` with no bugcheck/TDR is
the strongest gate-3 claim allowed (§8). FAIL: any `EvoSafe`
denial, any ring-error code, lock `B`, or hard stop. Rollback:
§2.4; additionally remove the kick file so no later boot can kick,
and never clear a `B` lock without a HANDOFF-recorded human
decision.

## 6. Gate 4a — deny-only isolation, then 5a/5b (selector live, deny-only today)

### Gate 4a (selector digit `5`, deny-only builds only)

**[A] STOP — read §0 rule 1 first.** On a build whose provenance
SHA contains `evo_gate_model.rs`, digit `5` selects
`DpTrainingDenied`: the KMD records `Evo4a a=0x1` after the
gate-1 readback and reaches **no** allocation, kick, or UPDATE
(`tools/audit_gate_isolation.py` proves this dominance offline;
[GATE_ISOLATION_AUDIT.md](GATE_ISOLATION_AUDIT.md)). On every
other build digit 5 is the legacy bare-UPDATE path and must not
be written. Files for a deny-confirmation run: gate `5`, kick
**absent**.

**[A]** Expected (decoder `--expect 4a`): `EvoGate a=0x5`,
`Evo4a a=0x1`, zero `EvoAlloc`/`EvoKick` records ⇒ WARN
("deny-only confirmed; training NOT run"). Any `EvoAlloc` or
`EvoKick` in a digit-5 log is an isolation-breach FAIL: stop,
preserve, and treat the build as not-4a-safe. Digit `4` in a log
presented as 4a is likewise FAIL (legacy UPDATE path, never
relabeled).

**[A]** Why deny-only is the *final* form of 4a, not a placeholder:
AUX writes alone cannot train the link (§0). Training needs the
RM source-side sequence and its trained+aligned readback, which
belong in 5a below — so there is no future
"AUX-only training executor" to wait for, and no 4a PASS beyond
deny-confirmation may ever be claimed, in any tag. The training
acceptance bar itself (trained+aligned on every active lane,
payload covering 1920×1080@60 at 24 bpp = 3564 Mbps, from
[FIRST_MODESET_MODEL.md](FIRST_MODESET_MODEL.md)) applies to 5a,
after which 5b may allocate/kick/UPDATE.

### Gate 5 (true) umbrella — 5a/5b stages (selector live, deny-only today)

**[A] The stage selector is live; no stage has an executor.**
`gate5_selector()` reads `nvwin_g5_stage.txt` by exact
single-token match (`[b'1']` → RmOnly/5a, `[b'2']` →
FullModeset/5b, anything else → Disabled) and
`gate5_deny_dispatch()` returns Denied for every selected stage
today — the shared permit still constructs deny
(`opt_in_present: false`; persisted opt-in/lock/counter and the
journal are not wired). Selecting a stage therefore **proves
denial only**: expect one `G5Deny` record (`a` = stage code
1/2, `b` = reason code: 0 Allow, 1 NoOptIn — the only code
reachable today — 2 NeedAckCrash, 3 OutOfOrder, 4
CounterSaturated) and no training/modeset evidence. The merged
models (G5-2…G5-6, full-ladder e2e) remain offline `[V]`; nothing
in `kernel-wddm` issues the G5-3 plan yet. The protocol below is
the pre-committed bar a future executor must meet, using G5-7's
recommended split ([GATE5_READINESS_REVIEW.md](GATE5_READINESS_REVIEW.md),
"What gate 4a means now", option 2) and the wiring design
([GATE5_KERNEL_WIRING_DESIGN.md](GATE5_KERNEL_WIRING_DESIGN.md)).

**[A]** Stage-file commands (guest, elevated PowerShell; exact
one byte, no newline/BOM — extra bytes silently read as
Disabled, so read back and record the byte count):

```powershell
# Select 5a (RM-only) / 5b (full modeset) — deny-only today:
Set-Content -NoNewline -Path C:\Windows\System32\drivers\nvwin_g5_stage.txt -Value '1'
# Remove stage selection (Disabled at next boot):
Remove-Item C:\Windows\System32\drivers\nvwin_g5_stage.txt
# Verify exact token before asking the user to restart:
(Get-Item C:\Windows\System32\drivers\nvwin_g5_stage.txt).Length
Format-Hex C:\Windows\System32\drivers\nvwin_g5_stage.txt
```

**[A]** The stage file is read once at GSP boot like the legacy
gate file: changing it takes effect at the next **user** restart
(§2.3). Rollback for a stage boot is: remove the stage file
(and kick file), then either §2.4 disable-device (no restart,
Basic Display) or the user restart block — in that order of
preference. A stage file containing anything but exactly `1`
or `2` is a hard stop for evidence purposes (expected `G5Deny`
absent ⇒ the boot proves nothing about stages).

#### First deny-only stage run — user checklist (paste-ready)

**[A]** This is the user-approved first run (procedure as being
executed by the KMD lead for the current candidate; keep the two
in sync — if the HANDOFF entry for the run differs, the HANDOFF
entry wins and this checklist must be amended after). Honest
scope: deny-only dispatch — the expected result is a `G5Deny`
record and **zero** training/EVO evidence. All §2 preconditions
apply first (preflight + §2.1a stability confirmation recorded,
selector audit `ok=true` on the build tree, HANDOFF entry with
source `.sys` SHA-256 written **before** touching the VM, KD
attached with `g` only — never break in, never QEMU-monitor NMI
(ban, HANDOFF 0a187), legacy gate/kick files absent, bounded
waits, §3 stop signals).

```text
FIRST DENY-ONLY STAGE RUN — stage 1 (5a deny proof):
1. Build the candidate from main tip (NV_FULL_WDDM=1 gate, §2.1);
   run selector_audit.py on the build tree (must exit 0);
   record source SHA + .sys SHA-256 in HANDOFF.
2. In the guest (elevated PowerShell), create the stage file
   with exactly one byte, no newline, and verify it:
     Set-Content -NoNewline -Path C:\Windows\System32\drivers\nvwin_g5_stage.txt -Value '1'
     (Get-Item C:\Windows\System32\drivers\nvwin_g5_stage.txt).Length   # must print 1
     Format-Hex C:\Windows\System32\drivers\nvwin_g5_stage.txt          # must show 31
3. Disable, install, enable — no VM restart:
     $id = (Get-PnpDevice -Class Display | Where-Object FriendlyName -match 'nvdriver-windows').InstanceId
     pnputil /disable-device "$id"
     pnputil /add-driver C:\pkgtest\package\nvdriver_wddm.inf /install
     pnputil /enable-device "$id"
   (Host alternative for step 3's install: timeout 300s
   tools/vfio/deploy-inplace.sh <run-id>, then enable-device.)
4. Wait bounded (≤8 min after re-enable); collect per §2.5 and
   run the decoder with --expect 5a. Expected: G5Deny a=0x1
   b=0x1, zero EvoAlloc/EvoKick, verdict WARN (deny path).
   If G5Deny is absent, STOP — do not loop disable/enable; a
   guest restart is a user decision (§2.3), never an agent's.
5. Only if stage 1 is clean: repeat with stage file '2'
   (steps 2-4, decoder --expect 5b; expect G5Deny a=0x2 b=0x1).
6. Cleanup: Remove-Item the stage file, confirm legacy
   gate/kick files still absent, and record in HANDOFF whether
   the previous driver state was restored or the new deny-only
   driver left installed — say which, with hashes.
```

**[A]** If target SSH is unreachable at step 2, stop and give
the user the console list instead of improvising access: sign
in as `Makin` in the VM console, confirm the desktop responds,
enable the OpenSSH Server feature/service if it is off, then
report reachability. No QEMU reset, PCI reset, or host action
at any point.

**[A]** Umbrella preconditions, all mandatory before a future
executor may replace deny-only dispatch: (a) gate 4a recorded
as deny-confirmed `[VM]` on the exact build lineage (isolation
only — §0; there is no 4a training PASS); (b) selector audit
passes (§2.1, including exact-token stage + deny permit) and
the executor commit passes the offline gate (§2.1 including
§2.1a/§2.1b); (c) the shared `G5MutationPermit` is actually
wired (persisted opt-in + busy/crash lock + once latch, plus
journal) — until then every stage must keep denying, and the
model `GATE4A_SLOT` alias (§0 X6) must not be read as a selector;
(d) order discipline
adopting G5-3 over the G5-6 forward table (G5-7 X3/X4/X7): the
gate decision is evaluated **before** the first mutation, RM
display objects are allocated **before** `DP_CTRL`, and training
is RM-only with no raw AUX forward/undo writes; (e) the hardware
vblank chain is hardware-sourced — today's `KdVsync` records
come from the display-only 60 Hz **software timer**
(`kmdod/vsync.rs`, the one allowlisted synthetic source in
`docs/SYNTHETIC_EVENTS_AUDIT.md`) and must never be counted as
real vblank; (f) §2.4 fallback rehearsed with the user.

#### 5a — RM-only link bring-up (stage token `1`; no EVO, no UPDATE)

**[A]** Steps, in G5-7's recommended order
([GATE5_RM_SEQUENCE.md](GATE5_RM_SEQUENCE.md) for the control
envelope): `ASSIGN_SOR` (`0x731152`) → `DP_CTRL` train
(`0x731343`) → `DP_CONFIG_STREAM` (`0x731362`; G5-7 X2 notes no
model issues it yet — 5a must) → verify (`DP_GET_LINK_CONFIG`
`0x731360` readback equals requested lane/BW, DPCD `0x202-0x204`
lane status CR/EQ/symbol-lock/align on every active lane,
payload ≥ 3564 Mbps) → undo path exercised or at least planned
(`DP_CTRL` lane-count 0 / disable link config + OR release; no
SOR-unassign control exists). **No EVO channel allocation, no
kick, no UPDATE in 5a** — decoder `--expect 5a` FAILs on any
`EvoAlloc`/`EvoKick` record and caps at WARN otherwise, with
training sub-evidence reported but never proven from klog
(`EvoHeadLk` truncates lanes; no KMD VerifyLinkConfig outcome
record exists yet). Today a stage-`1` boot proves only denial:
expect `G5Deny a=0x1 b=0x1` (NoOptIn) and nothing else; the
decoder is strictly capped below PASS for 5a without journal
evidence (`G5Jnl`/`G5Rb`/`G5Fail` absent ⇒ WARN with that
reason), and capped at WARN even with it. Hard stops for 5a:
any `EvoAlloc`/`EvoKick` (not RM-only), absent `G5Deny` after a
verified exact-token stage file (selector not honored — stop),
or §3 signals. Precondition specific to 5a: read
`SYSTEM_GET_ACTIVE` and record "no boot display active" —
`ASSIGN_SOR` before core-channel allocation can hang when
VBIOS/GOP has lit a boot display (G5-3 OQ-4); a VFIO guest with
an unlit GPU is the expected case, but the read is still
required evidence, not an assumption. A 5a failure needs no EVO
teardown: rollback is the G5-3 RM undo prefix only.

#### 5b — EVO modeset (stage token `2`; 1920×1080@60, displayId `0x800`)

**[A]** Only after 5a evidence (trained+aligned + payload fit):
allocate Core/Window under the `NVC670` root, encode the G5-2
method streams, program via the G5-5 DDI-order scanout session
(commit is fail-open bookkeeping; residency gates programming;
latch only at vblank, complete only after latch —
[SCANOUT_SURFACE_MODEL.md](SCANOUT_SURFACE_MODEL.md)), arm the
G5-4 latched hardware vblank (ISR-latched address must match
before any counter advances), then flip. Today a stage-`2`
boot proves only denial (`G5Deny a=0x2 b=0x1`); when an
executor lands, expected evidence in one boot is: 5a readback
chain → allocation → kick/modeset,
display `0x800` records status 0, journal records (`G5Jnl`
checkpoints/seal, `G5Rb` undo outcomes, `G5Fail` — write-ahead
bisect: the last unclosed intent names a hung step,
[GATE5_ROLLBACK.md](GATE5_ROLLBACK.md)), hardware-sourced
vblank notifications. The decoder (`--expect 5b`, umbrella
`--expect 5`) caps at **WARN** forever — klog cannot prove
pixels (`vm_evidence` gate 5 policy) — and flags `KdVsync`
with `KdVsCtl` present as synthetic display-only. 5b PASS
exists only as the §8 conjunction (decoder not-FAIL + no hard
stop + human `[VM]` observation of the panel at 1920×1080@60).
Rollback: §2.4 gate-5 variant (journal-sealed stop/delete/scan
to Basic Display, no guest restart; `Held` journal ⇒ user
path first). Any bugcheck/TDR/AER/hang is §3. Open alignment
caveat (G5-7 X5): scanout offset alignment is 256 B in G5-2 vs
1024 B in G5-5 — UNVERIFIED which hardware requires; record the
programmed offset in HANDOFF either way.

### Gate 6 umbrella — 6a–6d (proposed tokens `3`–`6`, fail closed today)

**[A] Stages 6a–6d extend the exact-token stage file; every 6x
token must fail closed on current builds.** (Core model
namespace, distinct from file tokens: `Gate6Stage` codes 1–4 in
`hw_gate.rs` — StaticScanout/FlipChain/CursorGammaModeset/
Lifecycle — with `evaluate_gate6` exact-stage+epoch deny-by-
default and KMD `consult_gate6` in PresentGate; no file-token
mapping exists in the KMD yet.) Proposed tokens in
the same `nvwin_g5_stage.txt`: `3` = 6a static scanout, `4` =
6b flip chain + hardware vblank, `5` = 6c cursor/gamma/mode
change, `6` = 6d lifecycle. Today `gate5_selector()` maps only
`[b'1']`/`[b'2']`; tokens `3`–`6` read Disabled (no `G5Deny`,
no executor) — `selector_audit.py` proves this
(`STAGE6_DENIED`, `stage6_denied=true` required for `ok=true`).
Selecting a 6x token today therefore proves **nothing**; do not
write one expecting evidence. The stage-file commands, bounded
waits, collection, and rollback are exactly as for 5a/5b above
(exact 1 byte, read-back verify, user restart only, remove the
file to roll back, §2.4 Basic Display fallback). KD stays
attached with `g` only — **never break in, never inject QEMU
monitor NMI** (ban, HANDOFF 0a187: NMI bugchecks this guest).

**[A]** Per-stage preconditions: all §2 preconditions plus the
prior stage's verdict recorded (§8). 6a requires 5b evidence;
6b requires 6a; 6c requires 6b; 6d requires 6c. Bounded
timeouts: boot + collect ≤ 8 min as §2.5 for every stage; 6b
adds a ≥ 10 min AppHang-free observation window **while the
guest stays responsive** (the §3 hang > 10 min stop still
applies to an unresponsive guest — the observation clock never
extends a hang).

**[A]** Evidence fields the decoder expects (existing tags are
real; `HwVblank`/`FlipTok` formats are **proposed** — a future
executor must emit exactly these fields or this table must be
amended first):

| Stage | Decoder evidence (klog/events inputs) | PASS rule (all legs) |
|---|---|---|
| 6a static scanout | latest `SetVisN` b=1 (visible-true); guest-events AppHang(explorer/dwm)=0; panel attested ≥ 1 min | all three; latest-visible FALSE ⇒ FAIL |
| 6b flip + hw vblank | `HwVblank` ≥ 2 with a=counter strictly monotonic, b=ts non-decreasing; `FlipTok` issued (`b=0`) with ≥1 retired (`b=1`) same flip id (`c`); `ScanC` ≥2 distinct scanlines (`c`); AppHang=0; panel attested ≥ 10 min | all legs; synthetic-only vblank (`KdVsync`+`KdVsCtl`, no `HwVblank`), AppHang>0, or issued-never-retired tokens ⇒ FAIL |
| 6c cursor/gamma/mode | proposed `CursorSet`/`GammaSet`/`ModeTok` records (no emitter today); AppHang=0; panel ≥ 1 min | INCONCLUSIVE (WARN) until an emitter exists |
| 6d lifecycle | `KdStopP` records present; AppHang=0; panel ≥ 1 min | all legs; hard stops per §3 |

Formatted proposed records: `HwVblank a=<vblank_counter>
b=<ts_ms> c=<head> d=0`; `FlipTok a=<seq> b=<0 issued|1
retired> c=<flip_id> d=0`. Existing real fields the decoder
reads: `ScanC a=<calls/1024> b=<target> c=<scanline>
d=<in_vblank>`, `SetVisN a=<total> b=<visible>`, `KdVsync`
(display-only synthetic timer — never counts as hardware
vblank), `G5Deny a=<stage> b=<reason>`, journal
`G5Jnl`/`G5Rb`/`G5Fail`. Verdict vocabulary: decoder overall
`PASS`/`WARN`/`FAIL`, where **WARN ≡ INCONCLUSIVE** (a leg is
missing, nothing contrary recorded) and `FAIL` is a recorded
contrary signal (synthetic-only vblank, AppHang>0, unpaired
flip tokens, never-visible scanout, or any §3 hard stop).
6b PASS additionally requires hardware-sourced vblank **and**
zero explorer/DWM AppHang for ≥ 10 min **and** human-observed
panel ≥ 10 min — never from model digests or klog alone
(panel/AppHang legs are operator-attested inputs
`--panel-observed-minutes` / `--guest-events`, recorded-not-judged
like §2.1a). Hard stops per stage: the §3 list plus, for 6b,
the FAIL legs above; for all 6x, a non-Disabled outcome on a
build whose selector audit did not prove `stage6_denied`.

## 7. Offline decoder (`tools/vmrun/gate_escalation.py`)

**[A]** One decoder per step, stdlib-only, reading only copied-out
files (§2.5). It reuses `tools/klog_summary.py` (line grammar),
`tools/analyze_evo_klog.py` (gate 1/2 status verdicts) and
`tools/analyze_vm_run.py` (kdlog bugcheck/TDR extraction), and
mirrors `src/nvidia/src/gpu/vm_evidence.rs` (`derive_gates` caps,
hang signature, DDI tag set) for steps 3/4a/5. It also accepts
the §2.1a/§2.1b artifacts (`--preflight-json`, repeatable
`--qemu-img-check`, `--stability-attestation` recorded-not-judged)
and the §2.1 D2 selector audit (`--selector-audit-json`, from
`tools/vmrun/selector_audit.py`) as hard-stop inputs, and
reports gate 5 (true) training
sub-evidence (`EvoHeadLk` + `G5Jnl`/`G5Rb`/`G5Fail` census +
last `G5Deny` stage/reason codes) under `--expect 5|5a|5b`,
capped below PASS in all cases (5a strictly without journal
evidence). Gate-6 stages (`--expect 6a|6b|6c|6d`, inputs
`--guest-events` + `--panel-observed-minutes`) implement the
§6 PASS/WARN(≡INCONCLUSIVE)/FAIL legs exactly as tabled there.
The deny path is regression-pinned against a
synthetic recorded-shape fixture from
`tools/vmrun/gen_deny_boot_fixture.py` (gate-1 readbacks +
`G5Deny`, no alloc/kick/journal — not a real boot). One upstream
divergence is recorded, not hidden: the Rust decoder's
`vsync_event_records` can never increment (`KdVsync` is absent
from its `is_ddi_tag` list, so the counting branch is
unreachable); the Python decoder counts the `KdVsync` census
directly. Synthetic-fixture tests:
`tests/parity/test_vmrun_gate_escalation.py` (`[V]`).

```bash
python3 tools/vmrun/gate_escalation.py --klog ./nvwin_evo_klog.txt \
  --kdlog ./kd.log --expect 3 --gate-file ./gate.txt \
  --kick-file ./kick.txt --lock-file ./lock.txt        # Markdown
python3 tools/vmrun/gate_escalation.py --klog ./nvwin_evo_klog.txt \
  --expect 1 --json                                   # JSON verdict
```

**[A]** Exit codes: 0 = analysis completed (verdict is data),
2 = unreadable input, `--strict` = 1 unless overall PASS.
Overall FAIL = any hard stop (§3) or step FAIL; PASS is reachable
only for gates 1/2 from logs alone (§8). `--expect 4a` remains
the deny-only isolation check; `--expect 5a` FAILs on any EVO
allocation/kick (not RM-only) and `--expect 5b`/`5` cap the
modeset evidence at WARN; none verdicts a training PASS (§6).

## 8. Evidence-tag bookkeeping (what may be claimed afterwards)

**[A]** Book exactly this much, in the HANDOFF result entry, with
artifact paths and SHA-256 hashes attached. Anything stronger is
overclaiming and must be corrected in the entry, not in a later
summary.

| Result | May be claimed | Must not be claimed |
|---|---|---|
| Gate 1 PASS | `[VM]` read-only RM readback on GA104 (controls enumerated) | `[H]`; any display programming |
| Gate 2 PASS | `[VM]` Core+Window allocation consumed without submission | scanout, pixels, or present |
| Gate 3 WARN "consistent" | `[VM]` NOP kick attempted and consistent; lock `D`; device stayed OK (human-observed) | proven GET consumption from klog alone; `[H]` |
| Gate 4a deny WARN | `[VM]` deny-only isolation on that exact build (final form of 4a: AUX writes alone cannot train, §0/§6) | training, link lock, EVO/scanout/vblank, or `[H]` |
| 5a deny-only (today) | `[VM]` stage selected and denied (`G5Deny a=1 b=1`) on that exact build | training, link lock, or `[H]` |
| 5a RM-only (future executor) | `[VM]` RM training trained+aligned at recorded config/payload with zero EVO alloc/kick/UPDATE in the same boot | a standalone gate-4a training claim of any tag; EVO/scanout/vblank |
| 5b (future) | `[VM]` only with human-observed 1920×1080@60 panel **and** hardware-sourced vblank evidence, after 5a | PASS from klog, `KdVsync` timer records, or model digest alone; `[H]` reserved for bare metal |
| 6a (future) | `[VM]` static scanout visible-true + zero explorer/DWM AppHang in window + panel attested ≥1 min, after 5b | any claim while token `3` denies (no executor) or from model digests |
| 6b (future) | `[VM]` only with hardware-sourced vblank **and** paired flip tokens **and** ScanC progression **and** zero AppHang ≥10 min **and** human panel ≥10 min, after 6a | PASS from synthetic `KdVsync`, unpaired tokens, AppHang>0, or model digests |
| 6c (future) | `[VM]` only with cursor/gamma/mode records from a real emitter; today INCONCLUSIVE max | any PASS claim today |
| 6d (future) | `[VM]` lifecycle records (`KdStopP`) + zero AppHang + panel attested, after 6c | PASS from a single stop record alone without the other legs |

**[A]** The offline model digest
(`first_modeset_model`, `[V]`) and this runbook (`[A]`) never
upgrade any row above. A `[VM]` row also requires the §2.1/§2.2
provenance (source SHA, `.sys` SHA-256, preflight PASS, KD `g`
verified, §2.1a host-stability confirmation, and §2.1b disk
check where triggered) recorded in the same entry; without it
the row drops to `[A]`-at-best for the log contents.

## UNVERIFIED

- **[A]** Real RM training timing, sink retry behavior, and link
  margins for gate 5 (true) are UNVERIFIED; no executor exists
  yet, and no AUX-only executor is planned (§0/§6).
- **[A]** Gate 5 (true) executor and its future training/
  modeset klog outcomes are UNVERIFIED/TBD by design (§6; the
  selector itself is live exact-token and deny-only, pinned by
  `selector_audit.py`); the expected-evidence lists there are a
  bar to meet, not a description of running code. Open G5-7
  items carried into 5a/5b: X1 (NVC670 empty params), X2
  (`DP_CONFIG_STREAM` absent everywhere), X5 (256 B vs 1024 B
  scanout alignment), X8 (SOR→route/protocol glue). D2 is
  retired on current trees (digit 9 denied, §2.1) and remains
  audit-pinned.
- **[A]** Host CPU/RAM stability is user-attested only (§2.1a);
  `qemu-img check` (§2.1b) proves qcow2 structure only, never
  guest NTFS cleanliness.
- **[A]** The `wt/vmproto` collector/protocol are referenced by
  name only; their merge state at run time must be rechecked
  (`git log --all -- tools/vmrun`) before relying on their
  absence/presence.
- **[V]** The decoder's verdict caps are test-pinned on synthetic
  fixtures; no recorded real boot dump has been through it yet.

