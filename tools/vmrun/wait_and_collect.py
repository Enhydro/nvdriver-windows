#!/usr/bin/env python3
"""Wait-and-collect poller for manually-restarted VM runs (read-only).

New user rule: agents NEVER restart the guest VM. When a restart is
needed the agent stops, tells the user the exact steps, and waits;
the user performs the restart; the agent then only collects results
read-only. This tool is that collection half: given a baseline boot
marker (or capturing one at start) and a deadline, it polls —
via a command-runner abstraction whose real mode shells out to
``ssh``/``journalctl`` **read-only** commands only — until the boot
marker changes or the deadline passes, recording a timeline
(poll times, vfio reset counts, AER counters, boot marker, klog
copy path) as JSON.

Outcome states (never ``failed`` just for slowness):

- ``restarted_ok``: the boot marker changed.
- ``not_restarted_deadline_unresolved``: deadline passed with the
  marker unchanged — the restart may simply be slow (record
  t+N min and wait for the human; do not assume failure).
- ``hang_suspected``: AER nonfatal/fatal counters increased during
  the wait, or a vfio reset storm (>= 5 resets) was observed.
- ``error``: the boot marker could never be read (transport/tool
  failure), so no judgement is possible.

This tool never issues shutdown/reset/start/stop commands of any
kind. Standard library only.
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path
from typing import Callable, Dict, List, Optional, Tuple

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

import host_safety_report  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
DEFAULT_HOST = "vm-target"
DEFAULT_DEVICE = "0000:08:00.0"
DEFAULT_KLOG_COPY_PATH = r"C:\Windows\Temp\nvwin_klog.txt"
RESET_STORM_THRESHOLD = 5

Runner = Callable[[List[str]], Tuple[int, str, str]]


class SubprocessRunner:
    """Real runner: executes read-only commands, captures output."""

    def __call__(self, argv: List[str]) -> Tuple[int, str, str]:
        proc = subprocess.run(argv, capture_output=True, text=True, check=False)
        return proc.returncode, proc.stdout, proc.stderr


def _ssh_prefix(host: str) -> List[str]:
    return ["ssh", "-F", str(Path.home() / "VMs" / "ssh" / "config"), host]


def poll_boot_marker(runner: Runner, host: str) -> Optional[str]:
    """Guest LastBootUpTime via read-only WMI query, or None on failure."""
    argv = _ssh_prefix(host) + [
        "powershell -NoProfile -Command "
        "\"(Get-CimInstance Win32_OperatingSystem).LastBootUpTime.ToString('o')\""
    ]
    rc, out, _err = runner(argv)
    marker = out.strip().splitlines()[-1].strip() if out.strip() else ""
    return marker if rc == 0 and marker else None


def poll_vfio_resets(runner: Runner, host: str, since_iso: str) -> Optional[int]:
    """Count kernel-journal lines mentioning reset since a timestamp."""
    argv = _ssh_prefix(host) + [
        f"journalctl -k --since '{since_iso}' --no-pager -q"
    ]
    rc, out, _err = runner(argv)
    if rc != 0:
        return None
    return sum(1 for line in out.splitlines() if "reset" in line.lower())


def read_aer_totals(sysfs_root: Path, device: str) -> Dict[str, int]:
    """AER correctable/nonfatal/fatal totals from local sysfs (read-only)."""
    dev_dir = Path(sysfs_root) / "bus" / "pci" / "devices" / device
    totals: Dict[str, int] = {}
    for kind, filename in (
        ("correctable", "aer_dev_correctable"),
        ("nonfatal", "aer_dev_nonfatal"),
        ("fatal", "aer_dev_fatal"),
    ):
        text = host_safety_report._read_text_or_none(dev_dir / filename)
        totals[kind] = int(host_safety_report._parse_aer_counters(text)["total"])
    return totals


def wait_and_collect(
    *,
    runner: Runner,
    sysfs_root: Path,
    host: str = DEFAULT_HOST,
    device: str = DEFAULT_DEVICE,
    baseline_marker: Optional[str] = None,
    deadline_s: float = 600,
    interval_s: float = 15,
    klog_copy_path: str = DEFAULT_KLOG_COPY_PATH,
    now_fn: Callable[[], float] = time.time,
    sleep_fn: Callable[[float], None] = time.sleep,
) -> Dict[str, object]:
    """Poll until the boot marker changes or the deadline passes."""
    start = now_fn()
    since_iso = datetime.fromtimestamp(start, tz=timezone.utc).isoformat()
    baseline_aer = read_aer_totals(Path(sysfs_root), device)

    baseline = baseline_marker
    if baseline is None:
        baseline = poll_boot_marker(runner, host)

    polls: List[Dict[str, object]] = []
    reset_events: List[Dict[str, object]] = []
    last_reset_count: Optional[int] = None
    final_marker: Optional[str] = None
    marker_read_ok = baseline is not None
    outcome = "error"

    while True:
        elapsed = now_fn() - start
        marker = poll_boot_marker(runner, host)
        if marker is not None:
            marker_read_ok = True
            final_marker = marker
        resets = poll_vfio_resets(runner, host, since_iso)
        aer = read_aer_totals(Path(sysfs_root), device)
        polls.append(
            {
                "t_s": round(elapsed, 3),
                "wall_iso": datetime.fromtimestamp(
                    start + elapsed, tz=timezone.utc
                ).isoformat(),
                "boot_marker": marker,
                "vfio_resets": resets,
                "aer": aer,
            }
        )
        if resets is not None and resets != last_reset_count:
            if last_reset_count is not None:
                reset_events.append({"t_s": round(elapsed, 3), "vfio_resets": resets})
            last_reset_count = resets

        if baseline is not None and marker is not None and marker != baseline:
            outcome = "restarted_ok"
            break
        if elapsed >= deadline_s:
            break
        sleep_fn(interval_s)

    final_aer = read_aer_totals(Path(sysfs_root), device)
    aer_delta = {
        kind: final_aer[kind] - baseline_aer[kind]
        for kind in ("correctable", "nonfatal", "fatal")
    }
    max_resets = max(
        (int(p["vfio_resets"]) for p in polls if p["vfio_resets"] is not None),
        default=0,
    )

    if outcome != "restarted_ok":
        if not marker_read_ok:
            outcome = "error"
        elif (
            aer_delta["nonfatal"] > 0
            or aer_delta["fatal"] > 0
            or max_resets >= RESET_STORM_THRESHOLD
        ):
            outcome = "hang_suspected"
        else:
            outcome = "not_restarted_deadline_unresolved"

    return {
        "outcome": outcome,
        "host": host,
        "device": device,
        "baseline_marker": baseline,
        "final_marker": final_marker,
        "started_iso": since_iso,
        "deadline_s": deadline_s,
        "interval_s": interval_s,
        "elapsed_s": round(now_fn() - start, 3),
        "klog_copy_path": klog_copy_path,
        "aer_baseline": baseline_aer,
        "aer_final": final_aer,
        "aer_delta": aer_delta,
        "vfio_reset_max": max_resets,
        "vfio_reset_events": reset_events,
        "polls": polls,
    }


def _print_text_report(report: Dict[str, object]) -> None:
    print(f"outcome: {report['outcome']}")
    print(f"host={report['host']} device={report['device']} elapsed={report['elapsed_s']}s")
    print(f"boot marker: {report['baseline_marker']} -> {report['final_marker']}")
    print(f"AER delta: {report['aer_delta']} (vfio reset max: {report['vfio_reset_max']})")
    print(f"klog copy path: {report['klog_copy_path']}")
    print(f"polls: {len(report['polls'])}")


EXIT_CODES = {
    "restarted_ok": 0,
    "not_restarted_deadline_unresolved": 4,
    "hang_suspected": 5,
    "error": 1,
}


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Poll (read-only) until a manually restarted VM's boot marker changes."
    )
    parser.add_argument("--host", default=DEFAULT_HOST, help="ssh host alias (default: vm-target)")
    parser.add_argument("--device", default=DEFAULT_DEVICE, help="PCI device BDF for AER reads")
    parser.add_argument("--baseline-marker", default=None,
                        help="known previous boot marker (captured at start when omitted)")
    parser.add_argument("--deadline-seconds", type=float, default=600,
                        help="overall deadline in seconds (default: 600)")
    parser.add_argument("--interval-seconds", type=float, default=15,
                        help="poll interval in seconds (default: 15)")
    parser.add_argument("--klog-copy-path", default=DEFAULT_KLOG_COPY_PATH,
                        help="guest path the collected klog will be copied from")
    parser.add_argument("--sysfs-root", default="/sys", help="sysfs root (default: /sys)")
    parser.add_argument("--json", action="store_true", help="print JSON timeline report")
    args = parser.parse_args(argv)

    report = wait_and_collect(
        runner=SubprocessRunner(),
        sysfs_root=Path(args.sysfs_root),
        host=args.host,
        device=args.device,
        baseline_marker=args.baseline_marker,
        deadline_s=args.deadline_seconds,
        interval_s=args.interval_seconds,
        klog_copy_path=args.klog_copy_path,
    )
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        _print_text_report(report)
    return EXIT_CODES.get(str(report["outcome"]), 1)


if __name__ == "__main__":
    raise SystemExit(main())
