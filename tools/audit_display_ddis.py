#!/usr/bin/env python3
"""Mechanical display/VidPn/Present/VSync DDI and caps auditor.

Extracts, from ``kernel-wddm/src/dxgk.rs``:

- Every display/VidPn/Present/Flip/MPO/VSync/Interrupt/ScanLine slot
  declared in ``DriverInitializationData``: slot name, byte offset
  (doc-comment / ``offset_of!`` proof), field line, wiring line in
  ``init_in_place`` (``table.<slot> = Some(<fn>)``), assigned Rust
  function and its definition line, wired-vs-null status, and body
  flags (calls ``DxgkCbNotifyInterrupt`` / ``DxgkCbNotifyDpc`` /
  ``klog::record``, uses ``DisplayEngine``, uses VSync helpers).

And, across ``kernel-wddm/src/dxgk.rs`` and
``src/nvidia/src/rmapi/mod.rs``, every occurrence of
``DxgkCbNotifyInterrupt``, ``DxgkCbNotifyDpc``, ``VSync``,
``ControlInterrupt``, ``FlipCaps``, ``PresentationCaps``,
``MaxQueuedFlipOnVSync``, ``SupportPerEngineTdr``, and
``WDDMVersion`` with exact ``file:line`` and the line's expression
text (CamelCase and snake_case spellings both matched).

Also summarises the VSync/interrupt callback surface: actual
``dxgk_cb_notify_interrupt`` / ``dxgk_cb_notify_dpc`` call sites
(field declarations, ``None`` initializers, and ``offset_of!``
proofs excluded) and ``kmdod::vsync::control_type`` timer-fallback
sites.

Evidence tag: ``[A]`` static mechanical audit only — not runtime
``[V]``/``[H]`` verification of display behavior.

Usage:
    python3 tools/audit_display_ddis.py [--json] [--markdown <path>]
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
DEFAULT_DXGK_REL = "kernel-wddm/src/dxgk.rs"
DEFAULT_RMAPI_REL = "src/nvidia/src/rmapi/mod.rs"
DEFAULT_DXGK = REPO_ROOT / DEFAULT_DXGK_REL
DEFAULT_RMAPI = REPO_ROOT / DEFAULT_RMAPI_REL

sys.path.insert(0, str(Path(__file__).resolve().parent))

from source_pin_registry import load_registry  # noqa: E402

DISPLAY_SLOT_KEYWORDS = (
    "vid_pn",
    "vidpn",
    "scan_line",
    "control_interrupt",
    "present",
    "system_display",
    "set_target",
    "display_detect",
    "child_",
    "pointer",
    "palette",
    "timings_from",
)
EXPLICIT_DISPLAY_SLOTS = {
    "dxgk_ddi_render",
    "dxgk_ddi_exchange_pre_start_info",
    "dxgk_ddi_query_connection_change",
    "dxgk_ddi_stop_device_and_release_post_display_ownership",
    "dxgk_ddi_recommend_monitor_modes",
    "dxgk_ddi_update_monitor_link_info",
}

TERM_PATTERNS = {
    "DxgkCbNotifyInterrupt": re.compile(r"DxgkCbNotifyInterrupt|dxgk_cb_notify_interrupt"),
    "DxgkCbNotifyDpc": re.compile(r"DxgkCbNotifyDpc|dxgk_cb_notify_dpc"),
    "VSync": re.compile(r"vsync", re.IGNORECASE),
    "ControlInterrupt": re.compile(r"control_?interrupt", re.IGNORECASE),
    "FlipCaps": re.compile(r"flip_?caps", re.IGNORECASE),
    "PresentationCaps": re.compile(r"presentation_?caps", re.IGNORECASE),
    "MaxQueuedFlipOnVSync": re.compile(r"max_?queued_?flip_?on_?vsync", re.IGNORECASE),
    "SupportPerEngineTdr": re.compile(r"support_?per_?engine_?tdr", re.IGNORECASE),
    "WDDMVersion": re.compile(r"wddm_?version", re.IGNORECASE),
}

FIELD_RE = re.compile(r"^\s*pub\s+(dxgk_ddi_[a-z0-9_]+)\s*:")
WIRING_RE = re.compile(
    r"\btable\.(dxgk_ddi_[a-z0-9_]+)\s*=\s*Some\(\s*(dxgk_ddi_[a-z0-9_]+)\s*\)",
    re.DOTALL,
)
OFFSET_ASSERT_RE = re.compile(
    r"offset_of!\(\s*DriverInitializationData,\s*(dxgk_ddi_[a-z0-9_]+)\s*\)\s*==\s*(0x[0-9a-fA-F]+)",
    re.DOTALL,
)
OFFSET_COMMENT_RE = re.compile(r"\+0x([0-9a-fA-F]+)")
VSYNC_TIMER_RE = re.compile(r"kmdod::vsync::control_type")


# ---------------------------------------------------------------------------
# Source scanning helpers (comment/string-aware brace matching)
# ---------------------------------------------------------------------------

def _line_starts(text: str) -> List[int]:
    starts = [0]
    for idx, ch in enumerate(text):
        if ch == "\n":
            starts.append(idx + 1)
    return starts


def _line_of(starts: Sequence[int], offset: int) -> int:
    return bisect.bisect_right(starts, offset)


def _skip_string(text: str, quote_idx: int) -> int:
    i = quote_idx + 1
    n = len(text)
    while i < n:
        if text[i] == "\\":
            i += 2
            continue
        if text[i] == '"':
            return i + 1
        i += 1
    return n


def _raw_string_at(text: str, i: int) -> Optional[int]:
    if text[i] != "r":
        return None
    j = i + 1
    hashes = 0
    while j < len(text) and text[j] == "#":
        hashes += 1
        j += 1
    if j >= len(text) or text[j] != '"':
        return None
    terminator = '"' + "#" * hashes
    end = text.find(terminator, j + 1)
    return len(text) if end == -1 else end + len(terminator)


def _find_close_brace(text: str, open_idx: int) -> int:
    depth = 0
    block_depth = 0
    i = open_idx
    n = len(text)
    while i < n:
        if block_depth:
            if text.startswith("/*", i):
                block_depth += 1
                i += 2
                continue
            if text.startswith("*/", i):
                block_depth -= 1
                i += 2
                continue
            i += 1
            continue
        if text.startswith("//", i):
            nl = text.find("\n", i)
            i = n if nl == -1 else nl
            continue
        if text.startswith("/*", i):
            block_depth = 1
            i += 2
            continue
        raw_end = _raw_string_at(text, i)
        if raw_end is not None:
            i = raw_end
            continue
        if text[i] == '"':
            i = _skip_string(text, i)
            continue
        if text[i] == "{":
            depth += 1
        elif text[i] == "}":
            depth -= 1
            if depth == 0:
                return i
        i += 1
    return -1


def strip_comments(text: str) -> str:
    """Blank // and /* */ comments, preserving newlines/strings."""
    out = list(text)
    i = 0
    n = len(text)
    while i < n:
        if text.startswith("//", i):
            j = i
            while j < n and text[j] != "\n":
                out[j] = " "
                j += 1
            i = j
            continue
        if text.startswith("/*", i):
            depth = 1
            j = i + 2
            out[i] = out[i + 1] = " "
            while j < n and depth:
                if text.startswith("/*", j):
                    out[j] = out[j + 1] = " "
                    depth += 1
                    j += 2
                    continue
                if text.startswith("*/", j):
                    out[j] = out[j + 1] = " "
                    depth -= 1
                    j += 2
                    continue
                if text[j] != "\n":
                    out[j] = " "
                j += 1
            i = j
            continue
        raw_end = _raw_string_at(text, i)
        if raw_end is not None:
            i = raw_end
            continue
        if text[i] == '"':
            i = _skip_string(text, i)
            continue
        i += 1
    return "".join(out)


