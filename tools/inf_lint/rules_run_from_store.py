"""Run-from-DriverStore / DIRID 13 placement rules."""

from __future__ import annotations

from typing import Dict, List, Set

from .config import SERVICE_BINARY_RE
from .parser import ParsedInf, split_fields, unquote
from .rules_source_disks import parse_source_disks
from .run_from_store_copies import (
    DestEntry,
    collect_copies,
    parse_destination_dirs,
)


def _check_del_ren_files(
    parsed: ParsedInf,
    dest_entries: Dict[str, DestEntry],
    dir13_names: Set[str],
) -> List[str]:
    errors: List[str] = []
    for _section, entries in parsed.sections.items():
        for entry in entries:
            if entry.key is None:
                continue
            key = entry.key.strip().lower()
            if key not in ("delfiles", "renfiles"):
                continue
            directive = "DelFiles" if key == "delfiles" else "RenFiles"
            for token in split_fields(entry.value):
                name = unquote(token).strip()
                if not name:
                    continue
                sec = name.lower()
                dest_entry = dest_entries.get(sec)
                if dest_entry is None:
                    errors.append(
                        f"{directive} section [{name}] at line "
                        f"{entry.lineno} must be listed in [DestinationDirs]"
                    )
                elif dest_entry[0] == 13:
                    errors.append(
                        f"{directive} on DIRID 13 is not allowed: section "
                        f"[{name}] at line {entry.lineno} targets DIRID 13"
                    )
                if sec not in parsed.sections:
                    continue
                for fe in parsed.entries(sec):
                    line = fe.raw if fe.key is not None else fe.value
                    fields = split_fields(line)
                    if not fields:
                        continue
                    filename = unquote(fields[0]).strip().lower()
                    if filename and filename in dir13_names:
                        errors.append(
                            f"{directive} section [{name}] line {fe.lineno} "
                            f"touches DIRID 13 file '{filename}'"
                        )
    return errors


def _check_service_binaries(
    parsed: ParsedInf, copied: List[Dict[str, object]]
) -> List[str]:
    errors: List[str] = []
    for _section, entries in parsed.sections.items():
        for entry in entries:
            if entry.key is None or entry.key.strip().lower() != "servicebinary":
                continue
            path = unquote(entry.value).strip()
            match = SERVICE_BINARY_RE.fullmatch(path)
            if not match:
                errors.append(
                    f"ServiceBinary at line {entry.lineno} must be "
                    f"%dirid%\\filename, got '{path}'"
                )
                continue
            dirid = int(match.group(1))
            filename = match.group(2).lower()
            if not any(
                c["dirid"] == dirid and c["dest"] == filename for c in copied
            ):
                errors.append(
                    f"ServiceBinary at line {entry.lineno} references "
                    f"'{filename}' not copied to DIRID {dirid}"
                )
    return errors


def check_run_from_store(parsed: ParsedInf) -> List[str]:
    sources = parse_source_disks(parsed)
    source_files = sources["files"]
    dest_entries, default, errors = parse_destination_dirs(parsed)
    if default is None:
        errors.append(
            "[DestinationDirs] missing DefaultDestDir=13 "
            "(run-from-DriverStore package)"
        )
    elif default[0] != 13:
        errors.append(
            f"[DestinationDirs] DefaultDestDir is {default[0]}, expected 13 "
            "(run-from-DriverStore package)"
        )
    copied, dir13_names, copy_errors = collect_copies(
        parsed, dest_entries, default, source_files  # type: ignore[arg-type]
    )
    errors.extend(copy_errors)
    errors.extend(_check_del_ren_files(parsed, dest_entries, dir13_names))
    errors.extend(_check_service_binaries(parsed, copied))
    return errors
