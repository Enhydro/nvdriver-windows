#!/usr/bin/env python3
"""Static and fail-closed mode tests for `tools/vfio/gate-and-package.sh`.

The script is only executed on rejected `NV_FULL_WDDM` values, with a
temporary HOME and stub `ssh`/`tar` earlier in PATH so no debugger VM
or sync path is ever contacted. The valid `NV_FULL_WDDM=1` gate path is
never executed here; it is pinned statically.
"""

from __future__ import annotations

import os
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "tools" / "vfio" / "gate-and-package.sh"
GUARD_LINE = 'if [ "${NV_FULL_WDDM:-}" != "1" ]; then'
ERROR_LINE = (
    'echo "ERROR: NV_FULL_WDDM must be exactly 1 (full WDDM build); '
    'unset, empty, and non-1 values are refused." >&2'
)


def script_text() -> str:
    return SCRIPT.read_text(encoding="utf-8")


class GateAndPackageModeStaticTests(unittest.TestCase):
    def setUp(self) -> None:
        self.src = script_text()

    def test_bash_syntax_ok(self) -> None:
        proc = subprocess.run(
            ["bash", "-n", str(SCRIPT)],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)

    def test_executable_bit_and_strict_mode(self) -> None:
        self.assertTrue(SCRIPT.stat().st_mode & stat.S_IXUSR)
        self.assertIn("set -euo pipefail", self.src)

    def test_guard_requires_literal_one_and_exits_two(self) -> None:
        self.assertIn(GUARD_LINE, self.src)
        self.assertIn(ERROR_LINE, self.src)
        start = self.src.index(GUARD_LINE)
        end = self.src.index("\nfi", start) + len("\nfi")
        guard = self.src[start:end]
        self.assertIn("exit 2", guard)
        self.assertNotIn("NV_FULL_WDDM=0", self.src)
        self.assertNotIn("NV_FULL_WDDM:-0", self.src)

    def test_guard_runs_before_log_setup_ssh_or_sync(self) -> None:
        guard = self.src.index(GUARD_LINE)
        self.assertLess(self.src.index("set -euo pipefail"), guard)
        for needle in (
            'mkdir -p "$LOG_DIR"',
            "ssh_debugger()",
            "run_all()",
            "ssh -F",
            "tar -cf",
        ):
            with self.subTest(needle=needle):
                self.assertLess(guard, self.src.index(needle))

    def test_remote_session_sets_full_wddm_unconditionally(self) -> None:
        self.assertIn(
            "Set-Location C:\\src\\nvdriver-windows\n"
            "$env:NV_FULL_WDDM = '1'\n",
            self.src,
        )
        self.assertEqual(self.src.count("$env:NV_FULL_WDDM = '1'"), 1)
        self.assertNotIn("__NV_FULL_WDDM__", self.src)
        self.assertNotIn("if ('__NV_FULL_WDDM__'", self.src)

    def test_display_only_branch_removed(self) -> None:
        self.assertNotIn("DISPLAY-ONLY", self.src)
        self.assertNotIn("display-only", self.src.lower())
        self.assertIn('echo "BUILD MODE: FULL WDDM"', self.src)
        self.assertNotIn("BUILD MODE: $(", self.src)

    def test_nv_no_umd_handling_preserved(self) -> None:
        self.assertIn(
            "if ('__NV_NO_UMD__' -ne '1' -and "
            "(Test-Path target\\umd\\nvdriver_umd64.dll)) {",
            self.src,
        )
        self.assertIn("$pkgArgs = @('-IncludeUmd', '-Sign')", self.src)
        self.assertIn(
            'PS_SCRIPT="${PS_SCRIPT//__NV_NO_UMD__/${NV_NO_UMD:-0}}"',
            self.src,
        )


class GateAndPackageModeBehaviorTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.tmp = Path(self._tmp.name)
        self.home = self.tmp / "home"
        self.home.mkdir()
        self.fakebin = self.tmp / "bin"
        self.fakebin.mkdir()
        self.calls = self.tmp / "external-calls.log"
        for name in ("ssh", "tar"):
            stub = self.fakebin / name
            stub.write_text(
                "#!/bin/sh\n"
                'printf "%s\\n" "$0" >> "$CALL_LOG"\n'
                "exit 99\n",
                encoding="utf-8",
            )
            stub.chmod(0o755)

    def run_script(self, value: str | None) -> subprocess.CompletedProcess:
        env = dict(os.environ)
        env.pop("NV_FULL_WDDM", None)
        env.pop("NV_NO_UMD", None)
        if value is not None:
            env["NV_FULL_WDDM"] = value
        env["HOME"] = str(self.home)
        env["CALL_LOG"] = str(self.calls)
        env["PATH"] = f"{self.fakebin}:{env.get('PATH', '')}"
        return subprocess.run(
            [str(SCRIPT)],
            cwd=str(ROOT),
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )

    def test_rejected_modes_print_error_exit_two_before_ssh_or_sync(self) -> None:
        for value in (None, "", "0", "2", "01", "true", " 1", "1 "):
            with self.subTest(value=value):
                proc = self.run_script(value)
                self.assertEqual(proc.returncode, 2, proc.stdout + proc.stderr)
                self.assertIn(
                    "ERROR: NV_FULL_WDDM must be exactly 1", proc.stderr
                )
                self.assertNotIn("BUILD MODE", proc.stdout)
                self.assertFalse(self.calls.exists())
                self.assertFalse((self.home / "VMs").exists())


if __name__ == "__main__":
    unittest.main()
