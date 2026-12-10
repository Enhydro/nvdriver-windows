#!/usr/bin/env python3
"""Unit tests for the provenance / PowerShell host-safety validator.

Covers the real repo (direct API + CLI ``--json``) and synthetic
negatives: mismatched 621.47 SHA-256, invalid SHA-256 hex, and
forbidden PowerShell commands in executable code (while allowing
mentions in ``#`` and ``<# ... #>`` comments).
"""

from __future__ import annotations

import copy
import json
import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from check_provenance_and_scripts import (  # noqa: E402
    scan_powershell_safety,
    validate_provenance_data,
    validate_provenance_pair,
    validate_repo,
)

TOOL = ROOT / "tools" / "check_provenance_and_scripts.py"
VALID_SHA = "65d6a3f5d8af3955a3e7026fe650343c9c3101b94c14224164a9d27af6e03774"
OTHER_SHA = "a" * 64


def hardware_fixture(sha256: str = VALID_SHA) -> dict:
    return {
        "schema_version": 1,
        "reference_drivers": [
            {
                "version": "621.47",
                "artifacts": {"nvlddmkm.sys": {"bytes": 102285544, "sha256": sha256}},
            },
            {"version": "582.78", "artifacts": {"nvlddmkm.sys": {"bytes": 1}}},
        ],
    }


def wddm_fixture(sha256: str = VALID_SHA) -> dict:
    return {
        "schema_version": 1,
        "kmd": {"image": "nvlddmkm.sys", "version": "621.47", "sha256": sha256},
        "umd_cuda": {"image": "nvcuda64.dll", "version": "621.47"},
    }


class RealRepoTests(unittest.TestCase):
    def test_real_repo_passes_validate_repo(self):
        report = validate_repo(ROOT)
        self.assertTrue(report["ok"], report["errors"])
        names = {c["name"] for c in report["checks"]}
        self.assertEqual(
            names,
            {
                "provenance_hardware",
                "provenance_wddm",
                "provenance_62147_sha256_consistency",
                "powershell_host_safety",
                "package_driver_include_cpl",
                "replay_suite_diff_reference",
            },
        )

    def test_real_cli_json_passes(self):
        proc = subprocess.run(
            [sys.executable, str(TOOL), "--json"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertTrue(report["ok"], report["errors"])
        self.assertEqual(report["errors"], [])


class SyntheticProvenanceTests(unittest.TestCase):
    def test_matching_fixtures_pass(self):
        errors = validate_provenance_pair(hardware_fixture(), wddm_fixture())
        self.assertEqual(errors, [])

    def test_mismatched_62147_sha256_fails(self):
        errors = validate_provenance_pair(
            hardware_fixture(), wddm_fixture(sha256=OTHER_SHA)
        )
        self.assertTrue(errors)
        self.assertTrue(
            any("621.47 SHA-256 mismatch" in e for e in errors), errors
        )

    def test_invalid_sha256_hex_fails(self):
        for bad in ("XYZ-not-hex", "abc123", "g" * 64, 12345):
            with self.subTest(bad=bad):
                data = hardware_fixture(sha256=bad)
                errors = validate_provenance_data(data, "hardware")
                self.assertTrue(
                    any("invalid SHA-256" in e for e in errors), errors
                )

    def test_missing_required_keys_and_wrong_schema_fail(self):
        errors = validate_provenance_data({"schema_version": 2}, "hardware")
        self.assertTrue(any("schema_version" in e for e in errors), errors)
        self.assertTrue(any("reference_drivers" in e for e in errors), errors)
        wddm_errors = validate_provenance_data({"schema_version": 1}, "wddm")
        self.assertTrue(any("'kmd'" in e for e in wddm_errors), wddm_errors)
        self.assertTrue(any("'umd_cuda'" in e for e in wddm_errors), wddm_errors)


class SyntheticScriptSafetyTests(unittest.TestCase):
    def test_bcdedit_in_executable_code_fails(self):
        script = 'bcdedit /set testsigning on\nWrite-Host "done"\n'
        errors = scan_powershell_safety(script, source_name="fixture.ps1")
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("fixture.ps1:1", errors[0])
        self.assertIn("bcdedit", errors[0])

    def test_restart_computer_in_executable_code_fails(self):
        script = "Restart-Computer -Force\n"
        errors = scan_powershell_safety(script, source_name="fixture.ps1")
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("Restart-Computer", errors[0])

    def test_pnputil_add_driver_fails(self):
        script = "pnputil /add-driver nvdriver_wddm.inf /install\n"
        errors = scan_powershell_safety(script, source_name="fixture.ps1")
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("pnputil /add-driver", errors[0])

    def test_mentions_in_comments_and_strings_allowed(self):
        script = (
            "<#\n"
            "  NEVER run bcdedit or Restart-Computer from this script.\n"
            "#>\n"
            "# shutdown and Stop-Computer are both forbidden here.\n"
            'Write-Host "clean"  # pnputil /delete-driver mentioned in a comment\n'
        )
        errors = scan_powershell_safety(script, source_name="fixture.ps1")
        self.assertEqual(errors, [], errors)

    def test_fixture_copy_detects_injected_command(self):
        # Guard against a vacuous scanner: mutating a known-clean real
        # script must flip it to failing.
        real = (ROOT / "tools" / "build_cpl.ps1").read_text(encoding="utf-8")
        self.assertEqual(scan_powershell_safety(real, "build_cpl.ps1"), [])
        mutated = copy.deepcopy(real) + "\nshutdown /r /t 0\n"
        errors = scan_powershell_safety(mutated, source_name="build_cpl.ps1")
        self.assertTrue(any("shutdown" in e for e in errors), errors)


if __name__ == "__main__":
    unittest.main()
