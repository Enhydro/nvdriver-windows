#!/usr/bin/env python3
"""Unit tests for the klog tag dictionary auditor.

Synthetic Rust fixtures cover single-line and multi-line calls,
record_str, const-TAG resolution, unresolved parameter tags, and
the --check semantics (charset hard-fails; >8-byte tags are
warnings unless --strict-length, because klog.rs imposes no
8-byte limit — verified in the tool docstring).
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

from audit_klog_tags import (  # noqa: E402
    audit_klog_tags,
    audit_planned_tags,
    extract_call_sites,
)

TOOL = ROOT / "tools" / "audit_klog_tags.py"


def write_rs(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def make_tree(root: Path, dxgk_extra: str = "") -> None:
    write_rs(
        root,
        "kernel-wddm/src/dxgk.rs",
        "// Present path entry.\n"
        'klog::record(b"SetVis", 1, 2, 3, 4);\n'
        "klog::record(\n"
        '    b"PresAs",\n'
        "    1, 2, 3, 4);\n"
        'klog::record_u64x2(b"StartBAR0", 1, 2);\n'
        'klog::record_str(b"WarpEsc", b"shape=1");\n'
        + dxgk_extra,
    )
    write_rs(
        root,
        "kernel-wddm/src/ga10x.rs",
        'const TAG: &[u8] = b"FrtsPrb";\n'
        "pub fn probe() { klog::record(TAG, 1, 2, 3, 4); }\n"
        "pub fn helper(tag: &[u8]) { klog::record(tag, 1, 2, 3, 4); }\n",
    )


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        make_tree(self.root)

    def test_multiline_and_all_kinds_extracted(self):
        report = audit_klog_tags(self.root)
        self.assertEqual(report["tag_count"], 5)
        self.assertEqual(report["site_count"], 5)
        self.assertEqual(report["unresolved_call_count"], 1)
        tags = report["tags"]
        self.assertEqual(tags["SetVis"]["kinds"], {"record": 1})
        self.assertEqual(tags["PresAs"]["kinds"], {"record": 1})
        self.assertEqual(tags["StartBAR0"]["kinds"], {"record_u64x2": 1})
        self.assertEqual(tags["WarpEsc"]["kinds"], {"record_str": 1})
        self.assertEqual(tags["FrtsPrb"]["kinds"], {"record": 1})
        # Doc comment immediately above the SetVis site is captured.
        site = tags["SetVis"]["sites"][0]
        self.assertEqual(site["line"], 2)
        self.assertEqual(site["doc_comment"], "// Present path entry.")
        # Multi-line PresAs: call line is the klog:: line, tag on next.
        pres = tags["PresAs"]["sites"][0]
        self.assertEqual(pres["tag_line"], pres["line"] + 1)
        self.assertIsNone(pres["doc_comment"])

    def test_duplicate_sites_grouped(self):
        with open(self.root / "kernel-wddm/src/dxgk.rs", "a", encoding="utf-8") as fh:
            fh.write('klog::record(b"SetVis", 5, 6, 7, 8);\n')
        report = audit_klog_tags(self.root)
        self.assertEqual(report["tags"]["SetVis"]["kinds"], {"record": 2})
        self.assertEqual(len(report["tags"]["SetVis"]["sites"]), 2)

    def test_overlong_tag_warns_but_default_check_passes(self):
        # StartBAR0 is 9 bytes: verified klog.rs has no 8-byte limit,
        # so default --check passes with the tag in long_tags, while
        # --strict-length promotes it to a violation.
        report = audit_klog_tags(self.root)
        self.assertTrue(report["ok"], report["violations"])
        self.assertIn(
            "StartBAR0", [e["tag"] for e in report["long_tags"]]
        )
        strict = audit_klog_tags(self.root, strict_length=True)
        self.assertFalse(strict["ok"])
        self.assertTrue(
            any("StartBAR0" in v and "> 8" in v for v in strict["violations"]),
            strict["violations"],
        )

    def test_non_alphanumeric_tag_fails_check(self):
        with open(self.root / "kernel-wddm/src/dxgk.rs", "a", encoding="utf-8") as fh:
            fh.write('klog::record(b"Bad-Tag", 1, 2, 3, 4);\n')
        report = audit_klog_tags(self.root)
        self.assertFalse(report["ok"])
        self.assertTrue(
            any("Bad-Tag" in v for v in report["violations"]),
            report["violations"],
        )

    def test_truncation_collision_reported(self):
        with open(self.root / "kernel-wddm/src/dxgk.rs", "a", encoding="utf-8") as fh:
            fh.write('klog::record(b"StartBAR1", 1, 2, 3, 4);\n')
        report = audit_klog_tags(self.root)
        collisions = report["truncation_collisions_8"]
        self.assertTrue(
            any(
                c["prefix"] == "StartBAR" and set(c["tags"]) == {"StartBAR0", "StartBAR1"}
                for c in collisions
            ),
            collisions,
        )

    def test_extract_call_sites_direct_api(self):
        text = (
            'klog::record(b"OneTag", 1, 2, 3, 4);\n'
            "klog::record(param_tag, 1, 2, 3, 4);\n"
        )
        sites, unresolved = extract_call_sites(text, "synthetic.rs")
        self.assertEqual([s["tag"] for s in sites], ["OneTag"])
        self.assertEqual(len(unresolved), 1)
        self.assertEqual(unresolved[0]["argument"], "param_tag")


class SyntheticPlannedTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        write_rs(
            self.root,
            "kernel-wddm/src/x.rs",
            'pub fn f() { klog::record(b"SetVis", 1, 2, 3, 4); }\n'
            'pub fn g() { klog::record(b"KdSet", 1, 2, 3, 4); }\n',
        )
        self.doc1 = write_rs(
            self.root,
            "docs/plan1.md",
            "| 1 | thing | `KdNew` |\n"
            "\n"
            "```diff\n"
            '+    klog::record(b"KdNew", 1, 2, 3, 4);\n'
            "+    klog::record(\n"
            '+        b"KdMulti", 1, 2, 3, 4);\n'
            '     klog::record(b"SetVis", 1, 2, 3, 4);\n'
            "```\n"
            "\n"
            "Compare `KdNew` with existing `SetVis`.\n",
        )
        self.doc2 = write_rs(
            self.root,
            "docs/plan2.md",
            "| 2 | Add `EdServe(uid, n)` tracing; also `KdMulti` here. |\n"
            "\n"
            "Proposed new tags `SetVis` and `setvis` were considered.\n",
        )

    def planned_by_tag(self):
        report = audit_planned_tags(self.root, [self.doc1, self.doc2])
        return report, {p["tag"]: p for p in report["planned"]}

    def test_planned_signals_and_classification(self):
        _report, planned = self.planned_by_tag()
        # Diff-added record hunks (incl. multi-line with `+` continuations)
        self.assertIn("KdNew", planned)
        self.assertIn("KdMulti", planned)
        # Call-like span for a genuinely new tag.
        self.assertIn("EdServe", planned)
        # Cross-doc duplicate detection + first-doc-defining.
        kd_multi = planned["KdMulti"]
        self.assertEqual(len(kd_multi["docs"]), 2)
        self.assertTrue(kd_multi["duplicate_across_docs"])
        self.assertTrue(kd_multi["first_doc"].endswith("plan1.md"))
        # Context-line record of an existing tag is not a proposal by
        # itself; SetVis is only nominated via the proposed line.
        self.assertTrue(planned["SetVis"]["collides_with_source"])
        self.assertEqual(planned["setvis"]["case_conflict"], ["SetVis"])
        self.assertFalse(planned["setvis"]["collides_with_source"])

    def test_planned_collision_fails_ok(self):
        report, _planned = self.planned_by_tag()
        self.assertFalse(report["ok"])
        self.assertEqual(
            [c["tag"] for c in report["collisions"]], ["SetVis"]
        )

    def test_cli_planned_json_and_exit_codes(self):
        proc = subprocess.run(
            [sys.executable, str(TOOL), "--planned", "--json",
             "--root", str(self.root), "--docs", str(self.doc1), str(self.doc2)],
            cwd=str(ROOT), capture_output=True, text=True, check=False,
        )
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertEqual(set(report), {"ok", "planned", "collisions"})
        self.assertFalse(report["ok"])

        # Remove the colliding proposal: exit 0.
        self.doc2.write_text(
            "| 2 | Add `EdServe(uid, n)` tracing; also `KdMulti` here. |\n",
            encoding="utf-8",
        )
        proc = subprocess.run(
            [sys.executable, str(TOOL), "--planned", "--json",
             "--root", str(self.root), "--docs", str(self.doc1), str(self.doc2)],
            cwd=str(ROOT), capture_output=True, text=True, check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertTrue(json.loads(proc.stdout)["ok"])


class RealRepoAndCliTests(unittest.TestCase):
    def test_real_repo_monotonic_bounds(self):
        report = audit_klog_tags(ROOT)
        self.assertGreaterEqual(report["tag_count"], 30)
        self.assertGreaterEqual(report["site_count"], 30)
        self.assertIn("SetVis", report["tags"])
        # Zero --check violations under verified klog.rs semantics
        # (charset); >8-byte tags are reported as warnings, not fails.
        self.assertEqual(report["violations"], [])
        self.assertTrue(report["ok"])
        self.assertIn("long_tags", report)
        self.assertIn("truncation_collisions_8", report)

    def run_cli(self, *args):
        return subprocess.run(
            [sys.executable, str(TOOL), *args],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )

    def test_real_planned_tags_no_collisions(self):
        report = audit_planned_tags(ROOT)
        planned = {p["tag"]: p for p in report["planned"]}
        for expected in (
            "KdTmReq", "EdServe", "MonModes", "EdCache", "HpdEdge",
        ):
            with self.subTest(tag=expected):
                self.assertIn(expected, planned)
                self.assertFalse(planned[expected]["collides_with_source"])
        # Applied in P-GLM-8: now source tags, tracked as implemented.
        for implemented in ("KdHpd", "KdNoMon", "KdEnRet", "KdSupChk"):
            with self.subTest(tag=implemented):
                self.assertIn(implemented, planned)
                self.assertTrue(planned[implemented]["collides_with_source"])
                self.assertTrue(planned[implemented]["implemented"])
        self.assertTrue(planned["KdNoMon"]["duplicate_across_docs"])
        self.assertEqual(report["collisions"], [])
        self.assertTrue(report["ok"])

    def test_cli_planned_real_repo(self):
        proc = self.run_cli("--planned", "--json")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertTrue(report["ok"], report["planned"])
        self.assertEqual(report["collisions"], [])

    def test_cli_check_passes_real_repo(self):
        proc = self.run_cli("--check")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("unique=", proc.stdout)

    def test_cli_strict_length_fails_real_repo(self):
        proc = self.run_cli("--check", "--strict-length")
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)

    def test_cli_json_and_markdown(self):
        proc = self.run_cli("--json")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertIn("SetVis", report["tags"])

        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "KLOG_TAGS.md"
            proc = self.run_cli("--markdown", str(out))
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            self.assertTrue(out.is_file())
            content = out.read_text(encoding="utf-8")
            self.assertIn("# klog Tag Dictionary", content)
            self.assertIn("`SetVis`", content)


if __name__ == "__main__":
    unittest.main()
