#!/usr/bin/env python3
"""Gate parity/acceptance ledger audit (stdlib only, read-only).

Mechanically cross-checks the gate-claim docs
(``docs/GATE_STATUS.md``, ``docs/GATE_ACCEPTANCE_AUDIT.md``) against
``HANDOFF.md`` evidence tags:

- ``pass_without_vm_h_evidence``: a line claiming PASS / verified that
  cites a HANDOFF section (``§0aNNN``) whose section text carries
  neither a ``[VM]`` nor an ``[H]`` tag (or cites a section that does
  not exist in HANDOFF at all).
- ``h_claim_on_vm_run``: a ``[H]`` (bare-metal silicon) tag on a line
  that also describes a VFIO VM / guest run — `[H]` for a VM run is
  always a mis-tag (definition lines excluded).
- ``on_hardware_without_h``: the phrase "on hardware" in a scanned doc
  without an ``[H]`` tag on the same line (a VM run is not "on
  hardware" in the `[H]` sense, however it is phrased).
- ``gate6_claim_without_packet``: a gate-6 stage (6a-6d) claimed
  PASS/done/verified on a line with no ``packet:PASS`` reference —
  the ledger cannot mark 6a-6d done without a PASS packet verdict
  from ``tools/audit_gate6_packet.py`` behind the claim (H2-4).

Violations are keyed by (file, kind, detail) and diffed against
``tools/gate_ledger_baseline.json`` (shrink-only): fix the doc, then
shrink the baseline by regenerating it.

Usage:
    python3 tools/audit_gate_ledger.py [--root <dir>] [--json]
        [--markdown <path>] [--baseline <path>]
        [--write-baseline] [--strict]

``--markdown <path>`` writes the report backing
``docs/GATE_LEDGER.md``. Exit 0 when there are no new violations (or
always when the baseline file is absent, for WARN-only runner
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

HANDOFF = Path("HANDOFF.md")
CLAIM_DOCS = (Path("docs/GATE_STATUS.md"), Path("docs/GATE_ACCEPTANCE_AUDIT.md"))
ALL_DOCS = CLAIM_DOCS + (HANDOFF,)
DEFAULT_BASELINE = Path("tools/gate_ledger_baseline.json")

SECTION_RE = re.compile(r"(?m)^##\s+(0a\d+)\.")
CITE_RE = re.compile(r"§\s*(0a\d+)")
PASS_CLAIM_RE = re.compile(r"\bPASS\b|\bverified\b", re.IGNORECASE)
VM_CONTEXT_RE = re.compile(r"(?i)\b(VFIO|VM|guest)\b")
H_TAG_RE = re.compile(r"\[H\]")
VM_H_TAGS = ("[VM]", "[H]")
ON_HARDWARE_RE = re.compile(r"(?i)\bon hardware\b")
GATE6_STAGE_RE = re.compile(r"\b6([abcd])\b")
GATE6_CLAIM_RE = re.compile(r"\b((?-i:PASS)|passed|done|verified|completed)\b")
PACKET_PASS_RE = re.compile(r"packet:PASS|packet\s+PASS|gate6-packet\s+PASS", re.IGNORECASE)
H_DEFINITION_RE = re.compile(r"\[H\][^\n]{0,4}=|=\s*`?\[H\]`?")
MAX_TEXT_CHARS = 140


def parse_handoff_sections(root: Path) -> Dict[str, Dict[str, object]]:
    """Map HANDOFF §id -> {line, has_vm, has_h, tags}."""
    path = root / HANDOFF
    sections: Dict[str, Dict[str, object]] = {}
    if not path.is_file():
        return sections
    text = path.read_text(encoding="utf-8", errors="replace")
    matches = list(SECTION_RE.finditer(text))
    for idx, match in enumerate(matches):
        start = match.start()
        end = matches[idx + 1].start() if idx + 1 < len(matches) else len(text)
        body = text[start:end]
        line_no = text.count("\n", 0, start) + 1
        sections[match.group(1)] = {
            "line": line_no,
            "has_vm": "[VM]" in body,
            "has_h": "[H]" in body,
            "text": body[:MAX_TEXT_CHARS],
        }
    return sections


def _is_h_definition(line: str) -> bool:
    return H_DEFINITION_RE.search(line) is not None


def scan_claim_line(
    rel: str,
    line_no: int,
    line: str,
    sections: Dict[str, Dict[str, object]],
) -> Tuple[List[Dict[str, object]], List[Dict[str, object]]]:
    """Return (sites, violations) for one claim-doc line."""
    sites: List[Dict[str, object]] = []
    violations: List[Dict[str, object]] = []
    stripped = line.strip()

    def record(kind: str, detail: str, verdict: str, is_violation: bool) -> None:
        site = {
            "file": rel,
            "line": line_no,
            "kind": kind,
            "detail": detail,
            "verdict": verdict,
            "text": stripped[:MAX_TEXT_CHARS],
        }
        sites.append(site)
        if is_violation:
            violations.append(
                {
                    "file": rel,
                    "line": line_no,
                    "kind": kind,
                    "detail": detail,
                    "text": site["text"],
                }
            )

    # PASS / verified claims citing HANDOFF sections.
    if PASS_CLAIM_RE.search(line):
        for cite in CITE_RE.findall(line):
            section = sections.get(cite)
            if section is None:
                record(
                    "pass_without_vm_h_evidence",
                    f"{cite}/missing_section",
                    "cited_section_missing",
                    True,
                )
            elif section["has_vm"] or section["has_h"]:
                record(
                    "pass_claim",
                    cite,
                    "cited_section_has_vm_or_h",
                    False,
                )
            else:
                record(
                    "pass_without_vm_h_evidence",
                    cite,
                    "cited_section_no_vm_h",
                    True,
                )

    # [H] tag describing a VM/guest run.
    if H_TAG_RE.search(line) and VM_CONTEXT_RE.search(line) and not _is_h_definition(line):
        record(
            "h_claim_on_vm_run",
            "H_tag_with_vm_context",
            "h_on_vm_run",
            True,
        )
    elif H_TAG_RE.search(line) and not _is_h_definition(line):
        record("h_claim", "bare_metal_tag", "h_claim_unflagged", False)

    # Gate-6 stage claimed done without a PASS packet reference.
    if GATE6_CLAIM_RE.search(line):
        for suffix in GATE6_STAGE_RE.findall(line):
            stage = f"6{suffix}"
            if PACKET_PASS_RE.search(line):
                record(
                    "gate6_packet_claim",
                    stage,
                    "packet_pass_referenced",
                    False,
                )
            else:
                record(
                    "gate6_claim_without_packet",
                    stage,
                    "stage_claim_no_packet_pass",
                    True,
                )

    # "on hardware" without [H] on the same line.
    if ON_HARDWARE_RE.search(line):
        if H_TAG_RE.search(line):
            record(
                "hardware_phrase",
                "on_hardware_with_H",
                "hardware_phrase_ok",
                False,
            )
        else:
            record(
                "on_hardware_without_h",
                "on_hardware_no_H",
                "hardware_phrase_no_H",
                True,
            )

    return sites, violations


def gap_key(v: Dict[str, object]) -> str:
    return "|".join(
        [
            str(v.get("file", "")),
            str(v.get("kind", "")),
            str(v.get("detail", "")),
        ]
    )


def load_baseline(path: Path) -> Set[str]:
    data = json.loads(path.read_text(encoding="utf-8"))
    entries = data.get("gaps", []) if isinstance(data, dict) else []
    return {gap_key(e) for e in entries if isinstance(e, dict)}


def audit_gate_ledger(
    root: Optional[Path] = None,
    baseline_path: Optional[Path] = None,
) -> Dict[str, object]:
    """Cross-check gate claims in the claim docs against HANDOFF tags."""
    base = (root or REPO_ROOT).resolve()
    baseline_file = baseline_path or (base / DEFAULT_BASELINE)
    baseline_present = baseline_file.is_file()
    baseline_keys = load_baseline(baseline_file) if baseline_present else set()

    sections = parse_handoff_sections(base)

    sites: List[Dict[str, object]] = []
    violations: List[Dict[str, object]] = []
    for rel_path in CLAIM_DOCS:
        path = base / rel_path
        if not path.is_file():
            continue
        rel = rel_path.as_posix()
        for line_no, line in enumerate(
            path.read_text(encoding="utf-8", errors="replace").splitlines(),
            start=1,
        ):
            line_sites, line_violations = scan_claim_line(
                rel, line_no, line, sections
            )
            sites.extend(line_sites)
            violations.extend(line_violations)

    # HANDOFF itself: [H]-on-VM and "on hardware" phrase checks only
    # (PASS-claims in the log are primary evidence, not claims on it).
    handoff_path = base / HANDOFF
    if handoff_path.is_file():
        for line_no, line in enumerate(
            handoff_path.read_text(encoding="utf-8", errors="replace").splitlines(),
            start=1,
        ):
            if PASS_CLAIM_RE.search(line):
                continue
            line_sites, line_violations = scan_claim_line(
                HANDOFF.as_posix(), line_no, line, sections
            )
            # scan_claim_line may add PASS sites for cited lines; the
            # search above already skipped PASS lines, but the phrase
            # checks inside still ran — keep only non-PASS records.
            sites.extend(s for s in line_sites if s["kind"] != "pass_claim")
            violations.extend(
                v
                for v in line_violations
                if v["kind"] != "pass_without_vm_h_evidence"
            )

    sites.sort(key=lambda s: (str(s["file"]), int(s["line"]), str(s["kind"])))
    violations.sort(
        key=lambda v: (str(v["file"]), str(v["kind"]), str(v["detail"]))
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
    handoff_with_vm_h = sum(
        1 for s in sections.values() if s["has_vm"] or s["has_h"]
    )
    return {
        "ok": not new_violations,
        "root": str(base),
        "baseline_present": baseline_present,
        "baseline_file": baseline_file.relative_to(base).as_posix()
        if baseline_present
        else DEFAULT_BASELINE.as_posix(),
        "handoff_sections": len(sections),
        "handoff_sections_with_vm_h": handoff_with_vm_h,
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
    """Render the deterministic Markdown gate-ledger report."""
    totals = report["totals"]
    assert isinstance(totals, dict)
    by_kind = totals.get("by_kind", {})
    lines = [
        "<!-- generated by tools/audit_gate_ledger.py -->",
        "",
        "# Gate parity/acceptance ledger",
        "",
        "Generated by `tools/audit_gate_ledger.py` (read-only, stdlib only).",
        "Regenerate with `python3 tools/audit_gate_ledger.py --markdown docs/GATE_LEDGER.md`.",
        "Baseline: `tools/gate_ledger_baseline.json` (shrink-only).",
        "",
        "Cross-checks `docs/GATE_STATUS.md` + `docs/GATE_ACCEPTANCE_AUDIT.md`",
        "claims against `HANDOFF.md` evidence tags: PASS/verified claims",
        "citing a HANDOFF section with no `[VM]`/`[H]` tag, `[H]` tags on",
        "VFIO VM/guest runs, \"on hardware\" phrasing without `[H]`, and",
        "gate-6 stage claims without a `packet:PASS` reference are",
        "violations unless baselined. HANDOFF is scanned for the",
        "phrase/tag checks only (primary evidence, not claims).",
        "",
        f"Totals: {totals['sites']} sites, {totals['violations']} violations "
        f"({totals['baselined_violations']} baselined, {totals['new_violations']} new, "
        f"{totals['baseline_stale']} stale baseline entries); "
        f"HANDOFF sections={report['handoff_sections']} "
        f"with_vm_or_h={report['handoff_sections_with_vm_h']}. "
        + ", ".join(f"{k}={by_kind[k]}" for k in sorted(by_kind))
        + ".",
        "",
        "## Violations",
        "",
    ]
    for violation in report["violations"]:
        lines.append(
            f"- `{violation['file']}:{violation['line']}` "
            f"[{violation['kind']}] {violation['detail']} — `{violation['text']}`"
        )
    if not report["violations"]:
        lines.append("- none")
    lines += ["", "## Sites", ""]
    lines.append("| File:line | Kind | Detail | Verdict |")
    lines.append("|---|---|---|---|")
    for site in report["sites"]:
        lines.append(
            f"| `{site['file']}:{site['line']}` | {site['kind']} "
            f"| {site['detail']} | {site['verdict']} |"
        )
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
    report = audit_gate_ledger(args.root, args.baseline)
    if args.write_baseline:
        target = args.baseline or (args.root.resolve() / DEFAULT_BASELINE)
        count = write_baseline(report, target)
        report = audit_gate_ledger(args.root, args.baseline)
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
            f"[{verdict}] gate-ledger audit: sites={totals['sites']} "
            f"violations={totals['violations']} baselined={totals['baselined_violations']} "
            f"new={totals['new_violations']} stale_baseline={totals['baseline_stale']} "
            f"baseline_present={report['baseline_present']}"
        )
        for violation in report["new_violations"]:
            print(
                f"  [NEW] {violation['file']}:{violation['line']} "
                f"[{violation['kind']}] {violation['detail']}"
            )
        for site in report["sites"]:
            print(
                f"  [{site['verdict']}] {site['file']}:{site['line']} "
                f"kind={site['kind']} detail={site['detail']}"
            )
    if args.strict and (report["new_violations"] or not report["baseline_present"]):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
