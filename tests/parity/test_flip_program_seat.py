#!/usr/bin/env python3
"""Pins for the C4 ProgramFlip seat (docs/C4_PROGRAMFLIP_SEAT.md, FLIP-5).

Source-needle dominance/isolation proofs for the deny-by-default seat:
gate consult dominates; Allow branch validates guards, resolves the
registration format, encodes only below the deny return, and delegates
publication to `g5b_publish::publish_interlocked_pair`; readiness is set
by exactly one true call after push success; opt-in stays unwired; the
concrete publication capability has no live channel implementation today.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
KERNEL_SRC = ROOT / "kernel-wddm" / "src"

import sys
sys.path.insert(0, str(ROOT / "tools"))
from refactor2_logical_sources import read_logical_or_raw  # noqa: E402


def _read(rel: str) -> str:
    return read_logical_or_raw(ROOT, rel, encoding="utf-8")


def _normalized(text: str) -> str:
    no_strings = re.sub(r'"(?:\\.|[^"\\])*"', '""', text)
    no_comments = re.sub(r"//[^\n]*", "", no_strings)
    no_comments = re.sub(r"/\*.*?\*/", "", no_comments, flags=re.S)
    return re.sub(r"\s+", " ", no_comments).strip()


def _fn_body(normalized: str, name: str) -> str:
    match = re.search(rf"\bfn\s+{re.escape(name)}\b", normalized)
    if match is None:
        raise AssertionError(f"fn {name} missing")
    start = match.start()
    open_at = normalized.index("{", start)
    depth = 0
    index = open_at
    while index < len(normalized):
        if normalized[index] == "{":
            depth += 1
        elif normalized[index] == "}":
            depth -= 1
            if depth == 0:
                return normalized[open_at + 1:index]
        index += 1
    raise AssertionError(f"unclosed fn {name}")


class FlipProgramSeatTests(unittest.TestCase):
    def setUp(self) -> None:
        self.module = _read("kernel-wddm/src/flip_program.rs")
        self.norm = _normalized(self.module)
        self.publish = _read("kernel-wddm/src/g5b_publish.rs")
        self.vblank = _read("kernel-wddm/src/vblank_chain.rs")
        self.present_gate = _read("kernel-wddm/src/dxgk/kmdod/present_gate.rs")

    def test_consult_dominates_seat_body(self) -> None:
        body = _fn_body(self.norm, "on_program_flip")
        consult = body.index("consult_gate6(Gate6Stage::FlipChain)")
        deny = body.index("SEAT_DENIED_BY_GATE")
        self.assertRegex(
            body,
            r"if gate\.consult_gate6\(Gate6Stage::FlipChain\)"
            r"\s*!=\s*GateDecision::Allow\s*\{",
        )
        allow_call = body.index("program_allow_path(")
        self.assertLess(consult, deny)
        self.assertLess(deny, allow_call)
        # No write-capable / encode call sits in the seat entry itself.
        for needle in (
            "program_flip_request(",
            "build_window_flip_stream(",
            "publish_interlocked_pair(",
            "note_program_flip_ready(",
            "write32(",
            "write64(",
            "write_volatile(",
            "write_unaligned(",
            "ptr::write",
            "submit_interlocked_pair(",
        ):
            self.assertNotIn(needle, body, needle)

    def test_allow_path_encode_and_push_order(self) -> None:
        allow = _fn_body(self.norm, "program_allow_path")
        encode_at = allow.index("encode_program_flip(")
        publish_at = allow.index("publish_interlocked_pair(")
        ready_at = allow.index("note_program_flip_ready(state, true)")
        map_at = allow.index("map_publish_verdict(verdict)")
        self.assertLess(encode_at, publish_at)
        self.assertLess(publish_at, ready_at)
        self.assertLess(ready_at, map_at)
        self.assertIn("ack_count_epoch(state)", allow)
        self.assertIn(
            "ifverdict==G5bPublishVerdict::PublishedFinished{"
            "crate::vblank_chain::note_program_flip_ready(state,true);}",
            allow.replace(" ", ""),
        )
        # Guard/encode ordering inside the helper: F-A8 + F-A4 + F-A12
        # checks all precede program_flip_request; build -> extract -> match.
        enc = _fn_body(self.norm, "encode_program_flip")
        for needle in (
            "flip_head_programmable(",
            "readiness_may_program_head(",
            "flip_buffer_resident(",
            "binding_identity_matches(",
        ):
            self.assertIn(needle, enc, needle)
            self.assertLess(enc.index(needle), enc.index("program_flip_request("))
        self.assertNotIn("readiness_ready_to_program(", enc)
        self.assertNotIn("program_flip_ready(", enc)
        self.assertLess(enc.index("program_flip_request("), enc.index("build_window_flip_stream("))
        self.assertLess(
            enc.index("build_window_flip_stream("), enc.index("flip_stream_set_params_format(")
        )
        self.assertLess(
            enc.index("flip_stream_set_params_format("), enc.index("flip_format_matches(")
        )
        self.assertIn("PresentBeginMode::NonTearing", enc)
        self.assertNotIn("unwrap", enc)

    def test_verdict_mapping_is_exact(self) -> None:
        mapping = _fn_body(self.norm, "map_publish_verdict")
        for needle in (
            "G5bPublishVerdict::Denied=>SEAT_DENIED_BY_GATE",
            "G5bPublishVerdict::Refused=>SEAT_PROGRAM_REFUSED",
            "G5bPublishVerdict::Held=>SEAT_HOLD",
            "G5bPublishVerdict::PublishedFinished=>SEAT_OK",
        ):
            self.assertIn(needle.replace(" ", ""), mapping.replace(" ", ""), needle)
        self.assertIn("pub const SEAT_HOLD: u64 = 4;", self.module)
        self.assertIn("pub const SEAT_PROGRAM_REFUSED: u64 = 3;", self.module)
        self.assertIn("pub const fn is_hold_verdict", self.module)

    def test_module_has_no_raw_write_capable_calls(self) -> None:
        for needle in (
            "write32(",
            "write64(",
            "write_volatile(",
            "write_unaligned(",
            "ptr::write",
            "submit_interlocked_pair(",
            "read_volatile(",
            "MmMapIoSpace",
        ):
            self.assertNotIn(needle, self.norm, needle)
        # Publication is delegated to the audited executor seam.
        self.assertIn("publish_interlocked_pair(", self.norm)
        self.assertIn("program_flip_request(", self.norm)
        self.assertIn("build_window_flip_stream(", self.norm)

    def test_readiness_setter_has_exactly_one_true_caller_after_push(self) -> None:
        self.assertIn("pub(crate) fn note_program_flip_ready", self.vblank)
        actual_site = "note_program_flip_ready(state,true)"
        self.assertEqual(self.norm.replace(" ", "").count(actual_site), 1)
        publish_at = _fn_body(self.norm, "program_allow_path").index("publish_interlocked_pair(")
        ready_at = _fn_body(self.norm, "program_allow_path").index(
            "note_program_flip_ready(state, true)"
        )
        self.assertLess(publish_at, ready_at, "ready only after push success (F-A9)")
        for path in sorted(KERNEL_SRC.rglob("*.rs")):
            if path.name in ("flip_program.rs", "vblank_chain.rs"):
                continue
            normalized = _normalized(path.read_text(encoding="utf-8")).replace(" ", "")
            self.assertNotIn(actual_site, normalized, path)

    def test_readiness_cleared_on_stop_tdr_restart(self) -> None:
        self.assertGreaterEqual(
            self.vblank.count("clear_readiness(state, ClearReason::"), 3
        )
        self.assertIn("fn clear_readiness", self.vblank)
        self.assertIn("state.readiness.clear(reason)", self.vblank)
        vblank = _normalized(self.vblank)
        self.assertIn(
            "state.ack_count_epoch.note_rearmed();",
            _fn_body(vblank, "clear_readiness"),
        )
        self.assertIn(
            "state.ack_count_epoch.note_rearmed();", _fn_body(vblank, "arm_head")
        )
        self.assertIn(
            "state.ack_count_epoch.note_rearmed();",
            _fn_body(vblank, "note_notifier_binding"),
        )
        self.assertNotIn("ack_count_epoch", _fn_body(vblank, "program_and_ack_head"))
        self.assertEqual(self.vblank.count("state.ack_count_epoch.note_rearmed();"), 3)

    def test_opt_in_stays_unwired_default_deny(self) -> None:
        # FLIP-6: the hardwired opt_in_present literal was replaced by the
        # KMD OptInState (core-owned, power-on/absent-load deny defaults;
        # full power-on-deny pins live in test_optin_persistence_pins.py).
        self.assertNotIn("opt_in_present: false", self.present_gate)
        self.assertNotIn("opt_in_present: true", self.present_gate)
        self.assertNotIn("lock_clear: true", self.present_gate)
        self.assertIn("self.optin.kick_opt_in_present()", self.present_gate)
        self.assertIn("self.optin.consult_gate6(requested)", self.present_gate)

    def test_single_drain_call_site(self) -> None:
        self.assertEqual(self.module.count("pub fn on_program_flip"), 1)
        self.assertEqual(self.vblank.count("flip_program::on_program_flip("), 1)

    def test_no_live_publish_io_implementation(self) -> None:
        # Concrete channel/ring state is absent: only the trait exists and
        # no kernel file implements it, so Allow publication stays unwired.
        for path in sorted(KERNEL_SRC.rglob("*.rs")):
            normalized = _normalized(path.read_text(encoding="utf-8"))
            self.assertNotIn("impl G5bPublishIo for", normalized, path)
            self.assertNotIn("impl<'a> G5bPublishIo for", normalized, path)
        self.assertIn("pub trait G5bPublishIo", _normalized(self.publish))


if __name__ == "__main__":
    unittest.main()
