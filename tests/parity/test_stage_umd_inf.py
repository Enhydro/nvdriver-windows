#!/usr/bin/env python3
"""Unit tests for the staged-INF UMD rewriter (`tools/stage_umd_inf.py`).

Covers rewriting a temp copy of the real INF (tracked template must
stay byte-identical), idempotence, registry replacement, missing
section/key failures, CLI `--json`, and static assertions on the
`-IncludeUmd` wiring in `tools/package_driver.ps1`.
"""

from __future__ import annotations

import json
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from check_inf_hygiene import validate_inf  # noqa: E402
from stage_umd_inf import rewrite_staged_inf, stage_umd_inf_text  # noqa: E402

TOOL = ROOT / "tools" / "stage_umd_inf.py"
REAL_INF = ROOT / "packaging" / "inf" / "nvdriver_wddm.inf"
PACKAGE_PS1 = ROOT / "tools" / "package_driver.ps1"


def section_lines(lines, section_name):
    in_section = False
    collected = []
    for line in lines:
        header = re.match(r"\s*\[([^\]]+)\]\s*$", line)
        if header:
            in_section = header.group(1).strip().lower() == section_name.lower()
            continue
        if in_section:
            collected.append(line)
    return collected


class StageUmdInfTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.dir = Path(self._tmp.name)
        self.staged = self.dir / "staged.inf"
        shutil.copyfile(REAL_INF, self.staged)
        self.template_before = REAL_INF.read_bytes()

    def tearDown(self):
        # The tracked INF template must never be modified by staging.
        self.assertEqual(REAL_INF.read_bytes(), self.template_before)

    def read_staged(self):
        return self.staged.read_text(encoding="utf-8")

    def test_rewrite_real_inf_copy_passes_hygiene(self):
        report = rewrite_staged_inf(self.staged)
        self.assertTrue(report["ok"], report["errors"])
        # P4-9: check_inf_hygiene allowlists nvdriver_umd64.dll itself,
        # so the staged INF passes raw validate_inf() directly with
        # zero clean_room errors — no stager-side filtering involved.
        hygiene = report["hygiene"]
        self.assertTrue(hygiene["ok"], hygiene)
        for check in (
            "clean_room",
            "required_sections",
            "driverver",
            "pci_ids",
            "copyfiles",
        ):
            self.assertTrue(hygiene["checks"][check], hygiene["checks"])
        self.assertEqual(report["umd_allowlisted_clean_room_errors"], [])
        lint = report["lint"]
        self.assertIsNotNone(lint)
        self.assertTrue(lint["ok"], lint)
        self.assertEqual(lint["errors"], [])
        self.assertEqual(
            set(lint["checks"]),
            {
                "version",
                "decoration",
                "run_from_store",
                "section_references",
                "source_disks",
                "wrong_inf_style",
            },
        )

        # Independent re-validation of the staged file on disk.
        raw = validate_inf(self.staged)
        self.assertTrue(raw["ok"], raw["errors"])
        self.assertEqual(raw["errors_by_check"]["clean_room"], [])

        text = self.read_staged()
        self.assertEqual(text.count("nvdriver_umd64.dll = 1"), 1)
        # P4-14: UMD lives ONLY in its own DIRID-11 copy section; the
        # KMD copy section is unchanged (DefaultDestDir=13 DriverStore).
        kmd_lines = [
            l.strip()
            for l in section_lines(text.splitlines(), "NvDriver_KMD_CopyFiles")
            if l.strip()
        ]
        self.assertEqual(kmd_lines, ["nvdriver_wddm.sys"])
        umd_lines = [
            l.strip()
            for l in section_lines(text.splitlines(), "NvDriver_UMD_CopyFiles")
            if l.strip()
        ]
        self.assertEqual(umd_lines, ["nvdriver_umd64.dll"])
        dest_lines = [
            l.strip()
            for l in section_lines(text.splitlines(), "DestinationDirs")
            if l.strip()
        ]
        self.assertIn("DefaultDestDir = 13", dest_lines)
        self.assertIn("NvDriver_UMD_CopyFiles = 11", dest_lines)
        self.assertIn(
            "CopyFiles    = NvDriver_KMD_CopyFiles, NvDriver_UMD_CopyFiles",
            text.splitlines(),
        )

    def test_registry_values_replaced_clean_room(self):
        report = rewrite_staged_inf(self.staged)
        self.assertTrue(report["ok"], report["errors"])
        lines = self.read_staged().splitlines()
        installed = [
            l for l in lines
            if l.strip().startswith("HKR") and "InstalledDisplayDrivers," in l
        ]
        usermode = [
            l for l in lines
            if l.strip().startswith("HKR") and "UserModeDriverName," in l
        ]
        self.assertEqual(len(installed), 1)
        self.assertEqual(len(usermode), 1)
        self.assertEqual(installed[0].count('"nvdriver_umd64"'), 4)
        self.assertEqual(usermode[0].count('"nvdriver_umd64.dll"'), 4)
        self.assertNotIn("nvwgf2umx", "\n".join(installed + usermode))

    def test_idempotent_second_run(self):
        first = rewrite_staged_inf(self.staged)
        self.assertTrue(first["ok"], first["errors"])
        text_once = self.read_staged()
        second = rewrite_staged_inf(self.staged)
        self.assertTrue(second["ok"], second["errors"])
        self.assertEqual(self.read_staged(), text_once)
        self.assertEqual(text_once.count("nvdriver_umd64.dll = 1"), 1)
        self.assertEqual(text_once.count("NvDriver_UMD_CopyFiles = 11"), 1)
        self.assertEqual(text_once.count("[NvDriver_UMD_CopyFiles]"), 1)

    def test_old_staged_kmd_umd_entry_migrated_to_umd_section(self):
        # A file staged by the previous stager has the UMD inside the
        # KMD copy section; re-staging must migrate it out.
        text = self.read_staged().replace(
            "[NvDriver_KMD_CopyFiles]\nnvdriver_wddm.sys\n",
            "[NvDriver_KMD_CopyFiles]\nnvdriver_wddm.sys\nnvdriver_umd64.dll\n",
        )
        self.staged.write_text(text, encoding="utf-8")
        report = rewrite_staged_inf(self.staged)
        self.assertTrue(report["ok"], report["errors"])
        staged = self.read_staged()
        kmd_lines = [
            l.strip()
            for l in section_lines(staged.splitlines(), "NvDriver_KMD_CopyFiles")
            if l.strip()
        ]
        self.assertEqual(kmd_lines, ["nvdriver_wddm.sys"])
        umd_lines = [
            l.strip()
            for l in section_lines(staged.splitlines(), "NvDriver_UMD_CopyFiles")
            if l.strip()
        ]
        self.assertEqual(umd_lines, ["nvdriver_umd64.dll"])

    def test_missing_destinationdirs_section_fails_without_writing(self):
        lines = self.read_staged().splitlines()
        kept = []
        skipping = False
        for line in lines:
            if line.strip() == "[DestinationDirs]":
                skipping = True
                continue
            if skipping and line.startswith("["):
                skipping = False
            if not skipping:
                kept.append(line)
        broken = self.dir / "broken_destdirs.inf"
        broken.write_text("\n".join(kept) + "\n", encoding="utf-8")
        before = broken.read_bytes()
        report = rewrite_staged_inf(broken)
        self.assertFalse(report["ok"])
        self.assertTrue(
            any("destinationdirs" in e.lower() for e in report["errors"]),
            report["errors"],
        )
        self.assertEqual(broken.read_bytes(), before)

    def test_disallowed_umd_name_fails_clean_room(self):
        # Any nv*.dll other than the allowlisted nvdriver_umd64.dll
        # must still fail raw hygiene validation strictly.
        report = rewrite_staged_inf(self.staged, umd_name="nvfoo.dll")
        self.assertFalse(report["ok"])
        self.assertFalse(report["hygiene"]["checks"]["clean_room"])
        self.assertTrue(
            any("nvfoo.dll" in e for e in report["hygiene"]["errors"]),
            report["hygiene"]["errors"],
        )

    def test_rewrite_fails_lint_on_broken_signature_mutant(self):
        text = self.read_staged().replace(
            'Signature   = "$WINDOWS NT$"', 'Signature   = "$Windows 95$"'
        )
        self.staged.write_text(text, encoding="utf-8")
        report = rewrite_staged_inf(self.staged)
        self.assertFalse(report["ok"])
        self.assertFalse(report["lint"]["ok"])
        self.assertFalse(report["lint"]["checks"]["wrong_inf_style"])
        self.assertTrue(
            any("wrong_inf_style" in e for e in report["errors"]),
            report["errors"],
        )

    def test_custom_umd_name(self):
        report = rewrite_staged_inf(self.staged, umd_name="custom_umd.dll")
        self.assertTrue(report["ok"], report["errors"])
        text = self.read_staged()
        self.assertIn("custom_umd.dll = 1", text)
        self.assertIn('"custom_umd"', text)
        self.assertIn('"custom_umd.dll"', text)
        umd_lines = [
            l.strip()
            for l in section_lines(text.splitlines(), "NvDriver_UMD_CopyFiles")
            if l.strip()
        ]
        self.assertEqual(umd_lines, ["custom_umd.dll"])

    def test_missing_copyfiles_section_fails_without_writing(self):
        lines = self.read_staged().splitlines()
        kept = []
        skipping = False
        for line in lines:
            if line.strip() == "[NvDriver_KMD_CopyFiles]":
                skipping = True
                continue
            if skipping and line.startswith("["):
                skipping = False
            if not skipping:
                kept.append(line)
        broken = self.dir / "broken.inf"
        broken.write_text("\n".join(kept) + "\n", encoding="utf-8")
        before = broken.read_bytes()
        report = rewrite_staged_inf(broken)
        self.assertFalse(report["ok"])
        self.assertTrue(
            any("nvdriver_kmd_copyfiles" in e.lower() for e in report["errors"]),
            report["errors"],
        )
        self.assertEqual(broken.read_bytes(), before)

    def test_missing_registry_keys_inserted(self):
        # F1 safe subset: the tracked template registers no UMD, so a
        # staged copy legitimately lacks both keys; staging inserts
        # them into the AddReg section with clean-room values.
        lines = [
            l for l in self.read_staged().splitlines()
            if "InstalledDisplayDrivers" not in l
            and "UserModeDriverName" not in l
            and "UserModeDriverNameWow" not in l
        ]
        no_keys = self.dir / "no_registry_keys.inf"
        no_keys.write_text("\n".join(lines) + "\n", encoding="utf-8")
        report = rewrite_staged_inf(no_keys)
        self.assertTrue(report["ok"], report["errors"])
        staged_lines = no_keys.read_text(encoding="utf-8").splitlines()
        installed = [
            l for l in staged_lines
            if l.strip().startswith("HKR") and "InstalledDisplayDrivers," in l
        ]
        usermode = [
            l for l in staged_lines
            if l.strip().startswith("HKR") and "UserModeDriverName," in l
        ]
        self.assertEqual(len(installed), 1)
        self.assertEqual(len(usermode), 1)
        self.assertEqual(installed[0].count('"nvdriver_umd64"'), 4)
        self.assertEqual(usermode[0].count('"nvdriver_umd64.dll"'), 4)
        self.assertNotIn("nvwgf2umx", "\n".join(installed + usermode))

    def test_missing_addreg_section_fails_without_writing(self):
        # Without an AddReg section there is nowhere to insert the
        # registry keys: staging must fail before writing anything.
        lines = self.read_staged().splitlines()
        kept = []
        skipping = False
        for line in lines:
            if line.strip() == "[NvDriver_WDDM_AddReg]":
                skipping = True
                continue
            if skipping and line.startswith("["):
                skipping = False
            if not skipping:
                kept.append(line)
        broken = self.dir / "broken_addreg.inf"
        broken.write_text("\n".join(kept) + "\n", encoding="utf-8")
        before = broken.read_bytes()
        report = rewrite_staged_inf(broken)
        self.assertFalse(report["ok"])
        self.assertTrue(
            any("addreg" in e.lower() for e in report["errors"]),
            report["errors"],
        )
        self.assertEqual(broken.read_bytes(), before)

    def test_stage_text_missing_section_raises(self):
        with self.assertRaises(Exception):
            stage_umd_inf_text("[Version]\nSignature = \"$WINDOWS NT$\"\n")

    def test_cli_json_output(self):
        proc = subprocess.run(
            [sys.executable, str(TOOL), str(self.staged), "--json"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertTrue(report["ok"], report["errors"])
        self.assertEqual(report["umd_name"], "nvdriver_umd64.dll")

    def test_cli_missing_file_exits_2(self):
        proc = subprocess.run(
            [sys.executable, str(TOOL), str(self.dir / "nope.inf"), "--json"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 2, proc.stdout + proc.stderr)
        self.assertFalse(json.loads(proc.stdout)["ok"])


class PackageDriverStaticTests(unittest.TestCase):
    def setUp(self):
        self.text = PACKAGE_PS1.read_text(encoding="utf-8")

    def test_include_umd_switch_and_guard(self):
        self.assertIn("[switch]$IncludeUmd", self.text)
        self.assertIn("$IncludeUmd -and $StageHostUmdData", self.text)
        self.assertIn("mutually exclusive", self.text)
        self.assertIn(r"target\umd\nvdriver_umd64.dll", self.text)
        self.assertIn("tools\\build_umd.ps1", self.text)

    def test_umd_gate_stage_and_sign_wiring(self):
        self.assertIn("check_umd_module.py", self.text)
        self.assertIn("stage_umd_inf.py", self.text)
        self.assertIn(
            '$Targets += (Join-Path $OutDir "nvdriver_umd64.dll")', self.text
        )
        self.assertIn("$LASTEXITCODE -ne 0", self.text)


if __name__ == "__main__":
    unittest.main()
