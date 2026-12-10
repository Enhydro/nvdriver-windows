#!/usr/bin/env python3
"""Unit tests for the Markdown docs/links integrity checker.

Synthetic temp trees cover valid relative, %20-encoded, :line and
#fragment targets, ignored external/anchor/code-fence/inline-code
links, and broken-target reporting. The real-repo test asserts the
JSON schema/counts and clean structured reporting only (pre-existing
broken links in unowned docs must not fail this suite).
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

from check_docs_links import check_docs_links, clean_link_target, extract_links  # noqa: E402

TOOL = ROOT / "tools" / "check_docs_links.py"


def write_file(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


README_TEXT = """\
# Root

[valid](docs/target.md)
[spaced](docs/sub%20file.md)
[linesuffix](kernel.rs:42)
[fragment](docs/target.md#section)
[external](https://example.invalid/page)
[external2](http://example.invalid/x)
[mail](mailto:someone@example.invalid)
[thread](t3-thread://v2/abc/def)
[fileurl](file:///C:/nowhere.md)
[anchor](#local-section)
Inline code fake: `[fake](missing-inline.md)`

```
[fenced](missing-fenced.md)
```
"""

DOCS_A_TEXT = """\
# A

[home](../README.md)
[bad](missing.md)
"""


def synthetic_tree(root: Path) -> None:
    write_file(root, "README.md", README_TEXT)
    write_file(root, "AGENTS.md", "# Agents\n\nNo links here.\n")
    write_file(root, "docs/a.md", DOCS_A_TEXT)
    write_file(root, "docs/target.md", "# Target\n")
    write_file(root, "docs/sub file.md", "# Spaced\n")
    write_file(root, "kernel.rs", "pub fn ok() {}\n")
    # Skipped volatile files: their broken links must never be counted.
    write_file(root, "docs/ORCHESTRATION_PLAN.md", "[x](missing-orch.md)\n")
    write_file(root, "docs/HANDOFF.md", "[x](missing-handoff.md)\n")


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        synthetic_tree(self.root)

    def test_only_real_broken_link_reported(self):
        report = check_docs_links(self.root)
        self.assertFalse(report["ok"])
        # README + AGENTS + docs/{a,target,sub file}.md; ORCHESTRATION_PLAN/HANDOFF skipped.
        self.assertEqual(report["files_scanned"], 5)
        self.assertEqual(report["broken_count"], 1)
        entry = report["broken_links"][0]
        self.assertEqual(entry["file"], "docs/a.md")
        self.assertEqual(entry["target"], "missing.md")
        self.assertEqual(entry["line"], 4)
        # Checked: 4 valid README links + ../README + the broken one.
        self.assertEqual(report["links_checked"], 6)

    def test_fixing_broken_link_passes(self):
        write_file(self.root, "docs/missing.md", "# Now exists\n")
        report = check_docs_links(self.root)
        self.assertTrue(report["ok"], report["broken_links"])
        self.assertEqual(report["broken_count"], 0)

    def test_cli_json_exit_codes(self):
        proc = subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.root), "--json"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertFalse(report["ok"])
        self.assertEqual(report["broken_count"], 1)

        write_file(self.root, "docs/missing.md", "# Now exists\n")
        proc = subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.root), "--json"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertTrue(json.loads(proc.stdout)["ok"])


class CleanTargetTests(unittest.TestCase):
    def test_ignored_targets(self):
        for raw in (
            "https://example.invalid/x",
            "http://example.invalid/x",
            "mailto:a@example.invalid",
            "t3-thread://v2/e31b91a4-c978-461f-9f3d-30026427ad9d/5c4eebff-77c6-4ab0-aec0-f06fe24d2dad",
            "file:///C:/nowhere.md",
            "#local-anchor",
            "<path-to-thing>",
            "//example.invalid/protocol-relative",
        ):
            with self.subTest(raw=raw):
                self.assertIsNone(clean_link_target(raw), raw)

    def test_cleaned_relative_targets(self):
        cases = {
            "docs/a.md": "docs/a.md",
            "docs/a.md#section": "docs/a.md",
            "docs/sub%20file.md": "docs/sub file.md",
            "kernel.rs:42": "kernel.rs",
            "kernel.rs:42:7": "kernel.rs",
            "docs/a.md:12#frag": "docs/a.md",
        }
        for raw, expected in cases.items():
            with self.subTest(raw=raw):
                self.assertEqual(clean_link_target(raw), expected)

    def test_extract_links_skips_fences_and_inline_code(self):
        text = (
            "[ok](a.md)\n"
            "```\n[bad](missing.md)\n```\n"
            "inline `[also-bad](missing2.md)` done\n"
            "~~~\n[tilde](missing3.md)\n~~~\n"
            "[ok2](b.md)\n"
        )
        links = extract_links(text)
        self.assertEqual([t for _ln, t in links], ["a.md", "b.md"])
        self.assertEqual([ln for ln, _t in links], [1, 9])


class RealRepoTests(unittest.TestCase):
    def test_real_repo_structured_reporting(self):
        report = check_docs_links(ROOT)
        self.assertGreater(report["files_scanned"], 0)
        self.assertGreater(report["links_checked"], 0)
        self.assertEqual(report["broken_count"], len(report["broken_links"]))
        for entry in report["broken_links"]:
            self.assertEqual(set(entry), {"file", "line", "target", "resolved"})
        # P4-19: the one pre-existing broken sibling link was fixed to
        # the canonical GitHub URL, so the real repo is now fully green.
        self.assertEqual(report["broken_count"], 0)
        self.assertTrue(report["ok"])

    def test_cli_json_real_repo_schema(self):
        proc = subprocess.run(
            [sys.executable, str(TOOL), "--json"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertEqual(
            set(report),
            {"ok", "files_scanned", "links_checked", "broken_count", "broken_links"},
        )
        self.assertTrue(report["ok"])
        self.assertEqual(report["broken_count"], 0)


if __name__ == "__main__":
    unittest.main()
