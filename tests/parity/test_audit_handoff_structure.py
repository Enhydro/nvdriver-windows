#!/usr/bin/env python3
"""Unit tests for the HANDOFF structure auditor.

Fixture texts cover a clean newest-first log, and a dirty log with a
duplicate/out-of-order/unnumbered entry, an unresolved commit ref, an
unknown evidence tag, a [VM] entry missing its commit SHA, weak
[A]-only verification claims (plus the not-proven / passes-them
guards), --json/--strict/--markdown CLI semantics, and a real-repo
smoke test. Commit resolution is faked in fixtures (no git needed).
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

from audit_handoff_structure import (  # noqa: E402
    audit_handoff_structure,
    render_markdown,
    render_scorecard,
)
from run_offline_parity_checks import (  # noqa: E402
    _handoff_structure_check_entry,
    summarize_checks,
)

TOOL = ROOT / "tools" / "audit_handoff_structure.py"


def ordering_promotion_blockers(report: dict) -> list[str]:
    """Report-only list of ordering violations blocking FAIL promotion.

    The scorecard runner stays WARN-only until this list is empty; this
    helper names every exact duplicate/out-of-order/unnumbered section
    without editing HANDOFF.md or changing runner behavior.
    """
    blockers: list[str] = []
    for item in report.get("duplicates", []):
        lines = ", ".join(f"HANDOFF.md:{line}" for line in item["lines"])
        blockers.append(f"duplicate 0a{item['number']} at {lines}")
    for item in report.get("out_of_order", []):
        blockers.append(
            f"HANDOFF.md:{item['line']}: 0a{item['number']} follows "
            f"0a{item['previous_number']} (HANDOFF.md:{item['previous_line']})"
        )
    for item in report.get("unnumbered", []):
        blockers.append(
            f"HANDOFF.md:{item['line']}: unnumbered entry {item['heading']}"
        )
    return blockers

CLEAN = "\n".join(
    [
        "# Log (latest status at the top)",
        "## 0a3. Third run (2026-12-03) `[VM]`",
        "- Result at `abc1234` on 2026-12-03 `[VM]`",
        "## 0a2. Second run (2026-12-02) `[A]`",
        "- Offline gate green `[V]`",
        "## 0a1. First run (2026-12-01) `[A]`",
        "- Baseline `[A]`",
        "",
    ]
)

DIRTY = "\n".join(
    [
        "# Log (latest status at the top)",
        "",
        "## 0a2. Second run (2026-12-02) `[A]`",
        "- The gate is verified `[A]` see [notes](notes.md)",
        "- Unknown tag `[Q]` here.",
        "## 0a2. Duplicate run (2026-12-01) `[VM]`",
        "- VM result with no commit named.",
        "## 0a. Unnumbered run (2026-12-01)",
        "- Something `[A]`",
        "## 0a5. Later number out of order (2026-12-03) `[H]`",
        "- Bare-metal result at `abc9999` on 2026-12-03 `[H]`",
        "- The result is not proven `[A]`",
        "- It passes them along `[A]`",
        "",
    ]
)

REPORT_KEYS = {
    "ok",
    "entries",
    "duplicates",
    "out_of_order",
    "unnumbered",
    "refs_total",
    "unresolved_refs",
    "unknown_tags",
    "vm_h_missing",
    "weak_claims",
}


def fake_resolver(sha: str) -> bool:
    return sha == "abc1234"


class SyntheticFixtureTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)

    def test_clean_log_passes(self):
        report = audit_handoff_structure(
            self.root, text=CLEAN, resolver=fake_resolver
        )
        self.assertEqual(set(report), REPORT_KEYS)
        self.assertTrue(report["ok"], report)
        self.assertEqual(report["entries"], 3)
        self.assertEqual(report["refs_total"], 1)
        for key in (
            "duplicates",
            "out_of_order",
            "unnumbered",
            "unresolved_refs",
            "unknown_tags",
            "vm_h_missing",
            "weak_claims",
        ):
            self.assertEqual(report[key], [], key)

    def test_dirty_log_findings(self):
        report = audit_handoff_structure(
            self.root, text=DIRTY, resolver=fake_resolver
        )
        self.assertFalse(report["ok"])
        self.assertEqual(report["entries"], 3)
        self.assertEqual(
            report["duplicates"], [{"number": 2, "lines": [3, 6]}]
        )
        self.assertEqual(
            report["out_of_order"],
            [
                {
                    "line": 10,
                    "number": 5,
                    "previous_line": 6,
                    "previous_number": 2,
                }
            ],
        )
        self.assertEqual([u["line"] for u in report["unnumbered"]], [8])
        self.assertEqual(report["refs_total"], 1)
        self.assertEqual(
            report["unresolved_refs"], [{"line": 11, "sha": "abc9999"}]
        )
        self.assertEqual(
            report["unknown_tags"], [{"line": 5, "tag": "Q"}]
        )
        self.assertEqual(
            report["vm_h_missing"],
            [{"entry": 2, "line": 6, "missing": ["sha"]}],
        )
        # Only the line-4 claim is weak: "not proven" (line 12) and
        # "passes them" (line 13) are guarded out.
        self.assertEqual(
            [(w["line"], w["word"], w["tags"]) for w in report["weak_claims"]],
            [(4, "verified", ["A"])],
        )

    def test_reads_handoff_from_root(self):
        (self.root / "HANDOFF.md").write_text(CLEAN, encoding="utf-8")
        report = audit_handoff_structure(self.root, resolver=fake_resolver)
        self.assertTrue(report["ok"], report)
        self.assertEqual(report["entries"], 3)

    def test_scorecard_and_markdown_rendering(self):
        report = audit_handoff_structure(
            self.root, text=DIRTY, resolver=fake_resolver
        )
        scorecard = render_scorecard(report)
        self.assertIn("HANDOFF.md structure audit: FAIL", scorecard)
        self.assertIn("[FAIL] ordering:", scorecard)
        self.assertIn("[WARN] weak_claims:", scorecard)
        markdown = render_markdown(report)
        self.assertTrue(
            markdown.startswith(
                "# HANDOFF Structure Audit\n\n"
                "Machine-generated by `tools/audit_handoff_structure.py`"
            )
        )
        self.assertIn("## Ordering", markdown)
        # Quoted HANDOFF lines must not leak live Markdown links.
        self.assertNotIn("](", markdown)


class CliTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        (self.root / "HANDOFF.md").write_text(DIRTY, encoding="utf-8")

    def run_cli(self, *args):
        return subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.root), *args],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )

    def test_cli_json_exit_zero_without_strict(self):
        proc = self.run_cli("--json")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertEqual(set(report), REPORT_KEYS)
        self.assertFalse(report["ok"])
        self.assertEqual(report["entries"], 3)

    def test_cli_strict_exits_one_on_findings(self):
        proc = self.run_cli("--strict")
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        self.assertIn("[FAIL] ordering:", proc.stdout)

    def test_cli_markdown(self):
        proc = self.run_cli("--markdown")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("# HANDOFF Structure Audit", proc.stdout)
        self.assertNotIn("](", proc.stdout)

    def test_cli_clean_tree_strict_exits_zero(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "HANDOFF.md").write_text(
                "## 0a1. Only run (2026-12-01) `[A]`\n- Baseline `[A]`\n",
                encoding="utf-8",
            )
            proc = subprocess.run(
                [sys.executable, str(TOOL), "--root", str(root), "--strict"],
                cwd=str(ROOT),
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            self.assertIn("PASS", proc.stdout)


class PromotionPrepTests(unittest.TestCase):
    """Report-only promotion prep: exact ordering blockers + WARN-only runner."""

    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)

    def test_clean_report_has_no_promotion_blockers(self):
        report = audit_handoff_structure(
            self.root, text=CLEAN, resolver=fake_resolver
        )
        self.assertEqual(ordering_promotion_blockers(report), [])

    def test_dirty_report_lists_exact_out_of_order_section(self):
        report = audit_handoff_structure(
            self.root, text=DIRTY, resolver=fake_resolver
        )
        blockers = ordering_promotion_blockers(report)
        self.assertIn(
            "HANDOFF.md:10: 0a5 follows 0a2 (HANDOFF.md:6)", blockers
        )
        self.assertIn("duplicate 0a2 at HANDOFF.md:3, HANDOFF.md:6", blockers)
        self.assertTrue(
            any("HANDOFF.md:8: unnumbered entry" in b for b in blockers),
            blockers,
        )
        markdown = render_markdown(report)
        self.assertIn(
            "- HANDOFF.md:10: `0a5` follows `0a2` (HANDOFF.md:6)", markdown
        )

    def test_runner_entry_stays_warn_only_with_ordering_findings(self):
        report = audit_handoff_structure(
            self.root, text=DIRTY, resolver=fake_resolver
        )
        entry = _handoff_structure_check_entry(report, exit_code=1)
        self.assertTrue(entry["warn_only"])
        self.assertFalse(entry["ok"])
        self.assertGreater(entry["violation_count"], 0)
        self.assertEqual(entry["out_of_order_count"], 1)
        aggregate = summarize_checks([entry])
        self.assertTrue(aggregate["ok"], aggregate)
        self.assertEqual(
            ordering_promotion_blockers(report)[0],
            "duplicate 0a2 at HANDOFF.md:3, HANDOFF.md:6",
        )

    def test_real_handoff_blockers_are_reported_without_editing(self):
        handoff = ROOT / "HANDOFF.md"
        before = handoff.read_bytes()
        report = audit_handoff_structure(ROOT)
        blockers = ordering_promotion_blockers(report)
        for item in report["out_of_order"]:
            expected = (
                f"HANDOFF.md:{item['line']}: 0a{item['number']} follows "
                f"0a{item['previous_number']} (HANDOFF.md:{item['previous_line']})"
            )
            self.assertIn(expected, blockers)
        entry = _handoff_structure_check_entry(report, exit_code=0 if report["ok"] else 1)
        self.assertTrue(entry["warn_only"])
        # Until the blocker list is empty the runner must stay WARN-only.
        if blockers:
            self.assertFalse(report["ok"])
            self.assertFalse(entry["ok"])
            self.assertTrue(summarize_checks([entry])["ok"])
        self.assertEqual(handoff.read_bytes(), before)


class RealRepoTests(unittest.TestCase):
    def test_real_handoff_report_shape(self):
        report = audit_handoff_structure(ROOT)
        self.assertEqual(set(report), REPORT_KEYS)
        self.assertGreaterEqual(report["entries"], 100)
        self.assertGreater(report["refs_total"], 0)
        structural_ok = not (
            report["duplicates"]
            or report["out_of_order"]
            or report["unnumbered"]
            or report["unresolved_refs"]
            or report["unknown_tags"]
            or report["vm_h_missing"]
        )
        self.assertEqual(report["ok"], structural_ok)

    def test_real_markdown_is_deterministic_and_link_safe(self):
        report = audit_handoff_structure(ROOT)
        first = render_markdown(report)
        second = render_markdown(audit_handoff_structure(ROOT))
        self.assertEqual(first, second)
        self.assertTrue(
            first.startswith(
                "# HANDOFF Structure Audit\n\n"
                "Machine-generated by `tools/audit_handoff_structure.py`"
            )
        )
        self.assertNotIn("](", first)


if __name__ == "__main__":
    unittest.main()
