#!/usr/bin/env python3
"""Offline Windows INF lint for the nvdriver-windows WDDM package.

Zero third-party dependencies (Python 3 standard library only). Runs
over ``packaging/inf/nvdriver_wddm.inf`` by default and checks the
rules that can be decided statically without a Windows/SetupAPI run.

Every rule cites public Microsoft Learn pages (citation-only facts):

- ``version`` — ``[Version]`` completeness and values (Signature,
  Class/ClassGuid, Provider, DriverVer, CatalogFile):
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-version-section
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-driverver-directive
- ``decoration`` — Manufacturer/Models ``TargetOSVersion`` decoration
  syntax and matching Models section:
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-manufacturer-section
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-models-section
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/combining-platform-extensions-with-operating-system-versions
- ``run_from_store`` — DIRID 13 subdir match, no CopyFiles rename,
  no DelFiles/RenFiles on DIRID 13 files, unique source filenames,
  ServiceBinary destination consistency:
  https://learn.microsoft.com/en-us/windows-hardware/drivers/develop/run-from-driver-store
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/using-dirids
- ``section_references`` — directive section references resolve,
  ``[Strings]`` tokens resolve, copied files are declared in
  ``[SourceDisksFiles]``, Models entries reference DDInstall
  sections with device IDs, AddService sections carry required keys:
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/general-syntax-rules-for-inf-files
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-strings-section
  https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/inf-validation-errors-and-warnings
- ``source_disks`` — ``[SourceDisksNames]``/``[SourceDisksFiles]``
  syntax, valid disk IDs, and source path syntax (a quoted empty
  path like ``""`` is not a valid ``\\subdir`` path):
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-sourcedisksnames-section
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-sourcedisksfiles-section
- ``wrong_inf_style`` — documented ``ERROR_WRONG_INF_STYLE``
  (0xE0000100) triggers we can justify offline: missing ``[Version]``,
  non-``$Windows NT$``/``$Chicago$`` Signature, malformed section
  headers/stray lines, and ``[DefaultInstall]`` alongside
  ``[Manufacturer]``:
  https://learn.microsoft.com/en-us/windows/win32/setupapi/error-codes--setup-api-
  https://learn.microsoft.com/en-us/windows/win32/api/setupapi/nf-setupapi-setupopenappendinfilew
  https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/inf-validation-errors-and-warnings
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-defaultinstall-section

Honest limit: this lint is ``[A]`` static evidence only. It cannot
prove that ``pnputil /add-driver`` will accept a package; the
Microsoft-sanctioned discriminators remain ``infverif`` on the exact
packaged INF (with its sibling ``.cat`` from the same package dir)
and guest ``%windir%\\inf\\setupapi.dev.log`` captured with SetupAPI
``LogLevel=0x2000ffff`` (see PnPUtil Return Values and Setting
SetupAPI Logging Levels).

Usage:
    python3 tools/check_inf_lint.py [INF_PATH] [--json]

Exit 0 when every check passes, 1 on lint failure, 2 on unreadable INF.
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

REQUIRED_VERSION_KEYS = (
    "Signature",
    "Class",
    "ClassGuid",
    "Provider",
    "DriverVer",
    "CatalogFile",
)

DISPLAY_GUID = "{4d36e968-e325-11ce-bfc1-08002be10318}"
GUID_RE = re.compile(
    r"^\{[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-"
    r"[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\}$"
)
CATALOG_RE = re.compile(r'^[^\\/:*?"<>|]+\.cat$', re.IGNORECASE)
DRIVERVER_DATE_RE = re.compile(r"^(\d{2})[/-](\d{2})[/-](\d{4})$")
DRIVERVER_VERSION_RE = re.compile(r"^(\d+)\.(\d+)\.(\d+)\.(\d+)$")
SERVICE_BINARY_RE = re.compile(r"^%(\d+)%\\([^\\/]+)$", re.IGNORECASE)
ARCHES = {"x86", "ia64", "amd64", "arm", "arm64"}

DIRECTIVE_SECTION_REFS = (
    "addreg",
    "delreg",
    "bitreg",
    "delfiles",
    "renfiles",
    "profileitems",
    "logconfig",
    "updateinis",
    "updateinifields",
    "ini2reg",
    "registerdlls",
    "unregisterdlls",
)

CHECK_ORDER = (
    "version",
    "decoration",
    "run_from_store",
    "section_references",
    "source_disks",
    "wrong_inf_style",
)

CHECK_DESCRIPTIONS = {
    "version": "[Version] completeness and values (Signature/Class/ClassGuid/Provider/DriverVer/CatalogFile)",
    "decoration": "TargetOSVersion decoration syntax and matching Models section",
    "run_from_store": "DIRID 13 subdir/rename/DelFiles/RenFiles/ServiceBinary rules",
    "section_references": "section, string-token, copy-file and service references resolve",
    "source_disks": "SourceDisksNames/SourceDisksFiles syntax and disk IDs",
    "wrong_inf_style": "offline ERROR_WRONG_INF_STYLE triggers (Signature/section/DefaultInstall)",
}

RULE_CITATIONS = {
    "version": [
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-version-section",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-driverver-directive",
    ],
    "decoration": [
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-manufacturer-section",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-models-section",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/install/combining-platform-extensions-with-operating-system-versions",
    ],
    "run_from_store": [
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/develop/run-from-driver-store",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/install/using-dirids",
    ],
    "section_references": [
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/install/general-syntax-rules-for-inf-files",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-strings-section",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/inf-validation-errors-and-warnings",
    ],
    "source_disks": [
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-sourcedisksnames-section",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-sourcedisksfiles-section",
    ],
    "wrong_inf_style": [
        "https://learn.microsoft.com/en-us/windows/win32/setupapi/error-codes--setup-api-",
        "https://learn.microsoft.com/en-us/windows/win32/api/setupapi/nf-setupapi-setupopenappendinfilew",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/inf-validation-errors-and-warnings",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-defaultinstall-section",
    ],
}


@dataclass
class InfEntry:
    section: str
    key: Optional[str]
    value: str
    raw: str
    lineno: int


@dataclass
class ParsedInf:
    sections: Dict[str, List[InfEntry]] = field(default_factory=dict)
    section_names: Dict[str, str] = field(default_factory=dict)
    section_lines: Dict[str, List[int]] = field(default_factory=dict)
    malformed_headers: List[Tuple[int, str]] = field(default_factory=list)
    stray_lines: List[Tuple[int, str]] = field(default_factory=list)

    def entries(self, section: str) -> List[InfEntry]:
        return self.sections.get(section.lower(), [])

    def find(self, section: str, key: str) -> List[InfEntry]:
        return [
            e
            for e in self.entries(section)
            if e.key is not None and e.key.strip().lower() == key.lower()
        ]


def _strip_comment(line: str) -> str:
    """Truncate an INF line at the first ';' outside quoted strings."""
    in_quotes = False
    i = 0
    while i < len(line):
        ch = line[i]
        if ch == '"':
            if in_quotes and i + 1 < len(line) and line[i + 1] == '"':
                i += 2
                continue
            in_quotes = not in_quotes
        elif ch == ";" and not in_quotes:
            return line[:i]
        i += 1
    return line


def _split_fields(value: str) -> List[str]:
    """Split a comma-separated INF value, respecting quoted strings."""
    parts: List[str] = []
    current: List[str] = []
    in_quotes = False
    i = 0
    while i < len(value):
        ch = value[i]
        if ch == '"':
            if in_quotes and i + 1 < len(value) and value[i + 1] == '"':
                current.append('""')
                i += 2
                continue
            in_quotes = not in_quotes
            current.append(ch)
        elif ch == "," and not in_quotes:
            parts.append("".join(current).strip())
            current = []
        else:
            current.append(ch)
        i += 1
    parts.append("".join(current).strip())
    return parts


def _unquote(value: str) -> str:
    text = value.strip()
    if len(text) >= 2 and text[0] == '"' and text[-1] == '"':
        return text[1:-1].replace('""', '"')
    return text


def _basename(filename: str) -> str:
    return filename.replace("/", "\\").split("\\")[-1].strip().strip('"').strip()


def _norm_subdir(subdir: Optional[str]) -> str:
    text = (subdir or "").strip()
    text = _unquote(text)
    text = text.replace("/", "\\")
    while "\\\\" in text:
        text = text.replace("\\\\", "\\")
    return text.strip("\\").lower()


def _extract_tokens(text: str) -> List[str]:
    """Return %strkey% token names in *text*, skipping %% and %digits%."""
    tokens: List[str] = []
    i = 0
    while i < len(text):
        if text[i] != "%":
            i += 1
            continue
        if i + 1 < len(text) and text[i + 1] == "%":
            i += 2
            continue
        end = text.find("%", i + 1)
        if end < 0:
            break
        token = text[i + 1 : end].strip()
        if token and not token.isdigit():
            tokens.append(token)
        i = end + 1
    return tokens


def _parse_num(text: str) -> int:
    cleaned = text.strip()
    if cleaned.lower().startswith("0x"):
        return int(cleaned, 16)
    if cleaned.isdigit():
        return int(cleaned, 10)
    raise ValueError(cleaned)


def parse_inf(text: str) -> ParsedInf:
    parsed = ParsedInf()
    current: Optional[str] = None
    for lineno, raw_line in enumerate(text.splitlines(), start=1):
        line = _strip_comment(raw_line).strip()
        if not line:
            continue
        if line.startswith("["):
            close = line.find("]")
            if close < 0 or line[close + 1 :].strip():
                parsed.malformed_headers.append((lineno, raw_line.strip()))
                continue
            name = line[1:close].strip()
            if not name:
                parsed.malformed_headers.append((lineno, raw_line.strip()))
                continue
            current = name.lower()
            parsed.section_names.setdefault(current, name)
            parsed.sections.setdefault(current, [])
            parsed.section_lines.setdefault(current, []).append(lineno)
            continue
        if current is None:
            parsed.stray_lines.append((lineno, raw_line.strip()))
            continue
        if "=" in line:
            key, value = line.split("=", 1)
            entry = InfEntry(current, key.strip(), value.strip(), line, lineno)
        else:
            entry = InfEntry(current, None, line, line, lineno)
        parsed.sections[current].append(entry)
    return parsed


def _check_version(parsed: ParsedInf) -> List[str]:
    errors: List[str] = []
    if not parsed.entries("Version"):
        return ["missing [Version] section"]
    for key in REQUIRED_VERSION_KEYS:
        matches = parsed.find("Version", key)
        if not matches:
            errors.append(f"missing required [Version] key '{key}'")
        elif not matches[0].value.strip():
            errors.append(f"empty required [Version] key '{key}'")
        if len(matches) > 1:
            errors.append(
                f"duplicate [Version] key '{key}' at lines "
                f"{', '.join(str(m.lineno) for m in matches)}"
            )

    cls = _unquote(parsed.find("Version", "Class")[0].value) if parsed.find("Version", "Class") else ""
    guid_entries = parsed.find("Version", "ClassGuid")
    guid = _unquote(guid_entries[0].value) if guid_entries else ""
    if guid and not GUID_RE.fullmatch(guid):
        errors.append(
            f"ClassGuid '{guid}' is not formatted {{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}}"
        )
    if cls.lower() == "display" and guid.lower() != DISPLAY_GUID:
        errors.append(
            f"Class=Display requires ClassGuid={DISPLAY_GUID}, got '{guid}'"
        )
    if guid.lower() == DISPLAY_GUID and cls.lower() != "display":
        errors.append(
            f"ClassGuid={DISPLAY_GUID} requires Class=Display, got '{cls}'"
        )

    dv_entries = parsed.find("Version", "DriverVer")
    if dv_entries:
        value = _unquote(dv_entries[0].value).strip()
        parts = [p.strip() for p in value.split(",")]
        if len(parts) != 2:
            errors.append(
                f"invalid DriverVer '{value}' (expected MM/DD/YYYY,w.x.y.z)"
            )
        else:
            date_part, ver_part = parts
            dm = DRIVERVER_DATE_RE.fullmatch(date_part)
            if not dm:
                errors.append(
                    f"invalid DriverVer date '{date_part}' (expected two-digit MM/DD/YYYY or MM-DD-YYYY)"
                )
            else:
                month, day, year = (int(dm.group(i)) for i in (1, 2, 3))
                try:
                    datetime.date(year, month, day)
                except ValueError:
                    errors.append(
                        f"invalid DriverVer date '{date_part}' is not a real calendar date"
                    )
            vm = DRIVERVER_VERSION_RE.fullmatch(ver_part)
            if not vm:
                errors.append(
                    f"invalid DriverVer version '{ver_part}' (expected four numeric components w.x.y.z)"
                )
            else:
                nums = [int(vm.group(i)) for i in (1, 2, 3, 4)]
                if any(n >= 65535 for n in nums):
                    errors.append(
                        f"invalid DriverVer version '{ver_part}' (each component must be < 65535)"
                    )
                if all(n == 0 for n in nums):
                    errors.append("DriverVer version 0.0.0.0 is not valid")

    cat_entries = parsed.find("Version", "CatalogFile")
    if cat_entries:
        catalog = _unquote(cat_entries[0].value).strip()
        if not CATALOG_RE.fullmatch(catalog):
            errors.append(
                f"invalid CatalogFile '{catalog}' (expected filename.cat, no path)"
            )
        declared = {
            _basename(_unquote(e.key)).lower()
            for e in parsed.entries("SourceDisksFiles")
            if e.key is not None and _basename(_unquote(e.key))
        }
        if catalog.lower() in declared:
            errors.append(
                f"CatalogFile '{catalog}' must not be listed in [SourceDisksFiles]"
            )

    pnp = parsed.find("Version", "PnpLockdown")
    if pnp:
        val = _unquote(pnp[0].value).strip()
        if val not in ("0", "1"):
            errors.append(f"invalid PnpLockdown '{val}' (expected 0 or 1)")
    return errors


def _validate_decoration(decoration: str) -> List[str]:
    errors: List[str] = []
    raw = decoration.strip()
    if not raw:
        return ["empty TargetOSVersion decoration"]
    if not raw.lower().startswith("nt"):
        return [f"decoration '{raw}' does not start with NT"]
    rest = raw[2:]
    parts = rest.split(".") if rest else [""]
    arch = parts[0].strip().lower()
    if arch and arch not in ARCHES:
        errors.append(
            f"invalid architecture '{arch}' (expected x86/ia64/amd64/arm/arm64)"
        )
    fields = parts[1:]
    if len(fields) > 5:
        errors.append(
            f"too many TargetOSVersion components ({len(fields)} > 5) in '{raw}'"
        )
    major = fields[0].strip() if len(fields) > 0 else ""
    minor = fields[1].strip() if len(fields) > 1 else ""
    product = fields[2].strip() if len(fields) > 2 else ""
    suite = fields[3].strip() if len(fields) > 3 else ""
    build = fields[4].strip() if len(fields) > 4 else ""

    if major and not major.isdigit():
        errors.append(f"OSMajorVersion '{major}' is not numeric")
    if minor and not minor.isdigit():
        errors.append(f"OSMinorVersion '{minor}' is not numeric")
    if product:
        try:
            value = _parse_num(product)
        except ValueError:
            errors.append(f"ProductType '{product}' is not numeric")
        else:
            if value <= 0:
                errors.append(f"ProductType '{product}' must be a positive VER_NT_* value")
    if suite:
        try:
            value = _parse_num(suite)
        except ValueError:
            errors.append(f"SuiteMask '{suite}' is not numeric")
        else:
            if value < 0:
                errors.append(f"SuiteMask '{suite}' must be non-negative")
    if build:
        if not build.isdigit():
            errors.append(f"BuildNumber '{build}' is not numeric")
        else:
            if int(build) < 14310:
                errors.append(
                    f"BuildNumber '{build}' is invalid: build targeting requires >= 14310"
                )
            if not (major.isdigit() and minor.isdigit()):
                errors.append(
                    "BuildNumber requires numeric OSMajorVersion and OSMinorVersion"
                )
            elif int(major) < 10:
                errors.append(
                    f"BuildNumber '{build}' requires OS version 10.0 or later, got {major}.{minor}"
                )
    return errors


def _iter_models_sections(parsed: ParsedInf) -> List[Tuple[str, int]]:
    """(lower-cased existing Models section, manufacturer line) refs."""
    refs: List[Tuple[str, int]] = []
    for entry in parsed.entries("Manufacturer"):
        if entry.key is None:
            continue
        tokens = _split_fields(entry.value)
        if not tokens or not _unquote(tokens[0]).strip():
            continue
        base = _unquote(tokens[0]).strip()
        decorators = [_unquote(t).strip() for t in tokens[1:] if _unquote(t).strip()]
        if not decorators:
            if base.lower() in parsed.sections:
                refs.append((base.lower(), entry.lineno))
            continue
        for dec in decorators:
            if _validate_decoration(dec):
                continue
            full = f"{base}.{dec}".lower()
            if full in parsed.sections:
                refs.append((full, entry.lineno))
    return refs


def _check_decoration(parsed: ParsedInf) -> List[str]:
    errors: List[str] = []
    if "manufacturer" not in parsed.sections:
        return ["missing [Manufacturer] section for a device INF"]
    entries = [e for e in parsed.entries("Manufacturer") if e.key is not None]
    if not entries:
        errors.append("[Manufacturer] section has no manufacturer entries")
        return errors
    for entry in entries:
        tokens = _split_fields(entry.value)
        if not tokens or not _unquote(tokens[0]).strip():
            errors.append(
                f"Manufacturer entry line {entry.lineno} missing models section name"
            )
            continue
        base = _unquote(tokens[0]).strip()
        decorators = [_unquote(t).strip() for t in tokens[1:] if _unquote(t).strip()]
        if not decorators:
            if base.lower() not in parsed.sections:
                errors.append(
                    f"Manufacturer line {entry.lineno} references missing Models section [{base}]"
                )
            continue
        for dec in decorators:
            dec_errors = _validate_decoration(dec)
            for msg in dec_errors:
                errors.append(
                    f"invalid TargetOSVersion decoration '{dec}' at line {entry.lineno}: {msg}"
                )
            if dec_errors:
                continue
            full = f"{base}.{dec}"
            if full.lower() not in parsed.sections:
                errors.append(
                    f"Manufacturer line {entry.lineno} decoration '{dec}' requires "
                    f"Models section [{full}]"
                )
    return errors


def _parse_source_disks(parsed: ParsedInf) -> Dict[str, object]:
    errors: List[str] = []
    disk_ids: Dict[int, int] = {}
    source_files: Dict[str, Dict[str, object]] = {}
    has_names = "sourcedisksnames" in parsed.sections
    has_files = "sourcedisksfiles" in parsed.sections
    if has_names != has_files:
        errors.append(
            "[SourceDisksNames] and [SourceDisksFiles] must be present together"
        )

    if has_names:
        for entry in parsed.entries("SourceDisksNames"):
            if entry.key is None:
                errors.append(
                    f"malformed [SourceDisksNames] entry at line {entry.lineno}"
                )
                continue
            disk_key = _unquote(entry.key).strip()
            if not disk_key.isdigit():
                errors.append(
                    f"invalid disk ID '{disk_key}' in [SourceDisksNames] line {entry.lineno}"
                )
                continue
            disk_id = int(disk_key)
            if disk_id in disk_ids:
                errors.append(
                    f"duplicate [SourceDisksNames] disk ID {disk_id} at lines "
                    f"{disk_ids[disk_id]} and {entry.lineno}"
                )
            else:
                disk_ids[disk_id] = entry.lineno
            fields = _split_fields(entry.value)
            if not fields or not _unquote(fields[0]).strip():
                errors.append(
                    f"[SourceDisksNames] disk {disk_id} line {entry.lineno} missing description"
                )
            if len(fields) > 3:
                path_raw = fields[3].strip()
                if path_raw:
                    unquoted = _unquote(path_raw)
                    if path_raw in ('""', "''") or unquoted.strip() == "":
                        errors.append(
                            f"[SourceDisksNames] disk {disk_id} line {entry.lineno} "
                            f"has quoted empty path {path_raw}; omit the path or use \\subdir"
                        )
                    elif not unquoted.startswith("\\"):
                        errors.append(
                            f"[SourceDisksNames] disk {disk_id} line {entry.lineno} "
                            f"invalid path '{unquoted}' (must be \\subdir or omitted)"
                        )

    if has_files:
        for entry in parsed.entries("SourceDisksFiles"):
            if entry.key is None:
                errors.append(
                    f"malformed [SourceDisksFiles] entry at line {entry.lineno}"
                )
                continue
            filename = _unquote(entry.key).strip()
            if not filename:
                errors.append(
                    f"empty filename in [SourceDisksFiles] line {entry.lineno}"
                )
                continue
            if "%" in filename:
                errors.append(
                    f"[SourceDisksFiles] filename '{filename}' line {entry.lineno} "
                    "must not use a %strkey% token"
                )
            base = _basename(filename).lower()
            fields = _split_fields(entry.value)
            if not fields or not _unquote(fields[0]).strip():
                errors.append(
                    f"[SourceDisksFiles] '{filename}' line {entry.lineno} missing disk ID"
                )
                continue
            disk_raw = _unquote(fields[0]).strip()
            if not disk_raw.isdigit():
                errors.append(
                    f"[SourceDisksFiles] '{filename}' line {entry.lineno} "
                    f"invalid disk ID '{disk_raw}'"
                )
                continue
            disk_id = int(disk_raw)
            if has_names and disk_id not in disk_ids:
                errors.append(
                    f"[SourceDisksFiles] '{filename}' line {entry.lineno} "
                    f"uses disk ID {disk_id} not listed in [SourceDisksNames]"
                )
            subdir = _unquote(fields[1]).strip() if len(fields) > 1 else ""
            if base in source_files:
                errors.append(
                    f"duplicate [SourceDisksFiles] filename '{filename}' at lines "
                    f"{source_files[base]['lineno']} and {entry.lineno}"
                )
            else:
                source_files[base] = {
                    "subdir": subdir,
                    "lineno": entry.lineno,
                    "diskid": disk_id,
                }

    return {
        "errors": errors,
        "disk_ids": disk_ids,
        "files": source_files,
        "has_names": has_names,
        "has_files": has_files,
    }


def _check_source_disks(parsed: ParsedInf) -> List[str]:
    return list(_parse_source_disks(parsed)["errors"])


def _check_section_references(parsed: ParsedInf) -> List[str]:
    errors: List[str] = []

    for lower, linenos in parsed.section_lines.items():
        if len(linenos) > 1:
            errors.append(
                f"duplicate section [{parsed.section_names[lower]}] at lines "
                f"{', '.join(str(n) for n in linenos)}"
            )

    strings: Dict[str, str] = {}
    for entry in parsed.entries("Strings"):
        if entry.key is None:
            continue
        key = entry.key.strip().lower()
        if key in strings:
            errors.append(
                f"duplicate [Strings] key '{entry.key}' at line {entry.lineno}"
            )
        else:
            strings[key] = entry.value

    for section, entries in parsed.sections.items():
        for entry in entries:
            scan = entry.value if section == "strings" else entry.raw
            for token in _extract_tokens(scan):
                if token.lower() not in strings:
                    errors.append(
                        f"undefined string token '%{token}%' at line {entry.lineno} "
                        f"in [{parsed.section_names.get(section, section)}]"
                    )

    declared = {
        _basename(_unquote(e.key)).lower()
        for e in parsed.entries("SourceDisksFiles")
        if e.key is not None and _basename(_unquote(e.key))
    }

    for section, entries in parsed.sections.items():
        for entry in entries:
            if entry.key is None:
                continue
            key = entry.key.strip().lower()
            if key in DIRECTIVE_SECTION_REFS or key == "copyfiles":
                for token in _split_fields(entry.value):
                    name = _unquote(token).strip()
                    if not name:
                        continue
                    if key == "copyfiles" and name.startswith("@"):
                        filename = _basename(_unquote(name[1:]))
                        if filename.lower() not in declared:
                            errors.append(
                                f"CopyFiles at line {entry.lineno} copies '@{filename}', "
                                "not declared in [SourceDisksFiles]"
                            )
                        continue
                    if name.lower() not in parsed.sections:
                        errors.append(
                            f"{entry.key} directive at line {entry.lineno} references "
                            f"missing section [{name}]"
                        )
            elif key == "addservice":
                tokens = _split_fields(entry.value)
                if len(tokens) < 3 or not _unquote(tokens[2]).strip():
                    errors.append(
                        f"AddService at line {entry.lineno} missing service-install section"
                    )
                    continue
                svc_name = _unquote(tokens[2]).strip()
                svc_lower = svc_name.lower()
                if svc_lower not in parsed.sections:
                    errors.append(
                        f"AddService at line {entry.lineno} references missing "
                        f"service-install section [{svc_name}]"
                    )
                else:
                    keys = {
                        e.key.strip().lower()
                        for e in parsed.entries(svc_lower)
                        if e.key is not None
                    }
                    for required in (
                        "servicetype",
                        "starttype",
                        "errorcontrol",
                        "servicebinary",
                    ):
                        if required not in keys:
                            errors.append(
                                f"service-install section [{svc_name}] referenced at "
                                f"line {entry.lineno} missing required key '{required}'"
                            )
                if len(tokens) >= 4 and _unquote(tokens[3]).strip():
                    event_sec = _unquote(tokens[3]).strip()
                    if event_sec.lower() not in parsed.sections:
                        errors.append(
                            f"AddService at line {entry.lineno} references missing "
                            f"event-log section [{event_sec}]"
                        )

    for models_section, _line in _iter_models_sections(parsed):
        for entry in parsed.entries(models_section):
            if entry.key is None:
                continue
            tokens = _split_fields(entry.value)
            install_name = _unquote(tokens[0]).strip() if tokens else ""
            if not install_name:
                errors.append(
                    f"Models entry at line {entry.lineno} missing DDInstall section name"
                )
            else:
                base = install_name.lower()
                if base not in parsed.sections and not any(
                    sec.startswith(base + ".") for sec in parsed.sections
                ):
                    errors.append(
                        f"Models entry at line {entry.lineno} references missing "
                        f"DDInstall section [{install_name}]"
                    )
            ids = [_unquote(t).strip() for t in tokens[1:] if _unquote(t).strip()]
            if not ids:
                errors.append(
                    f"Models entry at line {entry.lineno} has no hardware/compatible ID"
                )

    for section, entries in parsed.sections.items():
        for entry in entries:
            if entry.key is None or entry.key.strip().lower() != "copyfiles":
                continue
            for token in _split_fields(entry.value):
                name = _unquote(token).strip()
                if not name or name.startswith("@"):
                    continue
                if name.lower() not in parsed.sections:
                    continue
                for fe in parsed.entries(name.lower()):
                    line = fe.raw if fe.key is not None else fe.value
                    fields = _split_fields(line)
                    if not fields or not _unquote(fields[0]).strip():
                        continue
                    dest = _unquote(fields[0]).strip()
                    src = (
                        _unquote(fields[1]).strip()
                        if len(fields) > 1 and fields[1].strip()
                        else dest
                    )
                    if "%" in dest or "%" in src:
                        errors.append(
                            f"CopyFiles entry line {fe.lineno} uses a %strkey% token "
                            "for a file name"
                        )
                    src_base = _basename(src).lower()
                    if src_base and src_base not in declared:
                        errors.append(
                            f"CopyFiles section [{name}] line {fe.lineno} copies "
                            f"'{src}', not declared in [SourceDisksFiles]"
                        )
    return errors


def _check_run_from_store(parsed: ParsedInf) -> List[str]:
    errors: List[str] = []
    sources = _parse_source_disks(parsed)
    source_files: Dict[str, Dict[str, object]] = sources["files"]  # type: ignore[assignment]

    dest_entries: Dict[str, Tuple[int, str, int]] = {}
    default: Optional[Tuple[int, str, int]] = None
    for entry in parsed.entries("DestinationDirs"):
        if entry.key is None:
            continue
        key = _unquote(entry.key).strip().lower()
        fields = _split_fields(entry.value)
        if not fields or not _unquote(fields[0]).strip():
            errors.append(
                f"[DestinationDirs] entry '{entry.key}' line {entry.lineno} missing dirid"
            )
            continue
        dir_raw = _unquote(fields[0]).strip()
        if not dir_raw.isdigit():
            errors.append(
                f"[DestinationDirs] entry '{entry.key}' line {entry.lineno} has "
                f"invalid dirid '{dir_raw}'"
            )
            continue
        dirid = int(dir_raw)
        subdir = _unquote(fields[1]).strip() if len(fields) > 1 else ""
        if key in dest_entries:
            errors.append(
                f"duplicate [DestinationDirs] entry '{entry.key}' at lines "
                f"{dest_entries[key][2]} and {entry.lineno}"
            )
        dest_entries[key] = (dirid, subdir, entry.lineno)
        if key == "defaultdestdir":
            default = (dirid, subdir, entry.lineno)

    if default is None:
        errors.append(
            "[DestinationDirs] missing DefaultDestDir=13 (run-from-DriverStore package)"
        )
    elif default[0] != 13:
        errors.append(
            f"[DestinationDirs] DefaultDestDir is {default[0]}, expected 13 "
            "(run-from-DriverStore package)"
        )

    copied: List[Dict[str, object]] = []
    dir13_names = set()

    def record_copy(
        dest: str, src: str, dirid: int, subdir: str, where: str
    ) -> None:
        dest_l = dest.lower()
        src_l = src.lower()
        if dirid == 13:
            if dest_l != src_l:
                errors.append(
                    f"run-from-store rename: {where} renames '{src}' to '{dest}' "
                    "under DIRID 13"
                )
            src_info = source_files.get(_basename(src).lower())
            src_subdir = str(src_info["subdir"]) if src_info else ""
            if _norm_subdir(src_subdir) != _norm_subdir(subdir):
                errors.append(
                    f"run-from-store subdir mismatch: {where} copies '{src}' from "
                    f"source subdir '{src_subdir}' to DIRID 13 subdir '{subdir}'"
                )
            dir13_names.add(dest_l)
            dir13_names.add(src_l)
        copied.append(
            {"dest": dest_l, "src": src_l, "dirid": dirid, "where": where}
        )

    for _section, entries in parsed.sections.items():
        for entry in entries:
            if entry.key is None or entry.key.strip().lower() != "copyfiles":
                continue
            for token in _split_fields(entry.value):
                name = _unquote(token).strip()
                if not name:
                    continue
                if name.startswith("@"):
                    filename = _unquote(name[1:]).strip()
                    if not filename:
                        errors.append(
                            f"CopyFiles at line {entry.lineno} has empty @filename"
                        )
                        continue
                    if default is None:
                        errors.append(
                            f"CopyFiles '@{filename}' line {entry.lineno} requires "
                            "[DestinationDirs] DefaultDestDir"
                        )
                        continue
                    record_copy(
                        filename,
                        filename,
                        default[0],
                        default[1],
                        f"CopyFiles line {entry.lineno}",
                    )
                    continue
                section_name = name.lower()
                if section_name not in parsed.sections:
                    continue  # section_references reports missing section
                dest_entry = dest_entries.get(section_name)
                if dest_entry is not None:
                    dirid, subdir = dest_entry[0], dest_entry[1]
                elif default is not None:
                    dirid, subdir = default[0], default[1]
                else:
                    errors.append(
                        f"CopyFiles section [{name}] line {entry.lineno} has no "
                        "[DestinationDirs] entry and no DefaultDestDir"
                    )
                    continue
                for fe in parsed.entries(section_name):
                    line = fe.raw if fe.key is not None else fe.value
                    fields = _split_fields(line)
                    if not fields or not _unquote(fields[0]).strip():
                        continue
                    dest = _unquote(fields[0]).strip()
                    src = (
                        _unquote(fields[1]).strip()
                        if len(fields) > 1 and fields[1].strip()
                        else dest
                    )
                    record_copy(
                        dest,
                        src,
                        dirid,
                        subdir,
                        f"CopyFiles section [{name}] line {fe.lineno}",
                    )

    for _section, entries in parsed.sections.items():
        for entry in entries:
            if entry.key is None:
                continue
            key = entry.key.strip().lower()
            if key not in ("delfiles", "renfiles"):
                continue
            directive = "DelFiles" if key == "delfiles" else "RenFiles"
            for token in _split_fields(entry.value):
                name = _unquote(token).strip()
                if not name:
                    continue
                sec = name.lower()
                dest_entry = dest_entries.get(sec)
                if dest_entry is None:
                    errors.append(
                        f"{directive} section [{name}] at line {entry.lineno} must be "
                        "listed in [DestinationDirs]"
                    )
                elif dest_entry[0] == 13:
                    errors.append(
                        f"{directive} on DIRID 13 is not allowed: section [{name}] "
                        f"at line {entry.lineno} targets DIRID 13"
                    )
                if sec not in parsed.sections:
                    continue
                for fe in parsed.entries(sec):
                    line = fe.raw if fe.key is not None else fe.value
                    fields = _split_fields(line)
                    if not fields:
                        continue
                    filename = _unquote(fields[0]).strip().lower()
                    if filename and filename in dir13_names:
                        errors.append(
                            f"{directive} section [{name}] line {fe.lineno} touches "
                            f"DIRID 13 file '{filename}'"
                        )

    for _section, entries in parsed.sections.items():
        for entry in entries:
            if entry.key is None or entry.key.strip().lower() != "servicebinary":
                continue
            path = _unquote(entry.value).strip()
            match = SERVICE_BINARY_RE.fullmatch(path)
            if not match:
                errors.append(
                    f"ServiceBinary at line {entry.lineno} must be %dirid%\\filename, "
                    f"got '{path}'"
                )
                continue
            dirid = int(match.group(1))
            filename = match.group(2).lower()
            if not any(
                c["dirid"] == dirid and c["dest"] == filename for c in copied
            ):
                errors.append(
                    f"ServiceBinary at line {entry.lineno} references '{filename}' "
                    f"not copied to DIRID {dirid}"
                )
    return errors


def _check_wrong_inf_style(text: str, parsed: ParsedInf) -> List[str]:
    errors: List[str] = []
    if not text.strip():
        return ["INF file is empty; [Version] with Signature is required"]
    if "version" not in parsed.sections:
        errors.append(
            "missing [Version] section (ERROR_WRONG_INF_STYLE / InfVerif 1001)"
        )
    else:
        signatures = parsed.find("Version", "Signature")
        if not signatures:
            errors.append(
                "missing Signature in [Version] (ERROR_WRONG_INF_STYLE / InfVerif 1001)"
            )
        else:
            signature = _unquote(signatures[0].value).strip().lower()
            if signature not in ("$windows nt$", "$chicago$"):
                errors.append(
                    f"Signature {signatures[0].value.strip()!r} is not '$Windows NT$' "
                    "or '$Chicago$' (ERROR_WRONG_INF_STYLE / InfVerif 1001)"
                )
    for lineno, line in parsed.malformed_headers:
        errors.append(
            f"malformed section header at line {lineno}: {line!r} "
            "(SetupAPI INF parsing error)"
        )
    for lineno, line in parsed.stray_lines:
        errors.append(
            f"entry outside any section at line {lineno}: {line!r}"
        )
    if "manufacturer" in parsed.sections and any(
        lower == "defaultinstall" or lower.startswith("defaultinstall.")
        for lower in parsed.sections
    ):
        errors.append(
            "[DefaultInstall] is not allowed in a device INF that has [Manufacturer]"
        )
    return errors


def validate_text(text: str, source: str = "<string>") -> Dict[str, object]:
    """Lint INF text. Returns a JSON-serialisable result dict."""
    parsed = parse_inf(text)
    per_check = {
        "version": _check_version(parsed),
        "decoration": _check_decoration(parsed),
        "run_from_store": _check_run_from_store(parsed),
        "section_references": _check_section_references(parsed),
        "source_disks": _check_source_disks(parsed),
        "wrong_inf_style": _check_wrong_inf_style(text, parsed),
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
        "citations": RULE_CITATIONS,
    }


def _decode_inf_bytes(data: bytes) -> str:
    """Decode ANSI/UTF-8 or UTF-16LE INF bytes read from disk."""
    if data.startswith(b"\xff\xfe"):
        return data.decode("utf-16-le", errors="replace").lstrip("\ufeff")
    return data.decode("utf-8-sig", errors="replace")


def validate_inf(path) -> Dict[str, object]:
    """Validate the INF at *path* (str or Path)."""
    inf_path = Path(path)
    text = _decode_inf_bytes(inf_path.read_bytes())
    return validate_text(text, source=str(inf_path))


def _failure_result(source: str, message: str) -> Dict[str, object]:
    return {
        "path": source,
        "ok": False,
        "checks": {name: False for name in CHECK_ORDER},
        "errors": [message],
        "errors_by_check": {name: [message] for name in CHECK_ORDER},
        "citations": RULE_CITATIONS,
    }


def _print_text_report(result: Dict[str, object]) -> None:
    print(f"INF lint: {result['path']}")
    by_check = result.get("errors_by_check", {})
    for name in CHECK_ORDER:
        status = "PASS" if result["checks"][name] else "FAIL"
        print(f"[{status}] {name}: {CHECK_DESCRIPTIONS[name]}")
        for url in RULE_CITATIONS[name]:
            print(f"    cite: {url}")
        for msg in by_check.get(name, []):
            print(f"    - {msg}")
    verdict = "PASSED" if result["ok"] else "FAILED"
    print(f"INF lint {verdict} ({len(result['errors'])} error(s))")


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Offline Windows INF lint for the nvdriver-windows WDDM package."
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
