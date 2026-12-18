#!/usr/bin/env python3
"""Static pins: tools/build_sys.ps1 fails closed unless NV_FULL_WDDM=1.

The display-only default build is not an accepted gate output (B ruling on
the d5f7202f follow-up): build_sys.ps1 must throw before any cargo build
when NV_FULL_WDDM is not exactly "1", and the full-WDDM
``--no-default-features`` flag must be unconditional after the guard.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BUILD_SYS = ROOT / "tools" / "build_sys.ps1"
VALIDATE_ALL = ROOT / "tools" / "validate_all.ps1"


class BuildSysFailClosedTests(unittest.TestCase):
    def setUp(self) -> None:
        self.src = BUILD_SYS.read_text(encoding="utf-8")

    def test_guard_throws_unless_nv_full_wddm_eq_1(self) -> None:
        self.assertIn('$env:NV_FULL_WDDM -ne "1"', self.src)
        self.assertIn("throw", self.src)

    def test_guard_precedes_cargo_build_and_flags_unconditional(self) -> None:
        guard = self.src.index('$env:NV_FULL_WDDM -ne "1"')
        build = self.src.index("cargo build")
        self.assertLess(guard, build)
        # After the guard the full-WDDM flag is assigned unconditionally
        # (no remaining conditional append on the env var).
        self.assertIn('$extra = @("--no-default-features")', self.src)
        self.assertNotIn(
            'if ($env:NV_FULL_WDDM -eq "1")', self.src
        )

    def test_validate_all_still_invokes_build_sys(self) -> None:
        self.assertIn("build_sys.ps1", VALIDATE_ALL.read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
