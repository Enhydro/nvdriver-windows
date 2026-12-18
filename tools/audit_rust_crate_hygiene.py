#!/usr/bin/env python3
"""Rust crate hygiene gate (stdlib only, read-only).

Mechanically verifies the crate-level hygiene rules for the three
pure-Rust driver crates and the two user-mode manifests:

- ``src/common/abi/src/lib.rs`` and ``src/nvidia/src/lib.rs`` keep
  ``#![no_std]`` and ``#![forbid(unsafe_code)]``, and their whole
  ``src/**`` trees have zero non-test ``std::`` paths, zero
  ``extern crate alloc`` / ``alloc::`` usage, and zero ``unsafe``
  outside ``#[cfg(test)]`` code (``unsafe`` in comments/strings does
  not count; ``tests.rs`` companion files and ``tests/*.rs`` chunks
  under the crate ``src`` tree are test-only by construction and are
  scanned as test code).
- ``kernel-wddm/src/lib.rs`` keeps ``#![no_std]``, and the whole
  ``kernel-wddm/src/**`` tree has zero ``extern crate alloc`` /
  ``extern crate std`` and zero ``std::`` paths outside
  ``#[cfg(test)]`` code. (``unsafe`` is expected at the WDK FFI
  boundary there and is not gated by this audit.)
- ``umd/nvdriver-umd/Cargo.toml`` and ``apps/nvdriver-cpl/Cargo.toml``
  declare zero external-crate dependencies: every entry in
  ``[dependencies]`` (and dev/build tables when present) must be
  path-only (a ``path`` key and nothing else — no version, git, or
  registry spec).

Test-code spans are located with the same ``#[cfg(...)]`` brace
tracking as ``tools/audit_model_wiring.py``; comments and string
literals are blanked with the same stripper before matching.

Usage:
    python3 tools/audit_rust_crate_hygiene.py [--root <dir>] [--json]
        [--strict]

``--json`` prints ``{ok, root, totals, crates, violations,
manifests}``. Exit 0 always, except ``--strict`` exits 1 when any
violation exists.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional

try:
    import tomllib
except ModuleNotFoundError:  # pragma: no cover - Python < 3.11 fallback
    tomllib = None  # type: ignore[assignment]

REPO_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(Path(__file__).resolve().parent))

import audit_model_wiring  # noqa: E402
from refactor2_logical_sources import is_r2_portion, read_text_for  # noqa: E402
from source_pin_registry import load_registry  # noqa: E402

ABI_SRC = Path("src/common/abi/src")
NVIDIA_SRC = Path("src/nvidia/src")
KMD_SRC = Path("kernel-wddm/src")
MANIFESTS = (
    "umd/nvdriver-umd/Cargo.toml",
    "apps/nvdriver-cpl/Cargo.toml",
)
DEP_TABLES = ("dependencies", "dev-dependencies", "build-dependencies")

NO_STD_RE = re.compile(r"#\s*!\s*\[\s*no_std\b")
FORBID_UNSAFE_RE = re.compile(r"#\s*!\s*\[\s*forbid\s*\(\s*unsafe_code\s*\)")
STD_PATH_RE = re.compile(r"\bstd::")
UNSAFE_RE = re.compile(r"\bunsafe\b")
EXTERN_ALLOC_RE = re.compile(r"\bextern\s+crate\s+alloc\b")
EXTERN_STD_RE = re.compile(r"\bextern\s+crate\s+std\b")
ALLOC_PATH_RE = re.compile(r"(?<![A-Za-z0-9_:])alloc::")
MAX_TEXT_CHARS = 140


def _violation(rel: str, line_no: int, kind: str, line: str, pattern: str) -> Dict[str, object]:
    return {
        "file": rel,
        "line": line_no,
        "kind": kind,
        "pattern": pattern,
        "text": line.strip()[:MAX_TEXT_CHARS],
    }


def scan_rust_file(
    root: Path,
    path: Path,
    *,
    gate_unsafe: bool,
    gate_alloc: bool,
    raw: Optional[str] = None,
) -> List[Dict[str, object]]:
    """Flag std/alloc/unsafe hits outside #[cfg(test)] code in one file."""
    rel = path.relative_to(root).as_posix()
    rel_parts = path.relative_to(root).parts
    if raw is None:
        raw = path.read_text(encoding="utf-8", errors="replace")
    if path.name == "tests.rs" or "tests" in rel_parts[:-1]:
        return []  # test-only by construction (included #[cfg(test)] / tests/ chunk)
    cleaned = audit_model_wiring.strip_comments_and_strings(raw)
    spans = audit_model_wiring.cfg_block_spans(cleaned)
    raw_lines = raw.splitlines()
    violations: List[Dict[str, object]] = []
    offset = 0
    for line_no, line in enumerate(cleaned.splitlines(keepends=True), start=1):
        if not audit_model_wiring._in_spans(offset, spans, True):
            text_line = raw_lines[line_no - 1] if line_no - 1 < len(raw_lines) else line
            if STD_PATH_RE.search(line) or EXTERN_STD_RE.search(line):
                violations.append(
                    _violation(rel, line_no, "std_usage", text_line, "std::")
                )
            if gate_alloc and (
                EXTERN_ALLOC_RE.search(line) or ALLOC_PATH_RE.search(line)
            ):
                violations.append(
                    _violation(rel, line_no, "alloc_usage", text_line, "alloc")
                )
            if gate_unsafe and UNSAFE_RE.search(line):
                violations.append(
                    _violation(rel, line_no, "unsafe_usage", text_line, "unsafe")
                )
        offset += len(line)
    return violations


