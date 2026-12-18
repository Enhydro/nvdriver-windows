#!/usr/bin/env python3
"""Klog pressure audit for kernel-wddm (stdlib only, read-only).

The klog ring is a fixed 16 KiB buffer (``kernel-wddm/src/klog.rs``):
every unguarded record from a hot path evicts bring-up evidence.
This audit classifies every ``klog::record*`` call site in
``kernel-wddm/src/**`` by cadence — ``init-once``, ``per-DDI-call``,
``per-poll``, ``per-vsync-tick``, ``per-mouse-move``, ``loop-body``,
or ``helper`` — from the enclosing function, loop nesting, and
timer/vsync context, and whether the site is guarded.

Guarded means any of:

- the call is ``record_if_changed(...)`` (the dxgk.rs change-filter
  helper wrapping ``klog::record``);
- a budget/once guard precedes the site in the same function body
  (``fetch_add`` counter compared against a budget, an
  ``AtomicBool`` swap/store-once flag, or a ``*_SEEN``/``*_LOGGED``/
  ``*_CNT`` static);
- the tag literal is in ``record()``'s internal NOISY cap list
  (parsed from ``klog.rs``; those tags self-limit to 10 emissions).

Violations (baseline-keyed, may only shrink):

- ``hot_unguarded`` — an unguarded site in a hot DDI: pointer
  position/shape (mouse-move cadence), SetVidPnSourceAddress,
  GetScanLine, ControlInterrupt*, QueryAdapterInfo (polling),
  interrupt-routine/DPC/vsync-timer functions.
- ``loop_unguarded`` — an unguarded site inside an unbounded loop
  body (``while``/``loop``, or a ``for`` over a non-constant range;
  numeric/const ``0..N`` ranges count as bounded).

Findings are keyed by (file, enclosing fn, kind, tag) — never by
line — and diffed against ``tools/klog_budget_baseline.json``.

Usage:
    python3 tools/audit_klog_budget.py [--root <dir>] [--json]
        [--markdown <path>] [--baseline <path>]
        [--write-baseline] [--strict]

``--markdown <path>`` writes the report backing
``docs/KLOG_BUDGET.md``. Exit 0 when there are no new violations
(or always when the baseline file is absent, for WARN-only runner
registration); ``--strict`` exits 1 on any new violation or absent
baseline.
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
from source_pin_registry import load_registry  # noqa: E402

KMD_SRC = Path("kernel-wddm/src")
KLOG_RS = Path("kernel-wddm/src/klog.rs")
DEFAULT_BASELINE = Path("tools/klog_budget_baseline.json")

FN_RE = re.compile(
    r"(?m)^[ \t]*(?:pub(?:\s*\([^)]*\))?\s+)?(?:const\s+)?(?:unsafe\s+)?"
    r"(?:async\s+)?(?:extern\s+\"[^\"]*\"\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)"
)
CALL_RE = re.compile(
    r"(?:\bklog::|\bcrate::klog::)?\b(record_if_changed|record_u64x2|record_str|record)\s*\("
)
LOOP_RE = re.compile(r"\b(for|while|loop)\b")
GUARD_COUNTER_RE = re.compile(r"\bfetch_add\s*\(")
GUARD_FLAG_RE = re.compile(
    r"\bswap\s*\(\s*true|\bstore\s*\(\s*true|_SEEN\b|_LOGGED\b|_CNT\b|_BUDGET\b"
)
TAG_LITERAL_RE = re.compile(r'b"([^"]+)"')
NOISY_LIST_RE = re.compile(r"const\s+NOISY\s*:\s*\[&\[u8\];\s*\d+\]\s*=\s*\[(.*?)\];", re.DOTALL)

MOUSE_SUFFIXES = {"set_pointer_position", "set_pointer_shape"}
HOT_SUFFIXES = MOUSE_SUFFIXES | {
    "set_vid_pn_source_address",
    "set_vid_pn_source_address_and_visible",
    "set_vid_pn_source_address_mpo3",
    "get_scan_line",
    "control_interrupt",
    "control_interrupt2",
    "control_interrupt3",
    "query_adapter_info",
    "interrupt_routine",
    "render",
    "present_to_hw_queue",
}
POLL_SUFFIXES = {"query_adapter_info"}
INIT_NAME_RE = re.compile(r"(?i)init|driver_entry|start_device|add_device|setup|probe")
VSYNC_NAME_RE = re.compile(r"(?i)vsync|timer_dpc|sync_notify")
ISR_DPC_NAME_RE = re.compile(r"(?i)interrupt|_dpc\b|dpc_")
MAX_TEXT_CHARS = 140


def noisy_tags(root: Path) -> Set[str]:
    """Tags self-capped inside klog::record's NOISY list."""
    path = root / KLOG_RS
    if not path.is_file():
        return set()
    text = path.read_text(encoding="utf-8", errors="replace")
    match = NOISY_LIST_RE.search(text)
    if not match:
        return set()
    return set(TAG_LITERAL_RE.findall(match.group(1)))


