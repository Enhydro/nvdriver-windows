#!/usr/bin/env python3
"""PE32+ user-mode driver (UMD) `.dll` hygiene gate.

Reuses ``tools/_pe64_reader.py`` for the PE32+ header/import parse and
adds JSON text mode:

- PE32+ magic ``0x20B``, AMD64 machine ``0x8664``, and
  ``IMAGE_FILE_DLL`` (``0x2000``) set in COFF ``Characteristics``
  (parsed locally — `_pe64_reader` does not expose that field).
- ``DllCharacteristics`` includes ``DYNAMIC_BASE`` (``0x0040``),
  ``HIGH_ENTROPY_VA`` (``0x0020``), and ``NX_COMPAT`` (``0x0100``).
- Export Directory contains ``OpenAdapter10_2`` (parsed locally —
  `_pe64_reader` does not expose exports).
- Import Directory has zero proprietary NVIDIA binary imports,
  case-insensitive: ``nvwgf2umx.dll``, ``nvwgf2um.dll``,
  ``nvoglv64.dll``, ``nvldumdx.dll``, ``nvlddmkm.sys``,
  ``nvcuda.dll``, ``nvcuda64.dll``.
- `no_dynamic_vcruntime`: no dynamic MSVC CRT imports matching
  ``vcruntime*.dll`` / ``msvcp*.dll`` (case-insensitive) — a UMD
  linked that way fails with STATUS_DLL_NOT_FOUND on clean Windows
  installs without a VC++ runtime; build with ``+crt-static``.

Usage:
    python3 tools/check_umd_module.py <path/to/driver.dll> [--json]

Exit 0 on pass, 1 on hygiene failure, 2 on missing/unparseable file.
Standard library only.
"""

from __future__ import annotations

import argparse
import json
import re
import struct
import sys
from pathlib import Path
from typing import Dict, List, Optional, Tuple

# Allow running as `python3 tools/check_umd_module.py ...` from anywhere:
# the sibling reader lives next to this file.
sys.path.insert(0, str(Path(__file__).resolve().parent))

from _pe64_reader import (  # noqa: E402
    DLL_CHAR_DYNAMIC_BASE,
    DLL_CHAR_HIGH_ENTROPY_VA,
    DLL_CHAR_NX_COMPAT,
    IMAGE_FILE_MACHINE_AMD64,
    PE32_PLUS_MAGIC,
    Pe64Image,
    PeSection,
    parse_pe64,
)

IMAGE_FILE_DLL = 0x2000
REQUIRED_DLL_CHARACTERISTICS = {
    "DYNAMIC_BASE": DLL_CHAR_DYNAMIC_BASE,
    "HIGH_ENTROPY_VA": DLL_CHAR_HIGH_ENTROPY_VA,
    "NX_COMPAT": DLL_CHAR_NX_COMPAT,
}
REQUIRED_EXPORT = "OpenAdapter10_2"
DYNAMIC_CRT_RE = re.compile(r"^(?:vcruntime|msvcp)[^.]*\.dll$", re.IGNORECASE)
FORBIDDEN_IMPORT_DLLS = {
    "nvwgf2umx.dll",
    "nvwgf2um.dll",
    "nvoglv64.dll",
    "nvldumdx.dll",
    "nvlddmkm.sys",
    "nvcuda.dll",
    "nvcuda64.dll",
}


def read_coff_characteristics(data: bytes) -> int:
    """COFF header Characteristics field (PE signature + 4-byte sig + 18)."""
    pe_off = struct.unpack_from("<I", data, 0x3C)[0]
    return struct.unpack_from("<H", data, pe_off + 4 + 18)[0]


def _rva_to_offset(rva: int, sections: List[PeSection]) -> Optional[int]:
    for sec in sections:
        span = max(sec.virtual_size, sec.raw_size)
        if sec.virtual_address <= rva < sec.virtual_address + span:
            return sec.raw_offset + (rva - sec.virtual_address)
    return None


def _read_cstr(data: bytes, offset: int) -> str:
    end = data.find(b"\x00", offset)
    if end == -1:
        end = len(data)
    return data[offset:end].decode("ascii", errors="replace")


def parse_export_names(data: bytes, img: Pe64Image) -> List[str]:
    """Exported function names from DataDirectory[0] (IMAGE_EXPORT_DIRECTORY)."""
    pe_off = struct.unpack_from("<I", data, 0x3C)[0]
    opt_off = pe_off + 24
    num_rva_and_sizes = struct.unpack_from("<I", data, opt_off + 108)[0]
    if num_rva_and_sizes < 1:
        return []
    export_rva, _export_size = struct.unpack_from("<II", data, opt_off + 112)
    if export_rva == 0:
        return []
    dir_off = _rva_to_offset(export_rva, img.sections)
    if dir_off is None or dir_off + 40 > len(data):
        raise ValueError("export directory RVA does not resolve into the image")
    (_chars, _stamp, _major, _minor, _name_rva, _base,
     _num_functions, num_names, _addr_functions, addr_names,
     _addr_ordinals) = struct.unpack_from("<IIHHIIIIIII", data, dir_off)
    names_off = _rva_to_offset(addr_names, img.sections)
    if names_off is None:
        raise ValueError("export name table RVA does not resolve into the image")
    names: List[str] = []
    for idx in range(num_names):
        entry_off = names_off + idx * 4
        if entry_off + 4 > len(data):
            raise ValueError("truncated export name table")
        name_rva = struct.unpack_from("<I", data, entry_off)[0]
        name_off = _rva_to_offset(name_rva, img.sections)
        if name_off is None:
            raise ValueError("export name RVA does not resolve into the image")
        names.append(_read_cstr(data, name_off))
    return names


