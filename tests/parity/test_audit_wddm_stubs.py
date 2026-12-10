#!/usr/bin/env python3
"""Unit tests for the WDDM DDI stub / PCI parity auditor (`tools/audit_wddm_stubs.py`).

Covers the real repo scan, synthetic Rust classification fixtures
(trivial_noop / not_supported / logging_or_partial / implemented
with exact line numbers), a synthetic INF-vs-source PCI parity
fixture, and the CLI ``--json`` / ``--markdown`` flags.
"""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from audit_wddm_stubs import (  # noqa: E402
    build_report,
    compare_device_ids,
    extract_ddi_handlers,
    extract_inf_device_ids,
    extract_src_device_ids_from_text,
)

TOOL = ROOT / "tools" / "audit_wddm_stubs.py"

SYNTHETIC_RS = """\
// Synthetic fixture: one handler per classification.
unsafe extern "system" fn dxgk_ddi_synth_noop(
    ctx: Pvoid,
) -> NtStatusRaw {
    if ctx.is_null() { return NtStatus::INVALID_PARAMETER.raw(); }
    NtStatus::SUCCESS.raw()
}

unsafe extern "system" fn dxgk_ddi_synth_empty(_ctx: Pvoid) {}

unsafe extern "system" fn dxgk_ddi_synth_not_supported(
    _ctx: Pvoid,
) -> NtStatusRaw {
    NtStatus::NOT_SUPPORTED.raw()
}

unsafe extern "system" fn dxgk_ddi_synth_logging(
    _ctx: Pvoid,
) -> NtStatusRaw {
    klog::record(b"SynLog", 0, 0, 0, 0);
    NtStatus::SUCCESS.raw()
}

unsafe extern "system" fn dxgk_ddi_synth_todo(
    _ctx: Pvoid,
) -> NtStatusRaw {
    // TODO: implement the real hardware sequence.
    NtStatus::SUCCESS.raw()
}

unsafe extern "system" fn dxgk_ddi_synth_implemented(
    ctx: Pvoid,
) -> NtStatusRaw {
    let ctx = unsafe { &mut *ctx.cast::<WddmAdapterContext>() };
    let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
    NtStatus::from_nv_status(ctx.wddm_state.set_power_state(1)).raw()
}

unsafe extern "system" fn dxgk_ddi_synth_mmio(
    ctx: Pvoid,
) -> NtStatusRaw {
    let ctx = unsafe { &*ctx.cast::<WddmAdapterContext>() };
    let _boot = ctx.bar0_map.read32(0x0000);
    NtStatus::SUCCESS.raw()
}
"""


def line_no(text: str, needle: str) -> int:
    for idx, line in enumerate(text.splitlines(), start=1):
        if needle in line:
            return idx
    raise AssertionError(f"needle not found: {needle!r}")


def handlers_by_name(text: str):
    return {
        h["name"]: h
        for h in extract_ddi_handlers(text, source_name="synthetic.rs")
    }


class RealRepoScanTests(unittest.TestCase):
    def test_real_scan_finds_handlers_and_pci_ids(self):
        report = build_report()
        ddi = report["ddi"]
        self.assertGreater(ddi["total"], 0)
        self.assertEqual(ddi["total"], len(ddi["handlers"]))
        self.assertEqual(
            sum(ddi["by_classification"].values()), ddi["total"]
        )
        names = {h["name"] for h in ddi["handlers"]}
        self.assertIn("dxgk_ddi_escape", names)
        self.assertIn("dxgk_ddi_query_adapter_info", names)
        for handler in ddi["handlers"]:
            self.assertEqual(handler["file"], "kernel-wddm/src/dxgk.rs")
            self.assertGreaterEqual(handler["line"], 1)
            self.assertIn(
                handler["classification"],
                {"trivial_noop", "not_supported", "logging_or_partial", "implemented"},
            )

        pci = report["pci"]
        self.assertGreater(pci["inf_count"], 0)
        self.assertGreater(pci["src_count"], 0)
        self.assertIn("DEV_2B85", pci["matched"])
        # Every INF device ID is currently declared in src/nvidia.
        self.assertEqual(pci["in_inf_not_in_src"], [])
        self.assertEqual(pci["matched_count"], pci["inf_count"])
        self.assertEqual(pci["in_src_not_in_inf"], [])

    def test_real_pci_parity_is_exact(self):
        # Regression (P4-2): the INF must cover exactly the device IDs
        # declared in src/nvidia/src/ — no missing, no extra.
        pci = build_report()["pci"]
        self.assertEqual(pci["in_src_not_in_inf"], [])
        self.assertEqual(pci["in_inf_not_in_src"], [])
        self.assertEqual(pci["matched_count"], pci["inf_count"])
        self.assertEqual(pci["matched_count"], pci["src_count"])

    def test_real_scan_known_classifications(self):
        by_name = {h["name"]: h for h in build_report()["ddi"]["handlers"]}
        self.assertEqual(
            by_name["dxgk_ddi_reset_device"]["classification"], "trivial_noop"
        )
        self.assertEqual(
            by_name["dxgk_ddi_acquire_swizzling_range"]["classification"],
            "not_supported",
        )
        self.assertEqual(
            by_name["dxgk_ddi_escape"]["classification"], "implemented"
        )


