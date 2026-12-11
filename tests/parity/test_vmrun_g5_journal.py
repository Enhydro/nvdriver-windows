#!/usr/bin/env python3
"""Unit tests for the host-side gate-5 journal mirror.

``tools/vmrun/g5_journal.py`` mirrors ``gate5_journal.rs`` (binary
decoder, journal step-id space v2) and ``vm_evidence.rs:update_gate5``
(text fold). Golden vectors are shared with the Rust unit tests in
``gate5_journal/tests.rs`` / ``vm_evidence.rs``. Synthetic fixtures
only — no VM, guest, or hardware access. Evidence `[V]` offline.
"""

from __future__ import annotations

import json
import random
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
sys.path.insert(0, str(ROOT / "tools" / "vmrun"))

import g5_journal  # noqa: E402
from g5_journal import (  # noqa: E402
    decode_entry,
    decode_journal,
    encode_entry,
    parse_g5_text,
    step_id_valid,
    summarize,
)
from gate_escalation import decode_gate_evidence  # noqa: E402

TOOL = ROOT / "tools" / "vmrun" / "g5_journal.py"
ESC_TOOL = ROOT / "tools" / "vmrun" / "gate_escalation.py"


class GoldenVectorTests(unittest.TestCase):
    def test_golden_entry_bytes(self):
        raw = encode_entry(0x01020304, 20, "Ok", 1250, 0x1FFF)
        self.assertEqual(
            list(raw),
            [0x04, 0x03, 0x02, 0x01, 20, 0x00, 0x01, 0x00,
             0xE2, 0x04, 0x00, 0x00, 0xFF, 0x1F, 0x00, 0x00],
        )
        entry = decode_entry(raw)
        self.assertEqual(entry["seq"], 0x01020304)
        self.assertEqual(entry["step_id"], 20)
        self.assertEqual(entry["status"], "Ok")
        self.assertEqual(entry["elapsed_ms"], 1250)
        self.assertEqual(entry["detail"], 0x1FFF)

    def test_status_codes_round_trip(self):
        for code, name in enumerate(g5_journal.STATUS_NAMES):
            raw = encode_entry(7, 9, name, 42, 0x800)
            entry = decode_entry(raw)
            self.assertEqual(entry["status"], name)
            self.assertEqual(entry["status_code"], code)
            self.assertEqual(raw[g5_journal.OFF_RESERVED], 0)

    def test_malformed_entries_rejected(self):
        good = bytearray(encode_entry(7, 9, "Intent", 42, 0x800))
        for offset, value in (
            (g5_journal.OFF_RESERVED, 1),
            (g5_journal.OFF_STATUS, 9),
            (g5_journal.OFF_STEP_ID, 14),  # v2 gap band 14..15
            (g5_journal.OFF_STEP_ID, 32),  # above undo id 31
        ):
            bad = bytearray(good)
            bad[offset] = value
            self.assertIsNone(decode_entry(bytes(bad)), f"offset {offset}")
        self.assertIsNone(decode_entry(bytes(good[:15])))
        self.assertTrue(step_id_valid(0) and step_id_valid(13))
        self.assertTrue(step_id_valid(16) and step_id_valid(31))
        self.assertFalse(step_id_valid(14) or step_id_valid(15)
                         or step_id_valid(32))


