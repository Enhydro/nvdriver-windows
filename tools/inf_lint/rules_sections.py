"""Section, string-token, copy-file and model reference rules."""

from __future__ import annotations

from typing import Dict, List, Set, Tuple

from .parser import ParsedInf, basename, extract_tokens, split_fields, unquote
from .rules_decoration import iter_models_sections
from .rules_services import check_directive_references


def _check_duplicate_sections(parsed: ParsedInf) -> List[str]:
    errors: List[str] = []
    for lower, linenos in parsed.section_lines.items():
        if len(linenos) > 1:
            lines = ", ".join(str(n) for n in linenos)
            errors.append(
                f"duplicate section [{parsed.section_names[lower]}] "
                f"at lines {lines}"
            )
    return errors


def _collect_strings(parsed: ParsedInf) -> Tuple[Dict[str, str], List[str]]:
    strings: Dict[str, str] = {}
    errors: List[str] = []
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
    return strings, errors


def _check_string_tokens(
    parsed: ParsedInf, strings: Dict[str, str]
) -> List[str]:
    errors: List[str] = []
    for section, entries in parsed.sections.items():
        for entry in entries:
            scan = entry.value if section == "strings" else entry.raw
            for token in extract_tokens(scan):
                if token.lower() not in strings:
                    section_name = parsed.section_names.get(section, section)
                    errors.append(
                        f"undefined string token '%{token}%' at line "
                        f"{entry.lineno} in [{section_name}]"
                    )
    return errors


def _declared_source_files(parsed: ParsedInf) -> Set[str]:
    return {
        basename(unquote(entry.key)).lower()
        for entry in parsed.entries("SourceDisksFiles")
        if entry.key is not None and basename(unquote(entry.key))
    }


def _check_models_entry(entry, parsed: ParsedInf) -> List[str]:
    errors: List[str] = []
    tokens = split_fields(entry.value)
    install_name = unquote(tokens[0]).strip() if tokens else ""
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
    ids = [
        unquote(token).strip()
        for token in tokens[1:]
        if unquote(token).strip()
    ]
    if not ids:
        errors.append(
            f"Models entry at line {entry.lineno} has no hardware/compatible ID"
        )
    return errors


def _check_models_entries(parsed: ParsedInf) -> List[str]:
    errors: List[str] = []
    for models_section, _line in iter_models_sections(parsed):
        for entry in parsed.entries(models_section):
            if entry.key is None:
                continue
            errors.extend(_check_models_entry(entry, parsed))
    return errors


def _check_copy_section_entry(
    entry, section_name: str, declared: Set[str]
) -> List[str]:
    line = entry.raw if entry.key is not None else entry.value
    fields = split_fields(line)
    if not fields or not unquote(fields[0]).strip():
        return []
    errors: List[str] = []
    dest = unquote(fields[0]).strip()
    src = (
        unquote(fields[1]).strip()
        if len(fields) > 1 and fields[1].strip()
        else dest
    )
    if "%" in dest or "%" in src:
        errors.append(
            f"CopyFiles entry line {entry.lineno} uses a %strkey% token "
            "for a file name"
        )
    src_base = basename(src).lower()
    if src_base and src_base not in declared:
        errors.append(
            f"CopyFiles section [{section_name}] line {entry.lineno} copies "
            f"'{src}', not declared in [SourceDisksFiles]"
        )
    return errors


def _check_copyfiles_declarations(
    parsed: ParsedInf, declared: Set[str]
) -> List[str]:
    errors: List[str] = []
    for _section, entries in parsed.sections.items():
        for entry in entries:
            if entry.key is None or entry.key.strip().lower() != "copyfiles":
                continue
            for token in split_fields(entry.value):
                name = unquote(token).strip()
                if not name or name.startswith("@"):
                    continue
                if name.lower() not in parsed.sections:
                    continue
                for fe in parsed.entries(name.lower()):
                    errors.extend(
                        _check_copy_section_entry(fe, name, declared)
                    )
    return errors


def check_section_references(parsed: ParsedInf) -> List[str]:
    errors: List[str] = []
    errors.extend(_check_duplicate_sections(parsed))
    strings, string_errors = _collect_strings(parsed)
    errors.extend(string_errors)
    errors.extend(_check_string_tokens(parsed, strings))
    declared = _declared_source_files(parsed)
    errors.extend(check_directive_references(parsed, declared))
    errors.extend(_check_models_entries(parsed))
    errors.extend(_check_copyfiles_declarations(parsed, declared))
    return errors
