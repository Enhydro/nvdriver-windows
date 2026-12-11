#!/usr/bin/env python3
"""Pre-VM-run checklist generator for planned klog/docs changes.

Given a planned change ID (e.g. ``P1-18-hunk1``, ``P1-19-step1``,
``P1-21-gate2``), prints a paste-ready Markdown checklist:

1. Offline gate commands from AGENTS.md §1/§2 (``validate_all.ps1``
   steps, verified before any VM load).
2. HANDOFF.md update reminder with the current short HEAD SHA
   (read-only ``git rev-parse --short HEAD``; ``unknown`` outside a
   git checkout).
3. klog tags to look for, parsed from the change's table row in
   ``docs/VIDPN_STUB_FIXES.md`` (P1-18 hunks),
   ``docs/MONITOR_DISCOVERY_REA.md`` §4 (P1-19 steps), or
   ``docs/EVO_CHANNEL_ALLOC_REA.md`` §3 (P1-21 gates).
4. KDNET attach + explicit-timeout / TDR / bugcheck stop rules
   (AGENTS.md §2).
5. Success/stop criteria extracted from the same table row.

Unknown IDs exit non-zero listing the known IDs. Standard library
only. This tool only prints text; it runs no VMs and mutates
nothing.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path
from typing import Dict, List, Optional

REPO_ROOT = Path(__file__).resolve().parent.parent

# (doc relpath, id prefix, id unit, heading selector or None for first table)
DOC_SOURCES = [
    ("docs/VIDPN_STUB_FIXES.md", "P1-18", "hunk", None),
    ("docs/MONITOR_DISCOVERY_REA.md", "P1-19", "step", "One change per build"),
    ("docs/EVO_CHANNEL_ALLOC_REA.md", "P1-21", "gate", "First pixels gates"),
]

TAG_TOKEN_RE = re.compile(r"^[A-Za-z][A-Za-z0-9]{2,11}$")
SPAN_RE = re.compile(r"`([^`]+)`")
CRITERIA_HEADER_RE = re.compile(r"success|confirm|stop|criter|risk", re.IGNORECASE)
HEADING_RE = re.compile(r"^#{1,6}\s+(.*)$")


def _split_row(line: str) -> List[str]:
    placeholder = "\x00PIPE\x00"
    protected = line.replace("\\|", placeholder)
    cells = [c.strip() for c in protected.strip().strip("|").split("|")]
    return [c.replace(placeholder, "|") for c in cells]


def parse_tables(text: str) -> List[Dict[str, object]]:
    """Markdown tables with their preceding heading text."""
    tables: List[Dict[str, object]] = []
    heading = ""
    lines = text.splitlines()
    idx = 0
    while idx < len(lines):
        heading_match = HEADING_RE.match(lines[idx])
        if heading_match:
            heading = heading_match.group(1).strip()
            idx += 1
            continue
        if lines[idx].strip().startswith("|") and idx + 1 < len(lines):
            separator = lines[idx + 1].strip()
            if re.match(r"^\|?[\s:|-]+\|?$", separator) and "-" in separator:
                header = _split_row(lines[idx])
                rows: List[List[str]] = []
                idx += 2
                while idx < len(lines) and lines[idx].strip().startswith("|"):
                    rows.append(_split_row(lines[idx]))
                    idx += 1
                tables.append({"heading": heading, "header": header, "rows": rows})
                continue
        idx += 1
    return tables


def _tags_in_row(cells: List[str]) -> List[str]:
    tags: List[str] = []
    for cell in cells:
        for span in SPAN_RE.findall(cell):
            candidate = span.strip()
            call = re.match(r"^([A-Za-z][A-Za-z0-9]{2,11})\(", candidate)
            if call:
                candidate = call.group(1)
            if TAG_TOKEN_RE.match(candidate) and candidate not in tags:
                tags.append(candidate)
    return tags


def _criteria_for(header: List[str], cells: List[str]) -> str:
    # Strong criteria headers win (Confirm or stop / VM success
    # criterion); VIDPN's table only has Risk, used as fallback.
    strong = re.compile(r"success|confirm|stop|criter", re.IGNORECASE)
    for pattern in (strong, CRITERIA_HEADER_RE):
        for idx, title in enumerate(header):
            if pattern.search(title) and idx < len(cells):
                return cells[idx]
    return cells[-1] if cells else ""


def extract_changes(root: Path) -> List[Dict[str, object]]:
    """All planned-change entries derivable from the source docs."""
    changes: List[Dict[str, object]] = []
    for rel, prefix, unit, heading_selector in DOC_SOURCES:
        path = Path(root) / rel
        if not path.is_file():
            continue
        tables = parse_tables(path.read_text(encoding="utf-8-sig", errors="replace"))
        selected = None
        for table in tables:
            if heading_selector is None or heading_selector.lower() in str(
                table["heading"]
            ).lower():
                selected = table
                break
        if selected is None:
            continue
        header: List[str] = selected["header"]  # type: ignore[assignment]
        for cells in selected["rows"]:  # type: ignore[union-attr]
            if not cells:
                continue
            number_match = re.match(r"^(\d+)\b", cells[0])
            if not number_match:
                continue
            number = int(number_match.group(1))
            changes.append(
                {
                    "id": f"{prefix}-{unit}{number}",
                    "doc": rel,
                    "row": number,
                    "title": cells[1] if len(cells) > 1 else "",
                    "criteria": _criteria_for(header, list(cells)),
                    "tags": _tags_in_row(list(cells)),
                    "cells": list(cells),
                }
            )
    return changes


def list_change_ids(root: Optional[Path] = None) -> List[str]:
    scan_root = Path(root) if root is not None else REPO_ROOT
    return [str(c["id"]) for c in extract_changes(scan_root)]


def find_change(root: Optional[Path], change_id: str) -> Optional[Dict[str, object]]:
    scan_root = Path(root) if root is not None else REPO_ROOT
    for change in extract_changes(scan_root):
        if change["id"] == change_id:
            return change
    return None


def current_head_sha(root: Path) -> str:
    """Short HEAD SHA via read-only git, or 'unknown' outside a repo."""
    try:
        proc = subprocess.run(
            ["git", "rev-parse", "--short", "HEAD"],
            cwd=str(root),
            capture_output=True,
            text=True,
            check=False,
            timeout=10,
        )
    except (OSError, subprocess.SubprocessError):
        return "unknown"
    sha = proc.stdout.strip()
    return sha if proc.returncode == 0 and sha else "unknown"


def render_checklist(change: Dict[str, object], head_sha: str) -> str:
    change_id = str(change["id"])
    tags = change["tags"]
    lines = [
        f"# Pre-VM-Run Checklist — {change_id}",
        "",
        f"Source: `{change['doc']}` row {change['row']}"
        + (f" — {change['title']}" if change["title"] else ""),
        "",
        "## 1. Offline gate first (AGENTS.md §1/§2 — before any VM load)",
        "",
        "- [ ] `powershell -NoProfile -ExecutionPolicy Bypass -File tools\\validate_all.ps1` passes on a clean tree",
        "  Steps it runs: `cargo fmt --check`; "
        "`cargo clippy --workspace --all-targets -- -D warnings`; "
        "`cargo test --workspace`; `tools\\build_sys.ps1`; "
        "`tools\\check_kernel_module.py` PE hygiene gate; "
        "`tests/kernel-module-gate/test_pe_gate_cases.py`",
        "- [ ] PE/kernel-module hygiene green (part of validate_all above)",
        "",
        "## 2. HANDOFF.md update (before the hardware run)",
        "",
        "- [ ] Update `HANDOFF.md` before the run so progress and exact commit SHAs persist on disk before any possible bugcheck",
        f"- [ ] Current HEAD at checklist generation: `{head_sha}` (`git rev-parse --short HEAD`)",
        "",
        "## 3. klog tags to look for",
        "",
    ]
    if tags:
        for tag in tags:  # type: ignore[union-attr]
            lines.append(f"- [ ] `{tag}`")
    else:
        lines.append("- [ ] (no klog tags parsed from the source row)")
    lines.extend(
        [
            "",
            "## 4. Debugger attach + stop rules (AGENTS.md §2)",
            "",
            "- [ ] Disposable VFIO Windows VM only, with WinDbg over KDNET attached and automatic memory dump collection enabled",
            "- [ ] Bound every test command with an explicit timeout; treat a timeout, TDR hang (`VIDEO_TDR_FAILURE`), or bugcheck as a STOP signal — inspect the WinDbg trace/minidump before retrying",
            "- [ ] Never silently rebind the GPU to the stock driver after an unclean crash without verifying hardware state",
            "",
            "## 5. Success / stop criteria (from the source table row)",
            "",
            f"Source row criteria: {change['criteria']}",
            "",
            "- [ ] Success criterion above observed in the klog/debugger evidence",
            "- [ ] Any stop signal above (timeout/TDR/bugcheck/regression) halts the run immediately",
            "",
        ]
    )
    return "\n".join(lines)


def build_checklist(root: Optional[Path], change_id: str) -> Dict[str, object]:
    scan_root = Path(root) if root is not None else REPO_ROOT
    change = find_change(scan_root, change_id)
    if change is None:
        raise KeyError(change_id)
    head_sha = current_head_sha(scan_root)
    return {
        "id": change["id"],
        "doc": change["doc"],
        "row": change["row"],
        "title": change["title"],
        "tags": change["tags"],
        "criteria": change["criteria"],
        "head_sha": head_sha,
        "markdown": render_checklist(change, head_sha),
    }


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Print a paste-ready pre-VM-run checklist for a planned change ID."
    )
    parser.add_argument("change_id", nargs="?", default=None,
                        help="planned change ID, e.g. P1-18-hunk1")
    parser.add_argument("--root", default=None, help="tree to scan (default: repo root)")
    parser.add_argument("--json", action="store_true", help="print JSON payload")
    parser.add_argument("--list", action="store_true",
                        help="list known change IDs and exit 0")
    args = parser.parse_args(argv)

    scan_root = Path(args.root) if args.root else REPO_ROOT
    known_ids = list_change_ids(scan_root)

    if args.list:
        print("\n".join(known_ids))
        return 0

    if not args.change_id:
        print(
            "error: a planned change ID is required\n"
            f"known ids: {', '.join(known_ids)}",
            file=sys.stderr,
        )
        return 2

    try:
        payload = build_checklist(scan_root, args.change_id)
    except KeyError:
        print(
            f"error: unknown change id {args.change_id!r}\n"
            f"known ids: {', '.join(known_ids)}",
            file=sys.stderr,
        )
        return 1

    if args.json:
        print(json.dumps(payload, indent=2))
    else:
        print(payload["markdown"])
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
