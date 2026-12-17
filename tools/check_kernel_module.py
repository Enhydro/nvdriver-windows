#!/usr/bin/env python3
"""Windows PE32+ kernel-mode driver (`.sys`) ABI and hygiene gate.

Mirrors `nvdriver/tools/check_kernel_module.py` for Windows WDDM `.sys` images:
- PE32+ AMD64, IMAGE_SUBSYSTEM_NATIVE (1), non-zero DriverEntry RVA
- Kernel hardening: DYNAMIC_BASE, HIGH_ENTROPY_VA, NX_COMPAT, FORCE_INTEGRITY
- Strict kernel-only PE imports (refuses user-mode / CRT DLLs)
- HVCI section rules (docs/HVCI_VBS_COMPAT_SPEC.md §5 R1/R2):
  no writable+executable section; page-aligned `SectionAlignment` and
  `0x1000`-multiple section virtual addresses
- HVCI import-function denylist for legacy non-NX pool / mapping DDIs (§5 R3)
- CFG/CET reporting (§5 R4; CFG half-marked image rejected, CET never gated)
- HVCI legacy contiguous/MmMapIoSpace denials (Microsoft Learn Code
  Analysis C30029/C30030; only `MmAllocateContiguousNodeMemory` and
  `MmMapIoSpaceEx` are reviewed NX exceptions)
- Disassembly audit (`llvm-objdump`):
  - Zero unintended SIMD / x87 instructions in kernel code
  - Per-function stack frame allocations <= 1,024 bytes
  - Zero `__chkstk` calls
"""

from __future__ import annotations

import json
import re
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Dict, List, Tuple

from _pe64_reader import (
    DLL_CHAR_DYNAMIC_BASE,
    DLL_CHAR_FORCE_INTEGRITY,
    DLL_CHAR_GUARD_CF,
    DLL_CHAR_HIGH_ENTROPY_VA,
    DLL_CHAR_NX_COMPAT,
    IMAGE_FILE_MACHINE_AMD64,
    IMAGE_SCN_MEM_EXECUTE,
    IMAGE_SCN_MEM_WRITE,
    IMAGE_SUBSYSTEM_NATIVE,
    Pe64Image,
    parse_pe64,
)

MAX_STACK_BYTES = 1024

ALLOWED_KERNEL_DLLS = {
    "ntoskrnl.exe",
    "hal.dll",
    "dxgkrnl.sys",
    "netio.sys",
    "ksecdd.sys",
    "wdmsec.sys",
    "fltmgr.sys",
    "cng.sys",
}

# HVCI-impacted legacy pool / section / mapping DDIs the driver must not import
# (Microsoft Learn "Implement Memory Integrity Compatible Code", summarised in
# docs/HVCI_VBS_COMPAT_SPEC.md §1.1 and §5 R3). `ExAllocatePoolWithQuota*` is
# matched by prefix; `ExAllocatePool2`/`ExAllocatePool3` are NX-flagged modern
# APIs and are not denied here.
FORBIDDEN_IMPORT_FUNCTIONS = frozenset(
    {
        "ExAllocatePool",
        "ExAllocatePoolWithTag",
        "ExInitializeNPagedLookasideList",
        "ExInitializeLookasideListEx",
        "MmMapLockedPages",
        "MmMapLockedPagesSpecifyCache",
        "MmAllocateContiguousMemory",
        "MmAllocateContiguousMemorySpecifyCache",
        "MmAllocateContiguousMemorySpecifyCacheNode",
        "MmMapIoSpace",
        "MmProtectMdlSystemAddress",
        "ZwAllocateVirtualMemory",
        "ZwCreateSection",
        "ZwMapViewOfSection",
        "NtCreateSection",
        "NtMapViewOfSection",
    }
)
FORBIDDEN_IMPORT_FUNCTION_PREFIXES = ("ExAllocatePoolWithQuota",)

# CET shadow-stack link mark (`/CETCOMPAT`) is not gated: the PE encoding is
# still an OPEN question (docs/HVCI_VBS_COMPAT_SPEC.md §6 Q2). Report the
# current unmarked state honestly; claiming stack-protection coverage requires
# the mark plus a no-violation code audit.
CET_COMPAT_UNMARKED = "not-marked"


