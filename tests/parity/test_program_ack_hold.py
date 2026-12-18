#!/usr/bin/env python3
"""Normalized branch-shape pins for the program-and-ack submit seat
(roadmap s11.7 Item 1(d) Hold groundwork + F-A8 cancel handling).

Token-level textual scans (same technique as the merged seat
dominance pin): string literals stripped first, then line comments.
These pins assert call-site branch shape and ordering, NOT dataflow
-- the known text-pin limit (same class as the seat pin): an alias
or helper extraction that moves a call across arms without moving
its needle text can evade ordering checks, which is why swap
mutants are run against every needle here.

Branch contract pinned today (deny-only composite):
- SEAT_OK arm: sample_notifier_snapshot BEFORE the single
  note_program_accepted call (Published path: bounded 4-word
  sample, decode-gated validity).
- Ack failure inside the SEAT_OK arm falls through to refusal
  consumption; the non-OK (NotPublished) path consumes refusal
  directly. Refusal is ONLY via consume_refusal_batch -- there is
  no direct note_program_refused call in program_and_ack_head.
- Hold outcomes (SEAT_HOLD from PutUncertain / HoldForQuiescence /
  InProgress) now take the Hold branch BEFORE refusal consumption:
  retain PendingAck (no ack, no refusal), increment the separate
  program_held counter, and return the distinct PROGRAM_HELD code.
- Refusal / not-wired / deny outcomes still consume the refusal
  batch; `note_program_refused_into` remains only in the outlined
  consumer (no direct refusal call in program_and_ack_head).
- F-A8: the dxgk submit seat CONSUMES the cancel_flip result
  (never `let _ =`); a nonzero code refreshes the proof snapshot
  via publish() before the unchanged ret assignment.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

import sys
sys.path.insert(0, str(ROOT / "tools"))
from refactor2_logical_sources import read_logical_or_raw  # noqa: E402


def _read(rel: str) -> str:
    return read_logical_or_raw(ROOT, rel, encoding="utf-8")


def _normalized(text: str) -> str:
    no_strings = re.sub(r'"(?:\\.|[^"\\])*"', '""', text)
    return "\n".join(line.split("//", 1)[0] for line in no_strings.splitlines())


class ProgramAckHoldTests(unittest.TestCase):
    def setUp(self) -> None:
        # Per-test setup (not setUpClass): the parallel parity
        # runner invokes cases without class fixtures.
        self.vblank = _read("kernel-wddm/src/vblank_chain.rs")
        self.dxgk = _read("kernel-wddm/src/dxgk.rs")

    def _ack_head_body(self) -> str:
        normalized = _normalized(self.vblank)
        start = normalized.index("pub fn program_and_ack_head(")
        end = normalized.index("\nfn consume_refusal_batch(", start)
        return normalized[start:end]

    def test_ack_head_branch_shape(self) -> None:
        body = self._ack_head_body()
        # Exact arm condition (a `!= SEAT_OK` swap mutant REDs here
        # even though needle order alone would still pass).
        self.assertRegex(body, r"verdict\s*==\s*crate::flip_program::SEAT_OK\s*\{")
        seat_at = body.index("call_program_seat(")
        arm_at = body.index("crate::flip_program::SEAT_OK")
        sample_at = body.index("sample_notifier_snapshot(state)")
        accepted_at = body.index("note_program_accepted(")
        self.assertLess(seat_at, arm_at)
        self.assertLess(arm_at, sample_at)
        self.assertLess(sample_at, accepted_at)
        # Single ack site; refusal only via the outlined consumer
        # (ack-failure arm first, then the NotPublished fallthrough).
        self.assertEqual(body.count("note_program_accepted("), 1)
        self.assertEqual(body.count("note_program_refused_into("), 0)
        first_consume = body.index("consume_refusal_batch(state, out, cur.0)")
        self.assertEqual(body.count("consume_refusal_batch(state, out, cur.0)"), 2)
        self.assertLess(accepted_at, first_consume)
        self.assertEqual(body.count("sample_notifier_snapshot(state)"), 1)

    def test_hold_branch_retains_pending_before_refusal(self) -> None:
        body = self._ack_head_body()
        hold_at = body.index("crate::flip_program::is_hold_verdict(verdict)")
        count_at = body.index("state.program_held.fetch_add(1, Ordering::Relaxed)")
        return_at = body.index("return PROGRAM_HELD")
        refusal_after_hold = body.rindex("consume_refusal_batch(state, out, cur.0)")
        self.assertLess(hold_at, count_at)
        self.assertLess(count_at, return_at)
        self.assertLess(return_at, refusal_after_hold)
        hold_arm = body[hold_at:return_at]
        self.assertNotIn("note_program_accepted(", hold_arm)
        self.assertNotIn("consume_refusal_batch(", hold_arm)
        self.assertNotIn("flip_refused.fetch_add", hold_arm)
        self.assertIn("program_held", body)

    def test_sample_bounded_decode_shape(self) -> None:
        normalized = _normalized(self.vblank)
        start = normalized.index("pub fn sample_notifier_snapshot(")
        end = normalized.index("\npub fn note_panel_replay(", start)
        body = normalized[start:end]
        # Bounded: exactly the fixed 4-word record page is read.
        self.assertIn("base.add(3)", body)
        self.assertNotIn("base.add(4)", body)
        # Validity is decode-gated (Finished-class record), never a
        # bare word copy.
        self.assertIn("decode_notifier(NotifierClass::C67dCore, &words).is_ok()", body)

    def test_dxgk_cancel_result_consumed(self) -> None:
        self.assertNotIn("let _ = crate::vblank_chain::cancel_flip(", self.dxgk)
        at = self.dxgk.index("let cancel_code = crate::vblank_chain::cancel_flip(")
        window = self.dxgk[at : at + 1200]
        self.assertIn("if cancel_code != 0", window)
        publish_at = window.index("crate::vblank_chain::publish(&mut ctx.vblank_chain)")
        ret_at = window.index("ret = NtStatus::INSUFFICIENT_RESOURCES;")
        self.assertLess(publish_at, ret_at)


if __name__ == "__main__":
    unittest.main()
