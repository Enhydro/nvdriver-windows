#!/usr/bin/env python3
"""Audit documented ABI layouts against Rust layout assertions.

Compares measured size/offset claims in ``docs/*.md`` with what the
Rust code asserts, to catch ABI layout drift. Stdlib only, read-only.

Doc side (liberal table/expression parsing, decimal and 0x hex):
  * ``| Type | sizeof | Offsets |`` tables (offsets cell parsed as
    ``Field 0xVAL`` pairs, ``A / B`` union aliases, ``Field (last at
    0xVAL)``, and parenthesised union-member lists after a trailing
    ``union`` value);
  * ``| Structure / offset | Field | ... |`` combined tables
    (``STRUCT +0xVAL``, a bare alias such as ``update +0xVAL``
    resolved against struct names mentioned earlier in the doc, and
    ``STRUCT size`` rows);
  * ``| Struct | offset | Field |`` tables in any column order;
  * slot tables whose cells look like `` `+0x28` FieldName `` (the
    struct is resolved from the preceding paragraph);
  * explicit ``sizeof(X) = N`` / ``offsetof(X, f) = N`` expressions.

Code side (``umd/nvdriver-umd/src/**``, ``kernel-wddm/src/**``,
``src/common/abi/src/**``):
  * ``size_of::<T>() == N`` / ``offset_of!(T, f) == N`` (and the
    ``assert_eq!`` comma forms, reversed operands included) inside
    ``assert!``/``assert_eq!`` bodies, including multi-line ones;
  * fields of ``#[repr(C)]`` structs carrying ``// +0x..`` offset
    comments, and ``(+0x..: `Field`)`` pairs in the ``///`` doc
    comment above such a struct. Compile-time assertions win over
    offset comments when both state the same field.

Struct and field names are matched after normalisation (case-folded,
non-alphanumerics removed, leading ``pfn`` stripped from fields, and
the ``DDI``/``BASE`` infixes the Rust port inconsistently retains
dropped from struct names), so WDK
``D3D11DDI_DEVICEFUNCS``/``pfnDraw`` matches Rust
``D3D11DdiDeviceFuncs``/``Draw``-style fields. Duplicate records for
the same (struct, kind, field) keep the first occurrence.

Usage:
    python3 tools/audit_layout_docs.py [--root <dir>] [--json]
        [--structs a,b] [--strict]

``--json`` prints ``{ok, matched, mismatches, doc_only, code_only}``
where ``matched`` is a count and each list entry names the struct,
field (null for sizeof), kind, value(s) and ``file:line`` locations
(mismatches carry both ``doc`` and ``code``). ``ok`` is true when
there are no mismatches. ``--structs`` filters to the named structs
(doc- or Rust-style names). Exit 0 unless ``--strict`` is given and
mismatches exist (doc-only/code-only drift does not fail strict).
"""

from __future__ import annotations

import argparse
import bisect
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional, Sequence, Tuple

REPO_ROOT = Path(__file__).resolve().parent.parent
DOC_GLOB_DIR = "docs"
RUST_SRC_DIRS = (
    "umd/nvdriver-umd/src",
    "kernel-wddm/src",
    "src/common/abi/src",
)

sys.path.insert(0, str(Path(__file__).resolve().parent))
from refactor2_logical_sources import is_r2_portion, read_text_for  # noqa: E402
from source_pin_registry import load_registry  # noqa: E402

INT_RE = r"(?:0x[0-9a-fA-F]+|\d+)"
FENCE_RE = re.compile(r"^\s{0,3}(`{3,}|~{3,})")
IDENT_RE = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")
NUMBER_TOKEN_RE = re.compile(r"(?<![A-Za-z0-9_])(" + INT_RE + r")")

SIZEOF_EXPR_RE = re.compile(
    r"(?i)\bsizeof\s*\(\s*([A-Za-z_][\w:]*)\s*\)\s*==?\s*(" + INT_RE + r")"
)
OFFSET_EXPR_RE = re.compile(
    r"(?i)\boffsetof\s*\(\s*([A-Za-z_][\w:]*)\s*,\s*([A-Za-z_]\w*)\s*\)\s*==?\s*("
    + INT_RE
    + r")"
)

