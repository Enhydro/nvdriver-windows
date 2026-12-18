#!/usr/bin/env python3
"""Static fail-closed pins for package_driver.ps1 and remote packaging env.

No PowerShell or VM execution: asserts the NV_FULL_WDDM guard runs before
staging, x64 inf2cat is required and invoked, -Sign requires and signs the
generated catalog alongside the .sys, build-umd-and-cpl.sh sets the remote
NV_FULL_WDDM=1 before packaging, and the hand-written docs no longer call
the catalog optional or a missing inf2cat only a warning.
"""

from __future__ import annotations

import subprocess
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PACKAGE_DRIVER = ROOT / "tools" / "package_driver.ps1"
BUILD_UMD = ROOT / "tools" / "vfio" / "build-umd-and-cpl.sh"
INSTALL_DOC = ROOT / "docs" / "INSTALL.md"
RESUME_DOC = ROOT / "docs" / "WINDOWS_HOST_RESUME_GUIDE.md"
BRINGUP_DOC = ROOT / "docs" / "GPU_BRINGUP_GUIDE.md"


class PackageDriverFailClosedTests(unittest.TestCase):
    def setUp(self) -> None:
        self.src = PACKAGE_DRIVER.read_text(encoding="utf-8")

    def test_full_wddm_guard_throws_before_any_staging(self) -> None:
        guard = 'if ($env:NV_FULL_WDDM -ne "1") {'
        self.assertIn(guard, self.src)
        start = self.src.index(guard)
        guard_block = self.src[start:self.src.index("\n}", start) + 2]
        self.assertIn("throw", guard_block)
        self.assertIn("NV_FULL_WDDM=1 is required", guard_block)
        for staging in (
            'New-Item -ItemType Directory -Force -Path $OutDir',
            "Copy-Item -Force $SysPath",
            "Copy-Item -Force $InfPath",
            "Copy-Item -Force $UmdPath",
            "Copy-Item -Force $CplPath",
        ):
            with self.subTest(staging=staging):
                self.assertLess(start, self.src.index(staging))

    def test_inf2cat_selected_only_from_x64_path(self) -> None:
        start = self.src.index("$Inf2Cat = Get-ChildItem")
        end = self.src.index("$SignTool = Get-ChildItem")
        block = self.src[start:end]
        self.assertIn('-Filter "inf2cat.exe"', block)
        self.assertIn('Where-Object { $_.FullName -match "x64" }', block)
        self.assertIn("Select-Object -First 1 -ExpandProperty FullName", block)

    def test_missing_x64_inf2cat_throws_even_without_sign(self) -> None:
        start = self.src.index("if (-not $Inf2Cat) {")
        block = self.src[start:self.src.index("\n}", start) + 2]
        self.assertIn("throw", block)
        self.assertIn("x64 WDK inf2cat.exe not found", block)
        self.assertNotIn('Write-Warning "WDK inf2cat', self.src)
        self.assertNotIn("if ($Inf2Cat) {", self.src)
        self.assertLess(start, self.src.index("if ($Sign) {"))

    def test_inf2cat_os_list_unchanged(self) -> None:
        self.assertEqual(self.src.count("/os:"), 1)
        self.assertIn(
            "& $Inf2Cat /driver:$OutDir /os:10_VB_X64 /verbose", self.src
        )

    def test_sign_requires_catalog_and_signs_sys_and_cat(self) -> None:
        self.assertIn("if (-not (Test-Path $CatPath)) {", self.src)
        start = self.src.index("if (-not (Test-Path $CatPath)) {")
        block = self.src[start:self.src.index("\n    }", start) + 6]
        self.assertIn("throw", block)
        self.assertIn("catalog required by -Sign", block)
        self.assertIn(
            '$CatPath = Join-Path $OutDir "nvdriver_wddm.cat"', self.src
        )
        self.assertIn(
            '$Targets = @((Join-Path $OutDir "nvdriver_wddm.sys"), $CatPath)',
            self.src,
        )
        self.assertNotIn(
            'if (Test-Path $CatPath) { $Targets += $CatPath }', self.src
        )
        self.assertIn("foreach ($t in $Targets)", self.src)
        self.assertIn(
            "& $SignTool sign /v /fd SHA256 $SignStoreArg /s My "
            "/sha1 $Cert.Thumbprint $t",
            self.src,
        )


class RemotePackagingAndDocsTests(unittest.TestCase):
    def test_build_umd_remote_sets_full_wddm_before_package_call(self) -> None:
        text = BUILD_UMD.read_text(encoding="utf-8")
        assign = "$env:NV_FULL_WDDM = '1'"
        self.assertEqual(text.count(assign), 1)
        self.assertNotIn("__NV_FULL_WDDM__", text)
        self.assertLess(
            text.index(assign),
            text.index("File tools\\package_driver.ps1 @pkgArgs"),
        )
        proc = subprocess.run(
            ["bash", "-n", str(BUILD_UMD)],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)

    def test_handwritten_docs_no_longer_optional_catalog_or_warning(self) -> None:
        install = INSTALL_DOC.read_text(encoding="utf-8")
        resume = RESUME_DOC.read_text(encoding="utf-8")
        bringup = BRINGUP_DOC.read_text(encoding="utf-8")

        self.assertNotIn("when WDK `inf2cat.exe` is present", install)
        self.assertIn("the generated `nvdriver_wddm.cat`", install)
        self.assertIn("fails closed if either is missing", install)

        self.assertNotIn("skipped with only a warning", resume)
        self.assertNotIn("runs Inf2Cat if found", resume)
        self.assertIn("throws when x64 `inf2cat.exe` is missing", resume)
        self.assertIn(
            "requires x64 `Inf2Cat.exe` and runs it (throwing if missing)",
            resume,
        )

        self.assertNotIn("when generated, the `.cat`", bringup)
        self.assertIn("the generated `.cat`", bringup)
        self.assertIn(
            "throwing if `nvdriver_wddm.cat` was not produced", bringup
        )


if __name__ == "__main__":
    unittest.main()
