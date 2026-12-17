#!/usr/bin/env python3
"""Tests for tools/check_fast_gate.sh (shell shape + fake-cargo behavior).

Cargo is replaced by a fake ``cargo`` executable in a temp PATH so no
real build/test runs here; dry-run against a temp git repo checks the
touched-file audit dispatch without touching the real tree.
"""

from __future__ import annotations

import os
import stat
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "tools" / "check_fast_gate.sh"


def write_fake_cargo(directory: Path, log_path: Path) -> Path:
    cargo = directory / "cargo"
    cargo.write_text(
        "#!/usr/bin/env bash\n"
        f"echo \"$*\" >> \"{log_path}\"\n"
        "if [[ -n \"${FAKE_CARGO_FAIL_ON:-}\" && \"${1:-}\" == \"$FAKE_CARGO_FAIL_ON\" ]]; then\n"
        "  echo \"fake cargo failure on $1\" >&2\n"
        "  exit 7\n"
        "fi\n"
        "exit 0\n",
        encoding="utf-8",
    )
    cargo.chmod(cargo.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    return cargo


def git(root: Path, *args: str) -> subprocess.CompletedProcess:
    env = dict(os.environ)
    env.setdefault("GIT_AUTHOR_NAME", "fast-gate-test")
    env.setdefault("GIT_AUTHOR_EMAIL", "fast-gate-test@example.invalid")
    env.setdefault("GIT_COMMITTER_NAME", "fast-gate-test")
    env.setdefault("GIT_COMMITTER_EMAIL", "fast-gate-test@example.invalid")
    return subprocess.run(
        ["git", "-C", str(root), *args],
        capture_output=True,
        text=True,
        check=False,
        env=env,
    )


class CheckFastGateShapeTests(unittest.TestCase):
    def test_bash_syntax_valid(self) -> None:
        proc = subprocess.run(
            ["bash", "-n", str(SCRIPT)],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)

    def test_script_is_executable_and_lists_steps(self) -> None:
        self.assertTrue(os.access(SCRIPT, os.X_OK))
        text = SCRIPT.read_text(encoding="utf-8")
        self.assertTrue(text.startswith("#!/usr/bin/env bash\n"))
        self.assertIn("set -uo pipefail", text)
        for needle in (
            "cargo fmt --all -- --check",
            "cargo clippy --workspace --all-targets -- -D warnings",
            "cargo test --workspace",
            "--skip-cargo",
            "audit_test_coverage_matrix.py",
            "audit_generated_docs_fresh.py",
            "audit_display_test_coverage.py",
            "check_docs_links.py",
            "audit_docs_metadata.py",
            "audit_clean_room_sources.py",
        ):
            self.assertIn(needle, text, needle)

    def test_help_documents_skip_cargo(self) -> None:
        proc = subprocess.run(
            [str(SCRIPT), "--help"],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("--skip-cargo", proc.stdout)
        self.assertIn("touched audits", proc.stdout)


class CheckFastGateBehaviorTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.tmp = Path(self._tmp.name)
        self.bin_dir = self.tmp / "bin"
        self.bin_dir.mkdir()
        self.log = self.tmp / "cargo.log"
        write_fake_cargo(self.bin_dir, self.log)
        self.env = dict(os.environ)
        self.env["PATH"] = f"{self.bin_dir}:{os.environ.get('PATH', '')}"

    def run_script(self, *args: str, extra_env: dict | None = None):
        env = dict(self.env)
        if extra_env:
            env.update(extra_env)
        return subprocess.run(
            [str(SCRIPT), *args],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
            env=env,
        )

    def cargo_calls(self) -> list[str]:
        if not self.log.is_file():
            return []
        return self.log.read_text(encoding="utf-8").splitlines()

    def test_success_runs_fmt_clippy_test_in_order(self) -> None:
        proc = self.run_script()
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        calls = self.cargo_calls()
        self.assertEqual(len(calls), 3, calls)
        self.assertTrue(calls[0].startswith("fmt "))
        self.assertTrue(calls[1].startswith("clippy "))
        self.assertTrue(calls[2].startswith("test "))
        self.assertIn("PASS", proc.stdout)

    def test_each_cargo_failure_exits_nonzero(self) -> None:
        for step in ("fmt", "clippy", "test"):
            with self.subTest(step=step):
                self.log.unlink(missing_ok=True)
                proc = self.run_script(
                    extra_env={"FAKE_CARGO_FAIL_ON": step}
                )
                self.assertNotEqual(proc.returncode, 0, proc.stdout + proc.stderr)
                self.assertIn(f"fast gate FAILED", proc.stderr)
                calls = self.cargo_calls()
                self.assertTrue(calls, calls)
                self.assertEqual(calls[-1].split()[0], step)

    def test_skip_cargo_skips_all_cargo_invocations(self) -> None:
        proc = self.run_script("--skip-cargo")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertEqual(self.cargo_calls(), [])
        self.assertIn("cargo steps skipped", proc.stdout)

    def test_dry_run_prints_commands_without_executing(self) -> None:
        proc = self.run_script("--dry-run")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("cargo fmt --all -- --check", proc.stdout)
        self.assertIn("cargo clippy --workspace --all-targets -- -D warnings", proc.stdout)
        self.assertIn("cargo test --workspace", proc.stdout)
        self.assertEqual(self.cargo_calls(), [])

    def test_touched_audit_dispatch_for_temp_repo(self) -> None:
        repo = self.tmp / "repo"
        repo.mkdir()
        assert git(repo, "init", "-q").returncode == 0
        (repo / "src" / "nvidia" / "src" / "gpu" / "display").mkdir(parents=True)
        (repo / "src" / "nvidia" / "src" / "gpu" / "display" / "x.rs").write_text(
            "// v1\n", encoding="utf-8"
        )
        (repo / "docs").mkdir()
        (repo / "docs" / "x.md").write_text("v1\n", encoding="utf-8")
        assert git(repo, "add", ".").returncode == 0
        assert git(repo, "commit", "-qm", "init").returncode == 0
        (repo / "docs" / "x.md").write_text("v2\n", encoding="utf-8")
        (repo / "src" / "nvidia" / "src" / "gpu" / "display" / "x.rs").write_text(
            "// v2\n", encoding="utf-8"
        )
        proc = self.run_script(
            "--skip-cargo",
            "--dry-run",
            "--root",
            str(repo),
            "--base",
            "HEAD",
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("docs links", proc.stdout)
        self.assertIn("docs metadata", proc.stdout)
        self.assertIn("docs freshness", proc.stdout)
        self.assertIn("coverage matrix baseline", proc.stdout)
        self.assertIn("coverage matrix freshness", proc.stdout)
        self.assertIn("display test coverage", proc.stdout)
        self.assertIn("clean-room sources", proc.stdout)

    def test_invalid_base_exits_two(self) -> None:
        proc = self.run_script("--skip-cargo", "--base", "no-such-ref-xyz")
        self.assertEqual(proc.returncode, 2, proc.stdout + proc.stderr)
        self.assertIn("base ref not found", proc.stderr)


if __name__ == "__main__":
    unittest.main()
