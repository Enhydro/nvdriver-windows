#!/usr/bin/env python3
"""Automated WDDM DDI stub and PCI ID parity auditor.

Mechanically extracts, from the working tree:

- Every ``fn dxgk_ddi_*`` handler in ``kernel-wddm/src/dxgk.rs`` with
  its exact 1-based line number, interior body line count, and a
  heuristic classification:

  - ``trivial_noop``: returns ``SUCCESS`` / ``()`` with no meaningful
    state/MMIO/GSP work, or only a null check / zero-fill.
  - ``not_supported``: returns ``NOT_SUPPORTED`` with no substantive
    work.
  - ``logging_or_partial``: only logs (``klog::record`` /
    ``klog::record_u64x2`` / ``ddi_count``), returns a stub value, or
    carries a TODO/FIXME.
  - ``implemented``: substantive logic, state lock, MMIO, GSP/RM, or
    WDDM state handling (including delegation to a real helper such
    as ``kmdod::vidpn::*`` or ``dxgk_ddi_stop_device``).

  Classification precedence (first match wins): ``not_supported``
  (no strong signal) -> ``implemented`` (any strong signal) ->
  ``logging_or_partial`` (klog / ddi_count / TODO / FIXME) ->
  ``trivial_noop``. Every handler records the signals that fired so
  the heuristic stays auditable. This is static evidence ``[A]``;
  it is not runtime ``[V]``/``[H]`` verification.

- PCI device-ID parity between ``PCI\\VEN_10DE&DEV_xxxx`` entries in
  ``packaging/inf/nvdriver_wddm.inf`` and device IDs declared under
  ``src/nvidia/src/`` (product-table ``p(0xXXXX, ...)`` constructors,
  structured ``pci_device_id: 0xXXXX`` fields, and
  ``(0xXXXX << 16) | 0x10DE`` / ``0xXXXX_10DE`` vendor-device
  composites), reporting the matched count, IDs declared in
  ``src/nvidia`` but missing from the INF, and IDs in the INF with no
  ``src/nvidia`` declaration.

Usage:
    python3 tools/audit_wddm_stubs.py [--json] [--markdown <path>]

``--markdown`` writes the ``[A]`` inventory report; ``--json`` prints
the machine-readable report to stdout. Standard library only.
"""

from __future__ import annotations

import argparse
import bisect
import json
import re
import sys
from pathlib import Path
from typing import Dict, Iterable, List, Optional, Sequence, Set, Tuple

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_DXGK_REL = "kernel-wddm/src/dxgk.rs"
DEFAULT_DXGK = REPO_ROOT / DEFAULT_DXGK_REL
DEFAULT_INF = REPO_ROOT / "packaging" / "inf" / "nvdriver_wddm.inf"
DEFAULT_SRC_ROOT = REPO_ROOT / "src" / "nvidia" / "src"

sys.path.insert(0, str(Path(__file__).resolve().parent))

from source_pin_registry import load_registry  # noqa: E402

CLASSIFICATIONS = ("trivial_noop", "not_supported", "logging_or_partial", "implemented")

FN_RE = re.compile(r"\bfn\s+(dxgk_ddi_[a-z0-9_]+)\s*\(")

