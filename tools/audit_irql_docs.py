#!/usr/bin/env python3
"""IRQL documentation & paged-call audit for kernel-wddm (stdlib only).

Static audit of ``kernel-wddm/src/**/*.rs`` (read-only):

- Every ``dxgk_ddi_*`` handler, every named ``extern "system"``
  function, every function whose preceding doc block mentions
  "callback", and every ``*interrupt*``/``*dpc*`` function must carry
  an ``// IRQL:`` (or ``/// IRQL:``) comment naming
  PASSIVE_LEVEL / APC_LEVEL / DISPATCH_LEVEL / DIRQL. Accepted
  placements: the contiguous comment block directly above the
  function, a trailing comment on the signature line, the comment
  block at the very start of the body, or a module-level
  ``//! IRQL:`` header applying to the whole file.
- A function whose documented IRQL is DISPATCH_LEVEL or above must
  not call pageable helpers in its own body: paged-pool allocation
  (``POOL_FLAG_PAGED``), ``ERESOURCE``, ``FAST_MUTEX``,
  ``ExAcquire*``, ``KeWaitFor*`` or ``KeDelayExecutionThread``.
- ISR/DPC paths (interrupt/DPC functions) must not touch pageable
  helpers at all, regardless of documented IRQL.

Findings are keyed by (file, handler, kind, call) — never by line
number — and compared against ``tools/irql_baseline.json``:
pre-existing gaps recorded there are reported as ``baselined``; any
gap not in the baseline is ``new`` and fails the audit. The baseline
may only shrink: regenerate it with ``--write-baseline`` after
fixing gaps (entries whose gap no longer exists are reported as
``baseline_stale`` and should be pruned in the same change).

Usage:
    python3 tools/audit_irql_docs.py [--root <dir>] [--json]
        [--markdown <path>] [--baseline <path>]
        [--write-baseline] [--strict]

``--markdown <path>`` writes the report backing
``docs/IRQL_AUDIT.md``. Exit 0 when there are no new gaps (or always
without ``--strict`` when the baseline file is absent, so the parity
runner can report WARN-only); ``--strict`` exits 1 on any new gap.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional, Set, Tuple

REPO_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(Path(__file__).resolve().parent))

import audit_model_wiring  # noqa: E402
from refactor2_logical_sources import is_r2_portion, read_text_for  # noqa: E402
from source_pin_registry import load_registry  # noqa: E402

KMD_SRC = Path("kernel-wddm/src")
DEFAULT_BASELINE = Path("tools/irql_baseline.json")

FN_RE = re.compile(
    r"(?m)^[ \t]*(?:pub(?:\s*\([^)]*\))?\s+)?(?:unsafe\s+)?"
    r"(?:extern\s+\"system\"\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)\s*\("
)
EXTERN_SYSTEM_RE = re.compile(r'extern\s+"system"')
IRQL_COMMENT_RE = re.compile(r"IRQL\s*:")
LEVEL_RE = re.compile(r"\b(PASSIVE_LEVEL|APC_LEVEL|DISPATCH_LEVEL|DIRQL|HIGH_LEVEL)\b")
LEVEL_RANK = {
    "PASSIVE_LEVEL": 0,
    "APC_LEVEL": 1,
    "DISPATCH_LEVEL": 2,
    "DIRQL": 3,
    "HIGH_LEVEL": 4,
}
CALLBACK_RE = re.compile(r"(?i)\bcallback\b")
ISR_DPC_NAME_RE = re.compile(r"(?i)interrupt|dpc")
PAGED_CALL_PATTERNS = (
    ("POOL_FLAG_PAGED", re.compile(r"\bPOOL_FLAG_PAGED\b")),
    ("ERESOURCE", re.compile(r"\bERESOURCE\b")),
    ("FAST_MUTEX", re.compile(r"\bFAST_MUTEX\b")),
    ("ExAcquire", re.compile(r"\bExAcquire\w*")),
    ("KeWaitFor", re.compile(r"\bKeWaitFor\w*")),
    ("KeDelayExecutionThread", re.compile(r"\bKeDelayExecutionThread\b")),
)
MAX_TEXT_CHARS = 140


def _body_span(cleaned: str, sig_end: int) -> Tuple[int, int]:
    """(open_brace, end_exclusive) of the function body after sig_end."""
    open_brace = cleaned.find("{", sig_end)
    if open_brace < 0:
        return (-1, -1)
    depth = 0
    index = open_brace
    while index < len(cleaned):
        if cleaned[index] == "{":
            depth += 1
        elif cleaned[index] == "}":
            depth -= 1
            if depth == 0:
                return (open_brace, index + 1)
        index += 1
    return (open_brace, len(cleaned))


def _preceding_comment_lines(raw_lines: List[str], fn_line_idx: int) -> List[str]:
    """Contiguous // comment (and #[attr]) lines directly above a fn."""
    collected: List[str] = []
    index = fn_line_idx - 1
    while index >= 0:
        stripped = raw_lines[index].strip()
        if stripped.startswith("//") or stripped.startswith("#["):
            collected.append(raw_lines[index])
            index -= 1
            continue
        break
    collected.reverse()
    return collected


