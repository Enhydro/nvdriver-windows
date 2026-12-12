#!/usr/bin/env python3
"""Git commit-reference auditor (stdlib only, read-only).

Scans ``docs/*.md``, ``HANDOFF.md`` and ``board-claude.md`` for commit
SHAs written as 7-12 hex characters in backticks (`` `abc2c17` ``) or
directly after a ``commit``/``SHA`` keyword (``commit a2b152f``), then
checks each with ``git cat-file -e <sha>^{commit}``. Only read-only git
commands are run; the repository is never modified.

Deliberately ignored, because they are not commit references:

- SHA-256/SHA-1 digests (64/40 hex characters) and truncated digest
  fragments such as ``003849ad...6101d4``;
- tokens right after ``SHA-256`` / ``sha256`` (driver artifact digests);
- ``0x``-prefixed values (MMIO addresses, constants) and PCI
  ``VEN_``/``DEV_`` IDs;
- hex-looking words inside fenced code blocks.

Usage:
    python3 tools/audit_commit_refs.py [--root <dir>] [--json] [--strict]

Exit 0 even when unresolved references exist (they are reported), or
1 with ``--strict`` when at least one reference does not resolve.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path
from typing import Dict, List, Optional, Tuple

REPO_ROOT = Path(__file__).resolve().parent.parent
SCAN_DOCS_GLOB = "docs/*.md"
SCAN_ROOT_FILES = ("HANDOFF.md", "board-claude.md")

FENCE_RE = re.compile(r"^\s*(`{3,}|~{3,})")
BACKTICK_SHA_RE = re.compile(r"`([0-9a-fA-F]{7,12})`")
# "commit a2b152f", "committed as a2b152f", "SHA: a2b152f", but not
# "SHA-256 <digest>".
KEYWORD_SHA_RE = re.compile(
    r"(?i)\b(?:committed|commit|sha)\b(?!-\d)[^`\n]{0,16}?\b([0-9a-fA-F]{7,12})\b"
)
SHA256_MARK_RE = re.compile(r"(?i)\bsha-?256\b")
DIGEST_KEYWORDS = ("sha256", "sha-256", "sha1", "sha-1", "sha512", "sha-512")
PCI_PREFIXES = ("dev_", "ven_", "&dev_", "&ven_")


def _strip_fences(text: str) -> str:
    """Blank fenced code blocks while preserving line numbers."""
    out: List[str] = []
    in_fence = False
    for line in text.splitlines():
        if FENCE_RE.match(line):
            in_fence = not in_fence
            out.append("")
            continue
        out.append("" if in_fence else line)
    return "\n".join(out)


def _is_ignored(line: str, start: int, end: int) -> bool:
    """True when a hex token is a digest, address or hardware ID."""
    before = line[:start]
    after = line[end:]
    lowered_before = before.lower()

    # 0x-prefixed constants / MMIO addresses.
    if lowered_before.endswith("0x"):
        return True
    # PCI vendor/device IDs (DEV_2504, VEN_10DE, ...).
    if any(lowered_before.endswith(prefix) for prefix in PCI_PREFIXES):
        return True
    # Truncated hashes such as "003849ad...6101d4" or "d39c2ba4…".
    if after.startswith("...") or after.startswith("…"):
        return True
    # Artifact digests: tokens after a "SHA-256" mark, or after a digest label.
    mark = SHA256_MARK_RE.search(line)
    if mark is not None and start > mark.start():
        return True
    nearest = -1
    for keyword in DIGEST_KEYWORDS:
        pos = lowered_before.rfind(keyword)
        if pos > nearest:
            nearest = pos
    if nearest >= 0 and "commit" not in lowered_before[nearest:]:
        return True
    # A token inside a longer identifier (e.g. a C symbol) is not a SHA.
    if start > 0 and re.match(r"[0-9A-Za-z_]", line[start - 1]):
        return True
    if end < len(line) and re.match(r"[0-9A-Za-z_]", line[end]):
        return True
    return False


def extract_refs(text: str, filename: str = "<text>") -> List[Dict[str, object]]:
    """Commit-reference candidates as {file, line, sha}, in file order."""
    refs: List[Dict[str, object]] = []
    cleaned = _strip_fences(text)
    for lineno, line in enumerate(cleaned.splitlines(), start=1):
        seen: List[Tuple[int, int]] = []
        for regex in (BACKTICK_SHA_RE, KEYWORD_SHA_RE):
            for match in regex.finditer(line):
                start, end = match.span(1)
                if any(s <= start < e for s, e in seen):
                    continue
                token = match.group(1)
                if _is_ignored(line, start, end):
                    continue
                seen.append((start, end))
                refs.append({"file": filename, "line": lineno, "sha": token})
    return refs


def resolve_sha(root: Path, sha: str) -> bool:
    """True when ``sha`` names a commit object in the repository at root."""
    try:
        proc = subprocess.run(
            ["git", "cat-file", "-e", f"{sha}^{{commit}}"],
            cwd=str(root),
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            check=False,
        )
    except OSError:
        return False
    return proc.returncode == 0


def resolve_shas_batch(root: Path, shas) -> Dict[str, bool]:
    """Resolve many SHAs via one `git cat-file --batch-check` process.

    Order-preserving: line i answers input i. Any spawn failure or
    line-count mismatch falls back to per-SHA `resolve_sha`, so the
    result is identical to resolving one by one (fail-open to the
    slow path, never to a wrong answer).
    """
    uniq = list(dict.fromkeys(str(s) for s in shas))
    if not uniq:
        return {}
    try:
        proc = subprocess.run(
            ["git", "--no-optional-locks", "cat-file", "--batch-check"],
            cwd=str(root),
            input="".join(f"{sha}^{{commit}}\n" for sha in uniq),
            capture_output=True,
            text=True,
            check=False,
            timeout=120,
        )
    except (OSError, subprocess.SubprocessError):
        return {sha: resolve_sha(root, sha) for sha in uniq}
    lines = proc.stdout.splitlines()
    if len(lines) != len(uniq):
        return {sha: resolve_sha(root, sha) for sha in uniq}
    resolved: Dict[str, bool] = {}
    for sha, line in zip(uniq, lines):
        parts = line.split()
        resolved[sha] = len(parts) >= 2 and parts[1] == "commit"
    return resolved


def scanned_files(root: Path) -> List[Path]:
    """Default scan set: docs/*.md, HANDOFF.md, board-claude.md."""
    files = sorted((root / "docs").glob("*.md")) if (root / "docs").is_dir() else []
    for name in SCAN_ROOT_FILES:
        path = root / name
        if path.is_file():
            files.append(path)
    return files


def _relative(path: Path, root: Path) -> str:
    try:
        return path.resolve().relative_to(root.resolve()).as_posix()
    except ValueError:
        return path.as_posix()


def audit_commit_refs(root: Optional[Path] = None) -> Dict[str, object]:
    """Scan and verify commit references; returns the JSON schema."""
    repo = (root or REPO_ROOT).resolve()
    cache: Dict[str, bool] = {}
    refs: List[Dict[str, object]] = []
    files = scanned_files(repo)
    for path in files:
        rel = _relative(path, repo)
        text = path.read_text(encoding="utf-8", errors="replace")
        refs.extend(extract_refs(text, rel))

    cache.update(resolve_shas_batch(repo, {str(r["sha"]) for r in refs}))

    unresolved: List[Dict[str, object]] = []
    for ref in refs:
        sha = str(ref["sha"])
        if sha not in cache:
            cache[sha] = resolve_sha(repo, sha)
        if not cache[sha]:
            unresolved.append(ref)

    total = len(refs)
    resolved = total - len(unresolved)
    return {
        "ok": not unresolved,
        "total": total,
        "resolved": resolved,
        "unresolved": unresolved,
        "files": [_relative(path, repo) for path in files],
    }


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Audit commit-SHA references in docs against this git repo."
    )
    parser.add_argument("--root", default=None, help="repository root (default: repo of this script)")
    parser.add_argument("--json", action="store_true", help="print the JSON report")
    parser.add_argument("--strict", action="store_true", help="exit 1 when any reference is unresolved")
    args = parser.parse_args(argv)

    report = audit_commit_refs(Path(args.root) if args.root else None)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print(f"scanned {len(report['files'])} files: {', '.join(report['files'])}")
        print(f"total={report['total']} resolved={report['resolved']} "
              f"unresolved={len(report['unresolved'])}")
        for entry in report["unresolved"]:
            print(f"  [UNRESOLVED] {entry['file']}:{entry['line']} {entry['sha']}")
    if args.strict and report["unresolved"]:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
