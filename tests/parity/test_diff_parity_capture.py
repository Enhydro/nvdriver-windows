#!/usr/bin/env python3
"""Unit tests for the stock-vs-nvdriver parity capture differ.

Synthetic fixture capture directories mirror the real formats from
``tools/capture_stock_baseline.ps1``: ``baseline_meta.json``
(PnP ``gpus``), ``nvidia_smi_summary.csv`` (the exact
``--query-gpu`` header), and ``vulkaninfo_summary.txt``.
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

from diff_parity_capture import compare_captures  # noqa: E402

TOOL = ROOT / "tools" / "diff_parity_capture.py"

CSV_HEADER = (
    "name, pci.bus_id, driver_version, memory.total, temperature.gpu, "
    "power.draw, clocks.gr, clocks.mem, pstate"
)
GOOD_ROW = (
    "NVIDIA GeForce RTX 5090, 00000000:06:00.0, 621.47, 32607 MiB, "
    "29, 42.50 W, 2407 MHz, 14001 MHz, P0"
)
VULKAN_TXT = """\
GPU0:
    apiVersion         = 1.4.315
    driverVersion      = 621.47
    vendorID           = 0x10de
    deviceID           = 0x2b85
    deviceType         = PHYSICAL_DEVICE_TYPE_DISCRETE_GPU
    deviceName         = NVIDIA GeForce RTX 5090
    driverName         = NVIDIA
