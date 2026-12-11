#!/usr/bin/env python3
"""Unit tests for the DDI-to-model readiness matrix auditor.

Synthetic trees cover every classification (READY_TO_WIRE via a
clean tested model, NEEDS_WDK_PROBE via a doc-required WDK probe,
NEEDS_HARDWARE_GATE via the interrupt routine, NEEDS_WDK_PROBE via
no mapped model), the six key partial DDIs, determinism and the CLI.
The real-repository sanity class asserts the committed checklist is
fully mapped (>= 34 rows, zero unknown handlers).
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

from audit_kmd_readiness import (  # noqa: E402
    KEY_PARTIAL_HANDLERS,
    STATUSES,
    audit_kmd_readiness,
    main,
    parse_checklist,
    render_markdown,
)

CHECKLIST = """\
# Checklist

| Handler | Location | Class | Priority | Burn-down note |
|---|---|---|---|---|
| `dxgk_ddi_query_child_relations` | `kernel-wddm/src/dxgk.rs:10` | logging_or_partial | P0 | log-only |
| `dxgk_ddi_render` | `kernel-wddm/src/dxgk.rs:20` | logging_or_partial | P1 | log-only |
| `dxgk_ddi_interrupt_routine` | `kernel-wddm/src/dxgk.rs:30` | logging_or_partial | P1 | counts only |
| `dxgk_ddi_set_palette` | `kernel-wddm/src/dxgk.rs:40` | trivial_noop | P2 | no-op |
| `dxgk_ddi_mystery_handler` | `kernel-wddm/src/dxgk.rs:50` | trivial_noop | P2 | no-op |
| Priority | Count |
|---|---:|
| P0 | 6 |
"""

DXGK = """\
unsafe extern "system" fn dxgk_ddi_query_child_relations() {}
unsafe extern "system" fn dxgk_ddi_render() {}
unsafe extern "system" fn dxgk_ddi_interrupt_routine() {}
unsafe extern "system" fn dxgk_ddi_set_palette() {}
unsafe extern "system" fn dxgk_ddi_mystery_handler() {}
unsafe extern "system" fn dxgk_ddi_query_adapter_info() {}
unsafe extern "system" fn dxgk_ddi_present() {}
unsafe extern "system" fn dxgk_ddi_submit_command() {}
unsafe extern "system" fn dxgk_ddi_build_paging_buffer() {}
unsafe extern "system" fn dxgk_ddi_set_power_state() {}
unsafe extern "system" fn dxgk_ddi_stop_device() {}
"""


def write(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def synthetic_root(base: Path) -> Path:
    write(base, "docs/PARITY_CHECKLIST.md", CHECKLIST)
    write(base, "kernel-wddm/src/dxgk.rs", DXGK)
    write(base, "src/nvidia/src/lib.rs", "pub mod child_model;\n")
    write(
        base,
        "src/nvidia/src/child_model.rs",
        "pub fn decide() {}\n"
        "#[cfg(test)]\nmod tests { #[test] fn t() {} }\n",
    )
    write(base, "docs/CHILD_MODEL.md", "# Child model\n\nVerified encodings only.\n")
    write(
        base,
        "src/nvidia/src/present_model.rs",
        "pub fn decide() {}\n"
        "#[cfg(test)]\nmod tests { #[test] fn t() {} }\n",
    )
    write(
        base,
        "docs/PRESENT_MODEL.md",
        "# Present model\n\nExact byte offsets need the WDK probe.\n",
    )
    write(
        base,
        "src/nvidia/src/telemetry.rs",
        "pub fn fill() {}\n"
        "#[cfg(test)]\nmod tests { #[test] fn t() {} }\n",
    )
    return base


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = synthetic_root(Path(self.tmp.name))
        self.report = audit_kmd_readiness(self.root)
        self.items = {i["handler"]: i for i in self.report["items"]}

    def test_checklist_parsing_skips_non_handler_rows(self) -> None:
        rows = parse_checklist(CHECKLIST)
        self.assertEqual(len(rows), 5)
        self.assertEqual(rows[0]["priority"], "P0")

    def test_classification_trio_and_unknown(self) -> None:
        ready = self.items["dxgk_ddi_query_child_relations"]
        self.assertEqual(ready["status"], "READY_TO_WIRE")
        self.assertFalse(ready["unknown"])
        self.assertEqual(ready["dxgk_line"], 1)

        probe = self.items["dxgk_ddi_render"]
        self.assertEqual(probe["status"], "NEEDS_WDK_PROBE")
        self.assertIn("WDK probe", probe["reason"])

        gated = self.items["dxgk_ddi_interrupt_routine"]
        self.assertEqual(gated["status"], "NEEDS_HARDWARE_GATE")

        unmapped = self.items["dxgk_ddi_set_palette"]
        self.assertEqual(unmapped["status"], "NEEDS_WDK_PROBE")
        self.assertFalse(unmapped["unknown"])
        self.assertEqual(unmapped["models"], [])

        unknown = self.items["dxgk_ddi_mystery_handler"]
        self.assertTrue(unknown["unknown"])
        self.assertIn("dxgk_ddi_mystery_handler", self.report["unknown_handlers"])

    def test_key_partials_always_included(self) -> None:
        for handler in KEY_PARTIAL_HANDLERS:
            self.assertIn(handler, self.items)
            self.assertEqual(self.items[handler]["scope"], "key_partial")
        self.assertEqual(self.report["totals"]["items"], 5 + len(KEY_PARTIAL_HANDLERS))
        self.assertEqual(
            sum(self.report["totals"][s] for s in STATUSES),
            self.report["totals"]["items"],
        )

    def test_deterministic_markdown_and_cli(self) -> None:
        again = audit_kmd_readiness(self.root)
        self.assertEqual(
            json.dumps(self.report, sort_keys=True),
            json.dumps(again, sort_keys=True),
        )
        markdown = render_markdown(self.report)
        self.assertIn(
            "generated by tools/audit_kmd_readiness.py",
            "\n".join(markdown.splitlines()[:3]),
        )
        self.assertIn("kernel-wddm/src/dxgk.rs:1", markdown)

        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(main(["--root", str(self.root), "--json"]), 0)
        self.assertEqual(json.loads(out.getvalue())["totals"]["items"], 11)

        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(main(["--root", str(self.root), "--strict"]), 1)

        md_path = self.root / "docs" / "KMD_WIRING_READINESS.md"
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(
                main(["--root", str(self.root), "--markdown", str(md_path)]), 0
            )
        self.assertTrue(md_path.is_file())


class RealRepoSanityTests(unittest.TestCase):
    def test_real_repo_checklist_fully_mapped(self) -> None:
        report = audit_kmd_readiness(ROOT)
        self.assertTrue(report["ok"], report)
        self.assertEqual(report["unknown_handlers"], [])
        self.assertEqual(report["missing_in_dxgk"], [])
        checklist_items = [
            i for i in report["items"] if i["scope"] == "checklist"
        ]
        self.assertGreaterEqual(len(checklist_items), 34)
        for handler in KEY_PARTIAL_HANDLERS:
            self.assertIn(handler, {i["handler"] for i in report["items"]})
        for item in report["items"]:
            self.assertIn(item["status"], STATUSES)
            self.assertIsNotNone(item["dxgk_location"])
            if item["status"] == "READY_TO_WIRE":
                self.assertTrue(item["model_info"])
                self.assertTrue(item["model_info"][0]["exists"])
                self.assertTrue(item["model_info"][0]["has_tests"])

    def test_real_repo_deterministic(self) -> None:
        first = json.dumps(audit_kmd_readiness(ROOT), sort_keys=True)
        second = json.dumps(audit_kmd_readiness(ROOT), sort_keys=True)
        self.assertEqual(first, second)


if __name__ == "__main__":
    unittest.main()