def get_function_body(text: str, name: str) -> Tuple[Optional[int], str]:
    """(definition line, body text) for `fn <name>(...)`, first match."""
    starts = _line_starts(text)
    match = re.search(rf"\bfn\s+{re.escape(name)}\s*\(", text)
    if not match:
        return None, ""
    open_idx = text.find("{", match.end())
    if open_idx == -1:
        return _line_of(starts, match.start()), ""
    close_idx = _find_close_brace(text, open_idx)
    if close_idx == -1:
        return _line_of(starts, match.start()), ""
    return _line_of(starts, match.start()), text[open_idx + 1 : close_idx]


def body_flags(body: str) -> Dict[str, bool]:
    code = strip_comments(body)
    return {
        "calls_dxgk_cb_notify_interrupt": "dxgk_cb_notify_interrupt" in code,
        "calls_dxgk_cb_notify_dpc": "dxgk_cb_notify_dpc" in code,
        "calls_klog_record": bool(re.search(r"\bklog::record\b", code)),
        "uses_display_engine": bool(re.search(r"\.display\b|DisplayEngine", code)),
        "uses_vsync": bool(re.search(r"vsync", code, re.IGNORECASE)),
    }


# ---------------------------------------------------------------------------
# Slot extraction
# ---------------------------------------------------------------------------

