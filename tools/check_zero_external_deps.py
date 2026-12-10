#!/usr/bin/env python3
"""Zero-external-dependencies Cargo gate.

Recursively scans every ``Cargo.toml`` / ``Cargo.lock`` under a root
(skipping ``.git``, ``target``, ``__pycache__``, ``node_modules``)
and rejects:

- Any dependency in ``[dependencies]``, ``[dev-dependencies]``,
  ``[build-dependencies]``, ``[workspace.dependencies]``, or
  ``[target.*.dependencies]`` (and dev/build variants) that is not a
  local ``path`` dependency — or ``workspace = true`` resolving to a
  local ``path`` dependency from an ancestor workspace manifest.
- Any dependency spec carrying a ``git`` or ``registry`` key.
- Any ``[patch.crates-io]`` section, or any non-empty external
  ``[patch.*]`` section.
- Any ``[[package]]`` entry in a ``Cargo.lock`` with a ``source``
  key (local path/workspace packages omit it; crates.io/git packages
  set ``registry+...`` / ``git+...``).

Usage:
    python3 tools/check_zero_external_deps.py [--root <dir>] [--json]

Exit 0 on pass, 1 on violations. Standard library only (`tomllib`).
"""

from __future__ import annotations

import argparse
import json
import sys
import tomllib
from pathlib import Path
from typing import Callable, Dict, List, Optional

REPO_ROOT = Path(__file__).resolve().parent.parent
SKIP_DIR_NAMES = {".git", "target", "__pycache__", "node_modules"}
DEP_SECTION_NAMES = {"dependencies", "dev-dependencies", "build-dependencies"}
FORBIDDEN_SPEC_KEYS = ("git", "registry")


def _load_toml(path: Path) -> Dict[str, object]:
    with path.open("rb") as handle:
        data = tomllib.load(handle)
    return data if isinstance(data, dict) else {}


def _iter_dep_sections(node: object, trail: List[str]):
    """Yield (dotted section path, deps dict) for every dep section."""
    if not isinstance(node, dict):
        return
    for key, value in node.items():
        if key in DEP_SECTION_NAMES and isinstance(value, dict):
            yield ".".join(trail + [key]), value
        elif isinstance(value, dict):
            yield from _iter_dep_sections(value, trail + [key])


def _spec_violations(
    dep_name: str,
    spec: object,
    section: str,
    source_name: str,
    resolve_workspace: Callable[[str], Optional[object]],
) -> List[str]:
    where = f"{source_name}: [{section}] dependency '{dep_name}'"
    if isinstance(spec, str):
        return [
            f"{where} is an external version requirement ({spec!r}); "
            "only local path dependencies are allowed"
        ]
    if not isinstance(spec, dict):
        return [f"{where} has a malformed dependency spec: {spec!r}"]
    errors: List[str] = []
    for forbidden in FORBIDDEN_SPEC_KEYS:
        if forbidden in spec:
            errors.append(f"{where} uses forbidden '{forbidden}' key")
    if spec.get("workspace") is True:
        resolved = resolve_workspace(dep_name)
        if isinstance(resolved, dict) and "path" in resolved:
            for forbidden in FORBIDDEN_SPEC_KEYS:
                if forbidden in resolved:
                    errors.append(
                        f"{where} resolves to a workspace dependency using "
                        f"forbidden '{forbidden}' key"
                    )
            return errors
        return errors + [
            f"{where} uses workspace = true but does not resolve to a "
            "local path dependency"
        ]
    if "path" not in spec:
        errors.append(f"{where} is not a local path dependency (spec: {spec!r})")
    return errors


def validate_manifest_data(
    data: Dict[str, object],
    source_name: str,
    resolve_workspace: Optional[Callable[[str], Optional[object]]] = None,
) -> List[str]:
    """All zero-external-deps violations in one parsed Cargo.toml."""
    if resolve_workspace is None:
        workspace_deps = {}
        workspace_table = data.get("workspace")
        if isinstance(workspace_table, dict):
            deps = workspace_table.get("dependencies")
            if isinstance(deps, dict):
                workspace_deps = deps
        resolve_workspace = lambda name: workspace_deps.get(name)  # noqa: E731

    errors: List[str] = []
    patch = data.get("patch")
    if isinstance(patch, dict):
        if "crates-io" in patch:
            errors.append(f"{source_name}: [patch.crates-io] section is forbidden")
        for name, table in patch.items():
            if name != "crates-io" and isinstance(table, dict) and table:
                errors.append(
                    f"{source_name}: non-empty external patch section "
                    f"[patch.{name}] is forbidden"
                )

    for section, deps in _iter_dep_sections(data, []):
        for dep_name, spec in sorted(deps.items()):
            errors.extend(
                _spec_violations(dep_name, spec, section, source_name, resolve_workspace)
            )
    return errors


