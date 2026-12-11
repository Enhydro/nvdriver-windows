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