def _body_span(cleaned: str, sig_end: int) -> Tuple[int, int]:
    open_brace = cleaned.find("{", sig_end)
    semi = cleaned.find(";", sig_end)
    if open_brace < 0 or (0 <= semi < open_brace):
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


BOUNDED_FOR_RE = re.compile(
    r"\bfor\s+[A-Za-z_][A-Za-z0-9_]*\s+in\s+0\s*\.\.=?\s*"
    r"(?:[0-9][0-9_]*|0x[0-9a-fA-F_]+|[A-Z_][A-Z0-9_]*)\b"
)


def _loop_spans(body: str, body_offset: int) -> List[Tuple[int, int, bool]]:
    """(start, end, bounded) brace spans of loop bodies (cleaned offsets).

    A ``for`` loop over a numeric/const range starting at 0 is
    bounded; ``while``/``loop`` and non-constant ranges are not.
    """
    spans: List[Tuple[int, int, bool]] = []
    for match in LOOP_RE.finditer(body):
        brace = body.find("{", match.end())
        semi = body.find(";", match.end())
        if brace < 0 or (0 <= semi < brace):
            continue
        bounded = BOUNDED_FOR_RE.match(body, max(0, match.start() - 0)) is not None
        depth = 0
        index = brace
        end = len(body)
        while index < len(body):
            if body[index] == "{":
                depth += 1
            elif body[index] == "}":
                depth -= 1
                if depth == 0:
                    end = index + 1
                    break
            index += 1
        spans.append((body_offset + brace, body_offset + end, bounded))
    return spans


def _is_hot_fn(name: str, rel: str) -> bool:
    suffix = name[len("dxgk_ddi_"):] if name.startswith("dxgk_ddi_") else name
    if suffix in HOT_SUFFIXES:
        return True
    if ISR_DPC_NAME_RE.search(name):
        return True
    if VSYNC_NAME_RE.search(name) or "vsync" in rel:
        # Only vsync-named functions inside vsync files / dxgk vsync paths.
        return VSYNC_NAME_RE.search(name) is not None
    return False


def classify_cadence(
    fn_name: str,
    rel: str,
    in_loop: bool,
    guarded: bool,
) -> str:
    suffix = fn_name[len("dxgk_ddi_"):] if fn_name.startswith("dxgk_ddi_") else fn_name
    if in_loop and not guarded:
        return "loop-body"
    if suffix in MOUSE_SUFFIXES:
        return "per-mouse-move"
    if VSYNC_NAME_RE.search(fn_name) or "vsync" in rel and VSYNC_NAME_RE.search(fn_name):
        return "per-vsync-tick"
    if suffix in POLL_SUFFIXES:
        return "per-poll"
    if INIT_NAME_RE.search(fn_name):
        return "init-once"
    if fn_name.startswith("dxgk_ddi_"):
        return "per-DDI-call"
    if in_loop:
        return "loop-body"
    return "helper"


