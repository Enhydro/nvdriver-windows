"""Source-reading helpers: comment stripping, function ranges, line views."""

from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path
from typing import Dict, Iterator, List, Optional, Tuple

import audit_model_wiring
from refactor2_logical_sources import is_r2_portion, read_text_for
from source_pin_registry import load_registry

from .constants import (
    EXCLUDED_DIR_PARTS,
    EXCLUDED_FILES,
    FN_RE,
    MAX_TEXT_CHARS,
    RUST_EXT,
    SCAN_DIRS,
    SCANNED_EXTENSIONS,
    TEXT_COMMENT_PREFIX,
)


@dataclass
class FnInfo:
    """Half-open line range of one Rust function in cleaned source."""

    name: str
    start_line: int
    end_line: int


@dataclass
class SourceView:
    """Pre-processed text of one scanned file."""

    rel: str
    ext: str
    cleaned_lines: List[str]
    raw_lines: List[str]
    fns: List[FnInfo]
    spans: List[Tuple[int, int, bool]]


def body_span(cleaned: str, sig_end: int) -> Tuple[int, int]:
    """Brace span ``(open, end)`` of a function body, or ``(-1, -1)``."""
    open_brace = -1
    bracket_depth = 0
    index = sig_end
    while index < len(cleaned):
        ch = cleaned[index]
        if ch in "([":
            bracket_depth += 1
        elif ch in ")]":
            bracket_depth = max(0, bracket_depth - 1)
        elif ch == ";" and bracket_depth == 0:
            return (-1, -1)
        elif ch == "{" and bracket_depth == 0:
            open_brace = index
            break
        index += 1
    if open_brace < 0:
        return (-1, -1)
    depth = 0
    index = open_brace
    while index < len(cleaned):
        if cleaned[index] == "{":
            depth += 1
        elif cleaned[index] == "}":
            depth -= 1
            if depth == 0:
                return (open_brace, index + 1)
        index += 1
    return (open_brace, len(cleaned))


def cleaned_lines(
    raw: str, ext: str
) -> Tuple[List[str], List[str], List[Tuple[int, int, bool]]]:
    """Return ``(cleaned_lines, raw_lines, cfg_spans)`` for one file."""
    if ext == RUST_EXT:
        cleaned = audit_model_wiring.strip_comments_and_strings(raw)
        spans = audit_model_wiring.cfg_block_spans(cleaned)
        return cleaned.splitlines(), raw.splitlines(), spans
    prefix = TEXT_COMMENT_PREFIX.get(ext)
    raw_lines = raw.splitlines()
    cleaned: List[str] = []
    for line in raw_lines:
        if prefix:
            cut = line.find(prefix)
            if cut >= 0:
                line = line[:cut]
        cleaned.append(line)
    return cleaned, raw_lines, []


def load_source_view(root: Path, path: Path) -> SourceView:
    """Read one file and index its Rust function ranges."""
    rel = path.relative_to(root).as_posix()
    registry = load_registry(root)
    raw = read_text_for(registry, root, path, errors="replace")
    ext = path.suffix.lower()
    cleaned, raw_lines, spans = cleaned_lines(raw, ext)
    joined = "\n".join(cleaned)
    fns: List[FnInfo] = []
    if ext == RUST_EXT:
        for match in FN_RE.finditer(joined):
            open_brace, body_end = body_span(joined, match.end())
            if open_brace < 0:
                continue
            start_line = joined.count("\n", 0, match.start()) + 1
            end_line = joined.count("\n", 0, body_end) + 1
            fns.append(FnInfo(match.group(1), start_line, end_line))
    return SourceView(rel, ext, cleaned, raw_lines, fns, spans)


def fn_at_line(view: SourceView, line_no: int) -> str:
    """Innermost function name covering ``line_no``, or ``"-"``."""
    best: Optional[FnInfo] = None
    for fn in view.fns:
        if fn.start_line <= line_no <= fn.end_line:
            if best is None or fn.start_line >= best.start_line:
                best = fn
    return best.name if best else "-"


def is_test_path(rel: str) -> bool:
    """True for test directories and ``tests.rs`` sibling files."""
    parts = Path(rel).parts
    return "tests" in parts or (bool(parts) and parts[-1] == "tests.rs")


def iter_scan_files(root: Path) -> List[Path]:
    """Production source files under the configured scan directories."""
    files: List[Path] = []
    for rel_dir in SCAN_DIRS:
        base = root / rel_dir
        if not base.is_dir():
            continue
        registry = load_registry(root)
        for path in sorted(base.rglob("*")):
            if not path.is_file() or path.suffix.lower() not in SCANNED_EXTENSIONS:
                continue
            rel = path.relative_to(root).as_posix()
            parts = Path(rel).parts
            if any(part in EXCLUDED_DIR_PARTS for part in parts):
                continue
            if rel in EXCLUDED_FILES or is_test_path(rel):
                continue
            if is_r2_portion(registry, rel):
                continue
            files.append(path)
    return files


def line_in_test_span(view: SourceView, line_no: int) -> bool:
    """True when ``line_no`` lies inside a ``#[cfg(test)]`` span."""
    if not view.spans:
        return False
    offset = sum(len(line) + 1 for line in view.cleaned_lines[: line_no - 1])
    return audit_model_wiring._in_spans(offset, view.spans, True)


def iter_code_lines(
    view: SourceView,
) -> Iterator[Tuple[int, str, str, str]]:
    """Yield ``(line_no, cleaned_line, raw_line, fn_name)`` non-test lines."""
    for line_no, cleaned in enumerate(view.cleaned_lines, start=1):
        if line_in_test_span(view, line_no):
            continue
        raw = view.raw_lines[line_no - 1] if line_no - 1 < len(view.raw_lines) else cleaned
        yield line_no, cleaned, raw, fn_at_line(view, line_no)


def normalized_line(raw_line: str) -> str:
    """Whitespace-collapsed, length-bounded raw line for stable keys."""
    return " ".join(raw_line.strip().split())[:MAX_TEXT_CHARS]


def add_finding(
    findings: List[Dict[str, object]],
    counters: Dict[Tuple[str, str, str, str], int],
    *,
    file: str,
    fn: str,
    kind: str,
    detail_base: str,
    text: str,
    baseline_eligible: bool = True,
) -> None:
    """Append one finding, suffixing duplicate keys with ``#N``."""
    key = (file, fn, kind, detail_base)
    counters[key] = counters.get(key, 0) + 1
    detail = detail_base if counters[key] == 1 else f"{detail_base}#{counters[key]}"
    findings.append(
        {
            "file": file,
            "fn": fn,
            "kind": kind,
            "detail": detail,
            "text": text.strip()[:MAX_TEXT_CHARS],
            "baseline_eligible": baseline_eligible,
        }
    )
