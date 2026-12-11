#!/usr/bin/env python3
"""Clean-room source audit + orphan Rust module gate (stdlib only).

Scans source files under ``src/``, ``kernel-wddm/``, ``umd/``,
``apps/`` and ``tools/`` for anything that would break the clean-room
rule (zero proprietary NVIDIA code anywhere in the repo):

- proprietary copyright/confidentiality strings: ``NVIDIA Corporation``
  unless the same line carries MIT/GPL dual-license context, and
  ``PROPRIETARY AND CONFIDENTIAL``;
- decompiler/disassembly artifacts: ``__int64``, ``__fastcall``,
  ``FUN_<hex>``, ``LAB_<hex>``, ``DAT_<hex>``;
- proprietary dump/tool paths: ``stock-windows``, ``ghidra-projects``,
  ``ghidra-logs``, ``ghidra-scripts``, and the exact host path
  ``C:\\Users\\Eric\\nvdriver-ref`` (either separator).

The dump-path category has one explicit, tight, path-pinned
allowlist: the pre-existing optional host-dev firmware ELF tests in
``src/nvidia/src/gpu/gsp_image.rs`` and
``src/nvidia/src/gpu/gsp_transport.rs`` may reference the developer's
local firmware extraction. Every such hit is reported transparently
as ``allowlisted_firmware_test_paths``; the same string anywhere
else is a violation. The allowlist covers only the dump-path
category in only those two files — proprietary strings or
decompiler artifacts in them would still fail.

Excluded from the scan: this tool itself, ``tools/audit_docs_metadata.py``
(its clean-room regexes necessarily name the patterns), and
``tests/parity/`` (synthetic fixtures), plus VCS/build output trees
(``.git``, ``target``).

Also detects orphan ``.rs`` files directly under
``src/nvidia/src/gpu/`` and ``src/nvidia/src/gpu/display/`` that no
``mod <name>;`` declares in ``gpu.rs`` / ``display/mod.rs``
(``tests.rs`` companions are excepted). Declared-but-missing modules
are the compiler's problem, not this gate's.

Usage:
    python3 tools/audit_clean_room_sources.py [--root <dir>] [--json]
        [--strict]

``--json`` prints ``{ok, root, totals, violations,
allowlisted_firmware_test_paths, orphan_modules}``. ``ok`` is true
only when ``violations`` is empty, every allowlisted path is
confined to the pinned firmware test files, and no orphan modules
exist. Exit 0 always, except ``--strict`` exits 1 when not ok.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional, Set

REPO_ROOT = Path(__file__).resolve().parent.parent

SCAN_DIRS = ("src", "kernel-wddm", "umd", "apps", "tools")
SOURCE_EXTENSIONS = {
    ".rs", ".py", ".toml", ".c", ".h", ".cpp", ".hpp", ".cc", ".cxx",
    ".ps1", ".sh", ".bat", ".inf",
}
EXCLUDED_FILES = {
    "tools/audit_clean_room_sources.py",
    "tools/audit_docs_metadata.py",
}
EXCLUDED_DIRS = {".git", "target", "tests/parity"}
ALLOWLISTED_FIRMWARE_TEST_FILES = {
    "src/nvidia/src/gpu/gsp_image.rs",
    "src/nvidia/src/gpu/gsp_transport.rs",
}
GPU_DECLARER = "src/nvidia/src/gpu.rs"
DISPLAY_DECLARER = "src/nvidia/src/gpu/display/mod.rs"
GPU_DIR = Path("src/nvidia/src/gpu")
DISPLAY_DIR = Path("src/nvidia/src/gpu/display")

PROPRIETARY_STRING_RE = re.compile(r"PROPRIETARY AND CONFIDENTIAL")
NVIDIA_CORP_RE = re.compile(r"NVIDIA Corporation")
LICENSE_CONTEXT_RE = re.compile(r"(?i)\b(MIT|GPL)\b")
DECOMPILER_RE = re.compile(
    r"__int64|__fastcall|\bFUN_[0-9a-fA-F]{6,}|\bLAB_[0-9a-fA-F]{6,}|\bDAT_[0-9a-fA-F]{6,}"
)
DUMP_PATH_RE = re.compile(
    r"stock-windows|ghidra-projects|ghidra-logs|ghidra-scripts|"
    r"[Cc]:[\\/]+Users[\\/]+Eric[\\/]+nvdriver-ref"
)
MOD_DECL_RE = re.compile(
    r"(?m)^\s*(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+([A-Za-z0-9_]+)\s*;"
)
MAX_TEXT_CHARS = 140


def iter_source_files(root: Path) -> List[Path]:
    """Sorted scannable source files under the scan dirs."""
    files: List[Path] = []
    for rel_dir in SCAN_DIRS:
        base = root / rel_dir
        if not base.is_dir():
            continue
        for path in sorted(base.rglob("*")):
            if not path.is_file() or path.suffix not in SOURCE_EXTENSIONS:
                continue
            rel = path.relative_to(root).as_posix()
            parts = Path(rel).parts
            if any(part in EXCLUDED_DIRS for part in parts):
                continue
            if rel.startswith("tests/parity/"):
                continue
            if rel in EXCLUDED_FILES:
                continue
            files.append(path)
    return files


def scan_file(root: Path, path: Path) -> tuple[List[Dict[str, object]], List[Dict[str, object]]]:
    """Return (violations, allowlisted) for one source file."""
    rel = path.relative_to(root).as_posix()
    allowlisted_here = rel in ALLOWLISTED_FIRMWARE_TEST_FILES
    violations: List[Dict[str, object]] = []
    allowlisted: List[Dict[str, object]] = []
    text = path.read_text(encoding="utf-8", errors="replace")
    for line_no, line in enumerate(text.splitlines(), start=1):
        text140 = line.strip()[:MAX_TEXT_CHARS]
        if PROPRIETARY_STRING_RE.search(line):
            violations.append(
                {"file": rel, "line": line_no, "kind": "proprietary_string",
                 "pattern": "PROPRIETARY AND CONFIDENTIAL", "text": text140}
            )
        if NVIDIA_CORP_RE.search(line) and not LICENSE_CONTEXT_RE.search(line):
            violations.append(
                {"file": rel, "line": line_no, "kind": "proprietary_string",
                 "pattern": "NVIDIA Corporation", "text": text140}
            )
        match = DECOMPILER_RE.search(line)
        if match:
            violations.append(
                {"file": rel, "line": line_no, "kind": "decompiler_artifact",
                 "pattern": match.group(0), "text": text140}
            )
        match = DUMP_PATH_RE.search(line)
        if match:
            entry = {
                "file": rel, "line": line_no, "kind": "proprietary_path",
                "pattern": match.group(0), "text": text140,
            }
            if allowlisted_here:
                allowlisted.append(entry)
            else:
                violations.append(entry)
    return violations, allowlisted


def declared_modules(declarer: Path) -> Set[str]:
    """Module names declared by ``mod <name>;`` in one Rust file."""
    if not declarer.is_file():
        return set()
    text = declarer.read_text(encoding="utf-8", errors="replace")
    return set(MOD_DECL_RE.findall(text))


def find_orphan_modules(root: Path) -> List[Dict[str, object]]:
    """Undeclared ``.rs`` files directly under gpu/ and gpu/display/."""
    orphans: List[Dict[str, object]] = []
    checks = (
        (GPU_DIR, declared_modules(root / GPU_DECLARER), GPU_DECLARER),
        (DISPLAY_DIR, declared_modules(root / DISPLAY_DECLARER), DISPLAY_DECLARER),
    )
    for rel_dir, declared, declarer_rel in checks:
        base = root / rel_dir
        if not base.is_dir():
            continue
        for path in sorted(base.glob("*.rs")):
            if path.name in ("mod.rs", "tests.rs"):
                continue
            if path.stem not in declared:
                orphans.append(
                    {
                        "file": path.relative_to(root).as_posix(),
                        "module": path.stem,
                        "declared_in": declarer_rel,
                    }
                )
    return orphans


def audit_clean_room_sources(root: Optional[Path] = None) -> Dict[str, object]:
    """Scan ``root`` (default: repo root) and build the audit report."""
    base = (root or REPO_ROOT).resolve()
    files = iter_source_files(base)
    violations: List[Dict[str, object]] = []
    allowlisted: List[Dict[str, object]] = []
    for path in files:
        file_violations, file_allowlisted = scan_file(base, path)
        violations.extend(file_violations)
        allowlisted.extend(file_allowlisted)
    violations.sort(key=lambda v: (str(v["file"]), int(v["line"]), str(v["kind"])))
    allowlisted.sort(key=lambda v: (str(v["file"]), int(v["line"])))
    orphans = find_orphan_modules(base)
    confined = all(
        str(a["file"]) in ALLOWLISTED_FIRMWARE_TEST_FILES for a in allowlisted
    )
    return {
        "ok": not violations and confined and not orphans,
        "root": str(base),
        "totals": {
            "files_scanned": len(files),
            "violations": len(violations),
            "allowlisted": len(allowlisted),
            "orphan_modules": len(orphans),
        },
        "violations": violations,
        "allowlisted_firmware_test_paths": allowlisted,
        "orphan_modules": orphans,
    }


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=REPO_ROOT)
    parser.add_argument("--json", action="store_true", help="print the JSON report")
    parser.add_argument(
        "--strict",
        action="store_true",
        help="exit 1 when any violation or orphan module exists",
    )
    args = parser.parse_args(argv)
    report = audit_clean_room_sources(args.root)
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        totals = report["totals"]
        verdict = "PASS" if report["ok"] else "FAIL"
        print(
            f"[{verdict}] clean-room sources: files={totals['files_scanned']} "
            f"violations={totals['violations']} "
            f"allowlisted={totals['allowlisted']} "
            f"orphans={totals['orphan_modules']}"
        )
        for entry in report["violations"]:
            print(
                f"  [VIOLATION] {entry['file']}:{entry['line']} "
                f"[{entry['kind']}] {entry['pattern']}: {entry['text']}"
            )
        for entry in report["allowlisted_firmware_test_paths"]:
            print(
                f"  [ALLOWLISTED] {entry['file']}:{entry['line']} "
                f"{entry['pattern']}"
            )
        for entry in report["orphan_modules"]:
            print(
                f"  [ORPHAN] {entry['file']} (not declared in "
                f"{entry['declared_in']})"
            )
    if args.strict and not report["ok"]:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
