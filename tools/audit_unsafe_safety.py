#!/usr/bin/env python3
"""Unsafe-code justification auditor for the WDDM kernel miniport.

Scans every ``*.rs`` file under ``kernel-wddm/src/`` and requires every
``unsafe`` block, ``unsafe fn`` and ``unsafe impl`` to carry an adjacent
justification:

- blocks and impls: a ``// SAFETY:`` comment on the same line, or on one
  of the three preceding lines with only blank/comment lines between
  the marker and the site;
- ``unsafe fn`` definitions: a ``/// # Safety`` doc section in the
  preceding doc-comment/attribute block, or a ``// SAFETY:`` comment
  within the same adjacency window.

Detection runs on comment/string-blanked text (reusing
``tools/audit_panic_sites.py`` cleaning and test-span exclusion), so
mentions inside comments, strings or ``#[cfg(test)]`` code do not
count as sites. Justification markers are read from the original
text. A marker-looking string literal does not count (odd-quote
heuristic, same as the panic-site auditor).

Baseline mode mirrors ``tools/audit_panic_sites.py --baseline``: sites
are keyed by (file, kind, normalized source text) as a multiset —
never by line number — and the run fails only on *new* uncovered
sites. ``--write-baseline`` regenerates
``tools/unsafe_safety_baseline.json`` (stable sorted ordering).

Usage:
    python3 tools/audit_unsafe_safety.py [--root <dir>] [--json]
        [--strict] [--baseline <json> [--write-baseline]]
        [--markdown <out>]

Exit 0 when no uncovered site is new (informational without
``--strict``/``--baseline``), 1 with ``--strict`` when any site is
uncovered or with ``--baseline`` when new sites appear, 2 on baseline
load errors. Evidence tag for generated statements: ``[A]``.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from collections import Counter
from pathlib import Path
from typing import Dict, List, Optional

sys.path.insert(0, str(Path(__file__).resolve().parent))

from audit_panic_sites import (  # noqa: E402
    is_test_filename,
    normalize_site_text,
    strip_comments_and_strings,
    test_module_spans,
)

REPO_ROOT = Path(__file__).resolve().parent.parent
from refactor2_logical_sources import is_r2_portion, read_text_for  # noqa: E402
from source_pin_registry import load_registry  # noqa: E402

SCAN_ROOT = "kernel-wddm/src"

KIND_BLOCK = "block"
KIND_FN = "fn"
KIND_IMPL = "impl"
KINDS = (KIND_BLOCK, KIND_FN, KIND_IMPL)
BASELINE_VERSION = 1

UNSAFE_BLOCK_RE = re.compile(r"\bunsafe\s*\{")
UNSAFE_FN_RE = re.compile(
    r"\bunsafe\s+(?:extern\s+\"[^\"]*\"\s+)?fn\b"
    r"|\bunsafe\s+extern\s+\"[^\"]*\"\s+fn\b"
)
UNSAFE_IMPL_RE = re.compile(r"\bunsafe\s+impl\b")
SAFETY_RE = re.compile(r"//\s*SAFETY:")
DOC_SAFETY_RE = re.compile(r"///\s*#\s*Safety\b")


def _line_number(cleaned: str, position: int) -> int:
    return cleaned.count("\n", 0, position) + 1


def _line_text(text: str, position: int) -> str:
    start = text.rfind("\n", 0, position) + 1
    end = text.find("\n", position)
    if end < 0:
        end = len(text)
    return text[start:end].strip()[:120]


def _in_spans(position: int, spans: List[tuple]) -> bool:
    return any(start <= position < end for start, end in spans)


def _marker_kind_at(original_line: str) -> Optional[str]:
    """'safety' / 'doc' when the line carries a justification marker."""
    if DOC_SAFETY_RE.search(original_line):
        return "doc"
    for match in SAFETY_RE.finditer(original_line):
        prefix = original_line[: match.start()]
        if len(re.findall(r'(?<!\\)"', prefix)) % 2 == 1:
            continue  # inside a string literal
        return "safety"
    return None


def _is_justified(
    original_lines: List[str], line_no: int, kind: str
) -> bool:
    """Adjacency check: marker on the site line or up to 3 lines above.

    Lines strictly between the marker and the site must be blank or
    comment-only (a `///` doc line counts for fn sites).
    """
    index = line_no - 1
    for back in range(0, 4):
        marker_idx = index - back
        if marker_idx < 0:
            break
        found = _marker_kind_at(original_lines[marker_idx])
        if found is None:
            if back == 0:
                continue
            # Only blank/comment lines may intervene.
            stripped = original_lines[marker_idx].strip()
            if stripped and not stripped.startswith("//"):
                return False
            continue
        if found == "doc" and kind != KIND_FN:
            continue
        between = original_lines[marker_idx + 1 : index + 1]
        for mid in between[:-1] if back else []:
            stripped = mid.strip()
            if stripped and not stripped.startswith("//"):
                return False
        return True
    return False


def scan_text(text: str, filename: str) -> List[Dict[str, object]]:
    """Uncovered unsafe sites in one Rust source text."""
    if is_test_filename(filename):
        return []
    cleaned = strip_comments_and_strings(text)
    spans = test_module_spans(cleaned)
    original_lines = text.splitlines()
    sites: List[Dict[str, object]] = []

    def consider(position: int, kind: str) -> None:
        if _in_spans(position, spans):
            return
        line_no = _line_number(cleaned, position)
        if _is_justified(original_lines, line_no, kind):
            return
        sites.append(
            {
                "file": filename,
                "line": line_no,
                "kind": kind,
                "text": _line_text(text, position),
                "_position": position,
            }
        )

    for match in UNSAFE_IMPL_RE.finditer(cleaned):
        consider(match.start(), KIND_IMPL)
    for match in UNSAFE_FN_RE.finditer(cleaned):
        consider(match.start(), KIND_FN)
    # Blocks: an `unsafe {` that is the body of an `unsafe fn`/`unsafe impl`
    # header is the same site, not a second one. Skip a block whose line
    # also matched fn/impl detection at an earlier position on that line.
    fn_impl_positions = [s["_position"] for s in sites]
    for match in UNSAFE_BLOCK_RE.finditer(cleaned):
        position = match.start()
        line_start = cleaned.rfind("\n", 0, position) + 1
        if any(line_start <= p < position for p in fn_impl_positions):
            continue
        consider(position, KIND_BLOCK)

    sites.sort(key=lambda s: (int(s["line"]), int(s["_position"]), str(s["kind"])))
    for site in sites:
        del site["_position"]
    return sites


def covered_count(text: str, filename: str) -> int:
    """Total unsafe sites (covered + uncovered) in one source text."""
    if is_test_filename(filename):
        return 0
    cleaned = strip_comments_and_strings(text)
    spans = test_module_spans(cleaned)
    total = 0
    seen_lines = set()
    for pattern in (UNSAFE_IMPL_RE, UNSAFE_FN_RE, UNSAFE_BLOCK_RE):
        for match in pattern.finditer(cleaned):
            if _in_spans(match.start(), spans):
                continue
            line = _line_number(cleaned, match.start())
            key = (line, "header" if pattern is not UNSAFE_BLOCK_RE else "block")
            if key in seen_lines:
                continue
            seen_lines.add(key)
            total += 1
    return total


def audit_unsafe_safety(root: Optional[Path] = None) -> Dict[str, object]:
    """Scan all kernel sources; report uncovered unsafe sites."""
    scan_root = Path(root) if root is not None else REPO_ROOT
    src_dir = scan_root / SCAN_ROOT
    sites: List[Dict[str, object]] = []
    by_file: Dict[str, Dict[str, int]] = {}
    files_scanned = 0
    total_sites = 0
    registry = load_registry(scan_root)
    for path in sorted(src_dir.rglob("*.rs")):
        rel = "kernel-wddm/src/" + path.relative_to(src_dir).as_posix()
        if is_r2_portion(registry, rel):
            continue
        text = read_text_for(registry, scan_root, path, errors="replace")
        files_scanned += 1
        total_sites += covered_count(text, rel)
        found = scan_text(text, rel)
        if found:
            counts = {kind: 0 for kind in KINDS}
            for site in found:
                counts[str(site["kind"])] += 1
            by_file[rel] = counts
            sites.extend(found)
    sites.sort(key=lambda s: (str(s["file"]), int(s["line"]), str(s["kind"])))
    totals = {kind: 0 for kind in KINDS}
    for site in sites:
        totals[str(site["kind"])] += 1
    return {
        "ok": not sites,
        "files": files_scanned,
        "total_sites": total_sites,
        "covered_sites": total_sites - len(sites),
        "totals": totals,
        "by_file": by_file,
        "sites": sites,
    }


def site_key(site: Dict[str, object]) -> tuple:
    """Line-shift-tolerant baseline key: file + kind + normalized text."""
    return (
        str(site["file"]),
        str(site["kind"]),
        normalize_site_text(site.get("text", "")),
    )


def baseline_entries(report: Dict[str, object]) -> List[Dict[str, str]]:
    entries = [
        {"file": file, "kind": kind, "text": text}
        for file, kind, text in (site_key(s) for s in report["sites"])  # type: ignore[union-attr]
    ]
    entries.sort(key=lambda e: (e["file"], e["kind"], e["text"]))
    return entries


def write_baseline(report: Dict[str, object], path: Path) -> int:
    entries = baseline_entries(report)
    data = {
        "version": BASELINE_VERSION,
        "sites": entries,
        "totals": report["totals"],
    }
    path.write_text(
        json.dumps(data, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    return len(entries)


def load_baseline(path: Path) -> Counter:
    data = json.loads(path.read_text(encoding="utf-8"))
    return Counter(
        (
            str(entry["file"]),
            str(entry["kind"]),
            normalize_site_text(entry.get("text", "")),
        )
        for entry in data["sites"]
    )


def new_sites(report: Dict[str, object], baseline: Counter) -> List[Dict[str, object]]:
    remaining = Counter(baseline)
    fresh: List[Dict[str, object]] = []
    for site in report["sites"]:  # type: ignore[union-attr]
        key = site_key(site)
        if remaining.get(key, 0) > 0:
            remaining[key] -= 1
        else:
            fresh.append(site)
    return fresh


def render_markdown(report: Dict[str, object]) -> str:
    lines = [
        "# Unsafe Safety Audit (kernel-wddm)",
        "",
        "Machine-generated by `tools/audit_unsafe_safety.py` from static source "
        "scanning. Evidence tag: `[A]` (static mechanical audit) — not runtime "
        "`[V]` or bare-metal `[H]` verification.",
        "",
        "## Summary",
        "",
        f"- Files scanned: {report['files']}",
        f"- Unsafe sites (block/fn/impl): {report['total_sites']}",
        f"- Covered by an adjacent `// SAFETY:` / `/// # Safety`: {report['covered_sites']}",
        f"- Uncovered: {len(report['sites'])}",  # type: ignore[arg-type]
        "",
        "## Uncovered Sites By File",
        "",
        "| File | block | fn | impl | Total |",
        "|---|---|---|---|---|",
    ]
    by_file: Dict[str, Dict[str, int]] = report["by_file"]  # type: ignore[assignment]
    for rel in sorted(by_file):
        counts = by_file[rel]
        total = sum(counts.values())
        lines.append(
            f"| `{rel}` | {counts.get('block', 0)} | {counts.get('fn', 0)} | "
            f"{counts.get('impl', 0)} | {total} |"
        )
    lines.append("")
    lines.append("## Uncovered Sites")
    lines.append("")
    if not report["sites"]:
        lines.append("None. Every unsafe site carries an adjacent justification.")
        lines.append("")
    for site in report["sites"]:  # type: ignore[union-attr]
        lines.append(
            f"- `{site['file']}:{site['line']}` [{site['kind']}] {site['text']}"
        )
    if report["sites"]:
        lines.append("")
    return "\n".join(lines)


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Audit unsafe-site SAFETY justifications in kernel-wddm."
    )
    parser.add_argument("--root", default=None,
                        help="tree to scan (default: repo root)")
    parser.add_argument("--json", action="store_true", help="print JSON report")
    parser.add_argument("--strict", action="store_true",
                        help="exit 1 when any site is uncovered")
    parser.add_argument("--baseline", default=None,
                        help="baseline JSON to compare against (fails only on new sites)")
    parser.add_argument("--write-baseline", action="store_true",
                        help="regenerate the --baseline file and exit 0")
    parser.add_argument("--markdown", default=None, metavar="OUT",
                        help="write the Markdown report to OUT and exit 0")
    args = parser.parse_args(argv)

    if args.write_baseline and not args.baseline:
        parser.error("--write-baseline requires --baseline <json>")

    report = audit_unsafe_safety(Path(args.root) if args.root else None)

    if args.write_baseline:
        write_path = Path(args.baseline)
        if not write_path.is_absolute():
            write_path = (Path(args.root) if args.root else REPO_ROOT) / write_path
        count = write_baseline(report, write_path)
        print(f"wrote baseline {write_path}: {count} sites")
        return 0

    if args.markdown:
        out_path = Path(args.markdown)
        if not out_path.is_absolute():
            out_path = (Path(args.root) if args.root else REPO_ROOT) / out_path
        out_path.write_text(render_markdown(report) + "\n", encoding="utf-8")
        print(f"wrote {out_path}")
        return 0

    baseline_new: List[Dict[str, object]] = []
    if args.baseline:
        baseline_path = Path(args.baseline)
        if not baseline_path.is_absolute():
            repo = Path(args.root).resolve() if args.root else REPO_ROOT
            baseline_path = repo / baseline_path
        try:
            known = load_baseline(baseline_path)
        except (OSError, ValueError, KeyError, TypeError) as exc:
            message = f"cannot load baseline {baseline_path}: {exc}"
            if args.json:
                print(json.dumps({"ok": False, "error": message}, indent=2))
            else:
                print(message, file=sys.stderr)
            return 2
        baseline_new = new_sites(report, known)
        report["baseline_known"] = sum(known.values())
        report["baseline_new_count"] = len(baseline_new)
        report["new_sites"] = baseline_new
        report["ok"] = not baseline_new

    if args.json:
        print(json.dumps(report, indent=2))
    else:
        totals = report["totals"]
        print(
            f"unsafe sites: {report['total_sites']} "
            f"(covered {report['covered_sites']}, uncovered {len(report['sites'])})"
        )
        print(
            "uncovered by kind: "
            + ", ".join(f"{k}={totals[k]}" for k in KINDS)  # type: ignore[index]
        )
        for rel in sorted(report["by_file"]):  # type: ignore[union-attr]
            counts = report["by_file"][rel]  # type: ignore[index]
            detail = " ".join(
                f"{k}={counts[k]}" for k in KINDS if counts.get(k)  # type: ignore[union-attr]
            )
            print(f"  {rel}: {detail}")
        for site in report["sites"]:  # type: ignore[union-attr]
            print(f"  {site['file']}:{site['line']} [{site['kind']}] {site['text']}")
        if args.baseline:
            print(
                f"baseline: known={report['baseline_known']} "
                f"new={report['baseline_new_count']}"
            )
            for site in baseline_new:
                print(f"  NEW {site['file']}:{site['line']} [{site['kind']}] {site['text']}")

    if args.baseline:
        return 1 if baseline_new else 0
    if args.strict and report["sites"]:
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
