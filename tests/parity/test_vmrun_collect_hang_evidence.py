#!/usr/bin/env python3
"""Unit tests for the read-only hang-evidence collector.

Fake runner + fixture sysfs only: no ssh, no VM, no hardware reads.
The CLI test uses fake `ssh`/`journalctl` executables on a private
PATH dispatching on command substrings.
"""

from __future__ import annotations

import base64
import hashlib
import json
import os
import subprocess
import sys
import tempfile
import unittest
from datetime import datetime
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from vmrun import g5_journal  # noqa: E402
from vmrun.collect_hang_evidence import (  # noqa: E402
    collect_hang_evidence,
    decode_klog_evidence,
    guest_collectors,
    parse_explorer_state,
    parse_video_controllers,
    parse_watchdog_dumps,
)

TOOL = ROOT / "tools" / "vmrun" / "collect_hang_evidence.py"
KLOG_BYTES = (
    b"KdHpd a=0x00000100 b=0x00000001 c=0x0000000a d=0x00000000\n"
    b"EvoAlloc a=0x00000000 b=0x00000000 c=0x00000000 d=0x00000000\n"
    b"ScanC a=0x00000002 b=0x00000003 c=0x00000004 d=0x00000005\n"
    b"KdVsync a=0x00000010 b=0x00000000 c=0x00000000 d=0x00000000\n"
    # G5Jnl intent for step 9 (a = step_id | status 0 << 16), never closed.
    b"G5Jnl a=0x00000009 b=0x00000006 c=0x00000000 d=0x00000000\n"
)
# Synthetic binary journal: step 8 intent+Ok, step 9 intent unclosed
# (hung at 9), built with the mirror encoder — fixtures only.
G5_JOURNAL_BYTES = b"".join(
    [
        g5_journal.encode_entry(1, 8, "Intent", 0, 0),
        g5_journal.encode_entry(2, 8, "Ok", 5, 0),
        g5_journal.encode_entry(3, 9, "Intent", 6, 0),
    ]
)

PROCESSES_HUNG = (
    "ProcessName    Id Responding        CPU StartTime          Threads\n"
    "-----------    -- ----------        --- ---------          -------\n"
    "explorer     4242      False      12.30 12/11/2026 1:00:00 AM      85\n"
    "dwm          5151       True       3.10 12/11/2026 1:00:01 AM      40\n"
)
PROCESSES_OK = PROCESSES_HUNG.replace("False", "True ")
VIDEO = (
    "Name             : NVIDIA GeForce RTX 3070 (nvdriver-windows)\n"
    "DriverVersion    : 32.0.15.62147\n"
    "Status           : OK\n"
    "PNPDeviceID      : PCI\\VEN_10DE&DEV_2484&SUBSYS_000010DE&REV_A1\\00000000\n"
    "AdapterRAM       : 8589934592\n"
    "\n"
    "Name             : VirtIO VGA\n"
    "DriverVersion    : 0.0.0.1\n"
    "Status           : Error\n"
    "PNPDeviceID      : PCI\\VEN_1B36&DEV_1050\\00000000\n"
    "AdapterRAM       : 16777216\n"
)
KDLOG_TAIL = "KdHpd a=0x00000100 b=1\nKdHpd a=0x00000100 b=0\nEvoAlloc done\n"


