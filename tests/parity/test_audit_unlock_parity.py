#!/usr/bin/env python3
"""Unit tests for the unlock parity auditor.

Synthetic trees mirror the real layout (`src/nvidia/src/...` plus a
kernel-wddm scan root): a valid unlocked tree passes; missing
constants/tests and reintroduced anti-patterns in executable code
fail, while the same tokens inside comments/strings pass.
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

from audit_unlock_parity import audit_unlock_parity, strip_comments_and_strings  # noqa: E402

TOOL = ROOT / "tools" / "audit_unlock_parity.py"
NVIDIA = "src/nvidia/src"


def write_file(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def valid_tree(root: Path) -> None:
    write_file(
        root,
        f"{NVIDIA}/rmapi/controls.rs",
        "pub const SYSTEM_FEATURES_UNLOCKED_MASK: u32 = 0x1;\n"
        "pub const NVENC_SESSIONS_UNLIMITED: u32 = 0xFFFF;\n"
        "pub const P2P_CAPS_UNLOCKED_MASK: u32 = 0x7;\n"
        "pub fn features() -> u32 { SYSTEM_FEATURES_UNLOCKED_MASK }\n",
    )
    write_file(
        root,
        f"{NVIDIA}/rmapi/mod.rs",
        "fn wave6_rm_controls_for_gb202_and_gv100_preserve_unlocks() {}\n",
    )
    write_file(root, f"{NVIDIA}/gpu.rs", "pub mod ada_tensor_unlock;\n")
    write_file(
        root,
        f"{NVIDIA}/gpu/ada_tensor_unlock.rs",
        "fn ada_tensor_unlock_writes_when_plm_open_and_respects_lock() {}\n",
    )
    write_file(root, f"{NVIDIA}/gpu/pre_gsp/mod.rs", "pub fn pre_gsp_ok() {}\n")
    write_file(root, f"{NVIDIA}/gpu/ga10x_gsp.rs", "pub fn ga10x_ok() {}\n")
    write_file(root, f"{NVIDIA}/gpu/gsp_split_turing.rs", "pub fn split_ok() {}\n")
    write_file(root, f"{NVIDIA}/gpu/fsp.rs", "pub fn fsp_ok() {}\n")
    write_file(
        root,
        f"{NVIDIA}/gpu/video_falcon.rs",
        "fn nvenc_allows_unlimited_concurrent_sessions_beyond_geforce_cap() {}\n",
    )
    write_file(root, "kernel-wddm/src/lib.rs", "#![no_std]\npub fn k() {}\n")


def check_by_name(report, name):
    return next(c for c in report["checks"] if c["name"] == name)


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        valid_tree(self.root)

    def test_valid_unlocked_tree_passes(self):
        report = audit_unlock_parity(self.root)
        self.assertTrue(report["ok"], report["violations"])
        self.assertEqual(report["violations"], [])

    def test_missing_system_features_constant_fails(self):
        path = self.root / NVIDIA / "rmapi" / "controls.rs"
        text = path.read_text(encoding="utf-8").replace(
            "SYSTEM_FEATURES_UNLOCKED_MASK", "REMOVED_FEATURES_MASK"
        )
        path.write_text(text, encoding="utf-8")
        report = audit_unlock_parity(self.root)
        self.assertFalse(report["ok"])
        check = check_by_name(report, "required_unlock_constants")
        self.assertFalse(check["ok"])
        self.assertIn("SYSTEM_FEATURES_UNLOCKED_MASK", check["detail"])

    def test_missing_nvenc_unlimited_constant_fails(self):
        path = self.root / NVIDIA / "rmapi" / "controls.rs"
        text = path.read_text(encoding="utf-8").replace(
            "NVENC_SESSIONS_UNLIMITED", "NVENC_SESSIONS_CAPPED"
        )
        path.write_text(text, encoding="utf-8")
        report = audit_unlock_parity(self.root)
        self.assertFalse(report["ok"])
        check = check_by_name(report, "required_unlock_constants")
        self.assertFalse(check["ok"])
        self.assertIn("NVENC_SESSIONS_UNLIMITED", check["detail"])

    def test_antipattern_in_executable_code_fails(self):
        with open(self.root / NVIDIA / "rmapi" / "controls.rs", "a", encoding="utf-8") as fh:
            fh.write("pub fn brand_gate() -> bool { bIsGeForce }\n")
        report = audit_unlock_parity(self.root)
        self.assertFalse(report["ok"])
        check = check_by_name(report, "no_lock_antipatterns")
        self.assertFalse(check["ok"])
        self.assertTrue(
            any(h["token"] == "bIsGeForce" for h in check["hits"]), check["hits"]
        )

    def test_antipattern_in_kernel_code_fails(self):
        with open(self.root / "kernel-wddm" / "src" / "lib.rs", "a", encoding="utf-8") as fh:
            fh.write("pub fn throttle() -> bool { nvenc_consumer_cap }\n")
        report = audit_unlock_parity(self.root)
        self.assertFalse(report["ok"])
        check = check_by_name(report, "no_lock_antipatterns")
        self.assertTrue(
            any(h["token"] == "nvenc_consumer_cap" for h in check["hits"]),
            check["hits"],
        )

    def test_antipattern_mentions_in_comments_and_strings_pass(self):
        with open(self.root / NVIDIA / "rmapi" / "controls.rs", "a", encoding="utf-8") as fh:
            fh.write(
                "/// Stock locks such as bIsGeForce / bIsTesla are never reintroduced.\n"
                "/* grid_license_throttle and cpuid_hypervisor_block stay absent. */\n"
                "/* outer /* nested bIsQuadro */ still comment */\n"
                'pub const DOC: &str = "nvenc_consumer_cap is not a thing here";\n'
            )
        report = audit_unlock_parity(self.root)
        self.assertTrue(report["ok"], report["violations"])

    def test_missing_unlock_test_fails(self):
        path = self.root / NVIDIA / "rmapi" / "mod.rs"
        path.write_text("pub fn other() {}\n", encoding="utf-8")
        report = audit_unlock_parity(self.root)
        self.assertFalse(report["ok"])
        check = check_by_name(report, "required_unlock_tests")
        self.assertFalse(check["ok"])
        self.assertIn(
            "wave6_rm_controls_for_gb202_and_gv100_preserve_unlocks",
            check["detail"],
        )

    def test_missing_module_fails(self):
        (self.root / NVIDIA / "gpu" / "fsp.rs").unlink()
        report = audit_unlock_parity(self.root)
        self.assertFalse(report["ok"])
        check = check_by_name(report, "required_unlock_modules")
        self.assertFalse(check["ok"])
        self.assertIn("fsp", check["detail"])


class StripperTests(unittest.TestCase):
    def test_strip_preserves_line_numbers(self):
        text = (
            "let a = 1; // bIsGeForce\n"
            "/* multi\nline bIsTesla */ let b = 2;\n"
            'let s = "nvenc_consumer_cap";\n'
        )
        stripped = strip_comments_and_strings(text)
        # 4 source lines (the block comment spans lines 2-3); stripping
        # replaces comment/string bytes with spaces but keeps newlines.
        self.assertEqual(len(stripped.splitlines()), 4)
        for token in ("bIsGeForce", "bIsTesla", "nvenc_consumer_cap"):
            self.assertNotIn(token, stripped)


class RealRepoAndCliTests(unittest.TestCase):
    def test_real_repo_passes(self):
        report = audit_unlock_parity(ROOT)
        self.assertTrue(report["ok"], report["violations"])
        self.assertEqual(
            {c["name"] for c in report["checks"]},
            {
                "required_unlock_constants",
                "required_unlock_modules",
                "required_unlock_tests",
                "no_lock_antipatterns",
            },
        )

    def run_cli(self, *args):
        return subprocess.run(
            [sys.executable, str(TOOL), *args],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )

    def test_cli_json_real_repo(self):
        proc = self.run_cli("--json")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertTrue(report["ok"], report["violations"])

    def test_cli_json_synthetic_failure_exit_1(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            valid_tree(root)
            with open(root / NVIDIA / "gpu" / "fsp.rs", "a", encoding="utf-8") as fh:
                fh.write("pub fn gate() -> bool { grid_license_throttle }\n")
            proc = self.run_cli("--root", str(root), "--json")
            self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
            self.assertFalse(json.loads(proc.stdout)["ok"])

    def test_cli_markdown_stdout(self):
        proc = self.run_cli("--markdown")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("# Unlock Parity Audit", proc.stdout)
        self.assertIn("required_unlock_constants", proc.stdout)


if __name__ == "__main__":
    unittest.main()
