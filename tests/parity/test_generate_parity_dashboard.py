#!/usr/bin/env python3
"""Unit tests for the unified offline parity dashboard generator.

Synthetic aggregated payloads exercise the pure aggregation/render
logic; real-repo CLI smoke tests use monotonic bounds only (counts
owned by concurrent cycles may legitimately grow).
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

from generate_parity_dashboard import (  # noqa: E402
    SECTION_NAMES,
    build_dashboard,
    make_section,
    render_markdown,
)

TOOL = ROOT / "tools" / "generate_parity_dashboard.py"


def synthetic_sections(fail_name=None):
    return [
        make_section(
            name, name != fail_name,
            f"{name} summary",
            details=[f"{name} detail line"],
            data={"example": 1},
        )
        for name in SECTION_NAMES
    ]


class SyntheticAggregationTests(unittest.TestCase):
    def test_all_pass_dashboard_overall_ok(self):
        report = build_dashboard(synthetic_sections())
        self.assertTrue(report["overall_ok"])
        self.assertTrue(report["ok"])
        self.assertEqual(report["summary"]["sections_failed"], 0)
        markdown = render_markdown(report)
        self.assertIn("**PASS**", markdown)
        for name in SECTION_NAMES:
            self.assertIn(f"## {name}", markdown)
            self.assertIn(f"| {name} | PASS |", markdown)

    def test_any_failing_section_flips_overall(self):
        report = build_dashboard(synthetic_sections(fail_name="Unlock Parity"))
        self.assertFalse(report["overall_ok"])
        self.assertEqual(report["summary"]["sections_failed"], 1)
        markdown = render_markdown(report)
        self.assertIn("| Unlock Parity | FAIL |", markdown)
        self.assertIn("Status: **FAIL**", markdown)

    def test_markdown_disclaimer_and_headers(self):
        markdown = render_markdown(build_dashboard(synthetic_sections()))
        self.assertIn("# Parity Status Dashboard", markdown)
        self.assertIn("`[A]`", markdown)
        self.assertIn("`[V]`", markdown)
        self.assertIn("`[VM]`", markdown)
        self.assertIn("`[H]`", markdown)
        self.assertIn("do not constitute", markdown)
        for name in SECTION_NAMES:
            self.assertIn(f"## {name}", markdown)


class RealRepoCliTests(unittest.TestCase):
    def run_cli(self, *args):
        return subprocess.run(
            [sys.executable, str(TOOL), *args],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
            timeout=300,
        )

    def test_cli_json_real_repo_overall_ok(self):
        proc = self.run_cli("--json")
        self.assertEqual(proc.returncode, 0, proc.stdout[-2000:] + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertTrue(report["overall_ok"])
        self.assertEqual(len(report["sections"]), len(SECTION_NAMES))
        self.assertEqual(
            {s["name"] for s in report["sections"]}, set(SECTION_NAMES)
        )
        # Monotonic bounds only: concurrent cycles may grow counts.
        by_name = {s["name"]: s for s in report["sections"]}
        self.assertGreaterEqual(by_name["Architecture & PCI Matrix"]["data"]["arch_count"], 11)
        self.assertGreaterEqual(by_name["Architecture & PCI Matrix"]["data"]["pci_matched"], 95)
        wiring = by_name["Model-to-KMD Wiring"]
        self.assertTrue(wiring["ok"], wiring)
        self.assertGreaterEqual(wiring["data"]["total_models"], 20)
        self.assertEqual(
            wiring["data"]["wired_count"]
            + wiring["data"]["partial_count"]
            + wiring["data"]["unwired_count"],
            wiring["data"]["total_models"],
        )
        self.assertIn("head_readback", wiring["data"]["active_models"])
        readiness = by_name["KMD Wiring Readiness"]
        self.assertTrue(readiness["ok"], readiness)
        self.assertGreaterEqual(readiness["data"]["total"], 34)
        self.assertEqual(
            readiness["data"]["ready_count"]
            + readiness["data"]["wdk_probe_count"]
            + readiness["data"]["hardware_gate_count"],
            readiness["data"]["total"],
        )
        self.assertEqual(readiness["data"]["unknown_count"], 0)
        self.assertEqual(readiness["data"]["missing_count"], 0)
        self.assertGreaterEqual(readiness["data"]["by_priority"]["P0"]["total"], 6)

    def test_cli_markdown_real_repo(self):
        proc = self.run_cli("--markdown")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("# Parity Status Dashboard", proc.stdout)
        self.assertIn("[VM]", proc.stdout)
        for name in SECTION_NAMES:
            self.assertIn(f"## {name}", proc.stdout)

    def test_cli_write_creates_and_updates_temp_file(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "nested" / "PARITY_STATUS.md"
            proc = self.run_cli("--write", str(out))
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            self.assertTrue(out.is_file())
            first = out.read_bytes()
            self.assertTrue(first.strip())
            self.assertIn(b"# Parity Status Dashboard", first)
            # Second write is deterministic and updates in place.
            proc = self.run_cli("--write", str(out))
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            self.assertEqual(out.read_bytes(), first)


if __name__ == "__main__":
    unittest.main()
