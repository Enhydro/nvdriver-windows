#!/usr/bin/env python3
"""Shared logical-source registry for source-pin tests and audit tools.

A source pin in this repository is a static text assertion over a source
file (for example ``include_str!("kernel-wddm/src/gsp_session.rs")``). When a
source file is refactored into a thin facade plus focused portions, the pinned
needles stay unchanged and the registry resolves the *logical* source path to
``facade + ordered portions`` instead.

Registry file: ``tools/source_pin_registry.tsv`` (see its header). Each line is
``logical_path<TAB>facade_path<TAB>portions`` where ``portions`` is an optional
comma-separated list of repo-relative paths appended after the facade. Blank
lines and lines beginning with ``#`` are ignored.

APIs for REFACTOR-2 / REFACTOR-4 and audit tools:

- ``load_registry(root, required=False) -> SourcePinRegistry``
- ``SourcePinRegistry.paths_for(path) -> tuple[str, ...]``
- ``SourcePinRegistry.resolve_paths(root, path) -> list[Path]``
- ``SourcePinRegistry.read_logical_source(root, path) -> str``
- ``SourcePinRegistry.logical_for_path(rel_path) -> str``
- ``SourcePinRegistry.is_portion(rel_path) -> bool``
- ``read_logical_source(root, path) -> str`` (module-level convenience)
- ``validate_registry(root) -> dict`` and CLI ``python3 tools/source_pin_registry.py --check``

The Rust mirror for integration tests lives at
``src/nvidia/tests/support/source_pins.rs``; it reads the same TSV file and
concatenates facade plus portions with the same boundary rule.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Dict, Iterable, List, Optional, Sequence, Tuple

REGISTRY_REL = Path("tools/source_pin_registry.tsv")
INCLUDE_STR_RE = re.compile(r'include_str!\(\s*"([^"]+)"')
SOURCE_API_RE = re.compile(
    r'source_pins::(?:try_)?source(?:_in)?\(\s*"([^"]+)"'
)


class RegistryError(ValueError):
    """Malformed registry or unregistered/missing logical source."""


@dataclass(frozen=True)
class SourcePinEntry:
    logical: str
    facade: str
    portions: Tuple[str, ...] = ()

    @property
    def paths(self) -> Tuple[str, ...]:
        return (self.facade, *self.portions)


def _normalize_rel(path: str) -> str:
    text = str(path).strip().replace("\\", "/")
    while text.startswith("./"):
        text = text[2:]
    if not text or text.startswith("/") or text.startswith("../"):
        raise RegistryError(f"registry path must be repo-relative: {path!r}")
    parts = [p for p in text.split("/") if p]
    if any(p in (".", "..") for p in parts):
        raise RegistryError(f"registry path contains traversal: {path!r}")
    if any(p == "" for p in text.split("/")):
        raise RegistryError(f"registry path has empty component: {path!r}")
    return "/".join(parts)


def join_source_parts(parts: Sequence[str]) -> str:
    """Concatenate facade + portions with a newline boundary if needed."""
    out = ""
    for part in parts:
        if not out:
            out = part
            continue
        if not out.endswith("\n"):
            out += "\n"
        out += part
    return out


def parse_registry_text(text: str) -> Tuple[SourcePinEntry, ...]:
    entries: List[SourcePinEntry] = []
    seen_logical: set[str] = set()
    seen_paths: Dict[str, str] = {}
    for lineno, raw in enumerate(text.splitlines(), start=1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        fields = raw.split("\t")
        if len(fields) not in (2, 3):
            raise RegistryError(
                f"line {lineno}: expected 2 or 3 tab-separated fields, got {len(fields)}"
            )
        logical = _normalize_rel(fields[0])
        facade = _normalize_rel(fields[1])
        portions_raw = fields[2].strip() if len(fields) == 3 else ""
        portions = tuple(
            _normalize_rel(part.strip())
            for part in portions_raw.split(",")
            if part.strip()
        )
        if logical in seen_logical:
            raise RegistryError(f"line {lineno}: duplicate logical source {logical!r}")
        seen_logical.add(logical)
        for rel in (logical, facade, *portions):
            if rel in seen_paths and seen_paths[rel] != logical:
                raise RegistryError(
                    f"line {lineno}: path {rel!r} already belongs to {seen_paths[rel]!r}"
                )
            seen_paths.setdefault(rel, logical)
        if facade in portions:
            raise RegistryError(f"line {lineno}: facade listed as its own portion")
        if len(set(portions)) != len(portions):
            raise RegistryError(f"line {lineno}: duplicate portion path")
        entries.append(SourcePinEntry(logical=logical, facade=facade, portions=portions))
    return tuple(entries)


class SourcePinRegistry:
    """Loaded logical-source mapping (facade + ordered portions)."""

    def __init__(self, entries: Sequence[SourcePinEntry] = ()) -> None:
        self.entries: Dict[str, SourcePinEntry] = {e.logical: e for e in entries}
        self._by_facade: Dict[str, SourcePinEntry] = {}
        self._portion_owner: Dict[str, SourcePinEntry] = {}
        for entry in entries:
            self._by_facade.setdefault(entry.facade, entry)
            for portion in entry.portions:
                self._portion_owner[portion] = entry

    @classmethod
    def load(cls, root: Optional[Path] = None, required: bool = False) -> "SourcePinRegistry":
        base = Path(root) if root is not None else Path(__file__).resolve().parent.parent
        path = base / REGISTRY_REL
        if not path.is_file():
            if required:
                raise RegistryError(f"missing source-pin registry: {path}")
            return cls(())
        return cls(parse_registry_text(path.read_text(encoding="utf-8-sig", errors="replace")))

    def __len__(self) -> int:
        return len(self.entries)

    def logical_paths(self) -> Tuple[str, ...]:
        return tuple(sorted(self.entries))

    def entry_for(self, logical_or_path: str) -> Optional[SourcePinEntry]:
        key = _normalize_rel(logical_or_path)
        entry = self.entries.get(key)
        if entry is not None:
            return entry
        entry = self._by_facade.get(key)
        if entry is not None:
            return entry
        return self._portion_owner.get(key)

    def paths_for(self, logical_or_path: str) -> Tuple[str, ...]:
        entry = self.entry_for(logical_or_path)
        if entry is None:
            return (_normalize_rel(logical_or_path),)
        return entry.paths

    def logical_for_path(self, rel_path: str) -> str:
        entry = self.entry_for(rel_path)
        return entry.logical if entry is not None else _normalize_rel(rel_path)

    def is_portion(self, rel_path: str) -> bool:
        try:
            key = _normalize_rel(rel_path)
        except RegistryError:
            return False
        return key in self._portion_owner

    def portion_owner(self, rel_path: str) -> Optional[SourcePinEntry]:
        try:
            key = _normalize_rel(rel_path)
        except RegistryError:
            return None
        return self._portion_owner.get(key)

    def resolve_paths(self, root: Path, logical_or_path: str) -> List[Path]:
        base = Path(root)
        paths = [base / rel for rel in self.paths_for(logical_or_path)]
        missing = [str(p) for p in paths if not p.is_file()]
        if missing:
            raise RegistryError(
                f"source-pin logical source {logical_or_path!r} has missing file(s): "
                + ", ".join(missing)
            )
        return paths

    def read_logical_source(self, root: Path, logical_or_path: str) -> str:
        texts: List[str] = []
        for path in self.resolve_paths(root, logical_or_path):
            texts.append(path.read_text(encoding="utf-8-sig", errors="replace"))
        return join_source_parts(texts)

    def validate(self, root: Optional[Path] = None) -> Dict[str, object]:
        base = Path(root) if root is not None else Path(__file__).resolve().parent.parent
        errors: List[str] = []
        assigned: Dict[str, str] = {}
        for path in sorted(base.glob("src/nvidia/tests/**/*.rs")):
            rel = path.relative_to(base).as_posix()
            try:
                text = path.read_text(encoding="utf-8-sig", errors="replace")
            except OSError as exc:
                errors.append(f"cannot read {rel}: {exc}")
                continue
            pin_candidates: List[str] = []
            for match in INCLUDE_STR_RE.finditer(text):
                raw = match.group(1)
                if "://" in raw:
                    continue
                try:
                    resolved = (
                        path.parent.joinpath(raw)
                        .resolve()
                        .relative_to(base.resolve())
                        .as_posix()
                    )
                except (OSError, ValueError):
                    continue
                pin_candidates.append(resolved)
            for match in SOURCE_API_RE.finditer(text):
                raw = match.group(1)
                try:
                    pin_candidates.append(_normalize_rel(raw))
                except RegistryError as exc:
                    errors.append(f"{rel}: invalid source-pin path: {exc}")
            for resolved in pin_candidates:
                if not (base / resolved).is_file():
                    continue
                assigned.setdefault(resolved, rel)
                if self.entry_for(resolved) is None:
                    errors.append(
                        f"unregistered source pin {resolved!r} in {rel}"
                    )
        missing: List[Dict[str, str]] = []
        seen_paths: Dict[str, str] = {}
        overlaps: List[str] = []
        for entry in self.entries.values():
            paths = (entry.facade, *entry.portions)
            for rel in paths:
                if not (base / rel).is_file():
                    missing.append({"logical": entry.logical, "path": rel})
                prior = seen_paths.get(rel)
                if prior is not None and prior != entry.logical:
                    overlaps.append(f"{rel!r}: {prior!r} and {entry.logical!r}")
                seen_paths[rel] = entry.logical
        errors.extend(f"missing registry path {m['path']!r} for {m['logical']!r}" for m in missing)
        errors.extend(f"overlapping registry path {o}" for o in overlaps)
        return {
            "ok": not errors,
            "registry": REGISTRY_REL.as_posix(),
            "entries": len(self.entries),
            "with_portions": sum(1 for e in self.entries.values() if e.portions),
            "pinned_paths": len(assigned),
            "missing_files": missing,
            "overlaps": overlaps,
            "errors": errors,
        }


def load_registry(root: Optional[Path] = None, required: bool = False) -> SourcePinRegistry:
    return SourcePinRegistry.load(root, required=required)


def read_logical_source(root: Path, logical_or_path: str) -> str:
    return load_registry(root).read_logical_source(root, logical_or_path)


def validate_registry(root: Optional[Path] = None) -> Dict[str, object]:
    base = Path(root) if root is not None else Path(__file__).resolve().parent.parent
    registry = load_registry(base, required=True)
    return registry.validate(base)


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", default=None, help="tree to scan (default: repo root)")
    parser.add_argument("--check", action="store_true", help="validate registry and pins")
    parser.add_argument("--json", action="store_true", help="print JSON report")
    args = parser.parse_args(argv)
    root = Path(args.root) if args.root else Path(__file__).resolve().parent.parent
    try:
        if args.check:
            report = validate_registry(root)
        else:
            registry = load_registry(root, required=True)
            report = {
                "ok": True,
                "registry": REGISTRY_REL.as_posix(),
                "entries": [
                    {
                        "logical": e.logical,
                        "facade": e.facade,
                        "portions": list(e.portions),
                    }
                    for e in sorted(registry.entries.values(), key=lambda e: e.logical)
                ],
            }
    except (OSError, RegistryError) as exc:
        report = {"ok": False, "errors": [str(exc)]}
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print(("OK" if report.get("ok") else "FAIL") + f" source-pin registry: {report.get('registry', REGISTRY_REL.as_posix())}")
        for error in report.get("errors", []):
            print(f"  - {error}")
    return 0 if report.get("ok") else 1


if __name__ == "__main__":
    raise SystemExit(main())
