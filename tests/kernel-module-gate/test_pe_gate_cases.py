#!/usr/bin/env python3
"""Unit tests for the Windows PE32+ kernel-module hygiene gate.

Mirrors `nvdriver/tests/kernel-module-gate/test_gate_cases.py`.
"""

from __future__ import annotations

import struct
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from _pe64_reader import (
    DLL_CHAR_DYNAMIC_BASE,
    DLL_CHAR_FORCE_INTEGRITY,
    DLL_CHAR_GUARD_CF,
    DLL_CHAR_HIGH_ENTROPY_VA,
    DLL_CHAR_NX_COMPAT,
    IMAGE_FILE_MACHINE_AMD64,
    IMAGE_SCN_CNT_CODE,
    IMAGE_SCN_MEM_EXECUTE,
    IMAGE_SCN_MEM_READ,
    IMAGE_SCN_MEM_WRITE,
    IMAGE_SUBSYSTEM_NATIVE,
    PE32_PLUS_MAGIC,
    PE_PAGE_SIZE,
    Pe64Image,
    PeSection,
    parse_pe64,
)
from check_kernel_module import (
    FORBIDDEN_HVCI_IMPORTS,
    REVIEWED_HVCI_IMPORT_EXCEPTIONS,
    audit_pe_image,
)

RX_TEXT = PeSection(
    ".text",
    0x200,
    PE_PAGE_SIZE,
    0x200,
    0x200,
    IMAGE_SCN_CNT_CODE | IMAGE_SCN_MEM_EXECUTE | IMAGE_SCN_MEM_READ,
)


def make_clean_image(**overrides) -> Pe64Image:
    base = dict(
        path=Path("synthetic.sys"),
        size=16384,
        machine=IMAGE_FILE_MACHINE_AMD64,
        magic=PE32_PLUS_MAGIC,
        subsystem=IMAGE_SUBSYSTEM_NATIVE,
        dll_characteristics=(
            DLL_CHAR_DYNAMIC_BASE
            | DLL_CHAR_HIGH_ENTROPY_VA
            | DLL_CHAR_NX_COMPAT
            | DLL_CHAR_FORCE_INTEGRITY
        ),
        entry_rva=0x1000,
        image_base=0x140000000,
        section_alignment=PE_PAGE_SIZE,
        file_alignment=0x200,
        sections=[RX_TEXT],
        imports={
            "ntoskrnl.exe": [
                "ExAllocatePool2",
                "MmMapIoSpaceEx",
                "MmAllocateContiguousNodeMemory",
            ],
            "HAL.dll": ["KeStallExecutionProcessor"],
        },
    )
    base.update(overrides)
    return Pe64Image(**base)


CLEAN_DISASM = """
0000000140001000 <DriverEntry>:
  subq $0x48, %rsp
  xorl %eax, %eax
  addq $0x48, %rsp
  retq
"""


