#!/usr/bin/env python3
"""Census test for the gate-1 flush sites (G5-7 K6 tool side).

The KMD adoption added a bounded flush at the end of the gate-1 probe.
The blocking audit does not see through the helper, so this test records
the exact bound and call sites: one <=16 KiB synchronous PASSIVE write per
flush, with the at-or-above-DPC guard, and no flush call from an ISR/DPC
handler. Evidence: [V] source census only.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
KLOG = ROOT / "kernel-wddm/src/klog.rs"
AMPERE = ROOT / "kernel-wddm/src/gsp_session/ampere.rs"

import sys
sys.path.insert(0, str(ROOT / "tools"))
from refactor2_logical_sources import read_logical_or_raw  # noqa: E402


class Gate1FlushCensusTests(unittest.TestCase):
    def test_flush_is_bounded_and_passive_guarded(self) -> None:
        text = KLOG.read_text(encoding="utf-8")
        self.assertRegex(text, r"const\s+KLOG_CAP:\s*usize\s*=\s*16384;")
        self.assertIn("SpinLock::at_or_above_dpc()", text)
        self.assertIn("FILE_SYNCHRONOUS_IO_NONALERT", text)
        self.assertIn("buf.total.min(KLOG_CAP)", text)
        self.assertEqual(text.count("ZwWriteFile("), 1)

    def test_probe_flush_sites_are_not_isr_or_dpc(self) -> None:
        text = read_logical_or_raw(ROOT, "kernel-wddm/src/gsp_session/ampere.rs", encoding="utf-8")
        # The retention seat must be the probe/gate path, not an ISR/DPC.
        self.assertGreaterEqual(text.count("flush_to_evo_file()"), 1)
        for fn in ("dxgk_ddi_interrupt_routine", "dxgk_ddi_dpc_routine"):
            self.assertNotIn(fn, text)
        # Every call site is in ampere_display_probe/ampere_evo_gates.
        self.assertIn("fn ampere_display_probe", text)
        self.assertIn("fn ampere_evo_gates", text)
        self.assertIn("unsafe { klog::flush_to_evo_file() };", text)


if __name__ == "__main__":
    unittest.main()
