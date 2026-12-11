#!/usr/bin/env python3
"""Unit tests for the gate-escalation evidence decoder.

``tools/vmrun/gate_escalation.py`` (G5-8). Synthetic klog fixtures
only — no VM, guest, kd session, or hardware access. Expected values
mirror the Rust oracle in ``src/nvidia/src/gpu/vm_evidence.rs``
(fixture lines reused from its tests) and the kick-interlock
semantics in ``kernel-wddm/src/gsp_session/ampere.rs``.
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
sys.path.insert(0, str(ROOT / "tools" / "vmrun"))

from gate_escalation import decode_gate_evidence  # noqa: E402

TOOL = ROOT / "tools" / "vmrun" / "gate_escalation.py"

GATE1_OK = (
    "ProbeOK a=0x00000001 b=0x174a1000 c=0x174 d=0x5\n"
    "EvoGate a=0x1 b=0xff c=0x4 d=0x54\n"
    "EvoRoot a=0x0 b=0x0 c=0x0 d=0x0\n"
    "EvoCaps a=0x0 b=0x24 c=0x0 d=0x0\n"
)
GATE2_ALLOC = (
    "EvoAlloc a=0x1 b=0x0 c=0x7ec45000 d=0x0\n"
    "EvoAlloc a=0x2 b=0x0 c=0x0 d=0x0\n"
    "EvoAlloc a=0x3 b=0x4 c=0x4 d=0x0\n"
    "EvoAlloc a=0x20 b=0x0 c=0x7ec44000 d=0x0\n"
    "EvoAlloc a=0x30 b=0x0 c=0x4 d=0x0\n"
    "EvoAlloc a=0x40 b=0x0 c=0x0 d=0x0\n"
)
KDLOG_OK = "0: kd> g\n4: kd> !analyze -v\nno errors\n"
BUGCHECK_KDLOG = (
    "*** Fatal System Error: VIDEO_TDR_FAILURE (0x116)\n"
    "BugCheck 116, Parameter 1\n"
)


def gate2_log() -> str:
    return GATE1_OK.replace("a=0x1 b=0xff", "a=0x2 b=0xff") + GATE2_ALLOC


def gate3_log() -> str:
    return (
        gate2_log().replace("a=0x2 b=0xff", "a=0x3 b=0xff")
        + "EvoSafe a=0x0 b=0x0 c=0x0 d=0x0\n"
        + "EvoKick a=0x1 b=0x0 c=0x4 d=0x3\n"
        + "EvoSafe a=0x10 b=0x1 c=0x0 d=0x0\n"
    )


class VerdictTests(unittest.TestCase):
    def test_gate1_pass(self):
        report = decode_gate_evidence(GATE1_OK)
        self.assertEqual(report["expect"], "1")
        self.assertEqual(report["overall"], "PASS")
        self.assertEqual(report["hard_stops"], [])

    def test_gate1_nonzero_caps_fails(self):
        log = GATE1_OK.replace(
            "EvoCaps a=0x0", "EvoCaps a=0x65")
        report = decode_gate_evidence(log)
        self.assertEqual(report["overall"], "FAIL")

    def test_gate2_pass(self):
        report = decode_gate_evidence(gate2_log())
        self.assertEqual(report["expect"], "2")
        self.assertEqual(report["overall"], "PASS")

    def test_gate2_missing_window_warns(self):
        log = GATE1_OK.replace("a=0x1 b=0xff", "a=0x2 b=0xff") + (
            "EvoAlloc a=0x1 b=0x0 c=0x7ec45000 d=0x0\n"
        )
        report = decode_gate_evidence(log)
        self.assertEqual(report["overall"], "WARN")

    def test_gate3_consistent_is_warn_capped(self):
        report = decode_gate_evidence(
            gate3_log(), kick_first="1", lock_first="D")
        self.assertEqual(report["expect"], "3")
        self.assertEqual(report["overall"], "WARN")
        self.assertTrue(report["result"]["consistent"])

    def test_gate3_kick_denied_fails(self):
        report = decode_gate_evidence(
            gate3_log().replace("EvoSafe a=0x0", "EvoSafe a=0x1"),
            kick_first="9", expect="3")
        self.assertEqual(report["overall"], "FAIL")

    def test_gate3_busy_lock_is_hard_stop(self):
        report = decode_gate_evidence(
            gate3_log(), kick_first="1", lock_first="B")
        self.assertEqual(report["overall"], "FAIL")
        self.assertTrue(any("busy" in s for s in report["hard_stops"]))

    def test_gate3_ring_error_fails(self):
        log = gate3_log().replace("d=0x3", "d=0x7f0000")
        report = decode_gate_evidence(
            log, kick_first="1", lock_first="D", expect="3")
        self.assertEqual(report["overall"], "FAIL")

    def test_gate4a_deny_only_warns_not_passes(self):
        log = GATE1_OK.replace(
            "a=0x1 b=0xff", "a=0x5 b=0xff") + "Evo4a a=0x1 b=0x0 c=0x0 d=0x0\n"
        report = decode_gate_evidence(log)
        self.assertEqual(report["expect"], "4a")
        self.assertEqual(report["overall"], "WARN")

    def test_gate4a_alloc_breach_fails(self):
        log = GATE1_OK.replace(
            "a=0x1 b=0xff", "a=0x5 b=0xff") + GATE2_ALLOC
        report = decode_gate_evidence(log)
        self.assertEqual(report["expect"], "4a")
        self.assertEqual(report["overall"], "FAIL")

    def test_gate4_legacy_digit_is_not_4a(self):
        log = GATE1_OK.replace("a=0x1 b=0xff", "a=0x4 b=0xff")
        report = decode_gate_evidence(log, expect="4a")
        self.assertEqual(report["overall"], "FAIL")
        self.assertTrue(any("legacy" in r for r in report["result"]["reasons"]))

    def test_gate5_kdvsync_is_warn_never_pass(self):
        log = (
            GATE1_OK
            + "EvoTyp a=0x800 b=0x0 c=0x2 d=0x0\n"
            + "KdVsCtl a=0x1 b=0x5 c=0x0 d=0x0\n"
            + "KdVsync a=0x1 b=0x0 c=0x0 d=0x0\n"
        )
        report = decode_gate_evidence(log, expect="5")
        self.assertEqual(report["overall"], "WARN")
        self.assertTrue(report["result"]["kdvsync_synthetic_display_only"])

    def test_bugcheck_kdlog_is_hard_stop(self):
        report = decode_gate_evidence(
            GATE1_OK, kdlog_text=BUGCHECK_KDLOG)
        self.assertEqual(report["overall"], "FAIL")
        self.assertTrue(any("bugcheck" in s for s in report["hard_stops"]))

    def test_host_journal_vfio_error_is_hard_stop(self):
        report = decode_gate_evidence(
            GATE1_OK,
            host_journal_text="vfio-pci 0000:08:00.0: Unable to reset device\n")
        self.assertEqual(report["overall"], "FAIL")

    def test_hang_signature_fails(self):
        log = (
            "SetVisN a=0x74e0 b=0x0 c=0x0 d=0x0\n"
            + "FlipVis a=0x0 b=0x0 c=0x0 d=0x0\n" * 133
        )
        report = decode_gate_evidence(log)
        self.assertTrue(report["hang_signature"]["signature"])
        self.assertEqual(report["overall"], "FAIL")

    def test_gate_file_digit_mismatch_is_hard_stop(self):
        report = decode_gate_evidence(GATE1_OK, gate_first="2")
        self.assertEqual(report["overall"], "FAIL")


class CliTests(unittest.TestCase):
    def run_cli(self, *args: str) -> subprocess.CompletedProcess:
        return subprocess.run(
            [sys.executable, str(TOOL), *args],
            capture_output=True, text=True, timeout=60,
        )

    def test_cli_json_and_strict(self):
        with tempfile.TemporaryDirectory() as tmp:
            klog = Path(tmp) / "nvwin_evo_klog.txt"
            klog.write_text(GATE1_OK)
            ok = self.run_cli("--klog", str(klog), "--json")
            self.assertEqual(ok.returncode, 0, ok.stderr)
            self.assertEqual(json.loads(ok.stdout)["overall"], "PASS")
            strict = self.run_cli(
                "--klog", str(klog), "--expect", "5", "--strict")
            self.assertEqual(strict.returncode, 1)

    def test_cli_unreadable_input_exits_2(self):
        proc = self.run_cli("--klog", "/nonexistent/nvwin_klog.txt")
        self.assertEqual(proc.returncode, 2)


if __name__ == "__main__":
    unittest.main()
