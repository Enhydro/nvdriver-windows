#!/usr/bin/env python3
"""Static blocking-behavior audit for kernel-wddm DDI paths (stdlib only).

Motivating incident class: desktop visible + mouse alive but
explorer/DWM hangs (Application Hang 1002) with no bugcheck/TDR —
a DDI handler that waits forever, polls without bound, blocks on a
resource, or returns success without doing the work can wedge the
caller silently. This audit walks every DDI handler/callback in
``kernel-wddm/src/**`` (``dxgk_ddi_*``, named ``extern "system"``
fns, doc-marked callbacks, interrupt/DPC fns), follows same-crate
helper calls to depth 4, and flags:

- ``unbounded_loop`` — ``while``/``loop`` reachable from the handler
  with no bounded counter+increment, timeout check, stop-flag load,
  or spinlock compare-exchange. Numeric/const ``for`` ranges and
  counter-bounded ``while`` loops are bounded.
- ``infinite_wait`` — ``KeWaitForSingleObject`` with a NULL timeout
  argument (arg 5), reachable from the handler.
- ``blocking_acquire`` — ``ExAcquire*`` resource/fast-mutex acquires
  reachable from the handler.
- ``large_delay`` — resolved ``KeDelayExecutionThread`` intervals,
  bounded ``KeWaitForSingleObject`` timeouts, or
  ``KeStallExecutionProcessor`` constants over 100 ms in one call.
- ``mmio_poll_slow`` — MMIO (``read_volatile``/``read32``) poll loops
  whose iterations x per-iteration stall exceed 100 ms worst case.
- ``mandatory_stub_return`` — a mandatory core WDDM DDI (see
  ``MANDATORY_SUFFIXES``) whose own body returns NOT_SUPPORTED /
  STATUS_PENDING / UNSUCCESSFUL as its result.
- ``stub_success_no_signal`` — a handler body that only returns
  SUCCESS (plus klog records / NtStatus constructors): no work, no
  completion signalling.

Per-handler worst-case wall time sums bounded waits/delays/poll
worst cases; any unbounded/infinite component makes it
``unbounded``. Handlers are ranked by a deterministic culprit score
(unbounded > infinite > mandatory-stub > acquire > stub-success >
slow-poll > large-delay) for the DWM-hang investigation.

Findings are keyed by (file, handler, kind, via, detail) — never by
line — and diffed against ``tools/blocking_baseline.json``
(shrink-only; regenerate with ``--write-baseline`` after review).

Usage:
    python3 tools/audit_blocking_calls.py [--root <dir>] [--json]
        [--markdown <path>] [--baseline <path>]
        [--write-baseline] [--strict]

``--markdown <path>`` writes the report backing
``docs/BLOCKING_CALLS_AUDIT.md``. Exit 0 when there are no new
findings (or always when the baseline file is absent, for WARN-only
runner registration); ``--strict`` exits 1 on any new finding or
absent baseline.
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

KMD_SRC = Path("kernel-wddm/src")
DEFAULT_BASELINE = Path("tools/blocking_baseline.json")
MAX_DEPTH = 4
LARGE_DELAY_US = 100_000
MMIO_POLL_SLOW_US = 100_000

FN_RE = re.compile(
    r"(?m)^[ \t]*(?:pub(?:\s*\([^)]*\))?\s+)?(?:const\s+)?(?:unsafe\s+)?"
    r"(?:async\s+)?(?:extern\s+\"[^\"]*\"\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)"
)
CALL_NAME_RE = re.compile(r"([A-Za-z_][A-Za-z0-9_]*)\s*\(")
LOOP_RE = re.compile(r"\b(for|while|loop)\b")
COUNTER_BOUND_RE = re.compile(
    r"([A-Za-z_][A-Za-z0-9_.]*)(?:\s*\+\s*[0-9][0-9_]*)?\s*(?:<|<=|!=|>=|>)\s*([A-Za-z0-9_:.]+)"
)
INCREMENT_RE = re.compile(
    r"([A-Za-z_][A-Za-z0-9_.]*)\s*(?:\+=|=(?!=)[^;]*\+|wrapping_add\s*\()"
)
STOP_FLAG_RE = re.compile(r"\.(?:load|try_load)\s*\(")
COMPARE_EXCHANGE_RE = re.compile(r"\bcompare_exchange\w*\s*\(")
MMIO_READ_RE = re.compile(r"read_volatile|write_volatile|\bread32\s*\(|\bwrite32\s*\(")
KEWAIT_RE = re.compile(r"\bKeWaitForSingleObject\s*\(")
KEDELAY_RE = re.compile(r"\bKeDelayExecutionThread\s*\(")
KESTALL_RE = re.compile(r"\bKeStallExecutionProcessor\s*\(")
EXACQUIRE_RE = re.compile(r"\b(ExAcquire\w*)\s*\(")
STUB_STATUS_RE = re.compile(
    r"(?:NOT_SUPPORTED|STATUS_PENDING|UNSUCCESSFUL|STATUS_NOT_SUPPORTED|STATUS_UNSUCCESSFUL)"
)
INT_RE = re.compile(r"-?(?:0x[0-9a-fA-F_]+|[0-9][0-9_]*)")
CONST_INT_RE = re.compile(
    r"\bconst\s+([A-Za-z_][A-Za-z0-9_]*)\s*:\s*(?:i64|u64|usize|u32|i32)\s*=\s*(-?(?:0x[0-9a-fA-F_]+|[0-9][0-9_]*))\s*;"
)
LET_INT_RE = re.compile(
    r"\blet\s+(?:mut\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*(?::[^=]+)?=\s*(-?(?:0x[0-9a-fA-F_]+|[0-9][0-9_]*))\s*;"
)
NULL_TIMEOUT_RE = re.compile(
    r"(?i)(null_mut|null\(\)|NULL|\b0\s+as\b|core::ptr::null)"
)
MANDATORY_SUFFIXES = {
    "add_device", "remove_device", "start_device", "stop_device",
    "query_adapter_info", "query_child_relations", "query_child_status",
    "is_supported_vid_pn", "recommend_functional_vid_pn",
    "enum_vid_pn_cofunc_modality", "set_vid_pn_source_address",
    "set_vid_pn_source_address_and_visible", "commit_vid_pn",
    "update_active_vid_pn_present_path", "present", "render",
    "create_allocation", "destroy_allocation", "open_allocation",
    "close_allocation", "patch", "build_paging_buffer", "submit_command",
    "control_interrupt", "get_scan_line", "set_root_page_table",
    "query_vid_pn_hw_capability", "create_device", "destroy_device",
    "create_process", "destroy_process",
}
SCORE_BY_KIND = {
    "unbounded_loop": 1000,
    "infinite_wait": 900,
    "mandatory_stub_return": 500,
    "blocking_acquire": 300,
    "stub_success_no_signal": 200,
    "mmio_poll_slow": 100,
    "large_delay": 50,
}
STUB_ALLOWED_CALLS = {
    "record", "record_u64x2", "record_str", "record_if_changed", "raw",
    "SUCCESS", "from", "into", "clone", "copy_from_slice",
}


def parse_int(token: str) -> Optional[int]:
    token = token.replace("_", "")
    negative = token.startswith("-")
    try:
        value = int(token.lstrip("-"), 0)
    except ValueError:
        return None
    return -value if negative else value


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


def _split_args(text: str, open_paren: int) -> List[str]:
    """Top-level comma-split of a call's argument list."""
    args: List[str] = []
    depth = 0
    current: List[str] = []
    index = open_paren
    while index < len(text):
        ch = text[index]
        if ch == "(":
            depth += 1
            if depth > 1:
                current.append(ch)
        elif ch == ")":
            depth -= 1
            if depth == 0:
                tail = "".join(current).strip()
                if tail:
                    args.append(tail)
                return args
            current.append(ch)
        elif ch == "," and depth == 1:
            args.append("".join(current).strip())
            current = []
        else:
            current.append(ch)
        index += 1
    return args


