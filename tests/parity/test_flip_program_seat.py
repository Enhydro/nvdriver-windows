#!/usr/bin/env python3
"""Pins for the C4 ProgramFlip seat (docs/C4_PROGRAMFLIP_SEAT.md).

Source-needle dominance/isolation proofs for the deny-by-default
seat module: gate consult dominates, no write-capable call exists
in the module, the readiness setter has zero callers, readiness
clears exist on stop/TDR/restart paths, and opt-in stays unwired.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
KERNEL_SRC = ROOT / "kernel-wddm" / "src"


def _read(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")


class FlipProgramSeatTests(unittest.TestCase):
    def setUp(self) -> None:
        # Per-test setup (not setUpClass): the parallel parity
        # runner invokes cases without class fixtures.
        self.module = _read("kernel-wddm/src/flip_program.rs")
        self.vblank = _read("kernel-wddm/src/vblank_chain.rs")
        self.present_gate = _read("kernel-wddm/src/dxgk/kmdod/present_gate.rs")

    def test_consult_dominates_seat_body(self) -> None:
        # Tightened dominance (F-A13): line comments are stripped
        # first (comment-smuggled consults cannot satisfy the pin),
        # then every statement before the consult must be an
        # allowlisted pure binding: a `let` whose RHS contains no
        # call at all (no `(`). Any other executable statement --
        # expression call, assignment, return -- before the consult
        # fails, naming the offending statement. Known limits of
        # the textual class (recorded honestly): stripping is
        # line-comment naive (a `//` inside a string literal in the
        # pre-consult region would truncate it -- the seat body has
        # none there today); allowlisted lets may still read fields
        # (reads are side-effect free in this model); a mutating
        # call hidden inside an allowlisted-looking macro invocation
        # still contains `(` and is rejected. Behavioral proof
        # remains the Windows-gate kernel tests, not this pin.
        body = self.module
        entry = body.index("pub fn on_program_flip")
        raw_body = body[entry:]
        close = raw_body.index("\n}\n")
        fn_body = raw_body[:close]
        normalized = "\n".join(
            line.split("//", 1)[0] for line in fn_body.splitlines()
        )
        consult = normalized.index("consult_gate6(Gate6Stage::FlipChain)")
        not_wired = normalized.index("SEAT_NOT_WIRED")
        self.assertLess(consult, not_wired)
        open_end = normalized.index("-> u64 {") + len("-> u64 {")
        pre = normalized[open_end:consult]
        # Drop the consult statement's own `if gate.` prefix; what
        # remains must be allowlisted pure bindings only.
        pre = re.sub(r"if\s+gate\s*\.\s*$", "", pre.rstrip())
        for stmt in pre.split(";"):
            stmt = stmt.strip()
            if not stmt:
                continue
            self.assertTrue(
                re.match(r"let\s+", stmt) and "(" not in stmt.split("=", 1)[-1],
                f"non-allowlisted statement before consult_gate6: {stmt!r}",
            )

    def test_module_has_no_write_capable_calls(self) -> None:
        for needle in (
            "write32(",
            "write64(",
            "write_volatile(",
            "write_unaligned(",
            "ptr::write",
            "submit_interlocked_pair(",
            "publish_interlocked_pair(",
            "build_window_flip_stream(",
        ):
            self.assertNotIn(needle, self.module, needle)

    def test_readiness_setter_has_zero_true_callers(self) -> None:
        # Sole-writer discipline (Hardening Minor): zero literal
        # (true) call sites across kernel-wddm/src; the token
        # itself appears exactly twice (pub(crate) definition +
        # readiness delegation in the kernel setter body).
        self.assertIn("pub(crate) fn note_program_flip_ready", self.vblank)
        total = 0
        true_calls = 0
        for path in KERNEL_SRC.rglob("*.rs"):
            text = path.read_text(encoding="utf-8")
            total += text.count("note_program_flip_ready(")
            true_calls += text.count("note_program_flip_ready(true)")
        self.assertEqual(true_calls, 0)
        self.assertEqual(total, 2)

    def test_readiness_cleared_on_stop_tdr_restart(self) -> None:
        self.assertGreaterEqual(
            self.vblank.count("clear_readiness(state, ClearReason::"), 3
        )
        self.assertIn("fn clear_readiness", self.vblank)
        self.assertIn("state.readiness.clear(reason)", self.vblank)

    def test_opt_in_stays_unwired_default_deny(self) -> None:
        self.assertIn("opt_in_present: false", self.present_gate)

    def test_single_drain_call_site(self) -> None:
        self.assertEqual(self.module.count("pub fn on_program_flip"), 1)
        self.assertEqual(self.vblank.count("flip_program::on_program_flip("), 1)


if __name__ == "__main__":
    unittest.main()