def scan_text(
    rel: str, raw: str, noisy: Set[str]
) -> Tuple[List[Dict[str, object]], List[Dict[str, object]]]:
    """Return (all_sites, violations) for one logical kernel-wddm source."""
    cleaned = audit_model_wiring.strip_comments_and_strings(raw)
    raw_lines = raw.splitlines()
    spans = audit_model_wiring.cfg_block_spans(cleaned)
    sites: List[Dict[str, object]] = []
    violations: List[Dict[str, object]] = []
    for match in FN_RE.finditer(raw):
        if audit_model_wiring._in_spans(match.start(), spans, True):
            continue
        open_brace, body_end = _body_span(cleaned, match.end())
        if open_brace < 0:
            continue
        fn_name = match.group(1)
        body = cleaned[open_brace:body_end]
        loops = _loop_spans(body, open_brace)
        hot = _is_hot_fn(fn_name, rel)
        for call in CALL_RE.finditer(body):
            api = call.group(1)
            abs_pos = open_brace + call.start()
            line_no = cleaned.count("\n", 0, abs_pos) + 1
            raw_line = raw_lines[line_no - 1] if 0 < line_no <= len(raw_lines) else ""
            # Tag literal may sit on a following line for multiline calls.
            tag_match = TAG_LITERAL_RE.search(raw[abs_pos:abs_pos + 160])
            tag = tag_match.group(1) if tag_match else ""
            in_loop = any(start <= abs_pos < end for start, end, _ in loops)
            in_unbounded_loop = any(
                start <= abs_pos < end and not bounded
                for start, end, bounded in loops
            )
            before = body[:call.start()]
            guarded = (
                api == "record_if_changed"
                or GUARD_COUNTER_RE.search(before) is not None
                or GUARD_FLAG_RE.search(before) is not None
                or (tag in noisy and api == "record")
            )
            cadence = classify_cadence(fn_name, rel, in_loop, guarded)
            site = {
                "file": rel,
                "line": line_no,
                "fn": fn_name,
                "api": api,
                "tag": tag,
                "cadence": cadence,
                "in_loop": in_loop,
                "guarded": guarded,
                "hot": hot,
                "text": raw_line.strip()[:MAX_TEXT_CHARS],
            }
            sites.append(site)
            site["in_unbounded_loop"] = in_unbounded_loop
            if guarded:
                continue
            if in_unbounded_loop:
                violations.append({**site, "kind": "loop_unguarded"})
            elif hot:
                violations.append({**site, "kind": "hot_unguarded"})
    return sites, violations


def scan_file(
    root: Path, path: Path, noisy: Set[str], raw: Optional[str] = None
) -> Tuple[List[Dict[str, object]], List[Dict[str, object]]]:
    """Return (all_sites, violations) for one kernel-wddm source file."""
    rel = path.relative_to(root).as_posix()
    if raw is None:
        raw = path.read_text(encoding="utf-8", errors="replace")
    return scan_text(rel, raw, noisy)


def gap_key(v: Dict[str, object]) -> str:
    return "|".join(
        [
            str(v.get("file", "")),
            str(v.get("fn", "")),
            str(v.get("kind", "")),
            str(v.get("tag", "")),
        ]
    )


def load_baseline(path: Path) -> Set[str]:
    data = json.loads(path.read_text(encoding="utf-8"))
    entries = data.get("gaps", []) if isinstance(data, dict) else []
    return {gap_key(e) for e in entries if isinstance(e, dict)}