def is_display_slot(slot_name: str) -> bool:
    return slot_name in EXPLICIT_DISPLAY_SLOTS or any(
        keyword in slot_name for keyword in DISPLAY_SLOT_KEYWORDS
    )


def extract_slots(text: str, source_name: str = "dxgk.rs") -> List[Dict[str, object]]:
    """Display DDI slots declared in DriverInitializationData."""
    starts = _line_starts(text)
    struct_match = re.search(r"pub\s+struct\s+DriverInitializationData\b", text)
    if not struct_match:
        return []
    open_idx = text.find("{", struct_match.end())
    if open_idx == -1:
        return []
    close_idx = _find_close_brace(text, open_idx)
    if close_idx == -1:
        return []

    assert_offsets = {
        name: value.lower()
        for name, value in OFFSET_ASSERT_RE.findall(text)
    }
    wiring: Dict[str, Tuple[str, int]] = {}
    for match in WIRING_RE.finditer(text):
        wiring[match.group(1)] = (match.group(2), _line_of(starts, match.start()))

    struct_lines = text.splitlines()[ _line_of(starts, open_idx) - 1 : _line_of(starts, close_idx) ]
    struct_first_line = _line_of(starts, open_idx)
    slots: List[Dict[str, object]] = []
    for relative_idx, line in enumerate(struct_lines):
        field_match = FIELD_RE.match(line)
        if not field_match:
            continue
        slot_name = field_match.group(1)
        if not is_display_slot(slot_name):
            continue
        field_line = struct_first_line + relative_idx
        offset = assert_offsets.get(slot_name)
        if offset is None:
            # Look back through the contiguous doc-comment block (up
            # to 6 lines) for a `+0x...` offset.
            for back in range(1, 7):
                prev_idx = relative_idx - back
                if prev_idx < 0:
                    break
                prev = struct_lines[prev_idx]
                comment_match = OFFSET_COMMENT_RE.search(prev)
                if comment_match:
                    offset = "0x" + comment_match.group(1).lower()
                    break
                if not prev.strip().startswith("///"):
                    break
        assigned, wiring_line = wiring.get(slot_name, (None, None))
        function_line, body = (
            get_function_body(text, assigned) if assigned else (None, "")
        )
        slots.append(
            {
                "slot": slot_name,
                "offset": offset,
                "file": source_name,
                "field_line": field_line,
                "wired": assigned is not None,
                "assigned_function": assigned,
                "wiring_line": wiring_line,
                "function_line": function_line,
                "flags": body_flags(body) if assigned else body_flags(""),
            }
        )

    def sort_key(slot: Dict[str, object]):
        offset = slot["offset"]
        return (0, int(offset, 16)) if offset else (1, slot["field_line"])

    slots.sort(key=sort_key)
    return slots