class FnInfo:
    __slots__ = ("name", "rel", "line", "body", "raw_lines", "is_handler", "calls")

    def __init__(self, name, rel, line, body, raw_lines, is_handler):
        self.name = name
        self.rel = rel
        self.line = line
        self.body = body
        self.raw_lines = raw_lines
        self.is_handler = is_handler
        self.calls: Set[str] = set(CALL_NAME_RE.findall(body))


def collect_functions(root: Path) -> Dict[str, List[FnInfo]]:
    """Map fn name -> definitions in kernel-wddm/src (test code excluded)."""
    by_name: Dict[str, List[FnInfo]] = {}
    kmd_root = root / KMD_SRC
    if not kmd_root.is_dir():
        return by_name
    registry = load_registry(root)
    for path in sorted(kmd_root.rglob("*.rs")):
        if path.name == "tests.rs":
            continue
        rel = path.relative_to(root).as_posix()
        if is_r2_portion(registry, rel):
            continue
        raw = read_text_for(registry, root, path, errors="replace")
        cleaned = audit_model_wiring.strip_comments_and_strings(raw)
        spans = audit_model_wiring.cfg_block_spans(cleaned)
        raw_lines = raw.splitlines()
        for match in FN_RE.finditer(raw):
            if audit_model_wiring._in_spans(match.start(), spans, True):
                continue
            open_brace, body_end = _body_span(cleaned, match.end())
            if open_brace < 0:
                continue
            name = match.group(1)
            line_idx = cleaned.count("\n", 0, match.start())
            preceding = raw_lines[max(0, line_idx - 8):line_idx]
            is_handler = (
                name.startswith("dxgk_ddi_")
                or 'extern "system"' in raw[match.start():match.end()]
                or re.search(r"(?i)\bcallback\b", "\n".join(preceding)) is not None
                or re.search(r"(?i)interrupt|_dpc\b|dpc_", name) is not None
            )
            info = FnInfo(name, rel, line_idx + 1, cleaned[open_brace:body_end], raw_lines, is_handler)
            by_name.setdefault(name, []).append(info)
    return by_name