class SyntheticClassificationTests(unittest.TestCase):
    def setUp(self):
        self.by_name = handlers_by_name(SYNTHETIC_RS)

    def test_trivial_noop_null_check_and_empty(self):
        self.assertEqual(
            self.by_name["dxgk_ddi_synth_noop"]["classification"], "trivial_noop"
        )
        empty = self.by_name["dxgk_ddi_synth_empty"]
        self.assertEqual(empty["classification"], "trivial_noop")
        self.assertEqual(empty["body_line_count"], 0)

    def test_not_supported(self):
        self.assertEqual(
            self.by_name["dxgk_ddi_synth_not_supported"]["classification"],
            "not_supported",
        )

    def test_logging_or_partial_klog_and_todo(self):
        self.assertEqual(
            self.by_name["dxgk_ddi_synth_logging"]["classification"],
            "logging_or_partial",
        )
        self.assertEqual(
            self.by_name["dxgk_ddi_synth_todo"]["classification"],
            "logging_or_partial",
        )

    def test_implemented_state_lock_and_mmio(self):
        self.assertEqual(
            self.by_name["dxgk_ddi_synth_implemented"]["classification"],
            "implemented",
        )
        self.assertEqual(
            self.by_name["dxgk_ddi_synth_mmio"]["classification"], "implemented"
        )

    def test_exact_line_numbers_and_body_counts(self):
        for name, handler in self.by_name.items():
            self.assertEqual(
                handler["line"],
                line_no(SYNTHETIC_RS, f"fn {name}("),
                name,
            )
        noop = self.by_name["dxgk_ddi_synth_noop"]
        # Opening brace on the `) -> NtStatusRaw {` line, closing `}` two
        # interior lines later (null-check line + SUCCESS line).
        self.assertEqual(noop["body_line_count"], 2)
        first_close = next(
            idx
            for idx, line in enumerate(SYNTHETIC_RS.splitlines(), start=1)
            if line.strip() == "}"
        )
        self.assertEqual(noop["end_line"], first_close)
        self.assertGreater(noop["end_line"], noop["line"])


class SyntheticPciParityTests(unittest.TestCase):
    def test_missing_and_extra_pci_ids_detected(self):
        inf_text = "\n".join(
            [
                "%A% = Install,PCI\\VEN_10DE&DEV_1000",
                "%B% = Install,PCI\\VEN_10DE&DEV_2000",
            ]
        )
        src_text = "\n".join(
            [
                "pub const PRODUCTS: &[Product] = &[",
                '    p(0x1000, "GPU A", ArchFamily::Pascal, Route::PreGsp),',
                "    p(",
                "        0x3000,",
                '        "GPU C", ArchFamily::Rubin, Route::GspOnly,',
                "    ),",
                "];",
                "let specs = GpuSpecs { pci_device_id: 0x4000 };",
            ]
        )
        inf_ids = [r["device_id"] for r in extract_inf_device_ids(inf_text)]
        src_ids = extract_src_device_ids_from_text(src_text, "fixture.rs")
        comparison = compare_device_ids(inf_ids, src_ids.keys())
        self.assertEqual(comparison["matched"], ["DEV_1000"])
        self.assertEqual(comparison["in_inf_not_in_src"], ["DEV_2000"])
        self.assertEqual(
            comparison["in_src_not_in_inf"], ["DEV_3000", "DEV_4000"]
        )
        self.assertEqual(comparison["inf_count"], 2)
        self.assertEqual(comparison["src_count"], 3)
        self.assertEqual(comparison["matched_count"], 1)


class CliFlagTests(unittest.TestCase):
    def run_cli(self, *args):
        return subprocess.run(
            [sys.executable, str(TOOL), *args],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )

    def test_cli_json_flag(self):
        proc = self.run_cli("--json")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertGreater(report["ddi"]["total"], 0)
        self.assertGreater(report["pci"]["matched_count"], 0)

    def test_cli_markdown_flag(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "nested" / "INVENTORY.md"
            proc = self.run_cli("--markdown", str(out))
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            self.assertTrue(out.is_file())
            content = out.read_text(encoding="utf-8")
            self.assertTrue(content.strip())
            self.assertIn("# WDDM DDI Stub Inventory", content)
            self.assertIn("dxgk_ddi_escape", content)
            self.assertIn("PCI", content)


if __name__ == "__main__":
    unittest.main()
