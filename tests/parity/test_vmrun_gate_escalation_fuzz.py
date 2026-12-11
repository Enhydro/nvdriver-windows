#!/usr/bin/env python3
"""Fixture fuzz for the gate-escalation evidence decoder.

``tools/vmrun/gate_escalation.py`` (G6-10 adversarial pass): random
and malformed klog/kdlog/journal/preflight/selector/journal-bytes
inputs must never raise, must be deterministic, and must keep the
documented report shape. Regression covered here: a gate-file first
byte of 0xB2 ('²', Unicode digit) previously crashed
``decode_gate_evidence`` via ``int('²')``; it now fails closed with
a hard stop. Synthetic fixtures only — no VM/guest/hardware access.
"""

from __future__ import annotations

import random
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
sys.path.insert(0, str(ROOT / "tools" / "vmrun"))

from gate_escalation import decode_gate_evidence  # noqa: E402

VALID_OVERALL = {"PASS", "WARN", "FAIL"}
VALID_EXPECT = {"1", "2", "3", "4a", "5", "5a", "5b"}
REQUIRED_KEYS = {
    "expect", "selected_gate", "ambiguous_gate", "overall", "result",
    "hard_stops", "hang_signature", "evo_gates_1_3", "truncated",
    "unparsed_count", "census", "g5_journal", "kdlog_health",
    "gate_file_first_byte", "kick_file_first_byte", "lock_file_first_byte",
    "preflight_artifact_present", "selector_audit_artifact_present",
    "qemu_img_checks", "stability_attestation", "not_verified",
}

FRAGMENTS = [
    "EvoGate a=0x1 b=0xff c=0x4 d=0x54\n",
    "EvoCaps a=0x0 b=0x24 c=0x0 d=0x0\n",
    "ProbeOK a=0x1 b=0x174a1000 c=0x174 d=0x5\n",
    "EvoAlloc a=0x1 b=0x0 c=0x7ec45000 d=0x0\n",
    "FlipVis a=0x74e0 b=0x0 c=0x0 d=0x0\n",
    "SetVis a=0x9 b=0x1 c=0x2 d=0x3\n",
    "garbage line without fields\n",
    "\n",
    "   \n",
    "EvoGate a=notanumber\n",
    "EvoGate a=0xZZZZ\n",
    "x" * 5000 + "\n",
    "²³ unicode digits binary\x00nul\n",
    "tab\tseparated\tfields a=0x1\n",
    "EvoGate a=0x5 b=0xff c=0x4 d=0x54\r\n",
    "﻿EvoGate a=0x1\n",
]


def _random_text(rng: random.Random) -> str:
    parts = [rng.choice(FRAGMENTS) for _ in range(rng.randrange(0, 40))]
    text = "".join(parts)
    if rng.random() < 0.3 and text:
        cut = rng.randrange(len(text) + 1)
        text = text[:cut]
    return text


class GateEscalationFuzzTests(unittest.TestCase):
    def _check_report(self, report: dict) -> None:
        self.assertTrue(REQUIRED_KEYS.issubset(report.keys()))
        self.assertIn(report["overall"], VALID_OVERALL)
        self.assertIn(report["expect"], VALID_EXPECT)
        self.assertIsInstance(report["hard_stops"], list)
        self.assertTrue(all(isinstance(s, str) for s in report["hard_stops"]))
        if report["hard_stops"]:
            self.assertEqual(report["overall"], "FAIL")

    def test_random_klog_texts_never_raise_and_are_deterministic(self) -> None:
        rng = random.Random(0xE6_0010)
        for _ in range(300):
            text = _random_text(rng)
            report = decode_gate_evidence(text)
            self._check_report(report)
            self.assertEqual(report, decode_gate_evidence(text))

    def test_arbitrary_bytes_decoded_as_text_never_raise(self) -> None:
        rng = random.Random(0xE6_0011)
        for _ in range(200):
            raw = bytes(rng.randrange(256) for _ in range(rng.randrange(0, 600)))
            text = raw.decode("utf-8", errors="replace")
            self._check_report(decode_gate_evidence(text))

    def test_unicode_digit_gate_first_fails_closed_not_crash(self) -> None:
        # Regression: '²'.isdigit() is True but int('²') raises ValueError;
        # a gate file whose first byte is 0xB2 used to crash the decoder.
        for token in ["²", "³", "1²", "٣", "４", "四", "x", " ", "", "12", "0"]:
            report = decode_gate_evidence(
                "EvoGate a=0x1 b=0xff c=0x4 d=0x54\n", gate_first=token
            )
            self._check_report(report)
            if token == "1":
                self.assertEqual(report["hard_stops"], [])
            elif token.isascii() and token.isdigit():
                self.assertTrue(
                    any("gate file digit" in s for s in report["hard_stops"]),
                    f"token={token!r} stops={report['hard_stops']}",
                )
            elif token:
                self.assertTrue(
                    any("unreadable token" in s for s in report["hard_stops"]),
                    f"token={token!r} stops={report['hard_stops']}",
                )

    def test_malformed_artifacts_fail_closed(self) -> None:
        rng = random.Random(0xE6_0012)
        base = "EvoGate a=0x1 b=0xff c=0x4 d=0x54\n"
        for _ in range(120):
            kwargs = dict(
                kdlog_text=_random_text(rng),
                host_journal_text=_random_text(rng),
                preflight_json_text=rng.choice(
                    ["{not json", "[]", "null", "42", '"str"', '{"ok": false}']
                ),
                selector_audit_json_text=rng.choice(
                    ["{bad", "[]", "{}", '{"ok": false}', '{"ok": true}']
                ),
                g5_journal_bytes=bytes(
                    rng.randrange(256) for _ in range(rng.randrange(0, 300))
                ),
                gate_first=rng.choice([None, "1", "2", "²", "x"]),
                kick_first=rng.choice([None, "1", "0"]),
                lock_first=rng.choice([None, "B", "D", "x"]),
            )
            report = decode_gate_evidence(base, **kwargs)
            self._check_report(report)
            self.assertEqual(report, decode_gate_evidence(base, **kwargs))

    def test_unparseable_preflight_is_hard_stop(self) -> None:
        report = decode_gate_evidence(
            "EvoGate a=0x1 b=0xff c=0x4 d=0x54\n",
            preflight_json_text="{not json",
        )
        self.assertTrue(
            any("preflight" in s for s in report["hard_stops"]),
            f"stops={report['hard_stops']}",
        )
        self.assertEqual(report["overall"], "FAIL")

    def test_empty_and_bom_only_inputs(self) -> None:
        for text in ["", " ", "\n\n\n", "﻿", "﻿\n"]:
            report = decode_gate_evidence(text)
            self._check_report(report)
            self.assertEqual(report["total_records"] if "total_records" in report else 0, 0)


if __name__ == "__main__":
    unittest.main()