def _loop_span(body: str, match: re.Match) -> Tuple[int, int, str]:
    """(brace_start, end, header_text) for a loop keyword match in body."""
    brace = body.find("{", match.end())
    if brace < 0:
        return (-1, -1, "")
    depth = 0
    index = brace
    end = len(body)
    while index < len(body):
        if body[index] == "{":
            depth += 1
        elif body[index] == "}":
            depth -= 1
            if depth == 0:
                end = index + 1
                break
        index += 1
    return (brace, end, body[match.start():brace])


def _is_bounded_loop(keyword: str, header: str, loop_body: str) -> bool:
    if keyword == "for":
        return True  # any range/iterator for is finite by construction
    if STOP_FLAG_RE.search(header) or COMPARE_EXCHANGE_RE.search(header):
        return True  # stop-flag worker loop / spinlock acquire
    # Time-bounded loops: a clock read compared against a deadline.
    time_src = "now_us(" in header or "now_us(" in loop_body or (
        "KeQueryUnbiasedInterruptTime" in header
        or "KeQueryUnbiasedInterruptTime" in loop_body
    )
    if time_src and (
        re.search(r"(?:<|<=|>=|>)", header)
        or re.search(r"(?:<|<=|>=|>)", loop_body)
        or re.search(r"\b(deadline|elapsed|timeout)\b", loop_body)
    ):
        return True
    increments: Set[str] = set()
    increments.update(
        m.group(1) for m in re.finditer(r"([A-Za-z_][A-Za-z0-9_]*)\s*\+=", loop_body)
    )
    increments.update(
        m.group(1)
        for m in re.finditer(
            r"\b([A-Za-z_][A-Za-z0-9_]*)\s*\.\s*(?:saturating_add|wrapping_add)\s*\(",
            loop_body,
        )
    )
    increments.update(
        m.group(1)
        for m in re.finditer(r"\b([A-Za-z_][A-Za-z0-9_]*)\s*=\s*\1\s*\+", loop_body)
    )
    increments.update(
        m.group(1)
        for m in re.finditer(r"([A-Za-z_][A-Za-z0-9_]*)\s*-=", loop_body)
    )
    increments.update(
        m.group(1)
        for m in re.finditer(
            r"\b([A-Za-z_][A-Za-z0-9_]*)\s*\.\s*(?:saturating_sub|wrapping_sub)\s*\(",
            loop_body,
        )
    )
    increments.update(
        m.group(1)
        for m in re.finditer(r"\b([A-Za-z_][A-Za-z0-9_]*)\s*=\s*\1\s*-", loop_body)
    )
    for counter, _bound in COUNTER_BOUND_RE.findall(header):
        short = counter.rsplit(".", 1)[-1]
        if short in increments:
            return True
    if keyword == "loop":
        has_break = re.search(r"\bbreak\b", loop_body) is not None
        has_timeout = "KeQueryUnbiasedInterruptTime" in loop_body
        return bool(has_break and (increments or has_timeout))
    return False


