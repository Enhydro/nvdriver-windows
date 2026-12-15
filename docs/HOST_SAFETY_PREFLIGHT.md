# Host Safety Preflight (before any GPU-passthrough VM launch)

Intended audience: any human or agent about to launch the VFIO
Windows VM on this host. The host hard-hung on 2026-12-10 at 23:14
during VM work (journal ended abruptly, no shutdown/AER lines), so a
launch is never assumed safe: run this preflight first.

## Run it

```bash
tools/vfio/preflight_host_safety.sh              # scorecard
tools/vfio/preflight_host_safety.sh --json       # machine-readable
tools/vfio/preflight_host_safety.sh --acknowledge-crash   # after an abrupt previous boot
python3 tools/host_safety_report.py --help       # all options
```

Exit codes: `0` = PASS, proceed; `1` = FAIL (scorecard failures);
`2` = refused to launch (opt-in flag missing, or post-crash launch
this boot without `--acknowledge-crash`).

## What it checks (all read-only)

1. **Previous boot ending.** Reads the `journalctl -b -1` journal
   and looks for clean-shutdown markers (`Reached target Shutdown`
   and friends). Absence means the previous boot ended abruptly;
   the last journal timestamp is reported.
2. **Opt-in hardware flag.** `~/.nvdriver-hw-ok` must exist. This is
   a deliberate per-host opt-in created by the human operator; its
   absence fails the preflight with exit 2.
3. **Per-boot launch counter** (`~/.nvdriver-hw-launches.json`).
   After an abrupt previous boot, the first launch this boot is
   recorded and the scorecard fails that check so a human looks at
   the evidence; a second launch in the same boot additionally
   requires `--acknowledge-crash` (per-run, explicit).
4. **Passthrough devices** (default `0000:08:00.0` and `.1`,
   override with repeated `--device`): present in sysfs, AER
   counters (`aer_dev_correctable/nonfatal/fatal`), PCIe link
   speed/width, power state, IOMMU group membership, and current
   driver binding.

## Abrupt-boot acknowledgement flow (campaign lesson)

The flow below is the one rehearsed after the host died abruptly
at 23:14 with no shutdown sequence in the journal
(HANDOFF.md:409). It is implemented in
`tools/host_safety_report.py:212` (`blocked = abrupt and launches >= 1
and not acknowledge_crash`) and `tools/host_safety_report.py:226`:

1. Run the preflight **without** `--acknowledge-crash` first. If the
   previous boot ended abruptly, the scorecard fails
   `previous_boot_clean_shutdown` so a human looks at the evidence
   (item 3 above). With launch counter 0 the block does not yet
   demand the flag; the campaign example stopped there and did not
   retry or launch (HANDOFF.md:182).
2. The first launching run records itself in the per-boot counter
   and warns that a second launch this boot needs the flag
   (`tools/host_safety_report.py:320`).
3. Add `--acknowledge-crash` **only when the current scorecard or
   counter requires it**, per run, never as a standing habit:
   campaign runs used it because the prior preflight explicitly
   stated the next launch requires it (HANDOFF.md:172), or because
   the counter blocked the launch (HANDOFF.md:265). Without it on
   a blocked launch the preflight refuses with exit 2 (item 3
   above; `tools/host_safety_report.py:253`).
4. The user creates `~/.nvdriver-hw-ok`; agents never create it
   (HANDOFF.md:403). Exit 2 always means stop and surface the
   scorecard.

Agents never reboot, shut down, or suspend the host to clear any
of this: "never restart the user's computer again"
(HANDOFF.md:409), restated as "No host restart actions by agents"
(HANDOFF.md:101).

## Lessons learned from the VM campaign

- **Debugger first, target second.** Every rehearsed launch
  sequence starts the debugger VM, attaches KD, and only then
  starts the target (HANDOFF.md:105, HANDOFF.md:180); the
  preflight is re-run fresh immediately before that sequence
  (HANDOFF.md:171).
- **A stale counter is not a launch approval.** A preflight that
  fails on `previous_boot_clean_shutdown` with counter 0 launched
  nothing and was not retried with the flag on the spot
  (HANDOFF.md:182).

## Safety guarantees

The preflight never writes to sysfs, never binds/unbinds drivers,
never resets PCI devices, never starts or stops VMs, and never
reboots, shuts down, or suspends anything. Its only write is the
launch-counter JSON in `$HOME`, and only when the gate lets the
launch proceed. AER/link values are reported as evidence; nonzero
counters are data for the human, while unreadable counters or a
missing IOMMU group fail the scorecard.

## Tests

`tests/parity/test_host_safety_report.py` covers journal parsing,
sysfs fixture reads, flag/counter gating, and CLI exit codes using
synthetic fixtures only — no real hardware, journal, or sysfs
access in tests.
