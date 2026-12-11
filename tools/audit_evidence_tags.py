#!/usr/bin/env python3
"""Evidence-tag auditor for docs (stdlib only, read-only).

Enforces the AGENTS.md honesty rule: a claim of verification in prose
must carry an evidence tag. Scans ``docs/**/*.md`` (excluding any
``generated`` directory, e.g. ``docs/generated/``) and flags prose
lines containing a strong verification word -- ``verified``,
``passes``, ``passed``, ``confirmed``, ``proved``, ``proven``,
``works``, ``tested``, ``observed`` (case-insensitive, whole words) --
where neither the line itself nor the first paragraph of the nearest
preceding heading section contains an evidence tag from
``[A] [D] [E] [V] [O] [T] [VM] [H]``. Formatting such as ``**[A]**``
or `` `[VM]` `` still counts (the bracketed tag is present), and a
line containing ``UNVERIFIED``/``unverified`` is already honest.

Skipped as non-prose: fenced code blocks (``` / ~~~), table header
rows (and separator rows), headings (ATX and setext), link-definition
lines, and URLs (URL text is stripped before word/tag checks, so a
strong word inside a URL or link destination does not flag, while one
outside it still does). Table body rows are prose and are scanned.

One entry is emitted per flagged line, for the first strong word on
that line: ``{file, line, word, text}`` with ``text`` truncated to
140 characters. ``files`` is the number of files scanned and
``lines_scanned`` the total number of lines in those files.

Usage:
    python3 tools/audit_evidence_tags.py [--root <dir>] [--json]
        [--top N] [--strict] [PATH ...]

With no PATH, ``<root>/docs/**/*.md`` is scanned. A PATH may be a
Markdown file or a directory (scanned recursively for ``*.md``,
excluding ``generated`` directories).

Exit 0 even when untagged lines exist (they are reported), or 1 with
``--strict`` when at least one untagged line exists. ``--json``
prints the JSON report; ``--top N`` (without ``--json``) prints the
N files with the most untagged lines, most first.
"""

from __future__ import annotations

import argparse
import bisect
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional, Sequence

REPO_ROOT = Path(__file__).resolve().parent.parent

STRONG_WORDS = (
    "verified",
    "passes",
    "passed",
    "confirmed",
    "proved",
    "proven",
    "works",
    "tested",
    "observed",
)
STRONG_WORD_RE = re.compile(
    r"\b(" + "|".join(STRONG_WORDS) + r")\b", re.IGNORECASE
)
EVIDENCE_TAG_RE = re.compile(r"\[\s*(?:VM|A|D|E|V|O|T|H)\s*\]")
UNVERIFIED_RE = re.compile(r"\bunverified\b", re.IGNORECASE)

FENCE_RE = re.compile(r"^\s{0,3}(`{3,}|~{3,})")
HEADING_RE = re.compile(r"^\s{0,3}#{1,6}(?:\s+.*)?\s*$")
SETEXT_RE = re.compile(r"^\s{0,3}(?:=+|-+)\s*$")
LINK_DEF_RE = re.compile(r"^\s{0,3}\[[^\]]+\]:\s*(?:<[^>]+>|\S+)")
MD_LINK_DEST_RE = re.compile(r"\]\([^)]*\)")
URL_RE = re.compile(r"<[A-Za-z][A-Za-z0-9+.-]*://[^>\s]*>|https?://[^\s<>\)\]\"']+|www\.[^\s<>\)\]\"']+")
TABLE_CELL_SEPARATOR_RE = re.compile(r"^:?-{1,}:?$")

MAX_TEXT_CHARS = 140


def _strip_urls(line: str) -> str:
    """Remove link destinations and URLs, keeping surrounding prose."""
    line = MD_LINK_DEST_RE.sub("]()", line)
    return URL_RE.sub(" ", line)


def has_evidence_tag(text: str) -> bool:
    """True when text contains [A]/[D]/[E]/[V]/[O]/[T]/[VM]/[H]."""
    return EVIDENCE_TAG_RE.search(text) is not None


def _is_table_separator(line: str) -> bool:
    stripped = line.strip()
    if "-" not in stripped or any(c not in "|-: \t" for c in stripped):
        return False
    cells = [cell.strip() for cell in stripped.strip("|").split("|")]
    return bool(cells) and all(
        TABLE_CELL_SEPARATOR_RE.match(cell) for cell in cells
    )


