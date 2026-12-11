#!/usr/bin/env python3
"""Unit tests for the VM run wait-and-collect poller.

Everything is faked: a scripted command runner (no ssh), a fake
clock (no real sleeping), and a fixture sysfs tree (no hardware).
Real-runner subprocess coverage is limited to `--help`.
"""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from vmrun.wait_and_collect import wait_and_collect  # noqa: E402

TOOL = ROOT / "tools" / "vmrun" / "wait_and_collect.py"
DEVICE = "0000:08:00.0"


class FakeClock:
    def __init__(self, start: float = 1000.0):
        self.t = start
        self.sleeps = 0
        self.on_sleep = None

    def now(self) -> float:
        return self.t

    def sleep(self, seconds: float) -> None:
        self.t += seconds
        self.sleeps += 1
        if self.on_sleep:
            self.on_sleep(self.sleeps)


class FakeRunner:
    """Scripted (rc, stdout, stderr) queues keyed by command content."""

    def __init__(self, markers, resets):
        self.markers = list(markers)
        self.resets = list(resets)
        self.calls = []

    @staticmethod
    def _next(queue):
        if len(queue) > 1:
            return queue.pop(0)
        return queue[0]

    def __call__(self, argv):
        joined = " ".join(argv)
        self.calls.append(joined)
        if "LastBootUpTime" in joined:
            value = self._next(self.markers)
            if value is None:
                return 255, "", "ssh: connect failed"
            return 0, value + "\n", ""
        if "journalctl" in joined:
            count = self._next(self.resets)
            return 0, "\n".join(["vfio reset event"] * int(count)) + "\n", ""
        return 0, "", ""


def make_sysfs(root: Path, nonfatal: int = 0) -> Path:
    sysfs = root / "sys"
    dev = sysfs / "bus" / "pci" / "devices" / DEVICE
    dev.mkdir(parents=True, exist_ok=True)
    (dev / "aer_dev_correctable").write_text(
        "Correctable Error Reported\n 0 BadTLP\n", encoding="utf-8"
    )
    (dev / "aer_dev_nonfatal").write_text(
        f"Non-Fatal Error Reported\n {nonfatal} Undetected_Internal_Error\n",
        encoding="utf-8",
    )
    (dev / "aer_dev_fatal").write_text(
        "Fatal Error Reported\n 0 DPC\n", encoding="utf-8"
    )
    return sysfs


def set_nonfatal(sysfs: Path, count: int) -> None:
    path = sysfs / "bus" / "pci" / "devices" / DEVICE / "aer_dev_nonfatal"
    path.write_text(
        f"Non-Fatal Error Reported\n {count} Undetected_Internal_Error\n",
        encoding="utf-8",
    )


class WaitAndCollectTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        self.sysfs = make_sysfs(self.root)
        self.clock = FakeClock()

    def collect(self, markers, resets=(0,), deadline=600, interval=60, baseline=None, on_sleep=None):
        self.clock.on_sleep = on_sleep
        return wait_and_collect(
            runner=FakeRunner(markers, list(resets)),
            sysfs_root=self.sysfs,
            baseline_marker=baseline,
            deadline_s=deadline,
            interval_s=interval,
            now_fn=self.clock.now,
            sleep_fn=self.clock.sleep,
        )

    def test_slow_restart_9_minutes(self):
        # Baseline capture consumes markers[0]; polls then see A at
        # t=0..480 (9 polls), B at t=540 (the 9-minute mark).
        markers = ["boot-A"] * 10 + ["boot-B"]
        report = self.collect(markers, deadline=600, interval=60)
        self.assertEqual(report["outcome"], "restarted_ok")
        self.assertEqual(report["baseline_marker"], "boot-A")
        self.assertEqual(report["final_marker"], "boot-B")
        self.assertEqual(report["elapsed_s"], 540)
        self.assertEqual(len(report["polls"]), 10)

    def test_no_restart_deadline_unresolved_never_failed(self):
        report = self.collect(["boot-A"], deadline=120, interval=60)
        self.assertEqual(report["outcome"], "not_restarted_deadline_unresolved")
        self.assertNotIn("failed", report["outcome"])
        self.assertEqual(report["final_marker"], "boot-A")
        self.assertEqual(len(report["polls"]), 3)

    def test_aer_increment_suspects_hang(self):
        def bump(sleep_count):
            if sleep_count == 2:
                set_nonfatal(self.sysfs, 1)

        report = self.collect(["boot-A"], deadline=120, interval=60, on_sleep=bump)
        self.assertEqual(report["outcome"], "hang_suspected")
        self.assertEqual(report["aer_delta"]["nonfatal"], 1)

    def test_vfio_reset_storm_suspects_hang(self):
        report = self.collect(["boot-A"], resets=(0, 0, 7), deadline=60, interval=30)
        self.assertEqual(report["outcome"], "hang_suspected")
        self.assertEqual(report["vfio_reset_max"], 7)
        self.assertTrue(report["vfio_reset_events"])

    def test_marker_unreadable_is_error(self):
        report = self.collect([None], deadline=60, interval=30)
        self.assertEqual(report["outcome"], "error")

    def test_supplied_baseline_changes_immediately(self):
        report = self.collect(["boot-B"], baseline="boot-A")
        self.assertEqual(report["outcome"], "restarted_ok")
        self.assertEqual(len(report["polls"]), 1)


class CliTests(unittest.TestCase):
    def test_help(self):
        proc = subprocess.run(
            [sys.executable, str(TOOL), "--help"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("--deadline-seconds", proc.stdout)
        self.assertIn("--baseline-marker", proc.stdout)


if __name__ == "__main__":
    unittest.main()
