"""Clean-room PE32+ binary reader for nvdriver-windows kernel hygiene checks.

Mirrors `nvdriver/tools/_elf64_reader.py` for Windows PE32+ `.sys` modules.
"""

from __future__ import annotations

import struct
from dataclasses import dataclass
from pathlib import Path
from typing import Dict, List, Optional


IMAGE_FILE_MACHINE_AMD64 = 0x8664
PE32_PLUS_MAGIC = 0x20B
IMAGE_SUBSYSTEM_NATIVE = 1

DLL_CHAR_HIGH_ENTROPY_VA = 0x0020
DLL_CHAR_DYNAMIC_BASE = 0x0040
DLL_CHAR_FORCE_INTEGRITY = 0x0080
DLL_CHAR_NX_COMPAT = 0x0100
DLL_CHAR_GUARD_CF = 0x4000

# Section characteristics (Microsoft PE/COFF format).
IMAGE_SCN_CNT_CODE = 0x00000020
IMAGE_SCN_MEM_EXECUTE = 0x20000000
IMAGE_SCN_MEM_READ = 0x40000000
IMAGE_SCN_MEM_WRITE = 0x80000000
PE_PAGE_SIZE = 0x1000

# Optional-header data directory index for IMAGE_LOAD_CONFIG_DIRECTORY64
# and the GuardFlags bits describing a CFG-instrumented image with a
# function table (Microsoft PE/COFF format; docs/HVCI_VBS_COMPAT_SPEC.md §5 R4).
IMAGE_DIRECTORY_ENTRY_LOAD_CONFIG = 10
IMAGE_GUARD_CF_INSTRUMENTED = 0x00000100
IMAGE_GUARD_CF_FUNCTION_TABLE_PRESENT = 0x00000400


@dataclass(frozen=True)
class PeSection:
    name: str
    virtual_size: int
    virtual_address: int
    raw_size: int
    raw_offset: int
    characteristics: int


@dataclass(frozen=True)
class Pe64Image:
    path: Path
    size: int
    machine: int
    magic: int
    subsystem: int
    dll_characteristics: int
    entry_rva: int
    image_base: int
    sections: List[PeSection]
    imports: Dict[str, List[str]]
    section_alignment: int = 0
    file_alignment: int = 0
    load_config_rva: int = 0
    load_config_size: int = 0
    load_config_guard_flags: int = 0
    load_config_cfg_table_present: bool = False


def _parse_load_config_flags(
    data: bytes, sections: List[PeSection], rva: int, size: int
) -> tuple[int, bool]:
    """Return (GuardFlags, cfg_table_present) from the load-config directory.

    IMAGE_LOAD_CONFIG_DIRECTORY64 carries GuardFlags at offset 0x90 and the
    GuardCFFunctionTable/Count pair at offsets 0x80/0x88. A table is only
    considered present when the declared load-config size covers GuardFlags
    and the CFG-instrumented + function-table-present bits are both set.
    """
    if rva == 0 or size == 0:
        return 0, False
    off = _rva_to_offset(rva, sections)
    if off is None or off + 4 > len(data):
        return 0, False
    declared_size = struct.unpack_from("<I", data, off)[0]
    covered = min(size, declared_size) if declared_size else size
    if covered < 0x94 or off + 0x94 > len(data):
        return 0, False
    guard_flags = struct.unpack_from("<I", data, off + 0x90)[0]
    table_rva = struct.unpack_from("<Q", data, off + 0x80)[0]
    table_count = struct.unpack_from("<Q", data, off + 0x88)[0]
    required = IMAGE_GUARD_CF_INSTRUMENTED | IMAGE_GUARD_CF_FUNCTION_TABLE_PRESENT
    present = (
        (guard_flags & required) == required
        and table_rva != 0
        and table_count != 0
    )
    return guard_flags, present


def _rva_to_offset(rva: int, sections: List[PeSection]) -> Optional[int]:
    for sec in sections:
        span = max(sec.virtual_size, sec.raw_size)
        if sec.virtual_address <= rva < sec.virtual_address + span:
            off = sec.raw_offset + (rva - sec.virtual_address)
            return off
    return None


def _read_cstr(data: bytes, offset: int) -> str:
    end = data.find(b"\x00", offset)
    if end == -1:
        end = len(data)
    return data[offset:end].decode("ascii", errors="replace")


