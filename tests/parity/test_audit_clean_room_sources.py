#!/usr/bin/env python3
"""Unit tests for the clean-room source auditor + orphan gate.

Synthetic trees cover a clean pass, decompiler artifacts, proprietary
strings (with the MIT-context exemption), dump-path classes
(Windows host path, bare ``stock-windows``, home-relative
``nvdriver-ref/{stock-windows,ghidra-*,vbios,firmware-linux}`` joins
vs open-source provenance trees), the shrink-only baseline (listed
hit passes, new path in the same file fails, stale entry fails), and
orphan Rust modules. The real-repository class asserts the committed
tree passes with every allowlisted hit backed by a justified
baseline entry.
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
    BASELINE_REL,
    audit_clean_room_sources,
    load_path_baseline,
    main,
)


def write(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def write_baseline(root: Path, entries: list) -> None:
    write(root, BASELINE_REL, json.dumps({"version": 1, "entries": entries}))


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
        self.assertEqual(report["allowlisted_reference_paths"], [])
        self.assertEqual(report["stale_baseline_entries"], [])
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

    def test_dump_path_classes_fail_without_baseline(self) -> None:
        write(
            self.root,
            "kernel-wddm/src/lib.rs",
            'pub fn kmd() { let _ = "nvdriver-ref/stock-windows/x.bin"; }\n',
        )
        write(
            self.root,
            "src/nvidia/src/gpu/alpha.rs",
            'pub fn alpha() { let _ = "nvdriver-ref/vbios/card.rom"; }\n',
        )
        write(
            self.root,
            "src/nvidia/src/gpu/display/beta.rs",
            'pub fn beta() { let _ = "nvdriver-ref/ghidra-projects/x.gpr"; }\n',
        )
        write(
            self.root,
            "tools/gen.py",
            '# read ~/nvdriver-ref/firmware-linux/ga102-bootloader.bin\n',
        )
        report = audit_clean_room_sources(self.root)
        self.assertFalse(report["ok"])
        hits = {
            (v["file"], v["pattern"])
            for v in report["violations"]
            if v["kind"] == "proprietary_path"
        }
        self.assertEqual(
            hits,
            {
                ("kernel-wddm/src/lib.rs", "nvdriver-ref/stock-windows/x.bin"),
                ("src/nvidia/src/gpu/alpha.rs", "nvdriver-ref/vbios/card.rom"),
                (
                    "src/nvidia/src/gpu/display/beta.rs",
                    "nvdriver-ref/ghidra-projects/x.gpr",
                ),
                (
                    "tools/gen.py",
                    "~/nvdriver-ref/firmware-linux/ga102-bootloader.bin",
                ),
            },
        )
        self.assertEqual(report["allowlisted_reference_paths"], [])

    def test_open_source_reference_trees_stay_allowed(self) -> None:
        for rel, line in (
            ("src/nvidia/src/gpu/alpha.rs",
             'pub fn a() { let _ = "~/nvdriver-ref/open-gpu-kernel-modules"; }\n'),
            ("src/nvidia/src/gpu/display/beta.rs",
             'pub fn b() { let _ = "nvdriver-ref/linux-nouveau/dp.c"; }\n'),
            ("kernel-wddm/src/lib.rs",
             'pub fn c() { let _ = "nvdriver-ref/nvdriver/docs"; }\n'),
        ):
            write(self.root, rel, line)
        report = audit_clean_room_sources(self.root)
        self.assertTrue(report["ok"], report["violations"])
        self.assertEqual(report["violations"], [])

    def test_baseline_entry_allows_exact_hit_and_new_path_still_fails(self) -> None:
        write_baseline(
            self.root,
            [
                {
                    "file": "src/nvidia/src/gpu/gsp_image.rs",
                    "match": "nvdriver-ref/stock-windows/x.bin",
                    "justification": "optional host-dev test; skipped when absent",
                }
            ],
        )
        write(
            self.root,
            "src/nvidia/src/gpu/gsp_image.rs",
            'pub fn image() { let _ = "nvdriver-ref/stock-windows/x.bin"; }\n',
        )
        report = audit_clean_room_sources(self.root)
        self.assertTrue(report["ok"], report["violations"])
        self.assertEqual(len(report["allowlisted_reference_paths"]), 1)
        self.assertEqual(report["stale_baseline_entries"], [])

        # A different path in the same (allowlisted) file is still a failure.
        write(
            self.root,
            "src/nvidia/src/gpu/gsp_image.rs",
            'pub fn image() { let _ = "nvdriver-ref/stock-windows/y.bin"; }\n',
        )
        report = audit_clean_room_sources(self.root)
        self.assertFalse(report["ok"])
        self.assertEqual(len(report["violations"]), 1)
        self.assertEqual(
            report["violations"][0]["kind"], "proprietary_path"
        )
        # The allowlisted path is gone, so its baseline entry is now stale.
        self.assertEqual(len(report["stale_baseline_entries"]), 1)

    def test_stale_baseline_entry_fails_strict(self) -> None:
        write_baseline(
            self.root,
            [
                {
                    "file": "src/nvidia/src/gpu/gsp_image.rs",
                    "match": "nvdriver-ref/stock-windows/gone.bin",
                    "justification": "pruned candidate",
                }
            ],
        )
        report = audit_clean_room_sources(self.root)
        self.assertFalse(report["ok"])
        self.assertEqual(len(report["stale_baseline_entries"]), 1)
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(main(["--root", str(self.root), "--strict"]), 1)

    def test_unparsable_baseline_fails_closed(self) -> None:
        write(self.root, BASELINE_REL, "{not json")
        write(
            self.root,
            "src/nvidia/src/gpu/gsp_image.rs",
            'pub fn image() { let _ = "nvdriver-ref/vbios/card.rom"; }\n',
        )
        report = audit_clean_room_sources(self.root)
        self.assertEqual(load_path_baseline(self.root), [])
        self.assertFalse(report["ok"])
        self.assertEqual(len(report["violations"]), 1)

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
    # One whole-tree scan serves both read-only assertions; the determinism
    # test below still runs its own two fresh scans.
    _report = None

    @classmethod
    def real_report(cls):
        if cls._report is None:
            cls._report = audit_clean_room_sources(ROOT)
        return cls._report

    def test_real_repo_passes_with_justified_baseline(self) -> None:
        report = self.real_report()
        self.assertTrue(report["ok"], report["totals"])
        self.assertEqual(report["violations"], [])
        self.assertEqual(report["orphan_modules"], [])
        self.assertEqual(report["stale_baseline_entries"], [])
        self.assertGreaterEqual(report["totals"]["files_scanned"], 200)
        baseline = load_path_baseline(ROOT)
        self.assertTrue(baseline)
        self.assertTrue(
            all(entry["justification"] for entry in baseline),
            "every baseline entry needs a one-line justification",
        )
        allowlisted = report["allowlisted_reference_paths"]
        self.assertGreaterEqual(len(allowlisted), 1)
        keys = {(entry["file"], entry["match"]) for entry in baseline}
        self.assertEqual(
            {(a["file"], a["match"]) for a in allowlisted}, keys
        )

    def test_real_repo_deterministic(self) -> None:
        first = json.dumps(audit_clean_room_sources(ROOT), sort_keys=True)
        second = json.dumps(audit_clean_room_sources(ROOT), sort_keys=True)
        self.assertEqual(first, second)


if __name__ == "__main__":
    unittest.main()
