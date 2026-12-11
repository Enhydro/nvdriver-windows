#!/usr/bin/env python3
"""Unit tests for the kernel panic/abort site auditor.

Synthetic Rust fixtures under ``kernel-wddm/src/`` exercise: real sites
being flagged with kind/line/text, ``#[cfg(test)] mod tests`` blocks
ignored by brace depth, ``//`` comments ignored, string/raw-string
mentions ignored, and the non-debug assert distinction. Indexing
fixtures under ``src/nvidia/src/`` additionally exercise the
index/slice/index_overflow/copy_from_slice heuristics, exclusion of
any-named ``#[cfg(test)]`` modules and separate ``tests.rs`` files,
and const-evaluated layout asserts. CLI tests cover the JSON schema,
``--top`` text output and ``--strict`` exit codes. The real-repo test
asserts internal consistency only, never fixed counts.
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

from audit_panic_sites import (  # noqa: E402
    SCAN_ROOTS,
    audit_panic_sites,
    load_baseline,
    new_sites,
    scan_text,
    suppressed_lines,
    write_baseline,
)

TOOL = ROOT / "tools" / "audit_panic_sites.py"

SAMPLE = """\
// panic!("commented out") must not count
fn real() -> u32 {
    let value = Some(1u32).unwrap();
    let other: Result<u32, ()> = Ok(2);
    other.expect("boom")
}

#[cfg(test)]
mod tests {
    fn helper() -> u32 {
        Some(3).unwrap()
    }

    #[test]
    fn t() {
        assert_eq!(1, 1);
    }
}

fn literals() {
    let text = ".expect(\\"not a call\\")";
    let raw = r#"panic!("not a call")"#;
    let untouched = 1; // todo!() here is ignored
}
"""

MACROS = """\
fn p() {
    panic!("x");
    assert!(true);
    assert_eq!(1, 1);
    debug_assert!(true);
    debug_assert_eq!(1, 1);
    unreachable!();
    todo!();
    unimplemented!();
}
"""


INDEXING = """\
const _: () = assert!(core::mem::size_of::<Foo>() == 8);
fn prod(buf: &mut [u8], src: &[u8], i: usize, off: usize) {
    let _a = buf[i];
    let _b = buf[3];
    let _c = &buf[off..off + 4];
    let _d = &buf[0..4];
    let _e = &buf[..];
    let _f = &buf[..i];
    let _g = &buf[OFF..OFF + 4];
    let _h = buf[off + 1];
    buf[0..4].copy_from_slice(&i.to_le_bytes());
    buf[off..off + 4].copy_from_slice(&i.to_le_bytes());
    buf[0..src.len()].copy_from_slice(src);
    assert!(i == 0);
}

#[cfg(test)]
mod chip_specs_tests {
    fn helper(buf: &[u8], i: usize) -> u8 {
        buf[i]
    }
}

#[cfg(all(test, unix))]
mod other_tests {
    fn helper() {
        Some(1).unwrap();
    }
}