def make_sysfs(root: Path) -> Path:
    sysfs = root / "sys"
    (sysfs / "kernel").mkdir(parents=True, exist_ok=True)
    (sysfs / "kernel" / "boot_id").write_text("boot-abc\n", encoding="utf-8")
    for dev in ("0000:08:00.0", "0000:08:00.1"):
        dev_dir = sysfs / "bus" / "pci" / "devices" / dev
        (dev_dir / "power").mkdir(parents=True, exist_ok=True)
        (dev_dir / "aer_dev_correctable").write_text(
            "Correctable Error Reported\n 0 BadTLP\n", encoding="utf-8"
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
        driver_dir = sysfs / "bus" / "pci" / "drivers" / "vfio-pci"
        driver_dir.mkdir(parents=True, exist_ok=True)
        os.symlink(driver_dir, dev_dir / "driver")
        (sysfs / "kernel" / "iommu_groups" / "16" / "devices" / dev).mkdir(
            parents=True, exist_ok=True
        )
    return sysfs


class FakeRunner:
    def __init__(self, processes=PROCESSES_HUNG, failures=(), journal=G5_JOURNAL_BYTES):
        self.processes = processes
        self.failures = set(failures)
        self.journal = journal
        self.calls: List[str] = []

    def __call__(self, argv):
        joined = " ".join(argv)
        self.calls.append(joined)
        for marker, name in (
            ("LastBootUpTime", "boot_time"),
            ("Get-Process", "processes"),
            ("Win32_VideoController", "video_controllers"),
            ("driverquery", "driverquery_ours"),
            ("ToBase64String", "guest_klog_copy"),
            ("LiveKernelReports", "watchdog_dumps"),
        ):
            if marker in joined and name in self.failures:
                return 1, "", f"{name} failed"
        if argv and argv[0] == "journalctl":
            return 0, "vfio-pci 0000:08:00.0: reset done\nkernel: unrelated line\n", ""
        if "LastBootUpTime" in joined:
            return 0, "2026-12-11T01:34:48.0000000\n", ""
        if "Get-Process" in joined:
            return 0, self.processes, ""
        if "Win32_VideoController" in joined:
            return 0, VIDEO, ""
        if "driverquery" in joined:
            return 0, "nvdriver_wddm   Kernel   Running\n", ""
        if "nvwin_g5_journal" in joined and "ToBase64String" in joined:
            if self.journal is None:
                return 0, "journal absent: C:\\Windows\\Temp\\nvwin_g5_journal.bin\n", ""
            return 0, base64.b64encode(self.journal).decode() + "\n", ""
        if "ToBase64String" in joined:
            return 0, base64.b64encode(KLOG_BYTES).decode() + "\n", ""
        if "Get-FileHash" in joined and "nvwin_g5_journal" in joined:
            if self.journal is None:
                return 0, "journal absent: C:\\Windows\\Temp\\nvwin_g5_journal.bin\n", ""
            return 0, hashlib.sha256(self.journal).hexdigest().upper() + "\n", ""
        if "Get-FileHash" in joined and "nvwin_klog" in joined:
            return 0, hashlib.sha256(KLOG_BYTES).hexdigest().upper() + "\n", ""
        if "LiveKernelReports" in joined:
            return 0, (
                "WATCHDOG-20261211-0230.dmp|123456|2026-12-11T02:30:00.0000000\n"
                "WATCHDOG-old.dmp|999|2026-12-10T20:00:00.0000000\n"
            ), ""
        if "Select-String" in joined and "kd.log" in joined:
            return 0, "12:KdHpd a=0x00000100 b=1\n", ""
        if "Get-Content" in joined and "kd.log" in joined:
            return 0, KDLOG_TAIL, ""
        if "nvwin_evo_gate" in joined or "nvwin_evo_kick_ok" in joined:
            return 0, (
                "\\SystemRoot\\System32\\drivers\\nvwin_evo_gate.txt exists: 2\n"
                "\\SystemRoot\\System32\\drivers\\nvwin_evo_kick_ok.txt exists: False\n"
            ), ""
        return 0, "ok\n", ""


class CollectHangEvidenceTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        self.sysfs = make_sysfs(self.root)
        self.counter = self.root / "launches.json"
        self.counter.write_text(
            json.dumps({"boot_id": "boot-abc", "launches": 3}), encoding="utf-8"
        )
        self.out = self.root / "evidence"

    def collect(self, runner):
        return collect_hang_evidence(
            runner=runner,
            sysfs_root=self.sysfs,
            out_dir=self.out,
            counter_file=self.counter,
            now_fn=lambda: datetime(2026, 12, 11, 3, 0, 0),
        )

    def test_explorer_hung_classification_and_bundle(self):
        report = self.collect(FakeRunner())
        self.assertTrue(report["ok"], report["collectors"])
        self.assertEqual(report["classification"], "explorer_hung")
        self.assertTrue(report["explorer_hung"])
        self.assertEqual(report["guest"]["explorer"]["responding"], "False")
        self.assertTrue((self.out / "summary.json").is_file())
        self.assertTrue((self.out / "raw" / "processes.txt").is_file())
        capture = report["guest"]["klog_capture"]
        self.assertTrue(capture["present"], capture)
        self.assertTrue(capture["hash_match"], capture)
        self.assertEqual(capture["bytes_captured"], len(KLOG_BYTES))
        decode = report["guest"]["klog_decode"]
        self.assertEqual(decode["highlight_tags"], {"KdVsync": 1, "ScanC": 1})
        self.assertEqual(decode["vsync_event_records"], 1)
        dumps = report["guest"]["watchdog_dumps"]
        self.assertEqual(dumps[0]["name"], "WATCHDOG-20261211-0230.dmp")
        self.assertEqual(dumps[0]["size"], 123456)
        video = report["guest"]["video_controllers"]
        self.assertTrue(video["ours_present"])
        self.assertEqual(len(video["primary_candidates"]), 1)
        self.assertGreaterEqual(report["guest"]["kdlog_tags"].get("KdHpd", 0), 1)
        self.assertEqual(report["host"]["launch_counter"]["launches"], 3)
        self.assertEqual(report["host"]["aer"]["0000:08:00.0"]["driver"], "vfio-pci")

    def test_g5_journal_captured_and_bisects(self):
        report = self.collect(FakeRunner())
        self.assertTrue(report["ok"], report["collectors"])
        g5 = report["guest"]["g5_journal"]
        capture = g5["capture"]
        self.assertTrue(capture["present"], capture)
        self.assertTrue(capture["hash_match"], capture)
        self.assertEqual(capture["bytes_captured"], len(G5_JOURNAL_BYTES))
        self.assertEqual(
            (self.out / "raw" / "guest_g5_journal_copy.bin").read_bytes(),
            G5_JOURNAL_BYTES,
        )
        summary = g5["summary"]
        self.assertEqual(summary["hung_step_id"], 9)
        self.assertEqual(summary["hung_source"], "binary")
        self.assertEqual(summary["binary"]["valid_entries"], 3)
        self.assertIsNone(summary["sealed_status"])
        names = [c["name"] for c in report["collectors"]]
        self.assertIn("guest_g5_journal_copy", names)
        self.assertIn("guest_g5_journal_hash", names)

    def test_g5_journal_absent_falls_back_to_text(self):
        report = self.collect(FakeRunner(journal=None))
        g5 = report["guest"]["g5_journal"]
        self.assertFalse(g5["capture"]["present"], g5["capture"])
        self.assertFalse(g5["capture"]["hash_match"], g5["capture"])
        summary = g5["summary"]
        self.assertIsNone(summary["binary"])
        self.assertEqual(summary["hung_step_id"], 9)
        self.assertEqual(summary["hung_source"], "text")

    def test_explorer_responding_is_not_hung(self):
        report = self.collect(FakeRunner(processes=PROCESSES_OK))
        self.assertEqual(report["classification"], "not")
        self.assertFalse(report["explorer_hung"])

    def test_collector_failure_recorded_not_fatal_to_bundle(self):
        report = self.collect(FakeRunner(failures={"driverquery_ours"}))
        self.assertFalse(report["ok"])
        failed = [c for c in report["collectors"] if not c["ok"]]
        self.assertEqual([c["name"] for c in failed], ["driverquery_ours"])
        self.assertTrue((self.out / "summary.json").is_file())

    def test_parse_helpers(self):
        self.assertTrue(parse_explorer_state(PROCESSES_HUNG)["hung"])
        self.assertFalse(parse_explorer_state("dwm 1 True\n")["found"])
        video = parse_video_controllers(VIDEO)
        self.assertEqual(video["count"], 2)
        self.assertTrue(video["ours_present"])
        dumps = parse_watchdog_dumps("WATCHDOG-a.dmp|42|2026-01-01T00:00:00\njunk\n")
        self.assertEqual(dumps, [{"name": "WATCHDOG-a.dmp", "size": 42, "last_write": "2026-01-01T00:00:00"}])

    def test_decode_klog_evidence_vm_evidence_semantics(self):
        text = "\n".join(
            [
                "SetVis a=0x00000001 b=0x00000001 c=0x00000000 d=0x00000000",
                "SetVis a=0x00000001 b=0x00000001 c=0x00000000 d=0x00000000",
                "SetVis a=0x00000002 b=0x00000000 c=0x00000000 d=0x00000000",
                "SetVisN a=0x000074e0 b=0x00000001 c=0x00000000 d=0x00000000",
                "KdVsync a=0x00000010 b=0x00000000 c=0x00000000 d=0x00000000",
                "KdVsync a=0x00000011 b=0x00000000 c=0x00000000 d=0x00000000",
                "CtrlInt2 a=0x00000000 b=0x00000000 c=0x00000000 d=0x00000000",
                "CtrlInt a=0x00000000 b=0x00000001 c=0x00000000 d=0x00000000",
                "ScanC a=0x00000002 b=0x00000003 c=0x00000004 d=0x00000005",
                "QcfC a=0x00000006 b=0x00000007 c=0x00000008 d=0x00000009",
                "PresHwQ a=0x0000000a b=0x0000000b c=0x0000000c d=0x0000000d",
            ]
        )
        decoded = decode_klog_evidence(text)
        ddi = decoded["ddi_tags"]
        self.assertEqual(ddi["SetVis"]["count"], 3)
        self.assertEqual(ddi["SetVis"]["max_identical_run"], 2)
        self.assertEqual(ddi["SetVis"]["last_fields"], [2, 0, 0, 0])
        self.assertEqual(decoded["vsync_event_records"], 2)
        self.assertEqual(decoded["control_interrupt_enable_calls"], 2)
        self.assertEqual(
            decoded["latest_visibility"], {"total": 0x74E0, "true": 1}
        )
        self.assertEqual(
            decoded["highlight_tags"],
            {"ScanC": 1, "QcfC": 1, "PresHwQ": 1, "KdVsync": 2},
        )
        self.assertEqual(
            decoded["setvis_family_counts"], {"SetVis": 3, "SetVisN": 1}
        )

    def test_guest_commands_are_read_only(self):
        joined = "\n".join(
            " ".join(argv)
            for _name, argv in guest_collectors("vm-target", Path("/tmp/ssh-config"))
        )
        for token in (
            "Stop-Process", "Restart-Computer", "Start-Service", "Stop-Service",
            "shutdown", "bcdedit", "pnputil", "taskkill", "rundll32",
        ):
            self.assertNotIn(token.lower(), joined.lower(), token)


class CliFakeSshTests(unittest.TestCase):
    def test_cli_with_fake_ssh_and_journalctl(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            sysfs = make_sysfs(root)
            fakebin = root / "bin"
            fakebin.mkdir()
            klog_b64 = base64.b64encode(KLOG_BYTES).decode()
            klog_sha = hashlib.sha256(KLOG_BYTES).hexdigest().upper()
            g5_b64 = base64.b64encode(G5_JOURNAL_BYTES).decode()
            g5_sha = hashlib.sha256(G5_JOURNAL_BYTES).hexdigest().upper()
            (fakebin / "ssh").write_text(
                "#!/bin/sh\n"
                'for a in "$@"; do last=$a; done\n'
                'case "$last" in\n'
                "  *Get-Process*) "
                "printf 'explorerr\\n'; "
                "printf 'explorer 4242 False 12.3 12/11/2026 84\\n';;\n"
                "  *LastBootUpTime*) echo '2026-12-11T01:34:48.0000000';;\n"
                "  *nvwin_g5_journal*ToBase64String*) echo \"$FAKE_G5_B64\";;\n"
                "  *ToBase64String*) echo \"$FAKE_KLOG_B64\";;\n"
                "  *Get-FileHash*nvwin_g5_journal*) echo \"$FAKE_G5_SHA\";;\n"
                "  *Get-FileHash*nvwin_klog*) echo \"$FAKE_KLOG_SHA\";;\n"
                "  *LiveKernelReports*) "
                "echo 'WATCHDOG-1.dmp|10|2026-12-11T02:00:00.0000000';;\n"
                "  *Win32_VideoController*) printf 'Name : NVIDIA GeForce RTX 3070 (nvdriver-windows)\\nDriverVersion : 1\\nStatus : OK\\nPNPDeviceID : PCI\\\\VEN_10DE&DEV_2484\\\\0\\nAdapterRAM : 1\\n';;\n"
                "  *driverquery*) echo 'nvdriver_wddm Kernel';;\n"
                "  *kd.log*) echo 'KdHpd a=0x1';;\n"
                "  *) echo ok;;\n"
                "esac\n",
                encoding="utf-8",
            )
            (fakebin / "ssh").chmod(0o755)
            (fakebin / "journalctl").write_text(
                "#!/bin/sh\necho 'vfio-pci 0000:08:00.0: reset done'\n",
                encoding="utf-8",
            )
            (fakebin / "journalctl").chmod(0o755)
            env = dict(os.environ)
            env["PATH"] = str(fakebin) + os.pathsep + env.get("PATH", "")
            env["HOME"] = str(root)
            env["FAKE_KLOG_B64"] = klog_b64
            env["FAKE_KLOG_SHA"] = klog_sha
            env["FAKE_G5_B64"] = g5_b64
            env["FAKE_G5_SHA"] = g5_sha
            out = root / "evidence"
            proc = subprocess.run(
                [sys.executable, str(TOOL), "--sysfs-root", str(sysfs),
                 "--out-dir", str(out), "--json"],
                cwd=str(ROOT),
                capture_output=True,
                text=True,
                check=False,
                env=env,
            )
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            report = json.loads(proc.stdout)
            self.assertEqual(report["classification"], "explorer_hung")
            self.assertTrue(report["guest"]["klog_capture"]["hash_match"], report["guest"]["klog_capture"])
            g5 = report["guest"]["g5_journal"]
            self.assertTrue(g5["capture"]["hash_match"], g5["capture"])
            self.assertEqual(g5["summary"]["hung_step_id"], 9)
            self.assertEqual(g5["summary"]["hung_source"], "binary")
            self.assertEqual(
                (out / "raw" / "guest_g5_journal_copy.bin").read_bytes(),
                G5_JOURNAL_BYTES,
            )
            self.assertTrue((out / "summary.json").is_file())

    def test_cli_help(self):
        proc = subprocess.run(
            [sys.executable, str(TOOL), "--help"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("--out-dir", proc.stdout)


if __name__ == "__main__":
    unittest.main()
