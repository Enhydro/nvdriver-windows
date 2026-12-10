#!/usr/bin/env python3
"""Unit tests for `tools/vfio/build-umd-and-cpl.sh`.

Static/syntax-level only: the script is never executed against a VM
here (no SSH/network); `--help` and no-args paths exit before any
sync or remote command runs.
"""

from __future__ import annotations

import os
import stat
import subprocess
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "tools" / "vfio" / "build-umd-and-cpl.sh"

FORBIDDEN_TOKENS = ("bcdedit", "pnputil", "Restart-Computer", "shutdown", "reboot")


def script_text() -> str:
    return SCRIPT.read_text(encoding="utf-8")


class BuildUmdAndCplScriptTests(unittest.TestCase):
    def test_bash_syntax_ok(self):
        proc = subprocess.run(
            ["bash", "-n", str(SCRIPT)],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)

    def test_executable_bit_and_strict_mode(self):
        mode = SCRIPT.stat().st_mode
        self.assertTrue(mode & stat.S_IXUSR, oct(mode))
        self.assertIn("set -euo pipefail", script_text())

    def test_help_exits_zero_and_mentions_flags(self):
        proc = subprocess.run(
            [str(SCRIPT), "--help"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        for flag in ("--umd", "--cpl", "--package-umd", "--warp-delegate"):
            self.assertIn(flag, proc.stdout)

    def test_no_args_exits_2(self):
        proc = subprocess.run(
            [str(SCRIPT)],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 2, proc.stdout + proc.stderr)
        combined = proc.stdout + proc.stderr
        self.assertIn("--umd", combined)
        self.assertIn("--package-umd", combined)

    def test_unknown_flag_exits_2(self):
        proc = subprocess.run(
            [str(SCRIPT), "--bogus"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 2, proc.stdout + proc.stderr)

    def test_crt_static_in_both_build_scripts(self):
        for rel in ("tools/build_cpl.ps1", "tools/build_umd.ps1"):
            with self.subTest(script=rel):
                text = (ROOT / rel).read_text(encoding="utf-8")
                self.assertIn("-C target-feature=+crt-static", text)
                # Existing $env:RUSTFLAGS must be preserved, not clobbered.
                self.assertIn(
                    '$env:RUSTFLAGS = "$env:RUSTFLAGS -C target-feature=+crt-static"',
                    text,
                )

    def test_warp_delegate_wiring(self):
        umd_ps1 = (ROOT / "tools" / "build_umd.ps1").read_text(encoding="utf-8")
        self.assertIn("[switch]$WarpDelegate", umd_ps1)
        self.assertIn('"--features", "warp-delegate"', umd_ps1)
        self.assertIn("tools\\build_umd.ps1 -WarpDelegate", script_text())

    def test_zero_forbidden_host_mutation_tokens(self):
        text = script_text().lower()
        for token in FORBIDDEN_TOKENS:
            self.assertNotIn(token.lower(), text, token)

    def test_remote_target_and_tool_references(self):
        text = script_text()
        for needle in (
            "vm-debugger",
            "build_umd.ps1",
            "check_umd_module.py",
            "build_cpl.ps1",
            "package_driver.ps1",
            "-IncludeUmd",
            "stage_umd_inf.py",
            "check_inf_hygiene.py",
            "_pe64_reader.py",
            "nvdriver_umd64.dll",
            "warp-delegate",
            'ssh -F "$SSH_CONFIG"',
        ):
            self.assertIn(needle, text, needle)
        self.assertNotIn("vm-target", text)


if __name__ == "__main__":
    unittest.main()