DESCRIPTIVE_FIELDS = {
    "a", "an", "at", "by", "chosen", "first", "i", "last", "member",
    "members", "offset", "offsets", "pointers", "size", "slot", "the",
    "union", "variant", "variants", "when",
}
LAST_AT_RE = re.compile(
    r"([A-Za-z_][A-Za-z0-9_]*)\s*\(\s*last at\s*(" + INT_RE + r")\s*\)",
    re.IGNORECASE,
)
FIELD_VALUE_RE = re.compile(
    r"([A-Za-z_][A-Za-z0-9_]*(?:\s*/\s*[A-Za-z_][A-Za-z0-9_]*)*)"
    r"(?:\s+\([^)]*\)\s*|\s+)(" + INT_RE + r")(?![\w\*])"
)
SLOT_CELL_RES = (
    re.compile(r"\+\s*(" + INT_RE + r")\s+([A-Za-z_][A-Za-z0-9_]*)"),
    re.compile(r"([A-Za-z_][A-Za-z0-9_]*)\s+\+\s*(" + INT_RE + r")"),
)
GENERIC_ALIASES = {"update", "member", "base", "payload", "union"}

RUST_INT = r"(0x[0-9a-fA-F]+|\d+)(?:u8|u16|u32|u64|usize|i8|i16|i32|i64|isize)?"
RUST_SIZE_RE = re.compile(
    r"size_of\s*::\s*<([^>]+)>\s*\(\s*\)\s*(?:==|,)\s*" + RUST_INT + r"(?=\s*[,\)]|\s*$)"
)
RUST_SIZE_REV_RE = re.compile(
    RUST_INT + r"\s*(?:==|,)\s*size_of\s*::\s*<([^>]+)>\s*\(\s*\)(?=\s*[,\)]|\s*$)"
)
RUST_OFFSET_RE = re.compile(
    r"offset_of!\s*\(\s*([A-Za-z_][\w:]*)\s*,\s*([A-Za-z_]\w*)\s*\)\s*(?:==|,)\s*"
    + RUST_INT
    + r"(?=\s*[,\)]|\s*$)"
)
RUST_OFFSET_REV_RE = re.compile(
    RUST_INT
    + r"\s*(?:==|,)\s*offset_of!\s*\(\s*([A-Za-z_][\w:]*)\s*,\s*([A-Za-z_]\w*)\s*\)(?=\s*[,\)]|\s*$)"
)
ASSERT_RE = re.compile(r"\bassert(?:_eq)?!\s*\(")
REPR_C_RE = re.compile(r"#\[\s*repr\s*\(\s*C\b[^)]*\)\s*\]")
STRUCT_DECL_RE = re.compile(r"(?:pub(?:\s*\([^)]*\))?\s+)?struct\s+([A-Za-z_]\w*)")
FIELD_LINE_RE = re.compile(r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?([A-Za-z_]\w*)\s*:")
OFFSET_COMMENT_RE = re.compile(r"//\s*\+\s*(" + INT_RE + r")\b")
DOC_PAIR_RE = re.compile(
    r"\+\s*(" + INT_RE + r")`?\s*[:\-]?\s*`([A-Za-z_][A-Za-z0-9_]*)`"
)
DOC_PAIR_REV_RE = re.compile(
    r"`([A-Za-z_][A-Za-z0-9_]*)`\s*[:\-]?\s*\(\+\s*(" + INT_RE + r")\)"
)
STRING_RE = re.compile(r'"(?:\\.|[^"\\])*"')

Record = Dict[str, object]
Store = Dict[Tuple[str, str, str], Record]


def parse_int(token: str) -> int:
    token = token.strip()
    return int(token, 16) if token.lower().startswith("0x") else int(token, 10)


def normalize_struct(name: str) -> str:
    segment = name.split("::")[-1]
    normalized = re.sub(r"[^a-z0-9]", "", segment.lower())
    # The Rust port inconsistently drops the WDK "DDI"/"BASE" infixes
    # (DxgiBaseCallbacks vs DXGI_DDI_BASE_CALLBACKS, Dxgi13Functions vs
    # DXGI1_3_DDI_BASE_FUNCTIONS); drop them on both sides.
    return normalized.replace("ddi", "").replace("base", "")


def normalize_field(name: str) -> str:
    normalized = re.sub(r"[^a-z0-9]", "", name.split("::")[-1].lower())
    if normalized.startswith("pfn") and len(normalized) > 3:
        normalized = normalized[3:]
    return normalized


def _clean_token(text: str) -> str:
    match = IDENT_RE.search(text.replace("`", " "))
    return match.group(0) if match else ""


def _clean_struct(text: str) -> str:
    token = _clean_token(text.split("::")[-1])
    return token


def _store(
    store: Store,
    struct: str,
    field: Optional[str],
    kind: str,
    value: int,
    filename: str,
    line: int,
) -> bool:
    struct = _clean_struct(struct)
    if not struct or struct == "Self":
        return False
    field_clean = _clean_token(field) if field else None
    if field is not None and not field_clean:
        return False
    key = (
        normalize_struct(struct),
        kind,
        normalize_field(field_clean) if field_clean else "",
    )
    if key in store:
        return False
    store[key] = {
        "struct": struct,
        "field": field_clean,
        "kind": kind,
        "value": int(value),
        "file": filename,
        "line": int(line),
    }
    return True


def _first_int(text: str) -> Optional[int]:
    match = NUMBER_TOKEN_RE.search(text)
    return parse_int(match.group(1)) if match else None


# --------------------------------------------------------------------------
# Doc parsing
# --------------------------------------------------------------------------

def _fence_flags(lines: List[str]):
    in_fence = [False] * len(lines)
    fence_delim = [False] * len(lines)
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
    return in_fence, fence_delim


def _is_table_separator(line: str) -> bool:
    stripped = line.strip()
    if "-" not in stripped or any(c not in "|-: \t" for c in stripped):
        return False
    cells = [c.strip() for c in stripped.strip("|").split("|")]
    return bool(cells) and all(re.fullmatch(r":?-{1,}:?", c or "-") for c in cells)


def _split_row(line: str) -> List[str]:
    text = line.strip()
    if text.startswith("|"):
        text = text[1:]
    if text.endswith("|") and not text.endswith("\\|"):
        text = text[:-1]
    return [cell.strip() for cell in text.split("|")]


def _header_norm(cell: str) -> str:
    return re.sub(r"[^a-z0-9]", "", cell.replace("`", "").lower())


def _union_alternatives(suffix: str) -> List[str]:
    text = suffix.lstrip()
    if not text.startswith("("):
        return []
    depth = 0
    end = None
    for idx, char in enumerate(text):
        if char == "(":
            depth += 1
        elif char == ")":
            depth -= 1
            if depth == 0:
                end = idx
                break
    if end is None:
        return []
    alternatives: List[str] = []
    for segment in text[1:end].split(","):
        ids = re.findall(r"[A-Za-z][A-Za-z0-9_]*", segment.replace("`", " "))
        if ids and ids[0].lower() not in DESCRIPTIVE_FIELDS:
            alternatives.append(ids[0])
    return alternatives


def _parse_offsets_cell(cell: str) -> List[Tuple[str, int]]:
    clean = LAST_AT_RE.sub(r"\1 \2", cell.replace("`", " "))
    results: List[Tuple[str, int]] = []
    for match in FIELD_VALUE_RE.finditer(clean):
        fields = [f.strip() for f in match.group(1).split("/")]
        value = parse_int(match.group(2))
        if any(f.lower() in DESCRIPTIVE_FIELDS for f in fields):
            if fields[-1].lower() == "union":
                for alt in _union_alternatives(clean[match.end():]):
                    results.append((alt, value))
            continue
        for field in fields:
            results.append((field, value))
    return results


def _resolve_alias(alias: str, prior_lines: Sequence[str]) -> str:
    alias_norm = normalize_struct(alias)
    candidates: List[str] = []
    for line in prior_lines[-80:]:
        for token in IDENT_RE.findall(line):
            norm = normalize_struct(token)
            if alias_norm and alias_norm in norm and norm != alias_norm:
                candidates.append(token)
    return candidates[-1] if candidates else alias


def _resolve_slot_struct(prior_lines: Sequence[str]) -> str:
    for line in reversed(list(prior_lines[-6:])):
        backticked = re.findall(r"`([A-Za-z_][A-Za-z0-9_]*)`", line)
        structlike = [
            token
            for token in backticked
            if "_" in token or token.isupper() or (len(token) >= 6 and any(c.isdigit() for c in token))
        ]
        if structlike:
            return structlike[-1]
    for line in reversed(list(prior_lines[-6:])):
        tokens = [
            token
            for token in IDENT_RE.findall(line)
            if "_" in token and token.upper() == token
        ]
        if tokens:
            return tokens[-1]
    return ""


def _slot_cell(cell: str) -> Optional[Tuple[str, int]]:
    clean = cell.replace("`", " ").strip()
    first = SLOT_CELL_RES[0].search(clean)
    if first and first.start() <= 2:
        return first.group(2), parse_int(first.group(1))
    second = SLOT_CELL_RES[1].search(clean)
    if second and second.start() <= 2:
        return second.group(1), parse_int(second.group(2))
    return None


def _last_field_token(cell: str) -> str:
    tokens = IDENT_RE.findall(cell.replace("`", " "))
    filtered = [
        token
        for token in tokens
        if token.lower() not in {"operation", "union", "member", "the", "a"}
    ]
    chosen = filtered or tokens
    return chosen[-1] if chosen else ""


def parse_doc_layouts(text: str, filename: str = "<text>") -> List[Record]:
    """Layout records claimed by a Markdown document."""
    store: Store = {}
    lines = text.splitlines()
    in_fence, fence_delim = _fence_flags(lines)
    index = 0
    while index < len(lines):
        raw = lines[index]
        if in_fence[index] or fence_delim[index]:
            index += 1
            continue
        is_table = (
            "|" in raw
            and index + 1 < len(lines)
            and _is_table_separator(lines[index + 1])
            and not in_fence[index + 1]
        )
        if not is_table:
            for match in SIZEOF_EXPR_RE.finditer(raw):
                _store(store, match.group(1), None, "sizeof",
                       parse_int(match.group(2)), filename, index + 1)
            for match in OFFSET_EXPR_RE.finditer(raw):
                _store(store, match.group(1), match.group(2), "offsetof",
                       parse_int(match.group(3)), filename, index + 1)
            index += 1
            continue

        headers = [_header_norm(cell) for cell in _split_row(raw)]
        rows: List[Tuple[int, List[str]]] = []
        cursor = index + 2
        while cursor < len(lines) and "|" in lines[cursor] and lines[cursor].strip():
            if in_fence[cursor]:
                break
            rows.append((cursor + 1, _split_row(lines[cursor])))
            cursor += 1
        prior = lines[:index]

        def cell_of(row: List[str], col: int) -> str:
            return row[col] if 0 <= col < len(row) else ""

        sizeof_col = headers.index("sizeof") if "sizeof" in headers else -1
        offsets_col = next(
            (i for i, h in enumerate(headers) if h.startswith("offset") and h != "structureoffset"),
            -1,
        )
        field_col = next((i for i, h in enumerate(headers) if "field" in h), -1)
        struct_col = next(
            (i for i, h in enumerate(headers) if h in {"type", "struct", "structure", "name"}),
            0,
        )
        combined_col = headers.index("structureoffset") if "structureoffset" in headers else -1

        # Slot tables: `+0xVAL` FieldName cells, struct from context.
        parsed_slots = 0
        slot_rows: List[Tuple[int, List[Tuple[str, int]]]] = []
        for lineno, row in rows:
            parsed_row = []
            for cell in row:
                parsed = _slot_cell(cell)
                if parsed:
                    parsed_row.append(parsed)
                    parsed_slots += 1
            slot_rows.append((lineno, parsed_row))
        total_cells = sum(len(row) for _, row in rows)
        if total_cells and parsed_slots >= max(1, total_cells // 2) and struct_col == 0 and sizeof_col < 0 and combined_col < 0 and field_col < 0:
            slot_struct = _resolve_slot_struct(prior)
            if slot_struct:
                for lineno, parsed_row in slot_rows:
                    for field_name, value in parsed_row:
                        _store(store, slot_struct, field_name, "offsetof",
                               value, filename, lineno)
            index = cursor
            continue

        for lineno, row in rows:
            if sizeof_col >= 0 and offsets_col >= 0:
                struct_name = _clean_struct(cell_of(row, struct_col))
                size_value = _first_int(cell_of(row, sizeof_col))
                if struct_name and size_value is not None:
                    _store(store, struct_name, None, "sizeof",
                           size_value, filename, lineno)
                if struct_name:
                    for field_name, value in _parse_offsets_cell(cell_of(row, offsets_col)):
                        _store(store, struct_name, field_name, "offsetof",
                               value, filename, lineno)
            elif combined_col >= 0 and field_col >= 0:
                combined = cell_of(row, combined_col).replace("`", " ")
                field_cell = cell_of(row, field_col)
                note_cell = " ".join(
                    cell_of(row, i) for i in range(len(row)) if i not in {combined_col, field_col}
                )
                tokens = IDENT_RE.findall(combined)
                if "size" in [t.lower() for t in tokens] and tokens:
                    first = tokens[0]
                    struct_name = (
                        _resolve_alias(first, prior)
                        if first.lower() in GENERIC_ALIASES
                        else first
                    )
                    size_value = _first_int(note_cell)
                    if size_value is not None:
                        _store(store, struct_name, None, "sizeof",
                               size_value, filename, lineno)
                else:
                    match = re.search(
                        r"([A-Za-z_][A-Za-z0-9_]*)\s*\+\s*(" + INT_RE + r")", combined
                    )
                    if match:
                        first = match.group(1)
                        struct_name = (
                            _resolve_alias(first, prior)
                            if first[0].islower() or first.lower() in GENERIC_ALIASES
                            else first
                        )
                        field_name = _last_field_token(field_cell)
                        if field_name and field_name != "—":
                            _store(store, struct_name, field_name, "offsetof",
                                   parse_int(match.group(2)), filename, lineno)
            elif field_col >= 0 and offsets_col >= 0:
                struct_name = _clean_struct(cell_of(row, struct_col))
                field_name = _clean_token(cell_of(row, field_col))
                offset_value = _first_int(cell_of(row, offsets_col))
                if struct_name and field_name and offset_value is not None:
                    _store(store, struct_name, field_name, "offsetof",
                           offset_value, filename, lineno)
        index = cursor
    return list(store.values())


# --------------------------------------------------------------------------
# Rust parsing
# --------------------------------------------------------------------------

def _assert_bodies(text: str):
    for match in ASSERT_RE.finditer(text):
        start = match.end() - 1
        depth = 0
        in_string = False
        escaped = False
        pos = start
        while pos < len(text):
            char = text[pos]
            if in_string:
                if escaped:
                    escaped = False
                elif char == "\\":
                    escaped = True
                elif char == '"':
                    in_string = False
            elif char == '"':
                in_string = True
            elif char == "(":
                depth += 1
            elif char == ")":
                depth -= 1
                if depth == 0:
                    yield text[start + 1:pos], start + 1
                    break
            pos += 1


def _rust_type_name(type_text: str) -> str:
    cleaned = type_text.strip()
    if "<" in cleaned:
        return ""
    name = cleaned.split("::")[-1].strip()
    if not IDENT_RE.fullmatch(name) or name == "Self":
        return ""
    if not name[0].isupper():
        return ""
    return name


def _brace_delta(line: str) -> int:
    code = STRING_RE.sub('""', line.split("//", 1)[0])
    return code.count("{") - code.count("}")


def parse_rust_layouts(text: str, filename: str = "<text>") -> List[Record]:
    """Layout records asserted/commented in a Rust source text."""
    store: Store = {}
    lines = text.splitlines()
    line_starts = [0]
    for pos, char in enumerate(text):
        if char == "\n":
            line_starts.append(pos + 1)

    def line_of(offset: int) -> int:
        return bisect.bisect_right(line_starts, offset)

    for body, base in _assert_bodies(text):
        for match in RUST_SIZE_RE.finditer(body):
            struct_name = _rust_type_name(match.group(1))
            if struct_name:
                _store(store, struct_name, None, "sizeof",
                       parse_int(match.group(2)), filename,
                       line_of(base + match.start()))
        for match in RUST_SIZE_REV_RE.finditer(body):
            struct_name = _rust_type_name(match.group(2))
            if struct_name:
                _store(store, struct_name, None, "sizeof",
                       parse_int(match.group(1)), filename,
                       line_of(base + match.start()))
        for match in RUST_OFFSET_RE.finditer(body):
            struct_name = _rust_type_name(match.group(1))
            if struct_name:
                _store(store, struct_name, match.group(2), "offsetof",
                       parse_int(match.group(3)), filename,
                       line_of(base + match.start()))
        for match in RUST_OFFSET_REV_RE.finditer(body):
            struct_name = _rust_type_name(match.group(2))
            if struct_name:
                _store(store, struct_name, match.group(3), "offsetof",
                       parse_int(match.group(1)), filename,
                       line_of(base + match.start()))

    # #[repr(C)] structs: doc-comment pairs above, // +0x.. field comments.
    for index, raw in enumerate(lines):
        if not REPR_C_RE.search(raw):
            continue
        struct_name = ""
        struct_index = None
        for probe in range(index, min(index + 5, len(lines))):
            decl = STRUCT_DECL_RE.search(lines[probe])
            if decl:
                struct_name = decl.group(1)
                struct_index = probe
                break
        if not struct_name or struct_index is None:
            continue
        doc_index = index - 1
        while doc_index >= 0 and lines[doc_index].lstrip().startswith("///"):
            for match in DOC_PAIR_RE.finditer(lines[doc_index]):
                _store(store, struct_name, match.group(2), "offsetof",
                       parse_int(match.group(1)), filename, doc_index + 1)
            for match in DOC_PAIR_REV_RE.finditer(lines[doc_index]):
                _store(store, struct_name, match.group(1), "offsetof",
                       parse_int(match.group(2)), filename, doc_index + 1)
            doc_index -= 1

        open_index = None
        for probe in range(struct_index, min(struct_index + 6, len(lines))):
            if "{" in lines[probe]:
                open_index = probe
                break
        if open_index is None:
            continue
        depth = 0
        pending: Optional[int] = None
        for probe in range(open_index, len(lines)):
            line = lines[probe]
            depth_before = depth
            depth += _brace_delta(line)
            if probe == open_index:
                continue
            if depth_before == 1:
                stripped = line.strip()
                if stripped.startswith("//"):
                    comment = OFFSET_COMMENT_RE.search(line)
                    pending = parse_int(comment.group(1)) if comment else pending
                    continue
                if not stripped:
                    pending = None
                    continue
                field_match = FIELD_LINE_RE.match(line.split("//", 1)[0])
                if field_match:
                    comment = OFFSET_COMMENT_RE.search(line)
                    value = parse_int(comment.group(1)) if comment else pending
                    if value is not None:
                        _store(store, struct_name, field_match.group(1),
                               "offsetof", value, filename, probe + 1)
                    pending = None
            if depth <= 0:
                break
    return list(store.values())


# --------------------------------------------------------------------------
# Audit
# --------------------------------------------------------------------------

def _relative(path: Path, root: Path) -> str:
    try:
        return path.resolve().relative_to(root.resolve()).as_posix()
    except ValueError:
        return path.as_posix()


def _doc_files(root: Path) -> List[Path]:
    docs_dir = root / DOC_GLOB_DIR
    return sorted(docs_dir.glob("*.md")) if docs_dir.is_dir() else []


def _rust_files(root: Path) -> List[Path]:
    files: List[Path] = []
    for rel_dir in RUST_SRC_DIRS:
        src_dir = root / rel_dir
        if src_dir.is_dir():
            files.extend(src_dir.rglob("*.rs"))
    return sorted(files, key=lambda p: _relative(p, root))


def _aggregate(records_by_file, store: Store) -> None:
    for record in records_by_file:
        _store(store, str(record["struct"]), record["field"], str(record["kind"]),
               int(record["value"]), str(record["file"]), int(record["line"]))


def audit_layout_docs(
    root: Optional[Path] = None,
    structs: Optional[Sequence[str]] = None,
) -> Dict[str, object]:
    """Compare doc layout claims against Rust layout assertions."""
    repo = (root or REPO_ROOT).resolve()
    doc_store: Store = {}
    for path in _doc_files(repo):
        text = path.read_text(encoding="utf-8", errors="replace")
        _aggregate(parse_doc_layouts(text, _relative(path, repo)), doc_store)
    code_store: Store = {}
    registry = load_registry(repo)
    for path in _rust_files(repo):
        rel = _relative(path, repo)
        if is_r2_portion(registry, rel):
            continue
        text = read_text_for(registry, repo, path, errors="replace")
        _aggregate(parse_rust_layouts(text, rel), code_store)

    wanted = None
    if structs:
        wanted = {normalize_struct(s) for s in structs if s and s.strip()}

    def sort_key(key):
        return (key[0], key[2], key[1])

    matched = 0
    mismatches: List[Record] = []
    doc_only: List[Record] = []
    code_only: List[Record] = []
    for key in sorted(set(doc_store) | set(code_store), key=sort_key):
        if wanted is not None and key[0] not in wanted:
            continue
        doc = doc_store.get(key)
        code = code_store.get(key)
        if doc is not None and code is not None:
            if doc["value"] == code["value"]:
                matched += 1
            else:
                mismatches.append(
                    {
                        "struct": doc["struct"],
                        "field": doc["field"],
                        "kind": doc["kind"],
                        "doc_value": doc["value"],
                        "code_value": code["value"],
                        "doc": f"{doc['file']}:{doc['line']}",
                        "code": f"{code['file']}:{code['line']}",
                    }
                )
        elif doc is not None:
            doc_only.append(
                {
                    "struct": doc["struct"],
                    "field": doc["field"],
                    "kind": doc["kind"],
                    "value": doc["value"],
                    "doc": f"{doc['file']}:{doc['line']}",
                }
            )
        else:
            assert code is not None
            code_only.append(
                {
                    "struct": code["struct"],
                    "field": code["field"],
                    "kind": code["kind"],
                    "value": code["value"],
                    "code": f"{code['file']}:{code['line']}",
                }
            )
    return {
        "ok": not mismatches,
        "matched": matched,
        "mismatches": mismatches,
        "doc_only": doc_only,
        "code_only": code_only,
    }


def _fmt_value(value: object) -> str:
    return f"{int(value):#x}" if isinstance(value, int) else str(value)


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Compare documented ABI layouts with Rust assertions."
    )
    parser.add_argument(
        "--root",
        default=None,
        help="repository root (default: repo of this script)",
    )
    parser.add_argument("--json", action="store_true", help="print the JSON report")
    parser.add_argument(
        "--structs",
        default=None,
        metavar="a,b",
        help="comma-separated struct names to filter by",
    )
    parser.add_argument(
        "--strict",
        action="store_true",
        help="exit 1 when any layout mismatch exists",
    )
    args = parser.parse_args(argv)

    structs = None
    if args.structs:
        structs = [s.strip() for s in args.structs.split(",") if s.strip()] or None
    report = audit_layout_docs(
        Path(args.root) if args.root else None, structs=structs
    )
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print(
            f"matched={report['matched']} mismatches={len(report['mismatches'])} "
            f"doc_only={len(report['doc_only'])} code_only={len(report['code_only'])}"
        )
        for entry in report["mismatches"]:
            label = entry["struct"] + (
                f".{entry['field']}" if entry["field"] else " (sizeof)"
            )
            print(
                f"  [MISMATCH] {label}: doc={_fmt_value(entry['doc_value'])} "
                f"({entry['doc']}) code={_fmt_value(entry['code_value'])} "
                f"({entry['code']})"
            )
        print("  (full doc_only/code_only lists in --json output)")
    if args.strict and report["mismatches"]:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
