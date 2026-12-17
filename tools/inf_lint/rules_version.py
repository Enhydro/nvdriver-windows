"""[Version] completeness and value rules."""

from __future__ import annotations

import datetime
from typing import List

from .config import (
    CATALOG_RE,
    DISPLAY_GUID,
    DRIVERVER_DATE_RE,
    DRIVERVER_VERSION_RE,
    GUID_RE,
    REQUIRED_VERSION_KEYS,
)
from .parser import ParsedInf, basename, unquote


def _check_required_keys(parsed: ParsedInf) -> List[str]:
    errors: List[str] = []
    for key in REQUIRED_VERSION_KEYS:
        matches = parsed.find("Version", key)
        if not matches:
            errors.append(f"missing required [Version] key '{key}'")
        elif not matches[0].value.strip():
            errors.append(f"empty required [Version] key '{key}'")
        if len(matches) > 1:
            lines = ", ".join(str(m.lineno) for m in matches)
            errors.append(f"duplicate [Version] key '{key}' at lines {lines}")
    return errors


def _check_class_guid(parsed: ParsedInf) -> List[str]:
    errors: List[str] = []
    cls_entries = parsed.find("Version", "Class")
    cls = unquote(cls_entries[0].value) if cls_entries else ""
    guid_entries = parsed.find("Version", "ClassGuid")
    guid = unquote(guid_entries[0].value) if guid_entries else ""
    if guid and not GUID_RE.fullmatch(guid):
        errors.append(
            f"ClassGuid '{guid}' is not formatted "
            "{{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}}"
        )
    if cls.lower() == "display" and guid.lower() != DISPLAY_GUID:
        errors.append(
            f"Class=Display requires ClassGuid={DISPLAY_GUID}, got '{guid}'"
        )
    if guid.lower() == DISPLAY_GUID and cls.lower() != "display":
        errors.append(
            f"ClassGuid={DISPLAY_GUID} requires Class=Display, got '{cls}'"
        )
    return errors


def _check_driverver(parsed: ParsedInf) -> List[str]:
    errors: List[str] = []
    dv_entries = parsed.find("Version", "DriverVer")
    if not dv_entries:
        return errors
    value = unquote(dv_entries[0].value).strip()
    parts = [p.strip() for p in value.split(",")]
    if len(parts) != 2:
        return [f"invalid DriverVer '{value}' (expected MM/DD/YYYY,w.x.y.z)"]
    date_part, ver_part = parts
    dm = DRIVERVER_DATE_RE.fullmatch(date_part)
    if not dm:
        errors.append(
            f"invalid DriverVer date '{date_part}' "
            "(expected two-digit MM/DD/YYYY or MM-DD-YYYY)"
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
            f"invalid DriverVer version '{ver_part}' "
            "(expected four numeric components w.x.y.z)"
        )
    else:
        nums = [int(vm.group(i)) for i in (1, 2, 3, 4)]
        if any(n >= 65535 for n in nums):
            errors.append(
                f"invalid DriverVer version '{ver_part}' "
                "(each component must be < 65535)"
            )
        if all(n == 0 for n in nums):
            errors.append("DriverVer version 0.0.0.0 is not valid")
    return errors


def _check_catalogfile(parsed: ParsedInf) -> List[str]:
    errors: List[str] = []
    cat_entries = parsed.find("Version", "CatalogFile")
    if not cat_entries:
        return errors
    catalog = unquote(cat_entries[0].value).strip()
    if not CATALOG_RE.fullmatch(catalog):
        errors.append(
            f"invalid CatalogFile '{catalog}' (expected filename.cat, no path)"
        )
    declared = {
        basename(unquote(e.key)).lower()
        for e in parsed.entries("SourceDisksFiles")
        if e.key is not None and basename(unquote(e.key))
    }
    if catalog.lower() in declared:
        errors.append(
            f"CatalogFile '{catalog}' must not be listed in [SourceDisksFiles]"
        )
    return errors


def _check_pnp_lockdown(parsed: ParsedInf) -> List[str]:
    pnp = parsed.find("Version", "PnpLockdown")
    if not pnp:
        return []
    val = unquote(pnp[0].value).strip()
    if val not in ("0", "1"):
        return [f"invalid PnpLockdown '{val}' (expected 0 or 1)"]
    return []


def check_version(parsed: ParsedInf) -> List[str]:
    if not parsed.entries("Version"):
        return ["missing [Version] section"]
    errors: List[str] = []
    errors.extend(_check_required_keys(parsed))
    errors.extend(_check_class_guid(parsed))
    errors.extend(_check_driverver(parsed))
    errors.extend(_check_catalogfile(parsed))
    errors.extend(_check_pnp_lockdown(parsed))
    return errors