"""


def write_capture(
    directory: Path,
    *,
    friendly_name: str = "NVIDIA GeForce RTX 5090",
    gpu_count: int = 1,
    csv_row: str = GOOD_ROW,
    vulkan: bool = True,
    extra_files=None,
) -> Path:
    directory.mkdir(parents=True, exist_ok=True)
    gpus = [
        {
            "Status": "OK",
            "FriendlyName": friendly_name,
            "InstanceId": (
                "PCI\\VEN_10DE&DEV_2B85&SUBSYS_000010DE&REV_A1\\00000000"
            ),
            "DriverVersion": "32.0.15.62147",
        }
        for _ in range(gpu_count)
    ]
    meta = {"timestamp": "2026-12-10T00:00:00", "os_build": "26100", "gpus": gpus}
    (directory / "baseline_meta.json").write_text(json.dumps(meta), encoding="utf-8")
    (directory / "nvidia_smi_summary.csv").write_text(
        CSV_HEADER + "\n" + csv_row + "\n", encoding="utf-8"
    )
    if vulkan:
        (directory / "vulkaninfo_summary.txt").write_text(VULKAN_TXT, encoding="utf-8")
    for name, content in (extra_files or {}).items():
        path = directory / name
        path.write_text(
            content if isinstance(content, str) else json.dumps(content),
            encoding="utf-8",
        )
    return directory


def check_by_name(scorecard, name):
    return next(c for c in scorecard["checks"] if c["name"] == name)


class DiffParityCaptureTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.base = Path(self._tmp.name)
        self.stock = write_capture(self.base / "stock")
        # The nvdriver INF description carries the (nvdriver-windows)
        # suffix; the differ must normalize it away.
        self.mine = write_capture(
            self.base / "nvdriver",
            friendly_name="NVIDIA GeForce RTX 5090 (nvdriver-windows)",
        )

    def run_cli(self, *args):
        return subprocess.run(
            [sys.executable, str(TOOL), *args],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )

    def test_matching_captures_pass(self):
        scorecard = compare_captures(self.stock, self.mine)
        self.assertTrue(scorecard["ok"], scorecard["checks"])
        self.assertEqual(scorecard["summary"]["failed"], 0)
        # Optional captures absent on both sides: skipped, not failed.
        self.assertTrue(check_by_name(scorecard, "cpl_report_match")["skipped"])
        self.assertTrue(
            check_by_name(scorecard, "display_topology_match")["skipped"]
        )

    def test_err_cell_in_nvidia_smi_csv_fails(self):
        bad_row = GOOD_ROW.replace("29, 42.50 W", "ERR!, 42.50 W")
        self.assertIn("ERR!", bad_row)
        write_capture(self.base / "nvdriver_err", csv_row=bad_row)
        scorecard = compare_captures(self.stock, self.base / "nvdriver_err")
        self.assertFalse(scorecard["ok"])
        check = check_by_name(scorecard, "nvidia_smi_no_err_na_regressions")
        self.assertFalse(check["ok"])
        self.assertGreaterEqual(check["err_cell_count"], 1)

    def test_na_regression_vs_stock_fails(self):
        na_row = GOOD_ROW.replace("42.50 W", "[N/A]")
        self.assertIn("[N/A]", na_row)
        write_capture(self.base / "nvdriver_na", csv_row=na_row)
        scorecard = compare_captures(self.stock, self.base / "nvdriver_na")
        self.assertFalse(scorecard["ok"])
        check = check_by_name(scorecard, "nvidia_smi_no_err_na_regressions")
        self.assertFalse(check["ok"])
        self.assertTrue(check["na_regressions"])

    def test_missing_vulkan_summary_fails(self):
        write_capture(self.base / "nvdriver_novk", vulkan=False)
        scorecard = compare_captures(self.stock, self.base / "nvdriver_novk")
        self.assertFalse(scorecard["ok"])
        self.assertFalse(
            check_by_name(scorecard, "vulkan_present_and_device_match")["ok"]
        )

    def test_gpu_count_mismatch_fails(self):
        write_capture(self.base / "nvdriver_nogpu", gpu_count=0)
        scorecard = compare_captures(self.stock, self.base / "nvdriver_nogpu")
        self.assertFalse(scorecard["ok"])
        check = check_by_name(scorecard, "gpu_count_match")
        self.assertFalse(check["ok"])
        self.assertEqual(check["stock_gpu_count"], 1)
        self.assertEqual(check["nvdriver_gpu_count"], 0)

    def test_optional_json_present_in_both_compared(self):
        report = {"driver": "nvdriver_wddm", "gpus": 1}
        write_capture(
            self.base / "stock_cpl",
            extra_files={"cpl_report.json": report},
        )
        write_capture(
            self.base / "nvdriver_cpl_same",
            friendly_name="NVIDIA GeForce RTX 5090 (nvdriver-windows)",
            extra_files={"cpl_report.json": report},
        )
        same = compare_captures(self.base / "stock_cpl", self.base / "nvdriver_cpl_same")
        self.assertTrue(same["ok"], same["checks"])
        self.assertFalse(check_by_name(same, "cpl_report_match")["skipped"])

        write_capture(
            self.base / "nvdriver_cpl_diff",
            friendly_name="NVIDIA GeForce RTX 5090 (nvdriver-windows)",
            extra_files={"cpl_report.json": {"driver": "other", "gpus": 2}},
        )
        diff = compare_captures(self.base / "stock_cpl", self.base / "nvdriver_cpl_diff")
        self.assertFalse(diff["ok"])
        self.assertFalse(check_by_name(diff, "cpl_report_match")["ok"])

    def test_missing_dir_exits_2(self):
        proc = self.run_cli(str(self.base / "does-not-exist"), str(self.mine), "--json")
        self.assertEqual(proc.returncode, 2, proc.stdout + proc.stderr)
        scorecard = json.loads(proc.stdout)
        self.assertFalse(scorecard["ok"])

    def test_cli_json_output_valid_and_passes(self):
        proc = self.run_cli(str(self.stock), str(self.mine), "--json")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        scorecard = json.loads(proc.stdout)
        self.assertTrue(scorecard["ok"])
        self.assertEqual(scorecard["summary"]["failed"], 0)

    def test_cli_markdown_output_valid(self):
        out = self.base / "diff" / "scorecard.md"
        proc = self.run_cli(str(self.stock), str(self.mine), "--markdown", str(out))
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertTrue(out.is_file())
        content = out.read_text(encoding="utf-8")
        self.assertTrue(content.strip())
        self.assertIn("# Parity Capture Diff Scorecard", content)
        self.assertIn("vulkan_present_and_device_match", content)
        self.assertIn("PASS", content)


if __name__ == "__main__":
    unittest.main()
