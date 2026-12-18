#!/usr/bin/env python3
"""RED/GREEN tests for the shared source-pin logical source registry."""

from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

import source_pin_registry as spr  # noqa: E402
from audit_cpl_abi import build_report as cpl_abi_report  # noqa: E402
from audit_display_ddis import build_report as display_report  # noqa: E402
from audit_model_wiring import audit_model_wiring  # noqa: E402
from audit_test_coverage_matrix import audit_test_coverage  # noqa: E402


def write(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def write_registry(root: Path, lines: list[str]) -> None:
    write(
        root,
        "tools/source_pin_registry.tsv",
        "# test registry\n" + "\n".join(lines) + "\n",
    )


class RealRepoRegistryTests(unittest.TestCase):
    def test_real_registry_checks_clean(self):
        report = spr.validate_registry(ROOT)
        self.assertTrue(report["ok"], report["errors"])
        self.assertGreaterEqual(report["entries"], 56)
        self.assertEqual(report["missing_files"], [])
        self.assertEqual(report["overlaps"], [])

    def test_real_logical_source_matches_single_file_at_base(self):
        text = spr.read_logical_source(ROOT, "kernel-wddm/src/gsp_session.rs")
        direct = (ROOT / "kernel-wddm/src/gsp_session.rs").read_text(encoding="utf-8")
        self.assertEqual(text, direct)
        # A real source-pin needle remains resolved from the logical source.
        self.assertIn("pub struct GspRuntimeSession", text)

    def test_cli_check_json_passes(self):
        import subprocess

        proc = subprocess.run(
            [sys.executable, str(ROOT / "tools" / "source_pin_registry.py"),
             "--root", str(ROOT), "--check", "--json"],
            capture_output=True, text=True, check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertTrue(json.loads(proc.stdout)["ok"])


class SplitResolutionRedGreenTests(unittest.TestCase):
    def test_facade_plus_portion_resolves_needle_and_red_mutant_drops_it(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write(
                root,
                "src/facade.rs",
                "// facade\npub fn facade_only() {}\n",
            )
            write(
                root,
                "src/parts/body.rs",
                "pub const PINNED_NEEDLE: u32 = 7; // split portion\n",
            )
            write_registry(
                root,
                ["src/facade.rs\tsrc/facade.rs\tsrc/parts/body.rs"],
            )
            reg = spr.load_registry(root, required=True)
            self.assertEqual(
                reg.paths_for("src/facade.rs"),
                ("src/facade.rs", "src/parts/body.rs"),
            )
            self.assertEqual(reg.logical_for_path("src/parts/body.rs"), "src/facade.rs")
            self.assertTrue(reg.is_portion("src/parts/body.rs"))
            resolved = reg.read_logical_source(root, "src/facade.rs")
            self.assertIn("pub fn facade_only()", resolved)
            self.assertIn("PINNED_NEEDLE: u32 = 7", resolved)
            self.assertLess(resolved.find("facade_only"), resolved.find("PINNED_NEEDLE"))

            # RED mutant: remove the pinned needle from the portion; the same
            # unchanged needle check now fails closed.
            write(root, "src/parts/body.rs", "pub const OTHER: u32 = 7;\n")
            mutant = reg.read_logical_source(root, "src/facade.rs")
            self.assertNotIn("PINNED_NEEDLE: u32 = 7", mutant)

    def test_missing_portion_fails_closed(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write(root, "src/facade.rs", "pub fn f() {}\n")
            write_registry(
                root,
                ["src/facade.rs\tsrc/facade.rs\tsrc/parts/missing.rs"],
            )
            reg = spr.load_registry(root, required=True)
            with self.assertRaises(spr.RegistryError):
                reg.read_logical_source(root, "src/facade.rs")

    def test_malformed_and_overlapping_registry_rejected(self):
        bad_texts = (
            "src/a.rs\n",  # missing facade column
            "src/a.rs\tsrc/a.rs\tsrc/a.rs\n",  # facade as portion
            "src/a.rs\tsrc/a.rs\tsrc/b.rs,src/b.rs\n",  # duplicate portion
            "src/a.rs\tsrc/a.rs\nsrc/a.rs\tsrc/c.rs\n",  # duplicate logical
            "src/a.rs\tsrc/a.rs\nsrc/b.rs\tsrc/b.rs\tsrc/a.rs\n",  # cross-owner
            "../escape.rs\t../escape.rs\n",  # traversal
        )
        for text in bad_texts:
            with self.subTest(text=text):
                with self.assertRaises(spr.RegistryError):
                    spr.parse_registry_text(text)


class ToolIntegrationRedGreenTests(unittest.TestCase):
    def test_coverage_matrix_folds_portion_into_facade_row(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write(
                root,
                "src/nvidia/src/foo_model.rs",
                "//! facade\nmod body;\npub use body::*;\n",
            )
            write(
                root,
                "src/nvidia/src/foo_model/body.rs",
                "pub fn alpha() -> u32 { 1 }\n",
            )
            write_registry(
                root,
                ["src/nvidia/src/foo_model.rs\tsrc/nvidia/src/foo_model.rs\t"
                 "src/nvidia/src/foo_model/body.rs"],
            )
            report = audit_test_coverage(root)
            rows = {str(r["file"]): r for r in report["modules"]}
            self.assertIn("src/nvidia/src/foo_model.rs", rows)
            self.assertNotIn("src/nvidia/src/foo_model/body.rs", rows)
            self.assertEqual(report["totals"]["modules"], 1)

    def test_wiring_auditor_aggregates_public_surface_across_portion(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write(
                root,
                "src/nvidia/src/wired_model.rs",
                "//! facade\nmod body;\npub use body::*;\n",
            )
            write(
                root,
                "src/nvidia/src/wired_model/body.rs",
                "pub fn alpha() {}\npub fn beta() {}\n",
            )
            write(
                root,
                "kernel-wddm/src/demo.rs",
                "fn f() { wired_model::alpha(); wired_model::beta(); }\n",
            )
            write_registry(
                root,
                ["src/nvidia/src/wired_model.rs\tsrc/nvidia/src/wired_model.rs\t"
                 "src/nvidia/src/wired_model/body.rs"],
            )
            report = audit_model_wiring(root)
            model = next(m for m in report["models"] if m["name"] == "wired_model")
            self.assertEqual(model["status"], "WIRED", model)
            self.assertEqual(model["surface"], 2)
            self.assertEqual(model["public_symbols"], ["alpha", "beta"])

            # RED mutant: remove the portion from the registry -> facade has
            # no public surface and the model cannot stay WIRED.
            write_registry(
                root,
                ["src/nvidia/src/wired_model.rs\tsrc/nvidia/src/wired_model.rs"],
            )
            mutant = audit_model_wiring(root)
            m2 = next(m for m in mutant["models"] if m["name"] == "wired_model")
            self.assertEqual(m2["surface"], 0)
            self.assertNotEqual(m2["status"], "WIRED")

    def test_cpl_abi_scans_rmapi_portion_through_registry(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write(
                root,
                "src/common/abi/src/wddm.rs",
                "pub mod esc_id { pub const KMD_FOO: u32 = 0x0100_0001; }\n",
            )
            write(root, "kernel-wddm/src/dxgk.rs", "// dxgk\n")
            write(root, "src/nvidia/src/rmapi/mod.rs", "// facade\n")
            write(
                root,
                "src/nvidia/src/rmapi/body.rs",
                "pub fn dispatch() { let _ = esc_id::KMD_FOO; }\n",
            )
            write(root, "apps/nvdriver-cpl/src/lib.rs", "")
            write_registry(
                root,
                ["src/nvidia/src/rmapi/mod.rs\tsrc/nvidia/src/rmapi/mod.rs\t"
                 "src/nvidia/src/rmapi/body.rs"],
            )
            kwargs = {
                "abi_dir": root / "src/common/abi/src",
                "cpl_dir": root / "apps/nvdriver-cpl/src",
                "repo_root": root,
            }
            report = cpl_abi_report(**kwargs)
            rec = next(r for r in report["escapes"] if r["escape_id"] == "KMD_FOO")
            self.assertTrue(rec["kernel"]["handled"], rec)
            self.assertTrue(rec["kernel"]["rmapi_refs"])

            write_registry(
                root,
                ["src/nvidia/src/rmapi/mod.rs\tsrc/nvidia/src/rmapi/mod.rs"],
            )
            mutant = cpl_abi_report(**kwargs)
            rec2 = next(r for r in mutant["escapes"] if r["escape_id"] == "KMD_FOO")
            self.assertFalse(rec2["kernel"]["handled"])

    def test_display_auditor_scans_rmapi_portion_through_registry(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write(root, "kernel-wddm/src/dxgk.rs", "// dxgk\n")
            write(root, "src/nvidia/src/rmapi/mod.rs", "// facade\n")
            write(
                root,
                "src/nvidia/src/rmapi/caps.rs",
                "// FlipCaps = 0x2\nconst MAX_QUEUED_FLIP_ON_VSYNC: u32 = 1;\n",
            )
            write_registry(
                root,
                ["src/nvidia/src/rmapi/mod.rs\tsrc/nvidia/src/rmapi/mod.rs\t"
                 "src/nvidia/src/rmapi/caps.rs"],
            )
            report = display_report(repo_root=root)
            self.assertGreaterEqual(
                report["occurrence_counts"]["FlipCaps"]["rmapi"], 1
            )
            self.assertGreaterEqual(
                report["occurrence_counts"]["MaxQueuedFlipOnVSync"]["rmapi"], 1
            )
            write_registry(
                root,
                ["src/nvidia/src/rmapi/mod.rs\tsrc/nvidia/src/rmapi/mod.rs"],
            )
            mutant = display_report(repo_root=root)
            self.assertEqual(mutant["occurrence_counts"]["FlipCaps"]["rmapi"], 0)


if __name__ == "__main__":
    unittest.main()
