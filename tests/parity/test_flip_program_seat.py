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
        # Tightened dominance (F-A13 + Helper-5 evasions E1-E4):
        # string literals are stripped first (so a "//" inside a
        # string cannot truncate the rest of its line), then line
        # comments (comment-smuggled consults cannot satisfy the
        # pin). Every statement before the consult must then be an
        # allowlisted pure binding: a `let` with exactly one `=`
        # (the binding) and no `(`, `{`, `}`, `!`, or `return`
        # anywhere in it -- rejected forms include calls, blocks,
        # if-expressions, bracket/brace macros, second assignments
        # or comparisons (`==`/`>=` included, by design strict:
        # pre-consult pure lets needing them must update this pin
        # deliberately), and returns nested in let blocks. Known
        # limits (best-effort textual pin, NOT a dominance proof):
        # string stripping is a naive regex (raw strings r#"..."#
        # are not handled -- none exist pre-consult today); a
        # dormant function-pointer copy/deref binding passes (no
        # call executes without `(`); allowlisted lets may read
        # fields (side-effect free in this model). Behavioral
        # proof remains the Windows-gate kernel tests, not this pin.
        body = self.module
        entry = body.index("pub fn on_program_flip")
        raw_body = body[entry:]
        close = raw_body.index("\n}\n")
        fn_body = raw_body[:close]
        no_strings = re.sub(r'"(?:\\.|[^"\\])*"', '""', fn_body)
        normalized = "\n".join(
            line.split("//", 1)[0] for line in no_strings.splitlines()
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
                re.match(r"let\s+", stmt)
                and stmt.count("=") == 1
                and "(" not in stmt
                and "{" not in stmt
                and "}" not in stmt
                and "!" not in stmt
                and "||" not in stmt
                and "&&" not in stmt
                and not re.search(r"\breturn\b", stmt)
                # Shadow-let rejection (A re-port mutant class): a
                # pre-consult binding may not reuse a parameter name
                # (gate/state/token/...); shadowing the consulted
                # gate or token would defeat the dominance shape.
                and not re.search(
                    r"let\s+(?:mut\s+)?(gate|_state|state|token|_buffer|buffer|address|_segment|segment|pitch_bytes|format|binding)\s*=",
                    stmt,
                ),
                f"non-allowlisted statement before consult_gate6: {stmt!r}",
            )
        # Deny-condition shape (A re-port `|| true` mutant class):
        # the consult must appear in the exact deny comparison
        # `!= GateDecision::Allow {` -- a tampered condition such as
        # `!= GateDecision::Allow || true {` REDs here even though
        # the bare consult needle still matches.
        self.assertRegex(
            normalized,
            r"consult_gate6\(Gate6Stage::FlipChain\)\s*!=\s*GateDecision::Allow\s*\{",
        )
        # GLM encode-order needles on the truncated normalized body
        # (Helper-5 resolution): encode calls sit after the consult
        # AND after the deny return; fn tail verdict stays
        # SEAT_NOT_WIRED with no SEAT_OK return anywhere (Own2/Own3).
        # Known textual limit: this pins call-site order, not
        # dataflow -- the enabling commit must keep encode strictly
        # inside the Some(binding) arm (pin comments + C4 KNOWN
        # LIMITS; aliasing beyond needle reach is accepted).
        deny_return = normalized.index("return SEAT_DENIED_BY_GATE")
        for needle in ("program_flip_request(", "build_window_flip_stream("):
            self.assertLess(consult, normalized.index(needle), needle)
            self.assertLess(deny_return, normalized.index(needle), needle)
        # Enabling guards (roadmap s11.7 Item 1(d)/(e)): F-A8 head +
        # full-readiness + F-A4 residency + F-A12 identity checks sit
        # after the deny return and BEFORE the encode request; the
        # (e) emitted-format validation sits after the build.
        for needle in (
            "flip_head_programmable(",
            "readiness_ready_to_program(",
            "flip_buffer_resident(",
            "binding_identity_matches(",
        ):
            self.assertIn(needle, normalized, needle)
            self.assertLess(deny_return, normalized.index(needle), needle)
            self.assertLess(
                normalized.index(needle),
                normalized.index("program_flip_request("),
                needle,
            )
        build_at = normalized.index("build_window_flip_stream(")
        extract_at = normalized.index("flip_stream_set_params_format(")
        matches_at = normalized.index("flip_format_matches(")
        self.assertLess(build_at, extract_at)
        self.assertLess(extract_at, matches_at)
        self.assertNotIn("return SEAT_OK", normalized)
        self.assertTrue(normalized.rstrip().endswith("SEAT_NOT_WIRED"))

    def test_module_has_no_write_capable_calls(self) -> None:
        for needle in (
            "write32(",
            "write64(",
            "write_volatile(",
            "write_unaligned(",
            "ptr::write",
            "submit_interlocked_pair(",
            "publish_interlocked_pair(",
        ):
            self.assertNotIn(needle, self.module, needle)
        # Enabling prep (merged logics): pure encode is wired below
        # the consult, verdict stays NOT_WIRED (no push/ack yet).
        self.assertIn("program_flip_request(", self.module)
        self.assertIn("build_window_flip_stream(", self.module)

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


if __name__ == "__main__":
    unittest.main()
