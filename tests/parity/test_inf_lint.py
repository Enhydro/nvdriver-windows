#!/usr/bin/env python3
"""Unit tests for the offline Windows INF lint (`tools/check_inf_lint.py`).

Covers the real `packaging/inf/nvdriver_wddm.inf` (must pass) and
synthetic passing/broken fixtures for each rule: `[Version]`
completeness/values, TargetOSVersion decorations, run-from-DriverStore
DIRID 13 constraints, section/string/copy/service references,
SourceDisksNames/SourceDisksFiles syntax, and offline
ERROR_WRONG_INF_STYLE triggers.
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

from check_inf_lint import validate_inf, validate_text  # noqa: E402
import run_offline_parity_checks as runner  # noqa: E402

REAL_INF = ROOT / "packaging" / "inf" / "nvdriver_wddm.inf"
TOOL = ROOT / "tools" / "check_inf_lint.py"

VALID_INF = r"""[Version]
Signature   = "$Windows NT$"
Class       = Display
ClassGuid   = {4d36e968-e325-11ce-bfc1-08002be10318}
Provider    = %ProviderName%
DriverVer   = 01/02/2026,1.0.0.0
CatalogFile = nvdriver_wddm.cat
PnpLockdown = 1

[DestinationDirs]
DefaultDestDir = 13

[SourceDisksNames]
1 = %DiskName%

[SourceDisksFiles]
nvdriver_wddm.sys = 1

[Manufacturer]
%ProviderName% = Models,NTamd64.10.0...17763

[Models.NTamd64.10.0...17763]
%DESC% = Install, PCI\VEN_10DE&DEV_1234

[Install]
CopyFiles = CopyDest
AddReg    = InstallReg

[Install.HW]
AddReg = HwReg

[Install.Services]
AddService = nvdriver_wddm, 0x00000002, ServiceInstall

[CopyDest]
nvdriver_wddm.sys

[InstallReg]
HKR,, AdapterString, 0x00000000, %DESC%

[HwReg]
HKR, "Interrupt Management",, 0x00000010

[ServiceInstall]
DisplayName   = %ServiceDesc%
ServiceType   = 1
StartType     = 3
ErrorControl  = 1
ServiceBinary = %13%\nvdriver_wddm.sys

[Strings]
ProviderName = "nvdriver-windows (Open Source)"
DiskName     = "nvdriver-windows Installation Media"
ServiceDesc  = "nvdriver-windows Test Service"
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

    def test_real_inf_has_no_quoted_empty_source_path(self):
        # Regression guard for the SourceDisksNames defect fixed by this lane.
        text = REAL_INF.read_text(encoding="utf-8-sig")
        self.assertNotIn(',,,""', text)
        self.assertIn("1 = %DiskName%", text)

    def test_cli_default_path_passes_and_prints_citations(self):
        proc = run_cli()
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("PASSED", proc.stdout)
        self.assertIn("learn.microsoft.com", proc.stdout)

    def test_cli_json_passes(self):
        proc = run_cli(str(REAL_INF), "--json")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertTrue(report["ok"])
        self.assertEqual(report["errors"], [])
        self.assertEqual(
            set(report["checks"]),
            {
                "version",
                "decoration",
                "run_from_store",
                "section_references",
                "source_disks",
                "wrong_inf_style",
            },
        )
        for name, urls in report["citations"].items():
            self.assertTrue(urls, name)
            for url in urls:
                self.assertIn("learn.microsoft.com", url)


