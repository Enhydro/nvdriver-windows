#!/usr/bin/env python3
"""Unit tests for the HANDOFF.md reorder/repair planner.

A synthetic two-commit git repository provides one real commit SHA; the
fixture handoff mixes numbered entries (2, 4, 3, 1), one unnumbered
``##`` section, one unresolved fake SHA, and [VM]/[H] entries with and
without SHA/date. CLI tests cover the default read-only mode,
``--apply`` refusal on a dirty HANDOFF.md, clean apply, and
determinism. The real HANDOFF.md is never opened by these tests.
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from fix_handoff_plan import (  # noqa: E402
    _render_plan,
    build_plan,
    nearest_sha,
    reordered_sections,
    split_document,
)

TOOL = ROOT / "tools" / "fix_handoff_plan.py"


def run_git(repo: Path, *args: str, env_extra=None) -> str:
    env = dict(os.environ)
    if env_extra:
        env.update(env_extra)
    proc = subprocess.run(
        ["git", *args],
        cwd=str(repo),
        capture_output=True,
        text=True,
        check=True,
        env=env,
    )
    return proc.stdout.strip()


def write_file(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def make_repo(root: Path) -> str:
    """Two-commit repo; returns the first commit's full SHA.

    Commit dates are pinned so the first SHA is deterministic across
    runs: with wall-clock dates the 8-char fixture prefix randomly
    (~2%) is all digits, which ENTRY_SHA_RE rejects as an entry SHA
    (it requires an a-f letter to avoid date false-positives), making
    test_plan_findings flake independently of parallelism.
    """
    run_git(root, "init", "-q")
    run_git(root, "config", "user.email", "test@example.com")
    run_git(root, "config", "user.name", "Test")
    write_file(root, "a.txt", "one\n")
    run_git(root, "add", "a.txt")
    day1 = {
        "GIT_AUTHOR_DATE": "2026-12-08T00:00:00Z",
        "GIT_COMMITTER_DATE": "2026-12-08T00:00:00Z",
    }
    day2 = {
        "GIT_AUTHOR_DATE": "2026-12-09T00:00:00Z",
        "GIT_COMMITTER_DATE": "2026-12-09T00:00:00Z",
    }
    run_git(root, "commit", "-q", "-m", "first", env_extra=day1)
    first = run_git(root, "rev-parse", "HEAD")
    write_file(root, "b.txt", "two\n")
    run_git(root, "add", "b.txt")
    run_git(root, "commit", "-q", "-m", "second", env_extra=day2)
    return first


def fixture(real_sha: str) -> str:
    return f"""\
# Engineering Handoff Log

Intro paragraph stays in the preamble.

## 0a2. second entry (2026-12-09)  `[VM]`
- result without a commit reference

## 0a4. fourth entry (2026-12-10)  `[VM]` `[A]`
- landed as `{real_sha[:8]}` on 2026-12-10

## 0a3. third entry (2026-12-09)
- plain analysis entry

## Notes without a number
- unnumbered section keeps its slot

## 0a1. first entry (2026-12-08)  `[H]`
- old evidence `deadbee1` on 2026-12-08
"""


class PlanUnitTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="nvdriver-handoff-plan-")
        self.repo = Path(self._tmp.name)
        self.real = make_repo(self.repo)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def test_reorder_is_newest_first_and_keeps_unnumbered_slot(self) -> None:
        preamble, sections = split_document(fixture(self.real))
        self.assertIn("Intro paragraph", "".join(preamble))
        self.assertEqual(
            [section.number for section in sections], [2, 4, 3, None, 1]
        )
        reordered = reordered_sections(sections)
        self.assertEqual(
            [section.number for section in reordered], [4, 3, 2, None, 1]
        )
        self.assertIs(reordered[3], sections[3])
        changed = sum(1 for old, new in zip(sections, reordered) if old is not new)
        self.assertEqual(changed, 3)

    def test_plan_findings(self) -> None:
        plan = build_plan(self.repo, fixture(self.real))
        ascents = plan["order_findings"]
        self.assertEqual([entry["number"] for entry in ascents], [4])
        self.assertEqual(
            [heading["heading"] for heading in plan["unnumbered"]],
            ["## Notes without a number"],
        )
        missing = {entry["number"]: entry["missing"] for entry in plan["evidence"]}
        self.assertEqual(missing, {2: ["sha"]})
        unresolved = plan["unresolved"]
        self.assertEqual([ref["sha"] for ref in unresolved], ["deadbee1"])
        rendered = _render_plan(plan, [], False)
        self.assertIn("git log --all --grep=deadbee1", rendered)

    def test_nearest_sha_candidate_for_near_miss(self) -> None:
        real = self.real
        replacement = "0" if real[6] != "0" else "1"
        near_miss = real[:6] + replacement + real[7:8]
        self.assertNotEqual(near_miss, real[:8])
        plan = build_plan(self.repo, fixture(near_miss))
        unresolved = plan["unresolved"]
        entry = next(ref for ref in unresolved if ref["sha"] == near_miss)
        self.assertIsNotNone(entry["nearest"])
        self.assertGreaterEqual(int(entry["shared"]), 6)
        self.assertTrue(real.startswith(str(entry["nearest"])[:12]))

    def test_nearest_sha_ignores_unrelated_commits(self) -> None:
        self.assertIsNone(nearest_sha("deadbee", [self.real]))


class PlanCliTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="nvdriver-handoff-cli-")
        self.repo = Path(self._tmp.name)
        self.real = make_repo(self.repo)
        self.handoff = write_file(self.repo, "HANDOFF.md", fixture(self.real))
        run_git(self.repo, "add", "HANDOFF.md")
        run_git(self.repo, "commit", "-q", "-m", "handoff")

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def run_tool(self, *args: str) -> subprocess.CompletedProcess:
        return subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.repo), *args],
            capture_output=True,
            text=True,
            check=False,
        )

    def test_default_mode_prints_diff_and_never_writes(self) -> None:
        before = self.handoff.read_text()
        proc = self.run_tool()
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("--- a/HANDOFF.md", proc.stdout)
        self.assertIn("+++ b/HANDOFF.md", proc.stdout)
        self.assertIn("# unresolved commit refs: 1", proc.stdout)
        self.assertEqual(self.handoff.read_text(), before)

    def test_apply_refuses_dirty_handoff(self) -> None:
        dirty = self.handoff.read_text() + "\nlocal edit\n"
        self.handoff.write_text(dirty)
        proc = self.run_tool("--apply")
        self.assertEqual(proc.returncode, 3, proc.stdout + proc.stderr)
        self.assertIn("refused", proc.stderr)
        self.assertEqual(self.handoff.read_text(), dirty)

    def test_apply_writes_when_clean_and_is_idempotent(self) -> None:
        proc = self.run_tool("--apply")
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("# applied: HANDOFF.md written", proc.stdout)
        text = self.handoff.read_text()
        _, sections = split_document(text)
        numbers = [section.number for section in sections if section.number is not None]
        self.assertEqual(numbers, [4, 3, 2, 1])
        again = self.run_tool()
        self.assertEqual(again.returncode, 0, again.stderr)
        self.assertIn("# numbered entries: 4; re-slotted: 0", again.stdout)
        self.assertNotIn("--- a/HANDOFF.md", again.stdout)

    def test_output_is_deterministic(self) -> None:
        first = self.run_tool()
        second = self.run_tool()
        self.assertEqual(first.returncode, second.returncode)
        self.assertEqual(first.stdout, second.stdout)


if __name__ == "__main__":
    unittest.main()
