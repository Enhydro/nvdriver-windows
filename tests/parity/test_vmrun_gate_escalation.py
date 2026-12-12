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


PREFLIGHT_OK_JSON = (
    '{"ok": true, "blocked": false, "checks": ['
    '{"name": "previous_boot_clean_shutdown", "ok": true}, '
    '{"name": "launch_gate", "ok": true}]}'
)
PREFLIGHT_FAIL_JSON = (
    '{"ok": false, "blocked": true, "checks": ['
    '{"name": "launch_gate", "ok": false}]}'
)
QEMU_OK_JSON = (
    '{"filename": "disk.qcow2", "format": "qcow2", "check-errors": 0, '
    '"total-clusters": 256}'
)
QEMU_ERR_JSON = (
    '{"filename": "disk.qcow2", "format": "qcow2", "check-errors": 2}'
)
QEMU_LEAK_JSON = (
    '{"filename": "disk.qcow2", "format": "qcow2", "check-errors": 0, '
    '"leaked-clusters": 3}'
)
TRAINING_LOG = (
    GATE1_OK
    + "EvoHeadLk a=0x00000100 b=0x00000064 c=0x1 d=0x0\n"
    + "G5Jnl a=0x00010001 b=0x5 c=0x0 d=0x0\n"
)


class HostArtifactTests(unittest.TestCase):
    def test_preflight_ok_no_hard_stop(self):
        report = decode_gate_evidence(
            GATE1_OK, preflight_json_text=PREFLIGHT_OK_JSON)
        self.assertEqual(report["overall"], "PASS")
        self.assertTrue(report["preflight_artifact_present"])

    def test_preflight_fail_is_hard_stop(self):
        report = decode_gate_evidence(
            GATE1_OK, preflight_json_text=PREFLIGHT_FAIL_JSON)
        self.assertEqual(report["overall"], "FAIL")
        self.assertTrue(any("launch_gate" in s for s in report["hard_stops"]))

    def test_preflight_malformed_fails_closed(self):
        report = decode_gate_evidence(
            GATE1_OK, preflight_json_text="not json")
        self.assertEqual(report["overall"], "FAIL")

    def test_qemu_errors_hard_stop_leaks_warn_only(self):
        bad = decode_gate_evidence(
            GATE1_OK, qemu_img_check_texts=[QEMU_ERR_JSON])
        self.assertEqual(bad["overall"], "FAIL")
        leak = decode_gate_evidence(
            GATE1_OK, qemu_img_check_texts=[QEMU_OK_JSON, QEMU_LEAK_JSON])
        self.assertEqual(leak["overall"], "PASS")
        self.assertEqual(len(leak["qemu_img_checks"]), 2)
        self.assertEqual(leak["qemu_img_checks"][1]["leaked_clusters"], 3)

    def test_qemu_malformed_fails_closed(self):
        report = decode_gate_evidence(
            GATE1_OK, qemu_img_check_texts=["{broken"])
        self.assertEqual(report["overall"], "FAIL")

    def test_selector_audit_no_go_is_hard_stop(self):
        no_go = (
            '{"ok": false, "d2_clear": false, "findings": ['
            '{"id": "D2_BARE_LEGACY", "severity": "critical"}]}'
        )
        report = decode_gate_evidence(
            GATE1_OK, selector_audit_json_text=no_go)
        self.assertEqual(report["overall"], "FAIL")
        self.assertTrue(any(
            "D2_BARE_LEGACY" in s for s in report["hard_stops"]))
        ok = decode_gate_evidence(
            GATE1_OK,
            selector_audit_json_text='{"ok": true, "findings": []}')
        self.assertEqual(ok["overall"], "PASS")
        self.assertTrue(ok["selector_audit_artifact_present"])

    def test_selector_audit_malformed_fails_closed(self):
        report = decode_gate_evidence(
            GATE1_OK, selector_audit_json_text="{broken")
        self.assertEqual(report["overall"], "FAIL")

    def test_stability_attestation_recorded_not_judged(self):
        report = decode_gate_evidence(
            GATE1_OK, stability_attestation_present=True)
        self.assertEqual(report["stability_attestation"],
                         "recorded-not-judged")
        self.assertEqual(report["overall"], "PASS")


