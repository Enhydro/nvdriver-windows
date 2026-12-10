#!/usr/bin/env python3
"""PE32+ control-panel (`nvdriver-cpl.exe`) binary hygiene gate.

Reuses ``tools/_pe64_reader.py`` (`parse_pe64`) and checks:

- PE32+ magic ``0x20B`` and AMD64 machine ``0x8664``.
- NOT a DLL: ``IMAGE_FILE_DLL`` (``0x2000``) unset in COFF
  ``Characteristics`` (parsed locally — `_pe64_reader` does not
  expose that field).
- Subsystem is ``IMAGE_SUBSYSTEM_WINDOWS_GUI`` (2) or
  ``IMAGE_SUBSYSTEM_WINDOWS_CUI`` (3).
- ``DllCharacteristics`` includes ``DYNAMIC_BASE`` (``0x0040``) and
  ``NX_COMPAT`` (``0x0100``).
- `no_dynamic_vcruntime`: no imports matching
  ``vcruntime*.dll`` / ``msvcp*.dll`` (case-insensitive) — the CPL
  must link the MSVC CRT statically (`+crt-static`) so it runs on
  clean Windows installs without a VC++ runtime
  (STATUS_DLL_NOT_FOUND otherwise).
- Zero forbidden proprietary NVIDIA DLL imports (case-insensitive):
  ``nvapi64.dll``, ``nvapi.dll``, ``nvwgf2umx.dll``, ``nvwgf2um.dll``,
  ``nvd3dumx.dll``, ``nvd3dum.dll``, ``nvldumdx.dll``, ``nvldumd.dll``,
  ``nvcuda.dll``, ``nvml.dll``, ``nvcuvid.dll``, ``nvencodeapi64.dll``.

Usage:
    python3 tools/check_cpl_binary.py <path/to/nvdriver-cpl.exe> [--json]

Exit 0 on pass, 1 on gate violation, 2 on missing/unreadable file.
Standard library only.
"""

from __future__ import annotations

import argparse
import json
import re
import struct
import sys
from pathlib import Path
from typing import Dict, List, Optional

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _pe64_reader import (  # noqa: E402
    DLL_CHAR_DYNAMIC_BASE,
    DLL_CHAR_NX_COMPAT,
    IMAGE_FILE_MACHINE_AMD64,
    PE32_PLUS_MAGIC,
    Pe64Image,
    parse_pe64,
)

IMAGE_FILE_DLL = 0x2000
IMAGE_SUBSYSTEM_WINDOWS_GUI = 2
IMAGE_SUBSYSTEM_WINDOWS_CUI = 3
ALLOWED_SUBSYSTEMS = {IMAGE_SUBSYSTEM_WINDOWS_GUI, IMAGE_SUBSYSTEM_WINDOWS_CUI}
REQUIRED_DLL_CHARACTERISTICS = {
    "DYNAMIC_BASE": DLL_CHAR_DYNAMIC_BASE,
    "NX_COMPAT": DLL_CHAR_NX_COMPAT,
}
DYNAMIC_CRT_RE = re.compile(r"^(?:vcruntime|msvcp)[^.]*\.dll$", re.IGNORECASE)
FORBIDDEN_IMPORT_DLLS = {
    "nvapi64.dll",
    "nvapi.dll",
    "nvwgf2umx.dll",
    "nvwgf2um.dll",
    "nvd3dumx.dll",
    "nvd3dum.dll",
    "nvldumdx.dll",
    "nvldumd.dll",
    "nvcuda.dll",
    "nvml.dll",
    "nvcuvid.dll",
    "nvencodeapi64.dll",
}


def read_coff_characteristics(data: bytes) -> int:
    """COFF header Characteristics field (PE signature + 4-byte sig + 18)."""
    pe_off = struct.unpack_from("<I", data, 0x3C)[0]
    return struct.unpack_from("<H", data, pe_off + 4 + 18)[0]