def validate_lock_data(data: Dict[str, object], source_name: str) -> List[str]:
    """Violations for one parsed Cargo.lock (external `source` keys)."""
    errors: List[str] = []
    packages = data.get("package", [])
    if not isinstance(packages, list):
        return errors
    for idx, package in enumerate(packages):
        if isinstance(package, dict) and "source" in package:
            label = package.get("name", f"#{idx}")
            errors.append(
                f"{source_name}: [[package]] '{label}' has external "
                f"source={package['source']!r}"
            )
    return errors


def _is_skipped(path: Path, root: Path) -> bool:
    try:
        parts = path.resolve().relative_to(root.resolve()).parts
    except (ValueError, TypeError):
        parts = path.parts
    return any(part in SKIP_DIR_NAMES for part in parts)


def _find_files(root: Path, filename: str) -> List[Path]:
    return sorted(
        p for p in root.rglob(filename) if p.is_file() and not _is_skipped(p, root)
    )


def _workspace_resolver(manifest_path: Path, root: Path, cache: Dict[Path, Dict[str, object]]):
    """Resolve workspace deps from ancestor manifests (nearest wins)."""
    def load(path: Path) -> Dict[str, object]:
        if path not in cache:
            try:
                cache[path] = _load_toml(path)
            except (OSError, tomllib.TOMLDecodeError):
                cache[path] = {}
        return cache[path]

    def resolve(dep_name: str) -> Optional[object]:
        current = manifest_path.parent
        while True:
            candidate = current / "Cargo.toml"
            if candidate.is_file():
                data = load(candidate)
                workspace = data.get("workspace")
                if isinstance(workspace, dict):
                    deps = workspace.get("dependencies")
                    if isinstance(deps, dict) and dep_name in deps:
                        return deps[dep_name]
            if current == root or current.parent == current:
                return None
            current = current.parent

    return resolve


def check_zero_external_deps(root: Optional[Path] = None) -> Dict[str, object]:
    """Scan a tree and return the JSON-serialisable report."""
    scan_root = Path(root) if root is not None else REPO_ROOT
    violations: List[str] = []
    cache: Dict[Path, Dict[str, object]] = {}

    toml_files = _find_files(scan_root, "Cargo.toml") if scan_root.is_dir() else []
    lock_files = _find_files(scan_root, "Cargo.lock") if scan_root.is_dir() else []

    for path in toml_files:
        rel = _rel_display(path, scan_root)
        try:
            data = _load_toml(path)
        except (OSError, tomllib.TOMLDecodeError) as exc:
            violations.append(f"{rel}: unparseable Cargo.toml: {exc}")
            continue
        cache[path] = data
        violations.extend(
            validate_manifest_data(
                data, rel, resolve_workspace=_workspace_resolver(path, scan_root, cache)
            )
        )

    for path in lock_files:
        rel = _rel_display(path, scan_root)
        try:
            data = _load_toml(path)
        except (OSError, tomllib.TOMLDecodeError) as exc:
            violations.append(f"{rel}: unparseable Cargo.lock: {exc}")
            continue
        violations.extend(validate_lock_data(data, rel))

    return {
        "ok": not violations,
        "root": str(scan_root),
        "cargo_toml_count": len(toml_files),
        "cargo_lock_count": len(lock_files),
        "violations": violations,
    }


def _rel_display(path: Path, root: Path) -> str:
    try:
        return path.resolve().relative_to(root.resolve()).as_posix()
    except (ValueError, TypeError):
        return str(path)


def _print_text_report(report: Dict[str, object]) -> None:
    status = "PASS" if report["ok"] else "FAIL"
    print(
        f"[{status}] zero external deps: "
        f"cargo_toml={report['cargo_toml_count']} "
        f"cargo_lock={report['cargo_lock_count']} "
        f"violations={len(report['violations'])}"
    )
    for violation in report["violations"]:
        print(f"  - {violation}")


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Reject any external (non-path) Cargo dependency."
    )
    parser.add_argument("--root", default=None, help="tree to scan (default: repo root)")
    parser.add_argument("--json", action="store_true", help="print JSON report")
    args = parser.parse_args(argv)

    report = check_zero_external_deps(Path(args.root) if args.root else None)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        _print_text_report(report)
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
