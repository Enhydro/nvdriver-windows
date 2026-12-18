#!/usr/bin/env python3
"""Kernel panic/abort site auditor (stdlib only, read-only).

Scans every ``*.rs`` file under ``kernel-wddm/src/``,
``src/nvidia/src/``, ``src/common/abi/src/`` and
``apps/nvdriver-cpl/src/`` for constructs that can panic or abort in
kernel mode (``panic = "abort"`` in the WDDM miniport means an
unexpected panic is a bugcheck):

- ``.unwrap()`` and ``.expect(`` on ``Option``/``Result``;
- ``panic!(``, ``unreachable!(``, ``todo!(``, ``unimplemented!(``;
- ``assert!(`` and ``assert_eq!(`` (``debug_assert*!`` is excluded).

Additionally, in production code under ``src/nvidia/src/``,
``src/common/abi/src/`` and ``apps/nvdriver-cpl/src/`` only, it flags
*potentially* panicking indexing (heuristic — guards are not proven):

- ``index``: ``x[i]`` where ``i`` is not a constant expression;
- ``slice``: ``x[a..b]`` / ``x[a..]`` / ``x[..b]`` where a present bound
  is not a constant expression (``x[..]`` cannot panic and is excluded,
  as are fully constant bounds);
- ``index_overflow``: arithmetic (``+``/``-``/``*``) inside an index or
  slice bound whose operands are not all constant — in
  ``overflow-checks = true`` + ``panic = "abort"`` builds the arithmetic
  itself can abort before the indexing is even reached;
- ``copy_from_slice``: a ``copy_from_slice`` call whose destination is
  a flagged index/slice expression, or whose source is not a fixed-size
  ``to_le_bytes()`` value — the lengths must match exactly at runtime.

A "constant expression" here is an integer literal, a SCREAMING_SNAKE
const path, a parenthesised constant, or arithmetic over constants
only. Literal-constant indices/slices are not flagged (documented
limitation: a literal slice of a runtime-short slice can still panic;
callers are expected to length-guard those). Flagged sites behind an
explicit length guard or on a provably-sized fixed array are false
positives by design — the fix for a true site is checked ``get()`` /
``get_mut()`` access or an explicit length guard returning the
module's error type.

Reported for each site: file, line, kind, and the source line (max 120
chars).

False-positive control:

- an inline suppression marker ``// panic-audit: guarded(<reason>)``
  on the same line as a site or on the immediately preceding line
  suppresses sites on that line; the reason is mandatory (>= 8
  characters) and must state the dominating guard;
- ``--baseline <json>`` compares against a committed baseline file
  and fails only on *new* sites. Sites are keyed by
  (file, kind, normalized source text) — never by line number — so
  line shifts do not churn the baseline. ``--write-baseline``
  regenerates the baseline from the current tree. Suppressed sites
  are excluded from both sides.

Deliberately ignored:

- anything inside a ``#[cfg(test)]`` module of any name (also
  ``#[cfg(all(test, ...))]``), matched to its module and skipped by
  brace depth;
- whole test files: ``tests.rs`` files and anything under a ``tests``
  path segment (separate ``#[cfg(test)] mod tests;`` files);
- const-evaluated layout asserts (``const _: () = assert!(...)``),
  which fail at compile time rather than panicking at runtime;
- ``//`` line comments and ``/* ... */`` block comments (nested);
- string literals, byte strings, char literals and raw strings;
- fenced Markdown-style samples do not occur in ``.rs`` files.

Usage:
    python3 tools/audit_panic_sites.py [--root <dir>] [--json]
        [--top N] [--strict] [--baseline <json> [--write-baseline]]

Exit 0 always (the report is informational), or 1 with ``--strict``
when at least one site is found. With ``--baseline``, exit 1 iff at
least one site is new relative to the baseline (2 on baseline load
errors); ``--write-baseline`` regenerates that file and exits 0.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from collections import Counter
from pathlib import Path
from typing import Dict, List, Optional, Tuple

sys.path.insert(0, str(Path(__file__).resolve().parent))
from refactor2_logical_sources import is_r2_portion, read_text_for  # noqa: E402
from source_pin_registry import load_registry  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parent.parent
SCAN_ROOTS = (
    "kernel-wddm/src",
    "src/nvidia/src",
    "src/common/abi/src",
    "apps/nvdriver-cpl/src",
)
# Indexing kinds are only reported under these roots (kernel-wddm is
# owned by a separate effort; classic panic kinds still scan it).
INDEX_SCAN_ROOTS = (
    "src/nvidia/src",
    "src/common/abi/src",
    "apps/nvdriver-cpl/src",
)
CLASSIC_KINDS = ("unwrap", "expect", "panic", "unreachable", "todo", "unimplemented", "assert")
INDEX_KINDS = ("index", "slice", "index_overflow", "copy_from_slice")
KINDS = CLASSIC_KINDS + INDEX_KINDS

TEST_MOD_RE = re.compile(
    r"#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]\s*(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+\w+"
)
CFG_ATTR_RE = re.compile(r"#\s*\[\s*cfg\s*\(([^]]*?)\)\s*\]")
CONST_ASSERT_PREFIX_RE = re.compile(r"const\s+_+\s*:\s*\(\s*\)\s*=\s*\{?\s*$")
CONST_ASSERT_WRAPPED_RE = re.compile(r"const\s+_+\s*:\s*\(\s*\)\s*=\s*$")
CONST_LITERAL_RE = re.compile(
    r"^\s*(?:0x[0-9a-fA-F_]+|\d[\d_]*|0b[01_]+|0o[0-7_]+)"
    r"(?:u8|u16|u32|u64|u128|usize|i8|i16|i32|i64|i128|isize)?\s*$"
)
SCREAMING_CONST_RE = re.compile(r"^\s*(?:[A-Za-z_][\w]*::)*[A-Z][A-Z0-9_]*\s*$")
COPY_FROM_SLICE_RE = re.compile(r"\.copy_from_slice\s*\(")
SUPPRESSION_RE = re.compile(r"//\s*panic-audit:\s*guarded\(([^)]*)\)")
SUPPRESSION_MIN_REASON = 8
BASELINE_VERSION = 1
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


def _is_test_cfg(inner: str) -> bool:
    """True for ``test`` or ``all(test, ...)`` cfg predicate bodies."""
    text = inner.strip()
    return bool(
        re.match(r"test(?:\s*,|\s*$)", text)
        or re.match(r"all\s*\(\s*test(?:\s*,|\s*\))", text)
    )


def test_module_spans(cleaned: str) -> List[Tuple[int, int]]:
    """Character spans of ``#[cfg(test)] mod <any name> { ... }`` blocks.

    Matches any module name (``tests``, ``chip_specs_tests``, ...),
    ``#[cfg(all(test, ...))]``, and ``pub``/``pub(crate)`` modules.
    External declarations (``mod tests;``) have no body here; the
    separate file is excluded by :func:`is_test_filename`.
    """
    spans: List[Tuple[int, int]] = []
    for match in CFG_ATTR_RE.finditer(cleaned):
        if not _is_test_cfg(match.group(1)):
            continue
        decl = re.match(
            r"\s*(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+\w+",
            cleaned[match.end():],
        )
        if decl is None:
            continue
        body_start = match.end() + decl.end()
        brace = cleaned.find("{", body_start)
        if brace < 0:
            continue
        semicolon = cleaned.find(";", body_start)
        if 0 <= semicolon < brace:
            continue  # `mod tests;` — external file, excluded by name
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


def is_test_filename(filename: str) -> bool:
    """True for separate test files: ``tests.rs``/``*_tests.rs`` or a ``tests`` segment."""
    parts = Path(filename).parts
    return bool(parts) and (
        parts[-1] == "tests.rs" or parts[-1].endswith("_tests.rs") or "tests" in parts
    )


def _is_const_assert(cleaned: str, position: int) -> bool:
    """True when the assert at ``position`` is a ``const _: () =`` item.

    Accepts the rustfmt-wrapped form where the prefix ends the previous
    line (``const _: () =`` newline ``assert!(...)``) — but not the
    brace block form (``const _: () = {``), whose asserts stay counted.
    """
    line_start = cleaned.rfind("\n", 0, position) + 1
    if CONST_ASSERT_PREFIX_RE.search(cleaned[line_start:position]):
        return True
    if cleaned[line_start:position].strip() or line_start == 0:
        return False
    prev_start = cleaned.rfind("\n", 0, line_start - 1) + 1
    prev_line = cleaned[prev_start:line_start].rstrip()
    return bool(CONST_ASSERT_WRAPPED_RE.search(prev_line))


def _split_top_level_arith(expr: str) -> Tuple[List[str], List[str]]:
    """Split ``expr`` on top-level binary ``+``/``-``/``*`` operators.

    Returns (operands, operators). ``->`` and unary minus (at the start
    or right after an operator/opening delimiter) are not operators.
    """
    operands: List[str] = []
    operators: List[str] = []
    depth = 0
    start = 0
    index = 0
    while index < len(expr):
        char = expr[index]
        if char in "([{":
            depth += 1
        elif char in ")]}":
            depth -= 1
        elif depth == 0 and char in "+-*":
            if char == "-" and index > 0 and expr[index - 1] == ">":
                index += 1
                continue
            prev = expr[:index].rstrip()
            if prev and prev[-1] not in "(,:=<>!&|":
                operands.append(expr[start:index])
                operators.append(char)
                start = index + 1
        index += 1
    operands.append(expr[start:])
    return operands, operators


def is_const_expr(expr: str) -> bool:
    """Heuristic constant-expression test for index/bound expressions."""
    text = expr.strip()
    if not text:
        return True
    if CONST_LITERAL_RE.match(text) or SCREAMING_CONST_RE.match(text):
        return True
    if text.startswith("(") and text.endswith(")"):
        # Fully parenthesised? Only strip when the first paren closes last.
        depth = 0
        wraps = True
        for index, char in enumerate(text):
            if char == "(":
                depth += 1
            elif char == ")":
                depth -= 1
                if depth == 0 and index != len(text) - 1:
                    wraps = False
                    break
        if wraps:
            return is_const_expr(text[1:-1])
    operands, operators = _split_top_level_arith(text)
    if operators:
        return all(is_const_expr(operand) for operand in operands)
    return False


def _has_arith_risk(expr: str) -> bool:
    """True when ``expr`` has non-constant binary arithmetic in it."""
    operands, operators = _split_top_level_arith(expr)
    return bool(operators) and not all(is_const_expr(op) for op in operands)


def _split_range(content: str) -> Optional[Tuple[str, str]]:
    """Split a top-level ``a..b``/``a..=b`` range; None when not a range."""
    depth = 0
    index = 0
    while index + 1 < len(content):
        char = content[index]
        if char in "([{":
            depth += 1
        elif char in ")]}":
            depth -= 1
        elif depth == 0 and char == "." and content[index + 1] == ".":
            end = index + 2
            if end < len(content) and content[end] == "=":
                end += 1
            return content[:index], content[end:]
        index += 1
    return None


def classify_bracket(content: str) -> Optional[str]:
    """Classify one ``[...]`` index expression; None when not flaggable."""
    text = content.strip()
    if not text:
        return None
    bounds = _split_range(text)
    if bounds is not None:
        lo, hi = bounds
        present = [bound for bound in (lo, hi) if bound.strip()]
        if not present:
            return None  # x[..] cannot panic
        if any(_has_arith_risk(bound) for bound in present):
            return "index_overflow"
        if any(not is_const_expr(bound) for bound in present):
            return "slice"
        return None
    if _has_arith_risk(text):
        return "index_overflow"
    if not is_const_expr(text):
        return "index"
    return None


def _bracket_spans(cleaned: str) -> List[Tuple[int, int, str]]:
    """(start, end, content) for each indexing ``[...]`` in cleaned text.

    A ``[`` counts as indexing when the previous character can end an
    indexed expression (identifier char, ``)`` or ``]``) — this skips
    array literals, types like ``[u8; 4]``, attributes and macros.
    """
    spans: List[Tuple[int, int, str]] = []
    index = 1
    length = len(cleaned)
    while index < length:
        if cleaned[index] == "[" and (
            cleaned[index - 1].isalnum() or cleaned[index - 1] in "_)]"
        ):
            depth = 0
            end = index
            while end < length:
                if cleaned[end] == "[":
                    depth += 1
                elif cleaned[end] == "]":
                    depth -= 1
                    if depth == 0:
                        break
                end += 1
            if end < length:
                spans.append((index, end, cleaned[index + 1:end]))
                index = end + 1
                continue
        index += 1
    return spans


def _matching_paren(cleaned: str, open_index: int) -> int:
    """Index of the ``)`` matching the ``(`` at ``open_index``, or -1."""
    depth = 0
    for index in range(open_index, len(cleaned)):
        if cleaned[index] == "(":
            depth += 1
        elif cleaned[index] == ")":
            depth -= 1
            if depth == 0:
                return index
    return -1


def _line_number(text: str, position: int) -> int:
    return text.count("\n", 0, position) + 1


def _line_text(text: str, position: int) -> str:
    start = text.rfind("\n", 0, position) + 1
    end = text.find("\n", position)
    end = len(text) if end < 0 else end
    return text[start:end].strip()[:120]


def _in_spans(position: int, spans: List[Tuple[int, int]]) -> bool:
    return any(start <= position < end for start, end in spans)


def suppressed_lines(text: str) -> set:
    """1-based line numbers suppressed by ``panic-audit: guarded(...)``.

    A valid marker (reason of at least ``SUPPRESSION_MIN_REASON``
    characters, not inside a string literal on its line) suppresses
    sites on its own line and on the immediately following line.
    """
    suppressed = set()
    for number, line in enumerate(text.splitlines(), start=1):
        for match in SUPPRESSION_RE.finditer(line):
            if len(match.group(1).strip()) < SUPPRESSION_MIN_REASON:
                continue
            prefix = line[:match.start()]
            quotes = len(re.findall(r'(?<!\\)"', prefix))
            if quotes % 2 == 1:
                continue  # marker-looking text inside a string literal
            suppressed.add(number)
            suppressed.add(number + 1)
    return suppressed


def normalize_site_text(text: object) -> str:
    """Whitespace-normalized source text used as baseline key material."""
    return " ".join(str(text).split())


def site_key(site: Dict[str, object]) -> Tuple[str, str, str]:
    """Line-shift-tolerant baseline key: file + kind + normalized text."""
    return (
        str(site["file"]),
        str(site["kind"]),
        normalize_site_text(site.get("text", "")),
    )


def baseline_entries(report: Dict[str, object]) -> List[Dict[str, str]]:
    """Sorted baseline entries (one per site occurrence) for a report."""
    entries = [
        {"file": file, "kind": kind, "text": text}
        for file, kind, text in (site_key(site) for site in report["sites"])  # type: ignore[union-attr]
    ]
    entries.sort(key=lambda e: (e["file"], e["kind"], e["text"]))
    return entries


def write_baseline(report: Dict[str, object], path: Path) -> int:
    """Write the stable-ordering baseline JSON; returns site count."""
    entries = baseline_entries(report)
    data = {
        "version": BASELINE_VERSION,
        "sites": entries,
        "totals": report["totals"],
    }
    path.write_text(json.dumps(data, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    return len(entries)


def load_baseline(path: Path) -> Counter:
    """Load a baseline file as a Counter of site keys (multiset)."""
    data = json.loads(path.read_text(encoding="utf-8"))
    entries = data["sites"]
    return Counter(
        (
            str(entry["file"]),
            str(entry["kind"]),
            normalize_site_text(entry.get("text", "")),
        )
        for entry in entries
    )


def new_sites(report: Dict[str, object], baseline: Counter) -> List[Dict[str, object]]:
    """Sites in ``report`` not covered by the baseline multiset, in order."""
    remaining = Counter(baseline)
    fresh: List[Dict[str, object]] = []
    for site in report["sites"]:  # type: ignore[union-attr]
        key = site_key(site)
        if remaining.get(key, 0) > 0:
            remaining[key] -= 1
        else:
            fresh.append(site)
    return fresh


def _index_sites(cleaned: str, text: str, filename: str,
                 spans: List[Tuple[int, int]]) -> List[Dict[str, object]]:
    """Potential indexing/slicing/copy sites in one cleaned source text."""
    sites: List[Dict[str, object]] = []

    def add(position: int, kind: str) -> None:
        sites.append({
            "file": filename,
            "line": _line_number(cleaned, position),
            "kind": kind,
            "text": _line_text(text, position),
            "_position": position,
        })

    brackets = _bracket_spans(cleaned)
    bracket_kind = {}
    for start, _end, content in brackets:
        if _in_spans(start, spans):
            continue
        kind = classify_bracket(content)
        bracket_kind[start] = kind
        if kind is not None:
            add(start, kind)

    for match in COPY_FROM_SLICE_RE.finditer(cleaned):
        position = match.start()
        if _in_spans(position, spans):
            continue
        open_index = cleaned.find("(", position)
        close_index = _matching_paren(cleaned, open_index) if open_index >= 0 else -1
        argument = cleaned[open_index + 1:close_index] if close_index >= 0 else ""
        dest_flagged = False
        receiver_end = position
        while receiver_end > 0 and cleaned[receiver_end - 1] in " \t":
            receiver_end -= 1
        if receiver_end > 0 and cleaned[receiver_end - 1] == "]":
            for start, end, _content in brackets:
                if end == receiver_end - 1 and bracket_kind.get(start) is not None:
                    dest_flagged = True
                    break
        if dest_flagged or "to_le_bytes" not in argument:
            add(position, "copy_from_slice")
    return sites


def scan_text(text: str, filename: str) -> List[Dict[str, object]]:
    """Panic sites in one Rust source text (test code excluded)."""
    if is_test_filename(filename):
        return []
    cleaned = strip_comments_and_strings(text)
    spans = test_module_spans(cleaned)
    sites: List[Dict[str, object]] = []
    for kind, pattern in SITE_PATTERNS:
        for match in pattern.finditer(cleaned):
            position = match.start()
            if _in_spans(position, spans):
                continue
            if kind == "assert" and _is_const_assert(cleaned, position):
                continue
            sites.append({
                "file": filename,
                "line": _line_number(cleaned, position),
                "kind": kind,
                "text": _line_text(text, position),
                "_position": position,
            })
    rel = filename.replace("\\", "/")
    if any(rel.startswith(root + "/") for root in INDEX_SCAN_ROOTS):
        sites.extend(_index_sites(cleaned, text, filename, spans))
    suppressed = suppressed_lines(text)
    if suppressed:
        sites = [s for s in sites if int(s["line"]) not in suppressed]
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
    registry = load_registry(repo)
    totals = {kind: 0 for kind in KINDS}
    by_file: Dict[str, Dict[str, int]] = {}
    sites: List[Dict[str, object]] = []
    files_scanned = 0

    for path in files:
        rel = _relative(path, repo)
        if is_r2_portion(registry, rel):
            continue
        files_scanned += 1
        text = read_text_for(registry, repo, path, errors="replace")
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
        "files": files_scanned,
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
    parser.add_argument("--baseline", default=None, help="baseline JSON file to compare against (fails only on new sites)")
    parser.add_argument("--write-baseline", action="store_true", help="regenerate the --baseline file from the current tree and exit 0")
    args = parser.parse_args(argv)

    if args.write_baseline and not args.baseline:
        parser.error("--write-baseline requires --baseline <json>")

    report = audit_panic_sites(Path(args.root) if args.root else None)

    if args.write_baseline:
        write_path = Path(args.baseline)
        if not write_path.is_absolute():
            write_path = (Path(args.root) if args.root else REPO_ROOT) / write_path
        count = write_baseline(report, write_path)
        print(f"wrote baseline {write_path}: {count} sites")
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
        index_ranked = sorted(
            (
                (rel, counts)
                for rel, counts in report["by_file"].items()
                if any(counts.get(kind, 0) for kind in INDEX_KINDS)
            ),
            key=lambda item: (
                -sum(item[1].get(kind, 0) for kind in INDEX_KINDS), item[0],
            ),
        )
        index_total = sum(
            counts.get(kind, 0)
            for _rel, counts in index_ranked
            for kind in INDEX_KINDS
        )
        print(
            "indexing sites (index/slice/index_overflow/copy_from_slice) "
            f"in {', '.join(INDEX_SCAN_ROOTS)} ({index_total}):"
        )
        for rel, counts in index_ranked[: args.top]:
            detail = " ".join(
                f"{kind}={counts.get(kind, 0)}"
                for kind in INDEX_KINDS
                if counts.get(kind, 0)
            )
            total = sum(counts.get(kind, 0) for kind in INDEX_KINDS)
            print(f"  {total:4d}  {rel} ({detail})")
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
    sys.exit(main())
