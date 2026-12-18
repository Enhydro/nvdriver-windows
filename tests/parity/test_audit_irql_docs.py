#!/usr/bin/env python3
"""Unit tests for the kernel-wddm IRQL documentation audit.

Synthetic ``kernel-wddm/src`` fixtures cover documented PASSIVE
handlers using pageable helpers (allowed), missing IRQL docs
(baselined vs new), DISPATCH_LEVEL handlers calling pageable
helpers, ISR/DPC pageable touches, module-level and body-start
IRQL comments, and baseline shrink behaviour. The real-repository
class asserts the committed tree has zero gaps beyond the reviewed
baseline in ``tools/irql_baseline.json``.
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

from audit_irql_docs import (  # noqa: E402
    audit_irql_docs,
    main,
    write_baseline,
)


def write(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


PASSIVE_OK = """\
//! Demo KMD file.

/// IRQL: PASSIVE_LEVEL (waits are allowed here).
unsafe extern "system" fn dxgk_ddi_demo_wait() -> i32 {
    let _ = KeWaitForSingleObject(0 as _, 0, 0, 0, 0 as _);
    0
}
"""

MISSING_DOC = """\
//! Demo KMD file.

unsafe extern "system" fn dxgk_ddi_demo_undocumented() -> i32 {
    0
}
"""

DISPATCH_BAD = """\
//! Demo KMD file.

/// IRQL: DISPATCH_LEVEL.
unsafe extern "system" fn dxgk_ddi_demo_dispatch() -> i32 {
    let _ = KeDelayExecutionThread(0, 0, 0 as _);
    0
}
"""

ISR_BAD = """\
//! Demo KMD file.

/// IRQL: DISPATCH_LEVEL.
unsafe extern "system" fn demo_interrupt_routine() -> i32 {
    let _ = ExAllocatePool2(POOL_FLAG_PAGED, 64, 0);
    0
}
"""

MODULE_LEVEL = """\
//! IRQL: PASSIVE_LEVEL for every DDI in this file.

unsafe extern "system" fn dxgk_ddi_demo_module() -> i32 {
    0
}
"""

BODY_START = """\
//! Demo KMD file.

