#!/usr/bin/env python3
"""Unit tests for the no-synthetic-hardware-events auditor.

Synthetic kernel-wddm fixtures cover the allowlisted display-only
software vsync, a timer/DPC path synthesizing DMA_COMPLETED (fail),
an MMIO-polling completion thread (hardware-sourced pass), an
unresolved interrupt type, DPC traces, baseline behaviour, and the
CLI. The real-repository class asserts the committed tree's three
notify sites classify with zero violations beyond the baseline.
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

from audit_synthetic_events import (  # noqa: E402
    audit_synthetic_events,
    main,
    write_baseline,
)


def write(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


DISPLAY_ONLY = """\
pub const INTERRUPT_DISPLAYONLY_VSYNC: u32 = 5;
unsafe extern "system" fn sync_notify(_context: Pvoid) -> u8 {
    let mut buf = [0u64; 32];
    buf[0] = u64::from(INTERRUPT_DISPLAYONLY_VSYNC);
    if let Some(notify) = ctx.dxgk_interface.dxgk_cb_notify_interrupt {
        unsafe { notify(ctx.dxgk_interface.device_handle, data) };
    }
    1
}
"""

TIMER_SYNTHETIC = """\
unsafe extern "system" fn timer_dpc(_dpc: Pvoid, _a: Pvoid, _b: Pvoid, _c: Pvoid) {
    let mut data = DxgkArgCbNotifyInterruptData { interrupt_type: 1 };
    if let Some(notify) = iface.dxgk_cb_notify_interrupt {
        unsafe { notify(iface.device_handle, &data) };
    }
}
"""

HARDWARE_SOURCED = """\
unsafe extern "system" fn hw_completion_poller(_ctx: Pvoid) {
    loop {
        let done = unsafe { core::ptr::read_volatile(sem_ptr) };
        if done != 0 {
            notify_dma_completed_sync(ctx, 7, 0, 0);
        }
        if stop.load(Ordering::Acquire) != 0 { break; }
    }
}
fn notify_dma_completed_sync(_ctx: u32, _f: u32, _n: u32, _e: u32) {
    let mut payload = Ctx { data: D { interrupt_type: 1 } };
    sync_exec(sync_notify_dma_completed, &mut payload);
}
unsafe extern "system" fn sync_notify_dma_completed(_c: Pvoid) -> u8 {
    if let Some(notify) = iface.dxgk_cb_notify_interrupt {
        unsafe { notify(iface.device_handle, &s.data) };
    }
    1
}
"""

UNKNOWN_TYPE = """\
unsafe extern "system" fn some_helper() -> u8 {
    if let Some(notify) = iface.dxgk_cb_notify_interrupt {
        unsafe { notify(iface.device_handle, data) };
    }
    1
}
"""

DPC_TRACE = """\
unsafe extern "system" fn dxgk_ddi_dpc_routine(_ctx: Pvoid) {
    if let Some(notify_dpc) = ctx.dxgk_interface.dxgk_cb_notify_dpc {
        unsafe { notify_dpc(ctx.dxgk_interface.device_handle) };
    }
}
"""


def make_root(base: Path) -> Path:
    write(base, "kernel-wddm/src/dxgk/kmdod/vsync.rs", DISPLAY_ONLY)
    write(base, "kernel-wddm/src/demo.rs", TIMER_SYNTHETIC)
    write(base, "kernel-wddm/src/poller.rs", HARDWARE_SOURCED)
    write(base, "kernel-wddm/src/unknown.rs", UNKNOWN_TYPE)
    write(base, "kernel-wddm/src/dpc.rs", DPC_TRACE)
    return base


def by_class(report) -> dict:
    return {s["classification"]: s for s in report["sites"]}


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = make_root(Path(self.tmp.name))
        self.baseline = self.root / "tools" / "synthetic_events_baseline.json"

    def audit(self):
        return audit_synthetic_events(self.root, self.baseline)

    def test_classification_of_all_four_kinds(self) -> None:
        report = self.audit()
        classes = by_class(report)
        self.assertIn("allowlisted_display_only", classes)
        self.assertIn("hardware_sourced", classes)
        self.assertIn("dpc_trace", classes)
        self.assertIn("unknown_type", classes)
        self.assertEqual(
            classes["allowlisted_display_only"]["interrupt_types"], [5]
        )
        self.assertEqual(classes["hardware_sourced"]["interrupt_types"], [1])
        self.assertTrue(classes["hardware_sourced"]["has_mmio_source"])

    def test_synthetic_and_unknown_are_violations(self) -> None:
        report = self.audit()
        self.assertFalse(report["ok"])
        kinds = sorted(v["kind"] for v in report["violations"])
        self.assertEqual(kinds, ["synthetic_event", "unknown_type_notify"])
        synthetic = [
            v for v in report["violations"] if v["kind"] == "synthetic_event"
        ][0]
        self.assertEqual(synthetic["fn"], "timer_dpc")
        self.assertEqual(synthetic["detail"], "DMA_COMPLETED")

    def test_baseline_covers_then_shrinks(self) -> None:
        first = self.audit()
        self.assertEqual(write_baseline(first, self.baseline), 2)
        covered = self.audit()
        self.assertTrue(covered["ok"], covered)
        self.assertEqual(covered["totals"]["baselined_violations"], 2)

        fixed = TIMER_SYNTHETIC.replace(
            "interrupt_type: 1", "interrupt_type: 9"
        )
        # Type 9 is still a hardware-event type; instead remove the
        # notify call entirely to shrink the baseline.
        write(
            self.root,
            "kernel-wddm/src/demo.rs",
            "unsafe extern \"system\" fn timer_dpc() {}\n",
        )
        write(
            self.root,
            "kernel-wddm/src/unknown.rs",
            "unsafe extern \"system\" fn some_helper() -> u8 { 1 }\n",
        )
        shrunk = self.audit()
        self.assertTrue(shrunk["ok"], shrunk)
        self.assertEqual(shrunk["totals"]["baseline_stale"], 2)
        self.assertEqual(shrunk["violations"], [])
        _ = fixed

    def test_cli_json_markdown_and_strict(self) -> None:
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(main(["--root", str(self.root), "--json"]), 0)
        parsed = json.loads(out.getvalue())
        self.assertEqual(parsed["totals"]["violations"], 2)

        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(main(["--root", str(self.root), "--strict"]), 1)

        md = self.root / "docs" / "SYNTHETIC_EVENTS_AUDIT.md"
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(
                main(["--root", str(self.root), "--markdown", str(md)]), 0
            )
        text = md.read_text(encoding="utf-8")
        self.assertIn(
            "generated by tools/audit_synthetic_events.py", text.splitlines()[0]
        )
        self.assertIn("allowlisted_display_only", text)


class RealRepoTests(unittest.TestCase):
    def test_real_repo_classifies_all_sites_clean(self) -> None:
        report = audit_synthetic_events(ROOT)
        self.assertTrue(report["baseline_present"])
        self.assertTrue(report["ok"], report["totals"])
        self.assertEqual(report["new_violations"], [])
        classes = {s["classification"] for s in report["sites"]}
        self.assertIn("allowlisted_display_only", classes)
        self.assertIn("hardware_sourced", classes)
        self.assertGreaterEqual(report["totals"]["sites"], 3)


if __name__ == "__main__":
    unittest.main()
