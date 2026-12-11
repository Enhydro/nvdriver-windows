#!/usr/bin/env python3
"""Unit tests for the read-only git commit-reference auditor.

A temporary git repository (``git init`` + two commits) provides one
real short SHA; fixture Markdown in ``docs/`` pairs it with a fake SHA.
Further cases cover the deliberate exclusions (SHA-256 digests,
truncated digest fragments, ``0x`` addresses, PCI ``DEV_`` IDs, fenced
code) and the ``--strict`` exit code. The real-repo test asserts only
the JSON schema and internal consistency, never a fixed unresolved
count.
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

from audit_commit_refs import audit_commit_refs, extract_refs  # noqa: E402

TOOL = ROOT / "tools" / "audit_commit_refs.py"


def run_git(repo: Path, *args: str) -> str:
    proc = subprocess.run(
        ["git", *args],
        cwd=str(repo),
        capture_output=True,
        text=True,
        check=True,
    )
    return proc.stdout.strip()


def write_file(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def make_repo(root: Path) -> tuple[str, str]:
    """Two-commit repo; returns (first commit SHA, second commit SHA)."""
    run_git(root, "init", "-q")
    run_git(root, "config", "user.email", "test@example.com")
    run_git(root, "config", "user.name", "Test")
    write_file(root, "a.txt", "one\n")
    run_git(root, "add", "a.txt")
    run_git(root, "commit", "-q", "-m", "first")
    first = run_git(root, "rev-parse", "HEAD")
    write_file(root, "b.txt", "two\n")
    run_git(root, "add", "b.txt")
    run_git(root, "commit", "-q", "-m", "second")
    second = run_git(root, "rev-parse", "HEAD")
    return first, second


class AuditCommitRefsTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="nvdriver-commit-refs-")
        self.repo = Path(self._tmp.name)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def test_real_and_fake_sha_in_fixture(self) -> None:
        first, _second = make_repo(self.repo)
        real = first[:8]
        fake = "abcdef0"
        write_file(
            self.repo,
            "docs/notes.md",
            f"# Notes\n\nFirst slice landed as `{real}`.\n\nA fake one: `{fake}`.\n",
        )
        report = audit_commit_refs(self.repo)
        self.assertEqual(report["total"], 2)
        self.assertEqual(report["resolved"], 1)
        self.assertFalse(report["ok"])
        self.assertEqual(len(report["unresolved"]), 1)
        self.assertEqual(report["unresolved"][0]["sha"], fake)
        self.assertEqual(report["unresolved"][0]["file"], "docs/notes.md")
        self.assertEqual(report["unresolved"][0]["line"], 5)

    def test_ignores_digests_addresses_pci_and_fragments(self) -> None:
        first, _second = make_repo(self.repo)
        real = first[:8]
        sha256 = "e9d4c0edb368138a64a040f0bb5eb6c07f3d2b22ebc13ddbc97990268c7ec034"
        text = "\n".join(
            [
                f"`{sha256}` is a SHA-256 digest.",
                f"sys SHA-256 `{sha256}` (248,744 B).",
                "artifact digest `003849ad...6101d4` is truncated.",
                "window mask at `0x610064` is an address.",
                "device PCI\\VEN_10DE&DEV_2504 is an ID.",
                "```",
                "`deadbeef` in a fenced sample is code.",
                "```",
                f"the only commit here is `{real}`.",
            ]
        )
        write_file(self.repo, "docs/notes.md", text)
        refs = extract_refs(text, "docs/notes.md")
        self.assertEqual([ref["sha"] for ref in refs], [real])

    def test_keyword_forms(self) -> None:
        refs = extract_refs(
            "committed as a2b152f.\nSHA: 34e546a\ncommit `0fd534d`\n"
            "see SHA-256 0011223344556677 digest\n",
            "x.md",
        )
        self.assertEqual([ref["sha"] for ref in refs], ["a2b152f", "34e546a", "0fd534d"])

    def test_cli_exit_codes(self) -> None:
        first, _second = make_repo(self.repo)
        write_file(
            self.repo,
            "docs/notes.md",
            f"real `{first[:8]}` and fake `abcdef0`.\n",
        )
        ok = subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.repo)],
            capture_output=True, text=True, check=False,
        )
        self.assertEqual(ok.returncode, 0, ok.stderr)
        self.assertIn("unresolved=1", ok.stdout)

        strict = subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.repo), "--strict", "--json"],
            capture_output=True, text=True, check=False,
        )
        self.assertEqual(strict.returncode, 1, strict.stderr)
        report = json.loads(strict.stdout)
        self.assertEqual(report["total"], 2)
        self.assertEqual(report["resolved"], 1)

    def test_real_repo_schema_is_consistent(self) -> None:
        report = audit_commit_refs(ROOT)
        self.assertEqual(
            set(report), {"ok", "total", "resolved", "unresolved", "files"}
        )
        self.assertIsInstance(report["total"], int)
        self.assertEqual(report["total"], report["resolved"] + len(report["unresolved"]))
        self.assertEqual(report["ok"], not report["unresolved"])
        self.assertIn("HANDOFF.md", report["files"])
        for entry in report["unresolved"]:
            self.assertEqual(set(entry), {"file", "line", "sha"})
            self.assertGreaterEqual(entry["line"], 1)
            self.assertRegex(entry["sha"], r"^[0-9a-fA-F]{7,12}$")


if __name__ == "__main__":
    unittest.main()
