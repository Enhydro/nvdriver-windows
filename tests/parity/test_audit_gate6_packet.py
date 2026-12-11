#!/usr/bin/env python3
"""Unit tests for the gate-6 evidence-packet checker.

Synthetic packet fixtures only — no VM, guest, kd session, or
hardware access. The 5b substrate verdict is produced by the reused
G5-8 decoder (``decode_gate_evidence``); fixtures use gate-2-shaped
klog lines (substrate WARN, never FAIL) plus packet-specific legs.
Covers: full 6a+6b PASS, synthetic-only vblank FAIL, missing
artifact FAIL, chain-rule INCONCLUSIVE, 6c-no-emitter INCONCLUSIVE,
unreadable packet, and the CLI exit codes.
"""

from __future__ import annotations

import contextlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from audit_gate6_packet import main, validate_packet  # noqa: E402

SHA = "a" * 64

KLOG_BASE = (
    "EvoGate a=0x2 b=0xff c=0x4 d=0x54\n"
    "EvoAlloc a=0x1 b=0x0 c=0x7ec45000 d=0x0\n"
    "EvoAlloc a=0x2 b=0x0 c=0x0 d=0x0\n"
    "EvoAlloc a=0x3 b=0x4 c=0x4 d=0x0\n"
    "EvoAlloc a=0x20 b=0x0 c=0x7ec44000 d=0x0\n"
    "EvoAlloc a=0x30 b=0x0 c=0x4 d=0x0\n"
    "EvoAlloc a=0x40 b=0x0 c=0x0 d=0x0\n"
    "SetVisN a=0x0 b=0x1 c=0x0 d=0x0\n"
)

KLOG_6B_OK = KLOG_BASE + (
    "HwVblank a=0x1 b=0x1000 c=0x0 d=0x0\n"
    "HwVblank a=0x2 b=0x2000 c=0x0 d=0x0\n"
    "HwVblank a=0x3 b=0x3000 c=0x0 d=0x0\n"
    "FlipTok a=0x0 b=0x0 c=0x7 d=0x0\n"
    "FlipTok a=0x0 b=0x1 c=0x7 d=0x0\n"
    "ScanC a=0x0 b=0x0 c=0x3c d=0x0\n"
    "ScanC a=0x0 b=0x0 c=0x1f4 d=0x0\n"
)

KLOG_SYNTHETIC_ONLY = KLOG_BASE + (
    "KdVsync a=0x0 b=0x0 c=0x0 d=0x0\n"
    "KdVsCtl a=0x0 b=0x0 c=0x0 d=0x0\n"
    "FlipTok a=0x0 b=0x0 c=0x7 d=0x0\n"
    "FlipTok a=0x0 b=0x1 c=0x7 d=0x0\n"
    "ScanC a=0x0 b=0x0 c=0x3c d=0x0\n"
    "ScanC a=0x0 b=0x0 c=0x1f4 d=0x0\n"
)


def make_packet(
    base: Path,
    *,
    stages: dict,
    token: str,
    klog: str = KLOG_6B_OK,
    events: str = "no hang events\n",
    panel_minutes: int = 12,
    dump_summary: str = "DWM token thread: not waiting (kd -z)\n",
    window_minutes: int = 12,
) -> Path:
    packet = base / "packet"
    packet.mkdir(parents=True, exist_ok=True)
    manifest = {
        "build_id": "gate-000000",
        "sys_sha256": SHA,
        "gate_selector_token": token,
        "ts_unit": "ns",
        "window_minutes": window_minutes,
        "stages": stages,
        "approvals": [
            {"role": "user", "action": "enable", "when": "2026-12-11T00:00Z"}
        ],
    }
    (packet / "manifest.json").write_text(
        json.dumps(manifest), encoding="utf-8"
    )
    (packet / "klog.txt").write_text(klog, encoding="utf-8")
    (packet / "guest_events.txt").write_text(events, encoding="utf-8")
    (packet / "panel_attestation.json").write_text(
        json.dumps(
            {
                "observer": "operator",
                "minutes": panel_minutes,
                "visible": True,
                "description": "1920x1080@60 desktop visible",
            }
        ),
        encoding="utf-8",
    )
    if dump_summary is not None:
        (packet / "dump_summary.txt").write_text(
            dump_summary, encoding="utf-8"
        )
    return packet


class PacketVerdictTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name)

    def test_full_6a_6b_packet_passes(self) -> None:
        packet = make_packet(
            self.base,
            stages={"6a": {"claimed": True}, "6b": {"claimed": True}},
            token="4",
        )
        report = validate_packet(packet)
        self.assertEqual(report["overall"], "PASS", report)
        self.assertEqual(report["stages"]["6a"]["verdict"], "PASS")
        self.assertEqual(report["stages"]["6b"]["verdict"], "PASS")
        self.assertNotEqual(report["substrate"]["overall"], "FAIL")

    def test_synthetic_only_vblank_fails_6b(self) -> None:
        packet = make_packet(
            self.base,
            stages={"6a": {"claimed": True}, "6b": {"claimed": True}},
            token="4",
            klog=KLOG_SYNTHETIC_ONLY,
        )
        report = validate_packet(packet)
        self.assertEqual(report["overall"], "FAIL", report)
        self.assertEqual(report["stages"]["6b"]["verdict"], "FAIL")
        reasons = " ".join(report["stages"]["6b"]["reasons"])
        self.assertIn("synthetic-only", reasons)

    def test_missing_dump_summary_fails_6b(self) -> None:
        packet = make_packet(
            self.base,
            stages={"6a": {"claimed": True}, "6b": {"claimed": True}},
            token="4",
            dump_summary=None,
        )
        report = validate_packet(packet)
        self.assertEqual(report["stages"]["6b"]["verdict"], "FAIL")

    def test_chain_rule_without_prior_is_inconclusive(self) -> None:
        packet = make_packet(
            self.base,
            stages={"6b": {"claimed": True}},
            token="4",
        )
        report = validate_packet(packet)
        self.assertEqual(report["stages"]["6b"]["verdict"], "INCONCLUSIVE")
        self.assertEqual(report["overall"], "INCONCLUSIVE")

    def test_6c_without_emitter_records_is_inconclusive(self) -> None:
        packet = make_packet(
            self.base,
            stages={
                "6a": {"claimed": True},
                "6b": {"claimed": True},
                "6c": {"claimed": True},
            },
            token="5",
        )
        report = validate_packet(packet)
        self.assertEqual(report["stages"]["6c"]["verdict"], "INCONCLUSIVE")

    def test_apphang_event_fails_claimed_stage(self) -> None:
        packet = make_packet(
            self.base,
            stages={"6a": {"claimed": True}},
            token="3",
            events="Application Hang 1002 explorer.exe faulting\n",
            panel_minutes=2,
        )
        report = validate_packet(packet)
        self.assertEqual(report["overall"], "FAIL", report)
        self.assertEqual(report["stages"]["6a"]["verdict"], "FAIL")

    def test_unreadable_packet_is_inconclusive(self) -> None:
        report = validate_packet(self.base / "does-not-exist")
        self.assertEqual(report["overall"], "INCONCLUSIVE")
        self.assertTrue(report["errors"])

    def test_cli_exit_codes(self) -> None:
        packet = make_packet(
            self.base,
            stages={"6a": {"claimed": True}, "6b": {"claimed": True}},
            token="4",
        )
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(main(["--packet", str(packet)]), 0)
        self.assertIn("overall: PASS", out.getvalue())

        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(
                main(["--packet", str(self.base / "missing")]), 2
            )


class RealRepoTests(unittest.TestCase):
    def test_no_packet_in_repo_is_inconclusive(self) -> None:
        report = validate_packet(ROOT / "no-such-packet-dir")
        self.assertEqual(report["overall"], "INCONCLUSIVE")
        for stage in ("6a", "6b", "6c", "6d"):
            self.assertEqual(
                report["stages"][stage]["verdict"], "INCONCLUSIVE"
            )


if __name__ == "__main__":
    unittest.main()