def _irql_from_comment_lines(lines: List[str]) -> Optional[str]:
    """Worst (max-rank) documented IRQL level in comment lines, if any."""
    best: Optional[str] = None
    for line in lines:
        if not IRQL_COMMENT_RE.search(line):
            continue
        for level in LEVEL_RE.findall(line):
            if best is None or LEVEL_RANK[level] > LEVEL_RANK[best]:
                best = level
    return best


def scan_file(root: Path, path: Path, raw: Optional[str] = None) -> List[Dict[str, object]]:
    """All IRQL gaps in one kernel-wddm source file."""
    rel = path.relative_to(root).as_posix()
    if raw is None:
        raw = path.read_text(encoding="utf-8", errors="replace")
    raw_lines = raw.splitlines()
    cleaned = audit_model_wiring.strip_comments_and_strings(raw)
    module_irql = _irql_from_comment_lines(
        [l for l in raw_lines[:64] if l.lstrip().startswith("//!")]
    )
    gaps: List[Dict[str, object]] = []
    # Match signatures on the RAW text (the cleaned text blanks the
    # "system" string literal); blanking preserves offsets/lines, so
    # positions remain valid for spans computed on the cleaned text.
    for match in FN_RE.finditer(raw):
        name = match.group(1)
        line_idx = cleaned.count("\n", 0, match.start())
        signature_text = raw[match.start():match.end()]
        # Body-less declarations (extern blocks, trait signatures)
        # end with ';' before any '{' — not definitions, skip them.
        semi = cleaned.find(";", match.end())
        brace = cleaned.find("{", match.end())
        if semi >= 0 and (brace < 0 or semi < brace):
            continue
        is_handler = name.startswith("dxgk_ddi_")
        is_extern = EXTERN_SYSTEM_RE.search(signature_text) is not None
        preceding = _preceding_comment_lines(raw_lines, line_idx)
        is_callback = CALLBACK_RE.search("\n".join(preceding)) is not None
        is_isr_dpc = ISR_DPC_NAME_RE.search(name) is not None
        if not (is_handler or is_extern or is_callback or is_isr_dpc):
            continue
        open_brace, body_end = _body_span(cleaned, match.end())
        body = cleaned[open_brace:body_end] if open_brace >= 0 else ""
        # Body-start comments live in the RAW text (cleaned blanks them).
        if open_brace >= 0:
            body_line_idx = cleaned.count("\n", 0, open_brace)
            body_first_lines = raw_lines[body_line_idx + 1:body_line_idx + 9]
        else:
            body_first_lines = []
        documented = (
            _irql_from_comment_lines(preceding)
            or _irql_from_comment_lines([raw_lines[line_idx]] if line_idx < len(raw_lines) else [])
            or _irql_from_comment_lines(body_first_lines)
            or module_irql
        )
        fn_line = line_idx + 1
        if documented is None:
            gaps.append(
                {
                    "file": rel,
                    "line": fn_line,
                    "handler": name,
                    "kind": "missing_irql_doc",
                    "call": "",
                    "documented_irql": None,
                    "text": (raw_lines[line_idx].strip()[:MAX_TEXT_CHARS] if line_idx < len(raw_lines) else ""),
                }
            )
            continue
        rank = LEVEL_RANK[documented]
        for call_name, pattern in PAGED_CALL_PATTERNS:
            call_match = pattern.search(body)
            if not call_match:
                continue
            call_line = cleaned.count("\n", 0, open_brace + call_match.start()) + 1
            if is_isr_dpc:
                gaps.append(
                    {
                        "file": rel,
                        "line": fn_line,
                        "handler": name,
                        "kind": "isr_dpc_paged_touch",
                        "call": call_name,
                        "call_line": call_line,
                        "documented_irql": documented,
                        "text": (raw_lines[call_line - 1].strip()[:MAX_TEXT_CHARS] if 0 < call_line <= len(raw_lines) else ""),
                    }
                )
            elif rank >= LEVEL_RANK["DISPATCH_LEVEL"]:
                gaps.append(
                    {
                        "file": rel,
                        "line": fn_line,
                        "handler": name,
                        "kind": "paged_call_at_high_irql",
                        "call": call_name,
                        "call_line": call_line,
                        "documented_irql": documented,
                        "text": (raw_lines[call_line - 1].strip()[:MAX_TEXT_CHARS] if 0 < call_line <= len(raw_lines) else ""),
                    }
                )
    return gaps


