#!/usr/bin/env python3
"""Per-module test-coverage matrix for `nv-win-core` and `nv-win-abi`.

For every Rust module under ``src/nvidia/src/**`` and
``src/common/abi/src/**`` this reports, mechanically:

- unit-test count (``#[test]`` in the module file plus its
  ``<name>/tests.rs`` companion and any sibling test modules under
  ``<name>/tests/**/*.rs`` when present);
- integration-test presence (a ``tests/**/*.rs`` file of the same crate
  whose code mentions the module name);
- fuzz/differential presence (the mentioning test file is a
  ``fuzz_*``/``*_diff`` suite);
- oracle-vector presence (the module's own test code mentions
  "vector", per this repo's hand-built/static-vector convention);
- doc presence (``docs/*.md`` mention) and AGENTS.md pointer;
- wired-into-kernel status, reused from
  ``tools/audit_model_wiring.py`` (``n/a`` outside its model set).

The baseline file ``tools/test_coverage_baseline.json`` lists the
modules with NO fuzz/differential test; ``--baseline`` fails only
when a module enters that gap set (the set may only shrink). Keys
are repo-relative file paths, so line shifts never churn it.

Evidence tag: `[A]` (static mechanical audit) — presence by name
match proves a test file exercises the module, not that any single
test is strong; see `docs/TEST_COVERAGE_MATRIX.md`.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional, Set, Tuple

sys.path.insert(0, str(Path(__file__).resolve().parent))

from audit_model_wiring import audit_model_wiring, strip_comments_and_strings  # noqa: E402
from source_pin_registry import load_registry  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parent.parent

CRATES = {
    "nv-win-core": Path("src/nvidia"),
    "nv-win-abi": Path("src/common/abi"),
}

BASELINE_VERSION = 1


def _read(path: Path) -> str:
    try:
        return path.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return ""


def _word_re(name: str) -> "re.Pattern[str]":
    return re.compile(r"(?<![A-Za-z0-9_])" + re.escape(name) + r"(?![A-Za-z0-9_])")


def discover_modules(base: Path, registry=None) -> List[Dict[str, object]]:
    """Every module file under both crates, folded with companions.

    Portion files registered under a facade in ``tools/source_pin_registry.tsv``
    are folded into the facade row (not emitted as new gap rows).
    """
    if registry is None:
        registry = load_registry(base)
    modules: List[Dict[str, object]] = []
    for crate, rel_root in CRATES.items():
        src_root = base / rel_root / "src"
        if not src_root.is_dir():
            continue
        by_name: Dict[str, Dict[str, object]] = {}
        by_key: Dict[str, Dict[str, object]] = {}
        companions: List[Path] = []
        sibling_companions: List[Tuple[Path, Path]] = []
        for path in sorted(src_root.rglob("*.rs")):
            rel = path.relative_to(base).as_posix()
            parts = path.relative_to(src_root).parts
            if registry.is_portion(rel):
                continue
            if path.name == "tests.rs":
                # Companion test module (``<name>/tests.rs``); folded into
                # the parent row in a second pass (directory parts sort
                # before the ``<name>.rs`` file, so order is not safe).
                companions.append(path)
                continue
            if path.name.endswith("_tests.rs"):
                # Named sibling test module (e.g. ``controls/chip_specs_tests.rs``)
                # is a test-only companion of its owning module file; fold it
                # into that row instead of creating a production module row.
                module_dir = path.parent
                owner = None
                for candidate in (module_dir.with_suffix(".rs"), module_dir / "mod.rs"):
                    if candidate.is_file():
                        owner = candidate
                        break
                if owner is not None:
                    sibling_companions.append((path, owner))
                    continue
            if "tests" in parts[:-1]:
                # Sibling test module under ``<name>/tests/**/*.rs``:
                # test-only code, not a production module row. Fold it back
                # into the owning module file when one exists.
                tests_at = max(i for i, part in enumerate(parts[:-1]) if part == "tests")
                module_parts = parts[:tests_at]
                if module_parts:
                    module_dir = src_root.joinpath(*module_parts)
                    for candidate in (
                        module_dir.with_suffix(".rs"),
                        module_dir / "mod.rs",
                    ):
                        if candidate.is_file():
                            sibling_companions.append((path, candidate))
                            break
                continue
            if path.name == "mod.rs":
                name = path.parent.name
            else:
                name = path.stem
            row: Dict[str, object] = {
                "key": rel,
                "name": name,
                "crate": crate,
                "file": rel,
                "companion_tests": None,
                "companion_extra": [],
                "path_obj": path,
            }
            modules.append(row)
            by_name.setdefault(name, row)
            by_key[rel] = row
        for path in companions:
            parent = path.parent.name
            row = by_name.get(parent)
            if row is not None:
                row["companion_tests"] = path.relative_to(base).as_posix()
        for path, target in sibling_companions:
            row = by_key.get(target.relative_to(base).as_posix())
            if row is not None:
                extra = row["companion_extra"]
                assert isinstance(extra, list)
                extra.append(path)
    modules.sort(key=lambda r: (str(r["crate"]), str(r["file"])))
    return modules


def _test_files(base: Path, crate_rel: Path) -> List[Path]:
    tests_dir = base / crate_rel / "tests"
    if not tests_dir.is_dir():
        return []
    return sorted(tests_dir.rglob("*.rs"))


def _is_fuzz_suite(path: Path, registry=None, base: Optional[Path] = None) -> bool:
    """Classify a test file as fuzz/differential.

    Registered split portions inherit their facade's classification so a
    non-fuzz chunk stem under a ``fuzz_*`` / ``*_diff`` facade still counts.
    """
    candidate = path
    if registry is not None and base is not None:
        try:
            rel = path.relative_to(base).as_posix()
        except ValueError:
            rel = None
        if rel is not None:
            entry = registry.entry_for(rel)
            if entry is not None:
                candidate = base / entry.facade
    stem = candidate.stem
    return "fuzz" in stem or stem.endswith("_diff") or "_diff_" in stem


def _companion_paths(
    base: Path,
    companion: Optional[str],
    companion_extra: object,
    registry,
) -> List[Path]:
    """Resolve companion tests.rs + chunks through the logical registry.

    A registered ``tests.rs`` facade expands to facade + ordered portions;
    sibling ``tests/**/*.rs`` entries are expanded only when registered as a
    portion (unregistered siblings remain themselves). Duplicate paths are
    suppressed while preserving order.
    """
    ordered: List[Path] = []
    seen: set[str] = set()

    def append_logical(rel: str) -> None:
        for logical in registry.paths_for(rel):
            if logical in seen:
                continue
            seen.add(logical)
            ordered.append(base / logical)

    if companion:
        append_logical(str(companion))
    if isinstance(companion_extra, list):
        for path in companion_extra:
            if not isinstance(path, Path):
                continue
            try:
                rel = path.relative_to(base).as_posix()
            except ValueError:
                rel = None
            if rel is not None:
                append_logical(rel)
            else:
                key = str(path)
                if key not in seen:
                    seen.add(key)
                    ordered.append(path)
    return ordered


def audit_test_coverage(root: Optional[Path] = None) -> Dict[str, object]:
    """Build the coverage matrix report for ``root`` (default repo root)."""
    base = (root or REPO_ROOT).resolve()

    # Wired-into-kernel status, reused from the model-wiring auditor.
    wired_by_name: Dict[str, str] = {}
    try:
        wiring = audit_model_wiring(base)
        for model in wiring.get("models", []):  # type: ignore[union-attr]
            wired_by_name[str(model["name"])] = str(model["status"])
    except Exception:  # auditor failures degrade to n/a, never crash
        wired_by_name = {}

    # Docs corpus (read once).
    docs_texts: Dict[str, str] = {}
    docs_dir = base / "docs"
    if docs_dir.is_dir():
        for path in sorted(docs_dir.glob("*.md")):
            # The matrix doc itself mentions every module by construction;
            # excluding it keeps doc presence meaningful.
            if path.name == "TEST_COVERAGE_MATRIX.md":
                continue
            docs_texts[path.relative_to(base).as_posix()] = _read(path)
    agents_text = _read(base / "AGENTS.md")

    registry = load_registry(base)

    # Per-crate integration test corpus (code only, comments stripped).
    test_corpus: Dict[str, List[Dict[str, object]]] = {}
    for crate, rel_root in CRATES.items():
        corpus: List[Dict[str, object]] = []
        for path in _test_files(base, rel_root):
            cleaned = strip_comments_and_strings(_read(path))
            corpus.append(
                {
                    "file": path.relative_to(base).as_posix(),
                    "stem": path.stem,
                    "cleaned": cleaned,
                    "fuzz": _is_fuzz_suite(path, registry=registry, base=base),
                }
            )
        test_corpus[crate] = corpus
    rows: List[Dict[str, object]] = []
    gap_keys: List[str] = []
    totals = {
        "modules": 0,
        "with_unit_tests": 0,
        "with_integration_tests": 0,
        "with_fuzz_diff_tests": 0,
        "with_vectors": 0,
        "with_docs": 0,
        "in_agents": 0,
        "wired": 0,
        "partial": 0,
        "unwired": 0,
        "wired_na": 0,
        "no_fuzz_diff": 0,
    }
    for row in discover_modules(base, registry):
        path = row["path_obj"]
        assert isinstance(path, Path)
        name = str(row["name"])
        crate = str(row["crate"])
        source_parts = [
            _read(base / rel)
            for rel in registry.paths_for(str(row["file"]))
        ]
        raw = "\n".join(source_parts)
        cleaned = strip_comments_and_strings(raw)
        unit_tests = cleaned.count("#[test]")
        companion_paths = _companion_paths(
            base,
            row.get("companion_tests"),  # type: ignore[arg-type]
            row.get("companion_extra", []),
            registry,
        )
        companion_raw = "\n".join(_read(p) for p in companion_paths)
        if companion_raw:
            unit_tests += strip_comments_and_strings(companion_raw).count("#[test]")
        vectors = bool(
            re.search(r"vector", raw + companion_raw, re.IGNORECASE)
        )

        name_re = _word_re(name)
        integration: List[str] = []
        fuzz_diff: List[str] = []
        for entry in test_corpus.get(crate, []):
            if name_re.search(str(entry["cleaned"])):
                integration.append(str(entry["file"]))
                if entry["fuzz"]:
                    fuzz_diff.append(str(entry["file"]))
        docs_hits = [
            rel for rel, text in sorted(docs_texts.items()) if name_re.search(text)
        ]
        in_agents = bool(name_re.search(agents_text))
        wired = wired_by_name.get(name, "n/a")

        totals["modules"] += 1
        if unit_tests > 0:
            totals["with_unit_tests"] += 1
        if integration:
            totals["with_integration_tests"] += 1
        if fuzz_diff:
            totals["with_fuzz_diff_tests"] += 1
        else:
            gap_keys.append(str(row["key"]))
            totals["no_fuzz_diff"] += 1
        if vectors:
            totals["with_vectors"] += 1
        if docs_hits:
            totals["with_docs"] += 1
        if in_agents:
            totals["in_agents"] += 1
        if wired == "WIRED":
            totals["wired"] += 1
        elif wired == "PARTIAL":
            totals["partial"] += 1
        elif wired == "UNWIRED":
            totals["unwired"] += 1
        else:
            totals["wired_na"] += 1

        rows.append(
            {
                "key": row["key"],
                "name": name,
                "crate": crate,
                "file": row["file"],
                "unit_tests": unit_tests,
                "integration_tests": integration,
                "fuzz_diff_tests": fuzz_diff,
                "vectors": vectors,
                "docs": docs_hits,
                "in_agents": in_agents,
                "wired": wired,
            }
        )

    return {
        "ok": True,
        "root": str(base),
        "totals": totals,
        "gap_modules": sorted(gap_keys),
        "modules": rows,
    }


def gap_keys(report: Dict[str, object]) -> Set[str]:
    """Baseline keys: modules with no fuzz/differential test."""
    gaps = report.get("gap_modules", [])
    assert isinstance(gaps, list)
    return {str(g) for g in gaps}


def load_baseline(path: Path) -> Set[str]:
    data = json.loads(path.read_text(encoding="utf-8"))
    modules = data.get("modules", [])
    return {str(m) for m in modules}


def write_baseline(report: Dict[str, object], path: Path) -> int:
    keys = sorted(gap_keys(report))
    payload = {
        "version": BASELINE_VERSION,
        "description": (
            "Modules (repo-relative paths) with no fuzz/differential "
            "test per tools/audit_test_coverage_matrix.py. May only "
            "shrink; regenerate with --write-baseline after adding "
            "coverage."
        ),
        "modules": keys,
    }
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
    return len(keys)


def new_gaps(report: Dict[str, object], baseline: Set[str]) -> List[str]:
    return sorted(gap_keys(report) - baseline)


def _yn(flag: bool) -> str:
    return "yes" if flag else "no"


def render_markdown(report: Dict[str, object]) -> str:
    """Render the deterministic Markdown matrix."""
    totals = report["totals"]
    assert isinstance(totals, dict)
    modules = report["modules"]
    assert isinstance(modules, list)
    gaps = report.get("gap_modules", [])
    assert isinstance(gaps, list)
    lines = [
        "# Test Coverage Matrix (nv-win-core / nv-win-abi)",
        "",
        "Machine-generated by `tools/audit_test_coverage_matrix.py` from static source "
        "scanning. Evidence tag: `[A]` (static mechanical audit) — name-match presence "
        "proves a test file exercises the module, not that any single test is strong; "
        "not runtime `[V]` or bare-metal `[H]` verification. Regenerate with "
        "`python3 tools/audit_test_coverage_matrix.py --markdown docs/TEST_COVERAGE_MATRIX.md`; "
        "never hand-edit.",
        "",
        "## Summary",
        "",
        f"- Modules scanned: {totals['modules']}",
        f"- With unit tests (`#[test]` in module/companion): {totals['with_unit_tests']}",
        f"- With integration tests (`tests/*.rs` mention): {totals['with_integration_tests']}",
        f"- With fuzz/differential tests: {totals['with_fuzz_diff_tests']}",
        f"- With oracle-vector tests: {totals['with_vectors']}",
        f"- Mentioned in docs/*.md: {totals['with_docs']}",
        f"- Mentioned in AGENTS.md: {totals['in_agents']}",
        f"- Wired into kernel: WIRED={totals['wired']} PARTIAL={totals['partial']} "
        f"UNWIRED={totals['unwired']} n/a={totals['wired_na']}",
        f"- Without fuzz/differential tests (baseline set): {totals['no_fuzz_diff']}",
        "",
        "## Modules",
        "",
        "| Module | Crate | Unit | Integ. | Fuzz/Diff | Vectors | Docs | AGENTS | Wired |",
        "|---|---|---|---|---|---|---|---|---|",
    ]
    for row in modules:
        assert isinstance(row, dict)
        lines.append(
            "| {name} | {crate} | {unit} | {integ} | {fuzz} | {vec} | {docs} | {agents} | {wired} |".format(
                name=row["name"],
                crate=row["crate"],
                unit=row["unit_tests"],
                integ=_yn(bool(row["integration_tests"])),
                fuzz=_yn(bool(row["fuzz_diff_tests"])),
                vec=_yn(bool(row["vectors"])),
                docs=_yn(bool(row["docs"])),
                agents=_yn(bool(row["in_agents"])),
                wired=row["wired"],
            )
        )
    lines += [
        "",
        "## Modules without fuzz/differential tests",
        "",
        "Baseline `tools/test_coverage_baseline.json` (may only shrink):",
        "",
    ]
    for key in gaps:
        lines.append(f"- `{key}`")
    lines.append("")
    return "\n".join(lines)


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Audit per-module test coverage for nv-win-core/nv-win-abi."
    )
    parser.add_argument("--root", default=None, help="tree to scan (default: repo root)")
    parser.add_argument("--json", action="store_true", help="print JSON report")
    parser.add_argument(
        "--baseline", default=None,
        help="baseline JSON to compare against (fails only on new gap modules)",
    )
    parser.add_argument(
        "--write-baseline", action="store_true",
        help="regenerate the --baseline file and exit 0",
    )
    parser.add_argument(
        "--markdown", default=None, metavar="OUT",
        help="write the Markdown report to OUT and exit 0",
    )
    args = parser.parse_args(argv)

    if args.write_baseline and not args.baseline:
        parser.error("--write-baseline requires --baseline <json>")

    root = Path(args.root) if args.root else None
    report = audit_test_coverage(root)

    def resolve(p: str) -> Path:
        path = Path(p)
        if path.is_absolute():
            return path
        return ((root or REPO_ROOT) if root else REPO_ROOT) / path

    if args.write_baseline:
        count = write_baseline(report, resolve(args.baseline))
        print(f"wrote baseline {resolve(args.baseline)}: {count} modules")
        return 0

    if args.markdown:
        out_path = resolve(args.markdown)
        out_path.write_text(render_markdown(report) + "\n", encoding="utf-8")
        print(f"wrote {out_path}")
        return 0

    baseline_new: List[str] = []
    if args.baseline:
        baseline_path = resolve(args.baseline)
        try:
            known = load_baseline(baseline_path)
        except (OSError, ValueError, KeyError, TypeError) as exc:
            message = f"cannot load baseline {baseline_path}: {exc}"
            if args.json:
                print(json.dumps({"ok": False, "error": message}, indent=2))
            else:
                print(message, file=sys.stderr)
            return 2
        baseline_new = new_gaps(report, known)
        report["baseline_known"] = len(known)
        report["baseline_new_count"] = len(baseline_new)
        report["new_modules"] = baseline_new
        report["ok"] = not baseline_new

    if args.json:
        # Path objects are not JSON serializable; rows carry only strs.
        print(json.dumps(report, indent=2, default=str))
    else:
        totals = report["totals"]
        assert isinstance(totals, dict)
        print(
            "modules: {modules} (unit={with_unit_tests} integration={with_integration_tests} "
            "fuzz_diff={with_fuzz_diff_tests} vectors={with_vectors} docs={with_docs} "
            "agents={in_agents}; wired WIRED={wired} PARTIAL={partial} UNWIRED={unwired} "
            "n/a={wired_na}; no_fuzz_diff={no_fuzz_diff})".format(**totals)
        )
        if args.baseline:
            print(
                f"baseline: known={report.get('baseline_known')} "
                f"new={report.get('baseline_new_count')}"
            )
            for key in baseline_new:
                print(f"  NEW-GAP {key}")
    if args.baseline and baseline_new:
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
