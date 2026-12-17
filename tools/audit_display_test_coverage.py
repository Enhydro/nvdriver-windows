#!/usr/bin/env python3
"""Unit-test coverage audit for pure display models (stdlib only).

For every ``pub fn`` in the pure display models under
``src/nvidia/src/gpu/display/**`` (excluding ``tests.rs`` companions
and ``mod.rs``), verifies the function is *called* from test code:

- ``tests.rs`` companion files and sibling test modules under
  ``*/tests/**/*.rs`` anywhere under ``src/nvidia/src``;
- integration tests under ``src/nvidia/tests/**``;
- ``#[cfg(test)]`` spans inside display-module files themselves.

A function counts as covered when its name appears in call syntax
(``name(`` or ``.name(``) anywhere in that test corpus (comments
and strings are blanked first, so mentions in prose never count).
Uncovered pub fns are reported per file and diffed against
``tools/display_test_coverage_baseline.json`` (shrink-only:
add a test call to shrink it).

Usage:
    python3 tools/audit_display_test_coverage.py [--root <dir>]
        [--json] [--markdown <path>] [--baseline <path>]
        [--write-baseline] [--strict]

``--markdown <path>`` writes the report backing
``docs/DISPLAY_TEST_COVERAGE_AUDIT.md``. Exit 0 when there are no
new uncovered pub fns (or always when the baseline file is absent,
for WARN-only runner registration); ``--strict`` exits 1 on any new
gap or absent baseline.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional, Set

REPO_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(Path(__file__).resolve().parent))

import audit_model_wiring  # noqa: E402

DISPLAY_SRC = Path("src/nvidia/src/gpu/display")
CORE_SRC = Path("src/nvidia/src")
DEFAULT_BASELINE = Path("tools/display_test_coverage_baseline.json")

PUB_FN_RE = re.compile(
    r"(?m)^[ \t]*pub\s+(?:unsafe\s+|const\s+|async\s+)*fn\s+"
    r"([A-Za-z_][A-Za-z0-9_]*)"
)


def _clean(path: Path) -> str:
    return audit_model_wiring.strip_comments_and_strings(
        path.read_text(encoding="utf-8", errors="replace")
    )


def test_corpus(root: Path) -> str:
    """All test-code text: tests.rs companions, tests/ dirs, cfg(test) spans."""
    parts: List[str] = []
    core = root / CORE_SRC
    if core.is_dir():
        for path in sorted(core.rglob("*.rs")):
            rel_parts = path.relative_to(core).parts
            if path.name == "tests.rs" or "tests" in rel_parts[:-1]:
                parts.append(_clean(path))
    tests_dir = root / "src" / "nvidia" / "tests"
    if tests_dir.is_dir():
        for path in sorted(tests_dir.rglob("*.rs")):
            parts.append(_clean(path))
    display = root / DISPLAY_SRC
    if display.is_dir():
        for path in sorted(display.rglob("*.rs")):
            if path.name == "tests.rs":
                continue
            cleaned = _clean(path)
            for start, end, is_test in audit_model_wiring.cfg_block_spans(cleaned):
                if is_test:
                    parts.append(cleaned[start:end])
    return "\n".join(parts)


def display_pub_fns(root: Path) -> Dict[str, List[str]]:
    """Map display file -> sorted pub fn names (non-test definitions)."""
    result: Dict[str, List[str]] = {}
    display = root / DISPLAY_SRC
    if not display.is_dir():
        return result
    for path in sorted(display.rglob("*.rs")):
        rel_parts = path.relative_to(display).parts
        if path.name in ("tests.rs", "mod.rs") or "tests" in rel_parts[:-1]:
            continue
        cleaned = _clean(path)
        spans = audit_model_wiring.cfg_block_spans(cleaned)
        names: List[str] = []
        offset = 0
        for line in cleaned.splitlines(keepends=True):
            match = PUB_FN_RE.match(line)
            if match and not audit_model_wiring._in_spans(offset, spans, True):
                names.append(match.group(1))
            offset += len(line)
        if names:
            result[path.relative_to(root).as_posix()] = sorted(set(names))
    return result


def gap_key(entry: Dict[str, object]) -> str:
    return f"{entry.get('file', '')}|{entry.get('fn', '')}"


def load_baseline(path: Path) -> Set[str]:
    data = json.loads(path.read_text(encoding="utf-8"))
    entries = data.get("gaps", []) if isinstance(data, dict) else []
    return {gap_key(e) for e in entries if isinstance(e, dict)}


def audit_display_test_coverage(
    root: Optional[Path] = None,
    baseline_path: Optional[Path] = None,
) -> Dict[str, object]:
    """Per-file pub-fn test-call coverage for the display models."""
    base = (root or REPO_ROOT).resolve()
    baseline_file = baseline_path or (base / DEFAULT_BASELINE)
    baseline_present = baseline_file.is_file()
    baseline_keys = load_baseline(baseline_file) if baseline_present else set()
    corpus = test_corpus(base)
    per_file: Dict[str, Dict[str, object]] = {}
    uncovered: List[Dict[str, object]] = []
    total_fns = 0
    covered_fns = 0
    pub_map = display_pub_fns(base)
    for rel in sorted(pub_map):
        names = pub_map[rel]
        covered = [
            n for n in names if re.search(r"\b" + re.escape(n) + r"\s*\(", corpus)
        ]
        missing = [n for n in names if n not in covered]
        total_fns += len(names)
        covered_fns += len(covered)
        per_file[rel] = {
            "file": rel,
            "pub_fns": len(names),
            "covered": len(covered),
            "uncovered": missing,
        }
        for name in missing:
            uncovered.append({"file": rel, "fn": name})
    uncovered.sort(key=lambda e: (str(e["file"]), str(e["fn"])))
    new_gaps = [u for u in uncovered if gap_key(u) not in baseline_keys]
    baselined = [u for u in uncovered if gap_key(u) in baseline_keys]
    stale = sorted(baseline_keys - {gap_key(u) for u in uncovered})
    return {
        "ok": not new_gaps,
        "root": str(base),
        "baseline_present": baseline_present,
        "baseline_file": baseline_file.relative_to(base).as_posix()
        if baseline_present
        else DEFAULT_BASELINE.as_posix(),
        "totals": {
            "files": len(per_file),
            "pub_fns": total_fns,
            "covered": covered_fns,
            "uncovered": len(uncovered),
            "new_gaps": len(new_gaps),
            "baselined_gaps": len(baselined),
            "baseline_stale": len(stale),
        },
        "per_file": [per_file[k] for k in sorted(per_file)],
        "uncovered": uncovered,
        "new_gaps": new_gaps,
        "baselined_gaps": baselined,
        "baseline_stale_keys": stale,
    }


def write_baseline(report: Dict[str, object], path: Path) -> int:
    """Write current uncovered pub fns as the new baseline."""
    uncovered = report["uncovered"]
    assert isinstance(uncovered, list)
    entries = [
        {"file": u["file"], "fn": u["fn"]} for u in uncovered
    ]
    entries.sort(key=lambda e: (str(e["file"]), str(e["fn"])))
    payload = {"version": 1, "gaps": entries}
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    return len(entries)


def render_markdown(report: Dict[str, object]) -> str:
    """Render the deterministic Markdown display-coverage report."""
    totals = report["totals"]
    assert isinstance(totals, dict)
    lines = [
        "<!-- generated by tools/audit_display_test_coverage.py -->",
        "",
        "# Display model test coverage audit",
        "",
        "Generated by `tools/audit_display_test_coverage.py` (read-only, stdlib only).",
        "Regenerate with `python3 tools/audit_display_test_coverage.py --markdown docs/DISPLAY_TEST_COVERAGE_AUDIT.md`.",
        "Baseline: `tools/display_test_coverage_baseline.json` (uncovered pub fns;",
        "shrink-only — add a test call to shrink it).",
        "",
        "Every `pub fn` under `src/nvidia/src/gpu/display/**` must be called",
        "from test code (`tests.rs` companions, `*/tests/**/*.rs` sibling test",
        "modules, `src/nvidia/tests/**`, or `#[cfg(test)]` spans). Coverage is",
        "call-syntax based (`name(` /",
        "`.name(` in blanked test text), never prose mentions.",
        "",
        f"Totals: {totals['pub_fns']} pub fns in {totals['files']} files, "
        f"{totals['covered']} called from tests, {totals['uncovered']} uncovered "
        f"({totals['baselined_gaps']} baselined, {totals['new_gaps']} new, "
        f"{totals['baseline_stale']} stale baseline entries).",
        "",
        "| File | Pub fns | Covered | Uncovered |",
        "|---|---:|---:|---|",
    ]
    for entry in report["per_file"]:
        lines.append(
            f"| `{entry['file']}` | {entry['pub_fns']} | {entry['covered']} "
            f"| {', '.join(entry['uncovered']) or '-'} |"
        )
    lines += ["", "## Uncovered pub fns (baseline)", ""]
    for gap in report["baselined_gaps"]:
        lines.append(f"- `{gap['file']}` :: `{gap['fn']}`")
    if not report["baselined_gaps"]:
        lines.append("- none")
    lines += ["", "## New gaps", ""]
    for gap in report["new_gaps"]:
        lines.append(f"- `{gap['file']}` :: `{gap['fn']}`")
    if not report["new_gaps"]:
        lines.append("- none")
    lines.append("")
    return "\n".join(lines)


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=REPO_ROOT)
    parser.add_argument("--json", action="store_true", help="print the JSON report")
    parser.add_argument("--markdown", type=Path, help="also write the Markdown report here")
    parser.add_argument("--baseline", type=Path, help="baseline JSON path override")
    parser.add_argument(
        "--write-baseline",
        action="store_true",
        help="rewrite the baseline from the current tree (shrinking only by review)",
    )
    parser.add_argument(
        "--strict",
        action="store_true",
        help="exit 1 on any new uncovered pub fn (or when the baseline is absent)",
    )
    args = parser.parse_args(argv)
    report = audit_display_test_coverage(args.root, args.baseline)
    if args.write_baseline:
        target = args.baseline or (args.root.resolve() / DEFAULT_BASELINE)
        count = write_baseline(report, target)
        report = audit_display_test_coverage(args.root, args.baseline)
        print(f"wrote baseline {target} ({count} uncovered pub fns)")
    if args.markdown:
        target = args.markdown
        if not target.is_absolute():
            target = args.root.resolve() / target
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(render_markdown(report), encoding="utf-8")
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        totals = report["totals"]
        verdict = "PASS" if report["ok"] else "FAIL"
        print(
            f"[{verdict}] display test coverage: files={totals['files']} "
            f"pub_fns={totals['pub_fns']} covered={totals['covered']} "
            f"uncovered={totals['uncovered']} baselined={totals['baselined_gaps']} "
            f"new={totals['new_gaps']} stale_baseline={totals['baseline_stale']} "
            f"baseline_present={report['baseline_present']}"
        )
        for gap in report["new_gaps"]:
            print(f"  [NEW] {gap['file']} :: {gap['fn']}")
    if args.strict and (report["new_gaps"] or not report["baseline_present"]):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