# Microsoft Learn *Implement memory integrity compatible code* (§ driver contract),
# *MmAllocateContiguousNodeMemory function (wdm.h)*, and Code Analysis C30029/C30030:
# HVCI-impacted legacy pool, mapping, and section APIs this driver must not import.
# `MmMapIoSpace` is the C30029-banned spelling (use `MmMapIoSpaceEx`); all three
# legacy HVCI-impacted contiguous variants (MmAllocateContiguousMemory,
# MmAllocateContiguousMemorySpecifyCache, MmAllocateContiguousMemorySpecifyCacheNode)
# are always executable per the NodeMemory page and C30030, so only
# `MmAllocateContiguousNodeMemory` is an allowed replacement (with explicit
# non-executable Protect at pinned source call sites).
FORBIDDEN_HVCI_IMPORTS = {
    "exallocatepool",
    "exallocatepoolwithtag",
    "exallocatepoolwithquota",
    "exallocatepoolwithquotatag",
    "exallocatepoolwithtagpriority",
    "exinitializenpagedlookasidelist",
    "exinitializelookasidelistex",
    "mmallocatecontiguousmemory",
    "mmallocatecontiguousmemoryspecifycache",
    "mmallocatecontiguousmemoryspecifycachenode",
    "mmmaplockedpages",
    "mmmaplockedpagesspecifycache",
    "mmprotectmdlsystemaddress",
    "mmmapiospace",
    "zwallocatevirtualmemory",
    "zwcreatesection",
    "zwmapviewofsection",
    "ntcreatesection",
    "ntmapviewofsection",
}
FORBIDDEN_HVCI_IMPORT_PREFIXES = (
    "exallocatepoolwithquota",
    "mmmaplockedpages",
)
# Reviewed NX-correct exceptions justified by Learn pages:
# - MmMapIoSpaceEx: C30029's prescribed replacement for MmMapIoSpace; every
#   kernel-wddm call site passes non-executable PAGE_READWRITE (+PAGE_NOCACHE).
# - MmAllocateContiguousNodeMemory: C30030/MmAllocateContiguousNodeMemory's
#   prescribed NX replacement (explicit Protect argument; kernel-wddm passes only
#   PAGE_READWRITE / |PAGE_NOCACHE / |PAGE_WRITECOMBINE, pinned by source tests).
REVIEWED_HVCI_IMPORT_EXCEPTIONS = {
    "mmmapiospaceex",
    "mmallocatecontiguousnodememory",
}

# Windows x64 kernel mode saves baseline XMM integer state across traps,
# but forbids extended AVX/AVX-512 (ymm/zmm), x87/MMX, and floating-point arithmetic
# without KeSaveExtendedProcessorState.



# Windows x64 kernel mode saves baseline XMM integer state across traps,
# but forbids extended AVX/AVX-512 (ymm/zmm), x87/MMX, and floating-point arithmetic
# without KeSaveExtendedProcessorState.
FORBIDDEN_FP_EXT_RE = re.compile(
    r"\b(?:ymm\d+|zmm\d+|mm[0-7]|st\(\d+\)|fld|fstp?|fadd|fsub|fmul|fdiv|fxsave|fxrstor|xsave|xrstor|vmov\w+|vpxor\w*|vxor\w+|addss|addsd|subss|subsd|mulss|mulsd|divss|divsd|cvtsi2ss|cvtsi2sd|_fltused)\b",
    re.IGNORECASE,
)

STACK_SUB_RE = re.compile(
    r"\bsubq?\s+(?:\$(0x[0-9a-fA-F]+|\d+),\s*%rsp|rsp,\s*(0x[0-9a-fA-F]+|\d+))\b"
)

CHKSTK_RE = re.compile(r"\b__chkstk\b", re.IGNORECASE)