def check_crate_root(
    root: Path,
    rel: str,
    *,
    require_forbid: bool,
) -> Dict[str, object]:
    """Verify #![no_std] (and optionally forbid) on one crate root."""
    path = root / rel
    violations: List[Dict[str, object]] = []
    has_no_std = has_forbid = False
    if not path.is_file():
        violations.append(
            {"file": rel, "line": 0, "kind": "missing_crate_root",
             "pattern": rel, "text": "crate root file missing"}
        )
    else:
        raw = path.read_text(encoding="utf-8", errors="replace")
        cleaned = audit_model_wiring.strip_comments_and_strings(raw)
        has_no_std = NO_STD_RE.search(cleaned) is not None
        has_forbid = FORBID_UNSAFE_RE.search(cleaned) is not None
        if not has_no_std:
            violations.append(
                {"file": rel, "line": 0, "kind": "missing_no_std",
                 "pattern": "#![no_std]", "text": "crate root lacks #![no_std]"}
            )
        if require_forbid and not has_forbid:
            violations.append(
                {"file": rel, "line": 0, "kind": "missing_forbid_unsafe_code",
                 "pattern": "#![forbid(unsafe_code)]",
                 "text": "crate root lacks #![forbid(unsafe_code)]"}
            )
    return {
        "file": rel,
        "no_std": has_no_std,
        "forbid_unsafe_code": has_forbid,
        "require_forbid": require_forbid,
        "ok": not violations,
        "violations": violations,
    }


def check_manifest(root: Path, rel: str) -> Dict[str, object]:
    """Verify one Cargo.toml declares only path-only dependencies."""
    path = root / rel
    violations: List[Dict[str, object]] = []
    deps: Dict[str, str] = {}
    if not path.is_file():
        violations.append(
            {"file": rel, "line": 0, "kind": "missing_manifest",
             "pattern": rel, "text": "manifest file missing"}
        )
        return {"file": rel, "dependencies": deps, "ok": False,
                "violations": violations}
    if tomllib is None:
        violations.append(
            {"file": rel, "line": 0, "kind": "manifest_unparseable",
             "pattern": "tomllib unavailable", "text": "Python < 3.11 without tomllib"}
        )
        return {"file": rel, "dependencies": deps, "ok": False,
                "violations": violations}
    try:
        data = tomllib.loads(path.read_text(encoding="utf-8", errors="replace"))
    except Exception as exc:  # tomllib.TOMLDecodeError and friends
        violations.append(
            {"file": rel, "line": 0, "kind": "manifest_unparseable",
             "pattern": "toml", "text": str(exc)[:MAX_TEXT_CHARS]}
        )
        return {"file": rel, "dependencies": deps, "ok": False,
                "violations": violations}
    for table in DEP_TABLES:
        entries = data.get(table, {})
        if not isinstance(entries, dict):
            continue
        for name, spec in sorted(entries.items()):
            deps[f"{table}:{name}"] = repr(spec)[:MAX_TEXT_CHARS]
            if isinstance(spec, dict) and set(spec) == {"path"}:
                continue
            violations.append(
                {"file": rel, "line": 0, "kind": "external_dependency",
                 "pattern": f"{table}:{name}",
                 "text": f"dependency must be path-only, got {spec!r}"[:MAX_TEXT_CHARS]}
            )
    return {
        "file": rel,
        "dependencies": deps,
        "ok": not violations,
        "violations": violations,
    }


