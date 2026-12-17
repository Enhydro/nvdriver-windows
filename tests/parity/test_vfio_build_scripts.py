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
            "check_inf_lint.py",
            "inf_lint",
            "_pe64_reader.py",
            "nvdriver_umd64.dll",
            "warp-delegate",
            'ssh -F "$SSH_CONFIG"',
        ):
            self.assertIn(needle, text, needle)
        self.assertNotIn("vm-target", text)


DEPLOY_SCRIPTS = {
    "inplace": ROOT / "tools" / "vfio" / "deploy-inplace.sh",
    "target": ROOT / "tools" / "vfio" / "deploy-target.sh",
}


class DeployScriptHardeningTests(unittest.TestCase):
    """Static-content tests for the hardened VM deploy scripts (P4-25).
    The scripts are never executed against a VM here — syntax and
    content assertions only."""

    def texts(self):
        return {name: path.read_text(encoding="utf-8") for name, path in DEPLOY_SCRIPTS.items()}

    def test_bash_syntax_ok_both(self):
        for path in DEPLOY_SCRIPTS.values():
            with self.subTest(script=path.name):
                proc = subprocess.run(
                    ["bash", "-n", str(path)],
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)

    def test_pipefail_and_deploy_error_token(self):
        for name, text in self.texts().items():
            with self.subTest(script=name):
                self.assertIn("set -uo pipefail", text)
                self.assertIn("DEPLOY_ERROR:", text)
                self.assertIn("deploy_error()", text)

    def test_guest_dir_created_and_stale_package_removed(self):
        for name, text in self.texts().items():
            with self.subTest(script=name):
                self.assertIn(
                    r"New-Item -ItemType Directory -Force C:\pkgtest", text
                )
                self.assertIn(
                    r"Remove-Item -Recurse -Force C:\pkgtest\package", text
                )

    def test_sys_hash_compared_guest_vs_debugger(self):
        for name, text in self.texts().items():
            with self.subTest(script=name):
                self.assertIn("SYS_SHA256 guest=$guest_hash debugger=$debugger_hash", text)
                self.assertIn("hash-mismatch", text)
                self.assertGreaterEqual(text.count("Get-FileHash"), 2)

    def test_cert_import_root_and_trusted_publisher(self):
        for name, text in self.texts().items():
            with self.subTest(script=name):
                # Real .cer name shipped by package_driver.ps1 -Sign.
                self.assertIn("nvdriver_wddm_test.cer", text)
                self.assertIn("Import-Certificate", text)
                self.assertIn(r"Cert:\LocalMachine\Root", text)
                self.assertIn(r"Cert:\LocalMachine\TrustedPublisher", text)
                # Older packages without the .cer skip, never fail.
                self.assertIn("CERT_ABSENT", text)
                self.assertIn("CERT_IMPORTED", text)

    def test_pnputil_exit_surfaced(self):
        for name, text in self.texts().items():
            with self.subTest(script=name):
                self.assertIn("PNPUTIL_EXIT=", text)
                self.assertIn('Select-String "Failed|installed"', text)

    def test_success_tokens_preserved(self):
        texts = self.texts()
        self.assertIn("DEPLOYED", texts["inplace"])
        self.assertIn("FALLBACK_NEEDED", texts["inplace"])
        self.assertIn("DEPLOYED", texts["target"])

    def test_no_host_mutation_tokens_in_inplace(self):
        # deploy-inplace must never reboot/restart the guest or touch
        # host boot config: none of these tokens may appear at all.
        text = self.texts()["inplace"].lower()
        for token in ("shutdown", "restart-computer", "bcdedit"):
            self.assertNotIn(token, text, token)

    def test_target_has_no_new_host_mutation_tokens(self):
        # deploy-target's single pre-existing guest restart line is its
        # documented purpose (restart target guest from inside); it is
        # preserved verbatim and is the ONLY shutdown invocation. No
        # Restart-Computer/bcdedit may appear, and no new shutdowns.
        text = self.texts()["target"]
        lowered = text.lower()
        self.assertNotIn("restart-computer", lowered)
        self.assertNotIn("bcdedit", lowered)
        self.assertEqual(lowered.count("shutdown"), 1)
        self.assertIn("shutdown /r /t 0 /d p:4:1", text)


if __name__ == "__main__":
    unittest.main()
