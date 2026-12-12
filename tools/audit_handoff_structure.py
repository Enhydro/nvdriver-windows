#!/usr/bin/env python3
"""HANDOFF.md structure auditor (stdlib only, read-only).

Validates the engineering handoff log against the claims its own
header makes (latest status at the top):

1. Ordering: numbered entries (``## 0aNNN.`` headings) have unique
   numbers and appear newest-first (strictly descending, no adjacent
   ascent). Unnumbered ``## 0a.`` headings are reported separately.
2. Commit references: every commit SHA cited (per
   ``tools/audit_commit_refs.py`` extraction) resolves in this repo
   via read-only ``git cat-file``.
3. Evidence tags: every bracketed uppercase tag token is in the
   allowed set ``[A] [D] [E] [V] [O] [T] [VM] [H]`` (the
   ``tools/audit_evidence_tags.py`` set; Markdown link text followed
   by ``(`` is not a tag).
4. [VM]/[H] evidence: every numbered entry claiming ``[VM]`` or
   ``[H]`` names a commit SHA (7-12 hex token) and a date
   (``YYYY-MM-DD``) somewhere in the entry.
5. Weak claims: prose lines with a strong verification word whose
   only evidence tags are ``[A]``/``[V]`` (reported as warnings; they
   do not affect ``ok``). ``UNVERIFIED`` lines are already honest, as
   are negated uses ("not proven") and transfer uses of "passes"
   ("passes them", "passes -Flag").

Usage:
    python3 tools/audit_handoff_structure.py [--root <dir>] [--json]
        [--markdown] [--strict]

Default output is a PASS/FAIL scorecard. ``--json`` prints the report
dict (``ok`` covers checks 1-4). ``--markdown`` prints the generated
audit document (see ``docs/HANDOFF_STRUCTURE_AUDIT.md``). Exit 0
always unless ``--strict`` is given and the report is not ok.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Callable, Dict, List, Optional

_TOOLS_DIR = Path(__file__).resolve().parent
if str(_TOOLS_DIR) not in sys.path:
    sys.path.insert(0, str(_TOOLS_DIR))

from audit_commit_refs import _strip_fences, extract_refs, resolve_sha, resolve_shas_batch  # noqa: E402
from audit_evidence_tags import STRONG_WORD_RE, UNVERIFIED_RE  # noqa: E402

REPO_ROOT = _TOOLS_DIR.parent
ALLOWED_TAGS = {"A", "D", "E", "V", "O", "T", "VM", "H"}

ENTRY_RE = re.compile(r"^##\s+0a(\d+)\.\s")
UNNUMBERED_ENTRY_RE = re.compile(r"^##\s+0a\.\s")
HEADING2_RE = re.compile(r"^##\s+")
TAG_RE = re.compile(r"\[\s*(VM|A|D|E|V|O|T|H)\s*\]")
UNKNOWN_TAG_RE = re.compile(r"(?<![A-Za-z0-9_])\[([A-Z][A-Z0-9_-]{0,11})\](?!\()")
DATE_RE = re.compile(r"\b\d{4}-\d{2}-\d{2}\b")
ENTRY_SHA_RE = re.compile(
    r"(?<![0-9a-f])(?=[0-9a-f]*\d)(?=[0-9a-f]*[a-f])[0-9a-f]{7,12}(?![0-9a-f])",
    re.IGNORECASE,
)
MAX_TEXT_CHARS = 140


def _heading_text(line: str) -> str:
    return line.lstrip("#").strip()[:MAX_TEXT_CHARS]


def parse_entries(lines: List[str]):
    """Numbered ``## 0aNNN.`` entries and unnumbered ``## 0a.`` headings."""
    numbered: List[Dict[str, object]] = []
    unnumbered: List[Dict[str, object]] = []
    for index, line in enumerate(lines):
        match = ENTRY_RE.match(line)
        if match:
            numbered.append(
                {"number": int(match.group(1)), "line": index + 1}
            )
        elif UNNUMBERED_ENTRY_RE.match(line):
            unnumbered.append(
                {"line": index + 1, "heading": _heading_text(line)}
            )
    return numbered, unnumbered


def _ordering_findings(numbered, unnumbered):
    by_number: Dict[int, List[int]] = {}
    for entry in numbered:
        by_number.setdefault(int(entry["number"]), []).append(int(entry["line"]))
    duplicates = [
        {"number": number, "lines": lines}
        for number, lines in sorted(by_number.items())
        if len(lines) > 1
    ]
    out_of_order = []
    for previous, current in zip(numbered, numbered[1:]):
        if int(current["number"]) > int(previous["number"]):
            out_of_order.append(
                {
                    "line": current["line"],
                    "number": current["number"],
                    "previous_line": previous["line"],
                    "previous_number": previous["number"],
                }
            )
    return duplicates, out_of_order, unnumbered


