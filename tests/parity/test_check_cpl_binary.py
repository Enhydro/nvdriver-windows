#!/usr/bin/env python3
"""Unit tests for the CPL PE32+ binary gate (`tools/check_cpl_binary.py`).

Synthetic PE32+ EXE byte fixtures (DOS + PE + COFF + optional header,
one `.rdata` section with the import directory) — no real binaries.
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

from check_cpl_binary import audit_cpl_file  # noqa: E402

TOOL = ROOT / "tools" / "check_cpl_binary.py"

PE_OFF = 0x80
SECTION_RVA = 0x1000
SECTION_RAW_OFF = 0x200
IMPORT_DIR_OFF = 0x000


def make_pe_exe_bytes(
    *,
    machine: int = 0x8664,
    magic: int = 0x20B,
    characteristics: int = 0x0022,  # EXECUTABLE | LARGE_ADDRESS (no DLL bit)
    subsystem: int = 3,  # WINDOWS_CUI
    dll_characteristics: int = 0x0140,  # DYNAMIC_BASE | NX_COMPAT
    imports=None,
) -> bytes:
    if imports is None:
        imports = {"KERNEL32.dll": ["CreateFileA"], "USER32.dll": ["MessageBoxA"]}
    section = bytearray(0x800)
    cursor = 0x100

    def alloc(data: bytes) -> int:
        nonlocal cursor
        rva = SECTION_RVA + cursor
        section[cursor : cursor + len(data)] = data
        cursor += len(data) + 1
        return rva

    descriptors = bytearray()
    for dll_name, funcs in imports.items():
        thunk_entries = []
        for func in funcs:
            thunk_entries.append(alloc(struct.pack("<H", 0) + func.encode() + b"\x00"))
        thunk_entries.append(0)
        ilt_rva = alloc(struct.pack(f"<{len(thunk_entries)}Q", *thunk_entries))
        name_rva = alloc(dll_name.encode() + b"\x00")
        descriptors += struct.pack("<IIIII", ilt_rva, 0, 0, name_rva, ilt_rva)
    descriptors += b"\x00" * 20
    section[IMPORT_DIR_OFF : IMPORT_DIR_OFF + len(descriptors)] = descriptors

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
    struct.pack_into("<Q", file_bytes, opt_off + 24, 0x140000000)
    struct.pack_into("<HH", file_bytes, opt_off + 68, subsystem, dll_characteristics)
    struct.pack_into("<I", file_bytes, opt_off + 108, 16)
    struct.pack_into(
        "<II", file_bytes, opt_off + 120,
        SECTION_RVA + IMPORT_DIR_OFF, len(descriptors),
    )
    struct.pack_into(
        "<8sIIIIIIHHI", file_bytes, opt_off + 240,
        b".rdata\x00\x00", len(section), SECTION_RVA, len(section),
        SECTION_RAW_OFF, 0, 0, 0, 0, 0x40000040,
    )
    file_bytes[SECTION_RAW_OFF:] = section
    return bytes(file_bytes)


class CplBinaryGateTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.dir = Path(self._tmp.name)

    def write_exe(self, name: str, **kwargs) -> Path:
        path = self.dir / name
        path.write_bytes(make_pe_exe_bytes(**kwargs))
        return path

    def test_valid_cui_exe_passes(self):
        report = audit_cpl_file(self.write_exe("cui.exe", subsystem=3))
        self.assertTrue(report["passed"], report["errors"])
        self.assertFalse(report["is_dll"])
        self.assertEqual(report["subsystem"], 3)
        self.assertTrue(report["no_dynamic_vcruntime"])

    def test_valid_gui_exe_passes(self):
        report = audit_cpl_file(self.write_exe("gui.exe", subsystem=2))
        self.assertTrue(report["passed"], report["errors"])
        self.assertEqual(report["subsystem"], 2)

    def test_dll_flag_set_fails(self):
        report = audit_cpl_file(
            self.write_exe("actually_dll.exe", characteristics=0x2022)
        )
        self.assertFalse(report["passed"])
        self.assertTrue(report["is_dll"])
        self.assertTrue(
            any("IMAGE_FILE_DLL" in e for e in report["errors"]), report["errors"]
        )

    def test_wrong_machine_magic_and_subsystem_fail(self):
        wrong_machine = audit_cpl_file(self.write_exe("i386.exe", machine=0x014C))
        self.assertFalse(wrong_machine["passed"])
        self.assertTrue(
            any("0x8664" in e for e in wrong_machine["errors"]),
            wrong_machine["errors"],
        )
        wrong_magic = audit_cpl_file(self.write_exe("pe32.exe", magic=0x10B))
        self.assertFalse(wrong_magic["passed"])
        self.assertTrue(
            any("PE32+" in e for e in wrong_magic["errors"]),
            wrong_magic["errors"],
        )
        native_subsystem = audit_cpl_file(
            self.write_exe("native.exe", subsystem=1)
        )
        self.assertFalse(native_subsystem["passed"])
        self.assertTrue(
            any("subsystem" in e for e in native_subsystem["errors"]),
            native_subsystem["errors"],
        )

    def test_missing_aslr_nx_fails(self):
        report = audit_cpl_file(
            self.write_exe("no_hardening.exe", dll_characteristics=0)
        )
        self.assertFalse(report["passed"])
        self.assertIn("DYNAMIC_BASE", report["missing_dll_characteristics"])
        self.assertIn("NX_COMPAT", report["missing_dll_characteristics"])

    def test_dynamic_crt_imports_fail(self):
        for dll_name in ("VCRUNTIME140.dll", "vcruntime140_1.dll", "msvcp140.dll"):
            with self.subTest(dll_name=dll_name):
                report = audit_cpl_file(
                    self.write_exe(
                        "dyn.exe",
                        imports={dll_name: ["memcpy"], "KERNEL32.dll": ["ExitProcess"]},
                    )
                )
                self.assertFalse(report["passed"])
                self.assertFalse(report["no_dynamic_vcruntime"])
                self.assertIn(dll_name, report["dynamic_crt_imports"])

    def test_forbidden_nvidia_imports_fail(self):
        for dll_name in ("nvapi64.dll", "nvwgf2umx.dll", "NVML.DLL"):
            with self.subTest(dll_name=dll_name):
                report = audit_cpl_file(
                    self.write_exe(
                        "forbidden.exe", imports={dll_name: ["SomeFunc"]}
                    )
                )
                self.assertFalse(report["passed"])
                self.assertTrue(report["forbidden_imports"], report["errors"])

    def test_cli_json_and_missing_file_exit_2(self):
        good = self.write_exe("good.exe")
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
        self.assertIn("no_dynamic_vcruntime", report)

        proc = subprocess.run(
            [sys.executable, str(TOOL), str(self.dir / "missing.exe"), "--json"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 2, proc.stdout + proc.stderr)
        self.assertFalse(json.loads(proc.stdout)["passed"])


if __name__ == "__main__":
    unittest.main()