def _resolve_ticks(arg: str, const_ints: Dict[str, int]) -> Optional[int]:
    """Resolve a *const i64 timeout/interval arg to 100ns ticks."""
    text = arg.strip()
    text = re.sub(r"^&(?:mut\s+)?", "", text)
    ident = re.search(r"([A-Za-z_][A-Za-z0-9_]*)\s*$", text)
    if ident and ident.group(1) in const_ints:
        return const_ints[ident.group(1)]
    ints = INT_RE.findall(text)
    if ints:
        return parse_int(ints[-1])
    return None


def _const_ints_for(body: str) -> Dict[str, int]:
    consts: Dict[str, int] = {}
    for regex in (CONST_INT_RE, LET_INT_RE):
        for match in regex.finditer(body):
            value = parse_int(match.group(2))
            if value is not None:
                consts[match.group(1)] = value
    return consts


def _stall_us_in(text: str, const_ints: Dict[str, int]) -> int:
    """Per-iteration stall microseconds from KeStall calls in text."""
    total = 0
    for match in KESTALL_RE.finditer(text):
        args = _split_args(text, text.find("(", match.start()))
        if not args:
            continue
        token = args[0].strip()
        value = parse_int(token)
        if value is None:
            value = const_ints.get(token)
        if value is not None:
            total += value
    return total