# ---------------------------------------------------------------------------
# Term occurrences and callback call sites
# ---------------------------------------------------------------------------

def extract_occurrences_from_text(text: str, source_name: str) -> List[Dict[str, object]]:
    occurrences: List[Dict[str, object]] = []
    for lineno, line in enumerate(text.splitlines(), start=1):
        stripped = line.strip()
        for term, pattern in TERM_PATTERNS.items():
            if pattern.search(line):
                expression = stripped
                if len(expression) > 240:
                    expression = expression[:237] + "..."
                occurrences.append(
                    {
                        "term": term,
                        "file": source_name,
                        "line": lineno,
                        "expression": expression,
                        "comment_only": stripped.startswith("//"),
                    }
                )
    return occurrences


def find_callback_call_sites(text: str, source_name: str, field_name: str) -> List[Dict[str, object]]:
    """Executable uses of a DxgkInterface callback field.

    Excludes the field declaration, `offset_of!` proofs, and the
    `None` initializer in `DxgkInterface::empty`.
    """
    sites: List[Dict[str, object]] = []
    field_re = re.compile(rf"\b{re.escape(field_name)}\b")
    for lineno, line in enumerate(text.splitlines(), start=1):
        if not field_re.search(line):
            continue
        if "offset_of!" in line:
            continue
        if re.search(rf"\bpub\s+{re.escape(field_name)}\b", line):
            continue
        if re.search(rf"\b{re.escape(field_name)}\s*:\s*None\b", line):
            continue
        code_part = line.split("//", 1)[0]
        if not field_re.search(code_part):
            continue
        sites.append(
            {"file": source_name, "line": lineno, "expression": line.strip()}
        )
    return sites


def find_vsync_timer_sites(text: str, source_name: str) -> List[Dict[str, object]]:
    sites = []
    for lineno, line in enumerate(text.splitlines(), start=1):
        if VSYNC_TIMER_RE.search(line):
            sites.append(
                {"file": source_name, "line": lineno, "expression": line.strip()}
            )
    return sites


# ---------------------------------------------------------------------------
# Report assembly / rendering
# ---------------------------------------------------------------------------

def _display_path(path: Path, root: Optional[Path]) -> str:
    try:
        return Path(path).resolve().relative_to(Path(root).resolve()).as_posix()
    except (ValueError, TypeError):
        return str(path)