def audit_rust_crate_hygiene(root: Optional[Path] = None) -> Dict[str, object]:
    """Run the crate hygiene gate under ``root`` (default: repo root)."""
    base = (root or REPO_ROOT).resolve()
    crates = [
        check_crate_root(base, "src/common/abi/src/lib.rs", require_forbid=True),
        check_crate_root(base, "src/nvidia/src/lib.rs", require_forbid=True),
        check_crate_root(base, "kernel-wddm/src/lib.rs", require_forbid=False),
    ]
    violations: List[Dict[str, object]] = []
    for crate in crates:
        violations.extend(crate["violations"])
    files_scanned = 0
    # abi/nvidia: gate std + alloc + unsafe. kernel-wddm: gate std +
    # alloc only (unsafe is expected at the WDK FFI boundary).
    for src_dir, gate_unsafe, gate_alloc in (
        (ABI_SRC, True, True),
        (NVIDIA_SRC, True, True),
        (KMD_SRC, False, True),
    ):
        if not (base / src_dir).is_dir():
            continue
        registry = load_registry(base) if src_dir == KMD_SRC else None
        for path in sorted((base / src_dir).rglob("*.rs")):
            rel = path.relative_to(base).as_posix()
            if registry is not None and is_r2_portion(registry, rel):
                continue
            files_scanned += 1
            raw = (
                read_text_for(registry, base, path, errors="replace")
                if registry is not None
                else path.read_text(encoding="utf-8", errors="replace")
            )
            violations.extend(
                scan_rust_file(
                    base,
                    path,
                    gate_unsafe=gate_unsafe,
                    gate_alloc=gate_alloc,
                    raw=raw,
                )
            )
    manifests = [check_manifest(base, rel) for rel in MANIFESTS]
    for manifest in manifests:
        violations.extend(manifest["violations"])
    violations.sort(
        key=lambda v: (str(v["file"]), int(v["line"]), str(v["kind"]))
    )
    return {
        "ok": not violations,
        "root": str(base),
        "totals": {
            "crates_checked": len(crates),
            "files_scanned": files_scanned,
            "manifests_checked": len(manifests),
            "violations": len(violations),
        },
        "crates": crates,
        "violations": violations,
        "manifests": manifests,
    }


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=REPO_ROOT)
    parser.add_argument("--json", action="store_true", help="print the JSON report")
    parser.add_argument(
        "--strict",
        action="store_true",
        help="exit 1 when any violation exists",
    )
    args = parser.parse_args(argv)
    report = audit_rust_crate_hygiene(args.root)
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        totals = report["totals"]
        verdict = "PASS" if report["ok"] else "FAIL"
        print(
            f"[{verdict}] rust crate hygiene: crates={totals['crates_checked']} "
            f"files={totals['files_scanned']} "
            f"manifests={totals['manifests_checked']} "
            f"violations={totals['violations']}"
        )
        for entry in report["violations"]:
            print(
                f"  [VIOLATION] {entry['file']}:{entry['line']} "
                f"[{entry['kind']}] {entry['pattern']}: {entry['text']}"
            )
    if args.strict and not report["ok"]:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
