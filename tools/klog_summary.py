#!/usr/bin/env python3
"""Summarizer for nvdriver kernel klog text dumps.

The dump format is derived from ``kernel-wddm/src/klog.rs``:

- ``record(tag, a, b, c, d)`` appends
  ``<tag> a=0x<8 hex> b=0x<8 hex> c=0x<8 hex> d=0x<8 hex>\n``
- ``record_u64x2(tag, x, y)`` appends
  ``<tag> x=0x<16 hex> y=0x<16 hex>\n``
- ``record_str(tag, text)`` appends ``<tag> <text>\n`` (printable
  ASCII, up to 160 chars)

Tags are short alphanumeric tokens starting with a letter (e.g.
``SetVis``, ``PresAs``, ``KdVsync``, ``HwNoCh``, ``ForeignEs``,
``WarpEsc``, ``CreateCtx``, ``PgUpd0``). Because the 16 KiB ring is
read oldest-to-newest, the first line of a wrapped dump may start
mid-record; such partial lines and any other garbled/non-printable
lines are counted as ``unparsed`` and never crash the summarizer.
Blank lines are skipped entirely. Line indices are 1-based over all
input lines.

Usage:
    python3 tools/klog_summary.py [FILE] [--repeat-threshold N] [--json]

``FILE`` omitted or ``-`` reads stdin. Exit 0 on success, 2 when the
input file cannot be read. Standard library only.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional

TAG_RE = re.compile(r"^[A-Za-z][A-Za-z0-9_]*$")
RECORD_RE = re.compile(
    r"^a=0x[0-9a-fA-F]{1,16}\s+b=0x[0-9a-fA-F]{1,16}\s+"
    r"c=0x[0-9a-fA-F]{1,16}\s+d=0x[0-9a-fA-F]{1,16}$"
)
U64X2_RE = re.compile(
    r"^x=0x[0-9a-fA-F]{1,16}\s+y=0x[0-9a-fA-F]{1,16}$"
)
LINE_RE = re.compile(r"^(\S+)\s+(.*)$")


def parse_klog_line(line: str) -> Optional[Dict[str, object]]:
    """Parse one dump line into {tag, kind}, or None when unparsed."""
    match = LINE_RE.match(line)
    if not match:
        return None
    tag, rest = match.group(1), match.group(2).strip()
    if not TAG_RE.match(tag):
        return None
    if RECORD_RE.match(rest):
        return {"tag": tag, "kind": "record"}
    if U64X2_RE.match(rest):
        return {"tag": tag, "kind": "record_u64x2"}
    if rest and all(32 <= ord(ch) < 127 for ch in rest):
        return {"tag": tag, "kind": "record_str"}
    return None


def summarize_klog(text: str, repeat_threshold: int = 20) -> Dict[str, object]:
    """Per-tag counts/first/last/kinds for a klog dump text."""
    per_tag: Dict[str, Dict[str, object]] = {}
    total_lines = 0
    parsed_lines = 0
    unparsed_count = 0

    for lineno, line in enumerate(text.splitlines(), start=1):
        if not line.strip():
            continue
        total_lines += 1
        parsed = parse_klog_line(line)
        if parsed is None:
            unparsed_count += 1
            continue
        parsed_lines += 1
        tag = str(parsed["tag"])
        entry = per_tag.setdefault(
            tag,
            {
                "tag": tag,
                "count": 0,
                "first_line": lineno,
                "last_line": lineno,
                "kinds": {},
            },
        )
        entry["count"] = int(entry["count"]) + 1
        entry["last_line"] = lineno
        kinds: Dict[str, int] = entry["kinds"]  # type: ignore[assignment]
        kind = str(parsed["kind"])
        kinds[kind] = kinds.get(kind, 0) + 1

    tags = sorted(
        per_tag.values(), key=lambda e: (-int(e["count"]), str(e["tag"]))
    )
    repeated_tags: List[str] = []
    for entry in tags:
        is_repeat = int(entry["count"]) >= repeat_threshold
        entry["repeat"] = is_repeat
        if is_repeat:
            repeated_tags.append(str(entry["tag"]))

    return {
        "total_lines": total_lines,
        "parsed_lines": parsed_lines,
        "unparsed_count": unparsed_count,
        "repeat_threshold": repeat_threshold,
        "tags": tags,
        "repeated_tags": repeated_tags,
    }


def _print_text_report(report: Dict[str, object]) -> None:
    print(
        f"klog summary: lines={report['total_lines']} "
        f"parsed={report['parsed_lines']} unparsed={report['unparsed_count']} "
        f"repeat_threshold={report['repeat_threshold']}"
    )
    for entry in report["tags"]:
        kinds = ",".join(
            f"{kind}:{count}" for kind, count in sorted(entry["kinds"].items())
        )
        marker = " [REPEAT]" if entry["repeat"] else ""
        print(
            f"{entry['tag']} count={entry['count']} "
            f"first={entry['first_line']} last={entry['last_line']} "
            f"kinds={kinds}{marker}"
        )
    repeated = report["repeated_tags"]
    print(
        "repeated (>=%d): %s"
        % (int(report["repeat_threshold"]), ", ".join(repeated) if repeated else "none")
    )


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Summarize a kernel-wddm klog text dump by tag."
    )
    parser.add_argument(
        "input", nargs="?", default=None,
        help="klog dump file to read (default: stdin; '-' also means stdin)",
    )
    parser.add_argument(
        "--repeat-threshold", type=int, default=20,
        help="flag tags occurring at least this many times (default: 20)",
    )
    parser.add_argument("--json", action="store_true", help="print JSON summary")
    args = parser.parse_args(argv)

    if args.repeat_threshold < 1:
        parser.error("--repeat-threshold must be >= 1")

    if args.input is None or args.input == "-":
        text = sys.stdin.buffer.read().decode("utf-8", errors="replace")
    else:
        try:
            text = Path(args.input).read_bytes().decode("utf-8", errors="replace")
        except OSError as exc:
            print(f"error: cannot read {args.input}: {exc}", file=sys.stderr)
            return 2

    report = summarize_klog(text, repeat_threshold=args.repeat_threshold)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        _print_text_report(report)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
