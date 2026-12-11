#!/usr/bin/env python3
"""Unit tests for the klog pressure auditor.

Synthetic kernel-wddm fixtures cover cadence classification
(init-once / per-DDI-call / per-poll / per-mouse-move / vsync tick /
loop-body), guard recognition (record_if_changed, fetch_add budgets,
NOISY intrinsic caps), hot-unguarded and unbounded-loop violations,
baseline cover/shrink behaviour, and the CLI. The real-repository
class asserts zero violations beyond the reviewed baseline.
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

from audit_klog_budget import (  # noqa: E402
    audit_klog_budget,
    main,
    write_baseline,
)

KLOG_RS = """\
pub fn record(tag: &[u8], a: u64, b: u64, c: u64, d: u64) {}
const NOISY: [&[u8]; 1] = [b"ChattyTag"];
"""


def write(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def make_root(base: Path, demo: str) -> Path:
    write(base, "kernel-wddm/src/klog.rs", KLOG_RS)
    write(base, "kernel-wddm/src/demo.rs", demo)
    return base


def sites_by_tag(report) -> dict:
    return {s["tag"]: s for s in report["sites"]}


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = make_root(Path(self.tmp.name), "")
        self.baseline = self.root / "tools" / "klog_budget_baseline.json"

    def audit(self):
        return audit_klog_budget(self.root, self.baseline)

    def test_hot_pointer_move_unguarded_fails(self) -> None:
        write(
            self.root,
            "kernel-wddm/src/demo.rs",
            "unsafe extern \"system\" fn dxgk_ddi_set_pointer_position() {\n"
            "    klog::record(b\"Mouse\", x, y, 0, 0);\n"
            "}\n",
        )
        report = self.audit()
        self.assertFalse(report["ok"])
        self.assertEqual(len(report["violations"]), 1)
        violation = report["violations"][0]
        self.assertEqual(violation["kind"], "hot_unguarded")
        self.assertEqual(violation["cadence"], "per-mouse-move")
        self.assertEqual(violation["tag"], "Mouse")

    def test_record_if_changed_and_budget_guard_pass(self) -> None:
        write(
            self.root,
            "kernel-wddm/src/demo.rs",
            "unsafe extern \"system\" fn dxgk_ddi_set_pointer_position() {\n"
            "    record_if_changed(b\"Mouse\", x, y, 0, 0);\n"
            "}\n"
            "unsafe extern \"system\" fn dxgk_ddi_get_scan_line() {\n"
            "    static SCAN_CNT: AtomicU32 = AtomicU32::new(0);\n"
            "    if SCAN_CNT.fetch_add(1, Ordering::Relaxed) >= 8 { return; }\n"
            "    klog::record(b\"Scan\", 0, 0, 0, 0);\n"
            "}\n",
        )
        report = self.audit()
        self.assertEqual(report["violations"], [])
        self.assertTrue(report["ok"])
        self.assertTrue(all(s["guarded"] for s in report["sites"]))

    def test_noisy_tag_intrinsic_cap_passes(self) -> None:
        write(
            self.root,
            "kernel-wddm/src/demo.rs",
            "unsafe extern \"system\" fn dxgk_ddi_control_interrupt() {\n"
            "    klog::record(b\"ChattyTag\", 0, 0, 0, 0);\n"
            "}\n",
        )
        report = self.audit()
        self.assertEqual(report["violations"], [])
        self.assertTrue(sites_by_tag(report)["ChattyTag"]["guarded"])

    def test_unbounded_loop_unguarded_fails_bounded_passes(self) -> None:
        write(
            self.root,
            "kernel-wddm/src/demo.rs",
            "pub fn poll_loop(items: &[u32]) {\n"
            "    while !items.is_empty() {\n"
            "        klog::record(b\"Spin\", 0, 0, 0, 0);\n"
            "        break;\n"
            "    }\n"
            "    for i in 0..4 {\n"
            "        klog::record(b\"Bounded\", i, 0, 0, 0);\n"
            "    }\n"
            "}\n",
        )
        report = self.audit()
        self.assertFalse(report["ok"])
        self.assertEqual([v["tag"] for v in report["violations"]], ["Spin"])
        self.assertEqual(report["violations"][0]["kind"], "loop_unguarded")
        self.assertEqual(report["violations"][0]["cadence"], "loop-body")
        bounded = sites_by_tag(report)["Bounded"]
        self.assertEqual(bounded["cadence"], "loop-body")
        self.assertFalse(bounded["in_unbounded_loop"])

    def test_cadence_classification(self) -> None:
        write(
            self.root,
            "kernel-wddm/src/demo.rs",
            "pub fn driver_entry() {\n"
            "    klog::record(b\"Boot\", 0, 0, 0, 0);\n"
            "}\n"
            "unsafe extern \"system\" fn dxgk_ddi_query_adapter_info() {\n"
            "    record_if_changed(b\"Qai\", 0, 0, 0, 0);\n"
            "}\n"
            "unsafe extern \"system\" fn timer_dpc() {\n"
            "    record_if_changed(b\"Tick\", 0, 0, 0, 0);\n"
            "}\n"
            "unsafe extern \"system\" fn dxgk_ddi_render() {\n"
            "    record_if_changed(b\"Rend\", 0, 0, 0, 0);\n"
            "}\n",
        )
        report = self.audit()
        self.assertEqual(report["violations"], [])
        by_tag = sites_by_tag(report)
        self.assertEqual(by_tag["Boot"]["cadence"], "init-once")
        self.assertEqual(by_tag["Qai"]["cadence"], "per-poll")
        self.assertEqual(by_tag["Tick"]["cadence"], "per-vsync-tick")
        self.assertEqual(by_tag["Rend"]["cadence"], "per-DDI-call")

    def test_baseline_covers_then_shrinks(self) -> None:
        write(
            self.root,
            "kernel-wddm/src/demo.rs",
            "unsafe extern \"system\" fn dxgk_ddi_set_pointer_position() {\n"
            "    klog::record(b\"Mouse\", x, y, 0, 0);\n"
            "}\n",
        )
        first = self.audit()
        self.assertEqual(write_baseline(first, self.baseline), 1)

        covered = self.audit()
        self.assertTrue(covered["ok"], covered)
        self.assertEqual(covered["totals"]["baselined_violations"], 1)

        write(
            self.root,
            "kernel-wddm/src/demo.rs",
            "unsafe extern \"system\" fn dxgk_ddi_set_pointer_position() {\n"
            "    record_if_changed(b\"Mouse\", x, y, 0, 0);\n"
            "}\n",
        )
        shrunk = self.audit()
        self.assertTrue(shrunk["ok"], shrunk)
        self.assertEqual(shrunk["totals"]["baseline_stale"], 1)
        self.assertEqual(shrunk["violations"], [])

    def test_cli_json_markdown_and_strict(self) -> None:
        write(
            self.root,
            "kernel-wddm/src/demo.rs",
            "unsafe extern \"system\" fn dxgk_ddi_set_pointer_position() {\n"
            "    klog::record(b\"Mouse\", x, y, 0, 0);\n"
            "}\n",
        )
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(main(["--root", str(self.root), "--json"]), 0)
        parsed = json.loads(out.getvalue())
        self.assertEqual(parsed["totals"]["new_violations"], 1)

        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(main(["--root", str(self.root), "--strict"]), 1)

        md = self.root / "docs" / "KLOG_BUDGET.md"
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(
                main(["--root", str(self.root), "--markdown", str(md)]), 0
            )
        text = md.read_text(encoding="utf-8")
        self.assertIn("generated by tools/audit_klog_budget.py", text.splitlines()[0])
        self.assertIn("hot_unguarded", text)


class RealRepoTests(unittest.TestCase):
    def test_real_repo_no_new_violations_vs_baseline(self) -> None:
        report = audit_klog_budget(ROOT)
        self.assertTrue(report["baseline_present"])
        self.assertTrue(report["ok"], report["totals"])
        self.assertEqual(report["new_violations"], [])
        self.assertGreaterEqual(report["totals"]["sites"], 400)
        self.assertGreaterEqual(report["totals"]["files_scanned"], 15)


if __name__ == "__main__":
    unittest.main()