class SyntheticFixtureTests(unittest.TestCase):
    def test_valid_synthetic_inf_passes(self):
        result = validate_text(VALID_INF, source="synthetic-valid.inf")
        self.assertTrue(result["ok"], result["errors"])

    # --- [Version] completeness and values -------------------------------
    def test_missing_required_version_key_fails(self):
        for key in (
            "Signature",
            "Class",
            "ClassGuid",
            "Provider",
            "DriverVer",
            "CatalogFile",
        ):
            with self.subTest(key=key):
                lines = [
                    line
                    for line in VALID_INF.splitlines()
                    if not line.strip().lower().startswith(key.lower() + " ")
                    and not line.strip().lower().startswith(key.lower() + "=")
                ]
                result = validate_text("\n".join(lines) + "\n")
                self.assertFalse(result["ok"])
                self.assertIn("version", failing_checks(result))
                self.assertTrue(
                    any(key.lower() in e.lower() for e in result["errors_by_check"]["version"]),
                    result["errors"],
                )

    def test_display_class_guid_mismatch_fails_version(self):
        text = VALID_INF.replace(
            "ClassGuid   = {4d36e968-e325-11ce-bfc1-08002be10318}",
            "ClassGuid   = {00000000-0000-0000-0000-000000000000}",
        )
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertIn("version", failing_checks(result))
        self.assertTrue(any("Class=Display" in e for e in result["errors_by_check"]["version"]))

    def test_malformed_classguid_fails_version(self):
        text = VALID_INF.replace(
            "ClassGuid   = {4d36e968-e325-11ce-bfc1-08002be10318}",
            "ClassGuid   = not-a-guid",
        )
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertTrue(any("ClassGuid" in e for e in result["errors_by_check"]["version"]))

    def test_invalid_driverver_date_and_version_fail(self):
        cases = (
            ("02/30/2026,1.0.0.0", "not a real calendar date"),
            ("01/02/2026,1.0.0.70000", "< 65535"),
            ("01/02/2026,1.0.0", "four numeric components"),
            ("01/02/2026,0.0.0.0", "0.0.0.0"),
        )
        for value, needle in cases:
            with self.subTest(value=value):
                text = VALID_INF.replace("01/02/2026,1.0.0.0", value)
                result = validate_text(text)
                self.assertFalse(result["ok"])
                self.assertIn("version", failing_checks(result))
                self.assertTrue(
                    any(needle in e for e in result["errors_by_check"]["version"]),
                    result["errors"],
                )

    def test_catalog_file_listed_in_source_disks_files_fails(self):
        text = VALID_INF.replace(
            "nvdriver_wddm.sys = 1\n",
            "nvdriver_wddm.sys = 1\nnvdriver_wddm.cat = 1\n",
        )
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertTrue(
            any("CatalogFile" in e for e in result["errors_by_check"]["version"])
        )

    # --- decoration -------------------------------------------------------
    def test_invalid_decoration_variants_fail(self):
        cases = (
            ("NTamd64.10.0...17763", "NTz80.10.0...17763", "architecture"),
            ("NTamd64.10.0...17763", "NTamd64.10.0...10240", "14310"),
            ("NTamd64.10.0...17763", "NTamd64.10.0...17763.1", "too many"),
            ("NTamd64.10.0...17763", "NONDECORATION", "does not start with NT"),
        )
        for old, new, needle in cases:
            with self.subTest(new=new):
                text = VALID_INF.replace(old, new)
                result = validate_text(text)
                self.assertFalse(result["ok"])
                self.assertIn("decoration", failing_checks(result))
                self.assertTrue(
                    any(needle in e for e in result["errors_by_check"]["decoration"]),
                    result["errors"],
                )

    def test_decoration_requires_matching_models_section(self):
        text = VALID_INF.replace("[Models.NTamd64.10.0...17763]", "[Models]")
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertIn("decoration", failing_checks(result))
        self.assertTrue(
            any("Models section" in e for e in result["errors_by_check"]["decoration"])
        )

    # --- run-from-DriverStore --------------------------------------------
    def test_default_destdir_must_be_13(self):
        text = VALID_INF.replace("DefaultDestDir = 13", "DefaultDestDir = 12")
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertIn("run_from_store", failing_checks(result))
        self.assertTrue(
            any("DefaultDestDir" in e for e in result["errors_by_check"]["run_from_store"])
        )

    def test_source_subdir_must_match_destination_subdir_for_dirid_13(self):
        text = VALID_INF.replace(
            "nvdriver_wddm.sys = 1\n",
            "nvdriver_wddm.sys = 1, \\x64\n",
        )
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertIn("run_from_store", failing_checks(result))
        self.assertTrue(
            any(
                "subdir mismatch" in e
                for e in result["errors_by_check"]["run_from_store"]
            ),
            result["errors"],
        )

    def test_matching_subdirs_pass_run_from_store(self):
        text = VALID_INF.replace(
            "DefaultDestDir = 13\n",
            "DefaultDestDir = 13, \\x64\n",
        ).replace(
            "nvdriver_wddm.sys = 1\n",
            "nvdriver_wddm.sys = 1, \\x64\n",
        )
        result = validate_text(text)
        self.assertTrue(result["ok"], result["errors"])

    def test_copyfiles_rename_under_dirid_13_fails(self):
        text = VALID_INF.replace(
            "[CopyDest]\nnvdriver_wddm.sys\n",
            "[CopyDest]\nrenamed.sys, nvdriver_wddm.sys\n",
        )
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertIn("run_from_store", failing_checks(result))
        self.assertTrue(
            any("rename" in e for e in result["errors_by_check"]["run_from_store"])
        )

    def test_delfiles_on_dirid_13_fails(self):
        text = VALID_INF.replace(
            "AddReg    = InstallReg\n",
            "AddReg    = InstallReg\nDelFiles  = DeleteDest\n",
        ).replace(
            "DefaultDestDir = 13\n",
            "DefaultDestDir = 13\nDeleteDest = 13\n",
        ).replace(
            "[Strings]",
            "[DeleteDest]\nnvdriver_wddm.sys\n\n[Strings]",
        )
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertIn("run_from_store", failing_checks(result))
        self.assertTrue(
            any(
                "DelFiles on DIRID 13" in e
                for e in result["errors_by_check"]["run_from_store"]
            ),
            result["errors"],
        )

    def test_delfiles_touching_dirid_13_file_fails(self):
        text = VALID_INF.replace(
            "AddReg    = InstallReg\n",
            "AddReg    = InstallReg\nDelFiles  = DeleteDest\n",
        ).replace(
            "DefaultDestDir = 13\n",
            "DefaultDestDir = 13\nDeleteDest = 11\n",
        ).replace(
            "[Strings]",
            "[DeleteDest]\nnvdriver_wddm.sys\n\n[Strings]",
        )
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertTrue(
            any(
                "touches DIRID 13 file" in e
                for e in result["errors_by_check"]["run_from_store"]
            ),
            result["errors"],
        )

    def test_renfiles_on_dirid_13_file_fails(self):
        text = VALID_INF.replace(
            "AddReg    = InstallReg\n",
            "AddReg    = InstallReg\nRenFiles  = RenameDest\n",
        ).replace(
            "DefaultDestDir = 13\n",
            "DefaultDestDir = 13\nRenameDest = 11\n",
        ).replace(
            "[Strings]",
            "[RenameDest]\nnvdriver_wddm.sys\n\n[Strings]",
        )
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertTrue(
            any(
                "RenFiles" in e and "touches DIRID 13 file" in e
                for e in result["errors_by_check"]["run_from_store"]
            ),
            result["errors"],
        )

    def test_service_binary_must_match_copied_dirid_file(self):
        bad_path = VALID_INF.replace(
            "ServiceBinary = %13%\\nvdriver_wddm.sys",
            "ServiceBinary = %12%\\nvdriver_wddm.sys",
        )
        result = validate_text(bad_path)
        self.assertFalse(result["ok"])
        self.assertIn("run_from_store", failing_checks(result))
        self.assertTrue(
            any(
                "DIRID 12" in e
                for e in result["errors_by_check"]["run_from_store"]
            ),
            result["errors"],
        )
        malformed = VALID_INF.replace(
            "ServiceBinary = %13%\\nvdriver_wddm.sys",
            "ServiceBinary = nvdriver_wddm.sys",
        )
        result = validate_text(malformed)
        self.assertFalse(result["ok"])
        self.assertTrue(
            any(
                "%dirid%\\filename" in e
                for e in result["errors_by_check"]["run_from_store"]
            )
        )

    # --- section references ----------------------------------------------
    def test_unresolved_section_references_fail(self):
        cases = (
            ("AddReg    = InstallReg", "AddReg    = MissingReg"),
            ("CopyFiles = CopyDest", "CopyFiles = MissingCopy"),
            (
                "AddService = nvdriver_wddm, 0x00000002, ServiceInstall",
                "AddService = nvdriver_wddm, 0x00000002, MissingService",
            ),
        )
        for old, new in cases:
            with self.subTest(new=new):
                result = validate_text(VALID_INF.replace(old, new))
                self.assertFalse(result["ok"])
                self.assertIn("section_references", failing_checks(result))
                self.assertTrue(
                    any(
                        "missing" in e
                        for e in result["errors_by_check"]["section_references"]
                    ),
                    result["errors"],
                )

    def test_undefined_string_token_fails(self):
        text = VALID_INF.replace("%DESC% = Install", "%UNDEFINED_DESC% = Install")
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertIn("section_references", failing_checks(result))
        self.assertTrue(
            any(
                "UNDEFINED_DESC" in e
                for e in result["errors_by_check"]["section_references"]
            ),
            result["errors"],
        )

    def test_copyfiles_undeclared_file_fails(self):
        text = VALID_INF.replace(
            "[CopyDest]\nnvdriver_wddm.sys\n",
            "[CopyDest]\nnvdriver_wddm.sys\nghost.sys\n",
        )
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertIn("section_references", failing_checks(result))
        self.assertTrue(
            any(
                "ghost.sys" in e
                for e in result["errors_by_check"]["section_references"]
            ),
            result["errors"],
        )

    def test_missing_service_required_key_fails(self):
        text = VALID_INF.replace("ErrorControl  = 1\n", "")
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertIn("section_references", failing_checks(result))
        self.assertTrue(
            any(
                "errorcontrol" in e
                for e in result["errors_by_check"]["section_references"]
            ),
            result["errors"],
        )

    def test_models_missing_install_section_fails(self):
        text = VALID_INF.replace(
            "%DESC% = Install, PCI\\VEN_10DE&DEV_1234",
            "%DESC% = MissingInstall, PCI\\VEN_10DE&DEV_1234",
        )
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertIn("section_references", failing_checks(result))
        self.assertTrue(
            any(
                "MissingInstall" in e
                for e in result["errors_by_check"]["section_references"]
            )
        )

    def test_duplicate_section_header_fails(self):
        text = VALID_INF.replace("[Strings]", "[Install]\n\n[Strings]")
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertIn("section_references", failing_checks(result))
        self.assertTrue(
            any(
                "duplicate section" in e
                for e in result["errors_by_check"]["section_references"]
            )
        )

    # --- SourceDisksNames / SourceDisksFiles -----------------------------
    def test_quoted_empty_source_path_fails_source_disks(self):
        # The real pre-fix INF shape: 1 = %DiskName%,,,""
        text = VALID_INF.replace("1 = %DiskName%", '1 = %DiskName%,,,""')
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertIn("source_disks", failing_checks(result))
        self.assertTrue(
            any(
                "quoted empty path" in e
                for e in result["errors_by_check"]["source_disks"]
            ),
            result["errors"],
        )

    def test_invalid_source_path_not_starting_backslash_fails(self):
        text = VALID_INF.replace("1 = %DiskName%", "1 = %DiskName%,,,x64")
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertIn("source_disks", failing_checks(result))
        self.assertTrue(
            any(
                "invalid path" in e
                for e in result["errors_by_check"]["source_disks"]
            )
        )

    def test_source_path_with_backslash_subdir_passes(self):
        text = VALID_INF.replace("1 = %DiskName%", "1 = %DiskName%,,,\\x64")
        result = validate_text(text)
        self.assertTrue(result["ok"], result["errors"])

    def test_unknown_source_disk_id_fails(self):
        text = VALID_INF.replace("nvdriver_wddm.sys = 1\n", "nvdriver_wddm.sys = 2\n")
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertIn("source_disks", failing_checks(result))
        self.assertTrue(
            any(
                "disk ID 2" in e
                for e in result["errors_by_check"]["source_disks"]
            )
        )

    def test_duplicate_source_filename_fails(self):
        text = VALID_INF.replace(
            "nvdriver_wddm.sys = 1\n",
            "nvdriver_wddm.sys = 1\nNvDriver_WDDM.SYS = 1\n",
        )
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertIn("source_disks", failing_checks(result))
        self.assertTrue(
            any(
                "duplicate [SourceDisksFiles]" in e
                for e in result["errors_by_check"]["source_disks"]
            )
        )

    # --- ERROR_WRONG_INF_STYLE offline triggers --------------------------
    def test_wrong_signature_fails_wrong_inf_style(self):
        text = VALID_INF.replace('"$Windows NT$"', '"$Windows 95$"')
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertIn("wrong_inf_style", failing_checks(result))
        self.assertTrue(
            any(
                "ERROR_WRONG_INF_STYLE" in e
                for e in result["errors_by_check"]["wrong_inf_style"]
            ),
            result["errors"],
        )

    def test_missing_version_section_fails_wrong_inf_style(self):
        text = VALID_INF.replace(
            "[Version]\nSignature   = \"$Windows NT$\"\n"
            "Class       = Display\n"
            "ClassGuid   = {4d36e968-e325-11ce-bfc1-08002be10318}\n"
            "Provider    = %ProviderName%\n"
            "DriverVer   = 01/02/2026,1.0.0.0\n"
            "CatalogFile = nvdriver_wddm.cat\n"
            "PnpLockdown = 1\n\n",
            "",
        )
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertIn("wrong_inf_style", failing_checks(result))
        self.assertTrue(
            any(
                "missing [Version]" in e
                for e in result["errors_by_check"]["wrong_inf_style"]
            )
        )

    def test_malformed_section_header_fails_wrong_inf_style(self):
        text = VALID_INF.replace("[Strings]", "[Broken\n\n[Strings]")
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertIn("wrong_inf_style", failing_checks(result))
        self.assertTrue(
            any(
                "malformed section header" in e
                for e in result["errors_by_check"]["wrong_inf_style"]
            )
        )

    def test_defaultinstall_alongside_manufacturer_fails(self):
        text = VALID_INF.replace(
            "[Strings]",
            "[DefaultInstall]\nCopyFiles = CopyDest\n\n[Strings]",
        )
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertIn("wrong_inf_style", failing_checks(result))
        self.assertTrue(
            any(
                "DefaultInstall" in e
                for e in result["errors_by_check"]["wrong_inf_style"]
            )
        )

    def test_entry_outside_section_fails_wrong_inf_style(self):
        text = "Orphan = 1\n" + VALID_INF
        result = validate_text(text)
        self.assertFalse(result["ok"])
        self.assertIn("wrong_inf_style", failing_checks(result))
        self.assertTrue(
            any(
                "entry outside any section" in e
                for e in result["errors_by_check"]["wrong_inf_style"]
            )
        )

    # --- CLI --------------------------------------------------------------
    def test_cli_broken_fixture_returns_1_and_json_failure(self):
        bad = VALID_INF.replace('"$Windows NT$"', '"$Windows 95$"')
        with tempfile.NamedTemporaryFile(
            "w", suffix=".inf", delete=False, encoding="utf-8"
        ) as handle:
            handle.write(bad)
            path = handle.name
        try:
            proc = run_cli(path, "--json")
        finally:
            Path(path).unlink(missing_ok=True)
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertFalse(report["ok"])
        self.assertFalse(report["checks"]["wrong_inf_style"])
        self.assertTrue(report["errors"])

    def test_cli_missing_file_returns_2(self):
        proc = run_cli("/nonexistent/nope.inf")
        self.assertEqual(proc.returncode, 2, proc.stdout + proc.stderr)
        self.assertIn("not found", proc.stdout)


