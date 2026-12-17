#!/usr/bin/env python3
"""Shape and behavior tests for tools/run_mutant_pins.sh.

Script-shape checks mirror test_run_fuzz_suite_script.py; behavioral
tests run the harness against a tiny temporary git repo with synthetic
kill/survivor patches (no cargo, no VM, no GPU, no real-tree edits).
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "tools" / "run_mutant_pins.sh"
FIXTURE_DIR = ROOT / "tests" / "parity" / "fixtures" / "mutants"


def run_git(root: Path, *args: str) -> subprocess.CompletedProcess:
    env = dict(os.environ)
    env.setdefault("GIT_AUTHOR_NAME", "mutant-test")
    env.setdefault("GIT_AUTHOR_EMAIL", "mutant-test@example.invalid")
    env.setdefault("GIT_COMMITTER_NAME", "mutant-test")
    env.setdefault("GIT_COMMITTER_EMAIL", "mutant-test@example.invalid")
    return subprocess.run(
        ["git", "-C", str(root), *args],
        capture_output=True,
        text=True,
        check=False,
        env=env,
    )


def make_patch(old: str, new: str) -> str:
    return (
        "diff --git a/target.txt b/target.txt\n"
        "--- a/target.txt\n"
        "+++ b/target.txt\n"
        "@@ -1 +1 @@\n"
        f"-{old}\n"
        f"+{new}\n"
    )


def make_fixture_repo(root: Path) -> Path:
    root.mkdir(parents=True, exist_ok=True)
    (root / "target.txt").write_text("value = 1\n", encoding="utf-8")
    if run_git(root, "init", "-q").returncode != 0:
        raise RuntimeError("git init failed")
    assert run_git(root, "add", "target.txt").returncode == 0
    assert run_git(root, "commit", "-qm", "fixture").returncode == 0

    mutants = root / "tests" / "parity" / "fixtures" / "mutants"
    mutants.mkdir(parents=True, exist_ok=True)
    (mutants / "kill.patch").write_text(
        make_patch("value = 1", "value = 0"), encoding="utf-8"
    )
    (mutants / "kill.meta").write_text(
        "suite=grep -q 'value = 1' target.txt\nexpect=KILLED\n",
        encoding="utf-8",
    )
    (mutants / "survivor.patch").write_text(
        make_patch("value = 1", "value = 2"), encoding="utf-8"
    )
    (mutants / "survivor.meta").write_text(
        "suite=grep -q value target.txt\nexpect=SURVIVOR\n",
        encoding="utf-8",
    )
    return root


class RunMutantPinsShapeTests(unittest.TestCase):
    def test_bash_syntax_valid(self) -> None:
        proc = subprocess.run(
            ["bash", "-n", str(SCRIPT)],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)

    def test_script_is_executable_and_mentions_contract(self) -> None:
        self.assertTrue(os.access(SCRIPT, os.X_OK))
        text = SCRIPT.read_text(encoding="utf-8")
        self.assertTrue(text.startswith("#!/usr/bin/env bash\n"))
        self.assertIn("set -euo pipefail", text)
        self.assertIn("DRY-RUN", text)
        self.assertIn("SURVIVOR", text)
        self.assertIn("git", text)
        self.assertIn("apply -R", text)
        self.assertIn("diff --quiet", text)
        self.assertIn("exit 3", text)

    def test_real_fixture_patches_present_and_apply_cleanly(self) -> None:
        for name in ("f7_disarm_rewind", "k3_queue_dpc_dropped"):
            with self.subTest(mutant=name):
                patch = FIXTURE_DIR / f"{name}.patch"
                meta = FIXTURE_DIR / f"{name}.meta"
                self.assertTrue(patch.is_file(), patch)
                self.assertTrue(meta.is_file(), meta)
                text = meta.read_text(encoding="utf-8")
                self.assertIn("suite=", text)
                self.assertIn("expect=", text)
                proc = run_git(ROOT, "apply", "--check", str(patch))
                self.assertEqual(proc.returncode, 0, proc.stderr)

    def test_dry_run_prints_plan_without_touching_tree(self) -> None:
        target = ROOT / "src" / "nvidia" / "src" / "gpu" / "display" / "vblank_notify_model.rs"
        klog = ROOT / "kernel-wddm" / "src" / "vblank_chain.rs"
        before = (target.read_bytes(), klog.read_bytes())
        status_before = run_git(ROOT, "status", "--porcelain").stdout
        proc = subprocess.run(
            [str(SCRIPT), "--dry-run"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("DRY-RUN mutant=f7_disarm_rewind", proc.stdout)
        self.assertIn("DRY-RUN mutant=k3_queue_dpc_dropped", proc.stdout)
        self.assertIn("plan:", proc.stdout)
        self.assertIn("dry-run", proc.stdout)
        self.assertEqual((target.read_bytes(), klog.read_bytes()), before)
        self.assertEqual(
            run_git(ROOT, "status", "--porcelain").stdout, status_before
        )


class MutantHarnessBehaviorTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = make_fixture_repo(Path(self._tmp.name) / "repo")

    def run_harness(self, *args: str) -> subprocess.CompletedProcess:
        return subprocess.run(
            [str(SCRIPT), "--root", str(self.root), *args],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )

    def test_kill_fixture_red_then_restore_green(self) -> None:
        proc = self.run_harness("kill")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("KILLED kill", proc.stdout)
        self.assertEqual(
            (self.root / "target.txt").read_text(encoding="utf-8"),
            "value = 1\n",
        )
        diff = run_git(self.root, "diff", "--name-only")
        self.assertEqual(diff.stdout, "")

    def test_survivor_fixture_exits_three_and_restores_tree(self) -> None:
        proc = self.run_harness("survivor")
        self.assertEqual(proc.returncode, 3, proc.stdout + proc.stderr)
        self.assertIn("SURVIVOR survivor", proc.stdout)
        self.assertEqual(
            (self.root / "target.txt").read_text(encoding="utf-8"),
            "value = 1\n",
        )
        diff = run_git(self.root, "diff", "--name-only")
        self.assertEqual(diff.stdout, "")

    def test_dry_run_in_temp_repo(self) -> None:
        proc = self.run_harness("--dry-run", "kill")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("DRY-RUN mutant=kill", proc.stdout)
        self.assertIn("expect RED", proc.stdout)
        self.assertEqual(
            (self.root / "target.txt").read_text(encoding="utf-8"),
            "value = 1\n",
        )

    def test_list_prints_mutant_table(self) -> None:
        proc = self.run_harness("--list")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("kill\tKILLED\t", proc.stdout)
        self.assertIn("survivor\tSURVIVOR\t", proc.stdout)

    def test_missing_fixture_exits_two(self) -> None:
        proc = self.run_harness("does-not-exist")
        self.assertEqual(proc.returncode, 2, proc.stdout + proc.stderr)
        self.assertIn("missing patch", proc.stderr)


if __name__ == "__main__":
    unittest.main()