def analyze_fn(info: FnInfo) -> Tuple[List[Dict[str, object]], int, bool]:
    """Findings inside one fn body + (bounded worst-case us, unbounded).

    Each finding carries via=info.name and detail text; the caller
    re-attributes reachable findings to each handler.
    """
    body = info.body
    const_ints = _const_ints_for(body)
    findings: List[Dict[str, object]] = []
    worst_us = 0
    unbounded = False

    def line_of(pos: int) -> int:
        return info.line + body[:pos].count("\n")

    # Loops (unbounded + MMIO poll worst cases).
    for match in LOOP_RE.finditer(body):
        brace, end, header = _loop_span(body, match)
        if brace < 0:
            continue
        loop_body = body[brace:end]
        keyword = match.group(1)
        bounded = _is_bounded_loop(keyword, header, loop_body)
        is_mmio = MMIO_READ_RE.search(loop_body) is not None
        stall_us = _stall_us_in(loop_body, const_ints)
        iterations: Optional[int] = None
        if is_mmio:
            range_match = re.search(
                r"\bfor\s+[A-Za-z_][A-Za-z0-9_]*\s+in\s+0\s*\.\.=?\s*"
                r"(0x[0-9a-fA-F_]+|[0-9][0-9_]*|[A-Z_][A-Z0-9_]*)",
                header,
            )
            if range_match:
                token = range_match.group(1)
                iterations = parse_int(token)
                if iterations is None:
                    iterations = const_ints.get(token)
            if not bounded:
                counter_match = COUNTER_BOUND_RE.search(header)
                if counter_match and parse_int(counter_match.group(2)) is not None:
                    iterations = parse_int(counter_match.group(2))
        if not bounded:
            unbounded = True
            findings.append(
                {
                    "file": info.rel,
                    "line": line_of(match.start()),
                    "via": info.name,
                    "kind": "unbounded_loop",
                    "detail": f"{keyword} loop in {info.name}",
                    "worst_us": None,
                    "text": header.strip()[:140],
                }
            )
        elif is_mmio and iterations is not None:
            poll_worst = iterations * max(stall_us, 1)
            worst_us += poll_worst
            if poll_worst > MMIO_POLL_SLOW_US:
                findings.append(
                    {
                        "file": info.rel,
                        "line": line_of(match.start()),
                        "via": info.name,
                        "kind": "mmio_poll_slow",
                        "detail": f"poll {iterations}x{max(stall_us, 1)}us in {info.name}",
                        "worst_us": poll_worst,
                        "text": header.strip()[:140],
                    }
                )

    # KeWaitForSingleObject timeouts (arg index 4).
    for match in KEWAIT_RE.finditer(body):
        args = _split_args(body, body.find("(", match.start()))
        timeout = args[4] if len(args) > 4 else ""
        if NULL_TIMEOUT_RE.search(timeout):
            unbounded = True
            findings.append(
                {
                    "file": info.rel,
                    "line": line_of(match.start()),
                    "via": info.name,
                    "kind": "infinite_wait",
                    "detail": "KeWaitForSingleObject NULL timeout",
                    "worst_us": None,
                    "text": body[match.start():match.start() + 140].splitlines()[0],
                }
            )
        else:
            ticks = _resolve_ticks(timeout, const_ints)
            if ticks is not None:
                wait_us = abs(ticks) // 10
                worst_us += wait_us
                if wait_us > LARGE_DELAY_US:
                    findings.append(
                        {
                            "file": info.rel,
                            "line": line_of(match.start()),
                            "via": info.name,
                            "kind": "large_delay",
                            "detail": f"KeWaitForSingleObject timeout {wait_us}us",
                            "worst_us": wait_us,
                            "text": body[match.start():match.start() + 140].splitlines()[0],
                        }
                    )

    # KeDelayExecutionThread intervals (arg index 2).
    for match in KEDELAY_RE.finditer(body):
        args = _split_args(body, body.find("(", match.start()))
        interval = args[2] if len(args) > 2 else ""
        ticks = _resolve_ticks(interval, const_ints)
        if ticks is not None:
            delay_us = abs(ticks) // 10
            worst_us += delay_us
            if delay_us > LARGE_DELAY_US:
                findings.append(
                    {
                        "file": info.rel,
                        "line": line_of(match.start()),
                        "via": info.name,
                        "kind": "large_delay",
                        "detail": f"KeDelayExecutionThread {delay_us}us",
                        "worst_us": delay_us,
                        "text": body[match.start():match.start() + 140].splitlines()[0],
                    }
                )

    # KeStallExecutionProcessor large constants (outside loops counted
    # via poll worst cases; standalone stalls over threshold flagged).
    for match in KESTALL_RE.finditer(body):
        args = _split_args(body, body.find("(", match.start()))
        if not args:
            continue
        token = args[0].strip()
        value = parse_int(token)
        if value is None:
            value = const_ints.get(token)
        if value is not None and value > LARGE_DELAY_US:
            findings.append(
                {
                    "file": info.rel,
                    "line": line_of(match.start()),
                    "via": info.name,
                    "kind": "large_delay",
                    "detail": f"KeStallExecutionProcessor {value}us",
                    "worst_us": value,
                    "text": body[match.start():match.start() + 140].splitlines()[0],
                }
            )

    # ExAcquire* blocking acquires.
    for match in EXACQUIRE_RE.finditer(body):
        findings.append(
            {
                "file": info.rel,
                "line": line_of(match.start()),
                "via": info.name,
                "kind": "blocking_acquire",
                "detail": match.group(1),
                "worst_us": None,
                "text": body[match.start():match.start() + 140].splitlines()[0],
            }
        )
    return findings, worst_us, unbounded


def _is_trivial_body(info: FnInfo) -> bool:
    calls = info.calls - STUB_ALLOWED_CALLS
    # NtStatus::* constructors appear as SUCCESS/from/raw tokens.
    substantive = calls - {"NtStatus", "u64", "u32", "usize", "size_of"}
    return not substantive and len(info.body) < 1200