unsafe extern "system" fn dxgk_ddi_demo_body() -> i32 {
    // IRQL: PASSIVE_LEVEL.
    0
}
"""


def make_root(base: Path, demo: str = PASSIVE_OK) -> Path:
    write(base, "kernel-wddm/src/demo.rs", demo)
    return base


def kinds(report) -> list:
    return [g["kind"] for g in report["gaps"]]


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = make_root(Path(self.tmp.name))

    def test_documented_passive_may_wait(self) -> None:
        report = audit_irql_docs(self.root, self.root / "tools" / "irql_baseline.json")
        self.assertEqual(report["gaps"], [])
        self.assertTrue(report["ok"])
        self.assertFalse(report["baseline_present"])

    def test_missing_doc_is_new_without_baseline(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", MISSING_DOC)
        report = audit_irql_docs(self.root, self.root / "tools" / "irql_baseline.json")
        self.assertFalse(report["ok"])
        self.assertEqual(kinds(report), ["missing_irql_doc"])
        self.assertEqual(report["totals"]["new_gaps"], 1)

    def test_baseline_covers_gap_and_shrinks(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", MISSING_DOC)
        baseline = self.root / "tools" / "irql_baseline.json"
        first = audit_irql_docs(self.root, baseline)
        self.assertEqual(write_baseline(first, baseline), 1)

        covered = audit_irql_docs(self.root, baseline)
        self.assertTrue(covered["ok"], covered)
        self.assertEqual(covered["totals"]["baselined_gaps"], 1)
        self.assertEqual(covered["totals"]["new_gaps"], 0)

        # Fixing the gap makes the baseline entry stale (shrinkable),
        # which is reported but does not fail the audit.
        write(self.root, "kernel-wddm/src/demo.rs", PASSIVE_OK)
        shrunk = audit_irql_docs(self.root, baseline)
        self.assertTrue(shrunk["ok"], shrunk)
        self.assertEqual(shrunk["totals"]["baseline_stale"], 1)
        self.assertEqual(shrunk["gaps"], [])

    def test_dispatch_level_paged_call_flagged(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", DISPATCH_BAD)
        report = audit_irql_docs(self.root, self.root / "tools" / "irql_baseline.json")
        self.assertEqual(kinds(report), ["paged_call_at_high_irql"])
        self.assertEqual(report["gaps"][0]["call"], "KeDelayExecutionThread")
        self.assertEqual(report["gaps"][0]["documented_irql"], "DISPATCH_LEVEL")

    def test_isr_paged_touch_flagged(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", ISR_BAD)
        report = audit_irql_docs(self.root, self.root / "tools" / "irql_baseline.json")
        self.assertEqual(kinds(report), ["isr_dpc_paged_touch"])
        self.assertEqual(report["gaps"][0]["call"], "POOL_FLAG_PAGED")

    def test_module_level_and_body_start_irql_accepted(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", MODULE_LEVEL)
        report = audit_irql_docs(self.root, self.root / "tools" / "irql_baseline.json")
        self.assertEqual(report["gaps"], [])

        write(self.root, "kernel-wddm/src/demo.rs", BODY_START)
        report = audit_irql_docs(self.root, self.root / "tools" / "irql_baseline.json")
        self.assertEqual(report["gaps"], [])

    def test_cli_json_markdown_and_strict(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", MISSING_DOC)
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(main(["--root", str(self.root), "--json"]), 0)
        parsed = json.loads(out.getvalue())
        self.assertEqual(parsed["totals"]["new_gaps"], 1)

        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(main(["--root", str(self.root), "--strict"]), 1)

        md = self.root / "docs" / "IRQL_AUDIT.md"
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(
                main(["--root", str(self.root), "--markdown", str(md)]), 0
            )
        text = md.read_text(encoding="utf-8")
        self.assertIn("generated by tools/audit_irql_docs.py", text.splitlines()[0])
        self.assertIn("dxgk_ddi_demo_undocumented", text)


class RealRepoTests(unittest.TestCase):
    def test_real_repo_no_new_gaps_vs_baseline(self) -> None:
        report = audit_irql_docs(ROOT)
        self.assertTrue(report["baseline_present"])
        self.assertTrue(report["ok"], report["totals"])
        self.assertEqual(report["new_gaps"], [])
        # Floor lowered 90 -> 89 in P-GLM-19/G6-8: dxgk_ddi_render
        # gained its PASSIVE_LEVEL IRQL doc, shrinking the gap set.
        # Floor lowered 89 -> 85 in the GLM G6-8/G6-9/CI2-3/R-1/R-2
        # chain: present_to_hw_queue, display_detect_control,
        # query_dependent_engine_group (+2) gained IRQL docs.
        # Floor lowered 85 -> 82 in TDR R1/R4: reset_engine,
        # reset_from_timeout, restart_from_timeout gained IRQL docs.
        # Floor lowered 82 -> 76 across the merged display WI-0 and TDR
        # R1-R6 lanes: dxgk_ddi_set_target_gamma gained its documented
        # PASSIVE_LEVEL refusal comment (and the adjacent adjusted-colorimetry
        # doc is seen by the audit's body-start window for the untouched
        # analog-copy neighbor), while preempt_command/hw_completion_poller
        # and the other TDR seats gained IRQL docs.
        # Floor lowered 76 -> 74 after the ESC F4/F9 CreateAllocation fix:
        # dxgk_ddi_create_allocation and dxgk_ddi_open_allocation gained
        # IRQL docs (irql_baseline shrink by 2).
        # Floor lowered 74 -> 73 on ESC+IMPL-2 composition: the IMPL-2
        # hw-queue signal fix documented one more seat (union shrink by 1).
        # Floor lowered 73 -> 72 in REFACTOR-1 lifecycle extraction:
        # dxgk_ddi_system_display_enable docs explicit IRQL; empty/short
        # lifecycle handlers got explicit comments so re-key stayed shrink.
        self.assertGreaterEqual(report["totals"]["gaps"], 72)
        self.assertGreaterEqual(report["totals"]["files_scanned"], 18)


if __name__ == "__main__":
    unittest.main()