def gap_key(gap: Dict[str, object]) -> str:
    return "|".join(
        [
            str(gap.get("file", "")),
            str(gap.get("handler", "")),
            str(gap.get("kind", "")),
            str(gap.get("call", "")),
        ]
    )


def load_baseline(path: Path) -> Set[str]:
    data = json.loads(path.read_text(encoding="utf-8"))
    entries = data.get("gaps", []) if isinstance(data, dict) else []
    keys: Set[str] = set()
    for entry in entries:
        if isinstance(entry, dict):
            keys.add(gap_key(entry))
    return keys


def audit_irql_docs(
    root: Optional[Path] = None,
    baseline_path: Optional[Path] = None,
) -> Dict[str, object]:
    """Scan kernel-wddm under ``root`` and diff gaps vs the baseline."""
    base = (root or REPO_ROOT).resolve()
    baseline_file = baseline_path or (base / DEFAULT_BASELINE)
    baseline_present = baseline_file.is_file()
    baseline_keys = load_baseline(baseline_file) if baseline_present else set()
    gaps: List[Dict[str, object]] = []
    kmd_root = base / KMD_SRC
    files_scanned = 0
    if kmd_root.is_dir():
        registry = load_registry(base)
        for path in sorted(kmd_root.rglob("*.rs")):
            rel = path.relative_to(base).as_posix()
            if is_r2_portion(registry, rel):
                continue
            files_scanned += 1
            raw = read_text_for(registry, base, path, errors="replace")
            gaps.extend(scan_file(base, path, raw=raw))
    gaps.sort(
        key=lambda g: (
            str(g["file"]),
            int(g["line"]),
            str(g["handler"]),
            str(g["kind"]),
            str(g["call"]),
        )
    )
    new_gaps = [g for g in gaps if gap_key(g) not in baseline_keys]
    baselined = [g for g in gaps if gap_key(g) in baseline_keys]
    current_keys = {gap_key(g) for g in gaps}
    stale = sorted(baseline_keys - current_keys)
    by_kind: Dict[str, int] = {}
    for gap in gaps:
        by_kind[str(gap["kind"])] = by_kind.get(str(gap["kind"]), 0) + 1
    return {
        "ok": not new_gaps,
        "root": str(base),
        "baseline_present": baseline_present,
        "baseline_file": baseline_file.relative_to(base).as_posix()
        if baseline_present
        else DEFAULT_BASELINE.as_posix(),
        "totals": {
            "files_scanned": files_scanned,
            "gaps": len(gaps),
            "new_gaps": len(new_gaps),
            "baselined_gaps": len(baselined),
            "baseline_stale": len(stale),
            "by_kind": by_kind,
        },
        "gaps": gaps,
        "new_gaps": new_gaps,
        "baselined_gaps": baselined,
        "baseline_stale_keys": stale,
    }