def _is_stub_success(info: FnInfo) -> bool:
    if not _is_trivial_body(info):
        return False
    if "SUCCESS" not in info.body and "Ok(" not in info.body:
        return False
    return True


def _reachable(
    handler: FnInfo, by_name: Dict[str, List[FnInfo]]
) -> Dict[int, Tuple[FnInfo, int]]:
    """BFS same-crate callees to MAX_DEPTH: id(info) -> (info, depth)."""
    seen: Dict[int, Tuple[FnInfo, int]] = {id(handler): (handler, 0)}
    frontier: List[FnInfo] = [handler]
    for depth in range(1, MAX_DEPTH + 1):
        next_frontier: List[FnInfo] = []
        for info in frontier:
            for callee_name in sorted(info.calls):
                for callee in by_name.get(callee_name, []):
                    if id(callee) not in seen:
                        seen[id(callee)] = (callee, depth)
                        next_frontier.append(callee)
        frontier = next_frontier
        if not frontier:
            break
    return seen


def gap_key(f: Dict[str, object]) -> str:
    return "|".join(
        [
            str(f.get("file", "")),
            str(f.get("handler", "")),
            str(f.get("kind", "")),
            str(f.get("via", "")),
            str(f.get("detail", "")),
        ]
    )


def load_baseline(path: Path) -> Set[str]:
    data = json.loads(path.read_text(encoding="utf-8"))
    entries = data.get("gaps", []) if isinstance(data, dict) else []
    return {gap_key(e) for e in entries if isinstance(e, dict)}


