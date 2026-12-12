#!/usr/bin/env python3
"""HANDOFF.md reorder/repair planner (stdlib only, read-only by default).

Reads ``HANDOFF.md`` and prints a deterministic proposed repair plan as a
unified diff on stdout:

- numbered ``## 0aNNN.`` entries are re-slotted newest-first (descending
  number) while unnumbered ``##`` sections keep their current slots, so
  the diff only moves numbered entry blocks;
- unnumbered ``##`` headings are listed as flags (never moved);
- unresolved commit-SHA references are listed with a suggested
  ``git log --all --grep=<sha>`` command and, when a candidate shares at
  least four leading characters, the nearest commit SHA (read-only
  ``git rev-list --all``);
- numbered entries tagged ``[VM]``/``[H]`` without a commit SHA or a
  ``YYYY-MM-DD`` date are listed.

The file is never modified unless ``--apply`` is given, and ``--apply``
refuses to run when ``git diff --quiet -- HANDOFF.md`` reports
uncommitted changes (the KMD lead owns that file while editing it).

Usage:
    python3 tools/fix_handoff_plan.py [--root <dir>] [--apply]

Exit codes: 0 success (plan printed), 2 unreadable input / git error,
3 apply refused because HANDOFF.md has uncommitted changes.
"""

from __future__ import annotations

import argparse
import difflib
import re
import subprocess
import sys
from pathlib import Path
from typing import Dict, List, Optional, Tuple

_TOOLS_DIR = Path(__file__).resolve().parent
if str(_TOOLS_DIR) not in sys.path:
    sys.path.insert(0, str(_TOOLS_DIR))

from audit_commit_refs import extract_refs, resolve_sha, resolve_shas_batch  # noqa: E402
from audit_handoff_structure import DATE_RE, ENTRY_SHA_RE  # noqa: E402

REPO_ROOT = _TOOLS_DIR.parent
HANDOFF_NAME = "HANDOFF.md"
HEADING_RE = re.compile(r"^##\s")
NUMBERED_RE = re.compile(r"^##\s+0a(\d+)\.\s")
EVIDENCE_RE = re.compile(r"\[\s*(VM|H)\s*\]")
MIN_PREFIX = 4


class Section:
    """One ``##`` section: heading plus body, kept as exact source lines."""

    __slots__ = ("lines", "number", "line_no")

    def __init__(self, lines: List[str], line_no: int) -> None:
        self.lines = lines
        self.line_no = line_no
        match = NUMBERED_RE.match(lines[0])
        self.number: Optional[int] = int(match.group(1)) if match else None

    @property
    def heading(self) -> str:
        return self.lines[0].rstrip("\n")

    def text(self) -> str:
        return "".join(self.lines)


def split_document(text: str) -> Tuple[List[str], List[Section]]:
    """Preamble lines before the first ``##`` heading, then sections."""
    lines = text.splitlines(keepends=True)
    first = next((i for i, line in enumerate(lines) if HEADING_RE.match(line)), len(lines))
    preamble = lines[:first]
    sections: List[Section] = []
    current: Optional[Section] = None
    for index in range(first, len(lines)):
        line = lines[index]
        if HEADING_RE.match(line):
            if current is not None:
                sections.append(current)
            current = Section([line], index + 1)
        elif current is not None:
            current.lines.append(line)
    if current is not None:
        sections.append(current)
    return preamble, sections


def reordered_sections(sections: List[Section]) -> List[Section]:
    """Numbered entries descending inside their existing slots; others fixed."""
    slots = [i for i, section in enumerate(sections) if section.number is not None]
    ordered = sorted(
        (sections[i] for i in slots),
        key=lambda section: (-int(section.number), section.line_no),
    )
    result = list(sections)
    for slot, section in zip(slots, ordered):
        result[slot] = section
    return result


def proposed_text(preamble: List[str], sections: List[Section]) -> str:
    return "".join(preamble) + "".join(section.text() for section in sections)


def ordering_findings(sections: List[Section]) -> List[Dict[str, object]]:
    """Adjacent ascents: an entry that follows a smaller number."""
    numbered = [section for section in sections if section.number is not None]
    findings: List[Dict[str, object]] = []
    for previous, current in zip(numbered, numbered[1:]):
        if int(current.number) > int(previous.number):
            findings.append(
                {
                    "line": current.line_no,
                    "number": current.number,
                    "previous_line": previous.line_no,
                    "previous_number": previous.number,
                }
            )
    return findings


def unnumbered_headings(sections: List[Section]) -> List[Dict[str, object]]:
    return [
        {"line": section.line_no, "heading": section.heading}
        for section in sections
        if section.number is None
    ]


def nearest_sha(sha: str, commits: List[str]) -> Optional[Tuple[str, int]]:
    """Deterministic nearest commit by shared leading characters (>= MIN_PREFIX)."""
    lowered = sha.lower()
    best: Optional[Tuple[str, int]] = None
    for commit in commits:
        shared = 0
        for left, right in zip(lowered, commit):
            if left != right:
                break
            shared += 1
        if shared < MIN_PREFIX:
            continue
        if best is None or shared > best[1]:
            best = (commit, shared)
    return best


def commit_list(root: Path) -> List[str]:
    try:
        proc = subprocess.run(
            ["git", "rev-list", "--all"],
            cwd=str(root),
            capture_output=True,
            text=True,
            check=False,
        )
    except OSError:
        return []
    if proc.returncode != 0:
        return []
    return sorted(set(proc.stdout.split()))