class DecodeJournalTests(unittest.TestCase):
    def _pack(self, rows):
        return b"".join(
            encode_entry(seq, step, status, elapsed, detail)
            for seq, step, status, elapsed, detail in rows
        )

    def test_hung_step_bisected_then_closed(self):
        data = self._pack([
            (0, 8, "Intent", 0, 0), (1, 8, "Ok", 1, 0),
            (2, 20, "Intent", 2, 0x1FFF),
        ])
        decoded = decode_journal(data)
        self.assertEqual(decoded["valid_entries"], 3)
        self.assertEqual(decoded["malformed_entries"], 0)
        self.assertEqual(decoded["seq_gaps"], 0)
        self.assertEqual(decoded["truncated_bytes"], 0)
        self.assertIsNone(decoded["sealed"])
        self.assertEqual(decoded["hung_step_id"], 20)
        self.assertEqual(decoded["last_unclosed"]["seq"], 2)

        sealed = self._pack([
            (0, 8, "Intent", 0, 0), (1, 8, "Ok", 1, 0),
            (2, 20, "Intent", 2, 0x1FFF), (3, 20, "Ok", 900, 0x1FFF),
            (4, 30, "SealedClean", 901, 0x1FFF),
        ])
        decoded2 = decode_journal(sealed)
        self.assertEqual(decoded2["sealed"], "SealedClean")
        self.assertIsNone(decoded2["hung_step_id"])

    def test_counts_gaps_malformed_truncation_post_seal(self):
        buf = bytearray(self._pack([
            (10, 0, "Intent", 0, 0),
            (12, 0, "Ok", 0, 0),  # gap: 11 missing
            (13, 30, "SealedClean", 0, 0),
            (14, 20, "Ok", 0, 0),  # post-seal -> malformed
        ]))
        bad_reserved = bytearray(encode_entry(15, 20, "Ok", 0, 0))
        bad_reserved[g5_journal.OFF_RESERVED] = 7
        bad_status = bytearray(encode_entry(16, 20, "Ok", 0, 0))
        bad_status[g5_journal.OFF_STATUS] = 200
        buf += bad_reserved + bad_status + b"\x01\x02\x03\x04\x05"
        decoded = decode_journal(bytes(buf))
        self.assertEqual(decoded["valid_entries"], 3)
        self.assertEqual(decoded["malformed_entries"], 3)
        self.assertEqual(decoded["seq_gaps"], 1)
        self.assertEqual(decoded["truncated_bytes"], 5)
        self.assertEqual(decoded["sealed"], "SealedClean")
        self.assertEqual(decode_journal(b"")["valid_entries"], 0)
        self.assertEqual(decode_journal(b"\x01\x02\x03")["truncated_bytes"], 3)

    def test_random_bytes_bounded(self):
        rng = random.Random(0x51AB3C9D)
        for _ in range(500):
            length = rng.randrange(0, 2100)
            data = bytes(rng.randrange(256) for _ in range(length))
            decoded = decode_journal(data)
            chunks = length // 16
            self.assertLessEqual(
                decoded["valid_entries"] + decoded["malformed_entries"],
                chunks)
            self.assertEqual(decoded["truncated_bytes"], length % 16)
            self.assertLessEqual(decoded["entries_len"], 64)


class TextFoldTests(unittest.TestCase):
    def test_hung_checkpoint_and_seal(self):
        hung = parse_g5_text(
            "G5Jnl a=0x1000a b=0x2a c=0x1ff d=0x1388\n"
            "G5Jnl a=0xa b=0x2a c=0x1ff d=0x1388\n")
        self.assertEqual(hung["records"], 2)
        self.assertEqual(hung["last_step_id"], 10)  # PublishCore (v2)
        self.assertEqual(hung["last_status"], 0)
        self.assertEqual(hung["last_elapsed_ms"], 0x2A)
        self.assertEqual(hung["unclosed_step_id"], 10)
        self.assertIsNone(hung["sealed_status"])

        done = parse_g5_text(
            "G5Jnl a=0xa b=0x2a c=0x1ff d=0x1388\n"
            "G5Jnl a=0x1000a b=0x40 c=0x3ff d=0x1388\n"
            "G5Fail a=0x50015 b=0x50 c=0x3ff d=0x1000\n"
            "G5Jnl a=0x6001e b=0x60 c=0x3ff d=0x1000\n")
        self.assertEqual(done["records"], 4)
        self.assertEqual(done["failures"], 1)
        self.assertIsNone(done["unclosed_step_id"])
        self.assertEqual(done["sealed_status"], "SealedClean")
        self.assertEqual(done["last_step_id"], 30)

        plain = parse_g5_text("ProbeOK a=0x1 b=0x2 c=0x3 d=0x4\n")
        self.assertEqual(plain["records"], 0)
        self.assertIsNone(plain["unclosed_step_id"])

    def test_summarize_precedence(self):
        journal = encode_entry(0, 20, "Intent", 0, 0)
        text = "G5Jnl a=0xa b=0x1 c=0x0 d=0x0\n"
        both = summarize(text, journal)
        self.assertEqual(both["hung_step_id"], 20)
        self.assertEqual(both["hung_source"], "binary")
        text_only = summarize(text)
        self.assertEqual(text_only["hung_step_id"], 10)
        self.assertEqual(text_only["hung_source"], "text")
        self.assertIsNone(text_only["binary"])