# Signal name -> regex searched in the comment-stripped body code.
# TODO/FIXME is searched in the raw body (comments included).
SIGNAL_PATTERNS = {
    "not_supported_return": r"\bNOT_SUPPORTED\b",
    "klog": r"\bklog::",
    "ddi_count": r"\bddi_count\s*\(",
    "state_lock": r"state_lock|lock_raise_to_dpc|lock_at_dpc|GspLockGuard",
    "wddm_state": r"\bwddm_state\s*\.",
    "display_engine": r"\.display\b|flip_primary|control_vsync|set_visibility",
    "gsp_rm": r"gsp_session|GspRuntimeSession|\brm_server\b|dispatch_escape",
    "mmio": r"\.read32\s*\(|\.write32\s*\(|bar0_map\.(?:read|write)|MmioAccess",
    "alloc_free": r"ExAllocatePool2|ExFreePoolWithTag",
    "delegation": (
        r"kmdod::[a-z_]+(?:::[a-z_]+)+\s*\("
        r"|advance_dma_nop\s*\(|notify_dma_completed_sync\s*\("
        r"|stop_hw_completion_poller\s*\(|dxgk_ddi_stop_device\s*\("
    ),
    "hw_exec": r"hw_exec|HwExecManager",
    "adapter_lifecycle": (
        r"clear_active_adapter_ctx|set_active_adapter_ctx"
        r"|destroy_admin_device|ensure_admin_device_created"
        r"|\.adapter\.(?:stop|remove|start)\s*\("
    ),
    "volatile_mmio": r"write_volatile|read_volatile",
    "fill_helpers": r"\bfill_[a-z_]+\s*\(",
    "fence_tracking": r"\.fences\.|last_completed_fence|notified_fence|submitted_fence",
    "output_writes": r"write_unaligned",
}
# Field assignments with a non-zero RHS, e.g. `arg.width = w.width;`
# counted separately in detect_signals(); at least three such
# assignments inside one body count as substantive output filling
# (a single `= 0` zero-fill stub does not).
OUTPUT_ASSIGN_RE = re.compile(r"\.[A-Za-z_][A-Za-z0-9_]*\s*=\s*([^;]+);")
ZERO_LITERAL_RE = re.compile(r"^(?:0+|0u32|0u8|0usize|false)\Z", re.IGNORECASE)
SIGNAL_RES = {name: re.compile(pat) for name, pat in SIGNAL_PATTERNS.items()}
STRONG_SIGNALS = {
    "state_lock",
    "wddm_state",
    "display_engine",
    "gsp_rm",
    "mmio",
    "alloc_free",
    "delegation",
    "hw_exec",
    "adapter_lifecycle",
    "volatile_mmio",
    "fill_helpers",
    "fence_tracking",
    "output_writes",
    "output_assignments",
}
TODO_RE = re.compile(r"\b(?:TODO|FIXME)\b")

INF_DEVICE_RE = re.compile(r"PCI\\VEN_10DE&DEV_([0-9A-Fa-f]{4})", re.IGNORECASE)
SRC_PRODUCT_RE = re.compile(r"\bp\(\s*(0x[0-9a-fA-F]{1,4})\s*,")
SRC_FIELD_RE = re.compile(r"\bpci_device_id\s*:\s*(0x[0-9a-fA-F]{4})\b")
SRC_COMPOSITE_RE = re.compile(
    r"\(\s*(0x[0-9a-fA-F]{4})\s*<<\s*16\s*\)\s*\|\s*0x10de\b"
    r"|\b0x([0-9a-fA-F]{4})_10de\b",
    re.IGNORECASE,
)


# ---------------------------------------------------------------------------
# Rust source scanning helpers
# ---------------------------------------------------------------------------

def _line_starts(text: str) -> List[int]:
    starts = [0]
    for idx, ch in enumerate(text):
        if ch == "\n":
            starts.append(idx + 1)
    return starts


def _line_of(starts: Sequence[int], offset: int) -> int:
    """1-based line number for a character offset."""
    return bisect.bisect_right(starts, offset)


def _find_open_brace(text: str, start: int) -> int:
    """Index of the first '{' at/after *start*, skipping comments/strings."""
    i = start
    n = len(text)
    while i < n:
        if text.startswith("//", i):
            nl = text.find("\n", i)
            i = n if nl == -1 else nl
            continue
        if text.startswith("/*", i):
            end = text.find("*/", i + 2)
            i = n if end == -1 else end + 2
            continue
        if text[i] == '"':
            i = _skip_string(text, i)
            continue
        if text[i] == "{":
            return i
        i += 1
    return -1


def _skip_string(text: str, quote_idx: int) -> int:
    """Index just past the string literal starting at the '"' at quote_idx."""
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


def _raw_string_at(text: str, i: int) -> Optional[Tuple[int, int]]:
    """If a raw string starts at *i*, return (content_start, index past end)."""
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
    if end == -1:
        return len(text), len(text)
    return j + 1, end + len(terminator)


def _find_close_brace(text: str, open_idx: int) -> int:
    """Index of the '}' matching the '{' at open_idx (comments/strings aware)."""
    depth = 0
    i = open_idx
    n = len(text)
    block_comment_depth = 0
    while i < n:
        if block_comment_depth:
            if text.startswith("/*", i):
                block_comment_depth += 1
                i += 2
                continue
            if text.startswith("*/", i):
                block_comment_depth -= 1
                i += 2
                continue
            i += 1
            continue
        if text.startswith("//", i):
            nl = text.find("\n", i)
            i = n if nl == -1 else nl
            continue
        if text.startswith("/*", i):
            block_comment_depth = 1
            i += 2
            continue
        raw = _raw_string_at(text, i)
        if raw is not None:
            i = raw[1]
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
    """Remove // and /* */ comments (chars replaced by spaces, except newlines)."""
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
        raw = _raw_string_at(text, i)
        if raw is not None:
            i = raw[1]
            continue
        if text[i] == '"':
            i = _skip_string(text, i)
            continue
        i += 1
    return "".join(out)


