#!/usr/bin/env python3
"""Unit tests for the kernel stack-frame estimator.

Synthetic trees cover a clean small-frame pass, an oversized array
literal (FAIL class), a const-resolved array plus a size_of-proven
struct local (WARN class), a struct-return contribution, exclusion
of #[cfg(test)] code, baseline coverage/shrink behaviour, and the
CLI. The real-repository class asserts zero findings beyond the
reviewed baseline in tools/stack_frame_baseline.json.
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

from audit_kernel_stack_frames import (  # noqa: E402
    audit_kernel_stack_frames,
    main,
    write_baseline,
)


def write(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


CLEAN = """\
pub fn small() -> u32 {
    let a: u32 = 1;
    let buf = [0u8; 64];
    a + buf[0] as u32
}
"""

HUGE_ARRAY = """\
pub fn huge() {
    let mut buf = [0u8; 2048];
    buf[0] = 1;
}
"""

WARN_MIX = """\
const SCRATCH: usize = 512;
pub struct BigScratch { data: [u8; 300] }
const _: () = assert!(core::mem::size_of::<BigScratch>() == 300);

#[inline(never)]
pub fn warn_mix() {
    let mut a = [0u8; SCRATCH];
    let b: BigScratch = BigScratch { data: [0; 300] };
    a[0] = b.data[0];
}
"""

STRUCT_RETURN = """\
pub struct BigReturn { data: [u8; 900] }
const _: () = assert!(core::mem::size_of::<BigReturn>() == 900);

pub fn make_big() -> BigReturn {
    BigReturn { data: [0; 900] }
}
"""

TEST_ONLY_BIG = """\
pub fn small() -> u32 { 7 }

#[cfg(test)]
mod tests {
    pub fn huge_in_test() {
        let mut buf = [0u8; 4096];
        buf[0] = 1;
    }
}
"""


CROSS_FILE_CONST = """\
pub const RETAINED_BYTES: usize = 800;
"""

CROSS_FILE_USE = """\
pub fn snapshot() {
    let mut buf = [0u8; crate::defs::RETAINED_BYTES];
    let _ = &mut buf;
}
"""

FIELD_ASSIGN_CTOR = """\
pub struct BigList { data: [u8; 1560] }
const _: () = assert!(core::mem::size_of::<BigList>() == 1560);
impl BigList {
    pub fn new() -> Self { Self { data: [0; 1560] } }
}
pub struct Holder { pub list: BigList }
impl Holder {
    pub fn init(&mut self) {
        self.list = BigList::new();
    }
}
"""

INLINE_CALLEE = """\
pub fn big_callee() {
    let buf = [0u8; 700];
    let _ = &buf;
}

pub fn big_caller() {
    let frame = [0u8; 400];
    big_callee();
    let _ = &frame;
}
"""

INLINE_CALLEE_BLOCKED = """\
#[inline(never)]
pub fn big_callee() {
    let buf = [0u8; 700];
    let _ = &buf;
}

