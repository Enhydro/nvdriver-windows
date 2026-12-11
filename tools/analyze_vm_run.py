#!/usr/bin/env python3
"""Post-run analyzer for VM bring-up evidence (kd log + klog dump).

Inputs:

- ``--kdlog <path>``: a WinDbg/kd session log (plain text, e.g.
  ``C:\\kd*.log`` on vm-debugger). Extracts run health: bugcheck
  code/params (`*** Fatal System Error`, `BugCheck`,
  `VIDEO_TDR_FAILURE`), `Break instruction exception`,
  `Refreshing KD connection`, TDR codes (0x116/0x117), kd transport
  drops (`Transport link disconnected`), and driver load lines
  mentioning `nvdriver_wddm`.
- ``--klog <path>``: a klog ring dump as consumed by
  `tools/klog_summary.py` (parsed by importing that module — its
  parser is the single source of truth for the line formats).
  Reports the per-tag census (count, first/last line) and the last
  30 records verbatim.
- ``--expect <change-id>``: a planned-change ID from
  `tools/gen_vm_run_checklist.py` (e.g. ``P1-21-gate2``). Expected
  klog tags from that change's table row are marked SEEN/MISSING
  against the klog census, and the row's success/stop criteria text
  is printed verbatim. This tool never claims success itself —
  judgement stays human.
- ``--diff-against <path>``: compare the main klog census against
  another klog dump: tags appeared (only in the other run),
  disappeared (only in the main run), and changed counts.
- ``--handoff <path>``: optional HANDOFF.md reference; recorded in
  the report, with matching line numbers when ``--expect`` is set.

Output is Markdown to stdout by default (or ``--markdown``), or
structured JSON with ``--json``. Exit 0 on successful analysis
(health findings are data, not tool failure), 1 when ``--expect``
names an unknown change ID, 2 on missing/unreadable inputs.
Standard library only.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional

sys.path.insert(0, str(Path(__file__).resolve().parent))

import gen_vm_run_checklist  # noqa: E402
import klog_summary  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parent.parent

BUGCHECK_RE = re.compile(
    r"(?:Fatal System Error|BugCheck|VIDEO_TDR_FAILURE)\s*:?\s*(0x[0-9a-fA-F]+)?",
    re.IGNORECASE,
)
HEX_TOKEN_RE = re.compile(r"0x[0-9a-fA-F]+")
BREAK_RE = re.compile(r"Break instruction exception", re.IGNORECASE)
REFRESH_RE = re.compile(r"Refreshing KD connection", re.IGNORECASE)
TRANSPORT_RE = re.compile(r"Transport link disconnected", re.IGNORECASE)
DRIVER_LINE_RE = re.compile(r"nvdriver_wddm", re.IGNORECASE)
TDR_CODES = {"0x116", "0x117", "0x00000116", "0x00000117"}
KLOG_FIELD_RE = re.compile(r"\b([a-d])=0x([0-9a-fA-F]+)")


def analyze_kdlog(text: str) -> Dict[str, object]:
    """Run-health extraction from one kd/WinDbg session log text."""
    bugchecks: List[Dict[str, object]] = []
    break_lines: List[int] = []
    refresh_lines: List[int] = []
    transport_lines: List[int] = []
    driver_lines: List[Dict[str, object]] = []

    for lineno, line in enumerate(text.splitlines(), start=1):
        bug_match = BUGCHECK_RE.search(line)
        if bug_match:
            code = bug_match.group(1)
            params: List[str] = []
            if code:
                rest = line[bug_match.end():]
                params = HEX_TOKEN_RE.findall(rest)[:4]
            bugchecks.append(
                {
                    "line": lineno,
                    "code": code.lower() if code else None,
                    "params": [p.lower() for p in params],
                    "text": line.strip(),
                }
            )
        if BREAK_RE.search(line):
            break_lines.append(lineno)
        if REFRESH_RE.search(line):
            refresh_lines.append(lineno)
        if TRANSPORT_RE.search(line):
            transport_lines.append(lineno)
        if DRIVER_LINE_RE.search(line):
            driver_lines.append({"line": lineno, "text": line.strip()})

    tdr_codes = sorted(
        {
            str(b["code"])
            for b in bugchecks
            if b["code"] and str(b["code"]).lower() in TDR_CODES
        }
    )
    return {
        "bugcheck": bugchecks[0] if bugchecks else None,
        "bugchecks": bugchecks,
        "bugcheck_count": len(bugchecks),
        "break_instruction_count": len(break_lines),
        "break_instruction_lines": break_lines,
        "kd_refresh_count": len(refresh_lines),
        "kd_refresh_lines": refresh_lines,
        "transport_drop_count": len(transport_lines),
        "transport_drop_lines": transport_lines,
        "tdr_detected": bool(tdr_codes),
        "tdr_codes": tdr_codes,
        "driver_load_lines": driver_lines,
    }


def analyze_klog(text: str) -> Dict[str, object]:
    """Klog census + last-30 verbatim records via klog_summary."""
    summary = klog_summary.summarize_klog(text)
    records: List[Dict[str, object]] = []
    lines = text.splitlines()
    for lineno, line in enumerate(lines, start=1):
        parsed = klog_summary.parse_klog_line(line)
        if parsed:
            records.append(
                {"line": lineno, "tag": parsed["tag"], "kind": parsed["kind"], "text": line}
            )
    tags = [
        {
            "tag": entry["tag"],
            "count": entry["count"],
            "first_line": entry["first_line"],
            "last_line": entry["last_line"],
            "kinds": entry["kinds"],
        }
        for entry in summary["tags"]
    ]
    tag_counts = {str(entry["tag"]): int(entry["count"]) for entry in tags}
    counter_tags = (
        "ScanC", "QcfC", "PresHwQ", "SetVis", "SetVisN", "SetVisC",
        "SetVisD", "SetVisE", "SetVisI",
    )
    decoded_records: Dict[str, List[Dict[str, object]]] = {tag: [] for tag in counter_tags}
    for record in records:
        tag = str(record["tag"])
        if tag not in counter_tags:
            continue
        parsed = klog_summary.parse_klog_line(str(record["text"]))
        if parsed is None or parsed["kind"] != "record":
            continue
        rest = str(record["text"]).split(None, 1)[1]
        fields = {key: int(value, 16) for key, value in KLOG_FIELD_RE.findall(rest)}
        decoded_records[tag].append({"line": record["line"], "fields": fields})

    def latest(tag: str) -> Optional[Dict[str, object]]:
        return decoded_records[tag][-1] if decoded_records[tag] else None

    setvis_total = latest("SetVisN")
    setvis_source = latest("SetVisC")
    setvis_detail = latest("SetVisD")
    setvis_gap = latest("SetVisI")
    vis_false_src0 = int(setvis_source["fields"].get("a", 0)) if setvis_source else None
    vis_true_src0 = int(setvis_detail["fields"].get("b", 0)) if setvis_detail else None
    setvis_verdict = "INCONCLUSIVE"
    if vis_false_src0 is not None and vis_true_src0 is not None:
        setvis_verdict = "WARN_FALSE_ONLY" if vis_false_src0 > 0 and vis_true_src0 == 0 else "OBSERVED_TRUE"
    # Full-WDDM builds must not synthesize CRTC_VSYNC from the display-only timer.
    # KdVsync remains in the source for the isolated display-only path; absence is expected here.
    kd_vsync_count = tag_counts.get("KdVsync", 0)
    scan_sample = latest("ScanC")
    qcf_sample = latest("QcfC")
    pres_hwq_sample = latest("PresHwQ")
    observability = {
        "mode": "full_wddm_no_software_vsync",
        "kd_vsync": {
            "count": kd_vsync_count,
            "expectation": "0",
            "verdict": "EXPECTED_ABSENT" if kd_vsync_count == 0 else "UNEXPECTED_PRESENT",
            "note": "A KdVsync record comes from the display-only timer path; do not treat its absence as missing full-WDDM hardware VSync evidence.",
        },
        "ScanC": {
            "record_count": tag_counts.get("ScanC", 0),
            "latest": scan_sample,
            "absence": "INCONCLUSIVE_THROTTLED_EVERY_1024_CALLS",
        },
        "QcfC": {
            "record_count": tag_counts.get("QcfC", 0),
            "latest": qcf_sample,
            "absence": "INCONCLUSIVE_THROTTLED_EVERY_1024_CALLS",
        },
        "PresHwQ": {
            "record_count": tag_counts.get("PresHwQ", 0),
            "latest": pres_hwq_sample,
            "absence": "INCONCLUSIVE_LOGS_FIRST_SIX_VALID_CALLS_ONLY",
        },
        "SetVis": {
            "record_count": tag_counts.get("SetVis", 0),
            "sampled_total": setvis_total,
            "snapshot_records": {
                tag: latest(tag) for tag in ("SetVisC", "SetVisD", "SetVisE", "SetVisI")
            },
            "source0_false_count": vis_false_src0,
            "source0_true_count": vis_true_src0,
            "verdict": setvis_verdict,
            "absence": "INCONCLUSIVE_CAPPED_OR_RING_OVERWRITTEN",
            "counter_semantics": "SetVisN logs every 32 calls; SetVisC/D/E/I are cumulative snapshots every 1024 calls; SetVis records may be capped.",
            "gap_buckets_ms": (setvis_gap["fields"] if setvis_gap else None),
        },
        "completion_interpretation": "Counters describe DDI activity only. They do not prove a present completed or a hardware interrupt occurred.",
    }
    return {
        "total_lines": summary["total_lines"],
        "parsed_lines": summary["parsed_lines"],
        "unparsed_count": summary["unparsed_count"],
        "tags": tags,
        "last30": records[-30:],
        "display_observability": observability,
    }


def diff_censuses(main: Dict[str, object], other: Dict[str, object]) -> Dict[str, object]:
    """appeared (only in other) / disappeared (only in main) / changed."""
    main_counts = {str(t["tag"]): int(t["count"]) for t in main.get("tags", [])}  # type: ignore[attr-defined]
    other_counts = {str(t["tag"]): int(t["count"]) for t in other.get("tags", [])}  # type: ignore[attr-defined]
    appeared = {
        tag: other_counts[tag] for tag in sorted(other_counts) if tag not in main_counts
    }
    disappeared = {
        tag: main_counts[tag] for tag in sorted(main_counts) if tag not in other_counts
    }
    changed = {
        tag: {"main": main_counts[tag], "other": other_counts[tag]}
        for tag in sorted(set(main_counts) & set(other_counts))
        if main_counts[tag] != other_counts[tag]
    }
    return {"appeared": appeared, "disappeared": disappeared, "changed_count": changed}


def analyze_vm_run(
    kdlog_text: Optional[str] = None,
    klog_text: Optional[str] = None,
    expect_id: Optional[str] = None,
    root: Optional[Path] = None,
    diff_klog_text: Optional[str] = None,
    handoff_text: Optional[str] = None,
) -> Dict[str, object]:
    """Build the full run-analysis report from raw input texts."""
    scan_root = Path(root) if root is not None else REPO_ROOT
    health = analyze_kdlog(kdlog_text) if kdlog_text is not None else None
    klog = analyze_klog(klog_text) if klog_text is not None else None

    expect: Optional[Dict[str, object]] = None
    if expect_id is not None:
        change = gen_vm_run_checklist.find_change(scan_root, expect_id)
        if change is None:
            raise KeyError(expect_id)
        census = {str(t["tag"]): t for t in (klog or {}).get("tags", [])}  # type: ignore[attr-defined]
        tag_rows = []
        for tag in change["tags"]:
            entry = census.get(str(tag))
            tag_rows.append(
                {
                    "tag": tag,
                    "status": "SEEN" if entry else "MISSING",
                    "count": int(entry["count"]) if entry else 0,
                    "last_line": entry["last_line"] if entry else None,
                }
            )
        expect = {
            "id": change["id"],
            "doc": change["doc"],
            "row": change["row"],
            "title": change["title"],
            "criteria": change["criteria"],
            "tags": tag_rows,
        }

    diff = None
    if diff_klog_text is not None and klog is not None:
        diff = diff_censuses(klog, analyze_klog(diff_klog_text))

    handoff = None
    if handoff_text is not None:
        matching: List[int] = []
        if expect_id:
            for lineno, line in enumerate(handoff_text.splitlines(), start=1):
                if expect_id in line:
                    matching.append(lineno)
        handoff = {"matching_lines": matching}

    ok = True
    if health is not None and (health["bugcheck_count"] > 0 or health["transport_drop_count"] > 0):
        ok = False

    return {
        "ok": ok,
        "health": health,
        "klog": klog,
        "expect": expect,
        "diff": diff,
        "handoff": handoff,
    }


def render_markdown(report: Dict[str, object]) -> str:
    lines = [
        "# VM Run Analysis",
        "",
        "Generated by `tools/analyze_vm_run.py`. Evidence tags: `[A]` static "
        "extraction from log text. This report states what was seen; it "
        "never claims success itself — pass/fail judgement stays human.",
        "",
    ]
    health = report.get("health")
    if health is not None:
        lines.append("## Run Health (kdlog)")
        lines.append("")
        bugcheck = health["bugcheck"]
        if bugcheck:
            lines.append(
                f"- Bugcheck: `{bugcheck['code']}` params={bugcheck['params']} "
                f"at line {bugcheck['line']}: `{bugcheck['text']}`"
            )
        else:
            lines.append("- Bugcheck: none found")
        lines.append(f"- Break instruction exceptions: {health['break_instruction_count']}")
        lines.append(f"- KD refreshes: {health['kd_refresh_count']}")
        lines.append(f"- Transport drops: {health['transport_drop_count']}")
        lines.append(
            f"- TDR detected: {health['tdr_detected']} codes={health['tdr_codes']}"
        )
        lines.append("- Driver load lines (nvdriver_wddm):")
        if health["driver_load_lines"]:
            for entry in health["driver_load_lines"]:
                lines.append(f"  - line {entry['line']}: `{entry['text']}`")
        else:
            lines.append("  - none")
        lines.append("")

    klog = report.get("klog")
    if klog is not None:
        lines.append("## klog Tag Census")
        lines.append("")
        lines.append(
            f"Parsed {klog['parsed_lines']}/{klog['total_lines']} lines "
            f"(unparsed={klog['unparsed_count']})."
        )
        lines.append("")
        lines.append("| Tag | Count | First | Last | Kinds |")
        lines.append("|---|---|---|---|---|")
        for entry in klog["tags"]:
            kinds = ",".join(f"{k}:{v}" for k, v in sorted(entry["kinds"].items()))
            lines.append(
                f"| `{entry['tag']}` | {entry['count']} | {entry['first_line']} | "
                f"{entry['last_line']} | {kinds} |"
            )
        lines.append("")
        lines.append("### Last 30 Records (verbatim)")
        lines.append("")
        lines.append("```text")
        for record in klog["last30"]:
            lines.append(str(record["text"]))
        lines.append("```")
        lines.append("")
        obs = klog["display_observability"]
        lines.append("### Full-WDDM Display Counters")
        lines.append("")
        lines.append(
            f"- KdVsync: {obs['kd_vsync']['count']} records; "
            f"`{obs['kd_vsync']['verdict']}` (expected zero for this full-WDDM evidence mode)."
        )
        for tag in ("ScanC", "QcfC", "PresHwQ"):
            item = obs[tag]
            lines.append(
                f"- {tag}: {item['record_count']} records; missing samples are "
                f"inconclusive ({item['absence']})."
            )
        vis = obs["SetVis"]
        lines.append(
            f"- SetVis: {vis['record_count']} sampled records; snapshot verdict "
            f"`{vis['verdict']}`, source 0 false={vis['source0_false_count']}, "
            f"true={vis['source0_true_count']}."
        )
        lines.append(f"- {obs['completion_interpretation']}")
        lines.append("")

    expect = report.get("expect")
    if expect is not None:
        lines.append(f"## Expected Change: {expect['id']}")
        lines.append("")
        lines.append(f"Source: `{expect['doc']}` row {expect['row']} — {expect['title']}")
        lines.append("")
        lines.append("Success/stop criteria text (from the source table row):")
        lines.append("")
        lines.append(f"> {expect['criteria']}")
        lines.append("")
        lines.append("| Tag | Status | Count | Last line |")
        lines.append("|---|---|---|---|")
        for row in expect["tags"]:
            lines.append(
                f"| `{row['tag']}` | {row['status']} | {row['count']} | {row['last_line']} |"
            )
        lines.append("")
        lines.append(
            "This table states tags seen/missing and the criteria text only; "
            "whether the run succeeded is a human judgement."
        )
        lines.append("")

    diff = report.get("diff")
    if diff is not None:
        lines.append("## Census Diff (main vs --diff-against)")
        lines.append("")
        lines.append(f"- Appeared in other: {diff['appeared']}")
        lines.append(f"- Disappeared from main: {diff['disappeared']}")
        lines.append(f"- Changed counts: {diff['changed_count']}")
        lines.append("")

    handoff = report.get("handoff")
    if handoff is not None:
        lines.append("## HANDOFF.md")
        lines.append("")
        if report.get("expect") is not None:
            lines.append(
                f"Lines mentioning the expected change id: {handoff['matching_lines']}"
            )
        else:
            lines.append("Recorded as input (no --expect matching performed).")
        lines.append("")
    return "\n".join(lines)


def _read_text(path_str: str) -> str:
    return Path(path_str).read_text(encoding="utf-8-sig", errors="replace")


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Analyze a VM run: kd log health + klog census (+ diff/expectation)."
    )
    parser.add_argument("--kdlog", default=None, help="kd/WinDbg session log path")
    parser.add_argument("--klog", default=None, help="klog ring dump text path")
    parser.add_argument("--expect", default=None, help="planned change ID, e.g. P1-21-gate2")
    parser.add_argument("--diff-against", default=None,
                        help="second klog dump to diff counts against --klog")
    parser.add_argument("--handoff", default=None, help="optional HANDOFF.md path")
    parser.add_argument("--root", default=None, help="tree for --expect docs (default: repo root)")
    parser.add_argument("--json", action="store_true", help="print JSON report")
    parser.add_argument("--markdown", action="store_true",
                        help="print Markdown report (default output format)")
    args = parser.parse_args(argv)

    if not args.kdlog and not args.klog:
        parser.error("at least one of --kdlog / --klog is required")
    if args.diff_against and not args.klog:
        parser.error("--diff-against requires --klog")

    scan_root = Path(args.root) if args.root else REPO_ROOT
    try:
        kdlog_text = _read_text(args.kdlog) if args.kdlog else None
        klog_text = _read_text(args.klog) if args.klog else None
        diff_text = _read_text(args.diff_against) if args.diff_against else None
        handoff_text = _read_text(args.handoff) if args.handoff else None
    except OSError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2

    try:
        report = analyze_vm_run(
            kdlog_text=kdlog_text,
            klog_text=klog_text,
            expect_id=args.expect,
            root=scan_root,
            diff_klog_text=diff_text,
            handoff_text=handoff_text,
        )
    except KeyError:
        known = gen_vm_run_checklist.list_change_ids(scan_root)
        print(
            f"error: unknown change id {args.expect!r}\n"
            f"known ids: {', '.join(known)}",
            file=sys.stderr,
        )
        return 1

    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print(render_markdown(report))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
