#!/usr/bin/env python3
"""Debug-break & halt-hazard audit (stdlib only, read-only).

A guest halt at a ``DbgBreakPoint`` during a kd poll (HANDOFF
0a187) is the motivating incident: any reachable break-in emission
in the driver can freeze the guest when a debugger is attached.
This audit scans ``kernel-wddm/src/**`` and the host-side
``tools/vmrun`` scripts for:

- break emission: ``DbgBreakPoint``, ``DbgBreakPointWithStatus``,
  ``KdBreakPoint``, ``__debugbreak``, ``int3`` — reachable sites are
  violations (``debug_break``); FFI declarations in nt.rs are
  inventoried as declaration sites, not violations.
- ``KeBugCheck*`` calls classified by reason code and gate:
  the panic handler (``kernel_panic`` ->
  ``NVWIN_PANIC_BUGCHECK``) is by-design terminal handling; any
  other call site is a ``bugcheck_call`` violation.
- ``DbgPrint*`` at DISPATCH_LEVEL or above (documented IRQL of the
  enclosing fn, or an interrupt/DPC fn): ``dbgprint_high_irql``.
  PASSIVE_LEVEL DbgPrint sites (incl. budget-guarded poll logging)
  are informational.
- kd/WinDbg/QEMU break-in command templates in ``tools/vmrun``
  (``.break``, ``inject-nmi``, ``system_reset``, ``usbreset``,
  ctrl+break spellings in a kd/monitor context) — the standing
  rule is *never NMI/KD break-in the guest*:
  ``kd_breakin_template`` violations.

Reachability: a site is ``reachable_from_ddi`` when its enclosing
function is a DDI handler/callback or is called (depth <= 4) from
one. Every site records file:line, enclosing fn, gate tokens found
before it in the body (debugger-present checks, poll counters,
hw_gate permits), documented IRQL, and a verdict.

Violations are keyed by (file, fn, kind, detail) and diffed against
``tools/debug_break_baseline.json`` (shrink-only).

Usage:
    python3 tools/audit_debug_break_sites.py [--root <dir>] [--json]
        [--markdown <path>] [--baseline <path>]
        [--write-baseline] [--strict]

``--markdown <path>`` writes the report backing
``docs/DEBUG_BREAK_AUDIT.md``. Exit 0 when there are no new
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
VMRUN_DIR = Path("tools/vmrun")
DEFAULT_BASELINE = Path("tools/debug_break_baseline.json")
MAX_DEPTH = 4

FN_RE = re.compile(
    r"(?m)^[ \t]*(?:pub(?:\s*\([^)]*\))?\s+)?(?:const\s+)?(?:unsafe\s+)?"
    r"(?:async\s+)?(?:extern\s+\"[^\"]*\"\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)"
)
BREAK_CALL_RE = re.compile(
    r"\b(DbgBreakPointWithStatus|DbgBreakPoint|KdBreakPoint|__debugbreak)\s*\("
)
INT3_RE = re.compile(r"\b(int3|__int3)\b")
BUGCHECK_RE = re.compile(r"\b(KeBugCheck\w*)\s*\(")
DBGPRINT_RE = re.compile(r"\b(DbgPrint\w*)\s*\(")
IRQL_COMMENT_RE = re.compile(r"IRQL\s*:")
LEVEL_RE = re.compile(r"\b(PASSIVE_LEVEL|APC_LEVEL|DISPATCH_LEVEL|DIRQL|HIGH_LEVEL)\b")
LEVEL_RANK = {
    "PASSIVE_LEVEL": 0,
    "APC_LEVEL": 1,
    "DISPATCH_LEVEL": 2,
    "DIRQL": 3,
    "HIGH_LEVEL": 4,
}
GATE_TOKEN_RES = (
    ("debugger-present-check", re.compile(r"KdRefreshDebuggerNotPresent|KdDebuggerEnabled|KdDebuggerNotPresent")),
    ("poll-counter", re.compile(r"fetch_add\s*\(")),
    ("hw_gate", re.compile(r"hw_gate|G5MutationPermit|evo_mutation_permit")),
    ("cfg-gate", re.compile(r"#\[cfg\(")),
)
KD_BREAKIN_RE = re.compile(
    r"(?i)(\.break\b|inject[-_ ]?nmi|system_reset|usbreset|"
    r"ctrl\s*\+\s*break|send[-_ ]nmi|nmi[-_ ]inject)"
)
KD_CONTEXT_RE = re.compile(r"(?i)\b(kd|kdnet|windbg|cdb|ntsd|qemu|monitor|hmp)\b")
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
    __slots__ = ("name", "rel", "line", "body", "raw_lines", "is_handler", "calls", "is_decl")

    def __init__(self, name, rel, line, body, raw_lines, is_handler, is_decl):
        self.name = name
        self.rel = rel
        self.line = line
        self.body = body
        self.raw_lines = raw_lines
        self.is_handler = is_handler
        self.is_decl = is_decl
        self.calls: Set[str] = set(re.findall(r"([A-Za-z_][A-Za-z0-9_]*)\s*\(", body))


def collect_functions(root: Path) -> Dict[str, List[FnInfo]]:
    by_name: Dict[str, List[FnInfo]] = {}
    kmd_root = root / KMD_SRC
    if not kmd_root.is_dir():
        return by_name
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
            is_decl = open_brace < 0
            if is_decl:
                body = ""
            else:
                body = cleaned[open_brace:body_end]
            name = match.group(1)
            line_idx = cleaned.count("\n", 0, match.start())
            preceding = raw_lines[max(0, line_idx - 8):line_idx]
            is_handler = (
                name.startswith("dxgk_ddi_")
                or 'extern "system"' in raw[match.start():match.end()]
                or re.search(r"(?i)\bcallback\b", "\n".join(preceding)) is not None
                or re.search(r"(?i)interrupt|_dpc\b|dpc_", name) is not None
            )
            info = FnInfo(name, rel, line_idx + 1, body, raw_lines, is_handler, is_decl)
            by_name.setdefault(name, []).append(info)
    return by_name


def _reachable_from_handlers(by_name: Dict[str, List[FnInfo]]) -> Set[int]:
    seen: Set[int] = set()
    frontier: List[FnInfo] = []
    for infos in by_name.values():
        for info in infos:
            if info.is_handler and not info.is_decl:
                seen.add(id(info))
                frontier.append(info)
    for _ in range(MAX_DEPTH):
        nxt: List[FnInfo] = []
        for info in frontier:
            for callee_name in info.calls:
                for callee in by_name.get(callee_name, []):
                    if id(callee) not in seen:
                        seen.add(id(callee))
                        nxt.append(callee)
        frontier = nxt
        if not frontier:
            break
    return seen


def _documented_irql(raw_lines: List[str], line_idx: int, body_first: List[str], module_lines: List[str]) -> Optional[str]:
    best: Optional[str] = None
    preceding: List[str] = []
    idx = line_idx - 1
    while idx >= 0 and (
        raw_lines[idx].strip().startswith("//")
        or raw_lines[idx].strip().startswith("#[")
    ):
        preceding.append(raw_lines[idx])
        idx -= 1
    for line in preceding + body_first + module_lines:
        if not IRQL_COMMENT_RE.search(line):
            continue
        for level in LEVEL_RE.findall(line):
            if best is None or LEVEL_RANK[level] > LEVEL_RANK[best]:
                best = level
    return best


def _gates_before(body_prefix: str) -> List[str]:
    return [label for label, regex in GATE_TOKEN_RES if regex.search(body_prefix)]


def scan_kernel(root: Path, by_name: Dict[str, List[FnInfo]], reachable: Set[int]) -> Tuple[List[Dict[str, object]], List[Dict[str, object]]]:
    sites: List[Dict[str, object]] = []
    violations: List[Dict[str, object]] = []
    for infos in by_name.values():
        for info in infos:
            body = info.body
            module_lines = [
                l for l in info.raw_lines[:32] if l.lstrip().startswith("//!")
            ]
            body_first = info.raw_lines[info.line:info.line + 8]
            irql = _documented_irql(info.raw_lines, info.line - 1, body_first, module_lines)
            is_panic_handler = "panic" in info.name.lower() or "PanicInfo" in body

            def record(pos: int, kind: str, detail: str, verdict: str, is_violation: bool) -> None:
                line_no = info.line + body[:pos].count("\n")
                site = {
                    "file": info.rel,
                    "line": line_no,
                    "fn": info.name,
                    "kind": kind,
                    "detail": detail,
                    "reachable_from_ddi": id(info) in reachable,
                    "gates": _gates_before(body[:pos]),
                    "irql": irql,
                    "verdict": verdict,
                    "text": (
                        info.raw_lines[line_no - 1].strip()[:MAX_TEXT_CHARS]
                        if 0 < line_no <= len(info.raw_lines)
                        else ""
                    ),
                }
                sites.append(site)
                if is_violation:
                    violations.append(
                        {
                            "file": info.rel,
                            "line": line_no,
                            "fn": info.name,
                            "kind": kind,
                            "detail": detail,
                            "text": site["text"],
                        }
                    )

            if info.is_decl:
                for pattern, kind in (
                    (BREAK_CALL_RE, "break_declaration"),
                    (BUGCHECK_RE, "bugcheck_declaration"),
                ):
                    for match in pattern.finditer(info.raw_lines[info.line - 1] if info.line - 1 < len(info.raw_lines) else ""):
                        record(0, kind, match.group(1), "declaration_only", False)
                continue

            for match in BREAK_CALL_RE.finditer(body):
                record(
                    match.start(),
                    "debug_break",
                    match.group(1),
                    "reachable_break_emission" if id(info) in reachable else "unreachable_break_emission",
                    id(info) in reachable,
                )
            for match in INT3_RE.finditer(body):
                record(
                    match.start(),
                    "debug_break",
                    match.group(1),
                    "reachable_break_emission" if id(info) in reachable else "unreachable_break_emission",
                    id(info) in reachable,
                )
            for match in BUGCHECK_RE.finditer(body):
                if is_panic_handler:
                    code_match = re.search(r"KeBugCheck\w*\s*\(\s*([A-Za-z_][A-Za-z0-9_:]*)", body[match.start():match.start() + 80])
                    record(
                        match.start(),
                        "bugcheck_panic_handler",
                        code_match.group(1) if code_match else match.group(1),
                        "by_design_panic_handler",
                        False,
                    )
                else:
                    record(
                        match.start(),
                        "bugcheck_call",
                        match.group(1),
                        "ungated_bugcheck",
                        True,
                    )
            high_irql = (
                irql is not None and LEVEL_RANK[irql] >= LEVEL_RANK["DISPATCH_LEVEL"]
            ) or re.search(r"(?i)interrupt|_dpc\b|dpc_", info.name) is not None
            for match in DBGPRINT_RE.finditer(body):
                record(
                    match.start(),
                    "dbgprint_high_irql" if high_irql else "dbgprint",
                    match.group(1),
                    "high_irql_dbgprint" if high_irql else "passive_ok",
                    high_irql,
                )
    return sites, violations


def scan_vmrun(root: Path) -> Tuple[List[Dict[str, object]], List[Dict[str, object]]]:
    sites: List[Dict[str, object]] = []
    violations: List[Dict[str, object]] = []
    vmrun = root / VMRUN_DIR
    if not vmrun.is_dir():
        return sites, violations
    for path in sorted(vmrun.rglob("*.py")):
        rel = path.relative_to(root).as_posix()
        for line_no, line in enumerate(
            path.read_text(encoding="utf-8", errors="replace").splitlines(), start=1
        ):
            match = KD_BREAKIN_RE.search(line)
            if not match:
                continue
            in_kd_context = KD_CONTEXT_RE.search(line) is not None
            detail = match.group(0)
            site = {
                "file": rel,
                "line": line_no,
                "fn": "<vmrun-template>",
                "kind": "kd_breakin_template",
                "detail": detail,
                "reachable_from_ddi": False,
                "gates": [],
                "irql": None,
                "verdict": "kd_breakin_template" if in_kd_context else "prose_mention",
                "text": line.strip()[:MAX_TEXT_CHARS],
            }
            sites.append(site)
            if in_kd_context:
                violations.append(
                    {
                        "file": rel,
                        "line": line_no,
                        "fn": "<vmrun-template>",
                        "kind": "kd_breakin_template",
                        "detail": detail,
                        "text": site["text"],
                    }
                )
    return sites, violations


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


def audit_debug_break_sites(
    root: Optional[Path] = None,
    baseline_path: Optional[Path] = None,
) -> Dict[str, object]:
    """Scan kernel + vmrun break hazards under ``root`` vs baseline."""
    base = (root or REPO_ROOT).resolve()
    baseline_file = baseline_path or (base / DEFAULT_BASELINE)
    baseline_present = baseline_file.is_file()
    baseline_keys = load_baseline(baseline_file) if baseline_present else set()
    by_name = collect_functions(base)
    reachable = _reachable_from_handlers(by_name)
    sites, violations = scan_kernel(base, by_name, reachable)
    vm_sites, vm_violations = scan_vmrun(base)
    sites.extend(vm_sites)
    violations.extend(vm_violations)
    sites.sort(key=lambda s: (str(s["file"]), int(s["line"]), str(s["fn"])))
    violations.sort(
        key=lambda v: (str(v["file"]), str(v["fn"]), str(v["kind"]), str(v["detail"]))
    )
    deduped: List[Dict[str, object]] = []
    seen: Set[str] = set()
    for violation in violations:
        key = gap_key(violation)
        if key not in seen:
            seen.add(key)
            deduped.append(violation)
    violations = deduped
    new_violations = [v for v in violations if gap_key(v) not in baseline_keys]
    baselined = [v for v in violations if gap_key(v) in baseline_keys]
    stale = sorted(baseline_keys - {gap_key(v) for v in violations})
    by_kind: Dict[str, int] = {}
    for site in sites:
        by_kind[str(site["kind"])] = by_kind.get(str(site["kind"]), 0) + 1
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
            "by_kind": by_kind,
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
    """Render the deterministic Markdown debug-break report."""
    totals = report["totals"]
    assert isinstance(totals, dict)
    by_kind = totals.get("by_kind", {})
    lines = [
        "<!-- generated by tools/audit_debug_break_sites.py -->",
        "",
        "# Debug-break & halt-hazard audit",
        "",
        "Generated by `tools/audit_debug_break_sites.py` (read-only, stdlib only).",
        "Regenerate with `python3 tools/audit_debug_break_sites.py --markdown docs/DEBUG_BREAK_AUDIT.md`.",
        "Baseline: `tools/debug_break_baseline.json` (shrink-only).",
        "",
        "Every reachable break-in emission (DbgBreakPoint/KdBreakPoint/",
        "__debugbreak/int3), ungated KeBugCheck call, DISPATCH+ DbgPrint,",
        "and kd/QEMU break-in command template in `tools/vmrun` is a",
        "violation unless baselined. The panic-handler KeBugCheckEx",
        "(NVWIN_PANIC_BUGCHECK) is by-design terminal handling. Standing",
        "rule: never NMI/KD break-in the guest.",
        "",
        f"Totals: {totals['sites']} sites, {totals['violations']} violations "
        f"({totals['baselined_violations']} baselined, {totals['new_violations']} new, "
        f"{totals['baseline_stale']} stale baseline entries). "
        + ", ".join(f"{k}={by_kind[k]}" for k in sorted(by_kind))
        + ".",
        "",
        "| File:line | Fn | Kind | Detail | Reachable | Gates | IRQL | Verdict |",
        "|---|---|---|---|---|---|---|---|",
    ]
    for site in report["sites"]:
        lines.append(
            f"| `{site['file']}:{site['line']}` | `{site['fn']}` | {site['kind']} "
            f"| {site['detail']} | {'yes' if site['reachable_from_ddi'] else 'no'} "
            f"| {', '.join(site['gates']) or '-'} | {site['irql'] or '-'} | {site['verdict']} |"
        )
    lines += ["", "## Violations", ""]
    for violation in report["violations"]:
        lines.append(
            f"- `{violation['file']}:{violation['line']}` `{violation['fn']}` "
            f"[{violation['kind']}] {violation['detail']} — `{violation['text']}`"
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
    report = audit_debug_break_sites(args.root, args.baseline)
    if args.write_baseline:
        target = args.baseline or (args.root.resolve() / DEFAULT_BASELINE)
        count = write_baseline(report, target)
        report = audit_debug_break_sites(args.root, args.baseline)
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
            f"[{verdict}] debug-break audit: sites={totals['sites']} "
            f"violations={totals['violations']} baselined={totals['baselined_violations']} "
            f"new={totals['new_violations']} stale_baseline={totals['baseline_stale']} "
            f"baseline_present={report['baseline_present']}"
        )
        for violation in report["new_violations"]:
            print(
                f"  [NEW] {violation['file']}:{violation['line']} {violation['fn']} "
                f"[{violation['kind']}] {violation['detail']}"
            )
        for site in report["sites"]:
            print(
                f"  [{site['verdict']}] {site['file']}:{site['line']} {site['fn']} "
                f"kind={site['kind']} reachable={site['reachable_from_ddi']} "
                f"gates={site['gates']} irql={site['irql'] or '-'}"
            )
    if args.strict and (report["new_violations"] or not report["baseline_present"]):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