class EscalationHookTests(unittest.TestCase):
    GATE5_KLOG = (
        "EvoGate a=0x5 b=0xff c=0x4 d=0x54\n"
        "G5Jnl a=0xa b=0x2a c=0x1ff d=0x1388\n"
    )

    def test_decode_gate_evidence_carries_g5_summary(self):
        journal = encode_entry(0, 20, "Intent", 0, 0)
        report = decode_gate_evidence(
            self.GATE5_KLOG, expect="5", g5_journal_bytes=journal)
        self.assertEqual(report["g5_journal"]["hung_step_id"], 20)
        self.assertEqual(report["g5_journal"]["hung_source"], "binary")
        sub = report["result"]["training_sub_evidence"]
        self.assertEqual(
            sub["g5_journal_summary"]["hung_step_id"], 20)

    def test_decode_gate_evidence_text_only_fallback(self):
        report = decode_gate_evidence(self.GATE5_KLOG, expect="5")
        self.assertEqual(report["g5_journal"]["hung_step_id"], 10)
        self.assertEqual(report["g5_journal"]["hung_source"], "text")
        self.assertIsNone(report["g5_journal"]["binary"])

    def test_cli_json(self):
        with tempfile.TemporaryDirectory() as tmp:
            klog = Path(tmp) / "nvwin_klog.txt"
            journal_path = Path(tmp) / "nvwin_g5_journal.bin"
            klog.write_text(self.GATE5_KLOG, encoding="utf-8")
            journal_path.write_bytes(encode_entry(0, 20, "Intent", 0, 0))
            proc = subprocess.run(
                [sys.executable, str(TOOL), "--klog", str(klog),
                 "--journal", str(journal_path), "--json"],
                capture_output=True, text=True, timeout=30)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            summary = json.loads(proc.stdout)
            self.assertEqual(summary["hung_step_id"], 20)
            self.assertEqual(summary["hung_source"], "binary")

    def test_escalation_cli_g5_journal_flag(self):
        with tempfile.TemporaryDirectory() as tmp:
            klog = Path(tmp) / "nvwin_klog.txt"
            journal_path = Path(tmp) / "nvwin_g5_journal.bin"
            klog.write_text(self.GATE5_KLOG, encoding="utf-8")
            journal_path.write_bytes(encode_entry(0, 20, "Intent", 0, 0))
            proc = subprocess.run(
                [sys.executable, str(ESC_TOOL), "--klog", str(klog),
                 "--expect", "5", "--g5-journal", str(journal_path),
                 "--json"],
                capture_output=True, text=True, timeout=30)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            report = json.loads(proc.stdout)
            self.assertEqual(report["g5_journal"]["hung_step_id"], 20)


class DiffVectorTests(unittest.TestCase):
    """Rust<->Python differential parity over generated journal dumps.

    Vectors are generated by the Rust decoder (`build_diff_vectors_json`
    in ``src/nvidia/tests/fuzz_gate5_journal.rs``) and checked in at
    ``tests/parity/g5_journal_diff_vectors.json`` — regenerate there,
    never hand-edit. The Rust drift test pins the file to the
    generator; this test pins the Python mirror to the Rust fields.
    """

    VECTORS = ROOT / "tests" / "parity" / "g5_journal_diff_vectors.json"

    def test_all_vectors_decode_identically(self):
        data = json.loads(self.VECTORS.read_text(encoding="utf-8"))
        cases = data["cases"]
        self.assertGreaterEqual(len(cases), 48)
        self.assertEqual(
            {c["kind"] for c in cases}, {"edge", "random", "structured"}
        )
        for case in cases:
            with self.subTest(case=case["name"]):
                decoded = decode_journal(bytes.fromhex(case["bytes_hex"]))
                expect = case["expect"]
                self.assertEqual(decoded["valid_entries"], expect["valid_entries"])
                self.assertEqual(
                    decoded["malformed_entries"], expect["malformed_entries"]
                )
                self.assertEqual(
                    decoded["truncated_bytes"], expect["truncated_bytes"]
                )
                self.assertEqual(decoded["seq_gaps"], expect["seq_gaps"])
                self.assertEqual(decoded["sealed"], expect["sealed"])
                self.assertEqual(decoded["hung_step_id"], expect["hung_step_id"])
                self.assertEqual(decoded["entries_len"], expect["entries_len"])


if __name__ == "__main__":
    unittest.main()
