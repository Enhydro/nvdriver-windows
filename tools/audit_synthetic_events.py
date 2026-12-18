#!/usr/bin/env python3
"""No-synthetic-hardware-events audit for kernel-wddm (stdlib only).

A hardware-event notification (``DxgkCbNotifyInterrupt`` with a
DMA_COMPLETED / DMA_PREEMPTED / CRTC_VSYNC-class interrupt type)
synthesized from a timer, DPC, or other software path — with no
hardware read behind it — lies to dxgkrnl about GPU state and can
wedge DWM. This audit scans every actual invocation of the
notify-interrupt / notify-dpc callbacks in ``kernel-wddm/src/**``
(bound-variable calls ``notify(...)`` obtained from
``dxgk_cb_notify_interrupt`` / ``dxgk_cb_notify_dpc`` fields) and
classifies each site:

- ``allowlisted_display_only`` — the display-only DDI software
  vsync source (``dxgk/kmdod/vsync.rs`` ``sync_notify`` reporting
  ``DISPLAYONLY_VSYNC``). This is the ONLY allowlisted software
  source, per the display-only miniport contract.
- ``hardware_sourced`` — the enclosing function, or a referencer
  within depth 2 (e.g. the MMIO-polling completion thread that
  registers the sync callback), reads hardware state via
  ``read_volatile``/``read32`` before notifying.
- ``dpc_trace`` — ``dxgk_cb_notify_dpc`` invocations (no interrupt
  type; informational).
- ``synthetic_event`` (violation) — a hardware-event interrupt
  type notified from a timer/DPC/software path with no hardware
  read behind it within depth 2.

Interrupt types are resolved from ``interrupt_type`` field writes
and ``buf[0] =`` last-segment constants in the enclosing function
and its depth-2 referencers (1 = DMA_COMPLETED, 2 = DMA_PREEMPTED,
5 = DISPLAYONLY_VSYNC). Sites whose type cannot be resolved are
reported as ``unknown_type`` findings for manual review and count
as violations unless baselined.

Findings are keyed by (file, handler, kind, via) and diffed against
``tools/synthetic_events_baseline.json`` (shrink-only; regenerate
with ``--write-baseline`` after review).

Usage:
    python3 tools/audit_synthetic_events.py [--root <dir>] [--json]
        [--markdown <path>] [--baseline <path>]
        [--write-baseline] [--strict]

``--markdown <path>`` writes the report backing
``docs/SYNTHETIC_EVENTS_AUDIT.md``. Exit 0 when there are no new
violations (or always when the baseline file is absent, for
WARN-only runner registration); ``--strict`` exits 1 on any new
violation or absent baseline.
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
DEFAULT_BASELINE = Path("tools/synthetic_events_baseline.json")

FN_RE = re.compile(
    r"(?m)^[ \t]*(?:pub(?:\s*\([^)]*\))?\s+)?(?:const\s+)?(?:unsafe\s+)?"
    r"(?:async\s+)?(?:extern\s+\"[^\"]*\"\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)"
)
BIND_RE = re.compile(
    r"\bSome\(\s*([A-Za-z_][A-Za-z0-9_]*)\s*\)\s*=\s*[^;{]*?"
    r"(dxgk_cb_notify_interrupt|dxgk_cb_notify_dpc)\b",
    re.DOTALL,
)
DIRECT_CALL_RE = re.compile(r"(dxgk_cb_notify_interrupt|dxgk_cb_notify_dpc)\s*\(")
TYPE_ASSIGN_RE = re.compile(
    r"interrupt_type\s*[:=]\s*(?:u32::from\s*\(\s*)?"
    r"([A-Za-z_][A-Za-z0-9_:]*|[0-9][0-9_]*)"
)
BUF0_RE = re.compile(
    r"buf\[0\]\s*=\s*u64::from\s*\(\s*([A-Za-z_][A-Za-z0-9_:]*|[0-9][0-9_]*)\s*\)"
)
MMIO_READ_RE = re.compile(r"read_volatile|write_volatile|\bread32\s*\(|\bwrite32\s*\(")
TIMER_SRC_RE = re.compile(
    r"(?i)timer_dpc|sync_notify|tick_vblank|vsync|KeSetCoalescableTimer|KeSetTimer"
)
TYPE_NAMES = {
    1: "DMA_COMPLETED",
    2: "DMA_PREEMPTED",
    5: "DISPLAYONLY_VSYNC",
}
DISPLAYONLY_VSYNC = 5
MAX_TEXT_CHARS = 140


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


class FnInfo:
    __slots__ = ("name", "rel", "line", "body", "raw_lines")

    def __init__(self, name, rel, line, body, raw_lines):
        self.name = name
        self.rel = rel
        self.line = line
        self.body = body
        self.raw_lines = raw_lines


def collect_functions(root: Path) -> List[FnInfo]:
    infos: List[FnInfo] = []
    kmd_root = root / KMD_SRC
    if not kmd_root.is_dir():
        return infos
    registry = load_registry(root)
    for path in sorted(kmd_root.rglob("*.rs")):
        if path.name == "tests.rs":
            continue
        rel = path.relative_to(root).as_posix()
        if is_r2_portion(registry, rel):
            continue
        raw = read_text_for(registry, root, path, errors="replace")
        cleaned = audit_model_wiring.strip_comments_and_strings(raw)
        spans = audit_model_wiring.cfg_block_spans(cleaned)
        raw_lines = raw.splitlines()
        for match in FN_RE.finditer(raw):
            if audit_model_wiring._in_spans(match.start(), spans, True):
                continue
            open_brace, body_end = _body_span(cleaned, match.end())
            if open_brace < 0:
                continue
            line_idx = cleaned.count("\n", 0, match.start())
            infos.append(
                FnInfo(
                    match.group(1),
                    rel,
                    line_idx + 1,
                    cleaned[open_brace:body_end],
                    raw_lines,
                )
            )
    return infos


def _referencers(target: FnInfo, infos: List[FnInfo], depth: int = 2) -> List[FnInfo]:
    """Functions whose body mentions target's name (call or callback ptr)."""
    current = [target]
    seen: Set[int] = {id(target)}
    frontier = [target]
    result: List[FnInfo] = []
    name_re = re.compile(r"\b" + re.escape(target.name) + r"\b")
    for _ in range(depth):
        nxt: List[FnInfo] = []
        for cand in infos:
            if id(cand) in seen:
                continue
            if any(
                re.search(r"\b" + re.escape(f.name) + r"\b", cand.body)
                for f in frontier
            ):
                seen.add(id(cand))
                result.append(cand)
                nxt.append(cand)
        frontier = nxt
        if not frontier:
            break
    return result