def _vm_h_violations(lines: List[str]):
    violations: List[Dict[str, object]] = []
    section_start: Optional[int] = None
    section_number: Optional[int] = None

    def finish(end_index: int) -> None:
        if section_start is None or section_number is None:
            return
        text = "\n".join(lines[section_start:end_index])
        tags = set(TAG_RE.findall(text))
        if not tags & {"VM", "H"}:
            return
        missing: List[str] = []
        if not ENTRY_SHA_RE.search(text):
            missing.append("sha")
        if not DATE_RE.search(text):
            missing.append("date")
        if missing:
            violations.append(
                {
                    "entry": section_number,
                    "line": section_start + 1,
                    "missing": missing,
                }
            )

    for index, line in enumerate(lines):
        if HEADING2_RE.match(line):
            finish(index)
            match = ENTRY_RE.match(line)
            section_start = index
            section_number = int(match.group(1)) if match else None
    finish(len(lines))
    return violations


def audit_handoff_structure(
    root: Optional[Path] = None,
    text: Optional[str] = None,
    resolver: Optional[Callable[[str], bool]] = None,
) -> Dict[str, object]:
    """Audit HANDOFF.md structure; returns the JSON report dict."""
    repo = (root or REPO_ROOT).resolve()
    if text is None:
        handoff = repo / "HANDOFF.md"
        text = (
            handoff.read_text(encoding="utf-8", errors="replace")
            if handoff.is_file()
            else ""
        )
    cleaned_lines = _strip_fences(text).splitlines()
    numbered, unnumbered = parse_entries(cleaned_lines)
    duplicates, out_of_order, unnumbered = _ordering_findings(numbered, unnumbered)

    cache: Dict[str, bool] = {}

    def resolves(sha: str) -> bool:
        if resolver is not None:
            return bool(resolver(sha))
        if sha not in cache:
            cache[sha] = resolve_sha(repo, sha)
        return cache[sha]

    refs = extract_refs(text, "HANDOFF.md")
    if resolver is None:
        cache.update(resolve_shas_batch(repo, {str(r["sha"]) for r in refs}))
    unresolved_refs = [
        {"line": ref["line"], "sha": ref["sha"]}
        for ref in refs
        if not resolves(str(ref["sha"]))
    ]

    unknown_tags: List[Dict[str, object]] = []
    seen_unknown = set()
    weak_claims: List[Dict[str, object]] = []
    for index, line in enumerate(cleaned_lines):
        lineno = index + 1
        for match in UNKNOWN_TAG_RE.finditer(line):
            tag = match.group(1)
            if tag not in ALLOWED_TAGS and (lineno, tag) not in seen_unknown:
                seen_unknown.add((lineno, tag))
                unknown_tags.append({"line": lineno, "tag": tag})
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        if UNVERIFIED_RE.search(line):
            continue
        word_match = None
        for candidate in STRONG_WORD_RE.finditer(line):
            word = candidate.group(1).lower()
            prefix = line[max(0, candidate.start() - 18):candidate.start()].lower()
            if re.search(r"(?:\bnot|\bnever|\bno|n't)\s*$", prefix):
                continue
            suffix = line[candidate.end():]
            if word == "passes" and (
                re.match(r"\s+(them|it)\b", suffix)
                or suffix.lstrip().startswith("-")
            ):
                continue
            word_match = candidate
            break
        if not word_match:
            continue
        tags: List[str] = []
        for tag in TAG_RE.findall(line):
            if tag not in tags:
                tags.append(tag)
        if tags and set(tags) <= {"A", "V"}:
            weak_claims.append(
                {
                    "line": lineno,
                    "word": word_match.group(1).lower(),
                    "tags": tags,
                    "text": line.strip()[:MAX_TEXT_CHARS],
                }
            )

    vm_h_missing = _vm_h_violations(cleaned_lines)
    ok = not (
        duplicates
        or out_of_order
        or unnumbered
        or unresolved_refs
        or unknown_tags
        or vm_h_missing
    )
    return {
        "ok": ok,
        "entries": len(numbered),
        "duplicates": duplicates,
        "out_of_order": out_of_order,
        "unnumbered": unnumbered,
        "refs_total": len(refs),
        "unresolved_refs": unresolved_refs,
        "unknown_tags": unknown_tags,
        "vm_h_missing": vm_h_missing,
        "weak_claims": weak_claims,
    }


