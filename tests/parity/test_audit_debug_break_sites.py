#!/usr/bin/env python3
"""Unit tests for the debug-break & halt-hazard auditor.

Synthetic fixtures cover a reachable DbgBreakPoint in a DDI (the
poll-12 shape: debugger-present check + poll counter gates), an
unreachable break in dead code, the by-design panic-handler
KeBugCheckEx, an ungated KeBugCheck call, DISPATCH-level DbgPrint,
vmrun kd break-in templates (and journalctl -b false-positive
control), baseline cover/shrink behaviour, and the CLI. The
real-repository class asserts the zero baseline after the QAI
poll-12 break site was removed (D20/7bab756, baseline zeroed in
6693df1): no violations, no stale baseline entries, and no
``debug_break`` sites at all.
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

from audit_debug_break_sites import (  # noqa: E402
    audit_debug_break_sites,
    main,
    write_baseline,
)

BREAK_SITE = """\
unsafe extern "system" fn dxgk_ddi_query_adapter_info() -> i32 {
    static POLLS: AtomicU32 = AtomicU32::new(0);
    let n = POLLS.fetch_add(1, Ordering::Relaxed);
    if n == 12 && unsafe { crate::nt::KdRefreshDebuggerNotPresent() } == 0 {
        unsafe { crate::nt::DbgBreakPoint() };
    }
    0
}
"""

UNREACHABLE_BREAK = """\
fn dead_code() {
    unsafe { crate::nt::DbgBreakPoint() };
}
unsafe extern "system" fn dxgk_ddi_present() -> i32 {
    0
}
"""

PANIC_AND_BUGCHECK = """\
fn kernel_panic(info: &PanicInfo) -> ! {
    unsafe { KeBugCheckEx(NVWIN_PANIC_BUGCHECK, 0, 0, 0, 0) }
}
pub fn fatal_path() {
    unsafe { KeBugCheckEx(0xDEAD, 0, 0, 0, 0) };
}
"""

HIGH_IRQL_PRINT = """\
/// IRQL: DISPATCH_LEVEL.
unsafe extern "system" fn dxgk_ddi_control_interrupt() {
    DbgPrintEx(1, 0, c"tick\\n");
}
"""

VMRUN_BAD = """\
# kd helper
KD_CMD = ".break"
MONITOR = "inject-nmi 0"
"""

VMRUN_CLEAN = """\
OUT = ["journalctl", "-k", "-b", "--no-pager"]
NOTE = "no break-ins are issued"
"""


def write(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def make_root(base: Path) -> Path:
    write(base, "kernel-wddm/src/demo.rs", BREAK_SITE)
    return base


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = make_root(Path(self.tmp.name))
        self.baseline = self.root / "tools" / "debug_break_baseline.json"

    def audit(self):
        return audit_debug_break_sites(self.root, self.baseline)

    def test_reachable_break_flagged_with_gates(self) -> None:
        report = self.audit()
        self.assertFalse(report["ok"])
        self.assertEqual(len(report["violations"]), 1)
        violation = report["violations"][0]
        self.assertEqual(violation["kind"], "debug_break")
        self.assertEqual(violation["fn"], "dxgk_ddi_query_adapter_info")
        site = report["sites"][0]
        self.assertTrue(site["reachable_from_ddi"])
        self.assertIn("debugger-present-check", site["gates"])
        self.assertIn("poll-counter", site["gates"])

    def test_unreachable_break_not_violation(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", UNREACHABLE_BREAK)
        report = self.audit()
        self.assertEqual(report["violations"], [])
        self.assertTrue(report["ok"])
        self.assertEqual(report["sites"][0]["verdict"], "unreachable_break_emission")

    def test_panic_handler_classified_ungated_bugcheck_flagged(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", PANIC_AND_BUGCHECK)
        report = self.audit()
        kinds = [v["kind"] for v in report["violations"]]
        self.assertEqual(kinds, ["bugcheck_call"])
        verdicts = {s["verdict"] for s in report["sites"]}
        self.assertIn("by_design_panic_handler", verdicts)

    def test_high_irql_dbgprint_flagged(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", HIGH_IRQL_PRINT)
        report = self.audit()
        self.assertEqual(
            [v["kind"] for v in report["violations"]], ["dbgprint_high_irql"]
        )
        self.assertEqual(report["sites"][0]["irql"], "DISPATCH_LEVEL")

    def test_vmrun_breakin_template_flagged_journalctl_ok(self) -> None:
        write(self.root, "tools/vmrun/bad.py", VMRUN_BAD)
        write(self.root, "tools/vmrun/clean.py", VMRUN_CLEAN)
        report = self.audit()
        kinds = [v["kind"] for v in report["violations"]]
        # .break line (kd context via KD_CMD name) + inject-nmi line.
        self.assertGreaterEqual(kinds.count("kd_breakin_template"), 1)
        self.assertTrue(
            all(
                "journalctl" not in v["text"]
                for v in report["violations"]
            )
        )

    def test_baseline_covers_then_shrinks(self) -> None:
        first = self.audit()
        self.assertEqual(write_baseline(first, self.baseline), 1)
        covered = self.audit()
        self.assertTrue(covered["ok"], covered)

        write(
            self.root,
            "kernel-wddm/src/demo.rs",
            "unsafe extern \"system\" fn dxgk_ddi_query_adapter_info() -> i32 { 0 }\n",
        )
        shrunk = self.audit()
        self.assertTrue(shrunk["ok"], shrunk)
        self.assertEqual(shrunk["totals"]["baseline_stale"], 1)
        self.assertEqual(shrunk["violations"], [])

    def test_cli_json_markdown_and_strict(self) -> None:
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(main(["--root", str(self.root), "--json"]), 0)
        parsed = json.loads(out.getvalue())
        self.assertEqual(parsed["totals"]["new_violations"], 1)

        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(main(["--root", str(self.root), "--strict"]), 1)

        md = self.root / "docs" / "DEBUG_BREAK_AUDIT.md"
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(
                main(["--root", str(self.root), "--markdown", str(md)]), 0
            )
        text = md.read_text(encoding="utf-8")
        self.assertIn(
            "generated by tools/audit_debug_break_sites.py", text.splitlines()[0]
        )
        self.assertIn("debug_break", text)


class RealRepoTests(unittest.TestCase):
    def test_real_repo_no_break_site_baseline_zero(self) -> None:
        report = audit_debug_break_sites(ROOT)
        self.assertTrue(report["baseline_present"])
        self.assertTrue(report["ok"], report["totals"])
        self.assertEqual(report["new_violations"], [])
        self.assertEqual(report["violations"], [])
        self.assertEqual(report["totals"]["violations"], 0)
        self.assertEqual(report["totals"]["baselined_violations"], 0)
        self.assertEqual(report["totals"]["baseline_stale"], 0)
        self.assertEqual(
            [s for s in report["sites"] if s["kind"] == "debug_break"], []
        )


if __name__ == "__main__":
    unittest.main()