def audit_umd_image(
    img: Pe64Image, characteristics: int, exports: List[str]
) -> Dict[str, object]:
    """Hygiene report for an already-parsed PE image."""
    errors: List[str] = []

    if img.magic != PE32_PLUS_MAGIC:
        errors.append(f"expected PE32+ magic 0x20b, got 0x{img.magic:x}")
    if img.machine != IMAGE_FILE_MACHINE_AMD64:
        errors.append(f"expected AMD64 machine 0x8664, got 0x{img.machine:x}")
    if (characteristics & IMAGE_FILE_DLL) == 0:
        errors.append(
            f"IMAGE_FILE_DLL (0x2000) not set in Characteristics "
            f"(got 0x{characteristics:04x})"
        )

    missing_flags = [
        name
        for name, bit in REQUIRED_DLL_CHARACTERISTICS.items()
        if (img.dll_characteristics & bit) == 0
    ]
    for name in missing_flags:
        errors.append(f"missing required DllCharacteristics flag: {name}")

    export_ok = REQUIRED_EXPORT in exports
    if not export_ok:
        errors.append(f"missing required export: {REQUIRED_EXPORT}")

    forbidden = sorted(
        {name for name in img.imports if name.lower() in FORBIDDEN_IMPORT_DLLS}
    )
    if forbidden:
        errors.append(
            f"forbidden proprietary NVIDIA import DLL(s): {', '.join(forbidden)}"
        )

    dynamic_crt = sorted(
        {name for name in img.imports if DYNAMIC_CRT_RE.match(name)}
    )
    if dynamic_crt:
        errors.append(
            "dynamic MSVC CRT import(s) (link with -C target-feature=+crt-static): "
            + ", ".join(dynamic_crt)
        )

    return {
        "path": str(img.path),
        "passed": len(errors) == 0,
        "errors": errors,
        "machine": f"0x{img.machine:04x}",
        "magic": f"0x{img.magic:x}",
        "characteristics": f"0x{characteristics:04x}",
        "is_dll": bool(characteristics & IMAGE_FILE_DLL),
        "dll_characteristics": f"0x{img.dll_characteristics:04x}",
        "missing_dll_characteristics": missing_flags,
        "exports": exports,
        "has_required_export": export_ok,
        "import_dlls": {k: len(v) for k, v in img.imports.items()},
        "forbidden_imports": forbidden,
        "no_dynamic_vcruntime": not dynamic_crt,
        "dynamic_crt_imports": dynamic_crt,
    }


def audit_umd_file(path) -> Dict[str, object]:
    """Full gate for a DLL file path; unparseable inputs fail cleanly."""
    dll_path = Path(path)
    try:
        img = parse_pe64(dll_path)
    except (OSError, ValueError, struct.error) as exc:
        return {
            "path": str(dll_path),
            "passed": False,
            "errors": [f"unparseable PE file: {exc}"],
            "exports": [],
            "has_required_export": False,
            "forbidden_imports": [],
            "no_dynamic_vcruntime": False,
            "dynamic_crt_imports": [],
            "import_dlls": {},
            "missing_dll_characteristics": [],
        }
    try:
        data = dll_path.read_bytes()
        characteristics = read_coff_characteristics(data)
        exports = parse_export_names(data, img)
    except (OSError, ValueError, struct.error) as exc:
        report = audit_umd_image(img, 0, [])
        report["passed"] = False
        report["errors"] = [f"unparseable PE directories: {exc}"]
        return report
    return audit_umd_image(img, characteristics, exports)


def _print_text_report(report: Dict[str, object]) -> None:
    status = "PASS" if report["passed"] else "FAIL"
    print(f"[{status}] {report['path']}")
    for key in ("machine", "magic", "characteristics", "dll_characteristics"):
        if key in report:
            print(f"  {key}: {report[key]}")
    print(f"  exports: {report.get('exports', [])}")
    print(f"  imports: {sorted(report.get('import_dlls', {}))}")
    for error in report["errors"]:
        print(f"  - {error}")


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="PE32+ UMD DLL hygiene gate (exports, hardening, imports)."
    )
    parser.add_argument("dll", help="path to the UMD .dll to audit")
    parser.add_argument("--json", action="store_true", help="print JSON report")
    args = parser.parse_args(argv)

    dll_path = Path(args.dll)
    if not dll_path.is_file():
        report: Dict[str, object] = {
            "path": str(dll_path),
            "passed": False,
            "errors": [f"file not found: {dll_path}"],
            "exports": [],
            "has_required_export": False,
            "forbidden_imports": [],
            "no_dynamic_vcruntime": False,
            "dynamic_crt_imports": [],
            "import_dlls": {},
            "missing_dll_characteristics": [],
        }
        if args.json:
            print(json.dumps(report, indent=2))
        else:
            _print_text_report(report)
        return 2

    report = audit_umd_file(dll_path)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        _print_text_report(report)
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
