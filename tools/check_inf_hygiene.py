#!/usr/bin/env python3
"""Clean-room hygiene validator for the nvdriver-windows WDDM INF.

Verifies, using only the Python 3 standard library:

- Clean-room compliance: no proprietary NVIDIA binaries or firmware
  blobs are referenced as files to be installed (``nvlddmkm.sys``,
  ``nv*.sys``/``nv*.dll`` other than this project's own
  ``nvdriver_wddm.sys`` / ``nvdriver_umd64.dll``, ``gsp_*.bin``,
  ``nvcubins.bin``, and any ``.exe`` / ``.fw`` / ``.bin`` file).
- Required WDDM INF sections are present: ``[Version]``,
  ``[Manufacturer]``, ``[SourceDisksNames]``, ``[SourceDisksFiles]``
  and ``[DestinationDirs]``.
- ``DriverVer`` in ``[Version]`` has a valid ``MM/DD/YYYY,version``
  format with a real calendar date.
- Hardware IDs match ``PCI\\VEN_10DE&DEV_[0-9A-Fa-f]{4}`` and no
  device ID is duplicated.
- Every file copied via a ``CopyFiles`` directive (direct ``@file``
  entries and destination sections it references) is declared in
  ``[SourceDisksFiles]``.

Scope note for the clean-room check: filename tokens are scanned in
every section *except* sections targeted by an ``AddReg`` directive.
``AddReg`` sections hold registry values, not files to install; the
stock INF legitimately names the system UMDs there (e.g.
``UserModeDriverName`` / ``OpenGLDriverName`` in System32) without
bundling them. Bundled-file contexts (``[SourceDisksFiles]``,
``CopyFiles`` destinations, ``CatalogFile``, ``ServiceBinary`` ...)
are always scanned.

Usage:
    python3 tools/check_inf_hygiene.py [INF_PATH] [--json]

Exits 0 when every check passes, 1 on validation failure and 2 when
the INF cannot be read.
"""

from __future__ import annotations

import argparse
import datetime
import json
import re
import sys
from dataclasses import dataclass, field
from pathlib import Path
from typing import Dict, List, Optional, Tuple

DEFAULT_INF_PATH = Path("packaging/inf/nvdriver_wddm.inf")

REQUIRED_SECTIONS = (
    "Version",
    "Manufacturer",
    "SourceDisksNames",
    "SourceDisksFiles",
    "DestinationDirs",
)

# Basenames that are always proprietary stock-NVIDIA payloads.
FORBIDDEN_BASENAMES = {
    "nvlddmkm.sys",
    "gsp_gpio.bin",
    "nvcubins.bin",
    "nvoglv64.dll",
    "nvldumdx.dll",
    "nvwgf2umx.dll",
}
# Firmware / user-mode executable payloads are never part of this
# clean-room kernel miniport package, regardless of name.
FORBIDDEN_EXTENSIONS = {".exe", ".fw", ".bin"}
# The clean-room binaries this package itself produces and may
# reference: the WDDM kernel miniport and the D3D11 UMD. Every other
# nv*.sys / nv*.dll basename remains forbidden below.
ALLOWED_BASENAMES = {"nvdriver_wddm.sys", "nvdriver_umd64.dll"}
# Any other NVIDIA-style nv*.sys / nv*.dll basename is a proprietary
# stock payload (e.g. a renamed nvlddmkm.sys).
NVIDIA_BINARY_RE = re.compile(r"nv[a-z0-9_]+\.(?:sys|dll)\Z")
GSP_FIRMWARE_RE = re.compile(r"gsp_[a-z0-9_.\-]+\.bin\Z")
# Filename-shaped tokens in file-bearing contexts.
FILENAME_TOKEN_RE = re.compile(
    r"[A-Za-z0-9_][A-Za-z0-9_.\-]*\.(?:sys|dll|exe|bin|fw)\b", re.IGNORECASE
)

