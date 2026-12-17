#!/usr/bin/env python3
"""Unit tests for the generated-docs freshness gate.

Synthetic roots carry a tiny fake generator script (file and stdout
modes): matching output is fresh, differing output is stale,
volatile timestamp/git-sha lines are ignored, a failing generator
is uncheckable, and a missing committed doc is stale. The real
repo must currently be fresh on every checkable doc.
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

from audit_generated_docs_fresh import (  # noqa: E402
    GENERATED_DOCS,
    UNCHECKABLE_DOCS,
    check_generated_docs_fresh,
    normalize_lines,
)

TOOL = ROOT / "tools" / "audit_generated_docs_fresh.py"

FAKE_GENERATOR = """\
import sys
content = "# Generated\\n\\nStable content.\\n"
if "--out" in sys.argv:
    idx = sys.argv.index("--out") + 1
    with open(sys.argv[idx], "w", encoding="utf-8") as fh:
        fh.write(content)
else:
    print(content, end="")
"""

FAILING_GENERATOR = """\
import sys
print("boom", file=sys.stderr)
sys.exit(3)
"""

FILE_REGISTRY = [
    {"doc": "docs/GEN.md", "argv": ["tools/fake_gen.py", "--out", "{out}"], "mode": "file"}
]
STDOUT_REGISTRY = [
    {"doc": "docs/GEN.md", "argv": ["tools/fake_gen.py"], "mode": "stdout"}
]


def make_tree(root: Path, committed: str | None, generator: str = FAKE_GENERATOR) -> None:
    (root / "tools").mkdir(parents=True, exist_ok=True)
    (root / "tools" / "fake_gen.py").write_text(generator, encoding="utf-8")
    if committed is not None:
        doc = root / "docs" / "GEN.md"
        doc.parent.mkdir(parents=True, exist_ok=True)
        doc.write_text(committed, encoding="utf-8")


class SyntheticFreshnessTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)

    def test_fresh_doc_passes_file_mode(self):
        make_tree(self.root, "# Generated\n\nStable content.\n")
        report = check_generated_docs_fresh(
            self.root, registry=FILE_REGISTRY, uncheckable=[]
        )
        self.assertTrue(report["ok"], report)
        self.assertEqual(report["fresh"], ["docs/GEN.md"])
        self.assertEqual(report["stale"], [])

    def test_fresh_doc_passes_stdout_mode(self):
        make_tree(self.root, "# Generated\n\nStable content.\n")
        report = check_generated_docs_fresh(
            self.root, registry=STDOUT_REGISTRY, uncheckable=[]
        )
        self.assertTrue(report["ok"], report)

    def test_stale_doc_detected(self):
        make_tree(self.root, "# Generated\n\nOutdated content.\n")
        report = check_generated_docs_fresh(
            self.root, registry=FILE_REGISTRY, uncheckable=[]
        )
        self.assertFalse(report["ok"])
        self.assertEqual([s["doc"] for s in report["stale"]], ["docs/GEN.md"])

    def test_volatile_lines_ignored(self):
        committed = (
            "# Generated\n\nGenerated at: 2026-01-01T00:00:00+00:00 "
            "(git sha: abcdef1234567)\n\nStable content.\n"
        )
        make_tree(self.root, committed)
        report = check_generated_docs_fresh(
            self.root, registry=FILE_REGISTRY, uncheckable=[]
        )
        self.assertTrue(report["ok"], report)
        self.assertEqual(
            normalize_lines("a  \nTimestamp: 2020-01-01\nb\n"),
            ["a", "b"],
        )

    def test_missing_committed_doc_is_stale(self):
        make_tree(self.root, None)
        report = check_generated_docs_fresh(
            self.root, registry=FILE_REGISTRY, uncheckable=[]
        )
        self.assertFalse(report["ok"])
        self.assertEqual(report["stale"][0]["doc"], "docs/GEN.md")
        self.assertIn("missing", report["stale"][0]["reason"])

    def test_failing_generator_is_uncheckable_and_not_ok(self):
        make_tree(self.root, "# Generated\n", generator=FAILING_GENERATOR)
        report = check_generated_docs_fresh(
            self.root, registry=FILE_REGISTRY, uncheckable=[]
        )
        self.assertFalse(report["ok"])
        self.assertEqual(report["stale"], [])
        self.assertEqual(len(report["uncheckable"]), 1)
        self.assertIn("exited 3", report["uncheckable"][0]["reason"])

    def test_registry_covers_refresh_doc_list(self):
        refresh = (ROOT / "docs" / "GENERATED_DOCS_REFRESH.md").read_text(
            encoding="utf-8"
        )
        for entry in GENERATED_DOCS:
            self.assertIn(entry["doc"], refresh, entry["doc"])


class RealRepoTests(unittest.TestCase):
    def test_real_repo_all_checkable_docs_fresh(self):
        report = check_generated_docs_fresh(ROOT)
        self.assertTrue(report["ok"], report)
        self.assertEqual(report["stale"], [])
        self.assertGreaterEqual(report["checked_count"], 20)
        self.assertIn("docs/MODEL_WIRING_AUDIT.md", report["fresh"])
        self.assertIn("docs/KMD_WIRING_READINESS.md", report["fresh"])
        self.assertIn("docs/IRQL_AUDIT.md", report["fresh"])
        self.assertIn("docs/SYNTHETIC_EVENTS_AUDIT.md", report["fresh"])
        self.assertIn("docs/GATE_ISOLATION_AUDIT.md", report["fresh"])
        self.assertIn("docs/PCI_BUS_TOUCH_AUDIT.md", report["fresh"])
        self.assertIn("docs/DEBUG_BREAK_AUDIT.md", report["fresh"])
        self.assertIn("docs/DMA_ALLOCATION_AUDIT.md", report["fresh"])
        uncheckable_docs = {u["doc"] for u in report["uncheckable"]}
        self.assertIn("docs/PARITY_STATUS.md", uncheckable_docs)
        # GATE_LEDGER audits HANDOFF.md (edited continuously): volatile
        # snapshot like HANDOFF_STRUCTURE_AUDIT, not freshness-checked;
        # scorecard #37 still validates the tree vs baseline.
        self.assertIn("docs/GATE_LEDGER.md", uncheckable_docs)
        self.assertNotIn("docs/GATE_LEDGER.md", report["fresh"])

    def test_cli_json_real_repo(self):
        proc = subprocess.run(
            [sys.executable, str(TOOL), "--json"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
            timeout=300,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertTrue(report["ok"], report)
        self.assertEqual(
            set(report), {"ok", "stale", "fresh", "uncheckable", "checked_count"}
        )


if __name__ == "__main__":
    unittest.main()
