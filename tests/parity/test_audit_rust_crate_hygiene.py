#!/usr/bin/env python3
"""Unit tests for the Rust crate hygiene gate.

Synthetic trees cover a clean pass (including test-only ``std`` use),
missing ``#![forbid(unsafe_code)]``, non-test ``unsafe`` / ``std::`` /
``extern crate alloc`` failures, forbidden external Cargo
dependencies, and the CLI. The real-repository class asserts the
committed crates and manifests pass outright.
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

from audit_rust_crate_hygiene import (  # noqa: E402
    audit_rust_crate_hygiene,
    main,
)

FORBID = "#![forbid(unsafe_code)]\n"


def write(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def clean_root(base: Path) -> Path:
    write(
        base,
        "src/common/abi/src/lib.rs",
        "#![no_std]\n" + FORBID + "pub fn wire() {}\n",
    )
    write(
        base,
        "src/nvidia/src/lib.rs",
        "#![no_std]\n" + FORBID + "pub fn core() {}\n",
    )
    write(
        base,
        "kernel-wddm/src/lib.rs",
        "#![no_std]\npub fn kmd() { unsafe { core::ptr::null::<u8>(); } }\n",
    )
    write(
        base,
        "src/nvidia/src/gpu.rs",
        "pub fn gpu() {}\n"
        "#[cfg(test)]\n"
        "mod tests {\n"
        "    use std::vec::Vec;\n"
        "    fn t() { let _ = Vec::<u8>::new(); }\n"
        "}\n",
    )
    write(
        base,
        "umd/nvdriver-umd/Cargo.toml",
        '[package]\nname = "nvdriver-umd"\nversion = "0.1.0"\n',
    )
    write(
        base,
        "apps/nvdriver-cpl/Cargo.toml",
        '[package]\nname = "nvdriver-cpl"\nversion = "0.1.0"\n\n'
        "[dependencies]\n"
        'nv-win-abi = { path = "../../src/common/abi" }\n'
        'nv-win-core = { path = "../../src/nvidia" }\n',
    )
    return base


def kinds(report) -> list:
    return [v["kind"] for v in report["violations"]]


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = clean_root(Path(self.tmp.name))

    def test_clean_tree_passes(self) -> None:
        report = audit_rust_crate_hygiene(self.root)
        self.assertTrue(report["ok"], report["violations"])
        self.assertEqual(report["totals"]["crates_checked"], 3)
        self.assertEqual(report["totals"]["manifests_checked"], 2)
        self.assertTrue(all(c["ok"] for c in report["crates"]))
        self.assertTrue(all(m["ok"] for m in report["manifests"]))

    def test_missing_forbid_unsafe_fails(self) -> None:
        write(
            self.root,
            "src/nvidia/src/lib.rs",
            "#![no_std]\npub fn core() {}\n",
        )
        report = audit_rust_crate_hygiene(self.root)
        self.assertFalse(report["ok"])
        self.assertIn("missing_forbid_unsafe_code", kinds(report))

    def test_missing_no_std_fails(self) -> None:
        write(self.root, "kernel-wddm/src/lib.rs", "pub fn kmd() {}\n")
        report = audit_rust_crate_hygiene(self.root)
        self.assertFalse(report["ok"])
        self.assertIn("missing_no_std", kinds(report))

    def test_non_test_unsafe_fails(self) -> None:
        write(
            self.root,
            "src/common/abi/src/lib.rs",
            "#![no_std]\n" + FORBID + "pub fn f() { unsafe { } }\n",
        )
        report = audit_rust_crate_hygiene(self.root)
        self.assertFalse(report["ok"])
        self.assertIn("unsafe_usage", kinds(report))

    def test_non_test_std_and_alloc_fail(self) -> None:
        write(
            self.root,
            "src/nvidia/src/gpu.rs",
            "use std::vec::Vec;\npub fn gpu(v: Vec<u8>) {}\n",
        )
        write(
            self.root,
            "src/common/abi/src/lib.rs",
            "#![no_std]\n" + FORBID + "extern crate alloc;\npub fn f() {}\n",
        )
        report = audit_rust_crate_hygiene(self.root)
        self.assertFalse(report["ok"])
        self.assertIn("std_usage", kinds(report))
        self.assertIn("alloc_usage", kinds(report))

    def test_test_only_std_and_alloc_pass(self) -> None:
        # The clean tree already carries #[cfg(test)] std usage; add a
        # tests.rs companion and an alloc-using test module too.
        write(
            self.root,
            "src/nvidia/src/gpu/tests.rs",
            "use std::vec::Vec;\nfn helper() -> Vec<u8> { Vec::new() }\n",
        )
        write(
            self.root,
            "src/common/abi/src/lib.rs",
            "#![no_std]\n"
            + FORBID
            + "pub fn wire() {}\n"
            "#[cfg(test)]\nmod tests {\n"
            "    extern crate alloc;\n"
            "    use alloc::vec::Vec;\n"
            "    fn t() { let _ = Vec::<u8>::new(); }\n"
            "}\n",
        )
        report = audit_rust_crate_hygiene(self.root)
        self.assertTrue(report["ok"], report["violations"])

    def test_tests_directory_chunks_alloc_usage_passes(self) -> None:
        for rel in (
            "src/nvidia/src/gpu/vram_vaspace_model/tests/segment_allocator.rs",
            "src/nvidia/src/gpu/vrr_range_model/tests/range.rs",
        ):
            write(
                self.root,
                rel,
                "extern crate alloc;\nuse alloc::vec;\n"
                "fn t() { let _ = vec![1u8]; }\n",
            )
        report = audit_rust_crate_hygiene(self.root)
        self.assertTrue(report["ok"], report["violations"])

    def test_production_file_with_alloc_usage_fails(self) -> None:
        rel = "src/nvidia/src/gpu/vram_vaspace_model/production_alloc.rs"
        write(
            self.root,
            rel,
            "extern crate alloc;\nuse alloc::vec;\n"
            "fn t() { let _ = vec![1u8]; }\n",
        )
        report = audit_rust_crate_hygiene(self.root)
        self.assertFalse(report["ok"])
        alloc = [v for v in report["violations"] if v["kind"] == "alloc_usage"]
        self.assertEqual([v["file"] for v in alloc], [rel, rel])
        self.assertEqual([v["line"] for v in alloc], [1, 2])

    def test_forbidden_external_cargo_dep_fails(self) -> None:
        write(
            self.root,
            "apps/nvdriver-cpl/Cargo.toml",
            '[package]\nname = "nvdriver-cpl"\nversion = "0.1.0"\n\n'
            "[dependencies]\n"
            'serde = "1"\n'
            'nv-win-abi = { path = "../../src/common/abi", version = "0.1" }\n',
        )
        write(
            self.root,
            "umd/nvdriver-umd/Cargo.toml",
            '[package]\nname = "nvdriver-umd"\nversion = "0.1.0"\n\n'
            "[dependencies]\n"
            'gitdep = { git = "https://example.invalid/repo" }\n',
        )
        report = audit_rust_crate_hygiene(self.root)
        self.assertFalse(report["ok"])
        self.assertEqual(kinds(report).count("external_dependency"), 3)

    def test_cli_json_and_strict(self) -> None:
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(main(["--root", str(self.root), "--json"]), 0)
        parsed = json.loads(out.getvalue())
        self.assertTrue(parsed["ok"])
        self.assertEqual(parsed["totals"]["violations"], 0)
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(main(["--root", str(self.root), "--strict"]), 0)

        write(
            self.root,
            "src/nvidia/src/lib.rs",
            "#![no_std]\npub fn core() {}\n",
        )
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(main(["--root", str(self.root), "--strict"]), 1)


class RealRepoTests(unittest.TestCase):
    def test_real_repo_passes(self) -> None:
        report = audit_rust_crate_hygiene(ROOT)
        self.assertTrue(report["ok"], report["violations"])
        self.assertEqual(report["violations"], [])
        self.assertEqual(report["totals"]["crates_checked"], 3)
        self.assertGreaterEqual(report["totals"]["files_scanned"], 100)
        for crate in report["crates"]:
            self.assertTrue(crate["no_std"], crate)
            if crate["require_forbid"]:
                self.assertTrue(crate["forbid_unsafe_code"], crate)
        for manifest in report["manifests"]:
            self.assertTrue(manifest["ok"], manifest)


if __name__ == "__main__":
    unittest.main()
