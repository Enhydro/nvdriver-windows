#!/usr/bin/env python3
"""Staged-INF rewriter for the clean-room UMD (`nvdriver_umd64.dll`).

Rewrites a *staged copy* of ``nvdriver_wddm.inf`` in place (never call
this on the tracked template in ``packaging/inf/``):

- Adds ``<umd-name> = 1`` under ``[SourceDisksFiles]`` (idempotent).
- Adds ``<umd-name>`` under a new ``[NvDriver_UMD_CopyFiles]`` section
  with ``NvDriver_UMD_CopyFiles = 11`` (DIRID 11 = System32) in
  ``[DestinationDirs]``, so the loader's bare-name
  ``LoadLibraryExW("<umd-name>")`` finds the UMD in System32 — not
  only in DriverStore (DIRID 13, kept for the KMD). The install
  section's ``CopyFiles`` then references both copy sections, and
  the UMD basename never appears in ``[NvDriver_KMD_CopyFiles]``
  (a UMD entry left there by the previous stager is migrated out).
- Replaces the ``InstalledDisplayDrivers`` registry value with
  ``"<stem>","<stem>","<stem>","<stem>"`` and ``UserModeDriverName``
  with ``"<umd-name>",...`` (4-slot multi-sz form), where the stem is
  the UMD file name without its extension. The tracked template
  registers no UMD (F1 safe subset), so either/both keys are
  inserted into the ``AddReg`` section when absent; a missing
  ``AddReg`` section is still an error.

The rewritten file is then validated with both the raw
``check_inf_hygiene.validate_inf`` and the offline Windows INF lint
``check_inf_lint.validate_inf``. Exit is 0 only when every hygiene
check and every lint group passes exactly as reported: the hygiene
gate allowlists this project's own ``nvdriver_umd64.dll`` (alongside
``nvdriver_wddm.sys``), so the default UMD name passes clean-room
directly, while any disallowed ``nv*.dll``/``nv*.sys`` name still
fails. Missing required sections/keys fail before anything is
written.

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

from check_inf_hygiene import validate_inf as validate_inf_hygiene  # noqa: E402
from check_inf_lint import validate_inf as validate_inf_lint  # noqa: E402

DEFAULT_UMD_NAME = "nvdriver_umd64.dll"
SOURCE_DISKS_SECTION = "sourcedisksfiles"
COPYFILES_SECTION = "nvdriver_kmd_copyfiles"
UMD_COPYFILES_DISPLAY = "NvDriver_UMD_CopyFiles"
UMD_COPYFILES_SECTION = "nvdriver_umd_copyfiles"
DESTINATION_DIRS_SECTION = "destinationdirs"
COPYFILES_DIRECTIVE_RE = re.compile(r"^(\s*CopyFiles\s*=\s*)(.*)$", re.IGNORECASE)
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
    for section in (SOURCE_DISKS_SECTION, COPYFILES_SECTION, DESTINATION_DIRS_SECTION):
        if section not in ranges:
            errors.append(f"missing required section [{section}]")
    if not any(
        COPYFILES_DIRECTIVE_RE.match(line)
        for line in lines
        if not line.strip().startswith(";")
    ):
        errors.append("missing required CopyFiles directive in install section")
    registry_found = {key: 0 for key in REGISTRY_REPLACEMENTS}
    for line in lines:
        match = REGISTRY_LINE_RE.match(line)
        if match:
            for key in REGISTRY_REPLACEMENTS:
                if match.group("key").lower() == key.lower():
                    registry_found[key] += 1
    def addreg_section_name(current_lines: List[str]) -> Optional[str]:
        """Lower-cased name of the DDInstall AddReg-target section present.

        Only the ``AddReg`` directive inside ``[NvDriver_WDDM_Install]``
        counts (the ``.HW`` MSI section is a different AddReg target);
        fall back to the conventional section name.
        """
        current_ranges = _section_ranges(current_lines)
        install = current_ranges.get("nvdriver_wddm_install")
        if install is not None:
            i_start, i_end = install
            for line in current_lines[i_start:i_end]:
                if line.strip().startswith(";"):
                    continue
                match = re.match(
                    r"\s*AddReg\s*=\s*([^\s;,]+)", line, re.IGNORECASE
                )
                if match and match.group(1).lower() in current_ranges:
                    return match.group(1).lower()
                if match:
                    return None
        if "nvdriver_wddm_addreg" in current_ranges:
            return "nvdriver_wddm_addreg"
        return None

    missing_registry_keys = [
        key for key, count in registry_found.items() if count == 0
    ]
    if missing_registry_keys and addreg_section_name(lines) is None:
        errors.append(
            "missing required AddReg section for registry key(s) "
            + ", ".join(missing_registry_keys)
        )
    if errors:
        raise StageInfError(errors)

    lowered = name.lower()

    def section_has_entry(section: str) -> bool:
        s, e = _section_ranges(lines)[section]
        return any(
            _entry_basename(l) == lowered
            for l in lines[s + 1 : e]
            if l.strip() and not l.strip().startswith(";")
        )

    # [SourceDisksFiles]: `<name> = 1`
    start, end = ranges[SOURCE_DISKS_SECTION]
    if not any(_entry_basename(l) == lowered for l in lines[start + 1 : end] if l.strip() and not l.strip().startswith(";")):
        lines.insert(_insertion_index(lines, start, end), f"{name} = 1")

    # [NvDriver_KMD_CopyFiles]: the UMD must NOT live here (it would
    # land in DriverStore via DefaultDestDir=13, invisible to the
    # loader's bare-name System32 search). Drop any UMD entry left
    # by the previous stager; the KMD entries stay untouched.
    ranges = _section_ranges(lines)
    start, end = ranges[COPYFILES_SECTION]
    lines = [
        line
        for idx, line in enumerate(lines)
        if not (
            start < idx < end
            and line.strip()
            and not line.strip().startswith(";")
            and _entry_basename(line) == lowered
        )
    ]

    # [NvDriver_UMD_CopyFiles]: create right after the KMD section
    # (or add the bare entry when the section already exists).
    ranges = _section_ranges(lines)
    if UMD_COPYFILES_SECTION not in ranges:
        k_start, k_end = ranges[COPYFILES_SECTION]
        insert_at = _insertion_index(lines, k_start, k_end)
        lines[insert_at:insert_at] = ["", f"[{UMD_COPYFILES_DISPLAY}]", name]
    elif not section_has_entry(UMD_COPYFILES_SECTION):
        start, end = _section_ranges(lines)[UMD_COPYFILES_SECTION]
        lines.insert(_insertion_index(lines, start, end), name)

    # [DestinationDirs]: `NvDriver_UMD_CopyFiles = 11` (DIRID 11 =
    # System32); DefaultDestDir stays 13 for the KMD.
    ranges = _section_ranges(lines)
    start, end = ranges[DESTINATION_DIRS_SECTION]
    dest_idx = None
    for idx in range(start + 1, end):
        stripped = lines[idx].strip()
        if stripped and not stripped.startswith(";") and "=" in stripped:
            if stripped.split("=", 1)[0].strip().lower() == UMD_COPYFILES_SECTION:
                dest_idx = idx
                break
    if dest_idx is None:
        lines.insert(
            _insertion_index(lines, start, end),
            f"{UMD_COPYFILES_DISPLAY} = 11",
        )
    elif lines[dest_idx].strip().lower() != "nvdriver_umd_copyfiles = 11":
        lines[dest_idx] = f"{UMD_COPYFILES_DISPLAY} = 11"

    # Install-section CopyFiles directive: reference both copy
    # sections exactly once (KMD first, UMD second).
    for idx, line in enumerate(lines):
        if line.strip().startswith(";"):
            continue
        directive = COPYFILES_DIRECTIVE_RE.match(line)
        if not directive:
            continue
        tokens: List[str] = []
        seen = set()
        for token in (t.strip() for t in directive.group(2).split(",")):
            if token and token.lower() not in seen:
                seen.add(token.lower())
                tokens.append(token)
        kmd_display = "NvDriver_KMD_CopyFiles"
        if kmd_display.lower() not in seen:
            tokens.insert(0, kmd_display)
            seen.add(kmd_display.lower())
        if UMD_COPYFILES_SECTION not in seen:
            tokens.append(UMD_COPYFILES_DISPLAY)
        lines[idx] = directive.group(1) + ", ".join(tokens)
        break

    # Registry keys absent from the no-UMD tracked template are
    # inserted into the AddReg section (package-time decision, F1);
    # present keys are replaced in place below.
    if missing_registry_keys:
        section = addreg_section_name(lines)
        if section is None:  # validated above; nothing written yet
            raise StageInfError(
                ["missing required AddReg section for registry key(s) "
                 + ", ".join(missing_registry_keys)]
            )
        ranges_now = _section_ranges(lines)
        a_start, a_end = ranges_now[section]
        insert_at = _insertion_index(lines, a_start, a_end)
        inserted = []
        for key in REGISTRY_REPLACEMENTS:
            if key not in missing_registry_keys:
                continue
            value = stem if REGISTRY_REPLACEMENTS[key] == "stem" else name
            quoted = ",".join([f'"{value}"'] * 4)
            inserted.append(f"HKR,, {key}, 0x00010002, {quoted}")
        lines[insert_at:insert_at] = inserted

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
        "lint": None,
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

    # Raw hygiene validation, exactly as `check_inf_hygiene` reports it:
    # the gate allowlists `nvdriver_umd64.dll` itself, so the default
    # name passes cleanly with zero filtering here, and any disallowed
    # nv*.dll/nv*.sys name fails strictly.
    raw = validate_inf_hygiene(inf_path)
    lint = validate_inf_lint(inf_path)
    report["hygiene"] = raw
    report["lint"] = lint
    report["ok"] = bool(raw.get("ok")) and bool(lint.get("ok"))
    if not report["ok"]:
        errors = list(raw.get("errors", []))
        if not lint.get("ok"):
            errors.extend(lint.get("errors", []))
        report["errors"] = errors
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
    lint = report.get("lint")
    if lint:
        for name, passed in lint["checks"].items():
            mark = "PASS" if passed else "FAIL"
            print(f"  [{mark}] lint:{name}")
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
            "lint": None,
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
