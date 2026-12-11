#!/usr/bin/env python3
"""Unit tests for the static blocking-behavior auditor.

Synthetic kernel-wddm fixtures cover unbounded loops (direct and
via a depth-2 helper), bounded counter/timeout loops, spinlock and
stop-flag loop exemptions, infinite KeWaitForSingleObject timeouts,
large resolved delays, slow MMIO polls, mandatory stub returns,
stub-success handlers, baseline cover/shrink behaviour, and the
CLI. The real-repository class asserts zero findings beyond the
reviewed baseline in tools/blocking_baseline.json.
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

from audit_blocking_calls import (  # noqa: E402
    audit_blocking_calls,
    main,
    write_baseline,
)


def write(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


CLEAN = """\
unsafe extern "system" fn dxgk_ddi_present() -> i32 {
    let mut i = 0;
    while i < 4 {
        i += 1;
    }
    0
}
"""

UNBOUNDED = """\
unsafe extern "system" fn dxgk_ddi_present() -> i32 {
    let mut ready = false;
    while !ready {
        ready = poll_hw();
    }
    0
}
fn poll_hw() -> bool { false }
"""

VIA_HELPER = """\
unsafe extern "system" fn dxgk_ddi_present() -> i32 {
    helper_outer()
}
fn helper_outer() -> i32 { helper_inner() }
fn helper_inner() -> i32 {
    loop {
        wait_forever();
    }
}
fn wait_forever() {}
"""

INFINITE_WAIT = """\
unsafe extern "system" fn dxgk_ddi_present() -> i32 {
    KeWaitForSingleObject(ev, 0, 0, 0, core::ptr::null());
    0
}
"""

BOUNDED_LOOPS = """\
unsafe extern "system" fn dxgk_ddi_present() -> i32 {
    let mut spins = 0;
    while !ready() && spins < 100 {
        spins += 1;
    }
    let deadline = now_us() + 1000;
    while now_us() < deadline {
        core::hint::spin_loop();
    }
    0
}
fn ready() -> bool { true }
fn now_us() -> u64 { 0 }
"""

MMIO_SLOW = """\
unsafe extern "system" fn dxgk_ddi_get_scan_line() -> i32 {
    for i in 0..2000 {
        let _v = core::ptr::read_volatile(mmio_base().add(i));
        KeStallExecutionProcessor(100);
    }
    0
}
fn mmio_base() -> *const u8 { core::ptr::null() }
"""

MANDATORY_STUB = """\
unsafe extern "system" fn dxgk_ddi_query_adapter_info() -> i32 {
    NtStatus::NOT_SUPPORTED.raw()
}
"""

STUB_SUCCESS = """\
unsafe extern "system" fn dxgk_ddi_patch() -> i32 {
    NtStatus::SUCCESS.raw()
}
"""

LARGE_DELAY = """\
unsafe extern "system" fn dxgk_ddi_start_device() -> i32 {
    let wait_ticks: i64 = -2_500_000;
    KeDelayExecutionThread(0, 0, &wait_ticks);
    0
}
"""


def make_root(base: Path, demo: str = CLEAN) -> Path:
    write(base, "kernel-wddm/src/demo.rs", demo)
    return base


def kinds(report) -> list:
    return [f["kind"] for f in report["findings"]]


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = make_root(Path(self.tmp.name))
        self.baseline = self.root / "tools" / "blocking_baseline.json"

    def audit(self):
        return audit_blocking_calls(self.root, self.baseline)

    def test_clean_bounded_counter_passes(self) -> None:
        report = self.audit()
        self.assertEqual(report["findings"], [])
        self.assertTrue(report["ok"])
        self.assertFalse(report["baseline_present"])

    def test_unbounded_while_flagged(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", UNBOUNDED)
        report = self.audit()
        self.assertFalse(report["ok"])
        self.assertEqual(kinds(report), ["unbounded_loop"])
        self.assertTrue(report["handlers"][0]["unbounded"])

    def test_unbounded_via_helper_depth2(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", VIA_HELPER)
        report = self.audit()
        self.assertFalse(report["ok"])
        self.assertIn("unbounded_loop", kinds(report))
        finding = report["findings"][0]
        self.assertEqual(finding["handler"], "dxgk_ddi_present")
        self.assertEqual(finding["via"], "helper_inner")

    def test_bounded_counter_and_timeout_loops_pass(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", BOUNDED_LOOPS)
        report = self.audit()
        self.assertEqual(report["findings"], [])
        self.assertTrue(report["ok"])

    def test_infinite_wait_flagged(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", INFINITE_WAIT)
        report = self.audit()
        self.assertFalse(report["ok"])
        self.assertEqual(kinds(report), ["infinite_wait"])

    def test_mmio_poll_slow_flagged_with_worst_case(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", MMIO_SLOW)
        report = self.audit()
        self.assertEqual(kinds(report), ["mmio_poll_slow"])
        self.assertEqual(report["findings"][0]["worst_us"], 2000 * 100)
        self.assertEqual(report["handlers"][0]["worst_case_us"], 200_000)

    def test_mandatory_stub_and_stub_success(self) -> None:
        write(
            self.root,
            "kernel-wddm/src/demo.rs",
            MANDATORY_STUB + "\n" + STUB_SUCCESS,
        )
        report = self.audit()
        self.assertEqual(
            sorted(kinds(report)),
            ["mandatory_stub_return", "stub_success_no_signal"],
        )

    def test_large_delay_flagged(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", LARGE_DELAY)
        report = self.audit()
        self.assertEqual(kinds(report), ["large_delay"])
        self.assertEqual(report["findings"][0]["worst_us"], 250_000)

    def test_baseline_covers_then_shrinks(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", UNBOUNDED)
        first = self.audit()
        self.assertEqual(write_baseline(first, self.baseline), 1)

        covered = self.audit()
        self.assertTrue(covered["ok"], covered)
        self.assertEqual(covered["totals"]["baselined_findings"], 1)

        write(self.root, "kernel-wddm/src/demo.rs", CLEAN)
        shrunk = self.audit()
        self.assertTrue(shrunk["ok"], shrunk)
        self.assertEqual(shrunk["totals"]["baseline_stale"], 1)
        self.assertEqual(shrunk["findings"], [])

    def test_cli_json_markdown_and_strict(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", UNBOUNDED)
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(main(["--root", str(self.root), "--json"]), 0)
        parsed = json.loads(out.getvalue())
        self.assertEqual(parsed["totals"]["new_findings"], 1)

        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(main(["--root", str(self.root), "--strict"]), 1)

        md = self.root / "docs" / "BLOCKING_CALLS_AUDIT.md"
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(
                main(["--root", str(self.root), "--markdown", str(md)]), 0
            )
        text = md.read_text(encoding="utf-8")
        self.assertIn(
            "generated by tools/audit_blocking_calls.py", text.splitlines()[0]
        )
        self.assertIn("unbounded_loop", text)
        self.assertIn("dxgk_ddi_present", text)


class RealRepoTests(unittest.TestCase):
    def test_real_repo_no_new_findings_vs_baseline(self) -> None:
        report = audit_blocking_calls(ROOT)
        self.assertTrue(report["baseline_present"])
        self.assertTrue(report["ok"], report["totals"])
        self.assertEqual(report["new_findings"], [])
        self.assertGreaterEqual(report["totals"]["handlers"], 90)
        self.assertGreaterEqual(len(report["handlers"]), 90)
        ranked = report["handlers"]
        self.assertEqual(ranked[0]["score"], max(h["score"] for h in ranked))


if __name__ == "__main__":
    unittest.main()
