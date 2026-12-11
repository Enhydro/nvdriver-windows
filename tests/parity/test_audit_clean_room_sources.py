#!/usr/bin/env python3
"""Unit tests for the clean-room source auditor + orphan gate.

Synthetic trees cover a clean pass, decompiler artifacts, proprietary
strings (with the MIT-context exemption), a ``stock-windows`` path in
a non-allowlisted file vs the pinned firmware-test allowlist, and
orphan Rust modules. The real-repository class asserts the committed
tree passes with allowlisted paths confined to the pinned files.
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

from audit_clean_room_sources import (  # noqa: E402
    ALLOWLISTED_FIRMWARE_TEST_FILES,
    audit_clean_room_sources,
    main,
)


def write(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def clean_root(base: Path) -> Path:
    write(
        base,
        "src/nvidia/src/gpu.rs",
        "pub mod alpha;\npub mod gsp_image;\npub mod display;\n",
    )
    write(base, "src/nvidia/src/gpu/display/mod.rs", "pub mod beta;\n")
    write(base, "src/nvidia/src/gpu/alpha.rs", "pub fn alpha() {}\n")
    write(base, "src/nvidia/src/gpu/gsp_image.rs", "pub fn image() {}\n")
    write(base, "src/nvidia/src/gpu/display/beta.rs", "pub fn beta() {}\n")
    write(base, "src/nvidia/src/gpu/display/beta/tests.rs", "// companion\n")
    write(base, "kernel-wddm/src/lib.rs", "pub fn kmd() {}\n")
    write(base, "tools/gen.py", "# generator\n")
    return base


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = clean_root(Path(self.tmp.name))

    def test_clean_tree_passes(self) -> None:
        report = audit_clean_room_sources(self.root)
        self.assertTrue(report["ok"], report)
        self.assertEqual(report["violations"], [])
        self.assertEqual(report["orphan_modules"], [])
        self.assertEqual(report["allowlisted_firmware_test_paths"], [])
        self.assertGreater(report["totals"]["files_scanned"], 0)

    def test_decompiler_artifacts_fail(self) -> None:
        write(
            self.root,
            "src/nvidia/src/gpu/alpha.rs",
            "pub fn alpha() {}\n"
            "fn decompiled() { let _ = FUN_00abcdef(); }\n"
            "type Word = __int64;\n",
        )
        report = audit_clean_room_sources(self.root)
        self.assertFalse(report["ok"])
        kinds = [v["kind"] for v in report["violations"]]
        self.assertEqual(kinds.count("decompiler_artifact"), 2)
        self.assertTrue(
            all(v["file"] == "src/nvidia/src/gpu/alpha.rs" for v in report["violations"])
        )

    def test_proprietary_strings_fail_but_license_context_passes(self) -> None:
        write(
            self.root,
            "src/nvidia/src/gpu/alpha.rs",
            "pub fn alpha() {}\n"
            "// PROPRIETARY AND CONFIDENTIAL\n"
            "// NVIDIA Corporation internal build\n",
        )
        write(
            self.root,
            "kernel-wddm/src/lib.rs",
            "// Copyright NVIDIA Corporation contributors; MIT licensed.\n"
            "pub fn kmd() {}\n",
        )
        report = audit_clean_room_sources(self.root)
        self.assertFalse(report["ok"])
        proprietary = [
            v for v in report["violations"] if v["kind"] == "proprietary_string"
        ]
        self.assertEqual(len(proprietary), 2)
        self.assertTrue(
            all(v["file"] == "src/nvidia/src/gpu/alpha.rs" for v in proprietary)
        )

    def test_stock_windows_path_non_allowlisted_fails_allowlisted_ok(self) -> None:
        write(
            self.root,
            "kernel-wddm/src/lib.rs",
            'pub fn kmd() { let _ = "nvdriver-ref/stock-windows/x.bin"; }\n',
        )
        write(
            self.root,
            "src/nvidia/src/gpu/gsp_image.rs",
            'pub fn image() { let _ = "nvdriver-ref/stock-windows/x.bin"; }\n',
        )
        report = audit_clean_room_sources(self.root)
        self.assertFalse(report["ok"])
        self.assertEqual(len(report["violations"]), 1)
        self.assertEqual(
            report["violations"][0]["file"], "kernel-wddm/src/lib.rs"
        )
        self.assertEqual(report["violations"][0]["kind"], "proprietary_path")
        self.assertEqual(len(report["allowlisted_firmware_test_paths"]), 1)
        self.assertEqual(
            report["allowlisted_firmware_test_paths"][0]["file"],
            "src/nvidia/src/gpu/gsp_image.rs",
        )

    def test_orphan_modules_fail(self) -> None:
        write(self.root, "src/nvidia/src/gpu/ghost.rs", "pub fn ghost() {}\n")
        write(
            self.root,
            "src/nvidia/src/gpu/display/phantom.rs",
            "pub fn phantom() {}\n",
        )
        report = audit_clean_room_sources(self.root)
        self.assertFalse(report["ok"])
        orphan_files = {o["file"] for o in report["orphan_modules"]}
        self.assertEqual(
            orphan_files,
            {
                "src/nvidia/src/gpu/ghost.rs",
                "src/nvidia/src/gpu/display/phantom.rs",
            },
        )
        # The declared beta/tests.rs companion is not an orphan.
        self.assertNotIn(
            "src/nvidia/src/gpu/display/beta/tests.rs", orphan_files
        )

    def test_cli_json_and_strict(self) -> None:
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(main(["--root", str(self.root), "--json"]), 0)
        self.assertTrue(json.loads(out.getvalue())["ok"])
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(main(["--root", str(self.root), "--strict"]), 0)

        write(
            self.root,
            "tools/gen.py",
            "# LAB_00c0ffee decompiled\n",
        )
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(main(["--root", str(self.root), "--strict"]), 1)


class RealRepoTests(unittest.TestCase):
    def test_real_repo_passes_with_confined_allowlist(self) -> None:
        report = audit_clean_room_sources(ROOT)
        self.assertTrue(report["ok"], report["totals"])
        self.assertEqual(report["violations"], [])
        self.assertEqual(report["orphan_modules"], [])
        self.assertGreaterEqual(report["totals"]["files_scanned"], 200)
        allowlisted_files = {
            a["file"] for a in report["allowlisted_firmware_test_paths"]
        }
        self.assertTrue(
            allowlisted_files <= ALLOWLISTED_FIRMWARE_TEST_FILES,
            allowlisted_files,
        )
        self.assertGreaterEqual(len(report["allowlisted_firmware_test_paths"]), 1)

    def test_real_repo_deterministic(self) -> None:
        first = json.dumps(audit_clean_room_sources(ROOT), sort_keys=True)
        second = json.dumps(audit_clean_room_sources(ROOT), sort_keys=True)
        self.assertEqual(first, second)


if __name__ == "__main__":
    unittest.main()