class PeKernelGateTests(unittest.TestCase):
    def test_accepts_clean_native_kernel_image(self):
        report = audit_pe_image(make_clean_image(), CLEAN_DISASM)
        self.assertTrue(report["passed"], report["errors"])
        self.assertEqual(report["largest_stack"], 0x48)
        self.assertEqual(report["simd_instructions"], 0)

    def test_rejects_non_native_subsystem(self):
        report = audit_pe_image(make_clean_image(subsystem=3), CLEAN_DISASM)
        self.assertFalse(report["passed"])
        self.assertTrue(any("IMAGE_SUBSYSTEM_NATIVE" in e for e in report["errors"]))

    def test_rejects_missing_force_integrity(self):
        chars = DLL_CHAR_DYNAMIC_BASE | DLL_CHAR_HIGH_ENTROPY_VA | DLL_CHAR_NX_COMPAT
        report = audit_pe_image(make_clean_image(dll_characteristics=chars), CLEAN_DISASM)
        self.assertFalse(report["passed"])
        self.assertTrue(any("FORCE_INTEGRITY" in e for e in report["errors"]))

    def test_rejects_user_mode_or_crt_imports(self):
        img = make_clean_image(imports={"ntoskrnl.exe": ["ExAllocatePool2"], "KERNEL32.dll": ["ExitProcess"]})
        report = audit_pe_image(img, CLEAN_DISASM)
        self.assertFalse(report["passed"])
        self.assertTrue(any("KERNEL32.dll" in e for e in report["errors"]))

    def test_rejects_oversized_stack_frame(self):
        big_stack = """
0000000140001000 <big_fn>:
  subq $0x410, %rsp
  retq
"""
        report = audit_pe_image(make_clean_image(), big_stack)
        self.assertFalse(report["passed"])
        self.assertEqual(report["largest_stack"], 0x410)
        self.assertTrue(any("exceeds 1024-byte limit" in e for e in report["errors"]))

    def test_rejects_avx_fp_and_x87_instructions(self):
        simd_disasm = """
0000000140001000 <simd_fn>:
  vmovdqu %ymm0, (%rsp)
  retq
"""
        report = audit_pe_image(make_clean_image(), simd_disasm)
        self.assertFalse(report["passed"])
        self.assertEqual(report["simd_instructions"], 1)

        fp_disasm = """
0000000140001000 <fp_fn>:
  addsd %xmm1, %xmm0
  retq
"""
        report_fp = audit_pe_image(make_clean_image(), fp_disasm)
        self.assertFalse(report_fp["passed"])
        self.assertEqual(report_fp["simd_instructions"], 1)

    def test_rejects_chkstk_reference(self):
        chkstk_disasm = """
0000000140001000 <probe_fn>:
  callq 0x140002000 <__chkstk>
  retq
"""
        report = audit_pe_image(make_clean_image(), chkstk_disasm)
        self.assertFalse(report["passed"])
        self.assertTrue(any("__chkstk" in e for e in report["errors"]))

    def test_accepts_rx_text_plus_rw_data_sections(self):
        rw_data = PeSection(
            ".data", 0x200, 0x2000, 0x200, 0x400, IMAGE_SCN_MEM_READ | IMAGE_SCN_MEM_WRITE
        )
        report = audit_pe_image(
            make_clean_image(sections=[RX_TEXT, rw_data]), CLEAN_DISASM
        )
        self.assertTrue(report["passed"], report["errors"])
        self.assertEqual(report["section_alignment"], "0x1000")

    def test_rejects_rwx_section(self):
        rwx_text = PeSection(
            ".text",
            0x200,
            PE_PAGE_SIZE,
            0x200,
            0x200,
            IMAGE_SCN_MEM_EXECUTE | IMAGE_SCN_MEM_READ | IMAGE_SCN_MEM_WRITE,
        )
        report = audit_pe_image(make_clean_image(sections=[rwx_text]), CLEAN_DISASM)
        self.assertFalse(report["passed"])
        self.assertTrue(
            any("RWX" in e and ".text" in e for e in report["errors"]),
            report["errors"],
        )

    def test_rejects_misaligned_section(self):
        subpage = PeSection(
            ".text",
            0x200,
            0x800,
            0x200,
            0x200,
            IMAGE_SCN_MEM_EXECUTE | IMAGE_SCN_MEM_READ,
        )
        report = audit_pe_image(make_clean_image(sections=[subpage]), CLEAN_DISASM)
        self.assertFalse(report["passed"])
        self.assertTrue(
            any("0x1000-aligned" in e for e in report["errors"]), report["errors"]
        )

    def test_rejects_invalid_section_alignment(self):
        non_power_two = audit_pe_image(
            make_clean_image(section_alignment=0x1800), CLEAN_DISASM
        )
        self.assertFalse(non_power_two["passed"])
        self.assertTrue(
            any("power of two" in e for e in non_power_two["errors"]),
            non_power_two["errors"],
        )

        unaligned_to_section = audit_pe_image(
            make_clean_image(section_alignment=0x2000), CLEAN_DISASM
        )
        self.assertFalse(unaligned_to_section["passed"])
        self.assertTrue(
            any("SectionAlignment-aligned" in e for e in unaligned_to_section["errors"]),
            unaligned_to_section["errors"],
        )

    def test_parse_pe64_exposes_section_alignment(self):
        pe_off = 0x80
        opt_off = pe_off + 24
        section_rva = PE_PAGE_SIZE
        data = bytearray(0x800)
        data[0:2] = b"MZ"
        struct.pack_into("<I", data, 0x3C, pe_off)
        data[pe_off : pe_off + 4] = b"PE\x00\x00"
        struct.pack_into("<HHIIIHH", data, pe_off + 4, 0x8664, 1, 0, 0, 0, 240, 0x2022)
        struct.pack_into("<H", data, opt_off, 0x20B)
        struct.pack_into("<I", data, opt_off + 16, section_rva)
        struct.pack_into("<Q", data, opt_off + 24, 0x140000000)
        struct.pack_into("<II", data, opt_off + 32, 0x1000, 0x200)
        struct.pack_into("<HH", data, opt_off + 68, 1, 0x01E0)
        struct.pack_into("<I", data, opt_off + 108, 16)
        struct.pack_into(
            "<8sIIIIIIHHI",
            data,
            opt_off + 240,
            b".text\x00\x00\x00",
            0x200,
            section_rva,
            0x200,
            0x400,
            0,
            0,
            0,
            0,
            IMAGE_SCN_CNT_CODE | IMAGE_SCN_MEM_EXECUTE | IMAGE_SCN_MEM_READ,
        )
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "synthetic.sys"
            path.write_bytes(bytes(data))
            img = parse_pe64(path)
        self.assertEqual(img.section_alignment, 0x1000)
        self.assertEqual(img.file_alignment, 0x200)
        self.assertEqual(len(img.sections), 1)
        self.assertEqual(img.sections[0].virtual_address, 0x1000)

    def test_rejects_forbidden_hvci_imports(self):
        for func in (
            "MmMapIoSpace",
            "MmAllocateContiguousMemory",
            "MmAllocateContiguousMemorySpecifyCache",
            "MmAllocateContiguousMemorySpecifyCacheNode",
            "MmProtectMdlSystemAddress",
            "ExAllocatePoolWithTag",
            "ExAllocatePoolWithQuotaTag",
            "MmMapLockedPagesSpecifyCache",
            "ZwCreateSection",
            "ZwAllocateVirtualMemory",
        ):
            with self.subTest(func=func):
                img = make_clean_image(
                    imports={
                        "ntoskrnl.exe": ["ExAllocatePool2", func],
                        "HAL.dll": ["KeStallExecutionProcessor"],
                    }
                )
                report = audit_pe_image(img, CLEAN_DISASM)
                self.assertFalse(report["passed"])
                self.assertTrue(
                    any(
                        "forbidden HVCI-incompatible" in e and func in e
                        for e in report["errors"]
                    ),
                    report["errors"],
                )

    def test_reviewed_hvci_allowed_imports(self):
        self.assertEqual(
            REVIEWED_HVCI_IMPORT_EXCEPTIONS,
            {"mmmapiospaceex", "mmallocatecontiguousnodememory"},
        )
        report = audit_pe_image(make_clean_image(), CLEAN_DISASM)
        self.assertTrue(report["passed"], report["errors"])
        self.assertEqual(
            report["reviewed_hvci_import_exceptions"],
            [
                "ntoskrnl.exe!MmAllocateContiguousNodeMemory",
                "ntoskrnl.exe!MmMapIoSpaceEx",
            ],
        )

    def test_no_reviewed_exceptions_reported_for_clean_image_without_them(self):
        img = make_clean_image(
            imports={
                "ntoskrnl.exe": ["ExAllocatePool2"],
                "HAL.dll": ["KeStallExecutionProcessor"],
            }
        )
        report = audit_pe_image(img, CLEAN_DISASM)
        self.assertTrue(report["passed"], report["errors"])
        self.assertEqual(report["reviewed_hvci_import_exceptions"], [])

    def test_hvci_contiguous_family_fully_covered(self):
        for legacy in (
            "mmallocatecontiguousmemory",
            "mmallocatecontiguousmemoryspecifycache",
            "mmallocatecontiguousmemoryspecifycachenode",
        ):
            self.assertIn(legacy, FORBIDDEN_HVCI_IMPORTS)
        self.assertIn(
            "mmallocatecontiguousnodememory", REVIEWED_HVCI_IMPORT_EXCEPTIONS
        )
        self.assertNotIn(
            "mmallocatecontiguousnodememory", FORBIDDEN_HVCI_IMPORTS
        )

    def test_guard_cf_reported_not_required(self):
        report = audit_pe_image(make_clean_image(), CLEAN_DISASM)
        self.assertFalse(report["guard_cf"])
        guarded = make_clean_image(
            dll_characteristics=(
                DLL_CHAR_DYNAMIC_BASE
                | DLL_CHAR_HIGH_ENTROPY_VA
                | DLL_CHAR_NX_COMPAT
                | DLL_CHAR_FORCE_INTEGRITY
                | DLL_CHAR_GUARD_CF
            )
        )
        report_guarded = audit_pe_image(guarded, CLEAN_DISASM)
        self.assertTrue(report_guarded["guard_cf"])
        self.assertTrue(report_guarded["passed"], report_guarded["errors"])