def detect_signals(body: str) -> List[str]:
    """Signal names firing in *body* (raw text between braces)."""
    code = strip_comments(body)
    signals = [name for name, rx in SIGNAL_RES.items() if rx.search(code)]
    if TODO_RE.search(body):
        signals.append("todo_fixme")
    nonzero_assignments = sum(
        1
        for match in OUTPUT_ASSIGN_RE.finditer(code)
        if not ZERO_LITERAL_RE.match(match.group(1).strip())
        and "==" not in match.group(0).split("=", 1)[0]
    )
    if nonzero_assignments >= 3:
        signals.append("output_assignments")
    # Stable, definition-order output (output_assignments is counted,
    # not pattern-based, so it sorts after the regex signals).
    order = list(SIGNAL_PATTERNS) + ["output_assignments", "todo_fixme"]
    return [s for s in order if s in signals]


def classify_body(body: str) -> Tuple[str, List[str]]:
    """Classify one handler body. Returns (classification, signals)."""
    signals = detect_signals(body)
    signal_set = set(signals)
    has_strong = bool(signal_set & STRONG_SIGNALS)
    if "not_supported_return" in signal_set and not has_strong:
        return "not_supported", signals
    if has_strong:
        return "implemented", signals
    if signal_set & {"klog", "ddi_count", "todo_fixme"}:
        return "logging_or_partial", signals
    return "trivial_noop", signals


def extract_ddi_handlers(text: str, source_name: str = "dxgk.rs") -> List[Dict[str, object]]:
    """Extract every ``fn dxgk_ddi_*`` with line span and classification."""
    starts = _line_starts(text)
    handlers: List[Dict[str, object]] = []
    for match in FN_RE.finditer(text):
        name = match.group(1)
        open_idx = _find_open_brace(text, match.end())
        if open_idx == -1:
            continue
        close_idx = _find_close_brace(text, open_idx)
        if close_idx == -1:
            continue
        fn_line = _line_of(starts, match.start())
        open_line = _line_of(starts, open_idx)
        close_line = _line_of(starts, close_idx)
        body = text[open_idx + 1 : close_idx]
        classification, signals = classify_body(body)
        handlers.append(
            {
                "name": name,
                "file": source_name,
                "line": fn_line,
                "end_line": close_line,
                "body_line_count": max(0, close_line - open_line - 1),
                "classification": classification,
                "signals": signals,
            }
        )
    handlers.sort(key=lambda h: h["line"])
    return handlers


# ---------------------------------------------------------------------------
# PCI device-ID extraction and parity
# ---------------------------------------------------------------------------

def normalize_device_id(value: str) -> str:
    """Normalise '0x2b85', '2B85' or 'DEV_2b85' to 'DEV_2B85'."""
    text = value.strip().upper()
    if text.startswith("DEV_"):
        text = text[4:]
    if text.startswith("0X"):
        text = text[2:]
    return "DEV_" + text.zfill(4)[-4:]


def extract_inf_device_ids(text: str) -> List[Dict[str, object]]:
    """Every PCI\\VEN_10DE&DEV_xxxx occurrence in INF text, with line."""
    found: List[Dict[str, object]] = []
    for lineno, line in enumerate(text.splitlines(), start=1):
        for match in INF_DEVICE_RE.finditer(line):
            found.append(
                {"device_id": normalize_device_id(match.group(1)), "line": lineno}
            )
    return found


def extract_src_device_ids_from_text(
    text: str, source_name: str = "synthetic.rs"
) -> Dict[str, Dict[str, object]]:
    """Declared device IDs in one Rust source text (first occurrence wins)."""
    starts = _line_starts(text)
    found: Dict[str, Dict[str, object]] = {}

    def record(raw_value: str, offset: int) -> None:
        device_id = normalize_device_id(raw_value)
        if device_id not in found:
            found[device_id] = {
                "device_id": device_id,
                "file": source_name,
                "line": _line_of(starts, offset),
            }

    for rx in (SRC_PRODUCT_RE, SRC_FIELD_RE):
        for match in rx.finditer(text):
            record(match.group(1), match.start(1))
    for match in SRC_COMPOSITE_RE.finditer(text):
        raw = match.group(1) or match.group(2)
        if raw:
            record(raw, match.start())
    return found


def extract_src_device_ids(src_root: Path) -> Dict[str, Dict[str, object]]:
    """Declared device IDs under *src_root* (recursive ``.rs`` scan)."""
    merged: Dict[str, Dict[str, object]] = {}
    for path in sorted(Path(src_root).rglob("*.rs")):
        text = path.read_text(encoding="utf-8-sig", errors="replace")
        for device_id, record in extract_src_device_ids_from_text(
            text, source_name=str(path)
        ).items():
            merged.setdefault(device_id, record)
    return merged


