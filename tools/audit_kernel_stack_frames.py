#!/usr/bin/env python3
"""Kernel stack-frame size estimator (stdlib only, read-only).

Windows x64 kernel stacks are tiny (24 KiB); this repo's hygiene rule
caps a single function's stack frame at 1024 bytes. This static
estimator walks ``kernel-wddm/src/**`` plus the no_std core trees it
reaches into (``src/nvidia/src/**``, ``src/common/abi/src/**``) and
estimates each function's frame from its by-value locals:

- explicit ``let x: TYPE`` annotations (primitives, references and
  raw pointers = 8, arrays ``[T; N]``, tuples, ``Option<T>``,
  ``Vec``/``Box``/``String`` header sizes, and named types resolved
  through a repo-wide ``size_of::<T>() == N`` layout-proof table);
- array literals assigned to locals (``let buf = [0u8; N]``) with
  ``N`` resolved from integer/hex ``const`` declarations in the same
  file;
- struct literals and calls whose return type is in the size table
  or the function return-type table (by-value struct returns);
- the function's own declared return type when resolvable.

Kernel-side inlining-aware additions (documented heuristic):
- cross-file integer consts resolve array counts (e.g. EDID snapshots);
- kernel-wddm/src field assignments from by-value constructors with a
  known layout size are charged as a possible stack temporary;
- a kernel caller adds the own-frame estimate of each non-
  ``#[inline(never)]`` callee (one level, conservative), emitting only
  FAIL-class (>1024 B) inline-derived findings so non-inlined calls do
  not create WARN noise. Core model findings keep the proof-table path.

Alignment/padding and register saves are ignored (documented
heuristic): the estimate is a deterministic lower-bound-style sum of
named local sizes. ``#[inline(never)]`` boundaries are reported per
function (``inline_never``) and block inline propagation into callers.

Thresholds: estimate > 1024 bytes = ``over_1024`` (FAIL class),
768 < estimate <= 1024 = ``over_768`` (WARN class). Findings are
keyed by (file, function, kind) — never by line — and compared
against ``tools/stack_frame_baseline.json``: baselined findings are
pre-existing reviewed debt; any new finding fails the audit. The
baseline may only shrink (``--write-baseline`` regenerates it after
review; fixed findings surface as ``baseline_stale``).

Test code is excluded: ``#[cfg(test)]`` spans (brace-tracked) and
``tests.rs`` companion files never contribute.

Usage:
    python3 tools/audit_kernel_stack_frames.py [--root <dir>]
        [--json] [--markdown <path>] [--baseline <path>]
        [--write-baseline] [--strict]

``--markdown <path>`` writes the report backing
``docs/KERNEL_STACK_FRAMES.md``. Exit 0 when there are no new
findings (or always when the baseline file is absent, so the parity
runner can report WARN-only); ``--strict`` exits 1 on any new
finding or absent baseline.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional, Set, Tuple

REPO_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(Path(__file__).resolve().parent))

import audit_model_wiring  # noqa: E402
from refactor2_logical_sources import is_r2_portion, read_text_for  # noqa: E402
from source_pin_registry import load_registry  # noqa: E402

SCAN_DIRS = (
    Path("kernel-wddm/src"),
    Path("src/nvidia/src"),
    Path("src/common/abi/src"),
)
DEFAULT_BASELINE = Path("tools/stack_frame_baseline.json")

WARN_BYTES = 768
FAIL_BYTES = 1024

FN_RE = re.compile(
    r"(?m)^[ \t]*(?:pub(?:\s*\([^)]*\))?\s+)?(?:const\s+)?(?:unsafe\s+)?"
    r"(?:async\s+)?(?:extern\s+\"[^\"]*\"\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)"
)
LET_RE = re.compile(
    r"\blet\s+(?:mut\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*"
    r"(?::\s*((?:\[[^\]]*\]|[^=;\[])+?))?\s*"
    r"(?:=\s*((?:\[[^\]]*\]|[^;])*))?;"
)
ARRAY_LITERAL_RE = re.compile(
    r"\[\s*[^;\[\]]*?;\s*((?:[A-Za-z_][A-Za-z0-9_]*::)*[A-Za-z_][A-Za-z0-9_]*|[0-9][0-9_]*|0x[0-9a-fA-F_]+)\s*\]"
)
LET_TUPLE_CALL_RE = re.compile(
    r"\blet\s+\(([^)]*)\)\s*(?::\s*([^=;]+?))?\s*=\s*([^;]+);"
)
FIELD_ASSIGN_RE = re.compile(
    r"\.[A-Za-z_][A-Za-z0-9_]*\s*=\s*([^;]+);"
)
CALL_EXPR_RE = re.compile(
    r"([A-Za-z_][A-Za-z0-9_:]*)\s*(?:::\s*([A-Za-z_][A-Za-z0-9_]*))?\s*\("
)
CALL_NAME_RE = re.compile(r"\b([A-Za-z_][A-Za-z0-9_]*)\s*\(")
CALL_KEYWORDS = {
    "if", "while", "for", "match", "loop", "return", "sizeof", "size_of",
    "align_of", "assert", "assert_eq", "debug_assert", "debug_assert_eq",
    "write_bytes", "write_volatile", "write_unaligned", "read_unaligned",
    "copy_nonoverlapping", "addr_of", "addr_of_mut", "from_raw_parts",
    "from_raw_parts_mut", "transmute", "transmute_copy", "Some", "Ok", "Err",
    "None", "Self", "u8", "u16", "u32", "u64", "usize", "i32", "i64", "bool",
}
PROPAGATE_MIN_BYTES = 64
# Host-measured by-value layout sizes for kernel-reachable large types whose
# core structs have no local `size_of` proof. Used only for the kernel-side
# inlining/assignment estimate (core model findings keep the proof-table path).
KERNEL_LAYOUT_HINTS = {
    "ModeList": 1560,
    "SubmitValidator": 304,
    "BaseBlock": 348,
    "CtaBlock": 432,
    "Extension": 432,
}
CONST_INT_RE = re.compile(
    r"\bconst\s+([A-Za-z_][A-Za-z0-9_]*)\s*:\s*(?:usize|u32|u64|i32|u16|isize)\s*=\s*"
    r"(0x[0-9a-fA-F_]+|[0-9][0-9_]*)\s*;"
)
SIZE_OF_EQ_RE = re.compile(
    r"size_of\s*::\s*<\s*([A-Za-z0-9_:]+)\s*>\s*\(\s*\)\s*==\s*"
    r"(0x[0-9a-fA-F_]+|[0-9][0-9_]*)"
)
SIZE_OF_ASSERT_EQ_RE = re.compile(
    r"(?:assert_eq!|assert!)\s*\(\s*size_of\s*::\s*<\s*([A-Za-z0-9_:]+)\s*>\s*\(\s*\)\s*(?:,|==)\s*"
    r"(0x[0-9a-fA-F_]+|[0-9][0-9_]*)"
)
INLINE_NEVER_RE = re.compile(r"#\s*\[\s*inline\s*\(\s*never\s*\)\s*\]")
PRIMITIVE_SIZES = {
    "bool": 1, "u8": 1, "i8": 1,
    "u16": 2, "i16": 2,
    "u32": 4, "i32": 4, "f32": 4,
    "u64": 8, "i64": 8, "f64": 8, "usize": 8, "isize": 8,
    "u128": 16, "i128": 16, "char": 4,
    "Vec": 24, "String": 24, "Box": 8,
}


def parse_int(token: str) -> Optional[int]:
    try:
        return int(token.replace("_", ""), 0)
    except ValueError:
        return None


def iter_rs_files(root: Path) -> List[Path]:
    files: List[Path] = []
    registry = load_registry(root)
    for rel_dir in SCAN_DIRS:
        base = root / rel_dir
        if base.is_dir():
            for path in sorted(base.rglob("*.rs")):
                rel = path.relative_to(root).as_posix()
                if is_r2_portion(registry, rel):
                    continue
                files.append(path)
    return files


def build_size_table(root: Path, files: List[Path]) -> Dict[str, int]:
    """Repo-wide size_of layout-proof table: type name -> bytes."""
    table: Dict[str, int] = {}
    registry = load_registry(root)
    for path in files:
        text = audit_model_wiring.strip_comments_and_strings(
            read_text_for(registry, root, path, errors="replace")
        )
        for regex in (SIZE_OF_EQ_RE, SIZE_OF_ASSERT_EQ_RE):
            for match in regex.finditer(text):
                value = parse_int(match.group(2))
                if value is None:
                    continue
                full = match.group(1).strip()
                table[full] = value
                table.setdefault(full.rsplit("::", 1)[-1], value)
    return table


def _split_top_level(text: str, sep: str = ",") -> List[str]:
    parts: List[str] = []
    depth = 0
    current: List[str] = []
    for ch in text:
        if ch in "(<[{":
            depth += 1
        elif ch in ")>]}":
            depth -= 1
        if ch == sep and depth == 0:
            parts.append("".join(current).strip())
            current = []
        else:
            current.append(ch)
    tail = "".join(current).strip()
    if tail:
        parts.append(tail)
    return parts


def type_size(
    type_str: str,
    size_table: Dict[str, int],
    const_ints: Dict[str, int],
    depth: int = 0,
    allow_result: bool = False,
) -> Optional[int]:
    """Deterministic size estimate for a Rust type; None = unknown."""
    if depth > 8:
        return None
    t = " ".join(type_str.strip().split())
    t = re.sub(r"^mut\s+", "", t)
    if t.startswith("&") or t.startswith("*"):
        return 8
    if "[" == t[:1]:
        match = ARRAY_LITERAL_RE.search(t)
        inner_match = re.match(r"\[\s*(.+?)\s*;\s*([^;\]]+)\s*\]$", t, re.DOTALL)
        if not inner_match:
            return None
        elem = type_size(
            inner_match.group(1), size_table, const_ints, depth + 1, allow_result
        )
        count_token = inner_match.group(2).strip()
        count = parse_int(count_token)
        if count is None:
            count = const_ints.get(count_token)
        if count is None:
            count = const_ints.get(count_token.rsplit("::", 1)[-1])
        if elem is None or count is None:
            return None
        return elem * count
    if t.startswith("(") and t.endswith(")"):
        total = 0
        for part in _split_top_level(t[1:-1]):
            part_size = type_size(
                part, size_table, const_ints, depth + 1, allow_result
            )
            if part_size is None:
                return None
            total += part_size
        return total
    generic = re.match(r"([A-Za-z_][A-Za-z0-9_:]*)\s*<(.+)>$", t, re.DOTALL)
    if generic:
        head = generic.group(1).rsplit("::", 1)[-1]
        if head == "Option":
            inner = type_size(
                generic.group(2), size_table, const_ints, depth + 1, allow_result
            )
            return None if inner is None else inner + 8
        if head == "Result" and allow_result:
            parts = _split_top_level(generic.group(2))
            if not parts:
                return None
            inner = type_size(
                parts[0], size_table, const_ints, depth + 1, allow_result
            )
            if inner is None:
                return None
            err = (
                type_size(
                    parts[1], size_table, const_ints, depth + 1, allow_result
                )
                if len(parts) > 1
                else 0
            )
            return max(inner, err or 0) + 8
        if head in PRIMITIVE_SIZES:
            return PRIMITIVE_SIZES[head]
        if head in size_table:
            return size_table[head]
        return None
    name = t.rsplit("::", 1)[-1]
    if name in PRIMITIVE_SIZES:
        return PRIMITIVE_SIZES[name]
    if t in size_table:
        return size_table[t]
    if name in size_table:
        return size_table[name]
    return None


def _body_span(cleaned: str, sig_end: int) -> Tuple[int, int]:
    open_brace = cleaned.find("{", sig_end)
    semi = cleaned.find(";", sig_end)
    if open_brace < 0 or (0 <= semi < open_brace):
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


def collect_return_types(files: List[Path], root: Path) -> Dict[str, str]:
    """fn name -> declared return-type text (last in file wins, sorted scan)."""
    returns: Dict[str, str] = {}
    registry = load_registry(root)
    for path in files:
        raw = read_text_for(registry, root, path, errors="replace")
        cleaned = audit_model_wiring.strip_comments_and_strings(raw)
        for match in FN_RE.finditer(raw):
            open_brace, _ = _body_span(cleaned, match.end())
            end = open_brace if open_brace >= 0 else len(cleaned)
            semi = cleaned.find(";", match.end())
            if 0 <= semi < end:
                end = semi
            signature = cleaned[match.end():end]
            arrows = list(re.finditer(r"->\s*([^{;]+)", signature))
            if arrows:
                returns[match.group(1)] = arrows[-1].group(1).strip()
    return returns


def collect_const_ints(files: List[Path], root: Optional[Path] = None) -> Dict[str, int]:
    """Repo-wide integer consts (cross-module array counts like EDID bytes)."""
    consts: Dict[str, int] = {}
    registry = load_registry(root) if root is not None else None
    for path in files:
        raw = (
            read_text_for(registry, root, path, errors="replace")
            if registry is not None and root is not None
            else path.read_text(encoding="utf-8", errors="replace")
        )
        text = audit_model_wiring.strip_comments_and_strings(raw)
        for match in CONST_INT_RE.finditer(text):
            value = parse_int(match.group(2))
            if value is not None:
                consts.setdefault(match.group(1), value)
    return consts


def _call_or_struct_size(
    expr: str,
    size_table: Dict[str, int],
    const_ints: Dict[str, int],
    return_types: Dict[str, str],
    allow_result: bool = False,
) -> Optional[int]:
    """Conservative by-value size for a call/struct expression."""
    text = expr.strip()
    if not text:
        return None
    struct_match = re.match(r"([A-Za-z_][A-Za-z0-9_:]*)\s*\{", text)
    if struct_match:
        return type_size(
            struct_match.group(1), size_table, const_ints, 0, allow_result
        )
    call_match = re.match(r"([A-Za-z_][A-Za-z0-9_:]*)\s*\(", text)
    if not call_match:
        return None
    callee = call_match.group(1)
    segments = callee.split("::")
    fn_name = segments[-1]
    if len(segments) >= 2:
        owner = segments[-2]
        owner_size = type_size(owner, size_table, const_ints, 0, allow_result)
        if owner_size is not None:
            return owner_size
    if fn_name in return_types:
        return type_size(
            return_types[fn_name], size_table, const_ints, 0, allow_result
        )
    return None


def scan_file_records(
    root: Path,
    path: Path,
    size_table: Dict[str, int],
    return_types: Dict[str, str],
    repo_consts: Dict[str, int],
    kernel_mode: bool = True,
) -> List[Dict[str, object]]:
    """Per-function own-frame records in one source file (all sizes)."""
    rel = path.relative_to(root).as_posix()
    if path.name == "tests.rs":
        return []
    registry = load_registry(root)
    raw = read_text_for(registry, root, path, errors="replace")
    cleaned = audit_model_wiring.strip_comments_and_strings(raw)
    spans = audit_model_wiring.cfg_block_spans(cleaned)
    const_ints: Dict[str, int] = dict(repo_consts) if kernel_mode else {}
    for match in CONST_INT_RE.finditer(cleaned):
        value = parse_int(match.group(2))
        if value is not None:
            const_ints[match.group(1)] = value
    raw_lines = raw.splitlines()
    records: List[Dict[str, object]] = []
    for match in FN_RE.finditer(raw):
        if audit_model_wiring._in_spans(match.start(), spans, True):
            continue
        open_brace, body_end = _body_span(cleaned, match.end())
        if open_brace < 0:
            continue
        name = match.group(1)
        line_idx = cleaned.count("\n", 0, match.start())
        preceding = raw_lines[max(0, line_idx - 6):line_idx]
        inline_never = any(INLINE_NEVER_RE.search(l) for l in preceding)
        body = cleaned[open_brace:body_end]
        estimate = 0
        counted: List[str] = []
        for let_match in LET_RE.finditer(body):
            local_name = let_match.group(1)
            annotation = (let_match.group(2) or "").strip() or None
            init = (let_match.group(3) or "").strip()
            size: Optional[int] = None
            if annotation:
                size = type_size(
                    annotation, size_table, const_ints, 0, kernel_mode
                )
            if size is None and init:
                array_match = ARRAY_LITERAL_RE.search(init)
                if array_match:
                    count_token = array_match.group(1)
                    count = parse_int(count_token)
                    if count is None:
                        count = const_ints.get(count_token)
                    if count is None:
                        count = const_ints.get(count_token.rsplit("::", 1)[-1])
                    elem_text = init[:array_match.start()]
                    elem_size = 1
                    suffix = re.search(r"\b\d+\s*(u8|i8|u16|i16|u32|i32|f32|u64|i64|f64)\b", elem_text)
                    if suffix:
                        elem_size = PRIMITIVE_SIZES[suffix.group(1)]
                    if count is not None:
                        size = elem_size * count
                if size is None:
                    size = _call_or_struct_size(
                        init, size_table, const_ints, return_types, kernel_mode
                    )
            if size:
                estimate += size
                counted.append(f"{local_name}:{size}")
        if kernel_mode:
            # Destructured `let (a, b) = validate(...)` by-value returns.
            for tuple_match in LET_TUPLE_CALL_RE.finditer(body):
                annotation = (tuple_match.group(2) or "").strip() or None
                init = (tuple_match.group(3) or "").strip()
                size = (
                    type_size(annotation, size_table, const_ints, 0, kernel_mode)
                    if annotation
                    else None
                )
                if size is None:
                    size = _call_or_struct_size(
                        init, size_table, const_ints, return_types, kernel_mode
                    )
                if size:
                    names = ",".join(p.strip() for p in tuple_match.group(1).split(","))
                    estimate += size
                    counted.append(f"tuple({names}):{size}")
            # Field assignments from by-value constructors can materialize a
            # stack temp (e.g. `self.list = ModeList::new()`); count known RHS.
            for field_match in FIELD_ASSIGN_RE.finditer(body):
                rhs = field_match.group(1).strip()
                if not rhs or "(" not in rhs and "{" not in rhs:
                    continue
                size = _call_or_struct_size(
                    rhs, size_table, const_ints, return_types, kernel_mode
                )
                if size:
                    estimate += size
                    counted.append(f"field_assign:{size}")
        own_return = return_types.get(name)
        if own_return and own_return != "()":
            return_size = type_size(
                own_return, size_table, const_ints, 0, kernel_mode
            )
            if return_size:
                estimate += return_size
                counted.append(f"return:{return_size}")
        calls: Set[str] = set()
        for call_match in CALL_NAME_RE.finditer(body):
            callee_name = call_match.group(1)
            if callee_name not in CALL_KEYWORDS:
                calls.add(callee_name)
        records.append(
            {
                "file": rel,
                "line": line_idx + 1,
                "fn": name,
                "inline_never": inline_never,
                "own_estimate": estimate,
                "contributors": counted,
                "calls": calls,
            }
        )
    return records


def make_record_finding(
    record: Dict[str, object],
    extra_contrib: List[str],
) -> Optional[Dict[str, object]]:
    own = int(record["own_estimate"])
    total = own + sum(
        int(c.rsplit(":", 1)[1])
        for c in extra_contrib
        if c.startswith("inline:") and c.rsplit(":", 1)[1].isdigit()
    )
    # Inline-derived estimates are conservative (they may over-attribute a
    # non-inlined call), so only FAIL-class (>1024) inline findings are
    # emitted; direct own-local WARN findings keep the original threshold.
    if own <= WARN_BYTES and total <= FAIL_BYTES:
        return None
    if total <= WARN_BYTES:
        return None
    kind = "over_1024" if total > FAIL_BYTES else "over_768"
    return {
        "file": record["file"],
        "line": record["line"],
        "fn": record["fn"],
        "kind": kind,
        "estimate_bytes": total,
        "own_estimate_bytes": own,
        "inline_never": record["inline_never"],
        "contributors": list(record["contributors"]) + extra_contrib,
    }


def apply_kernel_inline_propagation(
    kernel_records: List[Dict[str, object]],
    all_records_ext: List[Dict[str, object]],
    core_records_old: List[Dict[str, object]],
) -> List[Dict[str, object]]:
    """Conservative one-level inlined-callee totals for kernel-wddm source.

    Only a callee's own by-value stack estimate is attributed to a kernel
    caller, and only when the callee is not `#[inline(never)]`; core model
    records keep the proof-table-only estimate so existing findings do not
    change.
    """
    by_name: Dict[str, List[Dict[str, object]]] = {}
    for record in all_records_ext:
        by_name.setdefault(str(record["fn"]), []).append(record)
    findings: List[Dict[str, object]] = []
    for record in kernel_records:
        extra: List[str] = []
        for callee_name in sorted(record["calls"]):
            if callee_name == record["fn"]:
                continue
            candidates = [
                c
                for c in by_name.get(callee_name, [])
                if not c["inline_never"] and id(c) != id(record)
            ]
            if not candidates:
                continue
            best = max(int(c["own_estimate"]) for c in candidates)
            if best >= PROPAGATE_MIN_BYTES:
                extra.append(f"inline:{callee_name}:{best}")
        finding = make_record_finding(record, extra)
        if finding is not None:
            findings.append(finding)
    for record in core_records_old:
        finding = make_record_finding(record, [])
        if finding is not None:
            findings.append(finding)
    findings.sort(
        key=lambda f: (str(f["file"]), int(f["line"]), str(f["fn"]))
    )
    return findings


def gap_key(finding: Dict[str, object]) -> str:
    return "|".join(
        [
            str(finding.get("file", "")),
            str(finding.get("fn", "")),
            str(finding.get("kind", "")),
        ]
    )


def load_baseline(path: Path) -> Set[str]:
    data = json.loads(path.read_text(encoding="utf-8"))
    entries = data.get("gaps", []) if isinstance(data, dict) else []
    return {gap_key(e) for e in entries if isinstance(e, dict)}


def audit_kernel_stack_frames(
    root: Optional[Path] = None,
    baseline_path: Optional[Path] = None,
) -> Dict[str, object]:
    """Estimate frames under ``root`` and diff findings vs the baseline."""
    base = (root or REPO_ROOT).resolve()
    baseline_file = baseline_path or (base / DEFAULT_BASELINE)
    baseline_present = baseline_file.is_file()
    baseline_keys = load_baseline(baseline_file) if baseline_present else set()
    files = iter_rs_files(base)
    size_table = build_size_table(base, files)
    ext_size_table = dict(size_table)
    ext_size_table.update(KERNEL_LAYOUT_HINTS)
    return_types = collect_return_types(files, base)
    repo_consts = collect_const_ints(files, base)
    all_records_ext: List[Dict[str, object]] = []
    kernel_records: List[Dict[str, object]] = []
    core_records_old: List[Dict[str, object]] = []
    for path in files:
        rel = path.relative_to(base).as_posix()
        ext_records = scan_file_records(
            base, path, ext_size_table, return_types, repo_consts, kernel_mode=True
        )
        all_records_ext.extend(ext_records)
        if rel.startswith("kernel-wddm/"):
            kernel_records.extend(ext_records)
        else:
            core_records_old.extend(
                scan_file_records(
                    base, path, size_table, return_types, {}, kernel_mode=False
                )
            )
    findings = apply_kernel_inline_propagation(
        kernel_records, all_records_ext, core_records_old
    )
    new_findings = [f for f in findings if gap_key(f) not in baseline_keys]
    baselined = [f for f in findings if gap_key(f) in baseline_keys]
    stale = sorted(baseline_keys - {gap_key(f) for f in findings})
    by_kind: Dict[str, int] = {}
    for finding in findings:
        by_kind[str(finding["kind"])] = by_kind.get(str(finding["kind"]), 0) + 1
    return {
        "ok": not new_findings,
        "root": str(base),
        "baseline_present": baseline_present,
        "baseline_file": baseline_file.relative_to(base).as_posix()
        if baseline_present
        else DEFAULT_BASELINE.as_posix(),
        "totals": {
            "files_scanned": len(files),
            "findings": len(findings),
            "new_findings": len(new_findings),
            "baselined_findings": len(baselined),
            "baseline_stale": len(stale),
            "by_kind": by_kind,
            "size_table_entries": len(size_table),
        },
        "findings": findings,
        "new_findings": new_findings,
        "baselined_findings": baselined,
        "baseline_stale_keys": stale,
    }


def write_baseline(report: Dict[str, object], path: Path) -> int:
    """Write current findings as the new baseline (sorted, stable)."""
    findings = report["findings"]
    assert isinstance(findings, list)
    entries = [
        {"file": f["file"], "fn": f["fn"], "kind": f["kind"]} for f in findings
    ]
    entries.sort(
        key=lambda e: (str(e["file"]), str(e["fn"]), str(e["kind"]))
    )
    payload = {"version": 1, "gaps": entries}
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    return len(entries)


def render_markdown(report: Dict[str, object]) -> str:
    """Render the deterministic Markdown stack-frame report."""
    totals = report["totals"]
    assert isinstance(totals, dict)
    by_kind = totals.get("by_kind", {})
    lines = [
        "<!-- generated by tools/audit_kernel_stack_frames.py -->",
        "",
        "# Kernel stack-frame audit",
        "",
        "Generated by `tools/audit_kernel_stack_frames.py` (read-only, stdlib only).",
        "Regenerate with `python3 tools/audit_kernel_stack_frames.py --markdown docs/KERNEL_STACK_FRAMES.md`.",
        "Baseline: `tools/stack_frame_baseline.json` (reviewed pre-existing findings;",
        "may only shrink, regenerate with `--write-baseline` after fixing findings).",
        "",
        "Heuristic per-function stack estimate over `kernel-wddm/src/**` and the",
        "no_std core (`src/nvidia/src/**`, `src/common/abi/src/**`): by-value",
        "`let` locals (explicit type annotations, array literals with consts",
        "resolved in-file or cross-file for kernel source, struct literals / calls",
        "with known return types) plus the declared return type. Named-type sizes",
        "come from repo-wide `size_of::<T>() == N` layout proofs. Kernel callers",
        "also conservatively add non-`#[inline(never)]` callee own-frame estimates",
        "(one level; inline-derived findings require >1024 B) and known large",
        "by-value field-assignment temporaries. Alignment and register saves are",
        "ignored. Thresholds: >768 B WARN (`over_768`), >1024 B FAIL class",
        "(`over_1024`); `#[inline(never)]` boundaries are noted per function and",
        "block inline propagation into callers.",
        "",
        f"Totals: {totals['files_scanned']} files scanned, {totals['findings']} findings "
        f"({totals['baselined_findings']} baselined, {totals['new_findings']} new, "
        f"{totals['baseline_stale']} stale baseline entries)"
        + (
            ": " + ", ".join(f"{k}={by_kind[k]}" for k in sorted(by_kind)) + "."
            if by_kind
            else "."
        ),
        "",
        "| File | Line | Function | Kind | Estimate (B) | inline(never) | Contributors |",
        "|---|---|---|---|---:|---|",
    ]
    for finding in report["findings"]:
        lines.append(
            f"| `{finding['file']}` | {finding['line']} | `{finding['fn']}` "
            f"| {finding['kind']} | {finding['estimate_bytes']} "
            f"| {'yes' if finding['inline_never'] else 'no'} "
            f"| {', '.join(finding['contributors'])} |"
        )
    if not report["findings"]:
        lines.append("| - | - | - | - | - | - | - |")
    lines.append("")
    return "\n".join(lines)


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=REPO_ROOT)
    parser.add_argument("--json", action="store_true", help="print the JSON report")
    parser.add_argument("--markdown", type=Path, help="also write the Markdown report here")
    parser.add_argument("--baseline", type=Path, help="baseline JSON path override")
    parser.add_argument(
        "--write-baseline",
        action="store_true",
        help="rewrite the baseline from the current tree (shrinking only by review)",
    )
    parser.add_argument(
        "--strict",
        action="store_true",
        help="exit 1 on any new finding (or when the baseline is absent)",
    )
    args = parser.parse_args(argv)
    report = audit_kernel_stack_frames(args.root, args.baseline)
    if args.write_baseline:
        target = args.baseline or (args.root.resolve() / DEFAULT_BASELINE)
        count = write_baseline(report, target)
        report = audit_kernel_stack_frames(args.root, args.baseline)
        print(f"wrote baseline {target} ({count} findings)")
    if args.markdown:
        target = args.markdown
        if not target.is_absolute():
            target = args.root.resolve() / target
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(render_markdown(report), encoding="utf-8")
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        totals = report["totals"]
        verdict = "PASS" if report["ok"] else "FAIL"
        print(
            f"[{verdict}] kernel stack frames: files={totals['files_scanned']} "
            f"findings={totals['findings']} baselined={totals['baselined_findings']} "
            f"new={totals['new_findings']} stale_baseline={totals['baseline_stale']} "
            f"baseline_present={report['baseline_present']}"
        )
        for finding in report["new_findings"]:
            print(
                f"  [NEW] {finding['file']}:{finding['line']} {finding['fn']} "
                f"[{finding['kind']}] estimate={finding['estimate_bytes']}B "
                f"inline_never={finding['inline_never']}: "
                f"{', '.join(finding['contributors'])}"
            )
    if args.strict and (report["new_findings"] or not report["baseline_present"]):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
