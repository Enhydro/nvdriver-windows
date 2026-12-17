"""Directive section references and AddService rules."""

from __future__ import annotations

from typing import List, Set

from .config import DIRECTIVE_SECTION_REFS
from .parser import ParsedInf, basename, split_fields, unquote


def _check_copyfiles_directive(entry, declared: Set[str]) -> List[str]:
    errors: List[str] = []
    for token in split_fields(entry.value):
        name = unquote(token).strip()
        if not name or not name.startswith("@"):
            continue
        filename = basename(unquote(name[1:]))
        if filename.lower() not in declared:
            errors.append(
                f"CopyFiles at line {entry.lineno} copies '@{filename}', "
                "not declared in [SourceDisksFiles]"
            )
    return errors


def _check_section_directive(entry, key: str, parsed: ParsedInf) -> List[str]:
    errors: List[str] = []
    for token in split_fields(entry.value):
        name = unquote(token).strip()
        if not name:
            continue
        if key == "copyfiles" and name.startswith("@"):
            continue
        if name.lower() not in parsed.sections:
            errors.append(
                f"{entry.key} directive at line {entry.lineno} references "
                f"missing section [{name}]"
            )
    return errors


def _check_add_service(entry, parsed: ParsedInf) -> List[str]:
    errors: List[str] = []
    tokens = split_fields(entry.value)
    if len(tokens) < 3 or not unquote(tokens[2]).strip():
        return [f"AddService at line {entry.lineno} missing service-install section"]
    svc_name = unquote(tokens[2]).strip()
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
    if len(tokens) >= 4 and unquote(tokens[3]).strip():
        event_sec = unquote(tokens[3]).strip()
        if event_sec.lower() not in parsed.sections:
            errors.append(
                f"AddService at line {entry.lineno} references missing "
                f"event-log section [{event_sec}]"
            )
    return errors


def check_directive_references(
    parsed: ParsedInf, declared: Set[str]
) -> List[str]:
    errors: List[str] = []
    for _section, entries in parsed.sections.items():
        for entry in entries:
            if entry.key is None:
                continue
            key = entry.key.strip().lower()
            if key in DIRECTIVE_SECTION_REFS or key == "copyfiles":
                if key == "copyfiles":
                    errors.extend(_check_copyfiles_directive(entry, declared))
                errors.extend(_check_section_directive(entry, key, parsed))
            elif key == "addservice":
                errors.extend(_check_add_service(entry, parsed))
    return errors
