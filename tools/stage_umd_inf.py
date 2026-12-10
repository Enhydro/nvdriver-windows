#!/usr/bin/env python3
"""Staged-INF rewriter for the clean-room UMD (`nvdriver_umd64.dll`).

Rewrites a *staged copy* of ``nvdriver_wddm.inf`` in place (never call
this on the tracked template in ``packaging/inf/``):

- Adds ``<umd-name> = 1`` under ``[SourceDisksFiles]`` (idempotent).
- Adds ``<umd-name>`` under ``[NvDriver_KMD_CopyFiles]`` (idempotent).
- Replaces the ``InstalledDisplayDrivers`` registry value with
  ``"<stem>","<stem>","<stem>","<stem>"`` and ``UserModeDriverName``
  with ``"<umd-name>",...`` (4-slot multi-sz form), where the stem is
  the UMD file name without its extension.

The rewritten file is then validated with
``check_inf_hygiene.validate_inf``. Exit is 0 only when every hygiene
check passes. One scoped exception is documented and explicit: the
hygiene gate's clean-room rule forbids ``nv*.dll`` basenames (stock
NVIDIA payloads), which mechanically also matches this project's own
``nvdriver_umd64.dll``. Clean-room errors that reference *only* the
exact configured UMD name are therefore reported separately as
UMD-allowlisted and do not fail the staged validation; any other
clean-room error still fails it. Missing required sections/keys fail
before anything is written.

Usage:
    python3 tools/stage_umd_inf.py <inf_path> [--umd-name nvdriver_umd64.dll] [--json]
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional, Tuple

sys.path.insert(0, str(Path(__file__).resolve().parent))

from check_inf_hygiene import validate_inf  # noqa: E402

DEFAULT_UMD_NAME = "nvdriver_umd64.dll"
SOURCE_DISKS_SECTION = "sourcedisksfiles"
COPYFILES_SECTION = "nvdriver_kmd_copyfiles"
REGISTRY_REPLACEMENTS = {
    "InstalledDisplayDrivers": "stem",
    "UserModeDriverName": "name",
}

SECTION_HEADER_RE = re.compile(r"^\s*\[([^\]]+)\]\s*$")
REGISTRY_LINE_RE = re.compile(
    r"^(?P<prefix>\s*HKR\s*,\s*,\s*(?P<key>InstalledDisplayDrivers|UserModeDriverName)\s*,\s*0x[0-9a-fA-F]+\s*,).*$",
    re.IGNORECASE,
)


class StageInfError(ValueError):
    """Staged INF is missing a section/key required for the rewrite."""

    def __init__(self, errors: List[str]):
        super().__init__("; ".join(errors))
        self.errors = errors


def umd_stem(umd_name: str) -> str:
    name = umd_name.strip()
    if name.lower().endswith(".dll"):
        return name[:-4]
    stem, dot, _ext = name.rpartition(".")
    return stem if dot else name


def _validate_umd_name(umd_name: str) -> str:
    name = umd_name.strip()
    if not name or "/" in name or "\\" in name or name in (".", ".."):
        raise StageInfError([f"invalid UMD file name: {umd_name!r} (expected a plain file name)"])
    return name


def _section_ranges(lines: List[str]) -> Dict[str, Tuple[int, int]]:
    """Map lower-cased section name -> (header index, end index exclusive)."""
    headers: List[Tuple[int, str]] = []
    for idx, line in enumerate(lines):
        match = SECTION_HEADER_RE.match(line)
        if match:
            headers.append((idx, match.group(1).strip().lower()))
    ranges: Dict[str, Tuple[int, int]] = {}
    for pos, (idx, name) in enumerate(headers):
        end = headers[pos + 1][0] if pos + 1 < len(headers) else len(lines)
        ranges.setdefault(name, (idx, end))
    return ranges


def _entry_basename(line: str) -> str:
    text = line.split(";", 1)[0].strip()
    token = text.split("=", 1)[0].strip() if "=" in text else text.split(",", 1)[0].strip()
    return token.replace("/", "\\").split("\\")[-1].strip().strip('"').lower()


def _insertion_index(lines: List[str], start: int, end: int) -> int:
    """End of a section's entries (before trailing blank lines)."""
    idx = end
    while idx > start + 1 and not lines[idx - 1].strip():
        idx -= 1
    return idx


