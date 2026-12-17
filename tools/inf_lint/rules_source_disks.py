"""SourceDisksNames / SourceDisksFiles syntax and disk-ID rules."""

from __future__ import annotations

from typing import Dict, List

from .parser import ParsedInf, basename, split_fields, unquote


def _check_source_path(
    disk_id: int, lineno: int, path_raw: str
) -> List[str]:
    if not path_raw:
        return []
    unquoted = unquote(path_raw)
    if path_raw in ('""', "''") or unquoted.strip() == "":
        return [
            f"[SourceDisksNames] disk {disk_id} line {lineno} "
            f'has quoted empty path {path_raw}; omit the path or use \\subdir'
        ]
    if not unquoted.startswith("\\"):
        return [
            f"[SourceDisksNames] disk {disk_id} line {lineno} "
            f"invalid path '{unquoted}' (must be \\subdir or omitted)"
        ]
    return []


def _parse_source_disks_names(parsed: ParsedInf) -> Dict[str, object]:
    errors: List[str] = []
    disk_ids: Dict[int, int] = {}
    for entry in parsed.entries("SourceDisksNames"):
        if entry.key is None:
            errors.append(
                f"malformed [SourceDisksNames] entry at line {entry.lineno}"
            )
            continue
        disk_key = unquote(entry.key).strip()
        if not disk_key.isdigit():
            errors.append(
                f"invalid disk ID '{disk_key}' in "
                f"[SourceDisksNames] line {entry.lineno}"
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
        fields = split_fields(entry.value)
        if not fields or not unquote(fields[0]).strip():
            errors.append(
                f"[SourceDisksNames] disk {disk_id} line {entry.lineno} "
                "missing description"
            )
        if len(fields) > 3:
            errors.extend(
                _check_source_path(disk_id, entry.lineno, fields[3].strip())
            )
    return {"errors": errors, "disk_ids": disk_ids}


def _parse_source_disks_files(
    parsed: ParsedInf, disk_ids: Dict[int, int], has_names: bool
) -> Dict[str, object]:
    errors: List[str] = []
    source_files: Dict[str, Dict[str, object]] = {}
    for entry in parsed.entries("SourceDisksFiles"):
        if entry.key is None:
            errors.append(
                f"malformed [SourceDisksFiles] entry at line {entry.lineno}"
            )
            continue
        filename = unquote(entry.key).strip()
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
        base = basename(filename).lower()
        fields = split_fields(entry.value)
        if not fields or not unquote(fields[0]).strip():
            errors.append(
                f"[SourceDisksFiles] '{filename}' line {entry.lineno} "
                "missing disk ID"
            )
            continue
        disk_raw = unquote(fields[0]).strip()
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
        subdir = unquote(fields[1]).strip() if len(fields) > 1 else ""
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
    return {"errors": errors, "files": source_files}


def parse_source_disks(parsed: ParsedInf) -> Dict[str, object]:
    has_names = "sourcedisksnames" in parsed.sections
    has_files = "sourcedisksfiles" in parsed.sections
    errors: List[str] = []
    if has_names != has_files:
        errors.append(
            "[SourceDisksNames] and [SourceDisksFiles] must be present together"
        )
    names = _parse_source_disks_names(parsed) if has_names else {
        "errors": [],
        "disk_ids": {},
    }
    disk_ids = names["disk_ids"]
    files = _parse_source_disks_files(parsed, disk_ids, has_names) if has_files else {
        "errors": [],
        "files": {},
    }
    errors.extend(names["errors"])
    errors.extend(files["errors"])
    return {
        "errors": errors,
        "disk_ids": disk_ids,
        "files": files["files"],
        "has_names": has_names,
        "has_files": has_files,
    }


def check_source_disks(parsed: ParsedInf) -> List[str]:
    return list(parse_source_disks(parsed)["errors"])
