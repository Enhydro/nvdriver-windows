#!/usr/bin/env python3
"""Unit tests for the evidence-tag auditor (tools/audit_evidence_tags.py).

Synthetic Markdown fixtures cover: a tagged line passing, an untagged
'verified' line flagged, fenced-code/UNVERIFIED/heading/table-header/
URL lines ignored, heading-section first-paragraph tag inheritance
(and its limits), generated/ exclusion, text truncation, and the
--json/--top/--strict CLI semantics.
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

from audit_evidence_tags import (  # noqa: E402
    audit_evidence_tags,
    find_untagged,
    top_files,
)

TOOL = ROOT / "tools" / "audit_evidence_tags.py"


def md(*lines: str) -> str:
    return "\n".join(lines) + "\n"


def write_md(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def make_tree(root: Path, files) -> None:
    for rel, text in files.items():
        write_md(root, rel, text)


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)

    def audit(self, files):
        make_tree(self.root, files)
        return audit_evidence_tags(self.root)

    def test_tagged_lines_pass(self):
        report = self.audit(
            {
                "docs/tagged.md": md(
                    "# Release status verified",
                    "",
                    "The build is verified [V] offline.",
                    "The build is verified **[A]** by analysis.",
                    "The build is verified `[VM]` on a guest.",
                    "The build is confirmed [O] on stock.",
                )
            }
        )
        self.assertEqual(report["untagged"], [], report["untagged"])
        self.assertTrue(report["ok"])
        self.assertEqual(report["files"], 1)

    def test_untagged_lines_flagged(self):
        report = self.audit(
            {
                "docs/untagged.md": md(
                    "# Findings",
                    "",
                    "The scanout path is verified on the target.",
                    "The panel passes review.",
                )
            }
        )
        self.assertFalse(report["ok"])
        self.assertEqual(report["by_file"], {"docs/untagged.md": 2})
        entries = report["untagged"]
        self.assertEqual(
            [(e["line"], e["word"]) for e in entries],
            [(3, "verified"), (4, "passes")],
        )
        self.assertEqual(entries[0]["file"], "docs/untagged.md")
        self.assertIn("verified on the target", entries[0]["text"])

    def test_one_entry_per_line_first_word(self):
        report = self.audit(
            {
                "docs/multi.md": md(
                    "# Multi",
                    "",
                    "A verified and tested claim gets one entry.",
                )
            }
        )
        self.assertEqual(len(report["untagged"]), 1)
        self.assertEqual(report["untagged"][0]["word"], "verified")

    def test_code_unverified_heading_url_table_header_ignored(self):
        report = self.audit(
            {
                "docs/ignored.md": md(
                    "# Ignored forms verified",
                    "",
                    "```text",
                    "this verified code line is not prose",
                    "```",
                    "This claim is UNVERIFIED.",
                    "This claim is unverified too.",
                    "See https://example.com/verified-path for details.",
                    "| verified | state |",
                    "| --- | --- |",
                    "| pending | state |",
                )
            }
        )
        self.assertEqual(report["untagged"], [], report["untagged"])

    def test_heading_section_tag_inheritance(self):
        report = self.audit(
            {
                "docs/inherit.md": md(
                    "# Scanout status",
                    "",
                    "This section was checked by offline emulation [E].",
                    "",
                    "The display path is verified after the change.",
                    "The panel passes review.",
                )
            }
        )
        self.assertEqual(report["untagged"], [], report["untagged"])

    def test_nearest_heading_resets_inheritance(self):
        report = self.audit(
            {
                "docs/reset.md": md(
                    "# Tagged section",
                    "",
                    "First paragraph has a tag [V].",
                    "",
                    "The first claim is verified here.",
                    "",
                    "## Untagged subsection",
                    "",
                    "First paragraph here has no tag.",
                    "",
                    "The second claim is verified here.",
                )
            }
        )
        self.assertEqual(
            [(e["line"], e["word"]) for e in report["untagged"]],
            [(11, "verified")],
        )

    def test_later_paragraph_tag_does_not_inherit(self):
        report = self.audit(
            {
                "docs/later.md": md(
                    "# Section",
                    "",
                    "First paragraph has no tag.",
                    "",
                    "Middle paragraph carries a [V] tag.",
                    "",
                    "The final claim is verified here.",
                )
            }
        )
        self.assertEqual(
            [(e["line"], e["word"]) for e in report["untagged"]],
            [(7, "verified")],
        )

    def test_generated_directory_excluded(self):
        report = self.audit(
            {
                "docs/good.md": md("# Good", "", "Nothing claimed here."),
                "docs/generated/bad.md": md(
                    "# Bad", "", "This is verified and untagged."
                ),
            }
        )
        self.assertEqual(report["files"], 1)
        self.assertEqual(report["untagged"], [])

    def test_text_truncated_to_140_chars(self):
        long_line = "verified " + "x" * 200
        entries = find_untagged(md("# Long", "", long_line), "docs/long.md")
        self.assertEqual(len(entries), 1)
        self.assertLessEqual(len(entries[0]["text"]), 140)

    def test_files_lines_scanned_and_by_file(self):
        report = self.audit(
            {
                "docs/a.md": md(
                    "# A", "", "one is verified", "two passes"
                ),
                "docs/b.md": md(
                    "# B", "", "three is tested", "clean line"
                ),
            }
        )
        self.assertEqual(report["files"], 2)
        self.assertEqual(report["lines_scanned"], 8)
        self.assertEqual(
            report["by_file"], {"docs/a.md": 2, "docs/b.md": 1}
        )
        self.assertEqual(
            top_files(report, 1), [("docs/a.md", 2)]
        )


class CliTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        make_tree(
            self.root,
            {
                "docs/a.md": md(
                    "# A",
                    "",
                    "one is verified",
                    "two passes",
                    "three is confirmed",
                ),
                "docs/b.md": md("# B", "", "four is tested"),
                "docs/c.md": md("# C", "", "clean [H] line"),
            },
        )

    def run_cli(self, *args):
        return subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.root), *args],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )

    def test_cli_json_schema_and_exit_zero(self):
        proc = self.run_cli("--json")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertEqual(
            set(report),
            {"ok", "files", "lines_scanned", "untagged", "by_file"},
        )
        self.assertFalse(report["ok"])
        self.assertEqual(report["files"], 3)
        self.assertEqual(
            report["by_file"], {"docs/a.md": 3, "docs/b.md": 1}
        )
        for entry in report["untagged"]:
            self.assertEqual(set(entry), {"file", "line", "word", "text"})
            self.assertLessEqual(len(entry["text"]), 140)

    def test_cli_strict_exits_one_but_prints_json(self):
        proc = self.run_cli("--json", "--strict")
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        self.assertFalse(json.loads(proc.stdout)["ok"])

    def test_cli_top_n(self):
        proc = self.run_cli("--top", "2")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertEqual(
            proc.stdout.strip().splitlines(),
            ["docs/a.md: 3", "docs/b.md: 1"],
        )
        proc = self.run_cli("--top", "10")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertEqual(len(proc.stdout.strip().splitlines()), 2)

    def test_cli_clean_tree_strict_exits_zero(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            write_md(root, "docs/clean.md", md("# Clean", "", "all good [V]"))
            proc = subprocess.run(
                [
                    sys.executable,
                    str(TOOL),
                    "--root",
                    str(root),
                    "--strict",
                ],
                cwd=str(ROOT),
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)


class RealRepoTests(unittest.TestCase):
    def test_real_repo_report_shape(self):
        report = audit_evidence_tags(ROOT)
        self.assertEqual(
            set(report),
            {"ok", "files", "lines_scanned", "untagged", "by_file"},
        )
        self.assertGreaterEqual(report["files"], 1)
        self.assertEqual(report["ok"], not report["untagged"])
        self.assertEqual(
            sum(report["by_file"].values()), len(report["untagged"])
        )

    def test_cli_top_10_real_repo(self):
        proc = subprocess.run(
            [sys.executable, str(TOOL), "--top", "10"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        lines = [line for line in proc.stdout.splitlines() if line.strip()]
        self.assertLessEqual(len(lines), 10)
        counts = [int(line.rsplit(": ", 1)[1]) for line in lines]
        self.assertEqual(counts, sorted(counts, reverse=True))


if __name__ == "__main__":
    unittest.main()
