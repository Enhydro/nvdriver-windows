#!/usr/bin/env python3
"""Unit tests for the outside-our-device PCI/bus touch auditor.

Synthetic kernel-wddm fixtures cover own-BAR mapping and BAR
write32 (pass), direct config writes, literal-address mappings,
command-register writes, secondary-bus-reset selection, hw_gate
gating notes, baseline cover/shrink behaviour, and the CLI. The
real-repository class asserts the only violations are the two
baselined SecondaryBusReset priority bits in pci.rs.
"""

from __future__ import annotations

import contextlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from audit_pci_bus_touch import (  # noqa: E402
    audit_pci_bus_touch,
    main,
    write_baseline,
)


def write(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


CLEAN = """\
/// IRQL: PASSIVE_LEVEL.
pub unsafe fn map_bar(bar: u32) -> u32 {
    let p = MmMapIoSpaceEx(bar.physical_address, 0x1000, 0);
    p
}
pub fn poke(bar: &mut MappedBar0) {
    bar.write32(0x100, 1);
}
"""

BAD_TOUCHES = """\
pub fn bad_config() {
    DxgkCbWritePciConfiguration(0x4, 0);
}
pub fn bad_map() {
    let _p = MmMapIoSpaceEx(0xFEE00000, 0x1000, 0);
}
pub fn bad_command(bar: &mut MappedBar0) {
    bar.write32(0x04, 0x6);
}
pub fn flr_with_sbr() {
    let priorities = [1 << 5, 1 << 0, 1 << 6, 1 << 2];
    let _ = priorities;
    let _f = iface.device_bus_specific_reset;
    klog::record(b"FlrBus", 0, 0, 0, 0);
    klog::record(b"FlrDone", 0, 0, 0, 0);
}
"""

FLR_NO_CORRELATION = """\
pub fn flr_silent() {
    let priorities = [1 << 5, 1 << 0];
    let _ = priorities;
    let _f = iface.device_bus_specific_reset;
}
"""

GATED = """\
pub fn gated_poke(bar: &mut MappedBar0) {
    let permit = hw_gate_decision(1);
    bar.write32(0x100, 1);
}
"""


def make_root(base: Path) -> Path:
    write(base, "kernel-wddm/src/demo.rs", CLEAN)
    return base


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = make_root(Path(self.tmp.name))
        self.baseline = self.root / "tools" / "pci_bus_touch_baseline.json"

    def audit(self):
        return audit_pci_bus_touch(self.root, self.baseline)

    def test_clean_own_bar_sites_pass(self) -> None:
        report = self.audit()
        self.assertEqual(report["violations"], [])
        self.assertTrue(report["ok"])
        classes = {s["classification"] for s in report["sites"]}
        self.assertIn("own_bar_mmio", classes)
        map_site = [s for s in report["sites"] if s["fn"] == "map_bar"][0]
        self.assertEqual(map_site["irql"], "PASSIVE_LEVEL")

    def test_each_violation_kind_flagged(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", BAD_TOUCHES)
        report = self.audit()
        self.assertFalse(report["ok"])
        kinds = sorted(v["kind"] for v in report["violations"])
        self.assertEqual(
            kinds,
            [
                "command_register_touch",
                "config_write",
                "map_literal_address",
                "secondary_bus_reset_reachable",
                "secondary_bus_reset_reachable",
            ],
        )

    def test_missing_flr_klog_correlation_flagged(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", FLR_NO_CORRELATION)
        report = self.audit()
        self.assertFalse(report["ok"])
        kinds = [v["kind"] for v in report["violations"]]
        self.assertEqual(
            kinds,
            ["missing_flr_klog_correlation", "missing_flr_klog_correlation"],
        )
        details = {v["detail"] for v in report["violations"]}
        self.assertTrue(any("FlrBus" in d for d in details))
        self.assertTrue(any("FlrDone" in d for d in details))

    def test_hw_gate_gating_noted(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", GATED)
        report = self.audit()
        self.assertEqual(report["violations"], [])
        self.assertTrue(report["sites"][0]["gated_by_hw_gate"])

    def test_baseline_covers_then_shrinks(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", BAD_TOUCHES)
        first = self.audit()
        self.assertEqual(write_baseline(first, self.baseline), 5)
        covered = self.audit()
        self.assertTrue(covered["ok"], covered)
        self.assertEqual(covered["totals"]["baselined_violations"], 5)

        write(self.root, "kernel-wddm/src/demo.rs", CLEAN)
        shrunk = self.audit()
        self.assertTrue(shrunk["ok"], shrunk)
        self.assertEqual(shrunk["totals"]["baseline_stale"], 5)
        self.assertEqual(shrunk["violations"], [])

    def test_cli_json_markdown_and_strict(self) -> None:
        write(self.root, "kernel-wddm/src/demo.rs", BAD_TOUCHES)
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(main(["--root", str(self.root), "--json"]), 0)
        parsed = json.loads(out.getvalue())
        self.assertEqual(parsed["totals"]["new_violations"], 5)

        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(main(["--root", str(self.root), "--strict"]), 1)

        md = self.root / "docs" / "PCI_BUS_TOUCH_AUDIT.md"
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(
                main(["--root", str(self.root), "--markdown", str(md)]), 0
            )
        text = md.read_text(encoding="utf-8")
        self.assertIn(
            "generated by tools/audit_pci_bus_touch.py", text.splitlines()[0]
        )
        self.assertIn("secondary_bus_reset_reachable", text)


class RealRepoTests(unittest.TestCase):
    def test_real_repo_only_baselined_sbr_bits(self) -> None:
        report = audit_pci_bus_touch(ROOT)
        self.assertTrue(report["baseline_present"])
        self.assertTrue(report["ok"], report["totals"])
        self.assertEqual(report["new_violations"], [])
        # SBR bits may already be removed by the KMD lead; accept any
        # subset of the two baselined SBR entries (baseline shrinks).
        self.assertLessEqual(report["totals"]["violations"], 2)
        self.assertTrue(
            all(
                v["kind"] == "secondary_bus_reset_reachable"
                for v in report["violations"]
            )
        )
        self.assertGreaterEqual(report["totals"]["sites"], 40)


if __name__ == "__main__":
    unittest.main()