class ScorecardWiringTests(unittest.TestCase):
    """Check #38 registration and fail-closed RED-mutant behavior."""

    def _temp_repo(self, inf_text: str) -> Path:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = Path(tmp.name)
        shutil.copytree(ROOT / "tools" / "inf_lint", root / "tools" / "inf_lint")
        shutil.copyfile(TOOL, root / "tools" / "check_inf_lint.py")
        inf_dir = root / "packaging" / "inf"
        inf_dir.mkdir(parents=True)
        (inf_dir / "nvdriver_wddm.inf").write_text(inf_text, encoding="utf-8")
        return root

    def test_scorecard_check_passes_on_real_inf(self):
        entry = runner._check_inf_lint(ROOT)
        self.assertEqual(entry["name"], "inf_lint")
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(entry["checks_passed"], 6)
        self.assertEqual(entry["checks_total"], 6)
        self.assertEqual(entry["error_count"], 0)

    def test_scorecard_check_turns_red_on_broken_inf_mutant(self):
        real_text = REAL_INF.read_text(encoding="utf-8-sig")
        broken = real_text.replace(
            'Signature   = "$WINDOWS NT$"', 'Signature   = "$Windows 95$"'
        )
        self.assertNotEqual(broken, real_text)
        root = self._temp_repo(broken)
        entry = runner._check_inf_lint(root)
        self.assertFalse(entry["ok"], entry)
        self.assertEqual(entry["exit_code"], 1)
        self.assertEqual(entry["checks_passed"], 5)
        self.assertEqual(entry["checks_total"], 6)
        self.assertEqual(entry["error_count"], 1)
        self.assertIn("errors=1", entry["detail"])
        self.assertFalse(runner.summarize_checks([entry])["ok"])

    def test_validate_all_runs_inf_lint_before_build(self):
        text = (ROOT / "tools" / "validate_all.ps1").read_text(encoding="utf-8")
        self.assertIn("check_inf_lint.py", text)
        self.assertIn("5/7 offline INF lint", text)
        self.assertIn("6/7 build pure-Rust WDDM .sys", text)
        self.assertIn("7/7 PE32+ kernel hygiene gate", text)
        self.assertIn("ALL 7/7 VALIDATION GATES PASSED", text)
        lint_pos = text.index("check_inf_lint.py")
        build_pos = text.index("build_sys.ps1")
        self.assertLess(lint_pos, build_pos)
        self.assertIn("throw \"Validation step '$Name' failed", text)

    def test_package_driver_lints_staged_copy_and_optional_infverif(self):
        text = (ROOT / "tools" / "package_driver.ps1").read_text(encoding="utf-8")
        for needle in (
            "check_inf_lint.py",
            "Invoke-StagedInfLint $StagedInf \"staged-copy\"",
            "Invoke-StagedInfLint $StagedInf \"staged-umd\"",
            "Invoke-StagedInfLint $StagedInf \"staged-host-umd\"",
            "Invoke-OptionalInfVerif $StagedInf",
            "Get-Command \"infverif.exe\"",
            "[SKIPPED] infverif /v",
            "& $InfVerif.Source /v $InfFile",
            "throw \"infverif /v failed on $InfFile ($LASTEXITCODE)\"",
        ):
            self.assertIn(needle, text, needle)
        copy_pos = text.index("Copy-Item -Force $InfPath $StagedInf")
        copy_lint_pos = text.index('Invoke-StagedInfLint $StagedInf "staged-copy"')
        umd_stage_pos = text.index("stage_umd_inf.py")
        umd_lint_pos = text.index('Invoke-StagedInfLint $StagedInf "staged-umd"')
        host_write_pos = text.index("[System.IO.File]::WriteAllText($StagedInf, $txt)")
        host_lint_pos = text.index('Invoke-StagedInfLint $StagedInf "staged-host-umd"')
        verif_pos = text.index("Invoke-OptionalInfVerif $StagedInf")
        self.assertLess(copy_pos, copy_lint_pos)
        self.assertLess(umd_stage_pos, umd_lint_pos)
        self.assertLess(host_write_pos, host_lint_pos)
        self.assertLess(host_lint_pos, verif_pos)

    def test_vfio_sync_scripts_include_inf_lint_package(self):
        for rel in (
            "tools/vfio/build-umd-and-cpl.sh",
            "tools/vfio/gate-and-package.sh",
        ):
            with self.subTest(script=rel):
                text = (ROOT / rel).read_text(encoding="utf-8")
                self.assertIn("check_inf_lint.py", text)
                self.assertIn("inf_lint", text)


if __name__ == "__main__":
    unittest.main()
