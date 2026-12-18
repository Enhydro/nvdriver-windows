#!/usr/bin/env python3
"""Raw-Mm DMA allocation and DmaAllocation inventory audit (stdlib only, read-only).

Implements Step 1 of ``docs/DMA_IOMMU_WIRING_SPEC.md``: freeze the
KMD's DMA allocation inventory as a shrink-only ratchet. Every raw
``Mm`` DMA primitive token in ``kernel-wddm/src/**`` (FFI declaration,
``use`` import, or direct call) and every ``DmaAllocation::alloc_*``
call site is a violation unless it appears in
``tools/dma_allocation_baseline.json``. Adding a new raw-``Mm`` DMA
import/use or a new wrapper allocation call site fails the audit until
the baseline is explicitly reviewed and updated.

Raw-``Mm`` DMA symbols (the HLK IOMMU-isolation import family plus
their contiguity/MDL siblings):

- contiguous allocation/free: ``MmAllocateContiguousMemory``,
  ``MmAllocateContiguousMemorySpecifyCache``,
  ``MmAllocateContiguousMemorySpecifyCacheNode``,
  ``MmAllocateContiguousNodeMemory``, ``MmFreeContiguousMemory``,
  ``MmFreeContiguousMemorySpecifyCache``;
- MDL allocation/probe/map/free: ``MmAllocatePagesForMdl``,
  ``MmAllocatePagesForMdlEx``, ``MmFreePagesFromMdl``,
  ``MmProbeAndLockPages``, ``MmUnlockPages``,
  ``MmBuildMdlForNonPagedPool``, ``MmAllocateMdlForIo``,
  ``IoAllocateMdl``, ``IoFreeMdl``, ``IoBuildPartialMdl``,
  ``MmMapLockedPages``, ``MmMapLockedPagesSpecifyCache``,
  ``MmUnmapLockedPages``;
- raw physical translation / uncached-memory siblings:
  ``MmGetPhysicalAddress``, ``MmAllocateNonCachedMemory``,
  ``MmFreeNonCachedMemory``.

Function bodies, imports and declarations are classified
``raw_mm_declaration`` / ``raw_mm_import`` / ``raw_mm_use``; wrapper
calls are ``dma_alloc_call``. Comments and string literals are
stripped before matching. The baseline is keyed by
``(file, fn, kind, symbol, occurrence)`` while storing the source line
for readability; occurrence ordering keeps every distinct call site
in a function tracked without making the baseline fragile to pure
line shifts.

Usage:
    python3 tools/audit_dma_allocation.py [--root <dir>] [--json]
        [--markdown <path>] [--baseline <path>]
        [--write-baseline] [--strict]

``--markdown <path>`` writes the report backing
``docs/DMA_ALLOCATION_AUDIT.md``. Exit 0 when there are no new
violations (or always when the baseline file is absent, for
WARN-only runner registration); ``--strict`` exits 1 on any new
violation or absent baseline.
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
from refactor2_logical_sources import read_text_for  # noqa: E402
from source_pin_registry import load_registry  # noqa: E402

KMD_SRC = Path("kernel-wddm/src")
DEFAULT_BASELINE = Path("tools/dma_allocation_baseline.json")

RAW_MM_DMA_SYMBOLS = (
    "MmAllocateContiguousMemory",
    "MmAllocateContiguousMemorySpecifyCache",
    "MmAllocateContiguousMemorySpecifyCacheNode",
    "MmAllocateContiguousNodeMemory",
    "MmFreeContiguousMemory",
    "MmFreeContiguousMemorySpecifyCache",
    "MmAllocatePagesForMdl",
    "MmAllocatePagesForMdlEx",
    "MmFreePagesFromMdl",
    "MmProbeAndLockPages",
    "MmUnlockPages",
    "MmBuildMdlForNonPagedPool",
    "MmAllocateMdlForIo",
    "IoAllocateMdl",
    "IoFreeMdl",
    "IoBuildPartialMdl",
    "MmMapLockedPages",
    "MmMapLockedPagesSpecifyCache",
    "MmUnmapLockedPages",
    "MmGetPhysicalAddress",
    "MmAllocateNonCachedMemory",
    "MmFreeNonCachedMemory",
)

RAW_MM_RE = re.compile(
    r"\b(" + "|".join(re.escape(s) for s in RAW_MM_DMA_SYMBOLS) + r")\b"
)
DMA_ALLOC_RE = re.compile(
    r"\bDmaAllocation\s*::\s*(alloc_[A-Za-z0-9_]*)\s*\("
)
USE_SPAN_RE = re.compile(r"\buse\s+[^;]*;", re.DOTALL)
FN_RE = re.compile(
    r"(?m)^[ \t]*(?:pub(?:\s*\([^)]*\))?\s+)?(?:const\s+)?(?:unsafe\s+)?"
    r"(?:async\s+)?(?:extern\s+\"[^\"]*\"\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)"
)
FN_PREFIX_RE = re.compile(
    r"\b(?:pub(?:\s*\([^)]*\))?\s+)?(?:const\s+)?(?:unsafe\s+)?"
    r"(?:async\s+)?(?:extern\s+\"[^\"]*\"\s+)?fn\s+$"
)
MAX_TEXT_CHARS = 140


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


class FunctionSpans:
    """Enclosing-function lookup over raw signatures + cleaned bodies."""

    def __init__(self, raw: str, cleaned: str):
        self.spans: List[Tuple[int, int, str]] = []
        for match in FN_RE.finditer(raw):
            open_brace, body_end = _body_span(cleaned, match.end())
            if open_brace < 0:
                continue
            self.spans.append((open_brace, body_end, match.group(1)))

    def enclosing(self, pos: int) -> str:
        for start, end, name in self.spans:
            if start <= pos < end:
                return name
        return "<module>"


def scan_file(root: Path, path: Path, raw: Optional[str] = None) -> List[Dict[str, object]]:
    """Return every raw-Mm/DmaAllocation site in one kernel-wddm source file."""
    rel = path.relative_to(root).as_posix()
    if raw is None:
        raw = path.read_text(encoding="utf-8", errors="replace")
    cleaned = audit_model_wiring.strip_comments_and_strings(raw)
    raw_lines = raw.splitlines()
    functions = FunctionSpans(raw, cleaned)
    use_spans = [(m.start(), m.end()) for m in USE_SPAN_RE.finditer(cleaned)]
    offsets = [m.start() for m in re.finditer(r"\n", cleaned)]

    def line_of(pos: int) -> int:
        line = 0
        while line < len(offsets) and offsets[line] < pos:
            line += 1
        return line + 1

    def in_use(pos: int) -> bool:
        return any(start <= pos < end for start, end in use_spans)

    def text_at(line_no: int) -> str:
        if 0 < line_no <= len(raw_lines):
            return raw_lines[line_no - 1].strip()[:MAX_TEXT_CHARS]
        return ""

    found: List[Tuple[int, str, str, str]] = []
    for match in RAW_MM_RE.finditer(cleaned):
        pos = match.start()
        symbol = match.group(1)
        if in_use(pos):
            kind = "raw_mm_import"
        elif FN_PREFIX_RE.search(raw[raw.rfind("\n", 0, pos) + 1:pos]) is not None:
            kind = "raw_mm_declaration"
        else:
            kind = "raw_mm_use"
        found.append((pos, kind, symbol, functions.enclosing(pos)))

    for match in DMA_ALLOC_RE.finditer(cleaned):
        pos = match.start()
        symbol = f"DmaAllocation::{match.group(1)}"
        found.append((pos, "dma_alloc_call", symbol, functions.enclosing(pos)))

    found.sort(key=lambda item: item[0])
    occurrence_counts: Dict[Tuple[str, str, str], int] = {}
    sites: List[Dict[str, object]] = []
    for pos, kind, symbol, fn_name in found:
        line_no = line_of(pos)
        occ_key = (fn_name, kind, symbol)
        occurrence = occurrence_counts.get(occ_key, 0)
        occurrence_counts[occ_key] = occurrence + 1
        sites.append(
            {
                "file": rel,
                "line": line_no,
                "fn": fn_name,
                "kind": kind,
                "symbol": symbol,
                "occurrence": occurrence,
                "text": text_at(line_no),
            }
        )
    return sites


def entry_key(entry: Dict[str, object]) -> str:
    return "|".join(
        [
            str(entry.get("file", "")),
            str(entry.get("fn", "")),
            str(entry.get("kind", "")),
            str(entry.get("symbol", "")),
            str(entry.get("occurrence", 0)),
        ]
    )


def load_baseline(path: Path) -> Set[str]:
    data = json.loads(path.read_text(encoding="utf-8"))
    entries = data.get("gaps", []) if isinstance(data, dict) else []
    return {entry_key(e) for e in entries if isinstance(e, dict)}


def audit_dma_allocation(
    root: Optional[Path] = None,
    baseline_path: Optional[Path] = None,
) -> Dict[str, object]:
    """Inventory raw-Mm/DmaAllocation sites under ``root`` vs the baseline."""
    base = (root or REPO_ROOT).resolve()
    baseline_file = baseline_path or (base / DEFAULT_BASELINE)
    baseline_present = baseline_file.is_file()
    baseline_keys = load_baseline(baseline_file) if baseline_present else set()
    sites: List[Dict[str, object]] = []
    kmd_root = base / KMD_SRC
    files_scanned = 0
    if kmd_root.is_dir():
        registry = load_registry(base)
        for path in sorted(kmd_root.rglob("*.rs")):
            if path.name == "tests.rs":
                continue
            rel = path.relative_to(base).as_posix()
            if registry.is_portion(rel):
                continue
            files_scanned += 1
            raw = read_text_for(
                registry, base, path, errors="replace", all_registered=True
            )
            sites.extend(scan_file(base, path, raw=raw))
    sites.sort(
        key=lambda s: (
            str(s["file"]),
            int(s["line"]),
            str(s["kind"]),
            str(s["symbol"]),
            int(s["occurrence"]),
        )
    )
    violations = list(sites)
    new_violations = [v for v in violations if entry_key(v) not in baseline_keys]
    baselined = [v for v in violations if entry_key(v) in baseline_keys]
    stale = sorted(baseline_keys - {entry_key(v) for v in violations})
    by_kind: Dict[str, int] = {}
    for violation in violations:
        by_kind[str(violation["kind"])] = by_kind.get(str(violation["kind"]), 0) + 1
    raw_mm_sites = sum(
        1 for s in sites if str(s["kind"]).startswith("raw_mm_")
    )
    dma_alloc_sites = sum(1 for s in sites if s["kind"] == "dma_alloc_call")
    return {
        "ok": not new_violations,
        "root": str(base),
        "baseline_present": baseline_present,
        "baseline_file": baseline_file.relative_to(base).as_posix()
        if baseline_present
        else DEFAULT_BASELINE.as_posix(),
        "totals": {
            "files_scanned": files_scanned,
            "sites": len(sites),
            "violations": len(violations),
            "new_violations": len(new_violations),
            "baselined_violations": len(baselined),
            "baseline_stale": len(stale),
            "raw_mm_sites": raw_mm_sites,
            "dma_alloc_sites": dma_alloc_sites,
            "by_kind": by_kind,
        },
        "sites": sites,
        "violations": violations,
        "new_violations": new_violations,
        "baselined_violations": baselined,
        "baseline_stale_keys": stale,
    }


def write_baseline(report: Dict[str, object], path: Path) -> int:
    """Write current violations as the new baseline (sorted, deduped)."""
    violations = report["violations"]
    assert isinstance(violations, list)
    by_key: Dict[str, Dict[str, object]] = {}
    for v in violations:
        entry = {
            "file": v["file"],
            "line": v["line"],
            "fn": v["fn"],
            "kind": v["kind"],
            "symbol": v["symbol"],
            "occurrence": v["occurrence"],
        }
        by_key[entry_key(entry)] = entry
    entries = [by_key[k] for k in sorted(by_key)]
    payload = {"version": 1, "gaps": entries}
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    return len(entries)


def render_markdown(report: Dict[str, object]) -> str:
    """Render the deterministic Markdown DMA-allocation audit report."""
    totals = report["totals"]
    assert isinstance(totals, dict)
    by_kind = totals.get("by_kind", {})
    lines = [
        "<!-- generated by tools/audit_dma_allocation.py -->",
        "",
        "# DMA allocation audit (raw-Mm / DmaAllocation inventory)",
        "",
        "Generated by `tools/audit_dma_allocation.py` (read-only, stdlib only).",
        "Regenerate with `python3 tools/audit_dma_allocation.py --markdown docs/DMA_ALLOCATION_AUDIT.md`.",
        "Baseline: `tools/dma_allocation_baseline.json` (shrink-only).",
        "",
        "Every raw `Mm` DMA primitive token (declaration, `use` import, or",
        "direct call) and every `DmaAllocation::alloc_*` call site in",
        "`kernel-wddm/src/**` is listed below. A site not present in the",
        "baseline fails the audit; the baseline only shrinks through review.",
        "",
        f"Totals: {totals['files_scanned']} files scanned, {totals['sites']} sites "
        f"({totals['raw_mm_sites']} raw-Mm, {totals['dma_alloc_sites']} DmaAllocation), "
        f"{totals['violations']} violations ({totals['baselined_violations']} baselined, "
        f"{totals['new_violations']} new, {totals['baseline_stale']} stale baseline entries)."
        + (
            " Kinds: " + ", ".join(f"{k}={by_kind[k]}" for k in sorted(by_kind)) + "."
            if by_kind
            else ""
        ),
        "",
        "| File:line | Fn | Kind | Symbol | Occurrence |",
        "|---|---|---|---|---|",
    ]
    for site in report["sites"]:
        lines.append(
            f"| `{site['file']}:{site['line']}` | `{site['fn']}` "
            f"| {site['kind']} | `{site['symbol']}` | {site['occurrence']} |"
        )
    lines += ["", "## New violations", ""]
    for violation in report["new_violations"]:
        lines.append(
            f"- `{violation['file']}:{violation['line']}` `{violation['fn']}` "
            f"[{violation['kind']}] `{violation['symbol']}` "
            f"(occurrence {violation['occurrence']}) — `{violation['text']}`"
        )
    if not report["new_violations"]:
        lines.append("- none")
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
        help="exit 1 on any new violation (or when the baseline is absent)",
    )
    args = parser.parse_args(argv)
    report = audit_dma_allocation(args.root, args.baseline)
    if args.write_baseline:
        target = args.baseline or (args.root.resolve() / DEFAULT_BASELINE)
        count = write_baseline(report, target)
        report = audit_dma_allocation(args.root, args.baseline)
        print(f"wrote baseline {target} ({count} violations)")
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
            f"[{verdict}] DMA allocation: files={totals['files_scanned']} "
            f"sites={totals['sites']} raw_mm={totals['raw_mm_sites']} "
            f"dma_alloc={totals['dma_alloc_sites']} violations={totals['violations']} "
            f"baselined={totals['baselined_violations']} new={totals['new_violations']} "
            f"stale_baseline={totals['baseline_stale']} "
            f"baseline_present={report['baseline_present']}"
        )
        for violation in report["new_violations"]:
            print(
                f"  [NEW] {violation['file']}:{violation['line']} {violation['fn']} "
                f"[{violation['kind']}] {violation['symbol']} "
                f"#{violation['occurrence']}"
            )
    if args.strict and (report["new_violations"] or not report["baseline_present"]):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