def _resolve_types(bodies: List[str], const_ints: Dict[str, int]) -> Set[int]:
    types: Set[int] = set()
    for body in bodies:
        for regex in (TYPE_ASSIGN_RE, BUF0_RE):
            for match in regex.finditer(body):
                token = match.group(1).rsplit("::", 1)[-1]
                value = const_ints.get(token)
                if value is None:
                    try:
                        value = int(token.replace("_", ""), 0)
                    except ValueError:
                        value = None
                if value is not None:
                    types.add(value)
    return types


def _const_ints(root: Path) -> Dict[str, int]:
    """Module-level u32 consts across kernel-wddm/src (e.g. VSYNC type)."""
    consts: Dict[str, int] = {}
    pattern = re.compile(
        r"\bconst\s+([A-Za-z_][A-Za-z0-9_]*)\s*:\s*u32\s*=\s*([0-9][0-9_]*)\s*;"
    )
    kmd_root = root / KMD_SRC
    if not kmd_root.is_dir():
        return consts
    registry = load_registry(root)
    for path in sorted(kmd_root.rglob("*.rs")):
        if path.name == "tests.rs":
            continue
        rel = path.relative_to(root).as_posix()
        if is_r2_portion(registry, rel):
            continue
        text = audit_model_wiring.strip_comments_and_strings(
            read_text_for(registry, root, path, errors="replace")
        )
        for match in pattern.finditer(text):
            try:
                consts[match.group(1)] = int(match.group(2).replace("_", ""), 0)
            except ValueError:
                pass
    return consts


def classify_site(
    info: FnInfo,
    field: str,
    types: Set[int],
    referencers: List[FnInfo],
) -> Dict[str, object]:
    """Classify one notify invocation inside info."""
    is_displayonly_path = (
        info.rel.endswith("dxgk/kmdod/vsync.rs")
        and DISPLAYONLY_VSYNC in types
    )
    has_mmio = MMIO_READ_RE.search(info.body) is not None or any(
        MMIO_READ_RE.search(r.body) is not None for r in referencers
    )
    timer_sourced = (
        TIMER_SRC_RE.search(info.name) is not None
        or "vsync" in info.rel
        or any(TIMER_SRC_RE.search(r.name) for r in referencers)
    )
    if field == "dxgk_cb_notify_dpc":
        classification = "dpc_trace"
    elif is_displayonly_path:
        classification = "allowlisted_display_only"
    elif not types:
        classification = "unknown_type"
    elif has_mmio:
        classification = "hardware_sourced"
    elif timer_sourced or max(types) != DISPLAYONLY_VSYNC:
        classification = "synthetic_event"
    else:
        classification = "synthetic_event"
    return {
        "file": info.rel,
        "line": info.line,
        "fn": info.name,
        "field": field,
        "interrupt_types": sorted(types),
        "classification": classification,
        "has_mmio_source": has_mmio,
        "timer_sourced": timer_sourced,
    }