def audit_disassembly(disasm: str) -> Tuple[List[str], int, List[str]]:
    errors: List[str] = []
    simd_hits: List[str] = []
    largest_stack = 0
    current_fn = "<entry>"

    for raw_line in disasm.splitlines():
        line = raw_line.strip()
        if not line:
            continue
        if line.endswith(":") and "<" in line and ">" in line:
            current_fn = line
            continue

        if CHKSTK_RE.search(line):
            errors.append(f"forbidden __chkstk reference in {current_fn}: {line}")

        if FORBIDDEN_FP_EXT_RE.search(line):
            simd_hits.append(f"{current_fn}: {line}")

        m = STACK_SUB_RE.search(line)
        if m:
            val_str = m.group(1) or m.group(2)
            frame = int(val_str, 0)
            if frame > largest_stack:
                largest_stack = frame
            if frame > MAX_STACK_BYTES:
                errors.append(
                    f"stack frame {frame} bytes exceeds {MAX_STACK_BYTES}-byte limit in {current_fn}: {line}"
                )

    if simd_hits:
        errors.append(
            f"found {len(simd_hits)} unintended SIMD/x87 instruction(s); first: {simd_hits[0]}"
        )

    return errors, largest_stack, simd_hits


def _audit_headers(img: Pe64Image) -> List[str]:
    """Machine, subsystem, entry RVA and required DllCharacteristics."""
    errors: List[str] = []
    if img.machine != IMAGE_FILE_MACHINE_AMD64:
        errors.append(f"expected AMD64 machine 0x8664, got 0x{img.machine:x}")
    if img.subsystem != IMAGE_SUBSYSTEM_NATIVE:
        errors.append(f"expected IMAGE_SUBSYSTEM_NATIVE (1), got {img.subsystem}")
    if img.entry_rva == 0:
        errors.append("entry point RVA is 0")

    required_flags = [
        ("DYNAMIC_BASE", DLL_CHAR_DYNAMIC_BASE),
        ("HIGH_ENTROPY_VA", DLL_CHAR_HIGH_ENTROPY_VA),
        ("NX_COMPAT", DLL_CHAR_NX_COMPAT),
        ("FORCE_INTEGRITY", DLL_CHAR_FORCE_INTEGRITY),
    ]
    for name, bit in required_flags:
        if (img.dll_characteristics & bit) == 0:
            errors.append(f"missing required kernel DllCharacteristics flag: {name}")
    return errors


def _audit_sections(img: Pe64Image) -> List[str]:
    """HVCI section rules: no RWX section, page-multiple alignment."""
    errors: List[str] = []
    rwx_mask = IMAGE_SCN_MEM_EXECUTE | IMAGE_SCN_MEM_WRITE
    for sec in img.sections:
        if (sec.characteristics & rwx_mask) == rwx_mask:
            errors.append(
                f"writable+executable (RWX) section '{sec.name}' is both writable and executable "
                f"(MEM_WRITE|MEM_EXECUTE, characteristics=0x{sec.characteristics:08x})"
            )

    section_alignment = img.section_alignment
    if section_alignment < 0x1000:
        errors.append(
            f"section alignment 0x{section_alignment:x} is below PAGE_SIZE (0x1000)"
        )
    elif section_alignment & (section_alignment - 1):
        errors.append(
            f"section alignment 0x{section_alignment:x} is not a power of two"
        )
    for sec in img.sections:
        if sec.virtual_size > 0 and sec.virtual_address % 0x1000 != 0:
            errors.append(
                f"section '{sec.name}' virtual address 0x{sec.virtual_address:x} "
                "is not 0x1000-aligned"
            )
        if (
            section_alignment > 0
            and sec.virtual_size > 0
            and sec.virtual_address % section_alignment != 0
        ):
            errors.append(
                f"section '{sec.name}' virtual address 0x{sec.virtual_address:x} "
                f"is not SectionAlignment-aligned (0x{section_alignment:x})"
            )
    return errors