DRIVERVER_RE = re.compile(
    r"^(\d{1,2})/(\d{1,2})/(\d{4})\s*,\s*\d+(?:\.\d+){0,3}$"
)
PCI_TOKEN_RE = re.compile(r"PCI\\[^\s,\"';]+", re.IGNORECASE)
PCI_ID_RE = re.compile(
    r"PCI\\VEN_10DE&DEV_([0-9A-Fa-f]{4})(?![0-9A-Fa-f])", re.IGNORECASE
)

CHECK_ORDER = (
    "clean_room",
    "required_sections",
    "driverver",
    "pci_ids",
    "copyfiles",
)

CHECK_DESCRIPTIONS = {
    "clean_room": "no proprietary NVIDIA binaries or firmware blobs referenced",
    "required_sections": "required WDDM INF sections present",
    "driverver": "valid DriverVer format in [Version]",
    "pci_ids": "valid PCI\\VEN_10DE&DEV_xxxx hardware IDs, no duplicates",
    "copyfiles": "every CopyFiles entry declared in [SourceDisksFiles]",
}


@dataclass
class InfEntry:
    section: str  # lower-cased section name
    key: Optional[str]  # None for bare lines (e.g. CopyFiles destinations)
    value: str
    raw: str  # comment-stripped line text
    lineno: int


@dataclass
class ParsedInf:
    sections: Dict[str, List[InfEntry]] = field(default_factory=dict)
    section_names: Dict[str, str] = field(default_factory=dict)  # lower -> original

    def entries(self, section: str) -> List[InfEntry]:
        return self.sections.get(section.lower(), [])

    def find(self, section: str, key: str) -> List[InfEntry]:
        return [e for e in self.entries(section) if e.key and e.key.lower() == key.lower()]


def _strip_comment(line: str) -> str:
    """Truncate an INF line at the first ';' outside quoted strings."""
    in_quotes = False
    for idx, ch in enumerate(line):
        if ch == '"':
            in_quotes = not in_quotes
        elif ch == ";" and not in_quotes:
            return line[:idx]
    return line


def _split_list(value: str) -> List[str]:
    """Split a comma-separated INF value, respecting quoted strings."""
    parts: List[str] = []
    current: List[str] = []
    in_quotes = False
    for ch in value:
        if ch == '"':
            in_quotes = not in_quotes
            current.append(ch)
        elif ch == "," and not in_quotes:
            parts.append("".join(current).strip())
            current = []
        else:
            current.append(ch)
    parts.append("".join(current).strip())
    return [p.strip().strip('"').strip() for p in parts]


def _basename(filename: str) -> str:
    return filename.replace("/", "\\").split("\\")[-1].strip().strip('"').strip()


def parse_inf(text: str) -> ParsedInf:
    parsed = ParsedInf()
    current: Optional[str] = None
    for lineno, raw_line in enumerate(text.splitlines(), start=1):
        line = _strip_comment(raw_line).strip()
        if not line:
            continue
        if line.startswith("[") and "]" in line:
            name = line[1 : line.index("]")].strip()
            current = name.lower()
            parsed.section_names.setdefault(current, name)
            parsed.sections.setdefault(current, [])
            continue
        if current is None:
            continue
        if "=" in line:
            key, value = line.split("=", 1)
            entry = InfEntry(current, key.strip(), value.strip(), line, lineno)
        else:
            entry = InfEntry(current, None, line, line, lineno)
        parsed.sections[current].append(entry)
    return parsed


def _is_forbidden_basename(basename_lower: str) -> bool:
    if basename_lower in ALLOWED_BASENAMES:
        return False
    if basename_lower in FORBIDDEN_BASENAMES:
        return True
    if GSP_FIRMWARE_RE.fullmatch(basename_lower):
        return True
    suffix = "." + basename_lower.rsplit(".", 1)[-1] if "." in basename_lower else ""
    if suffix in FORBIDDEN_EXTENSIONS:
        return True
    if NVIDIA_BINARY_RE.fullmatch(basename_lower):
        return True
    return False


