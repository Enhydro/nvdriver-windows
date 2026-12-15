#!/usr/bin/env python3
"""Unit tests for the clean-room INF hygiene validator (`tools/check_inf_hygiene.py`).

Covers the real `packaging/inf/nvdriver_wddm.inf` (must pass) and
synthetic negative fixtures that must fail: duplicate PCI device ID,
missing required section, proprietary binary reference, and an
undeclared `CopyFiles` entry.
"""

from __future__ import annotations

import json
import subprocess
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from check_inf_hygiene import validate_inf, validate_text  # noqa: E402

REAL_INF = ROOT / "packaging" / "inf" / "nvdriver_wddm.inf"
TOOL = ROOT / "tools" / "check_inf_hygiene.py"

VALID_INF = r"""[Version]
Signature   = "$WINDOWS NT$"
Class       = Display
ClassGUID   = {4d36e968-e325-11ce-bfc1-08002be10318}
Provider    = %ProviderName%
DriverVer   = 01/02/2026,1.0.0.0
CatalogFile = nvdriver_wddm.cat

[DestinationDirs]
DefaultDestDir = 13

[SourceDisksNames]
1 = %DiskName%,,,""

[SourceDisksFiles]
nvdriver_wddm.sys = 1

[Manufacturer]
%ProviderName% = Models,NTamd64.10.0...17763

[Models]
%DESC% = Install,PCI\VEN_10DE&DEV_1234

[Install]
CopyFiles = CopyDest

[CopyDest]
nvdriver_wddm.sys

[Strings]
ProviderName = "nvdriver-windows (Open Source)"
DiskName     = "nvdriver-windows Installation Media"
DESC         = "Synthetic Test GPU (nvdriver-windows)"
"""


def failing_checks(result):
    return {name for name, ok in result["checks"].items() if not ok}


def run_cli(*args, cwd=ROOT):
    return subprocess.run(
        [sys.executable, str(TOOL), *args],
        cwd=str(cwd),
        capture_output=True,
        text=True,
        check=False,
    )


class RealInfTests(unittest.TestCase):
    def test_real_inf_passes_all_checks(self):
        result = validate_inf(REAL_INF)
        self.assertTrue(result["ok"], result["errors"])
        self.assertEqual(failing_checks(result), set())

    def test_cli_default_path_passes(self):
        proc = run_cli()
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("PASSED", proc.stdout)

    def test_real_inf_safe_subset_shape(self):
        # F1/F2/F8/F9 safe subset (docs/INF_PACKAGING_REVIEW.md):
        # no stock UMD names, FeatureScore F6, ErrorControl NORMAL,
        # no proprietary-INF provenance comments.
        text = REAL_INF.read_text(encoding="utf-8-sig")
        for forbidden in (
            "nvwgf2umx",
            "nvoglv64",
            "621.47",
            "nv_dispi",
            "FeatureScore = CF",
            "LoadOrderGroup",
            "ErrorControl   = 0",
        ):
            self.assertNotIn(forbidden, text)
        self.assertIn("FeatureScore = F6", text)
        self.assertIn("ErrorControl   = 1", text)
        self.assertIn("VgaCompatible", text)

    def test_cli_json_passes(self):
        proc = run_cli(str(REAL_INF), "--json")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertTrue(report["ok"])
        self.assertEqual(report["errors"], [])


