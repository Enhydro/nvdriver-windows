#!/usr/bin/env python3
"""Unit tests for the UMD PE32+ DLL hygiene gate (`tools/check_umd_module.py`).

Synthetic PE32+ DLL byte fixtures are built from scratch (DOS + PE +
COFF + optional header, one `.rdata` section carrying the import and
export directories) — no real binaries are involved.
"""

from __future__ import annotations

import json
import struct
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from check_umd_module import audit_umd_file  # noqa: E402

TOOL = ROOT / "tools" / "check_umd_module.py"

PE_OFF = 0x80
SECTION_RVA = 0x1000
SECTION_RAW_OFF = 0x200
IMPORT_DIR_OFF = 0x000  # within-section offset
EXPORT_DIR_OFF = 0x100


def make_pe_dll_bytes(
    *,
    machine: int = 0x8664,
    magic: int = 0x20B,
    characteristics: int = 0x2022,  # EXECUTABLE | LARGE_ADDRESS | DLL
    dll_characteristics: int = 0x0160,  # DYNAMIC_BASE | HIGH_ENTROPY_VA | NX_COMPAT
    imports=None,
    exports=("OpenAdapter10_2",),
) -> bytes:
    if imports is None:
        imports = {"KERNEL32.dll": ["CreateFileA", "CloseHandle"]}
    section = bytearray(0x800)
    cursor = 0x200

    def alloc(data: bytes) -> int:
        nonlocal cursor
        rva = SECTION_RVA + cursor
        section[cursor : cursor + len(data)] = data
        cursor += len(data) + 1
        return rva

    # Import descriptors + thunks + strings.
    imp_rva = SECTION_RVA + IMPORT_DIR_OFF if imports else 0
    imp_size = (len(imports) + 1) * 20 if imports else 0
    descriptors = bytearray()
    for dll_name, funcs in imports.items():
        thunk_entries = []
        for func in funcs:
            hint_name_rva = alloc(struct.pack("<H", 0) + func.encode() + b"\x00")
            thunk_entries.append(hint_name_rva)
        thunk_entries.append(0)
        ilt_rva = alloc(struct.pack(f"<{len(thunk_entries)}Q", *thunk_entries))
        name_rva = alloc(dll_name.encode() + b"\x00")
        descriptors += struct.pack("<IIIII", ilt_rva, 0, 0, name_rva, ilt_rva)
    descriptors += b"\x00" * 20  # null descriptor
    section[IMPORT_DIR_OFF : IMPORT_DIR_OFF + len(descriptors)] = descriptors

    # Export directory + name/function/ordinal tables.
    exp_rva = SECTION_RVA + EXPORT_DIR_OFF
    name_rvas = [alloc(name.encode() + b"\x00") for name in exports]
    names_rva = alloc(struct.pack(f"<{len(name_rvas)}I", *name_rvas)) if name_rvas else 0
    funcs_rva = (
        alloc(struct.pack(f"<{len(exports)}I", *([SECTION_RVA] * len(exports))))
        if exports
        else 0
    )
    ords_rva = (
        alloc(struct.pack(f"<{len(exports)}H", *range(len(exports)))) if exports else 0
    )
    dll_name_rva = alloc(b"nvdriver_umd64.dll\x00")
    section[EXPORT_DIR_OFF : EXPORT_DIR_OFF + 40] = struct.pack(
        "<IIHHIIIIIII",
        0, 0, 0, 0, dll_name_rva, 1,
        len(exports), len(exports), funcs_rva, names_rva, ords_rva,
    )

    # Headers.
    file_bytes = bytearray(SECTION_RAW_OFF + len(section))
    file_bytes[0:2] = b"MZ"
    struct.pack_into("<I", file_bytes, 0x3C, PE_OFF)
    file_bytes[PE_OFF : PE_OFF + 4] = b"PE\x00\x00"
    struct.pack_into(
        "<HHIIIHH", file_bytes, PE_OFF + 4,
        machine, 1, 0, 0, 0, 240, characteristics,
    )
    opt_off = PE_OFF + 24
    struct.pack_into("<H", file_bytes, opt_off, magic)
    struct.pack_into("<I", file_bytes, opt_off + 16, SECTION_RVA)
    struct.pack_into("<Q", file_bytes, opt_off + 24, 0x180000000)
    struct.pack_into("<HH", file_bytes, opt_off + 68, 3, dll_characteristics)
    struct.pack_into("<I", file_bytes, opt_off + 108, 16)
    struct.pack_into("<II", file_bytes, opt_off + 112, exp_rva, 40)
    struct.pack_into("<II", file_bytes, opt_off + 120, imp_rva, imp_size)
    struct.pack_into(
        "<8sIIIIIIHHI", file_bytes, opt_off + 240,
        b".rdata\x00\x00", len(section), SECTION_RVA, len(section),
        SECTION_RAW_OFF, 0, 0, 0, 0, 0x40000040,
    )
    file_bytes[SECTION_RAW_OFF:] = section
    return bytes(file_bytes)


class UmdModuleGateTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.dir = Path(self._tmp.name)

    def write_dll(self, name: str, **kwargs) -> Path:
        path = self.dir / name
        path.write_bytes(make_pe_dll_bytes(**kwargs))
        return path

    def test_valid_dll_passes(self):
        path = self.write_dll("nvdriver_umd64.dll")
        report = audit_umd_file(path)
        self.assertTrue(report["passed"], report["errors"])
        self.assertEqual(report["errors"], [])
        self.assertTrue(report["is_dll"])
        self.assertTrue(report["has_required_export"])
        self.assertIn("OpenAdapter10_2", report["exports"])
        self.assertIn("KERNEL32.dll", report["import_dlls"])

    def test_missing_openadapter10_2_export_fails(self):
        path = self.write_dll("no_export.dll", exports=("OpenAdapter",))
        report = audit_umd_file(path)
        self.assertFalse(report["passed"])
        self.assertFalse(report["has_required_export"])
        self.assertTrue(
            any("OpenAdapter10_2" in e for e in report["errors"]), report["errors"]
        )

    def test_non_dll_and_wrong_machine_fail(self):
        non_dll = audit_umd_file(self.write_dll("exe.dll", characteristics=0x0002))
        self.assertFalse(non_dll["passed"])
        self.assertTrue(
            any("IMAGE_FILE_DLL" in e for e in non_dll["errors"]), non_dll["errors"]
        )

        wrong_machine = audit_umd_file(self.write_dll("i386.dll", machine=0x014C))
        self.assertFalse(wrong_machine["passed"])
        self.assertTrue(
            any("0x8664" in e for e in wrong_machine["errors"]),
            wrong_machine["errors"],
        )

    def test_wrong_magic_fails_cleanly(self):
        report = audit_umd_file(self.write_dll("pe32.dll", magic=0x10B))
        self.assertFalse(report["passed"])
        self.assertTrue(any("PE32+" in e for e in report["errors"]), report["errors"])

    def test_missing_aslr_nx_dll_characteristics_fail(self):
        # Only NX_COMPAT present: ASLR (DYNAMIC_BASE) + HIGH_ENTROPY_VA missing.
        path = self.write_dll("no_aslr.dll", dll_characteristics=0x0100)
        report = audit_umd_file(path)
        self.assertFalse(report["passed"])
        self.assertIn("DYNAMIC_BASE", report["missing_dll_characteristics"])
        self.assertIn("HIGH_ENTROPY_VA", report["missing_dll_characteristics"])
        self.assertNotIn("NX_COMPAT", report["missing_dll_characteristics"])

    def test_forbidden_proprietary_nvidia_imports_fail(self):
        for dll_name in ("NVOGLV64.dll", "nvcuda64.dll", "Nvwgf2umx.DLL"):
            with self.subTest(dll_name=dll_name):
                path = self.write_dll(
                    "forbidden.dll", imports={dll_name: ["SomeFunc"]}
                )
                report = audit_umd_file(path)
                self.assertFalse(report["passed"])
                self.assertTrue(
                    any("forbidden" in e.lower() for e in report["errors"]),
                    report["errors"],
                )
                self.assertIn(dll_name, report["forbidden_imports"])

    def test_dynamic_vcruntime_imports_fail(self):
        for dll_name in ("VCRUNTIME140.dll", "vcruntime140_1.dll", "msvcp140.dll"):
            with self.subTest(dll_name=dll_name):
                path = self.write_dll(
                    "dyn_crt.dll",
                    imports={dll_name: ["some_func"], "KERNEL32.dll": ["CreateFileA"]},
                )
                report = audit_umd_file(path)
                self.assertFalse(report["passed"])
                self.assertFalse(report["no_dynamic_vcruntime"])
                self.assertIn(dll_name, report["dynamic_crt_imports"])
                self.assertTrue(
                    any("+crt-static" in e for e in report["errors"]),
                    report["errors"],
                )

    def test_benign_system_imports_pass_no_dynamic_vcruntime(self):
        path = self.write_dll(
            "benign.dll",
            imports={
                "kernel32.dll": ["CreateFileA"],
                "ntdll.dll": ["NtQuerySystemInformation"],
            },
        )
        report = audit_umd_file(path)
        self.assertTrue(report["passed"], report["errors"])
        self.assertTrue(report["no_dynamic_vcruntime"])
        self.assertEqual(report["dynamic_crt_imports"], [])

    def test_cli_json_output(self):
        good = self.write_dll("good.dll")
        proc = subprocess.run(
            [sys.executable, str(TOOL), str(good), "--json"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertTrue(report["passed"], report["errors"])

        bad = self.write_dll("bad.dll", exports=())
        proc = subprocess.run(
            [sys.executable, str(TOOL), str(bad), "--json"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        self.assertFalse(json.loads(proc.stdout)["passed"])


if __name__ == "__main__":
    unittest.main()
