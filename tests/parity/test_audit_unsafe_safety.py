#!/usr/bin/env python3
"""Unit tests for the kernel unsafe-safety justification auditor.

Synthetic Rust fixtures exercise: block/fn/impl detection, same-line
and preceding-line `// SAFETY:` adjacency (with the blank/comment-only
intervening rule), `/// # Safety` doc coverage for unsafe fns, mentions
in comments/strings and `#[cfg(test)]` code being ignored, baseline
line-shift tolerance by (file, kind, text) keying, CLI exit codes and
stable baseline regeneration. The real-repo test asserts internal
consistency only, never fixed counts.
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

from audit_unsafe_safety import (  # noqa: E402
    audit_unsafe_safety,
    load_baseline,
    new_sites,
    scan_text,
    write_baseline,
)

TOOL = ROOT / "tools" / "audit_unsafe_safety.py"

COVERED = """\
// SAFETY: the pointer was allocated above and its length validated.
let a = unsafe { core::slice::from_raw_parts(p, n) };
let b = unsafe { core::ptr::read_volatile(p) }; // SAFETY: trailing justification also counts.
// SAFETY: multi-line justification starts here
// and continues on the next comment line.
let c = unsafe { core::ptr::read_volatile(p) };
"""

UNCOVERED = """\
let a = unsafe { core::slice::from_raw_parts(p, n) };
let b = unsafe { thing() };
"""

FN_COVERED = """\
/// # Safety
/// The caller must pass a valid, aligned pointer.
pub unsafe fn read_it(p: *const u8) -> u8 {
    unsafe { core::ptr::read_volatile(p) }
}
"""

FN_UNCOVERED = """\
pub unsafe fn read_it(p: *const u8) -> u8 {
    // SAFETY: covered body block.
    unsafe { core::ptr::read_volatile(p) }
}
"""

IMPL_COVERED = """\
// SAFETY: all fields are atomics, so sharing across threads is sound.
unsafe impl Send for Widget {}
"""

MIXED = """\
// unsafe { mentioned in a comment does not count }
let s = "unsafe { mentioned in a string does not count }";
let a = unsafe { core::ptr::read_volatile(p) };
#[cfg(test)]
mod tests {
    fn helper() {
        unsafe { core::ptr::read_volatile(p) }
    }
}
// SAFETY: separated by a code line, this does not cover the site below.
let marker = 1;
let b = unsafe { core::ptr::read_volatile(p) };
"""


def rel(name: str) -> str:
    return f"kernel-wddm/src/{name}"


class ScanTextTests(unittest.TestCase):
    def test_covered_blocks_pass(self) -> None:
        self.assertEqual(scan_text(COVERED, rel("sample.rs")), [])

    def test_uncovered_blocks_flagged(self) -> None:
        sites = scan_text(UNCOVERED, rel("sample.rs"))
        self.assertEqual([s["kind"] for s in sites], ["block", "block"])
        self.assertEqual([s["line"] for s in sites], [1, 2])

    def test_unsafe_fn_doc_safety_covers(self) -> None:
        sites = scan_text(FN_COVERED, rel("sample.rs"))
        # The fn is covered by its doc; the body block needs its own
        # marker only if uncovered — here the SAFETY adjacency window
        # from the doc does not reach the body block, so exactly the
        # body block is reported.
        self.assertEqual([s["kind"] for s in sites], ["block"])

    def test_unsafe_fn_without_doc_flagged(self) -> None:
        sites = scan_text(FN_UNCOVERED, rel("sample.rs"))
        self.assertEqual([s["kind"] for s in sites], ["fn"])

    def test_unsafe_impl_covered_by_safety_comment(self) -> None:
        self.assertEqual(scan_text(IMPL_COVERED, rel("sample.rs")), [])

    def test_mixed_mentions_and_test_exclusion(self) -> None:
        sites = scan_text(MIXED, rel("sample.rs"))
        self.assertEqual([s["line"] for s in sites], [3, 12])

    def test_gap_line_breaks_adjacency(self) -> None:
        text = (
            "// SAFETY: justified but separated by code.\n"
            "let x = 1;\n"
            "let y = unsafe { core::ptr::read_volatile(p) };\n"
        )
        sites = scan_text(text, rel("sample.rs"))
        self.assertEqual(len(sites), 1)


def write_file(root: Path, rel_path: str, text: str) -> Path:
    path = root / rel_path
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


class AuditUnsafeSafetyTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.repo = Path(self._tmp.name)
        (self.repo / "kernel-wddm" / "src").mkdir(parents=True)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def test_baseline_line_shift_tolerance_and_new(self) -> None:
        write_file(self.repo, rel("b.rs"), UNCOVERED)
        baseline_path = self.repo / "unsafe_safety_baseline.json"
        write_baseline(audit_unsafe_safety(self.repo), baseline_path)

        write_file(self.repo, rel("b.rs"), "// one\n// two\n" + UNCOVERED)
        shifted = audit_unsafe_safety(self.repo)
        self.assertEqual(new_sites(shifted, load_baseline(baseline_path)), [])

        write_file(
            self.repo, rel("b.rs"),
            UNCOVERED + "let z = unsafe { core::ptr::read_volatile(p) };\n",
        )
        grown = audit_unsafe_safety(self.repo)
        fresh = new_sites(grown, load_baseline(baseline_path))
        self.assertEqual(len(fresh), 1)
        self.assertEqual(fresh[0]["kind"], "block")

    def test_baseline_cli_exit_codes_and_stable_write(self) -> None:
        write_file(self.repo, rel("b.rs"), UNCOVERED)
        baseline = self.repo / "baseline.json"
        write = subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.repo),
             "--baseline", str(baseline), "--write-baseline"],
            capture_output=True, text=True, check=False,
        )
        self.assertEqual(write.returncode, 0, write.stderr)
        first = baseline.read_bytes()
        write2 = subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.repo),
             "--baseline", str(baseline), "--write-baseline"],
            capture_output=True, text=True, check=False,
        )
        self.assertEqual(write2.returncode, 0, write2.stderr)
        self.assertEqual(baseline.read_bytes(), first)

        ok = subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.repo),
             "--baseline", str(baseline), "--json"],
            capture_output=True, text=True, check=False,
        )
        self.assertEqual(ok.returncode, 0, ok.stderr)
        report = json.loads(ok.stdout)
        self.assertTrue(report["ok"], report)
        self.assertEqual(report["baseline_new_count"], 0)

        write_file(
            self.repo, rel("b.rs"),
            UNCOVERED + "let z = unsafe { core::ptr::read_volatile(p) };\n",
        )
        bad = subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.repo),
             "--baseline", str(baseline), "--json"],
            capture_output=True, text=True, check=False,
        )
        self.assertEqual(bad.returncode, 1, bad.stderr)
        report = json.loads(bad.stdout)
        self.assertFalse(report["ok"])
        self.assertGreaterEqual(report["baseline_new_count"], 1)

        strict = subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.repo), "--strict"],
            capture_output=True, text=True, check=False,
        )
        self.assertEqual(strict.returncode, 1)

        missing = subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.repo),
             "--baseline", str(self.repo / "nope.json"), "--json"],
            capture_output=True, text=True, check=False,
        )
        self.assertEqual(missing.returncode, 2)

    def test_markdown_output(self) -> None:
        write_file(self.repo, rel("b.rs"), UNCOVERED)
        write_file(self.repo, rel("c.rs"), COVERED)
        out = self.repo / "unsafe.md"
        proc = subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.repo),
             "--markdown", str(out)],
            capture_output=True, text=True, check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        text = out.read_text(encoding="utf-8")
        self.assertIn("Machine-generated by `tools/audit_unsafe_safety.py`", text)
        self.assertIn("kernel-wddm/src/b.rs", text)
        self.assertIn("Uncovered: 2", text)


class RealRepoConsistencyTests(unittest.TestCase):
    def test_real_repo_consistency(self) -> None:
        report = audit_unsafe_safety(ROOT)
        self.assertEqual(
            set(report),
            {"ok", "files", "total_sites", "covered_sites", "totals", "by_file", "sites"},
        )
        self.assertEqual(sum(report["totals"].values()), len(report["sites"]))  # type: ignore[arg-type]
        by_file_total = sum(sum(c.values()) for c in report["by_file"].values())  # type: ignore[union-attr]
        self.assertEqual(by_file_total, len(report["sites"]))
        self.assertEqual(
            report["covered_sites"] + len(report["sites"]),  # type: ignore[arg-type]
            report["total_sites"],
        )
        for site in report["sites"]:  # type: ignore[union-attr]
            self.assertTrue(str(site["file"]).startswith("kernel-wddm/src/"))
            self.assertIn(site["kind"], {"block", "fn", "impl"})


if __name__ == "__main__":
    unittest.main()
