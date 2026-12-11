#!/usr/bin/env python3
"""Unit tests for the layout-docs auditor (tools/audit_layout_docs.py).

Fixtures cover one match path (Type|sizeof|Offsets table vs Rust
assertions and #[repr(C)] trailing offset comments), one mismatch
path, one doc-only struct, inline sizeof()/offsetof() doc claims,
slot and combined Struct+offset tables, multi-line assert_eq!
parsing, non-literal assertion rejection, --structs filtering, and
--strict semantics (mismatches only), plus a real-repo smoke test.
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

from audit_layout_docs import (  # noqa: E402
    audit_layout_docs,
    normalize_field,
    normalize_struct,
    parse_doc_layouts,
    parse_rust_layouts,
)

TOOL = ROOT / "tools" / "audit_layout_docs.py"


def md(*lines: str) -> str:
    return "\n".join(lines) + "\n"


def write_text(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


DOC = md(
    "# Layouts",
    "",
    "| Type | sizeof | Offsets |",
    "|---|---|---|",
    "| `FOO_BAR` | 0x20 | alpha 0x00, beta 0x04 |",
    "| `MISMATCH_STRUCT` | 0x10 | gamma 0x08 |",
    "| `DOC_ONLY_STRUCT` | 0x18 | delta 0x00 |",
    "",
    "Inline: sizeof(InlineStruct) = 24 and offsetof(InlineStruct, x) = 0x04.",
)

RUST = md(
    "#[repr(C)]",
    "pub struct FooBar {",
    "    pub alpha: u32, // +0x00",
    "    pub beta: u32, // +0x04",
    "}",
    "const _: () = assert!(size_of::<FooBar>() == 0x20);",
    "#[test]",
    "fn t() {",
    "    assert_eq!(offset_of!(FooBar, alpha), 0);",
    "    assert_eq!(offset_of!(FooBar, beta), 4);",
    "}",
    "pub struct MismatchStruct;",
    "const _: () = {",
    "    assert!(size_of::<MismatchStruct>() == 0x18);",
    "    assert!(offset_of!(MismatchStruct, gamma) == 0x0c);",
    "};",
    "pub struct InlineStruct;",
    "const _: () = assert!(size_of::<InlineStruct>() == 24);",
    "const _: () = assert!(offset_of!(InlineStruct, x) == 4);",
    "pub struct CodeOnlyStruct;",
    "const _: () = assert!(size_of::<CodeOnlyStruct>() == 0x30);",
    "const _: () = assert!(offset_of!(CodeOnlyStruct, codeonlyfield) == 0x08);",
)


def make_tree(root: Path, doc: str = DOC, rust: str = RUST) -> None:
    write_text(root, "docs/layout.md", doc)
    write_text(root, "umd/nvdriver-umd/src/lib.rs", rust)


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        make_tree(self.root)

    def test_match_mismatch_doc_only_code_only(self):
        report = audit_layout_docs(self.root)
        self.assertEqual(
            set(report), {"ok", "matched", "mismatches", "doc_only", "code_only"}
        )
        self.assertFalse(report["ok"])
        # FooBar (sizeof+alpha+beta) and InlineStruct (sizeof+x) match.
        self.assertEqual(report["matched"], 5)
        mismatches = {
            (m["struct"], m["field"]): m for m in report["mismatches"]
        }
        self.assertEqual(
            set(mismatches),
            {("MISMATCH_STRUCT", None), ("MISMATCH_STRUCT", "gamma")},
        )
        size_mismatch = mismatches[("MISMATCH_STRUCT", None)]
        self.assertEqual(size_mismatch["kind"], "sizeof")
        self.assertEqual(size_mismatch["doc_value"], 0x10)
        self.assertEqual(size_mismatch["code_value"], 0x18)
        self.assertEqual(size_mismatch["doc"], "docs/layout.md:6")
        self.assertEqual(
            size_mismatch["code"], "umd/nvdriver-umd/src/lib.rs:14"
        )
        gamma = mismatches[("MISMATCH_STRUCT", "gamma")]
        self.assertEqual((gamma["doc_value"], gamma["code_value"]), (0x08, 0x0C))
        self.assertEqual(
            [(e["struct"], e["field"], e["value"]) for e in report["doc_only"]],
            [
                ("DOC_ONLY_STRUCT", None, 0x18),
                ("DOC_ONLY_STRUCT", "delta", 0x00),
            ],
        )
        self.assertEqual(
            [(e["struct"], e["field"]) for e in report["code_only"]],
            [
                ("CodeOnlyStruct", None),
                ("CodeOnlyStruct", "codeonlyfield"),
            ],
        )

    def test_structs_filter(self):
        report = audit_layout_docs(self.root, structs=["FOO_BAR"])
        self.assertEqual(report["matched"], 3)
        self.assertEqual(report["mismatches"], [])
        self.assertEqual(report["doc_only"], [])
        self.assertEqual(report["code_only"], [])
        self.assertTrue(report["ok"])


class ParserTests(unittest.TestCase):
    def records(self, records):
        return {
            (r["struct"], r["field"], r["kind"]): r["value"] for r in records
        }

    def test_slot_and_combined_tables(self):
        slot_text = md(
            "`SLOT_STRUCT` slot table:",
            "",
            "| a | b |",
            "|---|---|",
            "| `+0x0` First | `+0x8` Second |",
        )
        self.assertEqual(
            self.records(parse_doc_layouts(slot_text, "docs/x.md")),
            {
                ("SLOT_STRUCT", "First", "offsetof"): 0x0,
                ("SLOT_STRUCT", "Second", "offsetof"): 0x8,
            },
        )
        combined_text = md(
            "| Structure / offset | Field | Size / note |",
            "|---|---|---|",
            "| `COMBO_STRUCT +0x04` | `thing` | `u32` |",
            "| `COMBO_STRUCT` size | — | `0x20` bytes |",
        )
        self.assertEqual(
            self.records(parse_doc_layouts(combined_text, "docs/y.md")),
            {
                ("COMBO_STRUCT", "thing", "offsetof"): 0x04,
                ("COMBO_STRUCT", None, "sizeof"): 0x20,
            },
        )

    def test_rust_doc_comment_and_multiline_assert(self):
        text = md(
            "/// `DocStruct` (`+0x00`: `AlphaField`, `+0x04`: `BetaField`)",
            "#[repr(C)]",
            "pub struct DocStruct {",
            "    pub alpha_field: u32,",
            "    pub beta_field: u32,",
            "}",
            "pub struct MultiStruct;",
            "fn t() {",
            "    assert_eq!(",
            "        offset_of!(MultiStruct, field_one),",
            "        0x10",
            "    );",
            "}",
        )
        self.assertEqual(
            self.records(parse_rust_layouts(text, "src/lib.rs")),
            {
                ("DocStruct", "AlphaField", "offsetof"): 0x00,
                ("DocStruct", "BetaField", "offsetof"): 0x04,
                ("MultiStruct", "field_one", "offsetof"): 0x10,
            },
        )

    def test_non_literal_assertion_ignored(self):
        text = md(
            "pub struct DynStruct;",
            "const _: () = assert!(size_of::<DynStruct>() == 8 + COUNT * 8);",
        )
        self.assertEqual(parse_rust_layouts(text, "src/lib.rs"), [])

    def test_name_normalization(self):
        self.assertEqual(
            normalize_struct("DXGI_DDI_BASE_CALLBACKS"),
            normalize_struct("DxgiBaseCallbacks"),
        )
        self.assertEqual(
            normalize_struct("D3D11DDI_DEVICEFUNCS"),
            normalize_struct("D3D11DdiDeviceFuncs"),
        )
        self.assertEqual(normalize_field("pfnDraw"), normalize_field("Draw"))
        self.assertEqual(
            normalize_field("h_allocation"), normalize_field("hAllocation")
        )


class CliTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)

    def run_cli(self, root, *args):
        return subprocess.run(
            [sys.executable, str(TOOL), "--root", str(root), *args],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )

    def test_cli_json_and_strict_on_mismatch(self):
        make_tree(self.root)
        proc = self.run_cli(self.root, "--json")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertEqual(report["matched"], 5)
        self.assertEqual(len(report["mismatches"]), 2)
        proc = self.run_cli(self.root, "--strict")
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        self.assertIn("[MISMATCH] MISMATCH_STRUCT", proc.stdout)

    def test_cli_structs_filter(self):
        make_tree(self.root)
        proc = self.run_cli(
            self.root, "--json", "--structs", "FooBar,MismatchStruct"
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertEqual(report["matched"], 3)
        self.assertEqual(len(report["mismatches"]), 2)
        self.assertEqual(report["doc_only"], [])
        self.assertEqual(report["code_only"], [])

    def test_strict_ignores_doc_only(self):
        make_tree(
            self.root,
            rust=md(
                "#[repr(C)]",
                "pub struct FooBar {",
                "    pub alpha: u32, // +0x00",
                "    pub beta: u32, // +0x04",
                "}",
                "const _: () = assert!(size_of::<FooBar>() == 0x20);",
            ),
        )
        proc = self.run_cli(self.root, "--json", "--strict")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertEqual(report["mismatches"], [])
        self.assertTrue(report["doc_only"])
        self.assertTrue(report["ok"])


class RealRepoTests(unittest.TestCase):
    def test_real_repo_shape_and_devicefuncs(self):
        report = audit_layout_docs(ROOT)
        self.assertEqual(
            set(report), {"ok", "matched", "mismatches", "doc_only", "code_only"}
        )
        self.assertGreaterEqual(report["matched"], 50)
        self.assertEqual(report["ok"], not report["mismatches"])
        filtered = audit_layout_docs(ROOT, structs=["D3D11DDI_DEVICEFUNCS"])
        self.assertGreaterEqual(filtered["matched"], 100)


if __name__ == "__main__":
    unittest.main()