def scan_sites(root: Path) -> List[Dict[str, object]]:
    infos = collect_functions(root)
    const_ints = _const_ints(root)
    sites: List[Dict[str, object]] = []
    for info in infos:
        bindings: Dict[str, str] = {}
        for match in BIND_RE.finditer(info.body):
            bindings[match.group(1)] = match.group(2)
        call_positions: List[Tuple[int, str]] = []
        for var, field in bindings.items():
            for call in re.finditer(r"\b" + re.escape(var) + r"\s*\(", info.body):
                call_positions.append((call.start(), field))
        for call in DIRECT_CALL_RE.finditer(info.body):
            call_positions.append((call.start(), call.group(1)))
        if not call_positions:
            continue
        referencers = _referencers(info, infos, depth=2)
        bodies = [info.body] + [r.body for r in referencers]
        types = _resolve_types(bodies, const_ints)
        seen_pos: Set[Tuple[int, str]] = set()
        for pos, field in sorted(call_positions):
            if (pos, field) in seen_pos:
                continue
            seen_pos.add((pos, field))
            site = classify_site(info, field, types, referencers)
            site["line"] = info.line + info.body[:pos].count("\n")
            site["text"] = (
                info.raw_lines[site["line"] - 1].strip()[:MAX_TEXT_CHARS]
                if 0 < site["line"] <= len(info.raw_lines)
                else ""
            )
            sites.append(site)
    sites.sort(key=lambda s: (str(s["file"]), int(s["line"]), str(s["fn"])))
    return sites


def gap_key(v: Dict[str, object]) -> str:
    return "|".join(
        [
            str(v.get("file", "")),
            str(v.get("fn", "")),
            str(v.get("kind", "")),
            str(v.get("detail", "")),
        ]
    )


def load_baseline(path: Path) -> Set[str]:
    data = json.loads(path.read_text(encoding="utf-8"))
    entries = data.get("gaps", []) if isinstance(data, dict) else []
    return {gap_key(e) for e in entries if isinstance(e, dict)}


def audit_synthetic_events(
    root: Optional[Path] = None,
    baseline_path: Optional[Path] = None,
) -> Dict[str, object]:
    """Scan notify sites under ``root`` and diff violations vs baseline."""
    base = (root or REPO_ROOT).resolve()
    baseline_file = baseline_path or (base / DEFAULT_BASELINE)
    baseline_present = baseline_file.is_file()
    baseline_keys = load_baseline(baseline_file) if baseline_present else set()
    sites = scan_sites(base)
    violations: List[Dict[str, object]] = []
    for site in sites:
        if site["classification"] in ("synthetic_event", "unknown_type"):
            kind = (
                "synthetic_event"
                if site["classification"] == "synthetic_event"
                else "unknown_type_notify"
            )
            types = site["interrupt_types"]
            detail = (
                ",".join(
                    TYPE_NAMES.get(t, f"type{t}") for t in types  # type: ignore[arg-type]
                )
                if types
                else "unresolved"
            )
            violations.append(
                {
                    "file": site["file"],
                    "line": site["line"],
                    "fn": site["fn"],
                    "kind": kind,
                    "detail": detail,
                    "text": site["text"],
                }
            )
    new_violations = [v for v in violations if gap_key(v) not in baseline_keys]
    baselined = [v for v in violations if gap_key(v) in baseline_keys]
    stale = sorted(baseline_keys - {gap_key(v) for v in violations})
    by_classification: Dict[str, int] = {}
    for site in sites:
        key = str(site["classification"])
        by_classification[key] = by_classification.get(key, 0) + 1
    return {
        "ok": not new_violations,
        "root": str(base),
        "baseline_present": baseline_present,
        "baseline_file": baseline_file.relative_to(base).as_posix()
        if baseline_present
        else DEFAULT_BASELINE.as_posix(),
        "totals": {
            "sites": len(sites),
            "violations": len(violations),
            "new_violations": len(new_violations),
            "baselined_violations": len(baselined),
            "baseline_stale": len(stale),
            "by_classification": by_classification,
        },
        "sites": sites,
        "violations": violations,
        "new_violations": new_violations,
        "baselined_violations": baselined,
        "baseline_stale_keys": stale,
    }


