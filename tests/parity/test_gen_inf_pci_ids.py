#!/usr/bin/env python3
"""Unit tests for the INF PCI-ID block generator.

Synthetic fixture INF + fake core table (hardware.rs product
entries plus a controls.rs pci_device_id field) cover missing-ID
completion in the INF's existing naming scheme, neutral fallback
descriptions, duplicate/drop --check failures, and the JSON
schema. The real repo currently matches 95/95 (gap closed in
P4-2), which the real-repo test asserts monotonically.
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

from gen_inf_pci_ids import generate, parse_inf_pci_lines  # noqa: E402

TOOL = ROOT / "tools" / "gen_inf_pci_ids.py"

INF_TEMPLATE = """\
[Version]
Signature = "$WINDOWS NT$"

[SourceDisksFiles]
nvdriver_wddm.sys = 1

[Manufacturer]
%ProviderName% = Models,NTamd64.10.0...17763

[Models.NTamd64.10.0...17763]
%NV_TEST_DESC% = NvDriver_WDDM_Install, PCI\\VEN_10DE&DEV_1000

[Strings]
ProviderName = "nvdriver-windows (Open Source)"
NV_TEST_DESC = "NVIDIA Test GPU (nvdriver-windows)"
"""


def write_file(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def make_tree(root: Path, inf_ids=("1000",)) -> Path:
    write_file(
        root,
        "src/nvidia/src/hardware.rs",
        "pub const PRODUCTS: &[Product] = &[\n"
        '    p(0x1000, "NVIDIA Test GPU", ArchFamily::Pascal, Route::PreGsp),\n'
        '    p(0x2000, "NVIDIA GeForce GTX 2000", ArchFamily::Ampere, Route::BothGsp),\n'
        "];\n",
    )
    write_file(
        root,
        "src/nvidia/src/rmapi/controls.rs",
        "pub struct Specs { pub pci_device_id: u16 }\n"
        "pub const SPEC: Specs = Specs { pci_device_id: 0x3000 };\n",
    )
    model_lines = "\n".join(
        f"%NV_TEST_DESC% = NvDriver_WDDM_Install, PCI\\VEN_10DE&DEV_1000"
        if dev == "1000"
        else f"%NV_SKIP_{dev}_DESC% = NvDriver_WDDM_Install, PCI\\VEN_10DE&DEV_{dev}"
        for dev in inf_ids
    )
    inf_text = INF_TEMPLATE.replace(
        "%NV_TEST_DESC% = NvDriver_WDDM_Install, PCI\\VEN_10DE&DEV_1000",
        model_lines,
    )
    return write_file(root, "packaging/inf/nvdriver_wddm.inf", inf_text)


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)

    def test_generate_completes_missing_ids_in_existing_scheme(self):
        inf = make_tree(self.root)
        before = inf.read_bytes()
        out = self.root / "out" / "pci_ids.proposed.inc"
        report = generate(self.root, inf, out)
        self.assertEqual(inf.read_bytes(), before)  # template never modified by generation
        self.assertEqual(report["in_inf"], ["DEV_1000"])
        self.assertEqual(report["in_core"], ["DEV_1000", "DEV_2000", "DEV_3000"])
        self.assertEqual(report["missing_in_inf"], ["DEV_2000", "DEV_3000"])
        self.assertEqual(report["extra_in_inf"], [])
        self.assertFalse(report["ok"])  # --check semantics: missing IDs fail

        text = out.read_text(encoding="utf-8")
        self.assertIn("[Models.NTamd64.10.0...17763]", text)
        # Existing line preserved verbatim.
        self.assertIn(
            "%NV_TEST_DESC% = NvDriver_WDDM_Install, PCI\\VEN_10DE&DEV_1000", text
        )
        # Named missing ID: existing naming scheme + repo product name.
        self.assertIn("PCI\\VEN_10DE&DEV_2000", text)
        self.assertIn(
            'NVIDIA GeForce GTX 2000 (nvdriver-windows)', text
        )
        # Unnamed core ID: neutral fallback description.
        self.assertIn("PCI\\VEN_10DE&DEV_3000", text)
        self.assertIn("NVIDIA Graphics Device 10DE:3000", text)
        self.assertIn("[Strings]", text)

    def test_check_complete_tree_passes(self):
        inf = make_tree(self.root, inf_ids=("1000", "2000", "3000"))
        report = generate(self.root, inf, self.root / "x.inc", check_only=True)
        self.assertTrue(report["ok"], report["check_failures"])
        self.assertEqual(report["missing_in_inf"], [])

    def test_check_duplicate_inf_id_fails(self):
        inf = make_tree(self.root, inf_ids=("1000", "2000", "3000"))
        text = inf.read_text(encoding="utf-8").replace(
            "%NV_SKIP_3000_DESC% = NvDriver_WDDM_Install, PCI\\VEN_10DE&DEV_3000",
            "%NV_TEST_DESC% = NvDriver_WDDM_Install, PCI\\VEN_10DE&DEV_1000",
        )
        inf.write_text(text, encoding="utf-8")
        report = generate(self.root, inf, self.root / "x.inc", check_only=True)
        self.assertFalse(report["ok"])
        self.assertTrue(
            any("duplicate" in f.lower() for f in report["check_failures"]),
            report["check_failures"],
        )

    def test_parse_inf_pci_lines(self):
        info = parse_inf_pci_lines(INF_TEMPLATE)
        self.assertEqual(info["ordered_devs"], ["DEV_1000"])
        self.assertEqual(info["models_section"], "Models.NTamd64.10.0...17763")
        self.assertEqual(info["install_section"], "NvDriver_WDDM_Install")
        self.assertEqual(info["duplicate_devs"], [])

    def test_cli_json_and_check_exit_codes(self):
        inf = make_tree(self.root)
        out = self.root / "out.inc"
        proc = subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.root),
             "--inf", str(inf), "--out", str(out), "--json"],
            cwd=str(ROOT), capture_output=True, text=True, check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertEqual(
            set(report)
            >= {"in_inf", "in_core", "missing_in_inf", "extra_in_inf"},
            True,
        )
        self.assertTrue(out.is_file())

        proc = subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.root),
             "--inf", str(inf), "--check", "--json"],
            cwd=str(ROOT), capture_output=True, text=True, check=False,
        )
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        self.assertFalse(json.loads(proc.stdout)["ok"])


class RealRepoTests(unittest.TestCase):
    def test_real_repo_coverage(self):
        report = generate(ROOT, check_only=True)
        self.assertGreaterEqual(report["in_inf_count"], 95)
        self.assertGreaterEqual(report["in_core_count"], 95)
        self.assertEqual(report["missing_in_inf"], [])
        self.assertEqual(report["extra_in_inf"], [])
        self.assertTrue(report["ok"], report["check_failures"])

    def test_cli_check_real_repo(self):
        proc = subprocess.run(
            [sys.executable, str(TOOL), "--check", "--json"],
            cwd=str(ROOT), capture_output=True, text=True, check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertTrue(report["ok"])
        self.assertEqual(report["missing_in_inf"], [])


if __name__ == "__main__":
    unittest.main()
