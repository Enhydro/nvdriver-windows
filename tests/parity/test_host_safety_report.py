#!/usr/bin/env python3
"""Unit tests for the read-only host safety preflight.

All hardware inputs are synthetic fixtures (journal text, sysfs
tree, flag/counter files in temp dirs) — no real hardware, journal,
or sysfs access in tests. CLI subprocess runs likewise point at
fixtures only.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from host_safety_report import (  # noqa: E402
    analyze_journal,
    collect_report,
    load_counter,
)

TOOL = ROOT / "tools" / "host_safety_report.py"
WRAPPER = ROOT / "tools" / "vfio" / "preflight_host_safety.sh"

CLEAN_JOURNAL = """\
2026-12-10T22:00:00+01:00 host systemd[1]: Started Some Service.
2026-12-10T23:00:00+01:00 host systemd[1]: Reached target Shutdown.
2026-12-10T23:00:01+01:00 host systemd-shutdown[1]: Syncing filesystems.
"""

ABRUPT_JOURNAL = """\
2026-12-10T23:13:58+01:00 host kernel: [12345.678] nvme0: controller is ready.
2026-12-10T23:14:01+01:00 host kernel: [12348.1] pcieport 0000:00:1c.0: AER: Multiple Uncorrectable (Non-Fatal) error received: ID=0000
2026-12-10T23:14:02+01:00 host coredump[999]: Process 4242 (qemu-system-x86) dumped core.
"""


def make_sysfs(root: Path, boot_id: str = "boot-abc") -> Path:
    sysfs = root / "sys"
    (sysfs / "kernel").mkdir(parents=True, exist_ok=True)
    (sysfs / "kernel" / "boot_id").write_text(boot_id + "\n", encoding="utf-8")
    for dev, group in (("0000:08:00.0", "17"), ("0000:08:00.1", "17")):
        dev_dir = sysfs / "bus" / "pci" / "devices" / dev
        (dev_dir / "power").mkdir(parents=True, exist_ok=True)
        (dev_dir / "aer_dev_correctable").write_text(
            "Correctable Error Reported\n 2 BadTLP\n 0 Replay_Overflow\n", encoding="utf-8"
        )
        (dev_dir / "aer_dev_nonfatal").write_text(
            "Non-Fatal Error Reported\n 0 Undetected_Internal_Error\n", encoding="utf-8"
        )
        (dev_dir / "aer_dev_fatal").write_text(
            "Fatal Error Reported\n 0 DPC\n", encoding="utf-8"
        )
        (dev_dir / "lcurrent_link_speed").write_text("8.0 GT/s PCIe\n", encoding="utf-8")
        (dev_dir / "lcurrent_link_width").write_text("x16\n", encoding="utf-8")
        (dev_dir / "power" / "control").write_text("on\n", encoding="utf-8")
        (dev_dir / "power" / "runtime_status").write_text("active\n", encoding="utf-8")
        driver_dir = sysfs / "bus" / "pci" / "drivers" / "nvidia"
        driver_dir.mkdir(parents=True, exist_ok=True)
        os.symlink(driver_dir, dev_dir / "driver")
        group_dev = sysfs / "kernel" / "iommu_groups" / group / "devices" / dev
        group_dev.mkdir(parents=True, exist_ok=True)
    return sysfs


class JournalAnalysisTests(unittest.TestCase):
    def test_clean_shutdown_detected(self):
        result = analyze_journal(CLEAN_JOURNAL)
        self.assertTrue(result["present"])
        self.assertFalse(result["abrupt"])
        self.assertTrue(result["clean_shutdown"])
        self.assertEqual(result["last_timestamp"], "2026-12-10T23:00:01+01:00")

    def test_abrupt_end_detected_with_last_timestamp(self):
        result = analyze_journal(ABRUPT_JOURNAL)
        self.assertTrue(result["present"])
        self.assertTrue(result["abrupt"])
        self.assertEqual(result["last_timestamp"], "2026-12-10T23:14:02+01:00")
        self.assertEqual(len(result["last_lines"]), 3)

    def test_empty_journal_not_abrupt(self):
        result = analyze_journal("")
        self.assertFalse(result["present"])
        self.assertFalse(result["abrupt"])
        self.assertIsNone(result["last_timestamp"])


class CollectReportTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        self.sysfs = make_sysfs(self.root)
        self.flag = self.root / ".nvdriver-hw-ok"
        self.flag.write_text("", encoding="utf-8")

    def collect(self, journal=CLEAN_JOURNAL, counter=None, ack=False, flag=None, sysfs=None):
        return collect_report(
            sysfs_root=sysfs or self.sysfs,
            journal_text=journal,
            flag_path=flag or self.flag,
            counter=counter or {"boot_id": "boot-abc", "launches": 0},
            devices=["0000:08:00.0", "0000:08:00.1"],
            acknowledge_crash=ack,
        )

    def test_clean_pass_with_device_details(self):
        report = self.collect()
        self.assertTrue(report["ok"], report["checks"])
        self.assertTrue(report["record_launch"])
        dev0 = report["devices"][0]
        self.assertTrue(dev0["present"])
        self.assertEqual(dev0["driver"], "nvidia")
        self.assertEqual(dev0["iommu_group"], "17")
        self.assertEqual(dev0["link_speed"], "8.0 GT/s PCIe")
        self.assertEqual(dev0["link_width"], "x16")
        self.assertEqual(dev0["aer"]["correctable"]["total"], 2)
        self.assertEqual(dev0["aer"]["correctable"]["counts"], {"BadTLP": 2, "Replay_Overflow": 0})
        self.assertEqual(dev0["power_control"], "on")

    def test_missing_flag_fails(self):
        report = self.collect(flag=self.root / "absent-flag")
        self.assertFalse(report["ok"])
        self.assertFalse(report["record_launch"])
        check = next(c for c in report["checks"] if c["name"] == "hw_ok_flag_present")
        self.assertFalse(check["ok"])

    def test_abrupt_first_launch_alerts_but_records(self):
        report = self.collect(journal=ABRUPT_JOURNAL)
        check = next(c for c in report["checks"] if c["name"] == "previous_boot_clean_shutdown")
        self.assertFalse(check["ok"])
        self.assertFalse(report["blocked"])  # first launch this boot proceeds
        self.assertTrue(report["record_launch"])

    def test_second_launch_after_abrupt_blocked_without_ack(self):
        counter = {"boot_id": "boot-abc", "launches": 1}
        report = self.collect(journal=ABRUPT_JOURNAL, counter=counter)
        self.assertTrue(report["blocked"])
        self.assertFalse(report["ok"])
        self.assertFalse(report["record_launch"])

        acked = self.collect(journal=ABRUPT_JOURNAL, counter=counter, ack=True)
        self.assertFalse(acked["blocked"])
        self.assertTrue(acked["ok"], acked["checks"])

    def test_missing_device_fails(self):
        report = collect_report(
            sysfs_root=self.sysfs,
            journal_text=CLEAN_JOURNAL,
            flag_path=self.flag,
            counter={"boot_id": "boot-abc", "launches": 0},
            devices=["0000:09:00.0"],
            acknowledge_crash=False,
        )
        self.assertFalse(report["ok"])
        self.assertFalse(report["devices"][0]["present"])

    def test_counter_boot_mismatch_resets(self):
        counter_path = self.root / "counter.json"
        counter_path.write_text(
            json.dumps({"boot_id": "old-boot", "launches": 5}), encoding="utf-8"
        )
        loaded = load_counter(counter_path, "boot-abc")
        self.assertEqual(loaded, {"boot_id": "boot-abc", "launches": 0})


class CliTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        self.sysfs = make_sysfs(self.root)
        self.flag = self.root / ".nvdriver-hw-ok"
        self.counter = self.root / "launches.json"
        self.journal = self.root / "journal.txt"

    def run_cli(self, *args, via_wrapper=False):
        cmd = (
            [str(WRAPPER)] if via_wrapper
            else [sys.executable, str(TOOL)]
        )
        return subprocess.run(
            cmd + list(args),
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )

    def base_args(self):
        return [
            "--sysfs-root", str(self.sysfs),
            "--journal-file", str(self.journal),
            "--flag-file", str(self.flag),
            "--counter-file", str(self.counter),
        ]

    def test_cli_pass_records_launch_then_blocks_second(self):
        self.flag.write_text("", encoding="utf-8")
        self.journal.write_text(CLEAN_JOURNAL, encoding="utf-8")
        proc = self.run_cli(*self.base_args(), "--json")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertTrue(report["ok"])
        self.assertTrue(report["counter_recorded"])
        saved = json.loads(self.counter.read_text(encoding="utf-8"))
        self.assertEqual(saved, {"boot_id": "boot-abc", "launches": 1})

        # Abrupt journal + already-launched this boot: refuse (exit 2)
        # unless --acknowledge-crash is passed; wrapper script agrees.
        self.journal.write_text(ABRUPT_JOURNAL, encoding="utf-8")
        proc = self.run_cli(*self.base_args())
        self.assertEqual(proc.returncode, 2, proc.stdout + proc.stderr)
        proc = self.run_cli(*self.base_args(), "--acknowledge-crash", via_wrapper=True)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        saved = json.loads(self.counter.read_text(encoding="utf-8"))
        self.assertEqual(saved["launches"], 2)

    def test_cli_missing_flag_exit_2(self):
        self.journal.write_text(CLEAN_JOURNAL, encoding="utf-8")
        proc = self.run_cli(*self.base_args(), "--json")
        self.assertEqual(proc.returncode, 2, proc.stdout + proc.stderr)
        self.assertFalse(json.loads(proc.stdout)["ok"])
        self.assertFalse(self.counter.exists())  # nothing recorded

    def test_wrapper_syntax_and_no_dangerous_tokens(self):
        proc = subprocess.run(
            ["bash", "-n", str(WRAPPER)],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        text = WRAPPER.read_text(encoding="utf-8")
        # Word-boundary command tokens only: prose like "never reboots"
        # in comments is documentation, not an invocation.
        import re as _re

        for token in ("bcdedit", "pnputil", "restart-computer", "shutdown", "poweroff", "halt"):
            self.assertIsNone(
                _re.search(rf"\b{token}\b", text, _re.IGNORECASE), token
            )
        self.assertNotIn("qemu", text.lower())


if __name__ == "__main__":
    unittest.main()
