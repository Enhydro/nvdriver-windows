#!/usr/bin/env python3
"""Pure-Rust repository invariant gate.

Enforces, stdlib-only (``tomllib``/``pathlib``/``re``):

- Zero C/C++ source/header files (``.c``, ``.cc``, ``.cpp``, ``.cxx``,
  ``.h``, ``.hpp``, ``.hxx``) under ``src/``, ``kernel-wddm/``,
  ``apps/``, and (if present) ``umd/``, skipping ``target/``,
  ``.git/``, and ``__pycache__/``.
- Crate-root attributes: ``src/common/abi/src/lib.rs`` and
  ``src/nvidia/src/lib.rs`` carry ``#![no_std]`` and
  ``#![forbid(unsafe_code)]``; ``kernel-wddm/src/lib.rs`` carries
  ``#![no_std]`` (its internals are not inspected beyond this).
- ``kernel-wddm/Cargo.toml`` sets ``[profile.release] panic = "abort"``.

Usage:
    python3 tools/check_pure_rust_invariants.py [--root <dir>] [--json]

Exit 0 on pass, 1 on violations. Standard library only.
"""

from __future__ import annotations

import argparse
import json
import re
import tomllib
from pathlib import Path
from typing import Dict, List, Optional

REPO_ROOT = Path(__file__).resolve().parent.parent
SCAN_DIRS = ("src", "kernel-wddm", "apps", "umd")
SKIP_DIR_NAMES = {".git", "target", "__pycache__"}
C_CPP_EXTENSIONS = {".c", ".cc", ".cpp", ".cxx", ".h", ".hpp", ".hxx"}

LIB_REQUIREMENTS = {
    "src/common/abi/src/lib.rs": ("no_std", "forbid(unsafe_code)"),
    "src/nvidia/src/lib.rs": ("no_std", "forbid(unsafe_code)"),
    "kernel-wddm/src/lib.rs": ("no_std",),
}
KERNEL_MANIFEST = "kernel-wddm/Cargo.toml"


def find_c_cpp_files(root: Path) -> List[str]:
    """Repo-relative posix paths of C/C++ files in the scan dirs."""
    found: List[str] = []
    for dirname in SCAN_DIRS:
        base = Path(root) / dirname
        if not base.is_dir():
            continue
        for path in sorted(base.rglob("*")):
            if not path.is_file():
                continue
            if any(part in SKIP_DIR_NAMES for part in path.parts):
                continue
            if path.suffix.lower() in C_CPP_EXTENSIONS:
                found.append(path.relative_to(Path(root)).as_posix())
    return sorted(found)


def _has_crate_attribute(text: str, attribute: str) -> bool:
    # Delimiter lookahead (not \b) so attributes ending in `)` such as
    # `forbid(unsafe_code)` also match before the closing `]`.
    pattern = re.compile(rf"^\s*#\!\[{re.escape(attribute)}(?=[\s,\]])")
    return any(pattern.search(line) for line in text.splitlines())


def check_lib_attributes(root: Path) -> List[str]:
    errors: List[str] = []
    for rel, attributes in LIB_REQUIREMENTS.items():
        path = Path(root) / rel
        if not path.is_file():
            errors.append(f"{rel}: missing crate-root lib.rs")
            continue
        text = path.read_text(encoding="utf-8-sig", errors="replace")
        for attribute in attributes:
            if not _has_crate_attribute(text, attribute):
                errors.append(f"{rel}: missing #![{attribute}] crate attribute")
    return errors


def check_kernel_panic(root: Path) -> List[str]:
    path = Path(root) / KERNEL_MANIFEST
    if not path.is_file():
        return [f"{KERNEL_MANIFEST}: missing kernel-wddm manifest"]
    try:
        with path.open("rb") as handle:
            data = tomllib.load(handle)
    except (OSError, tomllib.TOMLDecodeError) as exc:
        return [f"{KERNEL_MANIFEST}: unparseable Cargo.toml: {exc}"]
    profile = data.get("profile", {})
    release = profile.get("release", {}) if isinstance(profile, dict) else {}
    panic = release.get("panic") if isinstance(release, dict) else None
    if panic != "abort":
        return [
            f"{KERNEL_MANIFEST}: profile.release.panic must be \"abort\" "
            f"(got {panic!r})"
        ]
    return []


def check_pure_rust_invariants(root: Optional[Path] = None) -> Dict[str, object]:
    """Full invariant report for a tree."""
    scan_root = Path(root) if root is not None else REPO_ROOT
    c_cpp_files = find_c_cpp_files(scan_root)
    attr_errors = check_lib_attributes(scan_root)
    panic_errors = check_kernel_panic(scan_root)
    violations: List[str] = []
    violations.extend(f"c_cpp_file: {rel}" for rel in c_cpp_files)
    violations.extend(f"crate_attribute: {e}" for e in attr_errors)
    violations.extend(f"kernel_panic: {e}" for e in panic_errors)
    return {
        "ok": not violations,
        "root": str(scan_root),
        "violations": violations,
        "c_cpp_files": c_cpp_files,
        "checks": {
            "no_c_cpp_files": not c_cpp_files,
            "crate_root_attributes": not attr_errors,
            "kernel_panic_abort": not panic_errors,
        },
    }


def _print_text_report(report: Dict[str, object]) -> None:
    status = "PASS" if report["ok"] else "FAIL"
    print(
        f"[{status}] pure-Rust invariants: "
        f"c_cpp_files={len(report['c_cpp_files'])} violations={len(report['violations'])}"
    )
    for check, passed in report["checks"].items():
        print(f"  [{'PASS' if passed else 'FAIL'}] {check}")
    for violation in report["violations"]:
        print(f"  - {violation}")


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Enforce pure-Rust (no C/C++) repository invariants."
    )
    parser.add_argument("--root", default=None, help="tree to scan (default: repo root)")
    parser.add_argument("--json", action="store_true", help="print JSON report")
    args = parser.parse_args(argv)

    report = check_pure_rust_invariants(Path(args.root) if args.root else None)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        _print_text_report(report)
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