fn after(buf: &[u8], i: usize) -> u8 {
    buf[i]
}
"""


SUPPRESSION = """\
fn f(buf: &[u8], i: usize) {
    let _a = buf[i]; // panic-audit: guarded(i < buf.len() checked by caller)
    // panic-audit: guarded(length checked at function entry above)
    let _b = buf[i];
    let _c = buf[i]; // panic-audit: guarded()
    let _d = buf[i]; // panic-audit: guarded(short)
    let _f = buf[i]; let _s = "// panic-audit: guarded(some long reason)";
    // panic-audit: guarded(two lines above does not apply here)
    let _g = 1;
    let _h = buf[i];
}
"""


def write_file(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


class ScanTextTests(unittest.TestCase):
    def test_flags_sites_outside_test_module_and_literals(self) -> None:
        sites = scan_text(SAMPLE, "kernel-wddm/src/sample.rs")
        self.assertEqual([site["kind"] for site in sites], ["unwrap", "expect"])
        self.assertEqual([site["line"] for site in sites], [3, 5])
        for site in sites:
            self.assertLessEqual(len(str(site["text"])), 120)
            self.assertEqual(site["file"], "kernel-wddm/src/sample.rs")

    def test_const_assert_wrapped_form_excluded_block_form_counted(self) -> None:
        # rustfmt wraps long const asserts as `const _: () =\n    assert!(...)`;
        # that form is a const item and stays excluded. The brace block
        # form (`const _: () = { assert!(...) }`) remains counted.
        text = (
            "const _: () =\n"
            "    assert!(core::mem::size_of::<Foo>() == 8);\n"
            "const _: () = {\n"
            "    assert!(core::mem::size_of::<Bar>() == 16);\n"
            "};\n"
            "fn f() { assert!(true); }\n"
        )
        sites = scan_text(text, "kernel-wddm/src/sample.rs")
        self.assertEqual([site["kind"] for site in sites], ["assert", "assert"])
        self.assertEqual([site["line"] for site in sites], [4, 6])

    def test_indexing_kinds_and_test_exclusions(self) -> None:
        sites = scan_text(INDEXING, "src/nvidia/src/sample.rs")
        by_line = {}
        for site in sites:
            by_line.setdefault(site["line"], []).append(site["kind"])
        self.assertEqual(by_line, {
            3: ["index"],
            5: ["index_overflow"],
            8: ["slice"],
            10: ["index_overflow"],
            12: ["index_overflow", "copy_from_slice"],
            13: ["slice", "copy_from_slice"],
            14: ["assert"],
            32: ["index"],
        })

    def test_indexing_not_reported_outside_index_roots(self) -> None:
        sites = scan_text(INDEXING, "kernel-wddm/src/sample.rs")
        kinds = [site["kind"] for site in sites]
        self.assertEqual(kinds, ["assert"])
        self.assertTrue(all(site["line"] == 14 for site in sites))

    def test_separate_test_file_excluded_wholesale(self) -> None:
        sites = scan_text(
            INDEXING,
            "src/nvidia/src/gpu/display/evo_bringup/tests.rs",
        )
        self.assertEqual(sites, [])

    def test_suppression_marker_requires_reason_and_adjacency(self) -> None:
        self.assertEqual(suppressed_lines(SUPPRESSION), {2, 3, 4, 8, 9})
        sites = scan_text(SUPPRESSION, "src/nvidia/src/sample.rs")
        self.assertEqual([site["line"] for site in sites], [5, 6, 7, 10])
        self.assertTrue(all(site["kind"] == "index" for site in sites))

    def test_macro_kinds_and_debug_assert_exclusion(self) -> None:
        sites = scan_text(MACROS, "kernel-wddm/src/macros.rs")
        self.assertEqual(
            sorted(site["kind"] for site in sites),
            ["assert", "assert", "panic", "todo", "unimplemented", "unreachable"],
        )
        texts = " ".join(str(site["text"]) for site in sites)
        self.assertNotIn("debug_assert", texts)


class AuditPanicSitesTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="nvdriver-panic-sites-")
        self.repo = Path(self._tmp.name)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def test_json_report_shape_and_by_file(self) -> None:
        write_file(self.repo, "kernel-wddm/src/a.rs", SAMPLE)
        write_file(self.repo, "src/nvidia/src/b.rs", MACROS)
        write_file(self.repo, "src/common/abi/src/c.rs", "fn clean() {}\n")
        write_file(self.repo, "src/nvidia/src/not_scanned.rs.txt", "x.unwrap()\n")
        report = audit_panic_sites(self.repo)

        self.assertEqual(report["files"], 3)
        self.assertFalse(report["ok"])
        self.assertEqual(set(report["totals"]), {
            "unwrap", "expect", "panic", "unreachable",
            "todo", "unimplemented", "assert",
            "index", "slice", "index_overflow", "copy_from_slice",
        })
        self.assertEqual(sum(report["totals"].values()), len(report["sites"]))
        self.assertEqual(set(report["by_file"]), {
            "kernel-wddm/src/a.rs", "src/nvidia/src/b.rs",
        })
        for rel, counts in report["by_file"].items():
            self.assertEqual(
                sum(counts.values()),
                sum(1 for site in report["sites"] if site["file"] == rel),
            )
        for site in report["sites"]:
            self.assertEqual(set(site), {"file", "line", "kind", "text"})

    def test_cli_top_and_strict(self) -> None:
        write_file(self.repo, "kernel-wddm/src/a.rs", SAMPLE)
        write_file(self.repo, "src/nvidia/src/b.rs", MACROS)

        default = subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.repo), "--top", "1"],
            capture_output=True, text=True, check=False,
        )
        self.assertEqual(default.returncode, 0, default.stderr)
        self.assertIn("scanned 2 Rust files", default.stdout)
        self.assertIn("kernel-wddm/src sites (2):", default.stdout)
        self.assertIn("a.rs:3 [unwrap]", default.stdout)

        strict = subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.repo), "--strict", "--json"],
            capture_output=True, text=True, check=False,
        )
        self.assertEqual(strict.returncode, 1, strict.stderr)
        self.assertEqual(len(json.loads(strict.stdout)["sites"]), 8)

    def test_cpl_root_scanned_for_indexing(self) -> None:
        write_file(self.repo, "apps/nvdriver-cpl/src/d.rs", INDEXING)
        report = audit_panic_sites(self.repo)
        self.assertEqual(report["files"], 1)
        counts = report["by_file"]["apps/nvdriver-cpl/src/d.rs"]
        self.assertEqual(counts["index"], 2)
        self.assertEqual(counts["copy_from_slice"], 2)
        proc = subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.repo)],
            capture_output=True, text=True, check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn(
            "indexing sites (index/slice/index_overflow/copy_from_slice) "
            "in src/nvidia/src, src/common/abi/src, apps/nvdriver-cpl/src (9):",
            proc.stdout,
        )
        self.assertIn("apps/nvdriver-cpl/src/d.rs (index=2", proc.stdout)

    def test_baseline_line_shift_tolerance_and_multiset_new(self) -> None:
        rel = "src/nvidia/src/b.rs"
        body = "fn f(buf: &[u8], i: usize) -> u8 {\n    buf[i]\n}\n"
        write_file(self.repo, rel, body)
        baseline_path = self.repo / "tools" / "panic_sites_baseline.json"
        baseline_path.parent.mkdir(parents=True, exist_ok=True)
        write_baseline(audit_panic_sites(self.repo), baseline_path)

        # Pure line shift: same site text lower in the file -> no new.
        write_file(self.repo, rel, "// one\n// two\n// three\n" + body)
        shifted = audit_panic_sites(self.repo)
        self.assertEqual(new_sites(shifted, load_baseline(baseline_path)), [])

        # One extra identical occurrence -> exactly one new (multiset).
        write_file(
            self.repo, rel,
            body + "fn g(buf: &[u8], i: usize) -> u8 {\n    buf[i]\n}\n",
        )
        grown = audit_panic_sites(self.repo)
        fresh = new_sites(grown, load_baseline(baseline_path))
        self.assertEqual(len(fresh), 1)
        self.assertEqual(fresh[0]["kind"], "index")

    def test_baseline_cli_exit_codes_and_stable_write(self) -> None:
        write_file(
            self.repo, "src/nvidia/src/b.rs",
            "fn f(buf: &[u8], i: usize) -> u8 {\n    buf[i]\n}\n",
        )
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
            self.repo, "src/nvidia/src/b.rs",
            "fn f(buf: &[u8], i: usize) -> u8 {\n"
            "    buf[i] + buf[i]\n}\n",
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

        missing = subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.repo),
             "--baseline", str(self.repo / "nope.json"), "--json"],
            capture_output=True, text=True, check=False,
        )
        self.assertEqual(missing.returncode, 2)

    def test_clean_tree_exit_zero_even_with_strict(self) -> None:
        write_file(self.repo, "kernel-wddm/src/clean.rs", "pub fn add(a: u32, b: u32) -> u32 { a + b }\n")
        strict = subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.repo), "--strict"],
            capture_output=True, text=True, check=False,
        )
        self.assertEqual(strict.returncode, 0, strict.stderr)
        self.assertIn("sites (0)", strict.stdout)

    def test_real_repo_consistency(self) -> None:
        report = audit_panic_sites(ROOT)
        self.assertEqual(set(report), {"ok", "files", "totals", "by_file", "sites"})
        self.assertIsInstance(report["files"], int)
        self.assertGreater(report["files"], 0)
        self.assertEqual(sum(report["totals"].values()), len(report["sites"]))
        self.assertEqual(report["ok"], not report["sites"])
        for rel in report["by_file"]:
            self.assertTrue(
                any(rel.startswith(root + "/") for root in SCAN_ROOTS), rel
            )


if __name__ == "__main__":
    unittest.main()
