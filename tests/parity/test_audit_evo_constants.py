#!/usr/bin/env python3
"""Unit tests for the EVO constants cross-checker.

Synthetic reference headers + scan files cover paren-wrapped,
function-like-base, and shifted macro forms, source-comment zip
pairing, class-id reverse lookup, mismatch/unresolved reporting,
and the ref-missing skip path. The real repo must pass with zero
mismatches (unresolved informational entries are allowed).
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

from audit_evo_constants import audit_evo_constants, parse_header_macros  # noqa: E402

TOOL = ROOT / "tools" / "audit_evo_constants.py"

HEADERS = {
    "class/clc67d.h": (
        "#define NVC67D_HEAD_SET_DISPLAY_ID(a,b) "
        "(0x00002020 + (a)*0x00000400 + (b)*0x00000004)\n"
    ),
    "class/clca7e.h": (
        "#define NVCA7E_SET_SURFACE_ADDRESS_HI_ISO(b) "
        "(0x00000658 + (b)*0x00000004)\n"
        "#define NVCA7E_SET_SURFACE_ADDRESS_LO_ISO(b) "
        "(0x00000670 + (b)*0x00000004)\n"
        "#define NVCA7E_SET_SURFACE_ADDRESS_LO_ISO_ADDRESS_LO 31:4\n"
    ),
    "class/clc670.h": "#define NVC670_DISPLAY (0xc670U)\n",
    "ctrl/ctrl2080/ctrl2080internal.h": (
        "#define NV2080_CTRL_CMD_INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER "
        "(0x20800a58)\n"
        "#define NVSHIFTED_THING (0x2 << 2)\n"
    ),
    "ctrl/ctrl0073/ctrl0073specific.h": (
        "#define NV0073_CTRL_CMD_SPECIFIC_GET_EDID_V2 (0x730245U)\n"
    ),
}

SCAN_RS = """\
pub const NV2080_CTRL_CMD_INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER: u32 = 0x20800a58;
pub const NVSHIFTED_THING: u32 = 0x8;
pub const NV0073_CTRL_CMD_SPECIFIC_GET_EDID_V2: u32 = 0x730245;
pub const NV_MISSING_THING: u32 = 0x1234;
// source: clca7e.h:NVCA7E_SET_SURFACE_ADDRESS_HI_ISO, NVCA7E_SET_SURFACE_ADDRESS_LO_ISO
pub const CA7E_SET_SURFACE_ADDR_HI_ISO_0: u32 = 0x0658;
pub const CA7E_SET_SURFACE_ADDR_LO_ISO_0: u32 = 0x0670;
const CLASS: u32 = 0xc670;
"""


def make_tree(root: Path, scan_text: str = SCAN_RS) -> Path:
    ref = root / "ref"
    for rel, text in HEADERS.items():
        path = ref / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
    scan = root / "src" / "nvidia" / "src" / "gpu" / "display" / "evo_window.rs"
    scan.parent.mkdir(parents=True, exist_ok=True)
    scan.write_text(scan_text, encoding="utf-8")
    return ref


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        self.ref = make_tree(self.root)

    def entries_by_macro(self, report):
        return {e["macro"]: e for e in report["matches"] + report["mismatches"] + report["unresolved"]}

    def test_evo_method_stream_checks_two_index_method_base(self):
        scan = self.root / "src/nvidia/src/gpu/display/evo_method_stream.rs"
        scan.write_text(
            "const NVC67D_HEAD_SET_DISPLAY_ID: u32 = 0x2020;\n", encoding="utf-8"
        )
        entry = self.entries_by_macro(audit_evo_constants(self.root, self.ref))[
            "NVC67D_HEAD_SET_DISPLAY_ID"
        ]
        self.assertEqual(entry["status"], "match")
        self.assertEqual(entry["header"]["form"], "function-like-base")

    def test_valid_tree_all_match_except_unresolved(self):
        report = audit_evo_constants(self.root, self.ref)
        self.assertTrue(report["ok"], report["mismatches"])
        self.assertEqual(report["mismatches"], [])
        by_macro = self.entries_by_macro(report)
        self.assertEqual(by_macro["NV2080_CTRL_CMD_INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER"]["status"], "match")
        self.assertEqual(by_macro["NVSHIFTED_THING"]["status"], "match")
        self.assertEqual(by_macro["NV0073_CTRL_CMD_SPECIFIC_GET_EDID_V2"]["status"], "match")
        self.assertEqual(by_macro["NVCA7E_SET_SURFACE_ADDRESS_HI_ISO"]["status"], "match")
        self.assertEqual(by_macro["NVCA7E_SET_SURFACE_ADDRESS_LO_ISO"]["status"], "match")
        self.assertEqual(by_macro["NVC670_DISPLAY"]["kind"], "class-id")
        self.assertEqual(by_macro["NV_MISSING_THING"]["status"], "unresolved")
        self.assertGreaterEqual(report["checked"], 6)

    def test_mismatch_reported_with_both_sides(self):
        bad = SCAN_RS.replace("0x730245", "0x730246")
        make_tree(self.root, scan_text=bad)
        report = audit_evo_constants(self.root, self.ref)
        self.assertFalse(report["ok"])
        self.assertEqual(len(report["mismatches"]), 1)
        entry = report["mismatches"][0]
        self.assertEqual(entry["macro"], "NV0073_CTRL_CMD_SPECIFIC_GET_EDID_V2")
        self.assertEqual(entry["scan"]["value"], 0x730246)
        self.assertEqual(entry["header"]["value"], 0x730245)
        self.assertTrue(entry["header"]["file"].endswith("ctrl0073specific.h"))

    def test_header_value_forms(self):
        macros = parse_header_macros(
            "#define PLAIN (0x10U)\n"
            "#define SHIFTED (0x2 << 2)\n"
            "#define RANGED 31:4\n"
            "#define FUNCY(b) (0x658 + (b)*0x4)\n"
            "#define DIRECT 0x20\n",
            "fixture.h",
        )
        self.assertEqual(macros["PLAIN"]["value"], 0x10)
        self.assertEqual(macros["SHIFTED"]["value"], 0x8)
        self.assertEqual(macros["SHIFTED"]["form"], "shifted")
        self.assertIsNone(macros["RANGED"]["value"])
        self.assertEqual(macros["RANGED"]["form"], "field-range")
        self.assertEqual(macros["FUNCY"]["value"], 0x658)
        self.assertEqual(macros["FUNCY"]["form"], "function-like-base")
        self.assertEqual(macros["DIRECT"]["value"], 0x20)

    def test_ref_missing_skips_clean(self):
        report = audit_evo_constants(self.root, self.root / "no-such-ref")
        self.assertTrue(report["ok"])
        self.assertTrue(report["ref_missing"])
        self.assertEqual(report["checked"], 0)
        self.assertEqual(report["mismatches"], [])


class RealRepoAndCliTests(unittest.TestCase):
    def test_real_repo_no_mismatches(self):
        report = audit_evo_constants(ROOT)
        self.assertFalse(report["ref_missing"])  # ref tree present here
        self.assertTrue(report["ok"], report["mismatches"])
        self.assertEqual(report["mismatches"], [])
        self.assertGreaterEqual(report["checked"], 5)
        self.assertGreaterEqual(len(report["matches"]), 1)

    def test_cli_json_real_repo(self):
        proc = subprocess.run(
            [sys.executable, str(TOOL), "--json"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertTrue(report["ok"], report["mismatches"])
        self.assertIn("checked", report)
        self.assertIn("mismatches", report)
        self.assertIn("unresolved", report)

    def test_cli_json_synthetic_mismatch_exit_1(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            ref = make_tree(root, scan_text=SCAN_RS.replace("0x730245", "0x730246"))
            proc = subprocess.run(
                [sys.executable, str(TOOL), "--root", str(root),
                 "--ref-root", str(ref), "--json"],
                cwd=str(ROOT),
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
            self.assertFalse(json.loads(proc.stdout)["ok"])


if __name__ == "__main__":
    unittest.main()