def audit_blocking_calls(
    root: Optional[Path] = None,
    baseline_path: Optional[Path] = None,
) -> Dict[str, object]:
    """Walk handlers under ``root`` and diff findings vs the baseline."""
    base = (root or REPO_ROOT).resolve()
    baseline_file = Path(baseline_path) if baseline_path else (base / DEFAULT_BASELINE)
    if not baseline_file.is_absolute():
        baseline_file = base / baseline_file
    baseline_present = baseline_file.is_file()
    baseline_keys = load_baseline(baseline_file) if baseline_present else set()
    by_name = collect_functions(base)
    analysis_cache: Dict[int, Tuple[List[Dict[str, object]], int, bool]] = {}

    def analyze(info: FnInfo):
        if id(info) not in analysis_cache:
            analysis_cache[id(info)] = analyze_fn(info)
        return analysis_cache[id(info)]

    handlers: List[Dict[str, object]] = []
    findings: List[Dict[str, object]] = []
    all_infos = [info for infos in by_name.values() for info in infos]
    handler_infos = [i for i in all_infos if i.is_handler]
    for handler in sorted(handler_infos, key=lambda h: (h.rel, h.line, h.name)):
        seen_keys: Set[str] = set()
        reachable = _reachable(handler, by_name)
        worst_us = 0
        unbounded = False
        handler_findings: List[Dict[str, object]] = []
        for info, _depth in reachable.values():
            fn_findings, fn_worst, fn_unbounded = analyze(info)
            worst_us += fn_worst
            unbounded = unbounded or fn_unbounded
            for finding in fn_findings:
                attributed = {
                    "file": finding["file"],
                    "line": finding["line"],
                    "handler": handler.name,
                    "handler_file": handler.rel,
                    "handler_line": handler.line,
                    "via": finding["via"],
                    "kind": finding["kind"],
                    "detail": finding["detail"],
                    "worst_us": finding["worst_us"],
                    "text": finding["text"],
                }
                handler_findings.append(attributed)
        suffix = (
            handler.name[len("dxgk_ddi_"):]
            if handler.name.startswith("dxgk_ddi_")
            else handler.name
        )
        if (
            suffix in MANDATORY_SUFFIXES
            and _is_trivial_body(handler)
            and STUB_STATUS_RE.search(handler.body)
        ):
            handler_findings.append(
                {
                    "file": handler.rel,
                    "line": handler.line,
                    "handler": handler.name,
                    "handler_file": handler.rel,
                    "handler_line": handler.line,
                    "via": handler.name,
                    "kind": "mandatory_stub_return",
                    "detail": "mandatory DDI returns stub status",
                    "worst_us": None,
                    "text": handler.name,
                }
            )
        if _is_stub_success(handler):
            handler_findings.append(
                {
                    "file": handler.rel,
                    "line": handler.line,
                    "handler": handler.name,
                    "handler_file": handler.rel,
                    "handler_line": handler.line,
                    "via": handler.name,
                    "kind": "stub_success_no_signal",
                    "detail": "handler returns SUCCESS with no substantive calls",
                    "worst_us": 0,
                    "text": handler.name,
                }
            )
        handler_findings.sort(
            key=lambda f: (str(f["kind"]), str(f["via"]), str(f["detail"]))
        )
        deduped: List[Dict[str, object]] = []
        for finding in handler_findings:
            rekeyed = {
                "file": str(handler.rel),
                "handler": handler.name,
                "kind": finding["kind"],
                "via": finding["via"],
                "detail": finding["detail"],
            }
            key = gap_key(rekeyed)
            if key in seen_keys:
                continue
            seen_keys.add(key)
            deduped.append(finding)
            findings.append(finding)
        score = sum(SCORE_BY_KIND.get(str(f["kind"]), 0) for f in deduped)
        handlers.append(
            {
                "file": handler.rel,
                "line": handler.line,
                "handler": handler.name,
                "score": score,
                "worst_case_us": None if unbounded else worst_us,
                "unbounded": unbounded,
                "findings": deduped,
            }
        )
    findings.sort(
        key=lambda f: (
            -SCORE_BY_KIND.get(str(f["kind"]), 0),
            str(f["handler_file"]),
            int(f["handler_line"]),
            str(f["handler"]),
            str(f["kind"]),
        )
    )
    new_findings = [f for f in findings if gap_key(_keyview(f)) not in baseline_keys]
    baselined = [f for f in findings if gap_key(_keyview(f)) in baseline_keys]
    stale = sorted(baseline_keys - {gap_key(_keyview(f)) for f in findings})
    by_kind: Dict[str, int] = {}
    for finding in findings:
        by_kind[str(finding["kind"])] = by_kind.get(str(finding["kind"]), 0) + 1
    ranked = sorted(
        handlers,
        key=lambda h: (-int(h["score"]), str(h["file"]), int(h["line"])),
    )
    files_scanned = len(
        {
            info.rel
            for infos in by_name.values()
            for info in infos
        }
    )
    return {
        "ok": not new_findings,
        "root": str(base),
        "baseline_present": baseline_present,
        "baseline_file": baseline_file.relative_to(base).as_posix()
        if baseline_present
        else DEFAULT_BASELINE.as_posix(),
        "totals": {
            "files_with_functions": files_scanned,
            "handlers": len(handlers),
            "findings": len(findings),
            "new_findings": len(new_findings),
            "baselined_findings": len(baselined),
            "baseline_stale": len(stale),
            "by_kind": by_kind,
        },
        "handlers": ranked,
        "findings": findings,
        "new_findings": new_findings,
        "baselined_findings": baselined,
        "baseline_stale_keys": stale,
    }


def _keyview(finding: Dict[str, object]) -> Dict[str, object]:
    """Baseline key view: handler file (not callee file) anchors identity."""
    return {
        "file": finding.get("handler_file", finding.get("file", "")),
        "handler": finding.get("handler", ""),
        "kind": finding.get("kind", ""),
        "via": finding.get("via", ""),
        "detail": finding.get("detail", ""),
    }


def write_baseline(report: Dict[str, object], path: Path) -> int:
    """Write current findings as the new baseline (sorted, deduped)."""
    findings = report["findings"]
    assert isinstance(findings, list)
    entries_by_key: Dict[str, Dict[str, object]] = {}
    for finding in findings:
        view = _keyview(finding)
        entries_by_key[gap_key(view)] = {
            "file": view["file"],
            "handler": view["handler"],
            "kind": view["kind"],
            "via": view["via"],
            "detail": view["detail"],
        }
    entries = [entries_by_key[k] for k in sorted(entries_by_key)]
    payload = {"version": 1, "gaps": entries}
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    return len(entries)


