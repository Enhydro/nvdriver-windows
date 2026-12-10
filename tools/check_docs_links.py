#!/usr/bin/env python3
"""Markdown relative-link integrity checker (stdlib only).

Scans ``README.md``, ``AGENTS.md``, and ``docs/*.md`` (skipping the
volatile ``docs/ORCHESTRATION_PLAN.md`` and any ``HANDOFF.md``),
strips fenced code blocks (```` ``` ```` / ``~~~``) and inline code
spans, then verifies every remaining relative Markdown link target
``[text](target)`` resolves to an existing filesystem path.

Ignored, by design: external/scheme URLs (``http:``, ``https:``,
``mailto:``, ``t3-thread:``, ``file:``, any other ``scheme:``),
protocol-relative ``//`` targets, pure ``#fragment`` anchors, and
``<...>`` template placeholders. Relative targets are resolved
against the containing file's directory, URL-decoded
(``urllib.parse.unquote``), stripped of ``#fragment`` and trailing
``:line`` / ``:line:col`` suffixes, then checked with
``Path.exists()``.

Usage:
    python3 tools/check_docs_links.py [--root <dir>] [--json]

Exit 0 when every checked link resolves, 1 when broken links exist.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional, Tuple
from urllib.parse import unquote

REPO_ROOT = Path(__file__).resolve().parent.parent
SCAN_ROOT_FILES = ("README.md", "AGENTS.md")
SCAN_DOCS_GLOB = "docs/*.md"
SKIP_FILENAMES = {"ORCHESTRATION_PLAN.md", "HANDOFF.md"}

LINK_RE = re.compile(
    r"!?\[[^\]]*\]\(\s*(<[^>]+>|[^\s)]+)(?:\s+(?:\"[^\"]*\"|'[^']*'))?\s*\)"
)
FENCE_RE = re.compile(r"^\s*(`{3,}|~{3,})")
INLINE_CODE_RE = re.compile(r"(`+)[^`]*?\1")
SCHEME_RE = re.compile(r"^[A-Za-z][A-Za-z0-9+.\-]*:")
LINE_SUFFIX_RE = re.compile(r":\d+(?::\d+)?$")


def strip_code_and_fences(text: str) -> str:
    """Blank fenced code blocks and inline code spans (line-preserving)."""
    out_lines: List[str] = []
    in_fence = False
    fence_char = ""
    for line in text.splitlines():
        fence = FENCE_RE.match(line)
        if fence and (not in_fence or fence.group(1)[0] == fence_char):
            in_fence = not in_fence
            fence_char = fence.group(1)[0] if in_fence else ""
            out_lines.append("")
            continue
        if in_fence:
            out_lines.append("")
            continue
        out_lines.append(INLINE_CODE_RE.sub(lambda m: " " * len(m.group(0)), line))
    return "\n".join(out_lines)


def extract_links(text: str) -> List[Tuple[int, str]]:
    """(1-based line, raw target) for Markdown links outside code."""
    cleaned = strip_code_and_fences(text)
    found: List[Tuple[int, str]] = []
    for lineno, line in enumerate(cleaned.splitlines(), start=1):
        for match in LINK_RE.finditer(line):
            found.append((lineno, match.group(1)))
    return found


def clean_link_target(raw_target: str) -> Optional[str]:
    """Relative filesystem path to check, or None when ignored."""
    target = raw_target.strip()
    if not target:
        return None
    if target.startswith("<") and target.endswith(">"):
        inner = target[1:-1].strip()
        # Angle-bracket form with a real path/extension is a genuine
        # link; anything placeholder-shaped is ignored.
        if "<" in inner or ">" in inner or "{" in inner or "}" in inner:
            return None
        if "/" not in inner and "." not in inner:
            return None
        target = inner
    if "<" in target or ">" in target or "{" in target or "}" in target:
        return None  # template placeholder
    if target.startswith("#"):
        return None  # pure fragment anchor
    if target.startswith("//"):
        return None  # protocol-relative external
    path_part = target.split("#", 1)[0].split("?", 1)[0]
    if not path_part:
        return None
    decoded = unquote(path_part)
    # Strip :line / :line:col suffixes BEFORE the scheme check so a
    # relative `file.rs:42` is not mistaken for a `file:` scheme URL.
    decoded = LINE_SUFFIX_RE.sub("", decoded)
    if SCHEME_RE.match(decoded):
        return None  # external/scheme URL (http, https, mailto, t3-thread, file, ...)
    if not decoded.strip():
        return None
    return decoded


def _scan_files(root: Path) -> List[Path]:
    files: List[Path] = []
    for name in SCAN_ROOT_FILES:
        path = root / name
        if path.is_file():
            files.append(path)
    docs_dir = root / "docs"
    if docs_dir.is_dir():
        for path in sorted(docs_dir.glob("*.md")):
            if path.name in SKIP_FILENAMES:
                continue
            files.append(path)
    return files


def _rel_display(path: Path, root: Path) -> str:
    try:
        return path.resolve().relative_to(root.resolve()).as_posix()
    except (ValueError, TypeError):
        return str(path)


def check_docs_links(root: Optional[Path] = None) -> Dict[str, object]:
    """Scan a tree's Markdown files and report broken relative links."""
    scan_root = Path(root) if root is not None else REPO_ROOT
    files = _scan_files(scan_root)
    broken: List[Dict[str, object]] = []
    links_checked = 0

    for path in files:
        text = path.read_text(encoding="utf-8-sig", errors="replace")
        for lineno, raw_target in extract_links(text):
            cleaned = clean_link_target(raw_target)
            if cleaned is None:
                continue
            links_checked += 1
            # Relative targets resolve against the containing file's
            # directory; a leading "/" is treated as relative there too.
            relative = cleaned.lstrip("/")
            resolved = path.parent / relative
            if not resolved.exists():
                broken.append(
                    {
                        "file": _rel_display(path, scan_root),
                        "line": lineno,
                        "target": raw_target,
                        "resolved": str(resolved),
                    }
                )

    return {
        "ok": not broken,
        "files_scanned": len(files),
        "links_checked": links_checked,
        "broken_count": len(broken),
        "broken_links": broken,
    }


def _print_text_report(report: Dict[str, object]) -> None:
    status = "PASS" if report["ok"] else "FAIL"
    print(
        f"[{status}] docs links: files={report['files_scanned']} "
        f"checked={report['links_checked']} broken={report['broken_count']}"
    )
    for entry in report["broken_links"]:
        print(f"  - {entry['file']}:{entry['line']}: {entry['target']} -> {entry['resolved']}")


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Verify relative Markdown links in README/AGENTS/docs resolve."
    )
    parser.add_argument("--root", default=None, help="tree to scan (default: repo root)")
    parser.add_argument("--json", action="store_true", help="print JSON report")
    args = parser.parse_args(argv)

    report = check_docs_links(Path(args.root) if args.root else None)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        _print_text_report(report)
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
