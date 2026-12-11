#!/usr/bin/env python3
"""Unit tests for the kernel panic/abort site auditor.

Synthetic Rust fixtures under ``kernel-wddm/src/`` exercise: real sites
being flagged with kind/line/text, ``#[cfg(test)] mod tests`` blocks
ignored by brace depth, ``//`` comments ignored, string/raw-string
mentions ignored, and the non-debug assert distinction. CLI tests cover
the JSON schema, ``--top`` text output and ``--strict`` exit codes.
The real-repo test asserts internal consistency only, never fixed
counts.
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
    scan_text,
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
