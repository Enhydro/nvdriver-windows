#!/usr/bin/env python3
"""Unit tests for the pre-VM-run checklist generator.

Synthetic fixture docs mirror the real table layouts
(VIDPN top table, MONITOR_DISCOVERY §4 table, EVO first-pixels
gates table); the real-repo test asserts the derived ID set and
spot-checks extracted tags/criteria.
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

from gen_vm_run_checklist import (  # noqa: E402
    build_checklist,
    find_change,
    list_change_ids,
)

TOOL = ROOT / "tools" / "gen_vm_run_checklist.py"


def write_file(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def make_tree(root: Path) -> None:
    write_file(
        root,
        "docs/VIDPN_STUB_FIXES.md",
        "# VidPN stub fixes\n\n"
        "| Apply order | Defect | Risk | New tag |\n"
        "|---|---|---|---|\n"
        "| 1 | (4) Stale comment | Low. Bytes stay identical. | `KdAlpha` |\n"
        "| 2 | (5) Timing ignored | Medium. Probe first. | `KdBeta` |\n",
    )
    write_file(
        root,
        "docs/MONITOR_DISCOVERY_REA.md",
        "# Monitor discovery\n\n"
        "## 1. Call order\n\n"
        "| Step | Thing |\n|---|---|\n| 1 | `IgnoreMe` |\n\n"
        "## 4. One change per build\n\n"
        "| Order and risk | One change | Confirm or stop |\n"
        "|---|---|---|\n"
        "| 1. Low | Grep headers. `EdServe(uid, n)` tracing. | "
        "Confirm base block present or stop. |\n"
        "| 2. High | Only if needed. `KdNoMon` observed. | "
        "Stop on any regression. |\n",
    )
    write_file(
        root,
        "docs/EVO_CHANNEL_ALLOC_REA.md",
        "# EVO channel allocation\n\n"
        "## 1. Ordered allocation contract\n\n"
        "| Order | Reference |\n|---|---|\n| 1 | `NotAGate` |\n\n"
        "## 3. First pixels gates for Claude\n\n"
        "| Step | One change or proof | VM success criterion |\n"
        "|---|---|---|\n"
        "| 1 | Verify class selection. Proposed `EvoClasses`. | "
        "Root control succeeds. |\n"
        "| 2 | Register buffers. Proposed `EvoAlloc` and `EvoKick`. | "
        "Allocations return RM zero. |\n",
    )


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        make_tree(self.root)

    def test_list_change_ids(self):
        self.assertEqual(
            list_change_ids(self.root),
            [
                "P1-18-hunk1",
                "P1-18-hunk2",
                "P1-19-step1",
                "P1-19-step2",
                "P1-21-gate1",
                "P1-21-gate2",
            ],
        )

    def test_checklist_sections_and_content(self):
        payload = build_checklist(self.root, "P1-18-hunk2")
        self.assertEqual(payload["tags"], ["KdBeta"])
        self.assertEqual(payload["criteria"], "Medium. Probe first.")
        self.assertEqual(payload["head_sha"], "unknown")  # not a git repo
        markdown = payload["markdown"]
        for needle in (
            "## 1. Offline gate",
            "validate_all.ps1",
            "cargo fmt --check",
            "cargo clippy --workspace --all-targets -- -D warnings",
            "cargo test --workspace",
            "check_kernel_module.py",
            "test_pe_gate_cases.py",
            "## 2. HANDOFF.md update",
            "git rev-parse --short HEAD",
            "## 3. klog tags to look for",
            "`KdBeta`",
            "## 4. Debugger attach + stop rules",
            "KDNET",
            "VIDEO_TDR_FAILURE",
            "explicit timeout",
            "## 5. Success / stop criteria",
            "Medium. Probe first.",
        ):
            self.assertIn(needle, markdown, needle)

    def test_monitor_step_tags_and_criteria(self):
        change = find_change(self.root, "P1-19-step1")
        self.assertIsNotNone(change)
        self.assertIn("EdServe", change["tags"])
        self.assertIn("Confirm base block present or stop.", change["criteria"])

    def test_evo_gate_tags_and_criteria(self):
        change = find_change(self.root, "P1-21-gate2")
        self.assertIsNotNone(change)
        self.assertEqual(change["tags"], ["EvoAlloc", "EvoKick"])
        self.assertIn("Allocations return RM zero.", change["criteria"])

    def test_unknown_id_cli(self):
        proc = subprocess.run(
            [sys.executable, str(TOOL), "P9-99-nope", "--root", str(self.root)],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        combined = proc.stdout + proc.stderr
        self.assertIn("P1-18-hunk1", combined)
        self.assertIn("P1-21-gate2", combined)

    def test_no_arg_cli_exits_2_listing_ids(self):
        proc = subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.root)],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 2, proc.stdout + proc.stderr)
        self.assertIn("P1-19-step1", proc.stdout + proc.stderr)

    def test_cli_json_schema(self):
        proc = subprocess.run(
            [sys.executable, str(TOOL), "P1-21-gate1", "--root", str(self.root), "--json"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        payload = json.loads(proc.stdout)
        self.assertEqual(
            set(payload),
            {"id", "doc", "row", "title", "tags", "criteria", "head_sha", "markdown"},
        )
        self.assertEqual(payload["tags"], ["EvoClasses"])


class RealRepoTests(unittest.TestCase):
    def test_real_ids_and_spot_checks(self):
        ids = list_change_ids(ROOT)
        for expected in (
            [f"P1-18-hunk{i}" for i in range(1, 6)]
            + [f"P1-19-step{i}" for i in range(1, 6)]
            + [f"P1-21-gate{i}" for i in range(1, 8)]
        ):
            self.assertIn(expected, ids, expected)

        hunk1 = build_checklist(ROOT, "P1-18-hunk1")
        self.assertIn("KdHpd", hunk1["tags"])
        self.assertTrue(hunk1["head_sha"])  # real checkout resolves/short sha
        step2 = build_checklist(ROOT, "P1-19-step2")
        self.assertIn("EdServe", step2["tags"])
        self.assertIn("MonModes", step2["tags"])
        self.assertIn("nonempty accepted mode list", step2["criteria"])
        gate2 = build_checklist(ROOT, "P1-21-gate2")
        self.assertIn("EvoAlloc", gate2["tags"])
        self.assertIn("return RM zero", gate2["criteria"])

    def test_cli_unknown_id_real_repo(self):
        proc = subprocess.run(
            [sys.executable, str(TOOL), "P9-99-nope"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        self.assertIn("P1-18-hunk1", proc.stdout + proc.stderr)


if __name__ == "__main__":
    unittest.main()