class Gate5SplitTests(unittest.TestCase):
    def test_5a_training_sub_evidence_capped_warn(self):
        report = decode_gate_evidence(TRAINING_LOG, expect="5a")
        self.assertEqual(report["overall"], "WARN")
        sub = report["result"]["training_sub_evidence"]
        self.assertTrue(sub["present"])
        self.assertFalse(sub["trained_aligned_proven"])
        self.assertFalse(sub["payload_proven"])

    def test_5a_evo_touch_fails(self):
        report = decode_gate_evidence(
            TRAINING_LOG + "EvoKick a=0x1 b=0x0 c=0x4 d=0x3\n",
            expect="5a")
        self.assertEqual(report["overall"], "FAIL")

    def test_5b_requires_training_and_never_passes(self):
        report = decode_gate_evidence(
            TRAINING_LOG
            + "EvoTyp a=0x800 b=0x0 c=0x2 d=0x0\n"
            + "KdVsync a=0x1 b=0x0 c=0x0 d=0x0\n",
            expect="5b")
        self.assertEqual(report["overall"], "WARN")
        self.assertTrue(
            report["result"]["training_sub_evidence"]["present"])

    def test_5a_without_journal_strictly_capped(self):
        report = decode_gate_evidence(
            GATE1_OK
            + "EvoHeadLk a=0x00000100 b=0x00000064 c=0x1 d=0x0\n"
            + "G5Deny a=0x1 b=0x1 c=0x0 d=0x0\n",
            expect="5a")
        self.assertEqual(report["overall"], "WARN")
        self.assertNotEqual(report["result"]["verdict"], "PASS")
        reasons = " ".join(report["result"]["reasons"])
        self.assertIn("without the journal", reasons)
        self.assertIn("stage 1 selected and denied", reasons)
        sub = report["result"]["training_sub_evidence"]
        self.assertEqual(sub["g5deny_last_stage_code"], 1)
        self.assertFalse(sub["journal_present"])

    def test_5a_with_journal_still_never_passes(self):
        report = decode_gate_evidence(TRAINING_LOG, expect="5a")
        self.assertEqual(report["overall"], "WARN")
        self.assertFalse(
            report["result"]["training_sub_evidence"]
            ["trained_aligned_proven"])

    def test_5b_without_training_flagged(self):
        report = decode_gate_evidence(GATE1_OK, expect="5b")
        self.assertEqual(report["overall"], "WARN")
        self.assertTrue(any(
            "5a" in r for r in report["result"]["reasons"]))


CLEAN_EVENTS = "2026-12-11 Application 1001 explorer.exe information\n"
HANG_EVENTS = "2026-12-11 Application Hang 1002 explorer.exe faulting\n"

HW_FLIP_LOG = (
    "HwVblank a=0x1 b=0x3e8 c=0x0 d=0x0\n"
    "HwVblank a=0x2 b=0x7d0 c=0x0 d=0x0\n"
    "HwVblank a=0x3 b=0xbb8 c=0x0 d=0x0\n"
    "FlipTok a=0x1 b=0x0 c=0x2a d=0x0\n"
    "FlipTok a=0x2 b=0x1 c=0x2a d=0x0\n"
    "ScanC a=0x400 b=0x0 c=0x100 d=0x0\n"
    "ScanC a=0x800 b=0x0 c=0x200 d=0x1\n"
    "ScanC a=0xc00 b=0x0 c=0x38 d=0x0\n"
)