def compare_device_ids(
    inf_ids: Iterable[str], src_ids: Iterable[str]
) -> Dict[str, object]:
    """Set-compare INF vs src/nvidia device ID collections."""
    inf_set = {normalize_device_id(x) for x in inf_ids}
    src_set = {normalize_device_id(x) for x in src_ids}
    matched = sorted(inf_set & src_set)
    return {
        "inf_count": len(inf_set),
        "src_count": len(src_set),
        "matched_count": len(matched),
        "matched": matched,
        "in_inf_not_in_src": sorted(inf_set - src_set),
        "in_src_not_in_inf": sorted(src_set - inf_set),
    }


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
    inf_path: Optional[Path] = None,
    src_root: Optional[Path] = None,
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
    inf_path = Path(inf_path) if inf_path is not None else DEFAULT_INF
    src_root = Path(src_root) if src_root is not None else DEFAULT_SRC_ROOT

    inf_text = inf_path.read_text(encoding="utf-8-sig", errors="replace")

    inf_display = _display_path(inf_path, root)
    handlers = extract_ddi_handlers(dxgk_text, source_name=dxgk_display)
    by_classification = {name: 0 for name in CLASSIFICATIONS}
    for handler in handlers:
        by_classification[handler["classification"]] += 1

    inf_occurrences = extract_inf_device_ids(inf_text)
    inf_records: Dict[str, Dict[str, object]] = {}
    for occ in inf_occurrences:
        inf_records.setdefault(
            occ["device_id"],
            {"device_id": occ["device_id"], "file": inf_display, "line": occ["line"]},
        )
    src_records = extract_src_device_ids(src_root)
    src_display: Dict[str, Dict[str, object]] = {}
    for device_id, record in src_records.items():
        src_display[device_id] = {
            "device_id": device_id,
            "file": _display_path(Path(record["file"]), root),
            "line": record["line"],
        }
    comparison = compare_device_ids(inf_records.keys(), src_display.keys())

    return {
        "tool": "tools/audit_wddm_stubs.py",
        "evidence": "[A] static heuristic audit (not runtime [V]/[H] verification)",
        "sources": {
            "dxgk": dxgk_display,
            "inf": inf_display,
            "src_root": _display_path(src_root, root),
        },
        "ddi": {
            "total": len(handlers),
            "by_classification": by_classification,
            "handlers": handlers,
        },
        "pci": {
            **comparison,
            "inf_ids": [inf_records[k] for k in sorted(inf_records)],
            "src_ids": [src_display[k] for k in sorted(src_display)],
            "src_missing_from_inf_records": [
                src_display[k] for k in comparison["in_src_not_in_inf"]
            ],
            "inf_missing_from_src_records": [
                inf_records[k] for k in comparison["in_inf_not_in_src"]
            ],
        },
    }


def _join_ids(ids: Sequence[str]) -> str:
    return ", ".join(ids) if ids else "none"