def audit_klog_budget(
    root: Optional[Path] = None,
    baseline_path: Optional[Path] = None,
) -> Dict[str, object]:
    """Classify every klog site under ``root`` and diff vs baseline."""
    base = (root or REPO_ROOT).resolve()
    baseline_file = Path(baseline_path) if baseline_path else (base / DEFAULT_BASELINE)
    if not baseline_file.is_absolute():
        baseline_file = base / baseline_file
    baseline_present = baseline_file.is_file()
    baseline_keys = load_baseline(baseline_file) if baseline_present else set()
    noisy = noisy_tags(base)
    sites: List[Dict[str, object]] = []
    violations: List[Dict[str, object]] = []
    kmd_root = base / KMD_SRC
    registry = load_registry(base)
    files_scanned = 0
    if kmd_root.is_dir():
        for path in sorted(kmd_root.rglob("*.rs")):
            if path.name == "tests.rs":
                continue
            rel = path.relative_to(base).as_posix()
            if registry.is_portion(rel):
                continue
            files_scanned += 1
            entry = registry.entry_for(rel)
            if entry is not None:
                logical = registry.logical_for_path(rel)
                raw = registry.read_logical_source(base, logical)
                file_sites, file_violations = scan_text(logical, raw, noisy)
            else:
                file_sites, file_violations = scan_file(base, path, noisy)
            sites.extend(file_sites)
            violations.extend(file_violations)
    sites.sort(key=lambda s: (str(s["file"]), int(s["line"]), str(s["fn"])))
    violations.sort(
        key=lambda v: (str(v["file"]), int(v["line"]), str(v["fn"]), str(v["kind"]))
    )
    new_violations = [v for v in violations if gap_key(v) not in baseline_keys]
    baselined = [v for v in violations if gap_key(v) in baseline_keys]
    stale = sorted(baseline_keys - {gap_key(v) for v in violations})
    by_cadence: Dict[str, int] = {}
    for site in sites:
        by_cadence[str(site["cadence"])] = by_cadence.get(str(site["cadence"]), 0) + 1
    by_kind: Dict[str, int] = {}
    for violation in violations:
        by_kind[str(violation["kind"])] = by_kind.get(str(violation["kind"]), 0) + 1
    unguarded_by_cadence = {
        cadence: sum(
            1 for s in sites if s["cadence"] == cadence and not s["guarded"]
        )
        for cadence in sorted(by_cadence)
    }
    return {
        "ok": not new_violations,
        "root": str(base),
        "baseline_present": baseline_present,
        "baseline_file": baseline_file.relative_to(base).as_posix()
        if baseline_present
        else DEFAULT_BASELINE.as_posix(),
        "totals": {
            "files_scanned": files_scanned,
            "sites": len(sites),
            "violations": len(violations),
            "new_violations": len(new_violations),
            "baselined_violations": len(baselined),
            "baseline_stale": len(stale),
            "noisy_tags": len(noisy),
            "by_cadence": by_cadence,
            "unguarded_by_cadence": unguarded_by_cadence,
            "by_kind": by_kind,
        },
        "sites": sites,
        "violations": violations,
        "new_violations": new_violations,
        "baselined_violations": baselined,
        "baseline_stale_keys": stale,
    }


def write_baseline(report: Dict[str, object], path: Path) -> int:
    """Write current violations as the new baseline (sorted, stable)."""
    violations = report["violations"]
    assert isinstance(violations, list)
    entries = [
        {
            "file": v["file"],
            "fn": v["fn"],
            "kind": v["kind"],
            "tag": v.get("tag", ""),
        }
        for v in violations
    ]
    entries.sort(
        key=lambda e: (
            str(e["file"]),
            str(e["fn"]),
            str(e["kind"]),
            str(e["tag"]),
        )
    )
    deduped: List[Dict[str, object]] = []
    seen: Set[str] = set()
    for entry in entries:
        key = gap_key(entry)
        if key not in seen:
            seen.add(key)
            deduped.append(entry)
    entries = deduped
    payload = {"version": 1, "gaps": entries}
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    return len(entries)


