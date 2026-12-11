#!/usr/bin/env python3
"""Docs evidence-tag & unverified-disclosure parity gate (stdlib only).

Two checks over ``docs/*.md``:

1. Model-doc evidence hygiene. Every ``docs/*_MODEL.md`` plus
   ``docs/UMD_DXBC.md`` and ``docs/UMD_CMDSTREAM.md`` must have

   - zero untagged evidence violations under
     ``tools/audit_evidence_tags.py`` logic (reused via
     ``find_untagged``: strong verification words in prose require an
     ``[A] [D] [E] [V] [O] [T] [VM] [H]`` tag on the line or in the
     first paragraph of its heading section), and
   - at least one explicit unverified disclosure (``UNVERIFIED`` /
     ``Unverified`` mention, or a ``NOT-GPU-VERIFIED`` style negation),
     so no offline model doc can omit its hardware-verification
     status.

   One deliberate refinement of the upstream logic: a flagged line
   whose full source text carries an explicit negation
   (``NOT-GPU-VERIFIED``, ``NOT VERIFIED``, ``not verified``) is an
   honest disclosure, not a claim. Such lines are counted separately
   as ``negated_disclosures`` and are not violations. (Upstream
   ``find_untagged`` already excuses the whole word ``unverified``;
   the negation filter covers the ``NOT-GPU-VERIFIED`` form it does
   not.) At authoring time the only such lines in the model docs are
   the four ``NOT-GPU-VERIFIED`` markers in the two UMD docs.

2. Clean-room compliance over all ``docs/*.md``:

   - no local Windows user paths that reference proprietary ref
     binaries committed as repo assets (a ``<drive>:\\Users\\<name>\\``
     path naming a ref tree or a ``.sys``/``.dll``/``.bin``/``.fw``/
     ``.exe``/``.cat`` artifact);
   - no broken generated headers: every doc for which
     ``audit_docs_index.detect_generated`` reports generated must
     name a ``tools/*.py`` generator that exists on disk.

Usage:
    python3 tools/audit_docs_metadata.py [--root <dir>] [--json]
        [--strict]

``--json`` prints ``{ok, root, totals, model_docs, cleanroom_violations,
broken_generated_headers}``. Exit 0 always, except ``--strict``
exits 1 when the report is not ok. Evidence: ``[A]`` static audit.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional

REPO_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(Path(__file__).resolve().parent))

import audit_docs_index  # noqa: E402
import audit_evidence_tags  # noqa: E402

EXTRA_MODEL_DOCS = ("docs/UMD_DXBC.md", "docs/UMD_CMDSTREAM.md")

NEGATED_DISCLOSURE_RE = re.compile(
    r"(?i)\bnot[- ]gpu[- ]verified\b|\bnot[- ]verified\b|\bnever\s+verified\b"
)
DISCLOSURE_RE = re.compile(r"(?i)\bunverified\b|not[- ]gpu[- ]verified")
WIN_USER_PATH_RE = re.compile(r"[A-Za-z]:\\Users\\[^\s`'\")\]]+")
REF_BINARY_HINT_RE = re.compile(
    r"(?i)(nvdriver-ref|nvlddmkm|\.(?:sys|dll|bin|fw|exe|cat)\b)"
)
MAX_TEXT_CHARS = 140


def model_doc_paths(root: Path) -> List[Path]:
    """``docs/*_MODEL.md`` plus the two named UMD model docs, sorted."""
    docs_dir = root / "docs"
    found = sorted(docs_dir.glob("*_MODEL.md")) if docs_dir.is_dir() else []
    seen = {p.as_posix() for p in found}
    for rel in EXTRA_MODEL_DOCS:
        path = root / rel
        if path.is_file() and path.as_posix() not in seen:
            found.append(path)
            seen.add(path.as_posix())
    return sorted(found)


def audit_model_doc(root: Path, path: Path) -> Dict[str, object]:
    """Evidence-tag violations (minus honest negations) + disclosure."""
    rel = path.relative_to(root).as_posix()
    text = path.read_text(encoding="utf-8", errors="replace")
    lines = text.splitlines()
    negated: List[Dict[str, object]] = []
    violations: List[Dict[str, object]] = []
    for entry in audit_evidence_tags.find_untagged(text, rel):
        line_no = int(entry["line"])
        source_line = lines[line_no - 1] if 0 < line_no <= len(lines) else ""
        if NEGATED_DISCLOSURE_RE.search(source_line):
            negated.append(entry)
        else:
            violations.append(entry)
    mentions = len(DISCLOSURE_RE.findall(text))
    return {
        "file": rel,
        "untagged_violations": violations,
        "negated_disclosures": negated,
        "disclosure_mentions": mentions,
        "has_disclosure": mentions > 0,
        "ok": not violations and mentions > 0,
    }


def cleanroom_violations(root: Path) -> List[Dict[str, object]]:
    """Windows user paths referencing ref binaries, over ``docs/*.md``."""
    violations: List[Dict[str, object]] = []
    docs_dir = root / "docs"
    if not docs_dir.is_dir():
        return violations
    for path in sorted(docs_dir.glob("*.md")):
        rel = path.relative_to(root).as_posix()
        text = path.read_text(encoding="utf-8", errors="replace")
        for line_no, line in enumerate(text.splitlines(), start=1):
            match = WIN_USER_PATH_RE.search(line)
            if match and REF_BINARY_HINT_RE.search(match.group(0)):
                violations.append(
                    {
                        "file": rel,
                        "line": line_no,
                        "path": match.group(0)[:MAX_TEXT_CHARS],
                        "text": line.strip()[:MAX_TEXT_CHARS],
                    }
                )
    return violations


def broken_generated_headers(root: Path) -> List[Dict[str, object]]:
    """Generated docs whose named ``tools/*.py`` generator is missing."""
    broken: List[Dict[str, object]] = []
    docs_dir = root / "docs"
    if not docs_dir.is_dir():
        return broken
    for path in sorted(docs_dir.glob("*.md")):
        text = path.read_text(encoding="utf-8", errors="replace")
        generated, generator = audit_docs_index.detect_generated(text)
        if not generated:
            continue
        if generator is None or not (root / generator).is_file():
            broken.append(
                {
                    "file": path.relative_to(root).as_posix(),
                    "generator": generator,
                }
            )
    return broken


def audit_docs_metadata(root: Optional[Path] = None) -> Dict[str, object]:
    """Run both docs-metadata checks under ``root`` (default: repo root)."""
    base = (root or REPO_ROOT).resolve()
    model_docs = [audit_model_doc(base, p) for p in model_doc_paths(base)]
    cleanroom = cleanroom_violations(base)
    broken = broken_generated_headers(base)
    docs_scanned = (
        len(list((base / "docs").glob("*.md"))) if (base / "docs").is_dir() else 0
    )
    untagged_total = sum(len(m["untagged_violations"]) for m in model_docs)
    without_disclosure = sum(1 for m in model_docs if not m["has_disclosure"])
    totals = {
        "model_docs": len(model_docs),
        "docs_scanned": docs_scanned,
        "untagged_violations": untagged_total,
        "docs_without_disclosure": without_disclosure,
        "negated_disclosures": sum(
            len(m["negated_disclosures"]) for m in model_docs
        ),
        "cleanroom_violations": len(cleanroom),
        "broken_generated_headers": len(broken),
    }
    return {
        "ok": untagged_total == 0
        and without_disclosure == 0
        and not cleanroom
        and not broken,
        "root": str(base),
        "totals": totals,
        "model_docs": model_docs,
        "cleanroom_violations": cleanroom,
        "broken_generated_headers": broken,
    }


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=REPO_ROOT)
    parser.add_argument("--json", action="store_true", help="print the JSON report")
    parser.add_argument(
        "--strict",
        action="store_true",
        help="exit 1 when any violation exists",
    )
    args = parser.parse_args(argv)
    report = audit_docs_metadata(args.root)
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        totals = report["totals"]
        verdict = "PASS" if report["ok"] else "FAIL"
        print(
            f"[{verdict}] docs metadata: model_docs={totals['model_docs']} "
            f"docs_scanned={totals['docs_scanned']} "
            f"untagged={totals['untagged_violations']} "
            f"no_disclosure={totals['docs_without_disclosure']} "
            f"negated={totals['negated_disclosures']} "
            f"cleanroom={totals['cleanroom_violations']} "
            f"broken_headers={totals['broken_generated_headers']}"
        )
        for model in report["model_docs"]:
            for entry in model["untagged_violations"]:
                print(
                    f"  [UNTAGGED] {entry['file']}:{entry['line']} "
                    f"({entry['word']}): {entry['text']}"
                )
            if not model["has_disclosure"]:
                print(f"  [NO-DISCLOSURE] {model['file']}")
        for entry in report["cleanroom_violations"]:
            print(f"  [CLEANROOM] {entry['file']}:{entry['line']}: {entry['path']}")
        for entry in report["broken_generated_headers"]:
            print(
                f"  [BROKEN-HEADER] {entry['file']}: generator={entry['generator']}"
            )
    if args.strict and not report["ok"]:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