def find_untagged(text: str, filename: str = "<text>") -> List[Dict[str, object]]:
    """Flag strong-word prose lines with no evidence tag.

    A line is excused when it has a tag itself, when it says
    UNVERIFIED, or when the first paragraph of its nearest preceding
    heading section contains a tag.
    """
    lines = text.splitlines()
    count = len(lines)

    # --- fenced code blocks ---
    in_fence = [False] * count
    fence_delim = [False] * count
    open_char = ""
    open_len = 0
    for i, raw in enumerate(lines):
        match = FENCE_RE.match(raw)
        if not open_char:
            if match:
                open_char = match.group(1)[0]
                open_len = len(match.group(1))
                fence_delim[i] = True
        else:
            if match and match.group(1)[0] == open_char and len(match.group(1)) >= open_len:
                open_char = ""
                open_len = 0
                fence_delim[i] = True
            else:
                in_fence[i] = True

    # --- headings (ATX text lines; setext text + underline) ---
    heading_lines = set()
    heading_markers = set()
    for i, raw in enumerate(lines):
        if in_fence[i] or fence_delim[i] or not raw.strip():
            continue
        if HEADING_RE.match(raw):
            heading_lines.add(i)
            continue
        if (
            i + 1 < count
            and not in_fence[i + 1]
            and not fence_delim[i + 1]
            and SETEXT_RE.match(lines[i + 1])
            and not raw.lstrip().startswith(("-", "*", "+", ">", "|"))
        ):
            heading_lines.add(i)
            heading_markers.add(i + 1)

    # --- table header/separator rows ---
    table_header = set()
    table_separator = set()
    for i, raw in enumerate(lines):
        if _is_table_separator(raw) and not in_fence[i]:
            table_separator.add(i)
            if i > 0 and "|" in lines[i - 1] and not in_fence[i - 1]:
                table_header.add(i - 1)

    cleaned = [_strip_urls(raw) for raw in lines]

    # --- first-paragraph tag per heading section ---
    headings = sorted(heading_lines)
    section_tagged: Dict[int, bool] = {}
    for heading in headings:
        j = heading + 1
        if j in heading_markers:
            j += 1
        while j < count and not lines[j].strip():
            j += 1
        tagged = False
        while (
            j < count
            and lines[j].strip()
            and j not in heading_lines
            and j not in heading_markers
            and not in_fence[j]
            and not fence_delim[j]
        ):
            if has_evidence_tag(cleaned[j]):
                tagged = True
                break
            j += 1
        section_tagged[heading] = tagged

    def inherited_tag(index: int) -> bool:
        pos = bisect.bisect_left(headings, index) - 1
        if pos < 0:
            return False
        return section_tagged.get(headings[pos], False)

    untagged: List[Dict[str, object]] = []
    for i, raw in enumerate(lines):
        if (
            in_fence[i]
            or fence_delim[i]
            or i in heading_lines
            or i in heading_markers
            or i in table_header
            or i in table_separator
            or not raw.strip()
            or LINK_DEF_RE.match(raw)
        ):
            continue
        prose = cleaned[i]
        if not prose.strip():
            continue
        if UNVERIFIED_RE.search(prose):
            continue
        match = STRONG_WORD_RE.search(prose)
        if match is None:
            continue
        if has_evidence_tag(prose) or inherited_tag(i):
            continue
        untagged.append(
            {
                "file": filename,
                "line": i + 1,
                "word": match.group(1).lower(),
                "text": raw.strip()[:MAX_TEXT_CHARS],
            }
        )
    return untagged


def _expand_directory(directory: Path) -> List[Path]:
    found: List[Path] = []
    for path in sorted(directory.rglob("*.md")):
        parts = path.relative_to(directory).parts
        if "generated" in parts[:-1]:
            continue
        found.append(path)
    return found


def scanned_files(
    root: Path, paths: Optional[Sequence[object]] = None
) -> List[Path]:
    """Files to scan: explicit PATHs, else ``<root>/docs/**/*.md``."""
    if paths:
        out: List[Path] = []
        for raw in paths:
            path = Path(raw)  # type: ignore[arg-type]
            if not path.is_absolute():
                path = Path.cwd() / path
            if path.is_file():
                out.append(path)
            elif path.is_dir():
                out.extend(_expand_directory(path))
        return sorted(set(out), key=str)
    docs = root / "docs"
    if not docs.is_dir():
        return []
    return _expand_directory(docs)


def _relative(path: Path, root: Path) -> str:
    try:
        return path.resolve().relative_to(root.resolve()).as_posix()
    except ValueError:
        return path.as_posix()


def audit_evidence_tags(
    root: Optional[Path] = None,
    paths: Optional[Sequence[object]] = None,
) -> Dict[str, object]:
    """Scan and return the JSON report schema."""
    repo = (root or REPO_ROOT).resolve()
    files = scanned_files(repo, paths)
    untagged: List[Dict[str, object]] = []
    lines_scanned = 0
    for path in files:
        text = path.read_text(encoding="utf-8", errors="replace")
        lines_scanned += len(text.splitlines())
        untagged.extend(find_untagged(text, _relative(path, repo)))
    by_file: Dict[str, int] = {}
    for entry in untagged:
        name = str(entry["file"])
        by_file[name] = by_file.get(name, 0) + 1
    return {
        "ok": not untagged,
        "files": len(files),
        "lines_scanned": lines_scanned,
        "untagged": untagged,
        "by_file": by_file,
    }


def top_files(
    report: Dict[str, object], limit: int
) -> List:
    """(file, count) pairs, most untagged first, ties by file name."""
    if limit <= 0:
        return []
    by_file = report.get("by_file", {})
    items = sorted(by_file.items(), key=lambda kv: (-int(kv[1]), str(kv[0])))
    return items[:limit]


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Flag untagged verification claims in docs prose."
    )
    parser.add_argument(
        "--root",
        default=None,
        help="repository root (default: repo of this script)",
    )
    parser.add_argument("--json", action="store_true", help="print the JSON report")
    parser.add_argument(
        "--strict",
        action="store_true",
        help="exit 1 when any untagged line exists",
    )
    parser.add_argument(
        "--top",
        type=int,
        default=None,
        metavar="N",
        help="print the N files with the most untagged lines",
    )
    parser.add_argument(
        "paths",
        nargs="*",
        help="Markdown files or directories to scan (default: <root>/docs)",
    )
    args = parser.parse_args(argv)
    if args.top is not None and args.top < 0:
        parser.error("--top must be >= 0")

    report = audit_evidence_tags(
        Path(args.root) if args.root else None,
        args.paths or None,
    )
    if args.json:
        print(json.dumps(report, indent=2))
    elif args.top is not None:
        for name, count in top_files(report, args.top):
            print(f"{name}: {count}")
    else:
        print(
            f"files={report['files']} lines_scanned={report['lines_scanned']} "
            f"untagged={len(report['untagged'])}"
        )
        for entry in report["untagged"]:
            print(
                f"  {entry['file']}:{entry['line']} "
                f"[{entry['word']}] {entry['text']}"
            )
    if args.strict and report["untagged"]:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