def _addreg_target_sections(parsed: ParsedInf) -> set:
    """Lower-cased names of sections referenced by an AddReg directive."""
    targets = set()
    for entries in parsed.sections.values():
        for entry in entries:
            if entry.key and entry.key.lower() == "addreg":
                tokens = [t for t in _split_list(entry.value) if t]
                if tokens:
                    targets.add(tokens[0].lower())
    return targets


def _check_clean_room(parsed: ParsedInf) -> List[str]:
    errors: List[str] = []
    excluded = _addreg_target_sections(parsed)
    seen = set()
    for section_lower, entries in parsed.sections.items():
        if section_lower in excluded:
            continue
        for entry in entries:
            for match in FILENAME_TOKEN_RE.finditer(entry.raw):
                basename = _basename(match.group(0)).lower()
                if not _is_forbidden_basename(basename):
                    continue
                marker = (entry.lineno, basename)
                if marker in seen:
                    continue
                seen.add(marker)
                errors.append(
                    f"proprietary binary/firmware referenced: '{match.group(0)}' "
                    f"(line {entry.lineno}, section "
                    f"'{parsed.section_names.get(section_lower, section_lower)}')"
                )
    return errors


def _check_required_sections(parsed: ParsedInf) -> List[str]:
    return [
        f"missing required section [{name}]"
        for name in REQUIRED_SECTIONS
        if name.lower() not in parsed.sections
    ]


def _check_driverver(parsed: ParsedInf) -> List[str]:
    entries = parsed.find("Version", "DriverVer")
    if not entries:
        return ["missing DriverVer entry in [Version]"]
    value = entries[0].value.strip().strip('"').strip()
    match = DRIVERVER_RE.match(value)
    if not match:
        return [
            f"invalid DriverVer format: '{value}' "
            "(expected MM/DD/YYYY,<version> with 1-4 numeric components)"
        ]
    month, day, year = (int(match.group(i)) for i in (1, 2, 3))
    try:
        datetime.date(year, month, day)
    except ValueError:
        return [f"invalid DriverVer date: '{value}' is not a real calendar date"]
    return []


def _check_pci_ids(parsed: ParsedInf) -> List[str]:
    errors: List[str] = []
    seen: Dict[str, int] = {}
    found_any = False
    for entries in parsed.sections.values():
        for entry in entries:
            for token_match in PCI_TOKEN_RE.finditer(entry.raw):
                found_any = True
                token = token_match.group(0)
                id_match = PCI_ID_RE.search(token)
                if not id_match:
                    errors.append(
                        f"invalid hardware ID '{token}' (line {entry.lineno}); "
                        r"expected PCI\VEN_10DE&DEV_[0-9A-Fa-f]{4}"
                    )
                    continue
                device_id = ("DEV_" + id_match.group(1)).upper()
                if device_id in seen:
                    errors.append(
                        f"duplicate device ID {device_id} (lines "
                        f"{seen[device_id]} and {entry.lineno})"
                    )
                else:
                    seen[device_id] = entry.lineno
    if not found_any:
        errors.append(r"no PCI\VEN_10DE&DEV_xxxx hardware IDs found")
    return errors


def _check_copyfiles(parsed: ParsedInf) -> List[str]:
    errors: List[str] = []
    declared = set()
    for entry in parsed.entries("SourceDisksFiles"):
        if entry.key:
            declared.add(_basename(entry.key).lower())

    copied: List[Tuple[str, str]] = []  # (filename, where it was copied from)
    for section_lower, entries in parsed.sections.items():
        for entry in entries:
            if not entry.key or entry.key.lower() != "copyfiles":
                continue
            where = (
                f"CopyFiles in section "
                f"'{parsed.section_names.get(section_lower, section_lower)}' "
                f"(line {entry.lineno})"
            )
            for token in _split_list(entry.value):
                if not token:
                    continue
                if token.startswith("@"):
                    copied.append((_basename(token[1:]), where))
                    continue
                target = parsed.entries(token)
                if token.lower() not in parsed.sections:
                    errors.append(
                        f"{where} references missing CopyFiles "
                        f"destination section '{token}'"
                    )
                    continue
                for dest_entry in target:
                    if dest_entry.key is None:
                        fields = [f for f in _split_list(dest_entry.value) if f]
                        if fields:
                            copied.append((_basename(fields[0]), where))
                    else:
                        copied.append((_basename(dest_entry.key), where))

    seen_undeclared = set()
    for filename, where in copied:
        lowered = filename.lower()
        if lowered not in declared and lowered not in seen_undeclared:
            seen_undeclared.add(lowered)
            errors.append(
                f"{where} copies '{filename}' which is not declared "
                f"in [SourceDisksFiles]"
            )
    return errors