def render_markdown(report: Dict[str, object]) -> str:
    """Render the deterministic Markdown klog budget report."""
    totals = report["totals"]
    assert isinstance(totals, dict)
    by_cadence = totals.get("by_cadence", {})
    unguarded = totals.get("unguarded_by_cadence", {})
    by_kind = totals.get("by_kind", {})
    lines = [
        "<!-- generated by tools/audit_klog_budget.py -->",
        "",
        "# Klog budget audit",
        "",
        "Generated by `tools/audit_klog_budget.py` (read-only, stdlib only).",
        "Regenerate with `python3 tools/audit_klog_budget.py --markdown docs/KLOG_BUDGET.md`.",
        "Baseline: `tools/klog_budget_baseline.json` (reviewed pre-existing",
        "violations; may only shrink, regenerate with `--write-baseline`).",
        "",
        "Every `klog::record*` site in `kernel-wddm/src/**` is classified by",
        "cadence (init-once / per-DDI-call / per-poll / per-vsync-tick /",
        "per-mouse-move / loop-body / helper) and guard state. Unguarded sites",
        "in hot DDIs (pointer position/shape, SetVidPnSourceAddress, GetScanLine,",
        "ControlInterrupt, QueryAdapterInfo polling, interrupt/DPC/vsync paths)",
        "and unguarded sites inside unbounded loops are violations (`hot_unguarded`,",
        "`loop_unguarded`), diffed against the reviewed baseline.",
        "",
        f"Totals: {totals['files_scanned']} files scanned, {totals['sites']} sites, "
        f"{totals['violations']} violations ({totals['baselined_violations']} baselined, "
        f"{totals['new_violations']} new, {totals['baseline_stale']} stale baseline entries).",
        "",
        "| Cadence | Sites | Unguarded |",
        "|---|---:|---:|",
    ]
    for cadence in sorted(by_cadence):
        lines.append(f"| {cadence} | {by_cadence[cadence]} | {unguarded.get(cadence, 0)} |")
    lines += [
        "",
        f"Violation kinds: "
        + (", ".join(f"{k}={by_kind[k]}" for k in sorted(by_kind)) or "none")
        + f". NOISY intrinsic caps parsed from klog.rs: {totals['noisy_tags']} tags.",
        "",
        "| File | Line | Fn | Kind | Tag | Cadence | Text |",
        "|---|---|---|---|---|---|---|",
    ]
    for violation in report["violations"]:
        lines.append(
            f"| `{violation['file']}` | {violation['line']} | `{violation['fn']}` "
            f"| {violation['kind']} | {violation['tag'] or '-'} "
            f"| {violation['cadence']} | `{violation['text']}` |"
        )
    if not report["violations"]:
        lines.append("| - | - | - | - | - | - | - |")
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
        help="exit 1 on any new violation (or when the baseline is absent)",
    )
    args = parser.parse_args(argv)
    report = audit_klog_budget(args.root, args.baseline)
    if args.write_baseline:
        target = args.baseline or (args.root.resolve() / DEFAULT_BASELINE)
        count = write_baseline(report, target)
        report = audit_klog_budget(args.root, args.baseline)
        print(f"wrote baseline {target} ({count} violations)")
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
            f"[{verdict}] klog budget: files={totals['files_scanned']} "
            f"sites={totals['sites']} violations={totals['violations']} "
            f"baselined={totals['baselined_violations']} new={totals['new_violations']} "
            f"stale_baseline={totals['baseline_stale']} "
            f"baseline_present={report['baseline_present']}"
        )
        for violation in report["new_violations"]:
            print(
                f"  [NEW] {violation['file']}:{violation['line']} "
                f"{violation['fn']} [{violation['kind']}] "
                f"cadence={violation['cadence']} tag={violation['tag'] or '-'}: "
                f"{violation['text']}"
            )
    if args.strict and (report["new_violations"] or not report["baseline_present"]):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
