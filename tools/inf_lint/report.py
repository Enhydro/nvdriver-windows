"""Result assembly, JSON/text reporting and CLI entry for the INF lint."""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path
from typing import Dict, List, Optional

from .config import (
    CHECK_DESCRIPTIONS,
    CHECK_ORDER,
    DEFAULT_INF_PATH,
    RULE_CITATIONS,
)
from .parser import parse_inf
from .rules_decoration import check_decoration
from .rules_run_from_store import check_run_from_store
from .rules_sections import check_section_references
from .rules_source_disks import check_source_disks
from .rules_version import check_version
from .rules_wrong_style import check_wrong_inf_style


def validate_text(text: str, source: str = "<string>") -> Dict[str, object]:
    """Lint INF text. Returns a JSON-serialisable result dict."""
    parsed = parse_inf(text)
    per_check = {
        "version": check_version(parsed),
        "decoration": check_decoration(parsed),
        "run_from_store": check_run_from_store(parsed),
        "section_references": check_section_references(parsed),
        "source_disks": check_source_disks(parsed),
        "wrong_inf_style": check_wrong_inf_style(text, parsed),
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


def print_text_report(result: Dict[str, object]) -> None:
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


def text_of(result: Dict[str, object]) -> str:
    import io

    buffer = io.StringIO()
    old_stdout = sys.stdout
    try:
        sys.stdout = buffer
        print_text_report(result)
    finally:
        sys.stdout = old_stdout
    return buffer.getvalue().rstrip("\n")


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
            else Path(__file__).resolve().parent.parent.parent / DEFAULT_INF_PATH
        )

    if not inf_path.is_file():
        result = _failure_result(str(inf_path), f"INF file not found: {inf_path}")
        print(json.dumps(result, indent=2) if args.json else text_of(result))
        return 2
    try:
        result = validate_inf(inf_path)
    except OSError as exc:
        result = _failure_result(str(inf_path), f"cannot read INF file: {exc}")
        print(json.dumps(result, indent=2) if args.json else text_of(result))
        return 2

    if args.json:
        print(json.dumps(result, indent=2))
    else:
        print_text_report(result)
    return 0 if result["ok"] else 1
