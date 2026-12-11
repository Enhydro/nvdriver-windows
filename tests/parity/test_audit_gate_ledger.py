#!/usr/bin/env python3
"""Unit tests for the gate parity/acceptance ledger auditor.

Synthetic fixtures cover the three mechanical checks
(``pass_without_vm_h_evidence``, ``h_claim_on_vm_run``,
``on_hardware_without_h``) with positive and negative controls
(cited section carrying ``[VM]``, definition lines, quoted
overstatements), baseline cover/shrink behaviour, and the CLI.
The real-repository class asserts the registration baseline (7
existing debts) is fully baselined with zero stale entries.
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

from audit_gate_ledger import (  # noqa: E402
    audit_gate_ledger,
    main,
    write_baseline,
)

HANDOFF_CLEAN = """\
## 0a100. GATE 1 RUN [VM]

- Gate 1 allocs status 0 `[VM]`.
- Offline model notes `[A]`.

## 0a101. OFFLINE NOTES

- Pure model work `[A]`.
"""

GATE_STATUS_PASS_OK = """\
# Gate Status

| 1 — classes | `VM-verified` #165 status 0 `[VM]` (§0a100) |
"""

GATE_STATUS_PASS_BAD = """\
# Gate Status

| 5 — modeset | PASS claimed offline (§0a101) |
"""

GATE_STATUS_MISSING = """\
# Gate Status

| 6 — desktop | verified (§0a999) |
"""

GATE_STATUS_HW_BAD = """\
# Gate Status

- Interlock pass `EvoSafe a=0` on hardware `[VM]` (§0a100).
"""

GATE_STATUS_H_ON_VM = """\
# Gate Status

- VFIO guest run measured on bare metal `[H]`.
"""

ACCEPTANCE_CLEAN = """\
# Gate Acceptance Audit

Evidence tags: `[VM]` = disposable VFIO VM run. `[H]` = bare-metal
physical silicon. Gate 1 has `[VM]` evidence (§0a100).
"""


def write(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def make_root(base: Path) -> Path:
    write(base, "HANDOFF.md", HANDOFF_CLEAN)
    write(base, "docs/GATE_STATUS.md", GATE_STATUS_PASS_OK)
    write(base, "docs/GATE_ACCEPTANCE_AUDIT.md", ACCEPTANCE_CLEAN)
    return base


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = make_root(Path(self.tmp.name))
        self.baseline = self.root / "tools" / "gate_ledger_baseline.json"

    def audit(self):
        return audit_gate_ledger(self.root, self.baseline)

    def test_clean_tree_no_violations(self) -> None:
        report = self.audit()
        self.assertEqual(report["violations"], [])
        self.assertTrue(report["ok"], report["totals"])
        self.assertEqual(report["handoff_sections"], 2)
        self.assertEqual(report["handoff_sections_with_vm_h"], 1)

    def test_pass_claim_citing_untagged_section_flagged(self) -> None:
        write(self.root, "docs/GATE_STATUS.md", GATE_STATUS_PASS_BAD)
        report = self.audit()
        self.assertFalse(report["ok"])
        kinds = [(v["kind"], v["detail"]) for v in report["violations"]]
        self.assertIn(("pass_without_vm_h_evidence", "0a101"), kinds)

    def test_pass_claim_citing_missing_section_flagged(self) -> None:
        write(self.root, "docs/GATE_STATUS.md", GATE_STATUS_MISSING)
        report = self.audit()
        kinds = [(v["kind"], v["detail"]) for v in report["violations"]]
        self.assertIn(("pass_without_vm_h_evidence", "0a999/missing_section"), kinds)

    def test_on_hardware_without_h_flagged_with_h_ok(self) -> None:
        write(self.root, "docs/GATE_STATUS.md", GATE_STATUS_HW_BAD)
        report = self.audit()
        kinds = [v["kind"] for v in report["violations"]]
        self.assertEqual(kinds, ["on_hardware_without_h"])

    def test_h_tag_on_vm_run_flagged(self) -> None:
        write(self.root, "docs/GATE_STATUS.md", GATE_STATUS_H_ON_VM)
        report = self.audit()
        kinds = [v["kind"] for v in report["violations"]]
        self.assertEqual(kinds, ["h_claim_on_vm_run"])

    def test_gate6_claim_without_packet_flagged(self) -> None:
        write(
            self.root,
            "docs/GATE_STATUS.md",
            "# Gate Status\n\n| 6b flip chain | PASS `[VM]` (§0a100) |\n",
        )
        report = self.audit()
        kinds = [(v["kind"], v["detail"]) for v in report["violations"]]
        self.assertIn(("gate6_claim_without_packet", "6b"), kinds)

    def test_gate6_claim_with_packet_pass_ok(self) -> None:
        write(
            self.root,
            "docs/GATE_STATUS.md",
            "# Gate Status\n\n"
            "| 6b flip chain | PASS packet:PASS `[VM]` (§0a100) |\n",
        )
        report = self.audit()
        self.assertEqual(report["violations"], [])
        self.assertTrue(report["ok"], report["totals"])

    def test_baseline_covers_then_shrinks(self) -> None:
        write(self.root, "docs/GATE_STATUS.md", GATE_STATUS_HW_BAD)
        first = self.audit()
        self.assertEqual(write_baseline(first, self.baseline), 1)
        covered = self.audit()
        self.assertTrue(covered["ok"], covered)

        write(self.root, "docs/GATE_STATUS.md", GATE_STATUS_PASS_OK)
        shrunk = self.audit()
        self.assertTrue(shrunk["ok"], shrunk)
        self.assertEqual(shrunk["totals"]["baseline_stale"], 1)
        self.assertEqual(shrunk["violations"], [])

    def test_cli_json_markdown_and_strict(self) -> None:
        write(self.root, "docs/GATE_STATUS.md", GATE_STATUS_PASS_BAD)
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(main(["--root", str(self.root), "--json"]), 0)
        parsed = json.loads(out.getvalue())
        self.assertEqual(parsed["totals"]["new_violations"], 1)

        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(main(["--root", str(self.root), "--strict"]), 1)

        md = self.root / "docs" / "GATE_LEDGER.md"
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(
                main(["--root", str(self.root), "--markdown", str(md)]), 0
            )
        text = md.read_text(encoding="utf-8")
        self.assertIn(
            "generated by tools/audit_gate_ledger.py", text.splitlines()[0]
        )
        self.assertIn("pass_without_vm_h_evidence", text)


class RealRepoTests(unittest.TestCase):
    def test_real_repo_baseline_fully_covers_known_debt(self) -> None:
        report = audit_gate_ledger(ROOT)
        self.assertTrue(report["baseline_present"])
        self.assertTrue(report["ok"], report["totals"])
        self.assertEqual(report["new_violations"], [])
        self.assertEqual(report["totals"]["new_violations"], 0)
        self.assertEqual(report["totals"]["baseline_stale"], 0)
        # Registration baseline: 7 existing debts (H2-3). Shrink-only:
        # fixing a doc lowers this count; it must never grow.
        self.assertLessEqual(report["totals"]["violations"], 7)
        self.assertGreater(report["handoff_sections"], 100)


if __name__ == "__main__":
    unittest.main()