def stage_umd_inf_text(text: str, umd_name: str = DEFAULT_UMD_NAME) -> str:
    """Return the staged-INF text. Raises StageInfError before any edit
    when a required section or registry key is missing."""
    name = _validate_umd_name(umd_name)
    stem = umd_stem(name)
    lines = text.splitlines()
    ranges = _section_ranges(lines)

    errors: List[str] = []
    for section in (SOURCE_DISKS_SECTION, COPYFILES_SECTION):
        if section not in ranges:
            errors.append(f"missing required section [{section}]")
    registry_found = {key: 0 for key in REGISTRY_REPLACEMENTS}
    for line in lines:
        match = REGISTRY_LINE_RE.match(line)
        if match:
            for key in REGISTRY_REPLACEMENTS:
                if match.group("key").lower() == key.lower():
                    registry_found[key] += 1
    for key, count in registry_found.items():
        if count == 0:
            errors.append(f"missing required registry key {key}")
    if errors:
        raise StageInfError(errors)

    lowered = name.lower()
    # [SourceDisksFiles]: `<name> = 1`
    start, end = ranges[SOURCE_DISKS_SECTION]
    if not any(_entry_basename(l) == lowered for l in lines[start + 1 : end] if l.strip() and not l.strip().startswith(";")):
        lines.insert(_insertion_index(lines, start, end), f"{name} = 1")
    # [NvDriver_KMD_CopyFiles]: bare `<name>` (recompute ranges after insert).
    ranges = _section_ranges(lines)
    start, end = ranges[COPYFILES_SECTION]
    if not any(_entry_basename(l) == lowered for l in lines[start + 1 : end] if l.strip() and not l.strip().startswith(";")):
        lines.insert(_insertion_index(lines, start, end), name)

    # Registry multi-sz replacements (idempotent: same result on re-run).
    mode_by_lower = {k.lower(): v for k, v in REGISTRY_REPLACEMENTS.items()}
    out: List[str] = []
    for line in lines:
        match = REGISTRY_LINE_RE.match(line)
        if match:
            value = stem if mode_by_lower[match.group("key").lower()] == "stem" else name
            quoted = ",".join([f'"{value}"'] * 4)
            out.append(match.group("prefix") + quoted)
        else:
            out.append(line)
    return "\n".join(out) + "\n"


def rewrite_staged_inf(path, umd_name: str = DEFAULT_UMD_NAME) -> Dict[str, object]:
    """Rewrite a staged INF file in place and hygiene-validate it."""
    inf_path = Path(path)
    report: Dict[str, object] = {
        "path": str(inf_path),
        "umd_name": umd_name,
        "ok": False,
        "errors": [],
        "umd_allowlisted_clean_room_errors": [],
        "hygiene": None,
    }
    try:
        name = _validate_umd_name(umd_name)
        original = inf_path.read_text(encoding="utf-8-sig", errors="replace")
        staged = stage_umd_inf_text(original, name)
    except StageInfError as exc:
        report["errors"] = exc.errors
        return report
    except OSError as exc:
        report["errors"] = [f"cannot read staged INF: {exc}"]
        return report

    inf_path.write_text(staged, encoding="utf-8")
    report["umd_name"] = name

    raw = validate_inf(inf_path)
    by_check = raw.get("errors_by_check", {})
    clean_errors = list(by_check.get("clean_room", []))
    allowlisted = [e for e in clean_errors if name.lower() in e.lower()]
    other_clean = [e for e in clean_errors if name.lower() not in e.lower()]
    adjusted_checks = dict(raw.get("checks", {}))
    adjusted_checks["clean_room"] = not other_clean
    ok = all(adjusted_checks.values()) and not other_clean
    report["ok"] = bool(ok)
    report["umd_allowlisted_clean_room_errors"] = allowlisted
    report["hygiene"] = {
        "ok": bool(raw.get("ok")),
        "ok_with_umd_allowlist": bool(ok),
        "checks": adjusted_checks,
        "raw_checks": raw.get("checks", {}),
        "errors": raw.get("errors", []),
        "errors_by_check": by_check,
    }
    if not ok:
        report["errors"] = [
            e for e in raw.get("errors", []) if e not in allowlisted
        ] or list(raw.get("errors", []))
    return report


def _print_text_report(report: Dict[str, object]) -> None:
    status = "PASS" if report["ok"] else "FAIL"
    print(f"[{status}] staged INF {report['path']} (UMD: {report['umd_name']})")
    hygiene = report.get("hygiene")
    if hygiene:
        for name, passed in hygiene["checks"].items():
            mark = "PASS" if passed else "FAIL"
            print(f"  [{mark}] hygiene:{name}")
        for note in report.get("umd_allowlisted_clean_room_errors", []):
            print(f"  [ALLOWLISTED-UMD] clean_room: {note}")
    for error in report.get("errors", []):
        print(f"  - {error}")


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Rewrite a staged nvdriver_wddm.inf copy to include the clean-room UMD."
    )
    parser.add_argument("inf_path", help="path to the STAGED INF copy to rewrite in place")
    parser.add_argument("--umd-name", default=DEFAULT_UMD_NAME,
                        help=f"UMD file name (default: {DEFAULT_UMD_NAME})")
    parser.add_argument("--json", action="store_true", help="print JSON report")
    args = parser.parse_args(argv)

    inf_path = Path(args.inf_path)
    if not inf_path.is_file():
        report: Dict[str, object] = {
            "path": str(inf_path),
            "umd_name": args.umd_name,
            "ok": False,
            "errors": [f"staged INF not found: {inf_path}"],
            "umd_allowlisted_clean_room_errors": [],
            "hygiene": None,
        }
        if args.json:
            print(json.dumps(report, indent=2))
        else:
            _print_text_report(report)
        return 2

    report = rewrite_staged_inf(inf_path, args.umd_name)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        _print_text_report(report)
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
