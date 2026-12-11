#!/usr/bin/env python3
"""Unit tests for the UMD ABI/export contract auditor.

Synthetic UMD trees mirror the real layout (`Cargo.toml`, `lib.rs`,
`abi.rs`, `warp_delegate.rs`); mutations cover missing export,
wrong lib name/crate-type, wrong slot count / size proof, and
proprietary NVIDIA references. The real repo must pass cleanly.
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

from audit_umd_abi import audit_umd_abi  # noqa: E402

TOOL = ROOT / "tools" / "audit_umd_abi.py"
UMD = Path("umd") / "nvdriver-umd"


def write_file(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def make_tree(
    root: Path,
    *,
    slot_count: int = 150,
    device_funcs_size: str = "0x4b0",
    lib_name: str = "nvdriver_umd64",
    crate_types: str = '["cdylib", "rlib"]',
    export_name: str = "OpenAdapter10_2",
    dxgi_names=("DxgiBaseFunctions", "Dxgi13Functions"),
    warp_form: str = "literal",
    extra_src: str = "",
) -> None:
    write_file(
        root,
        str(UMD / "Cargo.toml"),
        '[package]\nname = "nvdriver-umd"\nversion = "0.1.0"\nedition = "2024"\n\n'
        f'[lib]\nname = "{lib_name}"\ncrate-type = {crate_types}\n\n'
        '[features]\ndefault = []\nwarp-delegate = []\n\n'
        '[workspace]\n\n[profile.release]\npanic = "unwind"\n',
    )
    write_file(
        root,
        str(UMD / "src" / "lib.rs"),
        "#![no_std]\n\n"
        "#[unsafe(no_mangle)]\n"
        f'pub unsafe extern "system" fn {export_name}(args: *mut u8) -> i32 {{ 0 }}\n',
    )
    fields = "\n".join(
        f"    pub pfnSlot{i}: Option<unsafe extern \"system\" fn()>," for i in range(slot_count)
    )
    write_file(
        root,
        str(UMD / "src" / "abi.rs"),
        "pub struct D3D11DdiDeviceFuncs {\n" + fields + "\n}\n"
        f"pub struct {dxgi_names[0]} {{ pub pfnPresent: Option<usize> }}\n"
        f"pub struct {dxgi_names[1]} {{ pub pfnPresent1: Option<usize> }}\n"
        "pub struct D3D10DdiArgOpenAdapter { pub hRTAdapter: usize }\n"
        "pub struct D3D10_2DdiAdapterFuncs { pub pfnGetCaps: Option<usize> }\n"
        "pub struct D3D10DdiArgCreateDevice { pub hRTDevice: usize }\n"
        "const _: () = {\n"
        f"    assert_eq!(core::mem::size_of::<D3D11DdiDeviceFuncs>(), {device_funcs_size});\n"
        f"    assert_eq!(core::mem::size_of::<{dxgi_names[0]}>(), 0x38);\n"
        f"    assert_eq!(core::mem::size_of::<{dxgi_names[1]}>(), 0x90);\n"
        "    assert_eq!(core::mem::size_of::<D3D10DdiArgOpenAdapter>(), 0x28);\n"
        "    assert_eq!(core::mem::size_of::<D3D10_2DdiAdapterFuncs>(), 0x28);\n"
        "    assert_eq!(core::mem::size_of::<D3D10DdiArgCreateDevice>(), 0x58);\n"
        "};\n",
    )
    if warp_form == "chars":
        spelled = ", ".join(f"b'{ch}' as u16" for ch in "d3d10warp.dll")
        warp_body = (
            "    const DLL_NAME: [u16; 15] = [" + spelled + ", 0];\n"
            "    let flags = LOAD_LIBRARY_SEARCH_SYSTEM32;\n"
        )
    else:
        warp_body = (
            '    let name = "d3d10warp.dll";\n'
            "    let flags = LOAD_LIBRARY_SEARCH_SYSTEM32;\n"
        )
    write_file(
        root,
        str(UMD / "src" / "warp_delegate.rs"),
        "const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;\n"
        "pub(crate) unsafe fn load_warp() {\n" + warp_body + "}\n",
    )
    if extra_src:
        write_file(root, str(UMD / "src" / "extra.rs"), extra_src)


def check_by_name(report, name):
    return next(c for c in report["checks"] if c["name"] == name)


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)

    def test_valid_tree_passes(self):
        make_tree(self.root)
        report = audit_umd_abi(self.root)
        self.assertTrue(report["ok"], report["violations"])
        self.assertEqual(report["device_func_slots"], 150)

    def test_ticket_dxgi_alias_names_pass(self):
        make_tree(
            self.root,
            dxgi_names=("DxgiDdiBaseFunctions", "Dxgi1_3DdiBaseFunctions"),
        )
        report = audit_umd_abi(self.root)
        self.assertTrue(report["ok"], report["violations"])
        self.assertTrue(check_by_name(report, "abi_dxgi_base_sizes")["ok"])

    def test_warp_char_array_load_passes(self):
        make_tree(self.root, warp_form="chars")
        report = audit_umd_abi(self.root)
        self.assertTrue(report["ok"], report["violations"])
        warp = check_by_name(report, "warp_delegate_system32_load")
        self.assertEqual(warp["d3d10warp_load"], "utf16 char array")

    def test_missing_openadapter10_2_export_fails(self):
        make_tree(self.root, export_name="OpenAdapter10")
        report = audit_umd_abi(self.root)
        self.assertFalse(report["ok"])
        self.assertFalse(check_by_name(report, "export_open_adapter10_2")["ok"])

    def test_wrong_lib_name_or_missing_cdylib_fails(self):
        for kwargs in (
            {"lib_name": "wrong_name"},
            {"crate_types": '["rlib"]'},
        ):
            with self.subTest(kwargs=kwargs):
                make_tree(self.root, **kwargs)
                report = audit_umd_abi(self.root)
                self.assertFalse(report["ok"])
                self.assertFalse(
                    check_by_name(report, "manifest_lib_name_cdylib")["ok"]
                )

    def test_wrong_slot_count_fails(self):
        make_tree(self.root, slot_count=149)
        report = audit_umd_abi(self.root)
        self.assertFalse(report["ok"])
        check = check_by_name(report, "abi_device_funcs_size_and_slots")
        self.assertFalse(check["ok"])
        self.assertEqual(check["slot_count"], 149)
        self.assertEqual(report["device_func_slots"], 149)

    def test_wrong_device_funcs_size_proof_fails(self):
        make_tree(self.root, device_funcs_size="0x4a8")
        report = audit_umd_abi(self.root)
        self.assertFalse(report["ok"])
        self.assertFalse(
            check_by_name(report, "abi_device_funcs_size_and_slots")["ok"]
        )

    def test_proprietary_nvidia_reference_fails(self):
        make_tree(
            self.root,
            extra_src='pub const LEAK: &str = "nvwgf2umx.dll";\n',
        )
        report = audit_umd_abi(self.root)
        self.assertFalse(report["ok"])
        check = check_by_name(report, "no_forbidden_nvidia_refs")
        self.assertFalse(check["ok"])
        self.assertTrue(
            any(h["stem"] == "nvwgf2umx" for h in check["hits"]), check["hits"]
        )


class RealRepoAndCliTests(unittest.TestCase):
    def test_real_repo_passes(self):
        report = audit_umd_abi(ROOT)
        self.assertTrue(report["ok"], report["violations"])
        self.assertEqual(report["device_func_slots"], 150)
        self.assertEqual(
            {c["name"] for c in report["checks"]},
            {
                "manifest_lib_name_cdylib",
                "manifest_warp_delegate_feature",
                "manifest_release_panic_unwind",
                "manifest_zero_external_deps",
                "export_open_adapter10_2",
                "abi_device_funcs_size_and_slots",
                "abi_dxgi_base_sizes",
                "abi_arg_sizes",
                "warp_delegate_system32_load",
                "no_forbidden_nvidia_refs",
            },
        )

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

    def test_cli_json_synthetic_failure_exit_1(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            make_tree(root, slot_count=12)
            proc = self.run_cli("--root", str(root), "--json")
            self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
            self.assertFalse(json.loads(proc.stdout)["ok"])

    def test_cli_markdown_stdout(self):
        proc = self.run_cli("--markdown")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("# UMD ABI Audit", proc.stdout)
        self.assertIn("abi_device_funcs_size_and_slots", proc.stdout)


if __name__ == "__main__":
    unittest.main()