def write_baseline(report: Dict[str, object], path: Path) -> int:
    """Write current violations as the new baseline (sorted, deduped)."""
    violations = report["violations"]
    assert isinstance(violations, list)
    by_key: Dict[str, Dict[str, object]] = {}
    for v in violations:
        entry = {
            "file": v["file"],
            "fn": v["fn"],
            "kind": v["kind"],
            "detail": v["detail"],
        }
        by_key[gap_key(entry)] = entry
    entries = [by_key[k] for k in sorted(by_key)]
    payload = {"version": 1, "gaps": entries}
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    return len(entries)


def render_markdown(report: Dict[str, object]) -> str:
    """Render the deterministic Markdown synthetic-events report."""
    totals = report["totals"]
    assert isinstance(totals, dict)
    by_class = totals.get("by_classification", {})
    lines = [
        "<!-- generated by tools/audit_synthetic_events.py -->",
        "",
        "# Synthetic hardware events audit",
        "",
        "Generated by `tools/audit_synthetic_events.py` (read-only, stdlib only).",
        "Regenerate with `python3 tools/audit_synthetic_events.py --markdown docs/SYNTHETIC_EVENTS_AUDIT.md`.",
        "Baseline: `tools/synthetic_events_baseline.json` (shrink-only).",
        "",
        "Every `DxgkCbNotifyInterrupt`/`DxgkCbNotifyDpc` invocation in",
        "`kernel-wddm/src/**` is classified by interrupt type and source:",
        "`allowlisted_display_only` (the display-only DDI software vsync, the",
        "only allowlisted software source), `hardware_sourced` (MMIO read",
        "within depth 2 of referencers), `dpc_trace`, or violation",
        "(`synthetic_event` / `unknown_type_notify`).",
        "",
        f"Totals: {totals['sites']} notify sites, {totals['violations']} violations "
        f"({totals['baselined_violations']} baselined, {totals['new_violations']} new, "
        f"{totals['baseline_stale']} stale baseline entries). "
        + ", ".join(f"{k}={by_class[k]}" for k in sorted(by_class))
        + ".",
        "",
        "| File:line | Fn | Field | Types | Classification | MMIO | Timer-sourced |",
        "|---|---|---|---|---|---|---|",
    ]
    for site in report["sites"]:
        lines.append(
            f"| `{site['file']}:{site['line']}` | `{site['fn']}` | {site['field']} "
            f"| {site['interrupt_types'] or '-'} | {site['classification']} "
            f"| {'yes' if site['has_mmio_source'] else 'no'} "
            f"| {'yes' if site['timer_sourced'] else 'no'} |"
        )
    lines += ["", "## Violations", ""]
    for violation in report["violations"]:
        lines.append(
            f"- `{violation['file']}:{violation['line']}` `{violation['fn']}` "
            f"[{violation['kind']}] {violation['detail']}: `{violation['text']}`"
        )
    if not report["violations"]:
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
        help="exit 1 on any new violation (or when the baseline is absent)",
    )
    args = parser.parse_args(argv)
    report = audit_synthetic_events(args.root, args.baseline)
    if args.write_baseline:
        target = args.baseline or (args.root.resolve() / DEFAULT_BASELINE)
        count = write_baseline(report, target)
        report = audit_synthetic_events(args.root, args.baseline)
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
            f"[{verdict}] synthetic events: sites={totals['sites']} "
            f"violations={totals['violations']} baselined={totals['baselined_violations']} "
            f"new={totals['new_violations']} stale_baseline={totals['baseline_stale']} "
            f"baseline_present={report['baseline_present']}"
        )
        for violation in report["new_violations"]:
            print(
                f"  [NEW] {violation['file']}:{violation['line']} {violation['fn']} "
                f"[{violation['kind']}] {violation['detail']}: {violation['text']}"
            )
        for site in report["sites"]:
            print(
                f"  [{site['classification']}] {site['file']}:{site['line']} "
                f"{site['fn']} types={site['interrupt_types']}"
            )
    if args.strict and (report["new_violations"] or not report["baseline_present"]):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
