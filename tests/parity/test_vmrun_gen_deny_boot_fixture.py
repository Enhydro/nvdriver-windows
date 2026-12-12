#!/usr/bin/env python3
"""Unit tests for the deny-only boot fixture generator (G5-12).

``tools/vmrun/gen_deny_boot_fixture.py`` synthesizes the klog a
deny-only stage boot produces today (gate-1-shaped readbacks +
one ``G5Deny`` record, no alloc/kick/journal). These tests pin
the decoder's deny path against that fixture shape. Synthetic
only — no recorded boot, no [VM] claim.
"""

from __future__ import annotations

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
sys.path.insert(0, str(ROOT / "tools" / "vmrun"))

from gate_escalation import decode_gate_evidence  # noqa: E402
from gen_deny_boot_fixture import (  # noqa: E402
    generate_deny_boot_klog,
    generate_recorded_shape_0a186,
)

TOOL = ROOT / "tools" / "vmrun" / "gen_deny_boot_fixture.py"


class GeneratorTests(unittest.TestCase):
    def test_stage1_shape(self):
        text = generate_deny_boot_klog(stage=1)
        self.assertIn("G5Deny a=0x1 b=0x1", text)
        self.assertIn("ProbeOK a=0x00000001 b=0x174a1000 c=0x174 d=0x5", text)
        for forbidden in ("EvoAlloc", "EvoKick", "G5Jnl", "G5Rb", "G5Fail"):
            self.assertNotIn(forbidden, text)

    def test_stage2_and_determinism(self):
        first = generate_deny_boot_klog(stage=2)
        second = generate_deny_boot_klog(stage=2)
        self.assertEqual(first, second)
        self.assertIn("G5Deny a=0x2 b=0x1", first)

    def test_invalid_stage_rejected(self):
        with self.assertRaises(ValueError):
            generate_deny_boot_klog(stage=3)


class DenyPathDecodingTests(unittest.TestCase):
    def test_stage1_decodes_as_5a_deny_warn(self):
        report = decode_gate_evidence(
            generate_deny_boot_klog(stage=1), expect="5a")
        self.assertEqual(report["overall"], "WARN")
        self.assertNotEqual(report["result"]["verdict"], "PASS")
        sub = report["result"]["training_sub_evidence"]
        self.assertEqual(sub["g5deny_last_stage_code"], 1)
        self.assertEqual(sub["g5deny_last_reason_code"], 1)
        self.assertFalse(sub["journal_present"])
        reasons = " ".join(report["result"]["reasons"])
        self.assertIn("stage 1 selected and denied", reasons)
        self.assertIn("without the journal", reasons)

    def test_stage2_decodes_as_5b_deny_warn(self):
        report = decode_gate_evidence(
            generate_deny_boot_klog(stage=2), expect="5b")
        self.assertEqual(report["overall"], "WARN")
        sub = report["result"]["training_sub_evidence"]
        self.assertEqual(sub["g5deny_last_stage_code"], 2)

    def test_stage1_umbrella_5_warn(self):
        report = decode_gate_evidence(
            generate_deny_boot_klog(stage=1), expect="5")
        self.assertEqual(report["overall"], "WARN")


class RecordedShapeTests(unittest.TestCase):
    """HANDOFF 0a186 recorded ring shape (no G5Deny retained)."""

    def test_shape_census_and_absence(self):
        text = generate_recorded_shape_0a186()
        self.assertEqual(text.count("DdiEscape"), 44)
        self.assertEqual(text.count("SetRootPT"), 6)
        self.assertIn("a=0xc000000c", text)
        for absent in ("G5Deny", "EvoAlloc", "EvoKick"):
            self.assertNotIn(absent, text)

    def test_decodes_inconclusive_no_g5deny(self):
        report = decode_gate_evidence(
            generate_recorded_shape_0a186(), expect="5a")
        self.assertEqual(report["overall"], "WARN")
        self.assertFalse(report["hang_signature"]["signature"])
        sub = report["result"]["training_sub_evidence"]
        self.assertEqual(sub["g5deny_records"], 0)
        self.assertFalse(sub["journal_present"])
        reasons = " ".join(report["result"]["reasons"])
        self.assertNotIn("stage 1 selected and denied", reasons)
        self.assertIn("without the journal", reasons)


class CliTests(unittest.TestCase):
    def test_cli_writes_fixture_file(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "deny-boot.txt"
            proc = subprocess.run(
                [sys.executable, str(TOOL), "--stage", "2",
                 "--out", str(out)],
                capture_output=True, text=True, timeout=60,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertEqual(
                out.read_text(encoding="utf-8"),
                generate_deny_boot_klog(stage=2))


if __name__ == "__main__":
    unittest.main()