def render_markdown(report: Dict[str, object]) -> str:
    """Render the deterministic Markdown blocking-calls report."""
    totals = report["totals"]
    assert isinstance(totals, dict)
    by_kind = totals.get("by_kind", {})
    lines = [
        "<!-- generated by tools/audit_blocking_calls.py -->",
        "",
        "# Blocking-call audit (kernel-wddm DDI paths)",
        "",
        "Generated by `tools/audit_blocking_calls.py` (read-only, stdlib only).",
        "Regenerate with `python3 tools/audit_blocking_calls.py --markdown docs/BLOCKING_CALLS_AUDIT.md`.",
        "Baseline: `tools/blocking_baseline.json` (reviewed pre-existing findings;",
        "may only shrink, regenerate with `--write-baseline` after review).",
        "",
        "Static reachability (depth 4) from every DDI handler/callback over",
        "same-crate helpers: unbounded loops, infinite KeWaitForSingleObject",
        "timeouts, blocking ExAcquire*, large resolved delays, slow MMIO polls,",
        "mandatory DDIs returning stub statuses, and stub handlers returning",
        "SUCCESS without signalling completion. Per-handler worst-case wall",
        "time sums bounded waits; ranked culprits drive the DWM-hang hunt.",
        "",
        f"Totals: {totals['handlers']} handlers, {totals['findings']} findings "
        f"({totals['baselined_findings']} baselined, {totals['new_findings']} new, "
        f"{totals['baseline_stale']} stale baseline entries)"
        + (
            ": " + ", ".join(f"{k}={by_kind[k]}" for k in sorted(by_kind)) + "."
            if by_kind
            else "."
        ),
        "",
        "## Ranked culprits (per-handler worst case)",
        "",
        "| Rank | Handler | File:line | Score | Worst case | Findings |",
        "|---|---|---|---:|---|---:|",
    ]
    for rank, handler in enumerate(report["handlers"][:25], start=1):
        worst = handler["worst_case_us"]
        worst_text = "unbounded" if handler["unbounded"] else f"{worst} us"
        lines.append(
            f"| {rank} | `{handler['handler']}` | `{handler['file']}:{handler['line']}` "
            f"| {handler['score']} | {worst_text} | {len(handler['findings'])} |"
        )
    lines += [
        "",
        "## Findings",
        "",
        "| Handler (file:line) | Kind | Via | Detail (call site) | Worst (us) |",
        "|---|---|---|---|---|",
    ]
    for finding in report["findings"]:
        worst = finding["worst_us"]
        lines.append(
            f"| `{finding['handler']}` ({finding['handler_file']}:{finding['handler_line']}) "
            f"| {finding['kind']} | `{finding['via']}` | {finding['detail']} "
            f"at `{finding['file']}:{finding['line']}` | {worst if worst is not None else 'unbounded'} |"
        )
    if not report["findings"]:
        lines.append("| - | - | - | - | - |")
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
    report = audit_blocking_calls(args.root, args.baseline)
    if args.write_baseline:
        target = args.baseline or (args.root.resolve() / DEFAULT_BASELINE)
        count = write_baseline(report, target)
        report = audit_blocking_calls(args.root, args.baseline)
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
            f"[{verdict}] blocking calls: handlers={totals['handlers']} "
            f"findings={totals['findings']} baselined={totals['baselined_findings']} "
            f"new={totals['new_findings']} stale_baseline={totals['baseline_stale']} "
            f"baseline_present={report['baseline_present']}"
        )
        for finding in report["new_findings"][:20]:
            print(
                f"  [NEW] {finding['handler']} ({finding['handler_file']}:{finding['handler_line']}) "
                f"[{finding['kind']}] via={finding['via']} detail={finding['detail']} "
                f"at {finding['file']}:{finding['line']}"
            )
    if args.strict and (report["new_findings"] or not report["baseline_present"]):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