def parse_pe64(path: Path) -> Pe64Image:
    data = path.read_bytes()
    if len(data) < 0x100 or data[:2] != b"MZ":
        raise ValueError(f"{path}: missing MZ header")

    pe_off = struct.unpack_from("<I", data, 0x3C)[0]
    if pe_off + 24 > len(data) or data[pe_off : pe_off + 4] != b"PE\x00\x00":
        raise ValueError(f"{path}: missing PE signature")

    machine, num_sections, _, _, _, opt_hdr_size, _ = struct.unpack_from(
        "<HHIIIHH", data, pe_off + 4
    )
    opt_off = pe_off + 24
    if opt_off + opt_hdr_size > len(data) or opt_hdr_size < 112:
        raise ValueError(f"{path}: truncated optional header")

    magic = struct.unpack_from("<H", data, opt_off)[0]
    if magic != PE32_PLUS_MAGIC:
        raise ValueError(f"{path}: expected PE32+ magic 0x20b, got 0x{magic:x}")

    entry_rva = struct.unpack_from("<I", data, opt_off + 16)[0]
    image_base = struct.unpack_from("<Q", data, opt_off + 24)[0]
    section_alignment, file_alignment = struct.unpack_from("<II", data, opt_off + 32)
    subsystem, dll_characteristics = struct.unpack_from("<HH", data, opt_off + 68)
    num_rva_and_sizes = struct.unpack_from("<I", data, opt_off + 108)[0]

    sec_off = opt_off + opt_hdr_size
    sections: List[PeSection] = []
    for i in range(num_sections):
        off = sec_off + i * 40
        raw_name, vsize, vaddr, rsize, roff, _, _, _, _, chars = struct.unpack_from(
            "<8sIIIIIIHHI", data, off
        )
        name = raw_name.split(b"\x00", 1)[0].decode("ascii", errors="replace")
        sections.append(PeSection(name, vsize, vaddr, rsize, roff, chars))

    imports: Dict[str, List[str]] = {}
    if num_rva_and_sizes > 1:
        imp_rva, imp_size = struct.unpack_from("<II", data, opt_off + 112 + 8)
        if imp_rva != 0 and imp_size != 0:
            imp_off = _rva_to_offset(imp_rva, sections)
            if imp_off is not None:
                cur = imp_off
                while cur + 20 <= len(data):
                    ilt_rva, _, _, name_rva, iat_rva = struct.unpack_from("<IIIII", data, cur)
                    if ilt_rva == 0 and name_rva == 0 and iat_rva == 0:
                        break
                    dll_name_off = _rva_to_offset(name_rva, sections)
                    dll_name = _read_cstr(data, dll_name_off) if dll_name_off is not None else "<unknown>"
                    funcs: List[str] = []
                    thunk_rva = ilt_rva if ilt_rva != 0 else iat_rva
                    thunk_off = _rva_to_offset(thunk_rva, sections)
                    if thunk_off is not None:
                        t = thunk_off
                        while t + 8 <= len(data):
                            entry = struct.unpack_from("<Q", data, t)[0]
                            if entry == 0:
                                break
                            if (entry & (1 << 63)) != 0:
                                funcs.append(f"ordinal#{entry & 0xFFFF}")
                            else:
                                hint_off = _rva_to_offset(entry & 0xFFFFFFFF, sections)
                                if hint_off is not None and hint_off + 2 < len(data):
                                    funcs.append(_read_cstr(data, hint_off + 2))
                            t += 8
                    imports[dll_name] = funcs
                    cur += 20

    load_config_rva = 0
    load_config_size = 0
    if num_rva_and_sizes > IMAGE_DIRECTORY_ENTRY_LOAD_CONFIG:
        dir_off = opt_off + 112 + 8 * IMAGE_DIRECTORY_ENTRY_LOAD_CONFIG
        if dir_off + 8 <= len(data):
            load_config_rva, load_config_size = struct.unpack_from("<II", data, dir_off)
    guard_flags, cfg_table_present = _parse_load_config_flags(
        data, sections, load_config_rva, load_config_size
    )

    return Pe64Image(
        path=path,
        size=len(data),
        machine=machine,
        magic=magic,
        subsystem=subsystem,
        dll_characteristics=dll_characteristics,
        entry_rva=entry_rva,
        image_base=image_base,
        section_alignment=section_alignment,
        file_alignment=file_alignment,
        sections=sections,
        imports=imports,
        load_config_rva=load_config_rva,
        load_config_size=load_config_size,
        load_config_guard_flags=guard_flags,
        load_config_cfg_table_present=cfg_table_present,
    )
