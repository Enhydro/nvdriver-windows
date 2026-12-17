"""INF Manufacturer/Models TargetOSVersion decoration rules."""

from __future__ import annotations

from typing import List, Tuple

from .config import ARCHES
from .parser import ParsedInf, parse_num, split_fields, unquote


def _validate_decoration_fields(
    raw: str, fields: List[str]
) -> List[str]:
    errors: List[str] = []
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
            value = parse_num(product)
        except ValueError:
            errors.append(f"ProductType '{product}' is not numeric")
        else:
            if value <= 0:
                errors.append(
                    f"ProductType '{product}' must be a positive VER_NT_* value"
                )
    if suite:
        try:
            value = parse_num(suite)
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
                    f"BuildNumber '{build}' is invalid: "
                    "build targeting requires >= 14310"
                )
            if not (major.isdigit() and minor.isdigit()):
                errors.append(
                    "BuildNumber requires numeric OSMajorVersion and OSMinorVersion"
                )
            elif int(major) < 10:
                errors.append(
                    f"BuildNumber '{build}' requires OS version 10.0 or later, "
                    f"got {major}.{minor}"
                )
    return errors


def validate_decoration(decoration: str) -> List[str]:
    raw = decoration.strip()
    if not raw:
        return ["empty TargetOSVersion decoration"]
    if not raw.lower().startswith("nt"):
        return [f"decoration '{raw}' does not start with NT"]
    rest = raw[2:]
    parts = rest.split(".") if rest else [""]
    arch = parts[0].strip().lower()
    errors: List[str] = []
    if arch and arch not in ARCHES:
        errors.append(
            f"invalid architecture '{arch}' "
            "(expected x86/ia64/amd64/arm/arm64)"
        )
    errors.extend(_validate_decoration_fields(raw, parts[1:]))
    return errors


def _manufacturer_parts(entry) -> Tuple[str, List[str]]:
    tokens = split_fields(entry.value)
    base = unquote(tokens[0]).strip() if tokens else ""
    decorators = [
        unquote(token).strip() for token in tokens[1:] if unquote(token).strip()
    ]
    return base, decorators


def iter_models_sections(parsed: ParsedInf) -> List[Tuple[str, int]]:
    """Return (lower-cased existing Models section, manufacturer line) refs."""
    refs: List[Tuple[str, int]] = []
    for entry in parsed.entries("Manufacturer"):
        if entry.key is None:
            continue
        base, decorators = _manufacturer_parts(entry)
        if not base:
            continue
        if not decorators:
            if base.lower() in parsed.sections:
                refs.append((base.lower(), entry.lineno))
            continue
        for decoration in decorators:
            if validate_decoration(decoration):
                continue
            full = f"{base}.{decoration}".lower()
            if full in parsed.sections:
                refs.append((full, entry.lineno))
    return refs


def _check_manufacturer_entry(entry, parsed: ParsedInf) -> List[str]:
    errors: List[str] = []
    base, decorators = _manufacturer_parts(entry)
    if not base:
        return [f"Manufacturer entry line {entry.lineno} missing models section name"]
    if not decorators:
        if base.lower() not in parsed.sections:
            errors.append(
                f"Manufacturer line {entry.lineno} references missing "
                f"Models section [{base}]"
            )
        return errors
    for decoration in decorators:
        dec_errors = validate_decoration(decoration)
        for message in dec_errors:
            errors.append(
                f"invalid TargetOSVersion decoration '{decoration}' at "
                f"line {entry.lineno}: {message}"
            )
        if dec_errors:
            continue
        full = f"{base}.{decoration}"
        if full.lower() not in parsed.sections:
            errors.append(
                f"Manufacturer line {entry.lineno} decoration '{decoration}' "
                f"requires Models section [{full}]"
            )
    return errors


def check_decoration(parsed: ParsedInf) -> List[str]:
    if "manufacturer" not in parsed.sections:
        return ["missing [Manufacturer] section for a device INF"]
    entries = [
        entry for entry in parsed.entries("Manufacturer") if entry.key is not None
    ]
    if not entries:
        return ["[Manufacturer] section has no manufacturer entries"]
    errors: List[str] = []
    for entry in entries:
        errors.extend(_check_manufacturer_entry(entry, parsed))
    return errors