class Stage6Tests(unittest.TestCase):
    def test_6a_pass_and_warn_without_events(self):
        log = GATE1_OK + "SetVisN a=0x10 b=0x1 c=0x0 d=0x0\n"
        ok = decode_gate_evidence(
            log, expect="6a", guest_events_text=CLEAN_EVENTS,
            panel_observed_minutes=2.0)
        self.assertEqual(ok["overall"], "PASS")
        warn = decode_gate_evidence(log, expect="6a")
        self.assertEqual(warn["overall"], "WARN")

    def test_6a_fail_when_never_visible(self):
        log = GATE1_OK + "SetVisN a=0x10 b=0x0 c=0x0 d=0x0\n"
        report = decode_gate_evidence(
            log, expect="6a", guest_events_text=CLEAN_EVENTS,
            panel_observed_minutes=2.0)
        self.assertEqual(report["overall"], "FAIL")

    def test_6b_pass_conjunction(self):
        report = decode_gate_evidence(
            GATE1_OK + HW_FLIP_LOG, expect="6b",
            guest_events_text=CLEAN_EVENTS,
            panel_observed_minutes=10.0)
        self.assertEqual(report["overall"], "PASS")
        sub = report["result"]["stage6_sub_evidence"]
        self.assertEqual(sub["flip_tokens"]["paired"], 1)
        self.assertFalse(sub["synthetic_vblank_only"])

    def test_6b_fail_synthetic_vblank_only(self):
        log = (GATE1_OK
               + "KdVsCtl a=0x1 b=0x5 c=0x0 d=0x0\n"
               + "KdVsync a=0x1 b=0x0 c=0x0 d=0x0\n"
               + "FlipTok a=0x1 b=0x0 c=0x2a d=0x0\n"
               + "FlipTok a=0x2 b=0x1 c=0x2a d=0x0\n")
        report = decode_gate_evidence(
            log, expect="6b", guest_events_text=CLEAN_EVENTS,
            panel_observed_minutes=10.0)
        self.assertEqual(report["overall"], "FAIL")

    def test_6b_fail_apphang_and_token_wait(self):
        hang = decode_gate_evidence(
            GATE1_OK + HW_FLIP_LOG, expect="6b",
            guest_events_text=HANG_EVENTS,
            panel_observed_minutes=10.0)
        self.assertEqual(hang["overall"], "FAIL")
        wait_log = (GATE1_OK + HW_FLIP_LOG
                    + "FlipTok a=0x3 b=0x0 c=0x99 d=0x0\n")
        # paired still 1 from id 0x2a; unretired extra token alone
        # is not FAIL — a pure token-wait fixture must have none paired
        wait_only = (
            GATE1_OK
            + "HwVblank a=0x1 b=0x3e8 c=0x0 d=0x0\n"
            + "HwVblank a=0x2 b=0x7d0 c=0x0 d=0x0\n"
            + "FlipTok a=0x1 b=0x0 c=0x99 d=0x0\n")
        wait = decode_gate_evidence(
            wait_only, expect="6b", guest_events_text=CLEAN_EVENTS,
            panel_observed_minutes=10.0)
        self.assertEqual(wait["overall"], "FAIL")
        self.assertEqual(hang["overall"], "FAIL")
        self.assertEqual(
            decode_gate_evidence(
                wait_log, expect="6b",
                guest_events_text=CLEAN_EVENTS,
                panel_observed_minutes=10.0)["overall"], "PASS")

    def test_6b_warn_short_panel_observation(self):
        report = decode_gate_evidence(
            GATE1_OK + HW_FLIP_LOG, expect="6b",
            guest_events_text=CLEAN_EVENTS, panel_observed_minutes=5.0)
        self.assertEqual(report["overall"], "WARN")

    def test_6c_inconclusive_without_emitter(self):
        report = decode_gate_evidence(
            GATE1_OK, expect="6c", guest_events_text=CLEAN_EVENTS,
            panel_observed_minutes=2.0)
        self.assertEqual(report["overall"], "WARN")
        self.assertEqual(
            report["result"]["stage6_sub_evidence"]
            ["proposed_6c_records"], 0)

    def test_6d_pass_and_warn(self):
        log = GATE1_OK + "KdStopP a=0x1 b=0x0 c=0x0 d=0x0\n"
        ok = decode_gate_evidence(
            log, expect="6d", guest_events_text=CLEAN_EVENTS,
            panel_observed_minutes=2.0)
        self.assertEqual(ok["overall"], "PASS")
        warn = decode_gate_evidence(
            GATE1_OK, expect="6d", guest_events_text=CLEAN_EVENTS,
            panel_observed_minutes=2.0)
        self.assertEqual(warn["overall"], "WARN")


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

    def test_cli_host_artifacts_and_5a(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "klog.txt").write_text(TRAINING_LOG)
            (root / "preflight.json").write_text(PREFLIGHT_OK_JSON)
            (root / "qemu.json").write_text(QEMU_OK_JSON)
            (root / "attest.txt").write_text("CPU stock, RAM stable\n")
            proc = self.run_cli(
                "--klog", str(root / "klog.txt"), "--expect", "5a",
                "--preflight-json", str(root / "preflight.json"),
                "--qemu-img-check", str(root / "qemu.json"),
                "--stability-attestation", str(root / "attest.txt"),
                "--json")
            self.assertEqual(proc.returncode, 0, proc.stderr)
            report = json.loads(proc.stdout)
            self.assertEqual(report["overall"], "WARN")
            self.assertEqual(report["stability_attestation"],
                             "recorded-not-judged")

    def test_cli_unreadable_input_exits_2(self):
        proc = self.run_cli("--klog", "/nonexistent/nvwin_klog.txt")
        self.assertEqual(proc.returncode, 2)


if __name__ == "__main__":
    unittest.main()
