#!/usr/bin/env python3
"""Committed RED/GREEN fixtures for the REFACTOR-2 invariance checker.

The fixtures under ``tests/parity/fixtures/refactor2_invariance/`` model a
single-file ``kernel-wddm/src/gsp_session/ampere.rs`` base and a split
facade + portion head.  GREEN keeps every item/visibility category
(pub/pub(crate)/pub(super)/private), facade surface, unsafe site and klog
site identical.  RED fixtures each mutate one invariant and must fail with
the corresponding proof; the global IRQL/stack/panic audits must stay at
new=0 for GREEN and report their own new findings for RED.
"""

from __future__ import annotations

import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from check_refactor2_kmd_invariance import run  # noqa: E402

TOOL = ROOT / "tools" / "check_refactor2_kmd_invariance.py"
FIXTURES = ROOT / "tests" / "parity" / "fixtures" / "refactor2_invariance"
ROOT_FILE = "kernel-wddm/src/gsp_session/ampere.rs"


def git(repo: Path, args: list[str]) -> None:
    subprocess.run(
        ["git", "-C", str(repo), *args],
        check=True,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )


class FixtureTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.tmp = Path(self._tmp.name)
        self.repo = self.tmp / "repo"
        shutil.copytree(FIXTURES / "base", self.repo)
        git(self.repo, ["init", "-q"])
        git(self.repo, ["config", "user.name", "fixture"])
        git(self.repo, ["config", "user.email", "fixture@example.invalid"])
        git(self.repo, ["add", "."])
        git(self.repo, ["commit", "-q", "-m", "base"])

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def overlay(self, head: str) -> None:
        src = FIXTURES / "heads" / head
        for path in sorted(src.rglob("*")):
            if path.is_file():
                dest = self.repo / path.relative_to(src)
                dest.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(path, dest)

    def check(self, head: str, allow_private: bool = False):
        self.overlay(head)
        return run(
            self.repo,
            "HEAD",
            "WORKTREE",
            root_files=[ROOT_FILE],
            allow_private_additions=allow_private,
        )

    def test_green_move_passes_all_invariants_and_audits(self) -> None:
        rc, report = self.check("green")
        self.assertEqual(rc, 0, report["failures"])
        self.assertTrue(report["ok"])
        group = report["groups"][ROOT_FILE]
        self.assertTrue(group["ok"])
        self.assertEqual(len(group["base_files"]), 1)
        self.assertEqual(len(group["head_files"]), 2)
        self.assertGreater(group["items"], 0)
        self.assertGreater(group["surface"], 0)
        self.assertEqual(group["unsafe_sites"], 2)
        self.assertEqual(group["klog_sites"], 1)
        self.assertEqual(report["audits"]["irql"]["new_gaps"], 0)
        self.assertEqual(report["audits"]["stack"]["new_findings"], 0)
        self.assertEqual(report["audits"]["panic"]["sites"], 0)

    def test_red_visibility_changes_fail_with_category_diff(self) -> None:
        cases = [
            ("red_visibility_pub_to_crate", "visibility changed for fn .api_pub", "pub(crate)"),
            ("red_visibility_crate_to_super", "visibility changed for fn .api_crate", "pub(super)"),
            ("red_visibility_super_narrowed", "visibility changed for fn .api_super", "private"),
            ("red_private_promoted", "visibility changed for fn .helper_private", "pub(crate)"),
        ]
        for head, needle, category in cases:
            with self.subTest(head=head):
                rc, report = self.check(head)
                self.assertEqual(rc, 1)
                self.assertFalse(report["ok"])
                joined = "\n".join(report["failures"])
                self.assertIn(needle, joined)
                self.assertIn(category, joined)

    def test_allow_private_additions_does_not_mask_visibility_change(self) -> None:
        rc, report = self.check("red_visibility_pub_to_crate", allow_private=True)
        self.assertEqual(rc, 1)
        joined = "\n".join(report["failures"])
        self.assertIn("visibility changed for fn .api_pub", joined)
        self.assertNotIn("added item", joined)

    def test_red_surface_missing_reexport_fails(self) -> None:
        rc, report = self.check("red_surface_missing_reexport")
        self.assertEqual(rc, 1)
        joined = "\n".join(report["failures"])
        self.assertIn("facade exported surface changed", joined)
        self.assertIn("api_pub", joined)

    def test_red_unsafe_site_change_fails(self) -> None:
        rc, report = self.check("red_unsafe")
        self.assertEqual(rc, 1)
        joined = "\n".join(report["failures"])
        self.assertIn("unsafe-site count changed", joined)
        self.assertEqual(report["summary"]["unsafe_sites_base"], 2)
        self.assertEqual(report["summary"]["unsafe_sites_head"], 3)

    def test_red_klog_site_change_fails(self) -> None:
        rc, report = self.check("red_klog")
        self.assertEqual(rc, 1)
        joined = "\n".join(report["failures"])
        self.assertIn("klog record sites per enclosing function changed", joined)
        self.assertEqual(report["groups"][ROOT_FILE]["klog_sites"], 1)

    def test_red_audits_report_their_own_new_findings(self) -> None:
        cases = [
            ("red_irql", "IRQL audit new gaps"),
            ("red_stack", "stack-frame audit new findings"),
            ("red_panic", "panic audit sites"),
        ]
        for head, needle in cases:
            with self.subTest(head=head):
                rc, report = self.check(head)
                self.assertEqual(rc, 1)
                joined = "\n".join(report["failures"])
                self.assertIn(needle, joined)
                # The RED audit fixtures keep item/klog/unsafe invariants intact.
                self.assertTrue(report["groups"][ROOT_FILE]["ok"], report["failures"])

    def test_red_private_addition_passes_only_with_explicit_flag(self) -> None:
        rc, report = self.check("red_private_addition")
        self.assertEqual(rc, 1)
        self.assertIn("added item fn .extra_private", "\n".join(report["failures"]))
        rc, report = self.check("red_private_addition", allow_private=True)
        self.assertEqual(rc, 0, report["failures"])

    def test_cli_json_on_green_fixture(self) -> None:
        self.overlay("green")
        proc = subprocess.run(
            [
                sys.executable,
                str(TOOL),
                "--repo",
                str(self.repo),
                "--base",
                "HEAD",
                "--head",
                "WORKTREE",
                "--root-file",
                ROOT_FILE,
                "--json",
            ],
            check=False,
            capture_output=True,
            text=True,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr + proc.stdout)
        parsed = json.loads(proc.stdout)
        self.assertTrue(parsed["ok"])
        self.assertEqual(parsed["groups"][ROOT_FILE]["unsafe_sites"], 2)


class RealRepoTests(unittest.TestCase):
    def test_real_five_logical_files_are_invariant_on_clean_tree(self) -> None:
        rc, report = run(ROOT, "HEAD", "WORKTREE")
        self.assertEqual(rc, 0, report["failures"])
        self.assertEqual(set(report["groups"]), {
            "kernel-wddm/src/hw_exec.rs",
            "kernel-wddm/src/gsp_session.rs",
            "kernel-wddm/src/gsp_session/ampere.rs",
            "kernel-wddm/src/admin.rs",
            "kernel-wddm/src/vblank_chain.rs",
        })
        self.assertTrue(report["audits"]["irql"]["ok"])
        self.assertTrue(report["audits"]["stack"]["ok"])
        self.assertTrue(report["audits"]["panic"]["ok"])

    def test_real_five_head_head_matches_worktree_audits(self) -> None:
        rc_w, report_w = run(ROOT, "HEAD", "WORKTREE")
        rc_h, report_h = run(ROOT, "HEAD", "HEAD")
        self.assertEqual(rc_w, 0, report_w["failures"])
        self.assertEqual(rc_h, 0, report_h["failures"])
        self.assertEqual(report_h["audits"], report_w["audits"])


if __name__ == "__main__":
    unittest.main()
