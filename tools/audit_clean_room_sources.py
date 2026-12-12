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
- proprietary dump/tool paths: the Windows host path
  ``C:\\Users\\Eric\\nvdriver-ref``, any bare ``stock-windows`` /
  ``ghidra-projects|logs|scripts`` token, and any home-relative
  reference-tree join into ``nvdriver-ref/(stock-windows|ghidra-*|
  vbios|firmware-linux)`` (e.g. a ``join("nvdriver-ref/vbios/x.rom")``
  in a test). Open-source reference trees (``nvdriver-ref/
  open-gpu-kernel-modules``, ``linux-nouveau``, ``nvdriver``) are
  provenance citations and stay allowed.

The dump-path category is allowlisted through
``tools/clean_room_path_baseline.json``: one entry per (file, matched
path) pair with a one-line justification. The baseline is shrink-only
- an entry that no longer matches anything is reported as a
``stale_baseline_entry`` violation, and an unlisted path (including a
new path in a file that already has an allowlisted one) fails.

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
allowlisted_reference_paths, allowlisted_firmware_test_paths,
stale_baseline_entries, orphan_modules}``. ``ok`` is true only when
``violations`` is empty, every dump-path hit is backed by a current
baseline entry, no baseline entry is stale, and no orphan modules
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
BASELINE_REL = "tools/clean_room_path_baseline.json"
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
    # 1) the developer's Windows reference tree (either separator),
    r"[Cc]:[\\/]+Users[\\/]+Eric[\\/]+nvdriver-ref(?:[\\/][^\s\"'`()]*)?" 
    # 2) a home-relative join into a proprietary reference sub-tree; open
    #    source trees (open-gpu-kernel-modules, linux-nouveau, nvdriver)
    #    are provenance citations and deliberately not matched here.
    r"|(?:~[\\/])?nvdriver-ref[\\/]+"
    r"(?:stock-windows|ghidra-[A-Za-z0-9_.-]*|vbios|firmware-linux)"
    r"(?:[\\/][^\s\"'`()]*)?"
    # 3) bare dump/tool tokens, with or without the tree prefix.
    r"|stock-windows|ghidra-(?:projects|logs|scripts)"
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


def load_path_baseline(root: Path) -> List[Dict[str, object]]:
    """Baseline dump-path entries ``{file, match, justification}``."""
    path = root / BASELINE_REL
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return []
    entries = data.get("entries", []) if isinstance(data, dict) else []
    loaded: List[Dict[str, object]] = []
    for entry in entries:
        if not isinstance(entry, dict):
            continue
        file_rel = str(entry.get("file", "")).strip()
        match = str(entry.get("match", "")).strip()
        if not file_rel or not match:
            continue
        loaded.append(
            {
                "file": file_rel,
                "match": match,
                "justification": str(entry.get("justification", "")).strip(),
            }
        )
    return loaded


def scan_file(
    root: Path, path: Path, baseline: Optional[List[Dict[str, object]]] = None
) -> tuple[List[Dict[str, object]], List[Dict[str, object]]]:
    """Return (violations, allowlisted) for one source file."""
    rel = path.relative_to(root).as_posix()
    allowed_keys = {
        (str(entry["file"]), str(entry["match"])) for entry in (baseline or [])
    }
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
            matched = match.group(0)
            entry = {
                "file": rel, "line": line_no, "kind": "proprietary_path",
                "pattern": matched, "match": matched, "text": text140,
            }
            if (rel, matched) in allowed_keys:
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
    baseline = load_path_baseline(base)
    violations: List[Dict[str, object]] = []
    allowlisted: List[Dict[str, object]] = []
    for path in files:
        file_violations, file_allowlisted = scan_file(base, path, baseline)
        violations.extend(file_violations)
        allowlisted.extend(file_allowlisted)
    violations.sort(key=lambda v: (str(v["file"]), int(v["line"]), str(v["kind"])))
    allowlisted.sort(key=lambda v: (str(v["file"]), int(v["line"])))
    used = {(str(a["file"]), str(a["match"])) for a in allowlisted}
    stale = [entry for entry in baseline if (str(entry["file"]), str(entry["match"])) not in used]
    orphans = find_orphan_modules(base)
    return {
        "ok": not violations and not stale and not orphans,
        "root": str(base),
        "totals": {
            "files_scanned": len(files),
            "violations": len(violations),
            "allowlisted": len(allowlisted),
            "stale_baseline_entries": len(stale),
            "orphan_modules": len(orphans),
        },
        "violations": violations,
        "allowlisted_reference_paths": allowlisted,
        # Deprecated alias kept for older scorecards; same list.
        "allowlisted_firmware_test_paths": allowlisted,
        "stale_baseline_entries": stale,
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
            f"stale_baseline={totals['stale_baseline_entries']} "
            f"orphans={totals['orphan_modules']}"
        )
        for entry in report["violations"]:
            print(
                f"  [VIOLATION] {entry['file']}:{entry['line']} "
                f"[{entry['kind']}] {entry['pattern']}: {entry['text']}"
            )
        for entry in report["allowlisted_reference_paths"]:
            print(
                f"  [ALLOWLISTED] {entry['file']}:{entry['line']} "
                f"{entry['pattern']}"
            )
        for entry in report["stale_baseline_entries"]:
            print(
                f"  [STALE] {entry['file']} {entry['match']} "
                f"(no current hit; prune {BASELINE_REL})"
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