def render_markdown(report: Dict[str, object]) -> str:
    ddi = report["ddi"]
    pci = report["pci"]
    lines: List[str] = []
    lines.append("# WDDM DDI Stub Inventory")
    lines.append("")
    lines.append(
        "Machine-generated by `tools/audit_wddm_stubs.py` from static source "
        "scanning. Evidence tag: `[A]` (static analysis / heuristic "
        "classification) — not runtime `[V]` or bare-metal `[H]` verification."
    )
    lines.append("")
    lines.append("## Methodology")
    lines.append("")
    lines.append(
        "- Handlers: every `fn dxgk_ddi_*` in "
        f"`{report['sources']['dxgk']}`, located by brace matching "
        "(comment/string aware). `body_line_count` counts interior lines "
        "between the opening-brace line and the closing-brace line."
    )
    lines.append(
        "- Classification precedence: `not_supported` (returns "
        "`NOT_SUPPORTED`, no strong signal) -> `implemented` (state lock / "
        "`wddm_state` / display engine / GSP-RM / MMIO / alloc-free / "
        "helper delegation / hw-exec / adapter lifecycle / volatile or "
        "unaligned output writes / fill helpers / fence tracking / "
        ">=3 non-zero output-field assignments) -> "
        "`logging_or_partial` (`klog::` / `ddi_count` / TODO / FIXME only) "
        "-> `trivial_noop` (null check / zero-fill / constant success only)."
    )
    lines.append(
        "- PCI parity: `PCI\\VEN_10DE&DEV_xxxx` entries in "
        f"`{report['sources']['inf']}` vs device IDs declared under "
        f"`{report['sources']['src_root']}` (`p(0xXXXX, ...)` product "
        "constructors, `pci_device_id: 0xXXXX` fields, and "
        "`(0xXXXX << 16) | 0x10DE` composites)."
    )
    lines.append("")
    lines.append("## Summary")
    lines.append("")
    lines.append(f"- Total `dxgk_ddi_*` handlers: {ddi['total']}")
    for name in CLASSIFICATIONS:
        lines.append(f"- `{name}`: {ddi['by_classification'][name]}")
    lines.append(
        f"- PCI IDs in INF: {pci['inf_count']}; declared in src/nvidia: "
        f"{pci['src_count']}; matched: {pci['matched_count']}"
    )
    lines.append(
        f"- In INF but not declared in src/nvidia: "
        f"{len(pci['in_inf_not_in_src'])}"
    )
    lines.append(
        f"- Declared in src/nvidia but missing from INF: "
        f"{len(pci['in_src_not_in_inf'])}"
    )
    lines.append("")
    lines.append("## PCI Parity")
    lines.append("")
    lines.append(f"- Matched ({pci['matched_count']}): {_join_ids(pci['matched'])}")
    lines.append(
        f"- In INF, not in src/nvidia ({len(pci['in_inf_not_in_src'])}): "
        f"{_join_ids(pci['in_inf_not_in_src'])}"
    )
    lines.append(
        f"- In src/nvidia, not in INF ({len(pci['in_src_not_in_inf'])}): "
        f"{_join_ids(pci['in_src_not_in_inf'])}"
    )
    lines.append("")
    lines.append("### INF device IDs not declared in src/nvidia")
    lines.append("")
    eps = pci["inf_missing_from_src_records"]
    if eps:
        lines.append("| Device ID | Location |")
        lines.append("|---|---|")
        for rec in eps:
            lines.append(f"| `{rec['device_id']}` | `{rec['file']}:{rec['line']}` |")
    else:
        lines.append("None — every INF device ID is declared in src/nvidia.")
    lines.append("")
    lines.append("### src/nvidia device IDs missing from INF")
    lines.append("")
    missing = pci["src_missing_from_inf_records"]
    if missing:
        lines.append("| Device ID | First declared at |")
        lines.append("|---|---|")
        for rec in missing:
            lines.append(f"| `{rec['device_id']}` | `{rec['file']}:{rec['line']}` |")
    else:
        lines.append("None.")
    lines.append("")
    lines.append("## DDI Handlers")
    lines.append("")
    lines.append("| Handler | Location | Body lines | Classification |")
    lines.append("|---|---|---|---|")
    for handler in ddi["handlers"]:
        lines.append(
            f"| `{handler['name']}` | `{handler['file']}:{handler['line']}` "
            f"| {handler['body_line_count']} | `{handler['classification']}` |"
        )
    lines.append("")
    return "\n".join(lines)


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="WDDM DDI stub and PCI ID parity auditor."
    )
    parser.add_argument("--json", action="store_true", help="print JSON report")
    parser.add_argument(
        "--markdown", metavar="PATH", default=None, help="write markdown report"
    )
    parser.add_argument("--dxgk", default=None, help="dxgk.rs path override")
    parser.add_argument("--inf", default=None, help="INF path override")
    parser.add_argument(
        "--src-root", default=None, help="src/nvidia/src directory override"
    )
    args = parser.parse_args(argv)

    try:
        report = build_report(
            dxgk_path=Path(args.dxgk) if args.dxgk else None,
            inf_path=Path(args.inf) if args.inf else None,
            src_root=Path(args.src_root) if args.src_root else None,
        )
    except OSError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2

    if args.markdown:
        out_path = Path(args.markdown)
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(render_markdown(report), encoding="utf-8")

    if args.json:
        print(json.dumps(report, indent=2))
    elif not args.markdown:
        ddi = report["ddi"]
        pci = report["pci"]
        print(f"DDI handlers: {ddi['total']}")
        for name in CLASSIFICATIONS:
            print(f"  {name}: {ddi['by_classification'][name]}")
        print(
            f"PCI IDs: inf={pci['inf_count']} src={pci['src_count']} "
            f"matched={pci['matched_count']} "
            f"inf_not_in_src={len(pci['in_inf_not_in_src'])} "
            f"src_not_in_inf={len(pci['in_src_not_in_inf'])}"
        )
    else:
        print(f"wrote {args.markdown}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