class HvciDmaAllocatorSourcePins(unittest.TestCase):
    """Pin the Q6-resolved NX contiguous allocator swap in kernel-wddm source."""

    def _read(self, rel: str) -> str:
        return (ROOT / rel).read_text(encoding="utf-8")

    def test_defs_import_nx_allocator_and_free_only(self):
        defs = self._read("kernel-wddm/defs/ntoskrnl.def")
        self.assertIn("MmAllocateContiguousNodeMemory", defs)
        self.assertIn("MmFreeContiguousMemory", defs)
        for banned in (
            "MmAllocateContiguousMemory\n",
            "MmAllocateContiguousMemorySpecifyCache",
            "MmAllocateContiguousMemorySpecifyCacheNode",
            "MmFreeContiguousMemorySpecifyCache",
        ):
            self.assertNotIn(banned, defs)

    def test_nt_bindings_expose_node_allocator_with_protect(self):
        nt = self._read("kernel-wddm/src/nt.rs")
        start = nt.index("pub fn MmAllocateContiguousNodeMemory(")
        end = nt.index(") -> Pvoid;", start)
        signature = nt[start:end]
        for token in (
            "number_of_bytes: usize",
            "lowest_acceptable_address: u64",
            "highest_acceptable_address: u64",
            "boundary_address_multiple: u64",
            "protect: u32",
            "preferred_node: u32",
        ):
            self.assertIn(token, signature)
        self.assertNotIn("MmAllocateContiguousMemorySpecifyCache", nt)
        self.assertNotIn("MmFreeContiguousMemorySpecifyCache", nt)
        self.assertIn("pub const MM_ANY_NODE_OK: u32 = 0x8000_0000;", nt)
        self.assertIn("pub const PAGE_WRITECOMBINE: u32 = 0x400;", nt)

    def test_dma_uses_nx_node_allocator_and_symmetric_free(self):
        dma = self._read("kernel-wddm/src/dma.rs")
        self.assertIn("MmAllocateContiguousNodeMemory", dma)
        self.assertIn("MM_ANY_NODE_OK", dma)
        self.assertIn("PAGE_READWRITE", dma)
        self.assertIn("PAGE_READWRITE | PAGE_NOCACHE", dma)
        self.assertIn("PAGE_READWRITE | PAGE_WRITECOMBINE", dma)
        self.assertNotIn("PAGE_EXECUTE", dma)
        self.assertNotIn("MmAllocateContiguousMemorySpecifyCache", dma)
        self.assertNotIn("MmFreeContiguousMemorySpecifyCache", dma)
        self.assertEqual(dma.count("MmFreeContiguousMemory("), 2)
        self.assertIn("MmFreeContiguousMemory(raw)", dma)
        self.assertIn("MmFreeContiguousMemory(p)", dma)
        self.assertIn("`IRQL <= APC_LEVEL` (alloc) /", dma)
        self.assertIn("`IRQL <= DISPATCH_LEVEL` (free)", dma)


if __name__ == "__main__":
    unittest.main()
