#!/usr/bin/env python3
"""Unit tests for the capture-readiness preflight gate.

Synthetic capture trees under tempfile only (no VM, guest, or GPU).
Mirrors the stock/nvdriver capture format from
``tools/capture_stock_baseline.ps1`` and the parsing/reuse contract of
``tools/diff_parity_capture.py``.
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

from check_capture_readiness import check_readiness  # noqa: E402

TOOL = ROOT / "tools" / "check_capture_readiness.py"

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
    vendorID           = 0x10de
    deviceID           = 0x2b85
    deviceName         = NVIDIA GeForce RTX 5090
"""


def write_capture(
    directory: Path,
    *,
    friendly_name: str = "NVIDIA GeForce RTX 5090",
    gpu_count: int = 1,
    pci_dev: str = "DEV_2B85",
    csv_header: str = CSV_HEADER,
    csv_rows: list[str] | None = None,
    vulkan: bool = True,
    pnp_entries: list[dict] | None = None,
    pnp_raw: object = None,
    meta_overrides: dict | None = None,
    include_smi: bool = True,
    include_pnp: bool = True,
    include_meta: bool = True,
) -> Path:
    directory.mkdir(parents=True, exist_ok=True)
    gpus = [
        {
            "Status": "OK",
            "FriendlyName": friendly_name,
            "InstanceId": (
                f"PCI\\VEN_10DE&{pci_dev}&SUBSYS_000010DE&REV_A1\\00000000"
            ),
            "DriverVersion": "32.0.15.62147",
        }
        for _ in range(gpu_count)
    ]
    if include_meta:
        meta = {
            "timestamp": "2026-12-10T00:00:00",
            "os_build": "26100",
            "collector": "capture_stock_baseline.ps1",
            "driver_version": "32.0.15.62147",
            "gpus": gpus,
        }
        meta.update(meta_overrides or {})
        (directory / "baseline_meta.json").write_text(
            json.dumps(meta), encoding="utf-8"
        )
    if include_pnp:
        pnp = pnp_entries if pnp_entries is not None else gpus
        payload = pnp_raw if pnp_raw is not None else json.dumps(pnp)
        (directory / "pnp_display.json").write_text(str(payload), encoding="utf-8")
    if include_smi:
        rows = [GOOD_ROW] if csv_rows is None else csv_rows
        text = csv_header + "\n" + "".join(row + "\n" for row in rows)
        (directory / "nvidia_smi_summary.csv").write_text(text, encoding="utf-8")
    if vulkan:
        (directory / "vulkaninfo_summary.txt").write_text(
            VULKAN_TXT, encoding="utf-8"
        )
    return directory


def status_by_name(report: dict) -> dict[str, str]:
    return {check["name"]: check["status"] for check in report["checks"]}


class CaptureReadinessTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.base = Path(self._tmp.name)
        self.stock = write_capture(self.base / "stock")
        self.mine = write_capture(
            self.base / "nvdriver",
            friendly_name="NVIDIA GeForce RTX 5090 (nvdriver-windows)",
        )

    def run_cli(self, *args: str) -> subprocess.CompletedProcess:
        return subprocess.run(
            [sys.executable, str(TOOL), *args],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )

    def stock_only(self, **kwargs) -> tuple[dict, Path]:
        capture = write_capture(self.base / "case", **kwargs)
        return check_readiness(capture), capture

    def test_complete_pair_passes_ready(self) -> None:
        report = check_readiness(self.stock, self.mine)
        self.assertTrue(report["ok"], report)
        self.assertTrue(report["ready"])
        self.assertEqual(report["blockers"], [])
        self.assertEqual(report["warnings"], [])
        statuses = status_by_name(report)
        for name in (
            "baseline_meta_present",
            "pnp_display_ready",
            "nvidia_smi_ready",
            "vulkan_summary",
            "capture_provenance",
            "golden_pairing",
        ):
            self.assertEqual(statuses[name], "pass", name)

    def test_single_stock_dir_skips_pairing(self) -> None:
        report = check_readiness(self.stock)
        self.assertTrue(report["ok"], report)
        self.assertEqual(status_by_name(report)["golden_pairing"], "skipped")

    def test_suffix_normalisation_pairs_stock_and_nvdriver(self) -> None:
        report = check_readiness(self.stock, self.mine)
        self.assertEqual(status_by_name(report)["golden_pairing"], "pass")
        self.assertTrue(report["ok"], report)

    def test_missing_meta_is_a_blocker(self) -> None:
        report, _ = self.stock_only(include_meta=False)
        self.assertFalse(report["ok"])
        self.assertEqual(
            [c["name"] for c in report["blockers"]],
            ["baseline_meta_present"],
        )

    def test_unparseable_meta_is_a_blocker(self) -> None:
        capture = write_capture(self.base / "badmeta")
        (capture / "baseline_meta.json").write_text("{bad json", encoding="utf-8")
        report = check_readiness(capture)
        self.assertFalse(report["ok"])
        self.assertIn("baseline_meta_present", [c["name"] for c in report["blockers"]])

    def test_meta_missing_timestamp_or_os_build_is_a_blocker(self) -> None:
        for field in ("timestamp", "os_build"):
            with self.subTest(field=field):
                report, _ = self.stock_only(
                    meta_overrides={field: ""},
                    friendly_name=f"gpu-{field}",
                )
                self.assertFalse(report["ok"])
                self.assertIn(
                    "baseline_meta_present",
                    [c["name"] for c in report["blockers"]],
                )

    def test_missing_pnp_display_is_a_blocker(self) -> None:
        report, _ = self.stock_only(include_pnp=False)
        self.assertFalse(report["ok"])
        self.assertEqual(
            [c["name"] for c in report["blockers"]],
            ["pnp_display_ready"],
        )

    def test_empty_pnp_display_is_a_blocker(self) -> None:
        report, _ = self.stock_only(pnp_entries=[])
        self.assertFalse(report["ok"])
        self.assertEqual(
            [c["name"] for c in report["blockers"]],
            ["pnp_display_ready"],
        )

    def test_pnp_without_pci_device_id_is_a_blocker(self) -> None:
        entry = {
            "Status": "OK",
            "FriendlyName": "NVIDIA GeForce RTX 5090",
            "InstanceId": "ROOT\\DISPLAY\\0000",
            "DriverVersion": "32.0.15.62147",
        }
        report, _ = self.stock_only(pnp_entries=[entry])
        self.assertFalse(report["ok"])
        self.assertEqual(
            [c["name"] for c in report["blockers"]],
            ["pnp_display_ready"],
        )

    def test_pnp_non_display_class_is_a_blocker(self) -> None:
        entry = {
            "Class": "Net",
            "InstanceId": "PCI\\VEN_10DE&DEV_2B85&SUBSYS_000010DE\\00000000",
        }
        report, _ = self.stock_only(pnp_entries=[entry])
        self.assertFalse(report["ok"])
        self.assertEqual(
            [c["name"] for c in report["blockers"]],
            ["pnp_display_ready"],
        )

    def test_pnp_single_object_is_accepted(self) -> None:
        entry = {
            "Status": "OK",
            "FriendlyName": "NVIDIA GeForce RTX 5090",
            "InstanceId": "PCI\\VEN_10DE&DEV_2B85&SUBSYS_000010DE\\00000000",
            "DriverVersion": "32.0.15.62147",
        }
        report, _ = self.stock_only(pnp_entries=entry)
        self.assertTrue(report["ok"], report)

    def test_missing_smi_csv_is_a_blocker(self) -> None:
        report, _ = self.stock_only(include_smi=False)
        self.assertFalse(report["ok"])
        self.assertEqual(
            [c["name"] for c in report["blockers"]],
            ["nvidia_smi_ready"],
        )

    def test_smi_missing_numeric_header_is_a_blocker(self) -> None:
        header = "name, pci.bus_id, driver_version, clocks.gr, clocks.mem, pstate"
        report, _ = self.stock_only(csv_header=header)
        self.assertFalse(report["ok"])
        self.assertEqual(
            [c["name"] for c in report["blockers"]],
            ["nvidia_smi_ready"],
        )

    def test_smi_without_data_rows_is_a_blocker(self) -> None:
        report, _ = self.stock_only(csv_rows=[])
        self.assertFalse(report["ok"])
        self.assertEqual(
            [c["name"] for c in report["blockers"]],
            ["nvidia_smi_ready"],
        )

    def test_absent_vulkan_without_flag_warns_but_is_ready(self) -> None:
        capture = write_capture(self.base / "novk", vulkan=False)
        report = check_readiness(capture)
        self.assertTrue(report["ok"], report)
        self.assertEqual(status_by_name(report)["vulkan_summary"], "warn")
        self.assertEqual(
            [c["name"] for c in report["warnings"]], ["vulkan_summary"]
        )

        explicit = check_readiness(capture, allow_missing_vulkan=True)
        self.assertTrue(explicit["ok"], explicit)
        self.assertEqual(status_by_name(explicit)["vulkan_summary"], "pass")
        self.assertEqual(explicit["warnings"], [])

    def test_meta_vulkan_present_false_is_explicit_absence(self) -> None:
        capture = write_capture(
            self.base / "novk_meta",
            vulkan=False,
            meta_overrides={"vulkan_present": False},
        )
        report = check_readiness(capture)
        self.assertTrue(report["ok"], report)
        self.assertEqual(status_by_name(report)["vulkan_summary"], "pass")

    def test_missing_provenance_warns_but_does_not_block(self) -> None:
        capture = write_capture(
            self.base / "noprov",
            meta_overrides={"collector": "", "driver_version": ""},
        )
        report = check_readiness(capture)
        self.assertTrue(report["ok"], report)
        self.assertEqual(status_by_name(report)["capture_provenance"], "warn")
        self.assertIn(
            "capture_provenance", [c["name"] for c in report["warnings"]]
        )

    def test_pairing_gpu_count_mismatch_is_a_blocker(self) -> None:
        other = write_capture(
            self.base / "two_gpus",
            friendly_name="NVIDIA GeForce RTX 5090 (nvdriver-windows)",
            gpu_count=2,
        )
        report = check_readiness(self.stock, other)
        self.assertFalse(report["ok"])
        self.assertEqual(
            [c["name"] for c in report["blockers"]],
            ["golden_pairing"],
        )
        self.assertIn("GPU count mismatch", report["blockers"][0]["detail"])

    def test_pairing_pci_mismatch_is_a_blocker(self) -> None:
        other = write_capture(
            self.base / "other_pci",
            friendly_name="NVIDIA GeForce RTX 5090 (nvdriver-windows)",
            pci_dev="DEV_1234",
        )
        report = check_readiness(self.stock, other)
        self.assertFalse(report["ok"])
        self.assertEqual(
            [c["name"] for c in report["blockers"]],
            ["golden_pairing"],
        )
        self.assertIn("PCI IDs mismatch", report["blockers"][0]["detail"])

    def test_cli_exit_codes_and_json(self) -> None:
        ok_proc = self.run_cli(str(self.stock), str(self.mine), "--json")
        self.assertEqual(ok_proc.returncode, 0, ok_proc.stdout + ok_proc.stderr)
        ok_report = json.loads(ok_proc.stdout)
        self.assertTrue(ok_report["ok"])
        self.assertEqual(ok_report["blockers"], [])

        bad_proc = self.run_cli(str(self.base / "missing"), "--json")
        self.assertEqual(bad_proc.returncode, 2, bad_proc.stdout + bad_proc.stderr)
        self.assertFalse(json.loads(bad_proc.stdout)["ok"])

        bad_capture = write_capture(self.base / "bad", include_smi=False)
        not_ready = self.run_cli(str(bad_capture), "--json")
        self.assertEqual(not_ready.returncode, 1, not_ready.stdout + not_ready.stderr)
        self.assertFalse(json.loads(not_ready.stdout)["ok"])

    def test_cli_text_lists_blockers(self) -> None:
        capture = write_capture(self.base / "bad_text", include_smi=False)
        proc = self.run_cli(str(capture))
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        self.assertIn("NOT READY", proc.stdout)
        self.assertIn("Blockers:", proc.stdout)
        self.assertIn("nvidia_smi_ready", proc.stdout)

    def test_cli_allow_missing_vulkan_flag(self) -> None:
        capture = write_capture(self.base / "novk_cli", vulkan=False)
        proc = self.run_cli(
            str(capture), "--allow-missing-vulkan", "--json"
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertEqual(report["warnings"], [])


if __name__ == "__main__":
    unittest.main()