class SyntheticFixtureTests(unittest.TestCase):
    def test_valid_synthetic_inf_passes(self):
        # Guards the negative fixtures below against a broken baseline.
        result = validate_text(VALID_INF, source="synthetic-valid.inf")
        self.assertTrue(result["ok"], result["errors"])

    def test_duplicate_pci_device_id_fails(self):
        text = VALID_INF.replace(
            r"%DESC% = Install,PCI\VEN_10DE&DEV_1234",
            "%DESC% = Install,PCI\\VEN_10DE&DEV_1234\n"
            "%DESC2% = Install,PCI\\VEN_10DE&DEV_1234",
        )
        self.assertIn("DEV_1234", text)
        result = validate_text(text, source="synthetic-duplicate.inf")
        self.assertFalse(result["ok"])
        self.assertIn("pci_ids", failing_checks(result))
        self.assertTrue(
            any("duplicate" in e for e in result["errors_by_check"]["pci_ids"]),
            result["errors"],
        )

    def test_missing_required_section_fails(self):
        text = VALID_INF.replace(
            "[DestinationDirs]\nDefaultDestDir = 13\n\n", ""
        )
        self.assertNotIn("[DestinationDirs]", text)
        result = validate_text(text, source="synthetic-missing-section.inf")
        self.assertFalse(result["ok"])
        self.assertIn("required_sections", failing_checks(result))
        self.assertTrue(
            any(
                "DestinationDirs" in e
                for e in result["errors_by_check"]["required_sections"]
            ),
            result["errors"],
        )

    def test_proprietary_binary_reference_fails(self):
        text = VALID_INF.replace(
            "nvdriver_wddm.sys = 1\n",
            "nvdriver_wddm.sys = 1\nnvlddmkm.sys = 1\n",
        )
        self.assertIn("nvlddmkm.sys", text)
        result = validate_text(text, source="synthetic-proprietary.inf")
        self.assertFalse(result["ok"])
        self.assertIn("clean_room", failing_checks(result))
        self.assertTrue(
            any(
                "nvlddmkm.sys" in e
                for e in result["errors_by_check"]["clean_room"]
            ),
            result["errors"],
        )

    def test_stock_umd_in_addreg_section_fails_clean_room(self):
        # F1 regression guard: stock UMD names in AddReg registry
        # values are scanned like every other section (no exemption).
        text = VALID_INF.replace(
            "CopyFiles = CopyDest\n",
            'CopyFiles = CopyDest\nAddReg = RegSection\n',
        ).replace(
            "[Strings]",
            '[RegSection]\n'
            'HKR,, InstalledDisplayDrivers, 0x00010002, "nvwgf2umx"\n'
            'HKR,, UserModeDriverName, 0x00010002, "nvwgf2umx.dll"\n'
            "\n[Strings]",
        )
        result = validate_text(text, source="synthetic-addreg-stock-umd.inf")
        self.assertFalse(result["ok"])
        self.assertIn("clean_room", failing_checks(result))
        self.assertTrue(
            any("nvwgf2umx.dll" in e for e in result["errors_by_check"]["clean_room"]),
            result["errors"],
        )

    def test_own_umd_dll_passes_clean_room(self):
        # P4-9: nvdriver_umd64.dll is this project's own clean-room UMD
        # and is allowlisted alongside nvdriver_wddm.sys.
        text = VALID_INF.replace(
            "nvdriver_wddm.sys = 1\n",
            "nvdriver_wddm.sys = 1\nnvdriver_umd64.dll = 1\n",
        )
        self.assertIn("nvdriver_umd64.dll = 1", text)
        result = validate_text(text, source="synthetic-own-umd.inf")
        self.assertTrue(result["ok"], result["errors"])
        self.assertNotIn("clean_room", failing_checks(result))

    def test_proprietary_and_arbitrary_nv_dlls_fail_clean_room(self):
        for dll_name in (
            "nvwgf2umx.dll",
            "nvoglv64.dll",
            "nvldumdx.dll",
            "nvfoo.dll",
        ):
            with self.subTest(dll_name=dll_name):
                text = VALID_INF.replace(
                    "nvdriver_wddm.sys = 1\n",
                    f"nvdriver_wddm.sys = 1\n{dll_name} = 1\n",
                )
                result = validate_text(text, source=f"synthetic-{dll_name}.inf")
                self.assertFalse(result["ok"])
                self.assertIn("clean_room", failing_checks(result))
                self.assertTrue(
                    any(
                        dll_name in e
                        for e in result["errors_by_check"]["clean_room"]
                    ),
                    result["errors"],
                )

    def test_umd_copyfiles_section_dirid11_passes(self):
        # P4-14 staged shape: UMD in its own CopyFiles section with a
        # DestinationDirs DIRID 11 (System32) entry, install CopyFiles
        # referencing both sections, UMD declared in SourceDisksFiles.
        text = (
            VALID_INF.replace(
                "DefaultDestDir = 13\n",
                "DefaultDestDir = 13\nUmdCopyDest = 11\n",
            )
            .replace(
                "nvdriver_wddm.sys = 1\n",
                "nvdriver_wddm.sys = 1\nnvdriver_umd64.dll = 1\n",
            )
            .replace(
                "CopyFiles = CopyDest\n",
                "CopyFiles = CopyDest, UmdCopyDest\n",
            )
            .replace(
                "[Strings]",
                "[UmdCopyDest]\nnvdriver_umd64.dll\n\n[Strings]",
            )
        )
        result = validate_text(text, source="synthetic-umd-dirid11.inf")
        self.assertTrue(result["ok"], result["errors"])

    def test_umd_copy_section_undeclared_file_fails_copyfiles(self):
        # Same staged shape but the UMD file is listed in its copy
        # section without a [SourceDisksFiles] declaration: the
        # copyfiles closure check must reject it.
        text = (
            VALID_INF.replace(
                "DefaultDestDir = 13\n",
                "DefaultDestDir = 13\nUmdCopyDest = 11\n",
            )
            .replace(
                "CopyFiles = CopyDest\n",
                "CopyFiles = CopyDest, UmdCopyDest\n",
            )
            .replace(
                "[Strings]",
                "[UmdCopyDest]\nnvdriver_umd64.dll\n\n[Strings]",
            )
        )
        result = validate_text(text, source="synthetic-umd-undeclared.inf")
        self.assertFalse(result["ok"])
        self.assertIn("copyfiles", failing_checks(result))
        self.assertTrue(
            any(
                "nvdriver_umd64.dll" in e
                for e in result["errors_by_check"]["copyfiles"]
            ),
            result["errors"],
        )

    def test_undeclared_copyfiles_entry_fails(self):
        text = VALID_INF.replace(
            "[CopyDest]\nnvdriver_wddm.sys\n",
            "[CopyDest]\nnvdriver_wddm.sys\nundeclared_helper.sys\n",
        )
        self.assertIn("undeclared_helper.sys", text)
        result = validate_text(text, source="synthetic-undeclared.inf")
        self.assertFalse(result["ok"])
        self.assertIn("copyfiles", failing_checks(result))
        self.assertTrue(
            any(
                "undeclared_helper.sys" in e
                for e in result["errors_by_check"]["copyfiles"]
            ),
            result["errors"],
        )

    def test_cli_text_mode_reports_failure(self):
        proc = run_cli("--json")  # baseline CLI sanity, replaced below
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        import tempfile

        bad = VALID_INF.replace(
            "nvdriver_wddm.sys = 1\n",
            "nvdriver_wddm.sys = 1\ngsp_firmware.bin = 1\n",
        )
        with tempfile.NamedTemporaryFile(
            "w", suffix=".inf", delete=False, encoding="utf-8"
        ) as handle:
            handle.write(bad)
            bad_path = handle.name
        try:
            proc = run_cli(bad_path)
        finally:
            Path(bad_path).unlink(missing_ok=True)
        self.assertNotEqual(proc.returncode, 0, proc.stdout)
        self.assertIn("FAILED", proc.stdout)
        self.assertIn("clean_room", proc.stdout)


if __name__ == "__main__":
    unittest.main()
