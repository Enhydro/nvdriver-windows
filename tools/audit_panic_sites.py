#!/usr/bin/env python3
"""Kernel panic/abort site auditor (stdlib only, read-only).

Scans every ``*.rs`` file under ``kernel-wddm/src/``,
``src/nvidia/src/`` and ``src/common/abi/src/`` for constructs that can
panic or abort in kernel mode (``panic = "abort"`` in the WDDM miniport
means an unexpected panic is a bugcheck):

- ``.unwrap()`` and ``.expect(`` on ``Option``/``Result``;
- ``panic!(``, ``unreachable!(``, ``todo!(``, ``unimplemented!(``;
- ``assert!(`` and ``assert_eq!(`` (``debug_assert*!`` is excluded).

Reported for each site: file, line, kind, and the source line (max 120
chars). Direct slice/array indexing is intentionally not detected.

Deliberately ignored:

- anything inside a ``#[cfg(test)] mod tests { ... }`` block (the
  attribute is matched to its module and the block is skipped by brace
  depth);
- ``//`` line comments and ``/* ... */`` block comments (nested);
- string literals, byte strings, char literals and raw strings;
- fenced Markdown-style samples do not occur in ``.rs`` files.

Usage:
    python3 tools/audit_panic_sites.py [--root <dir>] [--json]
        [--top N] [--strict]

Exit 0 always (the report is informational), or 1 with ``--strict``
when at least one site is found.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional, Tuple

REPO_ROOT = Path(__file__).resolve().parent.parent
SCAN_ROOTS = (
    "kernel-wddm/src",
    "src/nvidia/src",
    "src/common/abi/src",
)
KINDS = ("unwrap", "expect", "panic", "unreachable", "todo", "unimplemented", "assert")

TEST_MOD_RE = re.compile(
    r"#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]\s*(?:pub\s+)?mod\s+tests\b"
)
CHAR_LITERAL_RE = re.compile(r"'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F]+\}|.)|[^\\'])'")
RAW_STRING_RE = re.compile(r'(?:b?r)(#*)(")')

SITE_PATTERNS: Tuple[Tuple[str, re.Pattern], ...] = (
    ("unwrap", re.compile(r"\.unwrap\s*\(\s*\)")),
    ("expect", re.compile(r"\.expect\s*\(")),
    ("panic", re.compile(r"(?<![A-Za-z0-9_])panic!\s*\(")),
    ("unreachable", re.compile(r"(?<![A-Za-z0-9_])unreachable!\s*\(")),
    ("todo", re.compile(r"(?<![A-Za-z0-9_])todo!\s*\(")),
    ("unimplemented", re.compile(r"(?<![A-Za-z0-9_])unimplemented!\s*\(")),
    ("assert", re.compile(r"(?<![A-Za-z0-9_])assert(?:_eq)?!\s*\(")),
)


def _blank(chars: List[str], start: int, end: int) -> None:
    for index in range(start, min(end, len(chars))):
        if chars[index] != "\n":
            chars[index] = " "


def strip_comments_and_strings(text: str) -> str:
    """Blank comments, strings, char and raw-string literals (line-preserving)."""
    chars = list(text)
    length = len(text)
    index = 0
    while index < length:
        char = text[index]
        pair = text[index:index + 2]
        if pair == "//":
            end = text.find("\n", index)
            end = length if end < 0 else end
            _blank(chars, index, end)
            index = end
            continue
        if pair == "/*":
            depth = 1
            end = index + 2
            while end < length and depth:
                if text.startswith("/*", end):
                    depth += 1
                    end += 2
                elif text.startswith("*/", end):
                    depth -= 1
                    end += 2
                else:
                    end += 1
            _blank(chars, index, end)
            index = end
            continue
        if char == '"':
            end = index + 1
            while end < length:
                if text[end] == "\\":
                    end += 2
                    continue
                if text[end] == '"':
                    end += 1
                    break
                end += 1
            _blank(chars, index, end)
            index = end
            continue
        if char == "r" or (char == "b" and text.startswith('br', index)):
            raw = RAW_STRING_RE.match(text, index)
            if raw is not None:
                hashes = raw.group(1)
                closing = '"' + hashes
                end = text.find(closing, raw.end())
                end = length if end < 0 else end + len(closing)
                _blank(chars, index, end)
                index = end
                continue
        if char == "'":
            literal = CHAR_LITERAL_RE.match(text, index)
            if literal is not None:
                _blank(chars, index, literal.end())
                index = literal.end()
                continue
        index += 1
    return "".join(chars)


def test_module_spans(cleaned: str) -> List[Tuple[int, int]]:
    """Character spans of ``#[cfg(test)] mod tests { ... }`` blocks."""
    spans: List[Tuple[int, int]] = []
    for match in TEST_MOD_RE.finditer(cleaned):
        brace = cleaned.find("{", match.end())
        if brace < 0:
            continue
        depth = 0
        index = brace
        while index < len(cleaned):
            char = cleaned[index]
            if char == "{":
                depth += 1
            elif char == "}":
                depth -= 1
                if depth == 0:
                    spans.append((match.start(), index + 1))
                    break
            index += 1
    return spans


