#!/usr/bin/env python3
"""Parser tests for tools/check_driverentry_frames.py (fixture asm only).

The real guard compiles kernel-wddm for x86_64-pc-windows-msvc and
parses sub-rsp frame sizes; that compile is manual/landing-gate
work. These tests pin the parser logic on synthetic asm so the
attribution rules themselves are regression-tested in the normal
parity suite.
"""

from __future__ import annotations

import importlib.util
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
_spec = importlib.util.spec_from_file_location(
    "check_driverentry_frames", ROOT / "tools" / "check_driverentry_frames.py"
)
assert _spec is not None and _spec.loader is not None
mod = importlib.util.module_from_spec(_spec)
sys.modules[_spec.name] = mod
_spec.loader.exec_module(mod)


class ParseFramesTests(unittest.TestCase):
    def test_single_function_frame(self):
        lines = [
            "DriverEntry:",
            "\tpushq\t%rbp",
            "\tsubq\t$96, %rsp",
            "\taddq\t$96, %rsp",
            "\tretq",
        ]
        self.assertEqual(mod.parse_frames(lines), {"DriverEntry": 96})

    def test_max_per_function_wins(self):
        lines = [
            "foo:",
            "\tsubq\t$2488, %rsp",
            "\tsubq\t$48, %rsp",
            "bar:",
            "\tsubq\t$128, %rsp",
        ]
        frames = mod.parse_frames(lines)
        self.assertEqual(frames["foo"], 2488)
        self.assertEqual(frames["bar"], 128)

    def test_local_labels_do_not_reset_attribution(self):
        lines = [
            "foo:",
            "\tsubq\t$64, %rsp",
            ".LBB0_8:",
            "\tsubq\t$1592, %rsp",
        ]
        self.assertEqual(mod.parse_frames(lines), {"foo": 1592})

    def test_no_sub_means_zero(self):
        lines = ["leaf:", "\tretq"]
        self.assertEqual(mod.parse_frames(lines), {"leaf": 0})


if __name__ == "__main__":
    unittest.main()
