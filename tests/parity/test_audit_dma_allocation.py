#!/usr/bin/env python3
"""Unit tests for the raw-Mm DMA / DmaAllocation inventory auditor.

Synthetic kernel-wddm fixtures cover raw-Mm declaration/import/use
classification, DmaAllocation::alloc_* call sites, comment/string
immunity, per-call-site occurrence tracking, line-shift tolerance,
baseline cover/shrink behaviour, and the CLI. The real-repository
class asserts the checked-in baseline covers the current inventory
with zero new sites.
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

from audit_dma_allocation import (  # noqa: E402
    audit_dma_allocation,
    main,
    write_baseline,
)


def write(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


CLEAN = """\
/// Docs may mention MmAllocateContiguousMemorySpecifyCache and
/// MmProbeAndLockPages without importing them.
pub fn safe_use(bar: &mut MappedBar0) {
    let _text = "MmAllocatePagesForMdlEx is not called here";
    bar.write32(0x100, 1);
}
"""

BAD_SITES = """\
pub fn MmProbeAndLockPages(pages: u32);
use crate::nt::MmAllocateContiguousMemorySpecifyCache;
pub unsafe fn allocate() {
    let _p = MmAllocateContiguousMemorySpecifyCache(0x1000, 0, 0xffff_ffff, 0, 1);
    let _d = unsafe { DmaAllocation::alloc_coherent(0x1000, 0xffff_ffff) };
}
"""

TWO_ALLOC_CALLS = """\
use crate::nt::MmAllocateContiguousMemorySpecifyCache;
pub unsafe fn allocate() {
    let _a = unsafe { DmaAllocation::alloc_coherent(0x1000, 0xffff_ffff) };
    let _b = unsafe { DmaAllocation::alloc_coherent(0x1000, 0xffff_ffff) };
}
"""


def make_root(base: Path) -> Path:
    write(base, "kernel-wddm/src/demo.rs", CLEAN)
    return base


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = make_root(Path(self.tmp.name))
        self.baseline = self.root / "tools" / "dma_allocation_baseline.json"

    def audit(self):
        return audit_dma_allocation(self.root, self.baseline)

    def test_comment_and_string_mentions_are_ignored(self) -> None:
        report = self.audit()
        self.assertTrue(report["ok"], report)
        self.assertEqual(report["sites"], [])
        self.assertEqual(report["violations"], [])

    def test_classifies_all_raw_mm_and_alloc_call_kinds(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", BAD_SITES)
        report = self.audit()
        self.assertFalse(report["ok"])
        kinds = sorted(v["kind"] for v in report["violations"])
        self.assertEqual(
            kinds,
            ["dma_alloc_call", "raw_mm_declaration", "raw_mm_import", "raw_mm_use"],
        )
        self.assertEqual(report["totals"]["raw_mm_sites"], 3)
        self.assertEqual(report["totals"]["dma_alloc_sites"], 1)
        self.assertEqual(len(report["new_violations"]), 4)
        imp = [v for v in report["violations"] if v["kind"] == "raw_mm_import"][0]
        self.assertEqual(imp["symbol"], "MmAllocateContiguousMemorySpecifyCache")
        decl = [v for v in report["violations"] if v["kind"] == "raw_mm_declaration"][0]
        self.assertEqual(decl["symbol"], "MmProbeAndLockPages")
        call = [v for v in report["violations"] if v["kind"] == "dma_alloc_call"][0]
        self.assertEqual(call["symbol"], "DmaAllocation::alloc_coherent")
        self.assertEqual(call["fn"], "allocate")

    def test_baseline_covers_new_site_in_same_fn_fails(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", BAD_SITES)
        first = self.audit()
        self.assertEqual(write_baseline(first, self.baseline), 4)
        covered = self.audit()
        self.assertTrue(covered["ok"], covered)
        self.assertEqual(covered["totals"]["baselined_violations"], 4)

        write(self.root, "kernel-wddm/src/demo.rs", TWO_ALLOC_CALLS)
        changed = self.audit()
        self.assertFalse(changed["ok"])
        self.assertEqual(len(changed["new_violations"]), 1)
        self.assertEqual(changed["new_violations"][0]["symbol"], "DmaAllocation::alloc_coherent")
        self.assertEqual(changed["new_violations"][0]["occurrence"], 1)

    def test_baseline_tolerates_line_shift_and_shrinks(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", BAD_SITES)
        first = self.audit()
        self.assertEqual(write_baseline(first, self.baseline), 4)
        shifted = self.audit()
        self.assertTrue(shifted["ok"], shifted)

        # Prepending a line changes line numbers but not the site keys.
        write(self.root, "kernel-wddm/src/demo.rs", "\n" + BAD_SITES)
        moved = self.audit()
        self.assertTrue(moved["ok"], moved)
        self.assertEqual(moved["new_violations"], [])

        write(self.root, "kernel-wddm/src/demo.rs", CLEAN)
        shrunk = self.audit()
        self.assertTrue(shrunk["ok"], shrunk)
        self.assertEqual(shrunk["totals"]["baseline_stale"], 4)
        self.assertEqual(shrunk["violations"], [])

    def test_cli_json_markdown_and_strict(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", BAD_SITES)
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(main(["--root", str(self.root), "--json"]), 0)
        parsed = json.loads(out.getvalue())
        self.assertEqual(parsed["totals"]["new_violations"], 4)

        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(main(["--root", str(self.root), "--strict"]), 1)

        md = self.root / "docs" / "DMA_ALLOCATION_AUDIT.md"
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(
                main(["--root", str(self.root), "--markdown", str(md)]), 0
            )
        text = md.read_text(encoding="utf-8")
        self.assertIn(
            "generated by tools/audit_dma_allocation.py", text.splitlines()[0]
        )
        self.assertIn("DmaAllocation::alloc_coherent", text)


class RealRepoTests(unittest.TestCase):
    def test_real_repo_baseline_covers_inventory(self) -> None:
        report = audit_dma_allocation(ROOT)
        self.assertTrue(report["baseline_present"])
        self.assertTrue(report["ok"], report["totals"])
        self.assertEqual(report["new_violations"], [])
        self.assertEqual(report["totals"]["baseline_stale"], 0)
        self.assertGreaterEqual(report["totals"]["raw_mm_sites"], 12)
        self.assertGreaterEqual(report["totals"]["dma_alloc_sites"], 77)
        baseline = json.loads(
            (ROOT / "tools" / "dma_allocation_baseline.json").read_text(
                encoding="utf-8"
            )
        )
        self.assertEqual(baseline["version"], 1)
        self.assertGreaterEqual(len(baseline["gaps"]), 90)
        for entry in baseline["gaps"][:3]:
            for key in ("file", "line", "fn", "kind", "symbol", "occurrence"):
                self.assertIn(key, entry)


if __name__ == "__main__":
    unittest.main()
