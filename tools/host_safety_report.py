#!/usr/bin/env python3
"""Read-only host safety preflight before any GPU-passthrough VM launch.

Motivation: the host hard-hung on 2026-12-10 23:14 during VM work
(journal ended abruptly, no shutdown/AER lines). Before launching a
passthrough VM again, a human or agent runs this preflight:

1. Previous-boot ending: the ``journalctl -b -1`` journal is checked
   for clean-shutdown markers (``Reached target Shutdown/Reboot``
   systemd lines). No markers => the previous boot ended abruptly;
   the last journal timestamp is reported.
2. ``~/.nvdriver-hw-ok`` opt-in flag file must exist. Its absence
   fails the preflight with exit 2 — hardware work is opt-in per
   host, never assumed.
3. Per-boot launch counter (JSON): after an abrupt previous boot,
   the first launch this boot records the launch and fails the
   scorecard (forcing a look at the evidence); subsequent launches
   in the same boot additionally require ``--acknowledge-crash``,
   or the preflight refuses with exit 2.
4. For each passthrough device (default ``0000:08:00.0`` and
   ``0000:08:00.1``): AER counters, PCIe link speed/width, power
   state, IOMMU group membership, and current driver binding read
   from sysfs.

This tool is strictly read-only: it never writes to sysfs, never
binds/unbinds drivers, never resets PCI devices, never starts or
stops VMs, and never reboots/shuts down/suspends anything. Its only
write is the opt-in launch-counter JSON file in the user's home.

Usage:
    python3 tools/host_safety_report.py [--json] [--acknowledge-crash]
        [--device 0000:08:00.0]... [--journal-file <path>]
        [--sysfs-root <dir>] [--flag-file <path>] [--counter-file <path>]

Exit 0 = PASS, 1 = FAIL (scorecard failures), 2 = refused to launch
(flag missing or post-crash launch without --acknowledge-crash).
Standard library only.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
from pathlib import Path
from typing import Dict, List, Optional

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_DEVICES = ["0000:08:00.0", "0000:08:00.1"]
DEFAULT_FLAG_FILE = Path.home() / ".nvdriver-hw-ok"
DEFAULT_COUNTER_FILE = Path.home() / ".nvdriver-hw-launches.json"

CLEAN_SHUTDOWN_MARKERS = [
    "Reached target Shutdown",
    "Reached target Reboot",
    "Reached target Power Off",
    "Reached target Poweroff",
    "systemd-shutdown",
    "Shutdown scheduled",
]
ISO_TS_RE = re.compile(r"\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(?:[.,]\d+)?(?:[+-]\d{2}:?\d{2}|Z)?")
SYSLOG_TS_RE = re.compile(r"^[A-Z][a-z]{2}\s+\d{1,2}\s+\d{2}:\d{2}:\d{2}")


def analyze_journal(text: str) -> Dict[str, object]:
    """Previous-boot journal ending analysis (pure text function)."""
    lines = [line for line in text.splitlines() if line.strip()]
    if not lines:
        return {
            "present": False,
            "abrupt": False,
            "clean_shutdown": False,
            "last_timestamp": None,
            "last_lines": [],
        }
    clean = any(marker.lower() in text.lower() for marker in CLEAN_SHUTDOWN_MARKERS)
    last_timestamp: Optional[str] = None
    for line in text.splitlines():
        iso = ISO_TS_RE.search(line)
        if iso:
            last_timestamp = iso.group(0)
            continue
        syslog = SYSLOG_TS_RE.match(line)
        if syslog:
            last_timestamp = syslog.group(0)
    return {
        "present": True,
        "abrupt": not clean,
        "clean_shutdown": clean,
        "last_timestamp": last_timestamp,
        "last_lines": lines[-3:],
    }


def _read_text_or_none(path: Path) -> Optional[str]:
    try:
        return path.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return None


def _parse_aer_counters(text: Optional[str]) -> Dict[str, object]:
    if text is None:
        return {"present": False, "counts": {}, "total": 0, "status_line": None}
    counts: Dict[str, int] = {}
    status_line: Optional[str] = None
    for line in text.splitlines():
        if not line.strip():
            continue
        match = re.match(r"^\s*(\d+)\s+(.+?)\s*$", line)
        if match and (counts or status_line is not None):
            counts[match.group(2)] = int(match.group(1))
        elif status_line is None and not match:
            status_line = line.strip()
        elif match:
            counts[match.group(2)] = int(match.group(1))
    return {"present": True, "counts": counts, "total": sum(counts.values()), "status_line": status_line}


def _driver_name(dev_dir: Path) -> Optional[str]:
    driver = dev_dir / "driver"
    try:
        if driver.is_symlink():
            return Path(os.readlink(driver)).name
    except OSError:
        pass
    text = _read_text_or_none(driver)
    return text.strip() if text and text.strip() else None


def _iommu_group(sysfs_root: Path, dev_dir: Path, device: str) -> Optional[str]:
    group_link = dev_dir / "iommu_group"
    try:
        if group_link.is_symlink():
            return Path(os.readlink(group_link)).name
    except OSError:
        pass
    groups_dir = sysfs_root / "kernel" / "iommu_groups"
    if groups_dir.is_dir():
        for group_dir in sorted(groups_dir.iterdir()):
            if (group_dir / "devices" / device).exists():
                return group_dir.name
    return None


def read_device_state(sysfs_root: Path, device: str) -> Dict[str, object]:
    dev_dir = Path(sysfs_root) / "bus" / "pci" / "devices" / device
    if not dev_dir.is_dir():
        return {"device": device, "present": False}
    speed = _read_text_or_none(dev_dir / "lcurrent_link_speed") or _read_text_or_none(dev_dir / "current_link_speed")
    width = _read_text_or_none(dev_dir / "lcurrent_link_width") or _read_text_or_none(dev_dir / "current_link_width")
    return {
        "device": device,
        "present": True,
        "driver": _driver_name(dev_dir),
        "iommu_group": _iommu_group(Path(sysfs_root), dev_dir, device),
        "link_speed": speed.strip() if speed else None,
        "link_width": width.strip() if width else None,
        "power_control": (_read_text_or_none(dev_dir / "power" / "control") or "").strip() or None,
        "runtime_status": (_read_text_or_none(dev_dir / "power" / "runtime_status") or "").strip() or None,
        "aer": {
            "correctable": _parse_aer_counters(_read_text_or_none(dev_dir / "aer_dev_correctable")),
            "nonfatal": _parse_aer_counters(_read_text_or_none(dev_dir / "aer_dev_nonfatal")),
            "fatal": _parse_aer_counters(_read_text_or_none(dev_dir / "aer_dev_fatal")),
        },
    }


def read_boot_id(sysfs_root: Path) -> str:
    # /sys/kernel/boot_id on most distros; /proc/sys/kernel/random/boot_id
    # where the sysfs symlink is absent (observed on this host).
    candidates = [
        Path(sysfs_root) / "kernel" / "boot_id",
        Path(sysfs_root) / "proc" / "sys" / "kernel" / "random" / "boot_id",
        Path("/proc/sys/kernel/random/boot_id"),
    ]
    for candidate in candidates:
        text = _read_text_or_none(candidate)
        if text and text.strip():
            return text.strip()
    return "unknown-boot"


def load_counter(counter_path: Path, boot_id: str) -> Dict[str, object]:
    raw = _read_text_or_none(counter_path)
    if raw:
        try:
            data = json.loads(raw)
            if isinstance(data, dict) and data.get("boot_id") == boot_id:
                return {"boot_id": boot_id, "launches": int(data.get("launches", 0))}
        except (json.JSONDecodeError, ValueError, TypeError):
            pass
    return {"boot_id": boot_id, "launches": 0}


def collect_report(
    *,
    sysfs_root: Path,
    journal_text: str,
    flag_path: Path,
    counter: Dict[str, object],
    devices: List[str],
    acknowledge_crash: bool,
) -> Dict[str, object]:
    """Scorecard from already-read inputs (no I/O beyond sysfs reads)."""
    journal = analyze_journal(journal_text)
    abrupt = bool(journal["abrupt"])
    launches = int(counter.get("launches", 0))
    blocked = bool(abrupt and launches >= 1 and not acknowledge_crash)
    flag_present = Path(flag_path).is_file()

    device_states = [read_device_state(Path(sysfs_root), d) for d in devices]
    devices_present = all(bool(s["present"]) for s in device_states)
    aer_readable = all(
        s["aer"][kind]["present"]  # type: ignore[index]
        for s in device_states if s["present"]
        for kind in ("correctable", "nonfatal", "fatal")
    ) if any(s["present"] for s in device_states) else False
    iommu_ok = all(
        s.get("iommu_group") for s in device_states if s["present"]
    ) if any(s["present"] for s in device_states) else False

    previous_clean_ok = (not abrupt) or acknowledge_crash or launches >= 1
    checks = [
        {
            "name": "previous_boot_clean_shutdown",
            "ok": previous_clean_ok,
            "detail": (
                "previous boot ended cleanly"
                if not abrupt
                else (
                    "ABRUPT previous boot (no shutdown markers)"
                    if launches == 0 and not acknowledge_crash
                    else "abrupt previous boot acknowledged/recorded"
                )
            ),
            "last_timestamp": journal["last_timestamp"],
            "journal_present": journal["present"],
        },
        {
            "name": "hw_ok_flag_present",
            "ok": flag_present,
            "detail": f"{flag_path} {'present' if flag_present else 'MISSING (opt-in flag required)'}",
        },
        {
            "name": "launch_gate",
            "ok": not blocked,
            "detail": (
                f"boot_id={counter.get('boot_id')} launches_this_boot={launches}"
                + (" BLOCKED: post-crash launch requires --acknowledge-crash" if blocked else "")
            ),
            "blocked": blocked,
            "launches_this_boot": launches,
        },
        {
            "name": "pci_devices_present",
            "ok": devices_present,
            "detail": ", ".join(
                f"{s['device']}:{'present' if s['present'] else 'ABSENT'}" for s in device_states
            ),
        },
        {
            "name": "aer_counters_readable",
            "ok": aer_readable,
            "detail": "AER sysfs files readable" if aer_readable else "AER sysfs files missing/unreadable",
        },
        {
            "name": "iommu_groups_found",
            "ok": iommu_ok,
            "detail": ", ".join(
                f"{s['device']} group={s.get('iommu_group')}" for s in device_states if s["present"]
            ) or "no devices present",
        },
    ]
    overall_ok = flag_present and not blocked and devices_present and aer_readable and iommu_ok and previous_clean_ok
    record_launch = flag_present and not blocked
    return {
        "ok": bool(overall_ok),
        "blocked": blocked,
        "record_launch": record_launch,
        "acknowledge_crash": acknowledge_crash,
        "journal": journal,
        "counter": counter,
        "devices": device_states,
        "checks": checks,
    }


def fetch_previous_boot_journal() -> str:
    """Read-only `journalctl -b -1`; empty string when unavailable."""
    try:
        proc = subprocess.run(
            ["journalctl", "-b", "-1", "-o", "short-iso", "--no-pager"],
            capture_output=True,
            text=True,
            check=False,
            timeout=60,
        )
    except (OSError, subprocess.SubprocessError):
        return ""
    return proc.stdout if proc.returncode == 0 else ""


def _print_text_report(report: Dict[str, object]) -> None:
    verdict = "PASS" if report["ok"] else "FAIL"
    print(f"Host safety preflight: {verdict}")
    for check in report["checks"]:
        mark = "PASS" if check["ok"] else "FAIL"
        print(f"  [{mark}] {check['name']}: {check['detail']}")
    journal = report["journal"]
    if journal["abrupt"]:
        print(
            "  [WARN] previous boot ended abruptly; "
            f"last journal timestamp: {journal['last_timestamp']}"
        )
        if report["record_launch"]:
            print("  [WARN] recording this launch; a second launch this boot needs --acknowledge-crash")
    for device in report["devices"]:
        if not device["present"]:
            print(f"  [INFO] {device['device']}: absent from sysfs")
            continue
        aer = device["aer"]
        print(
            f"  [INFO] {device['device']} driver={device['driver']} "
            f"iommu={device['iommu_group']} link={device['link_speed']}x{device['link_width']} "
            f"power={device['power_control']}/{device['runtime_status']} "
            f"AER correctable={aer['correctable']['total']} "
            f"nonfatal={aer['nonfatal']['total']} fatal={aer['fatal']['total']}"
        )


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Read-only host safety preflight before GPU passthrough VM launches."
    )
    parser.add_argument("--root", default=None, help="repo root (unused except for defaults)")
    parser.add_argument("--sysfs-root", default="/sys", help="sysfs root (default: /sys)")
    parser.add_argument("--journal-file", default=None,
                        help="previous-boot journal text file (default: journalctl -b -1)")
    parser.add_argument("--device", action="append", default=None,
                        help="PCI device to inspect (repeatable; default: 0000:08:00.0 and .1)")
    parser.add_argument("--flag-file", default=None, help=f"opt-in flag file (default: {DEFAULT_FLAG_FILE})")
    parser.add_argument("--counter-file", default=None, help=f"launch counter file (default: {DEFAULT_COUNTER_FILE})")
    parser.add_argument("--acknowledge-crash", action="store_true",
                        help="explicitly acknowledge the abrupt previous boot")
    parser.add_argument("--json", action="store_true", help="print JSON report")
    args = parser.parse_args(argv)

    sysfs_root = Path(args.sysfs_root)
    flag_path = Path(args.flag_file) if args.flag_file else DEFAULT_FLAG_FILE
    counter_path = Path(args.counter_file) if args.counter_file else DEFAULT_COUNTER_FILE
    devices = args.device or list(DEFAULT_DEVICES)

    if args.journal_file:
        try:
            journal_text = Path(args.journal_file).read_text(encoding="utf-8-sig", errors="replace")
        except OSError as exc:
            print(f"error: cannot read journal file: {exc}", file=sys.stderr)
            return 2
    else:
        journal_text = fetch_previous_boot_journal()

    boot_id = read_boot_id(sysfs_root)
    counter = load_counter(counter_path, boot_id)
    report = collect_report(
        sysfs_root=sysfs_root,
        journal_text=journal_text,
        flag_path=flag_path,
        counter=counter,
        devices=devices,
        acknowledge_crash=args.acknowledge_crash,
    )

    # Record the launch only when the gate lets this run proceed.
    counter_recorded = False
    if report["record_launch"]:
        new_launches = int(counter.get("launches", 0)) + 1
        try:
            counter_path.parent.mkdir(parents=True, exist_ok=True)
            counter_path.write_text(
                json.dumps({"boot_id": boot_id, "launches": new_launches}, indent=2) + "\n",
                encoding="utf-8",
            )
            counter_recorded = True
        except OSError as exc:
            print(f"warning: could not record launch counter: {exc}", file=sys.stderr)
    report["counter_recorded"] = counter_recorded

    if args.json:
        print(json.dumps(report, indent=2))
    else:
        _print_text_report(report)

    if not flag_path.is_file() or report["blocked"]:
        return 2
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