def write_baseline(report: Dict[str, object], path: Path) -> int:
    """Write the current gap set as the new baseline (sorted, stable)."""
    gaps = report["gaps"]
    assert isinstance(gaps, list)
    entries = [
        {
            "file": g["file"],
            "handler": g["handler"],
            "kind": g["kind"],
            "call": g.get("call", ""),
        }
        for g in gaps
    ]
    entries.sort(
        key=lambda e: (
            str(e["file"]),
            str(e["handler"]),
            str(e["kind"]),
            str(e["call"]),
        )
    )
    payload = {"version": 1, "gaps": entries}
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    return len(entries)


def render_markdown(report: Dict[str, object]) -> str:
    """Render the deterministic Markdown IRQL audit report."""
    totals = report["totals"]
    assert isinstance(totals, dict)
    by_kind = totals.get("by_kind", {})
    lines = [
        "<!-- generated by tools/audit_irql_docs.py -->",
        "",
        "# IRQL audit (kernel-wddm)",
        "",
        "Generated by `tools/audit_irql_docs.py` (read-only, stdlib only).",
        "Regenerate with `python3 tools/audit_irql_docs.py --markdown docs/IRQL_AUDIT.md`.",
        "Baseline: `tools/irql_baseline.json` (pre-existing gaps; may only shrink,"
        " regenerate with `--write-baseline` after fixing gaps).",
        "",
        "Every `dxgk_ddi_*` handler, named `extern \"system\"` function, doc-marked",
        "callback and interrupt/DPC function in `kernel-wddm/src/**` must carry an",
        "`IRQL:` comment naming its level. Functions documented at DISPATCH_LEVEL",
        "or above (and all ISR/DPC paths) must not call pageable helpers",
        "(paged pool, ERESOURCE/FAST_MUTEX/ExAcquire, KeWaitFor*, KeDelayExecutionThread).",
        "",
        f"Totals: {totals['files_scanned']} files scanned, {totals['gaps']} gaps "
        f"({totals['baselined_gaps']} baselined, {totals['new_gaps']} new, "
        f"{totals['baseline_stale']} stale baseline entries). "
        + ", ".join(f"{k}={by_kind[k]}" for k in sorted(by_kind))
        + ".",
        "",
        "| File | Line | Handler | Kind | Call | Documented IRQL |",
        "|---|---|---|---|---|---|",
    ]
    for gap in report["gaps"]:
        lines.append(
            f"| `{gap['file']}` | {gap['line']} | `{gap['handler']}` | {gap['kind']} "
            f"| {gap['call'] or '-'} | {gap['documented_irql'] or '-'} |"
        )
    if not report["gaps"]:
        lines.append("| - | - | - | - | - | - |")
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
        help="exit 1 on any new gap (or when the baseline is absent)",
    )
    args = parser.parse_args(argv)
    report = audit_irql_docs(args.root, args.baseline)
    if args.write_baseline:
        target = args.baseline or (args.root.resolve() / DEFAULT_BASELINE)
        count = write_baseline(report, target)
        report = audit_irql_docs(args.root, args.baseline)
        print(f"wrote baseline {target} ({count} gaps)")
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
            f"[{verdict}] IRQL audit: files={totals['files_scanned']} "
            f"gaps={totals['gaps']} baselined={totals['baselined_gaps']} "
            f"new={totals['new_gaps']} stale_baseline={totals['baseline_stale']} "
            f"baseline_present={report['baseline_present']}"
        )
        for gap in report["new_gaps"]:
            print(
                f"  [NEW] {gap['file']}:{gap['line']} {gap['handler']} "
                f"[{gap['kind']}] call={gap['call'] or '-'} "
                f"irql={gap['documented_irql'] or '-'}: {gap['text']}"
            )
    if args.strict and (report["new_gaps"] or not report["baseline_present"]):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
