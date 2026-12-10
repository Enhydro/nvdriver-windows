#!/usr/bin/env python3
"""Unit tests for the unified offline parity runner.

Covers the clean-room tracked-file checker, scorecard aggregation,
and a real ``--skip-cargo --json`` CLI invocation. The CLI test is
guarded by ``NVDRIVER_OFFLINE_PARITY_RUNNER=1``: when the runner
invokes the parity suite itself, this test skips instead of
recursing.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from run_offline_parity_checks import (  # noqa: E402
    PARITY_RUNNER_ENV,
    build_scorecard,
    find_forbidden_tracked_files,
    summarize_checks,
)

TOOL = ROOT / "tools" / "run_offline_parity_checks.py"


class CleanRoomTrackedFileTests(unittest.TestCase):
    def test_rejects_forbidden_extensions(self):
        paths = [
            "drivers/nvdriver_wddm.sys",
            "bin/tool.EXE",
            "libs/some.dll",
            "firmware/gsp_x.bin",
            "fw/blob.fw",
            "packaging/nvdriver_wddm.cat",
            "certs/test.pfx",
            "certs/test.pvk",
        ]
        self.assertEqual(find_forbidden_tracked_files(paths), paths)

    def test_accepts_clean_source_and_docs(self):
        paths = [
            "tools/check_inf_hygiene.py",
            "kernel-wddm/src/dxgk.rs",
            "src/nvidia/src/hardware.rs",
            "packaging/inf/nvdriver_wddm.inf",
            "docs/WDDM_STUB_INVENTORY.md",
            "Cargo.toml",
            "tests/parity/test_inf_hygiene.py",
        ]
        self.assertEqual(find_forbidden_tracked_files(paths), [])
        self.assertEqual(find_forbidden_tracked_files([]), [])


class ScorecardAggregationTests(unittest.TestCase):
    def test_all_pass_aggregates_ok(self):
        checks = [
            {"name": "a", "ok": True, "skipped": False},
            {"name": "b", "ok": True, "skipped": True},
        ]
        aggregate = summarize_checks(checks)
        self.assertTrue(aggregate["ok"])
        self.assertEqual(
            aggregate["summary"],
            {"total": 2, "passed": 1, "failed": 0, "skipped": 1},
        )
        scorecard = build_scorecard(checks)
        self.assertTrue(scorecard["ok"])
        self.assertEqual(scorecard["checks"], checks)

    def test_one_failure_aggregates_not_ok(self):
        checks = [
            {"name": "a", "ok": True, "skipped": False},
            {"name": "b", "ok": False, "skipped": False},
            {"name": "c", "ok": False, "skipped": True},
        ]
        aggregate = summarize_checks(checks)
        self.assertFalse(aggregate["ok"])
        self.assertEqual(
            aggregate["summary"],
            {"total": 3, "passed": 1, "failed": 1, "skipped": 1},
        )
        self.assertFalse(build_scorecard(checks)["ok"])

    def test_skipped_failure_does_not_fail_scorecard(self):
        checks = [{"name": "cargo", "ok": False, "skipped": True}]
        self.assertTrue(summarize_checks(checks)["ok"])


class RealCliInvocationTests(unittest.TestCase):
    def test_cli_skip_cargo_json_exits_zero_without_recursion(self):
        if os.environ.get(PARITY_RUNNER_ENV) == "1":
            self.skipTest("inside offline parity runner (recursion guard)")
        proc = subprocess.run(
            [sys.executable, str(TOOL), "--skip-cargo", "--json"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
            timeout=600,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout[-2000:] + proc.stderr)
        scorecard = json.loads(proc.stdout)
        self.assertTrue(scorecard["ok"], scorecard)
        names = {c["name"] for c in scorecard["checks"]}
        self.assertEqual(
            names,
            {
                "inf_hygiene",
                "wddm_stub_audit_pci_parity",
                "pe_gate_tests",
                "parity_tests",
                "clean_room_tracked_files",
                "cargo_test_workspace",
            },
        )
        cargo = next(c for c in scorecard["checks"] if c["name"] == "cargo_test_workspace")
        self.assertTrue(cargo["skipped"])


if __name__ == "__main__":
    unittest.main()