def _audit_imports(img: Pe64Image) -> List[str]:
    """Kernel-only import DLLs plus HVCI-impacted function denylist."""
    errors: List[str] = []
    forbidden_dlls: List[str] = []
    for dll_name in img.imports:
        if dll_name.lower() not in ALLOWED_KERNEL_DLLS:
            forbidden_dlls.append(dll_name)
    if forbidden_dlls:
        errors.append(f"forbidden non-kernel PE import DLL(s): {', '.join(sorted(forbidden_dlls))}")

    forbidden_functions: List[str] = []
    for dll_name, funcs in img.imports.items():
        for func_name in funcs:
            lname = func_name.lower()
            if (
                func_name in FORBIDDEN_IMPORT_FUNCTIONS
                or func_name.startswith(FORBIDDEN_IMPORT_FUNCTION_PREFIXES)
                or lname in FORBIDDEN_HVCI_IMPORTS
                or lname.startswith(FORBIDDEN_HVCI_IMPORT_PREFIXES)
            ):
                forbidden_functions.append(f"{dll_name}!{func_name}")
    if forbidden_functions:
        errors.append(
            "forbidden HVCI-incompatible (HVCI-impacted) PE import function(s): "
            + ", ".join(sorted(set(forbidden_functions)))
        )
    return errors


def _audit_load_config(img: Pe64Image) -> List[str]:
    """Reject a half-marked CFG image (GUARD_CF without a CFG table)."""
    if (img.dll_characteristics & DLL_CHAR_GUARD_CF) and not img.load_config_cfg_table_present:
        return [
            "GUARD_CF DllCharacteristics bit set without a load-config CFG "
            "table (half-marked image: CFG link flag without instrumentation)"
        ]
    return []


def reviewed_hvci_exceptions_used(img: Pe64Image) -> List[str]:
    """Imported functions admitted under REVIEWED_HVCI_IMPORT_EXCEPTIONS."""
    used: List[str] = []
    for dll_name, functions in img.imports.items():
        for func in functions:
            if func.lower() in REVIEWED_HVCI_IMPORT_EXCEPTIONS:
                used.append(f"{dll_name}!{func}")
    return sorted(used)


def audit_pe_image(img: Pe64Image, disasm: str | None = None) -> Dict[str, object]:
    errors: List[str] = []
    errors.extend(_audit_headers(img))
    errors.extend(_audit_sections(img))
    errors.extend(_audit_imports(img))
    errors.extend(_audit_load_config(img))

    largest_stack = 0
    simd_count = 0
    if disasm is not None:
        dis_errors, largest_stack, simd_hits = audit_disassembly(disasm)
        errors.extend(dis_errors)
        simd_count = len(simd_hits)

    return {
        "path": str(img.path),
        "bytes": img.size,
        "machine": f"0x{img.machine:04x}",
        "subsystem": img.subsystem,
        "entry_rva": f"0x{img.entry_rva:x}",
        "section_alignment": f"0x{img.section_alignment:x}",
        "file_alignment": f"0x{img.file_alignment:x}",
        "dll_characteristics": f"0x{img.dll_characteristics:04x}",
        "guard_cf": bool(img.dll_characteristics & DLL_CHAR_GUARD_CF),
        "load_config_cfg_table_present": img.load_config_cfg_table_present,
        "cet_compat": CET_COMPAT_UNMARKED,
        "reviewed_hvci_import_exceptions": reviewed_hvci_exceptions_used(img),
        "import_dlls": {k: len(v) for k, v in img.imports.items()},
        "largest_stack": largest_stack,
        "simd_instructions": simd_count,
        "passed": len(errors) == 0,
        "errors": errors,
    }


def run_llvm_objdump(pe_path: Path) -> str:
    objdump = shutil.which("llvm-objdump")
    if not objdump:
        raise RuntimeError("llvm-objdump not found in PATH")
    proc = subprocess.run(
        [objdump, "-d", "--no-show-raw-insn", str(pe_path)],
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        raise RuntimeError(f"llvm-objdump failed ({proc.returncode}): {proc.stderr.strip()}")
    return proc.stdout


def main(argv: List[str]) -> int:
    if len(argv) != 2:
        print(f"usage: {argv[0]} <path/to/driver.sys>", file=sys.stderr)
        return 2
    pe_path = Path(argv[1])
    img = parse_pe64(pe_path)
    disasm = run_llvm_objdump(pe_path)
    report = audit_pe_image(img, disasm)
    print(json.dumps(report, indent=2))
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