def build_report(
    dxgk_path: Optional[Path] = None,
    rmapi_path: Optional[Path] = None,
    repo_root: Optional[Path] = None,
) -> Dict[str, object]:
    root = Path(repo_root) if repo_root is not None else REPO_ROOT
    registry = load_registry(root)
    if dxgk_path is None:
        dxgk_display = DEFAULT_DXGK_REL
        dxgk_text = registry.read_logical_source(root, DEFAULT_DXGK_REL)
    else:
        dxgk_path = Path(dxgk_path)
        dxgk_display = _display_path(dxgk_path, root)
        dxgk_text = dxgk_path.read_text(encoding="utf-8-sig", errors="replace")
    if rmapi_path is None:
        rmapi_display = DEFAULT_RMAPI_REL
        rmapi_text = registry.read_logical_source(root, DEFAULT_RMAPI_REL)
    else:
        rmapi_path = Path(rmapi_path)
        rmapi_display = _display_path(rmapi_path, root)
        rmapi_text = rmapi_path.read_text(encoding="utf-8-sig", errors="replace")

    slots = extract_slots(dxgk_text, source_name=dxgk_display)
    occurrences = extract_occurrences_from_text(dxgk_text, dxgk_display)
    occurrences += extract_occurrences_from_text(rmapi_text, rmapi_display)
    occurrences.sort(key=lambda o: (o["file"], o["line"], o["term"]))

    counts: Dict[str, Dict[str, int]] = {}
    for term in TERM_PATTERNS:
        dxgk_n = sum(1 for o in occurrences if o["term"] == term and o["file"] == dxgk_display)
        rmapi_n = sum(1 for o in occurrences if o["term"] == term and o["file"] == rmapi_display)
        counts[term] = {"dxgk": dxgk_n, "rmapi": rmapi_n, "total": dxgk_n + rmapi_n}

    notify_interrupt_sites = find_callback_call_sites(
        dxgk_text, dxgk_display, "dxgk_cb_notify_interrupt"
    )
    notify_dpc_sites = find_callback_call_sites(
        dxgk_text, dxgk_display, "dxgk_cb_notify_dpc"
    )
    vsync_timer_sites = find_vsync_timer_sites(dxgk_text, dxgk_display)

    wired = sum(1 for s in slots if s["wired"])
    return {
        "tool": "tools/audit_display_ddis.py",
        "evidence": "[A] static mechanical audit (not runtime [V]/[H] verification)",
        "sources": {"dxgk": dxgk_display, "rmapi": rmapi_display},
        "slots": slots,
        "slot_summary": {
            "total": len(slots),
            "wired": wired,
            "null": len(slots) - wired,
        },
        "occurrences": occurrences,
        "occurrence_counts": counts,
        "vsync_callbacks": {
            "notify_interrupt_call_sites": notify_interrupt_sites,
            "notify_interrupt_call_count": len(notify_interrupt_sites),
            "notify_dpc_call_sites": notify_dpc_sites,
            "notify_dpc_call_count": len(notify_dpc_sites),
            "vsync_timer_fallback_sites": vsync_timer_sites,
            "vsync_timer_fallback_count": len(vsync_timer_sites),
        },
    }


def _yes_no(value: bool) -> str:
    return "yes" if value else "no"


def _fmt_sites(sites: Sequence[Dict[str, object]]) -> str:
    if not sites:
        return "none"
    return ", ".join(f"`{s['file']}:{s['line']}`" for s in sites)


