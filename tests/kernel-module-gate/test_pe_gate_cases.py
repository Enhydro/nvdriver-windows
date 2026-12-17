#!/usr/bin/env python3
"""Unit tests for the Windows PE32+ kernel-module hygiene gate.

Mirrors `nvdriver/tests/kernel-module-gate/test_gate_cases.py`.
Synthetic PE fixtures only; no built `.sys` is needed.

HVCI coverage follows docs/HVCI_VBS_COMPAT_SPEC.md §5 (R1-R4, R6):
- RWX sections rejected; page-aligned RX/RW sections accepted;
- `SectionAlignment` / section virtual-address alignment enforced;
- HVCI-impacted legacy import functions denied; reviewed exceptions allowed;
- `GUARD_CF` reported, half-marked image (bit without load-config CFG
  table) rejected; `cet_compat` reported as `not-marked` and never gated;
- source tripwire for executable-pool flags and `ExAllocatePool2`
  calls missing `POOL_FLAG_NON_PAGED`.
"""

from __future__ import annotations

import re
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


RX = IMAGE_SCN_MEM_READ | IMAGE_SCN_MEM_EXECUTE
RW = IMAGE_SCN_MEM_READ | IMAGE_SCN_MEM_WRITE

# HVCI R6 source tripwire: executable-allocation request tokens, legacy
# non-NX pool API spellings, and modern `ExAllocatePool2` calls that fail
# to request `POOL_FLAG_NON_PAGED`.
FORBIDDEN_SOURCE_TOKEN_RE = re.compile(
    r"\bPOOL_FLAG_NON_PAGED_EXECUTE\b"
    r"|\bPAGE_EXECUTE(?:_READWRITE|_WRITECOPY|_READ)?\b"
    r"|\b(?:ExAllocatePoolWithQuotaTag|ExAllocatePoolWithQuota"
    r"|ExAllocatePoolWithTag|ExAllocatePool)\b"
)
EX_ALLOCATE_POOL2_CALL_RE = re.compile(r"\bExAllocatePool2\s*\(([^)]*)\)", re.DOTALL)
NON_PAGED_FLAG_RE = re.compile(r"\bPOOL_FLAG_NON_PAGED\b")


def find_pool_flag_violations(text: str) -> list[tuple[int, str]]:
    """Return (line, matched token/call) for every source-tripwire hit."""
    hits: list[tuple[int, str]] = []
    for match in FORBIDDEN_SOURCE_TOKEN_RE.finditer(text):
        line = text.count("\n", 0, match.start()) + 1
        hits.append((line, match.group(0)))
    for match in EX_ALLOCATE_POOL2_CALL_RE.finditer(text):
        line_start = text.rfind("\n", 0, match.start()) + 1
        prefix = text[line_start:match.start()]
        # Skip the extern declaration `pub fn ExAllocatePool2(flags: u64, ...)`.
        if re.search(r"\bfn\s+$", prefix):
            continue
        if NON_PAGED_FLAG_RE.search(match.group(1)):
            continue
        line = text.count("\n", 0, match.start()) + 1
        hits.append((line, " ".join(match.group(0).split())))
    return hits


