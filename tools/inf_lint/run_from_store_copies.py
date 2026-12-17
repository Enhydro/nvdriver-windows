"""DestinationDirs and CopyFiles collection for run-from-store rules."""

from __future__ import annotations

from typing import Dict, List, Optional, Set, Tuple

from .parser import ParsedInf, basename, norm_subdir, split_fields, unquote

DestEntry = Tuple[int, str, int]


def parse_destination_dirs(
    parsed: ParsedInf,
) -> Tuple[Dict[str, DestEntry], Optional[DestEntry], List[str]]:
    errors: List[str] = []
    dest_entries: Dict[str, DestEntry] = {}
    default: Optional[DestEntry] = None
    for entry in parsed.entries("DestinationDirs"):
        if entry.key is None:
            continue
        key = unquote(entry.key).strip().lower()
        fields = split_fields(entry.value)
        if not fields or not unquote(fields[0]).strip():
            errors.append(
                f"[DestinationDirs] entry '{entry.key}' line "
                f"{entry.lineno} missing dirid"
            )
            continue
        dir_raw = unquote(fields[0]).strip()
        if not dir_raw.isdigit():
            errors.append(
                f"[DestinationDirs] entry '{entry.key}' line "
                f"{entry.lineno} has invalid dirid '{dir_raw}'"
            )
            continue
        dirid = int(dir_raw)
        subdir = unquote(fields[1]).strip() if len(fields) > 1 else ""
        if key in dest_entries:
            errors.append(
                f"duplicate [DestinationDirs] entry '{entry.key}' at lines "
                f"{dest_entries[key][2]} and {entry.lineno}"
            )
        dest_entries[key] = (dirid, subdir, entry.lineno)
        if key == "defaultdestdir":
            default = (dirid, subdir, entry.lineno)
    return dest_entries, default, errors


def _record_copy(
    errors: List[str],
    copied: List[Dict[str, object]],
    dir13_names: Set[str],
    source_files: Dict[str, object],
    dest: str,
    src: str,
    dirid: int,
    subdir: str,
    where: str,
) -> None:
    dest_l = dest.lower()
    src_l = src.lower()
    if dirid == 13:
        if dest_l != src_l:
            errors.append(
                f"run-from-store rename: {where} renames '{src}' to "
                f"'{dest}' under DIRID 13"
            )
        src_info = source_files.get(basename(src).lower())
        src_subdir = (
            str(src_info["subdir"]) if isinstance(src_info, dict) else ""
        )
        if norm_subdir(src_subdir) != norm_subdir(subdir):
            errors.append(
                f"run-from-store subdir mismatch: {where} copies '{src}' from "
                f"source subdir '{src_subdir}' to DIRID 13 subdir '{subdir}'"
            )
        dir13_names.add(dest_l)
        dir13_names.add(src_l)
    copied.append(
        {"dest": dest_l, "src": src_l, "dirid": dirid, "where": where}
    )


def _record_direct_copy(
    errors: List[str],
    copied: List[Dict[str, object]],
    dir13_names: Set[str],
    source_files: Dict[str, object],
    entry,
    token: str,
    default: Optional[DestEntry],
) -> None:
    filename = unquote(token[1:]).strip()
    if not filename:
        errors.append(f"CopyFiles at line {entry.lineno} has empty @filename")
        return
    if default is None:
        errors.append(
            f"CopyFiles '@{filename}' line {entry.lineno} requires "
            "[DestinationDirs] DefaultDestDir"
        )
        return
    _record_copy(
        errors,
        copied,
        dir13_names,
        source_files,
        filename,
        filename,
        default[0],
        default[1],
        f"CopyFiles line {entry.lineno}",
    )


def _copy_destination(
    entry,
    section_name: str,
    dest_entries: Dict[str, DestEntry],
    default: Optional[DestEntry],
) -> Tuple[Optional[Tuple[int, str]], Optional[str]]:
    dest_entry = dest_entries.get(section_name)
    if dest_entry is not None:
        return (dest_entry[0], dest_entry[1]), None
    if default is not None:
        return (default[0], default[1]), None
    return None, (
        f"CopyFiles section [{section_name}] line {entry.lineno} has no "
        "[DestinationDirs] entry and no DefaultDestDir"
    )


def _record_copy_section(
    parsed: ParsedInf,
    entry,
    name: str,
    dest_entries: Dict[str, DestEntry],
    default: Optional[DestEntry],
    source_files: Dict[str, object],
    errors: List[str],
    copied: List[Dict[str, object]],
    dir13_names: Set[str],
) -> None:
    section_name = name.lower()
    if section_name not in parsed.sections:
        return  # section_references reports missing section
    destination, error = _copy_destination(
        entry, section_name, dest_entries, default
    )
    if error is not None:
        errors.append(error)
        return
    assert destination is not None
    dirid, subdir = destination
    for fe in parsed.entries(section_name):
        line = fe.raw if fe.key is not None else fe.value
        fields = split_fields(line)
        if not fields or not unquote(fields[0]).strip():
            continue
        dest = unquote(fields[0]).strip()
        src = (
            unquote(fields[1]).strip()
            if len(fields) > 1 and fields[1].strip()
            else dest
        )
        _record_copy(
            errors,
            copied,
            dir13_names,
            source_files,
            dest,
            src,
            dirid,
            subdir,
            f"CopyFiles section [{name}] line {fe.lineno}",
        )


def collect_copies(
    parsed: ParsedInf,
    dest_entries: Dict[str, DestEntry],
    default: Optional[DestEntry],
    source_files: Dict[str, object],
) -> Tuple[List[Dict[str, object]], Set[str], List[str]]:
    errors: List[str] = []
    copied: List[Dict[str, object]] = []
    dir13_names: Set[str] = set()
    for _section, entries in parsed.sections.items():
        for entry in entries:
            if entry.key is None or entry.key.strip().lower() != "copyfiles":
                continue
            for token in split_fields(entry.value):
                name = unquote(token).strip()
                if not name:
                    continue
                if name.startswith("@"):
                    _record_direct_copy(
                        errors,
                        copied,
                        dir13_names,
                        source_files,
                        entry,
                        name,
                        default,
                    )
                else:
                    _record_copy_section(
                        parsed,
                        entry,
                        name,
                        dest_entries,
                        default,
                        source_files,
                        errors,
                        copied,
                        dir13_names,
                    )
    return copied, dir13_names, errors