def audit_cpl_image(img: Pe64Image, characteristics: int) -> Dict[str, object]:
    """Hygiene report for an already-parsed PE image."""
    errors: List[str] = []

    if img.magic != PE32_PLUS_MAGIC:
        errors.append(f"expected PE32+ magic 0x20b, got 0x{img.magic:x}")
    if img.machine != IMAGE_FILE_MACHINE_AMD64:
        errors.append(f"expected AMD64 machine 0x8664, got 0x{img.machine:x}")
    is_dll = bool(characteristics & IMAGE_FILE_DLL)
    if is_dll:
        errors.append(
            f"expected a non-DLL executable but IMAGE_FILE_DLL (0x2000) "
            f"is set in Characteristics (got 0x{characteristics:04x})"
        )
    if img.subsystem not in ALLOWED_SUBSYSTEMS:
        errors.append(
            f"expected subsystem WINDOWS_GUI (2) or WINDOWS_CUI (3), "
            f"got {img.subsystem}"
        )

    missing_flags = [
        name
        for name, bit in REQUIRED_DLL_CHARACTERISTICS.items()
        if (img.dll_characteristics & bit) == 0
    ]
    for name in missing_flags:
        errors.append(f"missing required DllCharacteristics flag: {name}")

    dynamic_crt = sorted(
        {name for name in img.imports if DYNAMIC_CRT_RE.match(name)}
    )
    if dynamic_crt:
        errors.append(
            "dynamic MSVC CRT import(s) (link with -C target-feature=+crt-static): "
            + ", ".join(dynamic_crt)
        )

    forbidden = sorted(
        {name for name in img.imports if name.lower() in FORBIDDEN_IMPORT_DLLS}
    )
    if forbidden:
        errors.append(
            f"forbidden proprietary NVIDIA import DLL(s): {', '.join(forbidden)}"
        )

    return {
        "path": str(img.path),
        "passed": len(errors) == 0,
        "errors": errors,
        "machine": f"0x{img.machine:04x}",
        "magic": f"0x{img.magic:x}",
        "characteristics": f"0x{characteristics:04x}",
        "is_dll": is_dll,
        "subsystem": img.subsystem,
        "dll_characteristics": f"0x{img.dll_characteristics:04x}",
        "missing_dll_characteristics": missing_flags,
        "no_dynamic_vcruntime": not dynamic_crt,
        "dynamic_crt_imports": dynamic_crt,
        "forbidden_imports": forbidden,
        "import_dlls": {k: len(v) for k, v in img.imports.items()},
    }


def _failed_report(path: Path, message: str) -> Dict[str, object]:
    return {
        "path": str(path),
        "passed": False,
        "errors": [message],
        "is_dll": False,
        "missing_dll_characteristics": [],
        "no_dynamic_vcruntime": False,
        "dynamic_crt_imports": [],
        "forbidden_imports": [],
        "import_dlls": {},
    }


def audit_cpl_file(path) -> Dict[str, object]:
    """Full gate for an exe file path; unparseable inputs fail cleanly."""
    exe_path = Path(path)
    try:
        img = parse_pe64(exe_path)
        data = exe_path.read_bytes()
        characteristics = read_coff_characteristics(data)
    except (OSError, ValueError, struct.error) as exc:
        return _failed_report(exe_path, f"unparseable PE file: {exc}")
    return audit_cpl_image(img, characteristics)


def _print_text_report(report: Dict[str, object]) -> None:
    status = "PASS" if report["passed"] else "FAIL"
    print(f"[{status}] {report['path']}")
    for key in ("machine", "magic", "characteristics", "subsystem", "dll_characteristics"):
        if key in report:
            print(f"  {key}: {report[key]}")
    print(f"  is_dll: {report.get('is_dll')}")
    print(f"  imports: {sorted(report.get('import_dlls', {}))}")
    for error in report["errors"]:
        print(f"  - {error}")


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="PE32+ nvdriver-cpl.exe hygiene gate."
    )
    parser.add_argument("exe", help="path to nvdriver-cpl.exe to audit")
    parser.add_argument("--json", action="store_true", help="print JSON report")
    args = parser.parse_args(argv)

    exe_path = Path(args.exe)
    if not exe_path.is_file():
        report = _failed_report(exe_path, f"file not found: {exe_path}")
        if args.json:
            print(json.dumps(report, indent=2))
        else:
            _print_text_report(report)
        return 2

    report = audit_cpl_file(exe_path)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        _print_text_report(report)
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