def make_section(
    name: str,
    virtual_address: int,
    characteristics: int,
    *,
    virtual_size: int = 0x1000,
    raw_size: int = 0x1000,
    raw_offset: int = 0x400,
) -> PeSection:
    return PeSection(name, virtual_size, virtual_address, raw_size, raw_offset, characteristics)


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
        sections=[
            make_section(".text", 0x1000, RX),
            make_section(".data", 0x2000, RW, raw_offset=0x1400),
        ],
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
        self.assertFalse(report["guard_cf"])
        self.assertEqual(report["cet_compat"], "not-marked")

    def test_rejects_non_native_subsystem(self):
        report = audit_pe_image(make_clean_image(subsystem=3), CLEAN_DISASM)
        self.assertFalse(report["passed"])
        self.assertTrue(any("IMAGE_SUBSYSTEM_NATIVE" in e for e in report["errors"]))

    def test_rejects_missing_force_integrity(self):
        chars = DLL_CHAR_DYNAMIC_BASE | DLL_CHAR_HIGH_ENTROPY_VA | DLL_CHAR_NX_COMPAT
        report = audit_pe_image(make_clean_image(dll_characteristics=chars), CLEAN_DISASM)
        self.assertFalse(report["passed"])
        self.assertTrue(any("FORCE_INTEGRITY" in e for e in report["errors"]))

    def test_reports_guard_cf_and_rejects_half_marked_image(self):
        chars = (
            DLL_CHAR_DYNAMIC_BASE
            | DLL_CHAR_HIGH_ENTROPY_VA
            | DLL_CHAR_NX_COMPAT
            | DLL_CHAR_FORCE_INTEGRITY
            | DLL_CHAR_GUARD_CF
        )
        half_marked = audit_pe_image(
            make_clean_image(dll_characteristics=chars), CLEAN_DISASM
        )
        self.assertFalse(half_marked["passed"])
        self.assertTrue(half_marked["guard_cf"])
        self.assertTrue(
            any("half-marked" in e or "CFG table" in e for e in half_marked["errors"]),
            half_marked["errors"],
        )

        fully_marked = audit_pe_image(
            make_clean_image(
                dll_characteristics=chars,
                load_config_guard_flags=0x500,
                load_config_cfg_table_present=True,
            ),
            CLEAN_DISASM,
        )
        self.assertTrue(fully_marked["passed"], fully_marked["errors"])
        self.assertTrue(fully_marked["guard_cf"])

    def test_rejects_hvci_impacted_import_functions(self):
        for func in (
            "MmProtectMdlSystemAddress",
            "ExAllocatePoolWithTag",
            "ExAllocatePoolWithQuotaTag",
            "ZwMapViewOfSection",
        ):
            with self.subTest(func=func):
                img = make_clean_image(
                    imports={"ntoskrnl.exe": ["ExAllocatePool2", func]}
                )
                report = audit_pe_image(img, CLEAN_DISASM)
                self.assertFalse(report["passed"])
                self.assertTrue(
                    any(func in e and "HVCI-impacted" in e for e in report["errors"]),
                    report["errors"],
                )

    def test_allows_reviewed_hvci_impacted_import_exceptions(self):
        # Reviewed exceptions used by the driver today (HVCI spec §5 R3).
        img = make_clean_image(
            imports={
                "ntoskrnl.exe": [
                    "ExAllocatePool2",
                    "MmMapIoSpaceEx",
                ]
            }
        )
        report = audit_pe_image(img, CLEAN_DISASM)
        self.assertTrue(report["passed"], report["errors"])

    def test_rejects_user_mode_or_crt_imports(self):
        img = make_clean_image(imports={"ntoskrnl.exe": ["ExAllocatePool2"], "KERNEL32.dll": ["ExitProcess"]})
        report = audit_pe_image(img, CLEAN_DISASM)
        self.assertFalse(report["passed"])
        self.assertTrue(any("KERNEL32.dll" in e for e in report["errors"]))

    def test_rejects_writable_and_executable_section(self):
        rwx = make_section(".text", 0x1000, RX | IMAGE_SCN_MEM_WRITE)
        report = audit_pe_image(make_clean_image(sections=[rwx]), CLEAN_DISASM)
        self.assertFalse(report["passed"])
        self.assertTrue(
            any(
                "writable and executable" in e and ".text" in e
                for e in report["errors"]
            ),
            report["errors"],
        )

    def test_accepts_rx_text_and_rw_data_sections(self):
        sections = [
            make_section(".text", 0x1000, RX),
            make_section(".data", 0x2000, RW, raw_offset=0x1400),
        ]
        report = audit_pe_image(make_clean_image(sections=sections), CLEAN_DISASM)
        self.assertTrue(report["passed"], report["errors"])

    def test_rejects_misaligned_section_or_section_alignment(self):
        unaligned_section = make_section(".text", 0x1800, RX)
        report = audit_pe_image(
            make_clean_image(sections=[unaligned_section]), CLEAN_DISASM
        )
        self.assertFalse(report["passed"])
        self.assertTrue(
            any("0x1000-aligned" in e for e in report["errors"]), report["errors"]
        )

        report_low = audit_pe_image(
            make_clean_image(section_alignment=0x200), CLEAN_DISASM
        )
        self.assertFalse(report_low["passed"])
        self.assertTrue(
            any("below PAGE_SIZE" in e for e in report_low["errors"]),
            report_low["errors"],
        )

        report_nonpow2 = audit_pe_image(
            make_clean_image(section_alignment=0x3000), CLEAN_DISASM
        )
        self.assertFalse(report_nonpow2["passed"])
        self.assertTrue(
            any("not a power of two" in e for e in report_nonpow2["errors"]),
            report_nonpow2["errors"],
        )

    def test_empty_zero_size_section_is_not_treated_as_misaligned(self):
        zero = make_section(".empty", 0x1234, 0, virtual_size=0)
        report = audit_pe_image(
            make_clean_image(
                sections=[make_section(".text", 0x1000, RX), zero]
            ),
            CLEAN_DISASM,
        )
        self.assertTrue(report["passed"], report["errors"])

    def test_source_tripwire_regex_matches_legacy_and_unsafe_pool(self):
        for text in (
            "POOL_FLAG_NON_PAGED_EXECUTE",
            "PAGE_EXECUTE",
            "PAGE_EXECUTE_READ",
            "PAGE_EXECUTE_READWRITE",
            "PAGE_EXECUTE_WRITECOPY",
            "ExAllocatePool",
            "ExAllocatePoolWithTag",
            "ExAllocatePoolWithQuota",
            "ExAllocatePoolWithQuotaTag",
            "ExAllocatePool2(0, 16, TAG)",
            "ExAllocatePool2(\n    POOL_FLAG_PAGED,\n    16,\n    TAG)",
        ):
            with self.subTest(text=text):
                self.assertTrue(find_pool_flag_violations(text))
        for text in (
            "ExAllocatePool3",
            "POOL_FLAG_NON_PAGED",
            "ExAllocatePool2(POOL_FLAG_NON_PAGED, 16, TAG)",
            "ExAllocatePool2(\n    POOL_FLAG_NON_PAGED,\n    16,\n    TAG,\n)",
        ):
            with self.subTest(text=text):
                self.assertEqual(find_pool_flag_violations(text), [])

    def test_source_has_no_executable_allocations_or_legacy_pool_apis(self):
        src_root = ROOT / "kernel-wddm" / "src"
        self.assertTrue(src_root.is_dir(), src_root)
        hits: list[str] = []
        for path in sorted(src_root.rglob("*.rs")):
            text = path.read_text(encoding="utf-8", errors="replace")
            for lineno, token in find_pool_flag_violations(text):
                hits.append(f"{path.relative_to(ROOT)}:{lineno}: {token}")
        self.assertEqual(
            hits,
            [],
            "forbidden executable-allocation/legacy pool token(s) under "
            "kernel-wddm/src: " + "; ".join(hits),
        )

    def test_parse_pe64_exposes_section_and_load_config_fields(self):
        data = bytearray(0x800)
        data[0:2] = b"MZ"
        pe_off = 0x80
        struct.pack_into("<I", data, 0x3C, pe_off)
        data[pe_off : pe_off + 4] = b"PE\x00\x00"
        struct.pack_into("<HHIIIHH", data, pe_off + 4, IMAGE_FILE_MACHINE_AMD64, 1, 0, 0, 0, 0xF0, 0)
        opt_off = pe_off + 24
        struct.pack_into("<H", data, opt_off, PE32_PLUS_MAGIC)
        struct.pack_into("<I", data, opt_off + 16, 0x1000)
        struct.pack_into("<Q", data, opt_off + 24, 0x140000000)
        struct.pack_into("<II", data, opt_off + 32, 0x1000, 0x200)
        struct.pack_into("<HH", data, opt_off + 68, IMAGE_SUBSYSTEM_NATIVE, 0)
        struct.pack_into("<I", data, opt_off + 108, 16)
        # Load-config data directory entry (index 10) -> rva 0x1000, size 0x94.
        struct.pack_into("<II", data, opt_off + 112 + 8 * 10, 0x1000, 0x94)
        sec_off = opt_off + 0xF0
        struct.pack_into(
            "<8sIIIIIIHHI",
            data,
            sec_off,
            b".text\x00\x00\x00",
            0x400,
            0x1000,
            0x400,
            0x200,
            0,
            0,
            0,
            0,
            RX,
        )
        # IMAGE_LOAD_CONFIG_DIRECTORY64 at file offset 0x200 (rva 0x1000).
        lc_off = 0x200
        struct.pack_into("<I", data, lc_off, 0x94)
        struct.pack_into("<Q", data, lc_off + 0x80, 0x1400)  # GuardCFFunctionTable
        struct.pack_into("<Q", data, lc_off + 0x88, 4)  # GuardCFFunctionCount
        struct.pack_into("<I", data, lc_off + 0x90, 0x500)  # GuardFlags
        with tempfile.TemporaryDirectory() as td:
            pe_path = Path(td) / "synthetic.sys"
            pe_path.write_bytes(data)
            img = parse_pe64(pe_path)
        self.assertEqual(img.section_alignment, 0x1000)
        self.assertEqual(img.file_alignment, 0x200)
        self.assertEqual(len(img.sections), 1)
        self.assertEqual(img.sections[0].name, ".text")
        self.assertEqual(img.sections[0].characteristics, RX)
        self.assertEqual(img.load_config_rva, 0x1000)
        self.assertEqual(img.load_config_size, 0x94)
        self.assertEqual(img.load_config_guard_flags, 0x500)
        self.assertTrue(img.load_config_cfg_table_present)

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

    def test_guard_cf_reported_and_half_marked_rejected(self):
        report = audit_pe_image(make_clean_image(), CLEAN_DISASM)
        self.assertFalse(report["guard_cf"])
        guarded_chars = (
            DLL_CHAR_DYNAMIC_BASE
            | DLL_CHAR_HIGH_ENTROPY_VA
            | DLL_CHAR_NX_COMPAT
            | DLL_CHAR_FORCE_INTEGRITY
            | DLL_CHAR_GUARD_CF
        )
        guarded = make_clean_image(dll_characteristics=guarded_chars)
        report_guarded = audit_pe_image(guarded, CLEAN_DISASM)
        self.assertTrue(report_guarded["guard_cf"])
        # Half-marked CFG (bit without load-config table) is rejected (R4).
        self.assertFalse(report_guarded["passed"], report_guarded["errors"])
        self.assertTrue(
            any("half-marked" in e or "CFG table" in e for e in report_guarded["errors"]),
            report_guarded["errors"],
        )
        fully = make_clean_image(
            dll_characteristics=guarded_chars,
            load_config_guard_flags=0x500,
            load_config_cfg_table_present=True,
        )
        report_full = audit_pe_image(fully, CLEAN_DISASM)
        self.assertTrue(report_full["passed"], report_full["errors"])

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
