"""Offline checks for justified ERROR_WRONG_INF_STYLE triggers."""

from __future__ import annotations

from typing import List

from .parser import ParsedInf, unquote


def _check_version_signature(parsed: ParsedInf) -> List[str]:
    if "version" not in parsed.sections:
        return ["missing [Version] section (ERROR_WRONG_INF_STYLE / InfVerif 1001)"]
    signatures = parsed.find("Version", "Signature")
    if not signatures:
        return [
            "missing Signature in [Version] "
            "(ERROR_WRONG_INF_STYLE / InfVerif 1001)"
        ]
    signature = unquote(signatures[0].value).strip().lower()
    if signature not in ("$windows nt$", "$chicago$"):
        return [
            f"Signature {signatures[0].value.strip()!r} is not '$Windows NT$' "
            "or '$Chicago$' (ERROR_WRONG_INF_STYLE / InfVerif 1001)"
        ]
    return []


def _check_header_syntax(parsed: ParsedInf) -> List[str]:
    errors: List[str] = []
    for lineno, line in parsed.malformed_headers:
        errors.append(
            f"malformed section header at line {lineno}: {line!r} "
            "(SetupAPI INF parsing error)"
        )
    for lineno, line in parsed.stray_lines:
        errors.append(f"entry outside any section at line {lineno}: {line!r}")
    return errors


def _check_default_install_conflict(parsed: ParsedInf) -> List[str]:
    if "manufacturer" not in parsed.sections:
        return []
    if not any(
        lower == "defaultinstall" or lower.startswith("defaultinstall.")
        for lower in parsed.sections
    ):
        return []
    return ["[DefaultInstall] is not allowed in a device INF that has [Manufacturer]"]


def check_wrong_inf_style(text: str, parsed: ParsedInf) -> List[str]:
    if not text.strip():
        return ["INF file is empty; [Version] with Signature is required"]
    errors: List[str] = []
    errors.extend(_check_version_signature(parsed))
    errors.extend(_check_header_syntax(parsed))
    errors.extend(_check_default_install_conflict(parsed))
    return errors