pub fn big_caller() {
    let frame = [0u8; 400];
    big_callee();
    let _ = &frame;
}
"""


def make_root(base: Path, src: str = CLEAN) -> Path:
    write(base, "kernel-wddm/src/demo.rs", src)
    return base


def by_fn(report) -> dict:
    return {f["fn"]: f for f in report["findings"]}


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = make_root(Path(self.tmp.name))
        self.baseline = self.root / "tools" / "stack_frame_baseline.json"

    def audit(self):
        return audit_kernel_stack_frames(self.root, self.baseline)

    def test_clean_small_frames_pass(self) -> None:
        report = self.audit()
        self.assertEqual(report["findings"], [])
        self.assertTrue(report["ok"])
        self.assertFalse(report["baseline_present"])

    def test_huge_array_is_over_1024(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", HUGE_ARRAY)
        report = self.audit()
        self.assertFalse(report["ok"])
        finding = by_fn(report)["huge"]
        self.assertEqual(finding["kind"], "over_1024")
        self.assertGreaterEqual(finding["estimate_bytes"], 2048)
        self.assertIn("buf:2048", finding["contributors"])

    def test_warn_mix_const_and_size_of_table(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", WARN_MIX)
        report = self.audit()
        finding = by_fn(report)["warn_mix"]
        self.assertEqual(finding["kind"], "over_768")
        self.assertEqual(finding["estimate_bytes"], 812)
        self.assertTrue(finding["inline_never"])

    def test_cross_file_const_array_is_resolved(self) -> None:
        write(self.root, "kernel-wddm/src/defs.rs", CROSS_FILE_CONST)
        write(self.root, "kernel-wddm/src/demo.rs", CROSS_FILE_USE)
        report = self.audit()
        finding = by_fn(report)["snapshot"]
        self.assertEqual(finding["kind"], "over_768")
        self.assertIn("buf:800", finding["contributors"])

    def test_field_assignment_constructor_temp_is_charged(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", FIELD_ASSIGN_CTOR)
        report = self.audit()
        finding = by_fn(report)["init"]
        self.assertEqual(finding["kind"], "over_1024")
        self.assertIn("field_assign:1560", finding["contributors"])

    def test_inlined_callee_frame_is_propagated_to_kernel_caller(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", INLINE_CALLEE)
        report = self.audit()
        finding = by_fn(report)["big_caller"]
        self.assertEqual(finding["kind"], "over_1024")
        self.assertIn("inline:big_callee:700", finding["contributors"])
        self.assertNotIn("big_callee", by_fn(report))

    def test_inline_never_blocks_callee_propagation(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", INLINE_CALLEE_BLOCKED)
        report = self.audit()
        self.assertEqual(report["findings"], [])
        self.assertTrue(report["ok"])

    def test_struct_return_counts(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", STRUCT_RETURN)
        report = self.audit()
        finding = by_fn(report)["make_big"]
        self.assertEqual(finding["kind"], "over_768")
        self.assertEqual(finding["estimate_bytes"], 900)

    def test_test_only_big_frame_excluded(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", TEST_ONLY_BIG)
        report = self.audit()
        self.assertEqual(report["findings"], [])
        self.assertTrue(report["ok"])

    def test_baseline_covers_then_shrinks(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", HUGE_ARRAY)
        first = self.audit()
        self.assertEqual(write_baseline(first, self.baseline), 1)

        covered = self.audit()
        self.assertTrue(covered["ok"], covered)
        self.assertEqual(covered["totals"]["baselined_findings"], 1)
        self.assertEqual(covered["totals"]["new_findings"], 0)

        write(self.root, "kernel-wddm/src/demo.rs", CLEAN)
        shrunk = self.audit()
        self.assertTrue(shrunk["ok"], shrunk)
        self.assertEqual(shrunk["totals"]["baseline_stale"], 1)
        self.assertEqual(shrunk["findings"], [])

    def test_cli_json_markdown_and_strict(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", HUGE_ARRAY)
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(main(["--root", str(self.root), "--json"]), 0)
        parsed = json.loads(out.getvalue())
        self.assertEqual(parsed["totals"]["new_findings"], 1)

        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(main(["--root", str(self.root), "--strict"]), 1)

        md = self.root / "docs" / "KERNEL_STACK_FRAMES.md"
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(
                main(["--root", str(self.root), "--markdown", str(md)]), 0
            )
        text = md.read_text(encoding="utf-8")
        self.assertIn(
            "generated by tools/audit_kernel_stack_frames.py",
            text.splitlines()[0],
        )
        self.assertIn("over_1024", text)
        self.assertIn("huge", text)


class RealRepoTests(unittest.TestCase):
    def test_real_repo_no_new_findings_vs_baseline(self) -> None:
        report = audit_kernel_stack_frames(ROOT)
        self.assertTrue(report["baseline_present"])
        self.assertTrue(report["ok"], report["totals"])
        self.assertEqual(report["new_findings"], [])
        self.assertGreaterEqual(report["totals"]["files_scanned"], 100)


if __name__ == "__main__":
    unittest.main()
