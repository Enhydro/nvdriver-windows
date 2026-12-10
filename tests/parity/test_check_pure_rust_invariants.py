#!/usr/bin/env python3
"""Unit tests for the pure-Rust invariant gate.

Synthetic minimal trees (crate-root lib.rs files + kernel manifest)
pass; stray C/C++ files, missing crate attributes, and a missing
`panic = "abort"` each fail. The real repo must pass cleanly.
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

from check_pure_rust_invariants import check_pure_rust_invariants  # noqa: E402

TOOL = ROOT / "tools" / "check_pure_rust_invariants.py"


def write_file(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def valid_tree(root: Path) -> None:
    write_file(
        root,
        "src/common/abi/src/lib.rs",
        "#![no_std]\n#![forbid(unsafe_code)]\n",
    )
    write_file(
        root,
        "src/nvidia/src/lib.rs",
        "#![no_std]\n#![forbid(unsafe_code)]\n",
    )
    write_file(root, "kernel-wddm/src/lib.rs", "#![no_std]\n")
    write_file(
        root,
        "kernel-wddm/Cargo.toml",
        '[package]\nname = "nvdriver-wddm"\nversion = "0.1.0"\n\n'
        '[profile.release]\npanic = "abort"\n',
    )
    write_file(root, "src/nvidia/src/hardware.rs", "pub fn ok() {}\n")
    write_file(root, "apps/nvdriver-cpl/src/main.rs", "fn main() {}\n")


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        valid_tree(self.root)

    def test_valid_pure_rust_tree_passes(self):
        report = check_pure_rust_invariants(self.root)
        self.assertTrue(report["ok"], report["violations"])
        self.assertEqual(report["c_cpp_files"], [])

    def test_stray_c_file_in_kernel_wddm_fails(self):
        write_file(self.root, "kernel-wddm/src/legacy.c", "int x;\n")
        report = check_pure_rust_invariants(self.root)
        self.assertFalse(report["ok"])
        self.assertIn("kernel-wddm/src/legacy.c", report["c_cpp_files"])
        self.assertFalse(report["checks"]["no_c_cpp_files"])

    def test_stray_header_in_src_fails(self):
        write_file(self.root, "src/nvidia/src/sneaky.hpp", "#pragma once\n")
        report = check_pure_rust_invariants(self.root)
        self.assertFalse(report["ok"])
        self.assertIn("src/nvidia/src/sneaky.hpp", report["c_cpp_files"])

    def test_c_file_under_target_is_ignored(self):
        write_file(self.root, "kernel-wddm/target/build/gen.c", "int x;\n")
        report = check_pure_rust_invariants(self.root)
        self.assertTrue(report["ok"], report["violations"])

    def test_missing_forbid_unsafe_in_nvidia_lib_fails(self):
        write_file(self.root, "src/nvidia/src/lib.rs", "#![no_std]\n")
        report = check_pure_rust_invariants(self.root)
        self.assertFalse(report["ok"])
        self.assertTrue(
            any("forbid(unsafe_code)" in v for v in report["violations"]),
            report["violations"],
        )
        self.assertFalse(report["checks"]["crate_root_attributes"])

    def test_missing_no_std_in_kernel_lib_fails(self):
        write_file(self.root, "kernel-wddm/src/lib.rs", "pub mod dxgk;\n")
        report = check_pure_rust_invariants(self.root)
        self.assertFalse(report["ok"])
        self.assertTrue(
            any("kernel-wddm/src/lib.rs" in v and "no_std" in v for v in report["violations"]),
            report["violations"],
        )

    def test_doc_mention_does_not_count_as_attribute(self):
        # A //! doc line mentioning the attribute text must not satisfy
        # the crate-attribute check.
        write_file(
            self.root,
            "src/nvidia/src/lib.rs",
            "//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` core.\n",
        )
        report = check_pure_rust_invariants(self.root)
        self.assertFalse(report["ok"])
        self.assertFalse(report["checks"]["crate_root_attributes"])

    def test_missing_panic_abort_fails(self):
        write_file(
            self.root,
            "kernel-wddm/Cargo.toml",
            '[package]\nname = "nvdriver-wddm"\nversion = "0.1.0"\n\n'
            '[profile.release]\nlto = true\n',
        )
        report = check_pure_rust_invariants(self.root)
        self.assertFalse(report["ok"])
        self.assertTrue(
            any("panic" in v for v in report["violations"]), report["violations"]
        )
        self.assertFalse(report["checks"]["kernel_panic_abort"])


class RealRepoAndCliTests(unittest.TestCase):
    def test_real_repo_passes(self):
        report = check_pure_rust_invariants(ROOT)
        self.assertTrue(report["ok"], report["violations"])
        self.assertEqual(report["c_cpp_files"], [])

    def test_cli_json_schema(self):
        proc = subprocess.run(
            [sys.executable, str(TOOL), "--json"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertTrue(report["ok"], report["violations"])
        self.assertEqual(
            set(report["checks"]),
            {"no_c_cpp_files", "crate_root_attributes", "kernel_panic_abort"},
        )
        self.assertIn("c_cpp_files", report)
        self.assertIn("violations", report)

    def test_cli_json_synthetic_failure_exit_1(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            valid_tree(root)
            write_file(root, "kernel-wddm/src/bad.cpp", "int main() {}\n")
            proc = subprocess.run(
                [sys.executable, str(TOOL), "--root", str(root), "--json"],
                cwd=str(ROOT),
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
            self.assertFalse(json.loads(proc.stdout)["ok"])


if __name__ == "__main__":
    unittest.main()