def unresolved_refs(root: Path, text: str) -> List[Dict[str, object]]:
    """Unresolved commit references in ``text`` with suggestion metadata."""
    commits = commit_list(root)
    cache: Dict[str, bool] = {}
    refs = extract_refs(text, HANDOFF_NAME)
    cache.update(resolve_shas_batch(root, {str(r["sha"]) for r in refs}))
    unresolved: List[Dict[str, object]] = []
    for ref in refs:
        sha = str(ref["sha"])
        if sha not in cache:
            cache[sha] = resolve_sha(root, sha)
        if cache[sha]:
            continue
        candidate = nearest_sha(sha, commits)
        unresolved.append(
            {
                "file": ref["file"],
                "line": ref["line"],
                "sha": sha,
                "nearest": candidate[0][:12] if candidate else None,
                "shared": candidate[1] if candidate else 0,
            }
        )
    unresolved.sort(key=lambda entry: (int(entry["line"]), str(entry["sha"])))
    return unresolved


def evidence_findings(sections: List[Section]) -> List[Dict[str, object]]:
    """[VM]/[H] numbered entries missing a commit SHA or a date."""
    findings: List[Dict[str, object]] = []
    for section in sections:
        if section.number is None:
            continue
        text = section.text()
        if not EVIDENCE_RE.search(text):
            continue
        missing: List[str] = []
        if not ENTRY_SHA_RE.search(text):
            missing.append("sha")
        if not DATE_RE.search(text):
            missing.append("date")
        if missing:
            findings.append(
                {
                    "line": section.line_no,
                    "number": section.number,
                    "missing": missing,
                }
            )
    return findings


def build_plan(root: Path, text: str) -> Dict[str, object]:
    """Everything the CLI prints, computed deterministically."""
    preamble, sections = split_document(text)
    reordered = reordered_sections(sections)
    changed = sum(1 for old, new in zip(sections, reordered) if old is not new)
    return {
        "preamble": preamble,
        "sections": sections,
        "reordered": reordered,
        "proposed": proposed_text(preamble, reordered),
        "numbered": sum(1 for section in sections if section.number is not None),
        "changed": changed,
        "order_findings": ordering_findings(sections),
        "unnumbered": unnumbered_headings(sections),
        "unresolved": unresolved_refs(root, text),
        "evidence": evidence_findings(sections),
    }


def _render_plan(plan: Dict[str, object], diff: List[str], applied: bool) -> str:
    out: List[str] = ["# HANDOFF.md reorder/repair plan (read-only unless --apply)"]
    out.append(f"# numbered entries: {plan['numbered']}; re-slotted: {plan['changed']}")
    findings = plan["order_findings"]
    out.append(f"# out-of-order ascents: {len(findings)}")
    for finding in findings:
        out.append(
            f"#   line {finding['line']}: 0a{finding['number']} follows "
            f"0a{finding['previous_number']} (line {finding['previous_line']})"
        )
    unnumbered = plan["unnumbered"]
    out.append(f"# unnumbered headings: {len(unnumbered)}")
    for heading in unnumbered:
        out.append(f"#   line {heading['line']}: {heading['heading']}")
    unresolved = plan["unresolved"]
    out.append(f"# unresolved commit refs: {len(unresolved)}")
    for ref in unresolved:
        suggestion = f"git log --all --grep={ref['sha']}"
        if ref["nearest"]:
            suggestion += (
                f"; nearest={ref['nearest']} (shared prefix {ref['shared']})"
            )
        out.append(f"#   {ref['file']}:{ref['line']} {ref['sha']} -> {suggestion}")
    evidence = plan["evidence"]
    out.append(f"# [VM]/[H] entries missing SHA/date: {len(evidence)}")
    for entry in evidence:
        out.append(
            f"#   line {entry['line']}: 0a{entry['number']} "
            f"missing {'+'.join(entry['missing'])}"
        )
    if applied:
        out.append("# applied: HANDOFF.md written")
    out.append("")
    return "\n".join(out) + "".join(diff)


def _unified_diff(original: str, proposed: str) -> List[str]:
    return list(
        difflib.unified_diff(
            original.splitlines(keepends=True),
            proposed.splitlines(keepends=True),
            fromfile=f"a/{HANDOFF_NAME}",
            tofile=f"b/{HANDOFF_NAME}",
            n=3,
        )
    )


def handoff_is_dirty(root: Path) -> bool:
    try:
        proc = subprocess.run(
            ["git", "diff", "--quiet", "--", HANDOFF_NAME],
            cwd=str(root),
            check=False,
        )
    except OSError:
        return True
    return proc.returncode != 0


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Print a deterministic reorder/repair plan for HANDOFF.md."
    )
    parser.add_argument("--root", default=None, help="repository root (default: repo of this script)")
    parser.add_argument(
        "--apply",
        action="store_true",
        help="write the proposed order when HANDOFF.md has no uncommitted changes",
    )
    args = parser.parse_args(argv)

    root = (Path(args.root) if args.root else REPO_ROOT).resolve()
    path = root / HANDOFF_NAME
    try:
        original = path.read_text(encoding="utf-8")
    except OSError as error:
        print(f"error: cannot read {path}: {error}", file=sys.stderr)
        return 2

    plan = build_plan(root, original)
    proposed = str(plan["proposed"])
    diff = _unified_diff(original, proposed)

    applied = False
    if args.apply and diff:
        if handoff_is_dirty(root):
            print(
                "refused: HANDOFF.md has uncommitted changes "
                "(git diff --quiet -- HANDOFF.md is non-zero)",
                file=sys.stderr,
            )
            return 3
        try:
            path.write_text(proposed, encoding="utf-8")
        except OSError as error:
            print(f"error: cannot write {path}: {error}", file=sys.stderr)
            return 2
        applied = True

    sys.stdout.write(_render_plan(plan, diff, applied))
    return 0


if __name__ == "__main__":
    sys.exit(main())