def validate_text(text: str, source: str = "<string>") -> Dict[str, object]:
    """Validate INF text. Returns a JSON-serialisable result dict."""
    parsed = parse_inf(text)
    per_check = {
        "clean_room": _check_clean_room(parsed),
        "required_sections": _check_required_sections(parsed),
        "driverver": _check_driverver(parsed),
        "pci_ids": _check_pci_ids(parsed),
        "copyfiles": _check_copyfiles(parsed),
    }
    errors: List[str] = []
    for name in CHECK_ORDER:
        errors.extend(f"{name}: {msg}" for msg in per_check[name])
    return {
        "path": source,
        "ok": not errors,
        "checks": {name: not per_check[name] for name in CHECK_ORDER},
        "errors": errors,
        "errors_by_check": per_check,
    }


def validate_inf(path) -> Dict[str, object]:
    """Validate the INF at *path* (str or Path)."""
    inf_path = Path(path)
    text = inf_path.read_text(encoding="utf-8-sig", errors="replace")
    return validate_text(text, source=str(inf_path))


def _failure_result(source: str, message: str) -> Dict[str, object]:
    return {
        "path": source,
        "ok": False,
        "checks": {name: False for name in CHECK_ORDER},
        "errors": [message],
        "errors_by_check": {name: [message] for name in CHECK_ORDER},
    }


def _print_text_report(result: Dict[str, object]) -> None:
    print(f"INF hygiene: {result['path']}")
    by_check = result.get("errors_by_check", {})
    for name in CHECK_ORDER:
        status = "PASS" if result["checks"][name] else "FAIL"
        print(f"[{status}] {name}: {CHECK_DESCRIPTIONS[name]}")
        for msg in by_check.get(name, []):
            print(f"    - {msg}")
    verdict = "PASSED" if result["ok"] else "FAILED"
    print(f"INF hygiene {verdict} ({len(result['errors'])} error(s))")


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Clean-room hygiene validator for the nvdriver WDDM INF."
    )
    parser.add_argument(
        "inf",
        nargs="?",
        default=None,
        help=f"INF path (default: {DEFAULT_INF_PATH} relative to the repo root)",
    )
    parser.add_argument(
        "--json", action="store_true", help="print the report as JSON"
    )
    args = parser.parse_args(argv)

    if args.inf:
        inf_path = Path(args.inf)
    else:
        cwd_default = Path.cwd() / DEFAULT_INF_PATH
        inf_path = (
            cwd_default
            if cwd_default.is_file()
            else Path(__file__).resolve().parent.parent / DEFAULT_INF_PATH
        )

    if not inf_path.is_file():
        result = _failure_result(str(inf_path), f"INF file not found: {inf_path}")
        print(json.dumps(result, indent=2) if args.json else _text_of(result))
        return 2
    try:
        result = validate_inf(inf_path)
    except OSError as exc:
        result = _failure_result(str(inf_path), f"cannot read INF file: {exc}")
        print(json.dumps(result, indent=2) if args.json else _text_of(result))
        return 2

    if args.json:
        print(json.dumps(result, indent=2))
    else:
        _print_text_report(result)
    return 0 if result["ok"] else 1


def _text_of(result: Dict[str, object]) -> str:
    import io

    buffer = io.StringIO()
    old_stdout = sys.stdout
    try:
        sys.stdout = buffer
        _print_text_report(result)
    finally:
        sys.stdout = old_stdout
    return buffer.getvalue().rstrip("\n")


if __name__ == "__main__":
    raise SystemExit(main())
