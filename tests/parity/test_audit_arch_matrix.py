#!/usr/bin/env python3
"""Unit tests for the GPU architecture matrix auditor.

Synthetic trees mirror the real layout (chip_arch.rs mappings,
hardware.rs product IDs, INF PCI lines, parity doc arch rows):
a complete 11-family tree passes; a missing family/code, INF PCI
drift, or a missing doc arch row fails. The real repo must pass.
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

from audit_arch_matrix import EXPECTED_ARCHITECTURES, audit_arch_matrix  # noqa: E402

TOOL = ROOT / "tools" / "audit_arch_matrix.py"
SRC_IDS = ("1000", "2000", "3000")


def write_file(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def chip_arch_text(omit_family=None, omit_code=None) -> str:
    rows = [r for r in EXPECTED_ARCHITECTURES if r[0] != omit_family]
    variants = "\n".join(f"    {v}," for v, _c, _m, _p, _r in rows)
    arms = "\n".join(
        f"            0x{code:02x} => Some(Self::{v}),"
        for v, code, _m, _p, _r in rows
        if code != omit_code
    )
    mmu_groups = {}
    for v, _c, mmu, _p, _r in rows:
        mmu_groups.setdefault(mmu, []).append(v)
    mmu_arms = "\n".join(
        "            " + " | ".join(f"Self::{v}" for v in vs) + f" => MmuFormat::{mmu},"
        for mmu, vs in mmu_groups.items()
    )
    pre = [v for v, _c, _m, p, _r in rows if p]
    req = [v for v, _c, _m, _p, r in rows if r]
    return (
        "pub enum ArchFamily {\n" + variants + "\n}\n"
        "impl ArchFamily {\n"
        "    pub const fn from_boot42_arch(arch: u32) -> Option<Self> {\n"
        "        match arch {\n" + arms + "\n            _ => None,\n        }\n    }\n"
        "    pub const fn mmu_format(self) -> MmuFormat {\n"
        "        match self {\n" + mmu_arms + "\n        }\n    }\n"
        "    pub const fn is_pre_gsp(self) -> bool {\n"
        "        matches!(self, " + " | ".join(f"Self::{v}" for v in pre) + ")\n    }\n"
        "    pub const fn requires_gsp(self) -> bool {\n"
        "        matches!(self, " + " | ".join(f"Self::{v}" for v in req) + ")\n    }\n"
        "    pub const fn live_gsp_boot_supported(self) -> bool { false }\n"
        "}\n"
    )


def make_tree(root: Path, *, omit_family=None, omit_code=None, inf_ids=SRC_IDS, omit_doc_code=None) -> None:
    write_file(
        root,
        "src/nvidia/src/gpu/chip_arch.rs",
        chip_arch_text(omit_family=omit_family, omit_code=omit_code),
    )
    products = "\n".join(
        f'    p(0x{dev}, "GPU {dev}", ArchFamily::Pascal, Route::PreGsp),'
        for dev in SRC_IDS
    )
    write_file(
        root,
        "src/nvidia/src/hardware.rs",
        "pub const PRODUCTS: &[Product] = &[\n" + products + "\n];\n",
    )
    inf_lines = "\n".join(
        f"%GPU_{dev}% = Install,PCI\\VEN_10DE&DEV_{dev}" for dev in inf_ids
    )
    write_file(
        root,
        "packaging/inf/nvdriver_wddm.inf",
        "[Version]\n\n[Models]\n" + inf_lines + "\n",
    )
    doc_lines = "\n".join(
        f"| {v} | `0x{code:02x}` |"
        for v, code, _m, _p, _r in EXPECTED_ARCHITECTURES
        if code != omit_doc_code
    )
    write_file(root, "docs/PARITY_AND_UNLOCKS.md", "# Matrix\n\n" + doc_lines + "\n")


def check_by_name(report, name):
    return next(c for c in report["checks"] if c["name"] == name)


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)

    def test_complete_tree_passes(self):
        make_tree(self.root)
        report = audit_arch_matrix(self.root)
        self.assertTrue(report["ok"], report["violations"])
        self.assertEqual(report["arch_count"], 11)
        self.assertEqual(report["pci_matched"], 3)

    def test_missing_architecture_family_fails(self):
        make_tree(self.root, omit_family="Rubin")
        report = audit_arch_matrix(self.root)
        self.assertFalse(report["ok"])
        check = check_by_name(report, "arch_families_mapped")
        self.assertFalse(check["ok"])
        self.assertIn("Rubin", check["detail"])
        self.assertLess(report["arch_count"], 11)

    def test_missing_boot42_code_mapping_fails(self):
        make_tree(self.root, omit_code=0x1C)
        report = audit_arch_matrix(self.root)
        self.assertFalse(report["ok"])
        check = check_by_name(report, "arch_families_mapped")
        self.assertFalse(check["ok"])
        self.assertIn("Rubin", check["detail"])

    def test_missing_inf_pci_id_fails(self):
        make_tree(self.root, inf_ids=("1000", "2000"))
        report = audit_arch_matrix(self.root)
        self.assertFalse(report["ok"])
        check = check_by_name(report, "pci_ids_match_inf")
        self.assertFalse(check["ok"])
        self.assertEqual(check["missing_from_inf"], ["DEV_3000"])

    def test_extra_inf_pci_id_fails(self):
        make_tree(self.root, inf_ids=SRC_IDS + ("9999",))
        report = audit_arch_matrix(self.root)
        self.assertFalse(report["ok"])
        check = check_by_name(report, "pci_ids_match_inf")
        self.assertEqual(check["extra_in_inf"], ["DEV_9999"])

    def test_missing_parity_doc_arch_row_fails(self):
        make_tree(self.root, omit_doc_code=0x13)
        report = audit_arch_matrix(self.root)
        self.assertFalse(report["ok"])
        check = check_by_name(report, "parity_doc_arch_codes")
        self.assertFalse(check["ok"])
        self.assertIn("0x13", check["detail"])


class RealRepoAndCliTests(unittest.TestCase):
    def test_real_repo_passes(self):
        report = audit_arch_matrix(ROOT)
        self.assertTrue(report["ok"], report["violations"])
        self.assertGreaterEqual(report["arch_count"], 11)
        self.assertGreaterEqual(report["pci_matched"], 95)
        self.assertEqual(report["pci"]["missing_from_inf"], [])
        self.assertEqual(report["pci"]["extra_in_inf"], [])

    def run_cli(self, *args):
        return subprocess.run(
            [sys.executable, str(TOOL), *args],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )

    def test_cli_json_real_repo(self):
        proc = self.run_cli("--json")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertTrue(report["ok"], report["violations"])
        self.assertGreaterEqual(report["arch_count"], 11)

    def test_cli_json_synthetic_failure_exit_1(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            make_tree(root, omit_family="Ada")
            proc = self.run_cli("--root", str(root), "--json")
            self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
            self.assertFalse(json.loads(proc.stdout)["ok"])

    def test_cli_markdown_stdout(self):
        proc = self.run_cli("--markdown")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("# GPU Architecture Matrix Audit", proc.stdout)
        self.assertIn("Maxwell1", proc.stdout)
        self.assertIn("Rubin", proc.stdout)


if __name__ == "__main__":
    unittest.main()