def _check_lines(report: Dict[str, object]):
    ordering_ok = not (
        report["duplicates"] or report["out_of_order"] or report["unnumbered"]
    )
    checks = [
        (
            ordering_ok,
            "ordering",
            f"entries={report['entries']} duplicates={len(report['duplicates'])} "
            f"out_of_order={len(report['out_of_order'])} "
            f"unnumbered={len(report['unnumbered'])}",
        ),
        (
            not report["unresolved_refs"],
            "commit_refs",
            f"total={report['refs_total']} "
            f"unresolved={len(report['unresolved_refs'])}",
        ),
        (
            not report["unknown_tags"],
            "evidence_tags",
            f"unknown={len(report['unknown_tags'])}",
        ),
        (
            not report["vm_h_missing"],
            "vm_h_evidence",
            f"violations={len(report['vm_h_missing'])}",
        ),
        (
            not report["weak_claims"],
            "weak_claims",
            f"findings={len(report['weak_claims'])}",
        ),
    ]
    return checks


def render_scorecard(report: Dict[str, object]) -> str:
    lines = [
        f"HANDOFF.md structure audit: {'PASS' if report['ok'] else 'FAIL'}"
    ]
    for ok, name, detail in _check_lines(report):
        if name == "weak_claims" and not ok:
            status = "WARN"
        else:
            status = "PASS" if ok else "FAIL"
        lines.append(f"[{status}] {name}: {detail}")
    return "\n".join(lines)


def _md_safe(text: object) -> str:
    return str(text).replace("](", "] (")


def render_markdown(report: Dict[str, object]) -> str:
    """Generated audit document (docs/HANDOFF_STRUCTURE_AUDIT.md)."""
    out: List[str] = [
        "# HANDOFF Structure Audit",
        "",
        "Machine-generated by `tools/audit_handoff_structure.py` from `HANDOFF.md`. "
        "Evidence tag: `[A]` (static mechanical audit).",
        "",
        "## Scorecard",
        "",
        "Static `[A]` audit of entry ordering, commit references, evidence tags, "
        "and [VM]/[H] entry contents.",
        "",
    ]
    for ok, name, detail in _check_lines(report):
        if name == "weak_claims" and not ok:
            status = "WARN"
        else:
            status = "PASS" if ok else "FAIL"
        out.append(f"- [{status}] {name}: {detail} `[A]`")
    out.append("")

    def section(title: str, bullets: List[str]) -> None:
        out.append(f"## {title}")
        out.append("")
        out.append("Static `[A]` findings for this check.")
        out.append("")
        if bullets:
            out.extend(bullets)
        else:
            out.append("- None.")
        out.append("")

    section(
        "Ordering",
        [
            f"- duplicate `0a{item['number']}` at "
            + ", ".join(f"HANDOFF.md:{line}" for line in item["lines"])
            for item in report["duplicates"]
        ]
        + [
            f"- HANDOFF.md:{item['line']}: `0a{item['number']}` follows "
            f"`0a{item['previous_number']}` (HANDOFF.md:{item['previous_line']})"
            for item in report["out_of_order"]
        ]
        + [
            f"- HANDOFF.md:{item['line']}: unnumbered entry {_md_safe(item['heading'])}"
            for item in report["unnumbered"]
        ],
    )
    section(
        "Commit references",
        [
            f"- HANDOFF.md:{item['line']}: `{item['sha']}` does not resolve"
            for item in report["unresolved_refs"]
        ],
    )
    section(
        "Evidence tags",
        [
            f"- HANDOFF.md:{item['line']}: `[{item['tag']}]` is not in the allowed set"
            for item in report["unknown_tags"]
        ],
    )
    section(
        "[VM]/[H] entries",
        [
            f"- `0a{item['entry']}` at HANDOFF.md:{item['line']}: missing "
            + ", ".join(item["missing"])
            for item in report["vm_h_missing"]
        ],
    )
    section(
        "Weak claims",
        [
            f"- HANDOFF.md:{item['line']}: `{item['word']}` with tags "
            f"{'/'.join('[' + tag + ']' for tag in item['tags'])} only: "
            f"{_md_safe(item['text'])}"
            for item in report["weak_claims"]
        ],
    )
    return "\n".join(out).rstrip() + "\n"


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Validate HANDOFF.md ordering, refs, tags, and evidence."
    )
    parser.add_argument(
        "--root",
        default=None,
        help="repository root (default: repo of this script)",
    )
    parser.add_argument("--json", action="store_true", help="print the JSON report")
    parser.add_argument(
        "--markdown",
        action="store_true",
        help="print the generated Markdown audit document",
    )
    parser.add_argument(
        "--strict",
        action="store_true",
        help="exit 1 when the report is not ok",
    )
    args = parser.parse_args(argv)

    report = audit_handoff_structure(Path(args.root) if args.root else None)
    if args.markdown:
        print(render_markdown(report), end="")
    elif args.json:
        print(json.dumps(report, indent=2))
    else:
        print(render_scorecard(report))
    if args.strict and not report["ok"]:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