def _line_number(text: str, position: int) -> int:
    return text.count("\n", 0, position) + 1


def _line_text(text: str, position: int) -> str:
    start = text.rfind("\n", 0, position) + 1
    end = text.find("\n", position)
    end = len(text) if end < 0 else end
    return text[start:end].strip()[:120]


def scan_text(text: str, filename: str) -> List[Dict[str, object]]:
    """Panic sites in one Rust source text (test modules excluded)."""
    cleaned = strip_comments_and_strings(text)
    spans = test_module_spans(cleaned)
    sites: List[Dict[str, object]] = []
    for kind, pattern in SITE_PATTERNS:
        for match in pattern.finditer(cleaned):
            position = match.start()
            if any(start <= position < end for start, end in spans):
                continue
            sites.append({
                "file": filename,
                "line": _line_number(cleaned, position),
                "kind": kind,
                "text": _line_text(text, position),
                "_position": position,
            })
    sites.sort(key=lambda site: (int(site["line"]), int(site["_position"]), str(site["kind"])))
    for site in sites:
        del site["_position"]
    return sites


def rust_files(root: Path) -> List[Path]:
    """All ``*.rs`` files under the configured scan roots."""
    files: List[Path] = []
    for rel in SCAN_ROOTS:
        base = root / rel
        if base.is_dir():
            files.extend(sorted(base.rglob("*.rs")))
    return files


def _relative(path: Path, root: Path) -> str:
    try:
        return path.resolve().relative_to(root.resolve()).as_posix()
    except ValueError:
        return path.as_posix()


def audit_panic_sites(root: Optional[Path] = None) -> Dict[str, object]:
    """Scan the repository; returns the JSON schema."""
    repo = (root or REPO_ROOT).resolve()
    files = rust_files(repo)
    totals = {kind: 0 for kind in KINDS}
    by_file: Dict[str, Dict[str, int]] = {}
    sites: List[Dict[str, object]] = []

    for path in files:
        rel = _relative(path, repo)
        text = path.read_text(encoding="utf-8", errors="replace")
        file_sites = scan_text(text, rel)
        if not file_sites:
            continue
        counts = {kind: 0 for kind in KINDS}
        for site in file_sites:
            counts[str(site["kind"])] += 1
            totals[str(site["kind"])] += 1
        by_file[rel] = counts
        sites.extend(file_sites)

    return {
        "ok": not sites,
        "files": len(files),
        "totals": totals,
        "by_file": by_file,
        "sites": sites,
    }


def _kernel_sites(report: Dict[str, object]) -> List[Dict[str, object]]:
    return [
        site for site in report["sites"]  # type: ignore[index]
        if str(site["file"]).startswith("kernel-wddm/src/")
    ]


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Audit Rust panic/abort sites in kernel and shared cores."
    )
    parser.add_argument("--root", default=None, help="repository root (default: repo of this script)")
    parser.add_argument("--json", action="store_true", help="print the JSON report")
    parser.add_argument("--top", type=int, default=10, help="files shown in text mode (default: 10)")
    parser.add_argument("--strict", action="store_true", help="exit 1 when any site is found")
    args = parser.parse_args(argv)

    report = audit_panic_sites(Path(args.root) if args.root else None)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        totals = report["totals"]
        print(f"scanned {report['files']} Rust files")
        print("totals: " + " ".join(f"{kind}={totals[kind]}" for kind in KINDS))
        ranked = sorted(
            report["by_file"].items(),
            key=lambda item: (-sum(item[1].values()), item[0]),
        )
        print(f"top {min(args.top, len(ranked))} files:")
        for rel, counts in ranked[: args.top]:
            print(f"  {sum(counts.values()):4d}  {rel}")
        kernel = _kernel_sites(report)
        print(f"kernel-wddm/src sites ({len(kernel)}):")
        for site in kernel:
            print(f"  {site['file']}:{site['line']} [{site['kind']}] {site['text']}")
    if args.strict and report["sites"]:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