def render_markdown(report: Dict[str, object]) -> str:
    slots = report["slots"]
    summary = report["slot_summary"]
    counts = report["occurrence_counts"]
    callbacks = report["vsync_callbacks"]
    lines: List[str] = []
    lines.append("# Display DDI Audit (VidPn / Present / VSync / Caps)")
    lines.append("")
    lines.append(
        "Machine-generated by `tools/audit_display_ddis.py` from static "
        "source scanning. Evidence tag: `[A]` (static mechanical audit) — "
        "not runtime `[V]` or bare-metal `[H]` verification."
    )
    lines.append("")
    lines.append("## Summary")
    lines.append("")
    lines.append(
        f"- Display/VidPn/Present/Interrupt slots declared: {summary['total']} "
        f"(wired={summary['wired']}, null={summary['null']})"
    )
    lines.append(
        f"- `DxgkCbNotifyInterrupt` call sites: "
        f"{callbacks['notify_interrupt_call_count']} "
        f"({_fmt_sites(callbacks['notify_interrupt_call_sites'])})"
    )
    lines.append(
        f"- `DxgkCbNotifyDpc` call sites: "
        f"{callbacks['notify_dpc_call_count']} "
        f"({_fmt_sites(callbacks['notify_dpc_call_sites'])})"
    )
    lines.append(
        f"- VSync timer-fallback sites (`kmdod::vsync::control_type`): "
        f"{callbacks['vsync_timer_fallback_count']} "
        f"({_fmt_sites(callbacks['vsync_timer_fallback_sites'])})"
    )
    for term in TERM_PATTERNS:
        c = counts[term]
        lines.append(
            f"- Occurrences `{term}`: total={c['total']} "
            f"dxgk.rs={c['dxgk']} rmapi/mod.rs={c['rmapi']}"
        )
    absent = [t for t in TERM_PATTERNS if counts[t]["total"] == 0]
    if absent:
        lines.append(
            "- Terms with zero mechanical occurrences in either file: "
            + ", ".join(f"`{t}`" for t in absent)
        )
    lines.append("")
    lines.append("## Display DDI Slots")
    lines.append("")
    lines.append(
        "| Slot | Offset | Wired | Assigned function | Function location | "
        "NotifyInterrupt | NotifyDpc | klog | DisplayEngine | VSync |"
    )
    lines.append("|---|---|---|---|---|---|---|---|---|---|---|")
    for slot in slots:
        flags = slot["flags"]
        assigned = f"`{slot['assigned_function']}`" if slot["assigned_function"] else "— (null)"
        location = (
            f"`{slot['file']}:{slot['function_line']}`"
            if slot["function_line"]
            else f"field `{slot['file']}:{slot['field_line']}`"
        )
        lines.append(
            f"| `{slot['slot']}` | {slot['offset'] or '—'} | "
            f"{'wired' if slot['wired'] else 'null'} | {assigned} | {location} | "
            f"{_yes_no(flags['calls_dxgk_cb_notify_interrupt'])} | "
            f"{_yes_no(flags['calls_dxgk_cb_notify_dpc'])} | "
            f"{_yes_no(flags['calls_klog_record'])} | "
            f"{_yes_no(flags['uses_display_engine'])} | "
            f"{_yes_no(flags['uses_vsync'])} |"
        )
    lines.append("")
    lines.append("## Term Occurrences")
    lines.append("")
    lines.append("| Term | Location | Expression |")
    lines.append("|---|---|---|")
    for occ in report["occurrences"]:
        expr = str(occ["expression"]).replace("|", "\\|")
        lines.append(f"| `{occ['term']}` | `{occ['file']}:{occ['line']}` | `{expr}` |")
    lines.append("")
    return "\n".join(lines)


def _print_text_summary(report: Dict[str, object]) -> None:
    summary = report["slot_summary"]
    callbacks = report["vsync_callbacks"]
    print(
        f"Display slots: total={summary['total']} wired={summary['wired']} "
        f"null={summary['null']}"
    )
    print(
        f"DxgkCbNotifyInterrupt call sites: {callbacks['notify_interrupt_call_count']} "
        f"{_fmt_sites(callbacks['notify_interrupt_call_sites'])}"
    )
    print(
        f"DxgkCbNotifyDpc call sites: {callbacks['notify_dpc_call_count']} "
        f"{_fmt_sites(callbacks['notify_dpc_call_sites'])}"
    )
    print(
        f"VSync timer-fallback sites: {callbacks['vsync_timer_fallback_count']} "
        f"{_fmt_sites(callbacks['vsync_timer_fallback_sites'])}"
    )
    for term, c in report["occurrence_counts"].items():
        print(f"Occurrences {term}: total={c['total']} dxgk={c['dxgk']} rmapi={c['rmapi']}")


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Audit display/VidPn/Present/VSync DDIs and driver caps."
    )
    parser.add_argument("--json", action="store_true", help="print JSON report")
    parser.add_argument("--markdown", metavar="PATH", default=None,
                        help="write markdown report")
    parser.add_argument("--dxgk", default=None, help="dxgk.rs path override")
    parser.add_argument("--rmapi", default=None, help="rmapi/mod.rs path override")
    args = parser.parse_args(argv)

    try:
        report = build_report(
            dxgk_path=Path(args.dxgk) if args.dxgk else None,
            rmapi_path=Path(args.rmapi) if args.rmapi else None,
        )
    except OSError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2

    if args.markdown:
        out = Path(args.markdown)
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(render_markdown(report), encoding="utf-8")

    if args.json:
        print(json.dumps(report, indent=2))
    elif not args.markdown:
        _print_text_summary(report)
    else:
        print(f"wrote {args.markdown}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
