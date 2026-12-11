#!/usr/bin/env python3
"""Unit tests for the VM run analyzer (`tools/analyze_vm_run.py`).

Fixtures mirror real kd session-log shapes (Fatal System Error,
Break instruction exception, Refreshing KD connection, Transport
link disconnected) and the klog_summary line formats.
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

from analyze_vm_run import analyze_kdlog, analyze_vm_run, diff_censuses  # noqa: E402

TOOL = ROOT / "tools" / "analyze_vm_run.py"

KD_CLEAN = """\
Connected to Windows 10 26100 x64 target at: tcp:port=50000,addr=10.0.0.2
Break instruction exception - code 80000003 (first chance)
nvdriver_wddm.sys:00000000`0000 loaded at 0xfffff80210000000
KDTARGET: Refreshing KD connection
0: kd> g
"""

KD_BUGCHECK = """\
Connected to Windows 10 26100 x64 target
Break instruction exception - code 80000003 (first chance)
*** Fatal System Error: 0x00000116 (0xffffe00000000002, 0x00000002, 0x00000000, 0xfffff80212345678)
*** VIDEO_TDR_FAILURE (116)
"""

KD_TRANSPORT = """\
Connected to Windows 10 26100 x64 target
Transport link disconnected.
"""

KLOG_FIXTURE = """\
SetVis a=0x00000000 b=0x00000001 c=0x00000000 d=0x00000000
KdAlpha a=0x00000001 b=0x00000002 c=0x00000003 d=0x00000004
=0x00000003 b=partial ring-wrap-line
WarpEsc shape=1 size=32
KdAlpha a=0x00000005 b=0x00000006 c=0x00000007 d=0x00000008
"""

KLOG_OTHER = """\
SetVis a=0x00000000 b=0x00000009 c=0x00000000 d=0x00000000
NewTag a=0x00000001 b=0x00000002 c=0x00000003 d=0x00000004
KdAlpha a=0x00000001 b=0x00000002 c=0x00000003 d=0x00000004
KdAlpha a=0x00000001 b=0x00000002 c=0x00000003 d=0x00000004
KdAlpha a=0x00000001 b=0x00000002 c=0x00000003 d=0x00000004
"""

DISPLAY_COUNTERS = """\
KdVsync a=0x00000001 b=0x00000001 c=0x00000000 d=0x00000000
ScanC a=0x00000400 b=0x00000100 c=0x00000008 d=0x00000000
QcfC a=0x00000400 b=0x00000000 c=0x00000000 d=0x00000000
PresHwQ a=0x00000001 b=0x00000002 c=0x00000003 d=0x00000004
SetVisN a=0x00000400 b=0x00000000 c=0x00000000 d=0x00000000
SetVisC a=0x000003ff b=0x00000000 c=0x00000000 d=0x00000000
SetVisD a=0x00000000 b=0x00000000 c=0x00000000 d=0x00000000
SetVisE a=0x00000000 b=0x00000000 c=0x00000000 d=0x00000400
SetVisI a=0x00000010 b=0x00000020 c=0x00000000 d=0x00000000
"""


def write_file(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def make_expect_tree(root: Path) -> None:
    write_file(
        root,
        "docs/VIDPN_STUB_FIXES.md",
        "# VidPN stub fixes\n\n"
        "| Apply order | Defect | Risk | New tag |\n"
        "|---|---|---|---|\n"
        "| 1 | (4) Stale comment | Low. Bytes stay identical. | `KdAlpha` |\n"
        "| 2 | (5) Timing ignored | Medium. Probe first. | `KdBeta` |\n",
    )


class KdlogHealthTests(unittest.TestCase):
    def test_clean_log(self):
        health = analyze_kdlog(KD_CLEAN)
        self.assertIsNone(health["bugcheck"])
        self.assertEqual(health["bugcheck_count"], 0)
        self.assertEqual(health["break_instruction_count"], 1)
        self.assertEqual(health["kd_refresh_count"], 1)
        self.assertEqual(health["transport_drop_count"], 0)
        self.assertFalse(health["tdr_detected"])
        self.assertEqual(len(health["driver_load_lines"]), 1)
        self.assertIn("nvdriver_wddm.sys", health["driver_load_lines"][0]["text"])

    def test_bugcheck_0x116_tdr(self):
        health = analyze_kdlog(KD_BUGCHECK)
        self.assertIsNotNone(health["bugcheck"])
        self.assertEqual(health["bugcheck"]["code"], "0x00000116")
        self.assertIn("0xffffe00000000002", health["bugcheck"]["params"])
        self.assertTrue(health["tdr_detected"])
        self.assertIn("0x00000116", health["tdr_codes"])
        self.assertEqual(health["bugcheck_count"], 2)  # Fatal + VIDEO_TDR line

    def test_transport_drop(self):
        health = analyze_kdlog(KD_TRANSPORT)
        self.assertEqual(health["transport_drop_count"], 1)
        self.assertEqual(health["transport_drop_lines"], [2])
        self.assertIsNone(health["bugcheck"])


class KlogCensusTests(unittest.TestCase):
    def test_census_and_last30(self):
        from analyze_vm_run import analyze_klog

        census = analyze_klog(KLOG_FIXTURE)
        self.assertEqual(census["parsed_lines"], 4)
        self.assertEqual(census["unparsed_count"], 1)
        by_tag = {t["tag"]: t for t in census["tags"]}
        self.assertEqual(by_tag["KdAlpha"]["count"], 2)
        self.assertEqual(by_tag["KdAlpha"]["first_line"], 2)
        self.assertEqual(by_tag["KdAlpha"]["last_line"], 5)
        self.assertEqual(by_tag["WarpEsc"]["kinds"], {"record_str": 1})
        self.assertEqual(len(census["last30"]), 4)
        self.assertIn("KdAlpha", census["last30"][-1]["text"])

    def test_diff_censuses(self):
        from analyze_vm_run import analyze_klog

        diff = diff_censuses(analyze_klog(KLOG_FIXTURE), analyze_klog(KLOG_OTHER))
        self.assertEqual(diff["appeared"], {"NewTag": 1})
        self.assertEqual(diff["disappeared"], {"WarpEsc": 1})
        self.assertEqual(
            diff["changed_count"], {"KdAlpha": {"main": 2, "other": 3}}
        )

    def test_display_counter_decoding_and_full_wddm_vsync_expectation(self):
        from analyze_vm_run import analyze_klog

        obs = analyze_klog(DISPLAY_COUNTERS)["display_observability"]
        self.assertEqual(obs["kd_vsync"]["verdict"], "UNEXPECTED_PRESENT")
        self.assertEqual(obs["ScanC"]["latest"]["fields"]["a"], 1024)
        self.assertEqual(obs["QcfC"]["record_count"], 1)
        self.assertEqual(obs["PresHwQ"]["record_count"], 1)
        self.assertEqual(obs["SetVis"]["source0_false_count"], 1023)
        self.assertEqual(obs["SetVis"]["source0_true_count"], 0)
        self.assertEqual(obs["SetVis"]["verdict"], "WARN_FALSE_ONLY")
        self.assertEqual(obs["SetVis"]["gap_buckets_ms"]["b"], 32)

    def test_missing_thresholded_display_counters_are_inconclusive(self):
        from analyze_vm_run import analyze_klog

        obs = analyze_klog("CtrlInt2 a=0x00000000 b=0x00000000 c=0x00000000 d=0x00000000\n")["display_observability"]
        self.assertEqual(obs["kd_vsync"]["verdict"], "EXPECTED_ABSENT")
        self.assertEqual(obs["ScanC"]["record_count"], 0)
        self.assertIn("INCONCLUSIVE", obs["ScanC"]["absence"])
        self.assertEqual(obs["SetVis"]["verdict"], "INCONCLUSIVE")


class ExpectTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        make_expect_tree(self.root)

    def test_expect_seen_missing_and_criteria(self):
        report = analyze_vm_run(
            kdlog_text=KD_CLEAN,
            klog_text=KLOG_FIXTURE,
            expect_id="P1-18-hunk1",
            root=self.root,
        )
        expect = report["expect"]
        self.assertEqual(expect["tags"][0]["tag"], "KdAlpha")
        self.assertEqual(expect["tags"][0]["status"], "SEEN")
        self.assertEqual(expect["tags"][0]["count"], 2)
        self.assertIn("Bytes stay identical", expect["criteria"])
        self.assertTrue(report["ok"])  # clean kdlog

    def test_expect_missing_tag(self):
        report = analyze_vm_run(
            kdlog_text=None,
            klog_text="SetVis a=0x00000000 b=0x00000001 c=0x00000000 d=0x00000000\n",
            expect_id="P1-18-hunk2",
            root=self.root,
        )
        self.assertEqual(report["expect"]["tags"][0]["status"], "MISSING")

    def test_unknown_expect_raises(self):
        with self.assertRaises(KeyError):
            analyze_vm_run(
                kdlog_text=KD_CLEAN, expect_id="P9-99-nope", root=self.root
            )


class CliTests(unittest.TestCase):
    def run_cli(self, *args, input_text=None):
        return subprocess.run(
            [sys.executable, str(TOOL), *args],
            cwd=str(ROOT),
            input=input_text,
            capture_output=True,
            text=True,
            check=False,
        )

    def write_tmp(self, name, text):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        path = Path(tmp.name) / name
        path.write_text(text, encoding="utf-8")
        return path

    def test_cli_json_bugcheck_report(self):
        kd = self.write_tmp("kd.log", KD_BUGCHECK)
        klog = self.write_tmp("klog.txt", KLOG_FIXTURE)
        proc = self.run_cli("--kdlog", str(kd), "--klog", str(klog), "--json")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertFalse(report["ok"])  # bugcheck found -> not ok
        self.assertEqual(report["health"]["bugcheck"]["code"], "0x00000116")
        self.assertTrue(report["health"]["tdr_detected"])

    def test_cli_markdown_contains_census_and_last30(self):
        kd = self.write_tmp("kd.log", KD_CLEAN)
        klog = self.write_tmp("klog.txt", KLOG_FIXTURE)
        proc = self.run_cli("--kdlog", str(kd), "--klog", str(klog), "--markdown")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("# VM Run Analysis", proc.stdout)
        self.assertIn("KdAlpha", proc.stdout)
        self.assertIn("Last 30 Records (verbatim)", proc.stdout)
        self.assertIn("KdAlpha a=0x00000005", proc.stdout)

    def test_cli_unknown_expect_exit_1_lists_known(self):
        kd = self.write_tmp("kd.log", KD_CLEAN)
        proc = self.run_cli("--kdlog", str(kd), "--expect", "P9-99-nope")
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        self.assertIn("P1-18-hunk1", proc.stdout + proc.stderr)

    def test_cli_missing_input_exit_2(self):
        proc = self.run_cli()
        self.assertEqual(proc.returncode, 2, proc.stdout + proc.stderr)
        proc = self.run_cli("--kdlog", "/nonexistent/kd.log")
        self.assertEqual(proc.returncode, 2, proc.stdout + proc.stderr)

    def test_cli_diff_against(self):
        klog = self.write_tmp("main.txt", KLOG_FIXTURE)
        other = self.write_tmp("other.txt", KLOG_OTHER)
        proc = self.run_cli(
            "--klog", str(klog), "--diff-against", str(other), "--json"
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        diff = json.loads(proc.stdout)["diff"]
        self.assertEqual(diff["appeared"], {"NewTag": 1})
        self.assertEqual(diff["disappeared"], {"WarpEsc": 1})

    def test_real_expect_resolution_smoke(self):
        # Real docs: P1-18-hunk1 expects KdHpd; a fixture klog with it
        # must report SEEN without any VM access.
        klog = self.write_tmp(
            "real.txt",
            "KdHpd a=0x00000100 b=0x00000001 c=0x0000000a d=0x00000000\n",
        )
        proc = self.run_cli("--klog", str(klog), "--expect", "P1-18-hunk1", "--json")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        expect = json.loads(proc.stdout)["expect"]
        self.assertEqual(expect["tags"], [
            {"tag": "KdHpd", "status": "SEEN", "count": 1, "last_line": 1}
        ])


if __name__ == "__main__":
    unittest.main()
