#!/usr/bin/env python3
"""Outside-our-device PCI/bus touch audit (stdlib only, read-only).

User finding behind this audit: a storage drive drops when the
NVIDIA adapter activates. This scanner inventories every site in
``kernel-wddm/src/**`` that could disturb anything beyond our own
GPU function and classifies it:

- ``own_function_config`` — sanctioned pci.sys interface use on our
  own PDO (device-property reads via ``IoGetDeviceProperty``,
  function-level reset via
  ``GUID_DEVICE_RESET_INTERFACE_STANDARD``), config-space reads.
- ``own_bar_mmio`` — ``MmMapIoSpaceEx`` mappings derived from our
  CM resource list BARs or our own GPU DMA allocations, and
  bounds-checked ``MappedBar0`` read32/write32 accesses.
- ``shared_resource_risk`` — anything whose blast radius can exceed
  our function: secondary-bus-reset selection (resets every device
  behind the bridge), literal-address mappings not derived from
  our resource list, direct config-space writes, and command-
  register(config offset 4) writes through BAR windows.

Violations (baseline-keyed file|fn|kind|detail, shrink-only):
``config_write`` (any DxgkCbWritePciConfiguration/HalSetBusData/
SetBusData), ``secondary_bus_reset_reachable`` (SBR priority bits
5/0 FLR preferred but 6/2 SBR present in the selection),
``map_literal_address`` (MmMapIoSpaceEx with a literal physical
address), ``command_register_touch`` (write32 to config offset 4), and
``missing_flr_klog_correlation`` (a reset-selection function missing
the ``FlrBus`` mask-dump or ``FlrDone`` chosen-bit klog record that
makes the performed reset correlatable with runtime logs).
Every site also records its documented IRQL (when an ``IRQL:``
comment is present) and whether it is gated by the hw_gate /
G5MutationPermit decision in the enclosing function.

Usage:
    python3 tools/audit_pci_bus_touch.py [--root <dir>] [--json]
        [--markdown <path>] [--baseline <path>]
        [--write-baseline] [--strict]

``--markdown <path>`` writes the report backing
``docs/PCI_BUS_TOUCH_AUDIT.md``. Exit 0 when there are no new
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
from refactor2_logical_sources import is_r2_portion, read_text_for  # noqa: E402
from source_pin_registry import load_registry  # noqa: E402

KMD_SRC = Path("kernel-wddm/src")
DEFAULT_BASELINE = Path("tools/pci_bus_touch_baseline.json")

FN_RE = re.compile(
    r"(?m)^[ \t]*(?:pub(?:\s*\([^)]*\))?\s+)?(?:const\s+)?(?:unsafe\s+)?"
    r"(?:async\s+)?(?:extern\s+\"[^\"]*\"\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)"
)
CONFIG_WRITE_RE = re.compile(
    r"\b(DxgkCbWritePciConfiguration|dxgk_cb_write_pci_configuration|"
    r"HalSetBusData|SetBusData|write_pci_configuration)\s*\("
)
CONFIG_READ_RE = re.compile(
    r"\b(DxgkCbReadPciConfiguration|dxgk_cb_read_pci_configuration|"
    r"HalGetBusData|GetBusData|IoGetDeviceProperty|read_pci_configuration)\s*\("
)
MMAP_RE = re.compile(r"\bMmMapIoSpaceEx\s*\(")
BUS_RESET_IFACE_RE = re.compile(
    r"\b(device_bus_specific_reset|FunctionLevelDeviceReset|try_function_level_reset)\b"
)
SBR_BIT_RE = re.compile(r"1\s*<<\s*(6|2)\b")
WRITE32_RE = re.compile(r"\bwrite32\s*\(")
COMMAND_REG_RE = re.compile(r"\bwrite32\s*\(\s*(0x0*4|0x0004|4)\s*,")
LITERAL_ADDR_RE = re.compile(r"^\s*(0x[0-9a-fA-F_]{5,}|[0-9]{6,})\s*$")
IRQL_COMMENT_RE = re.compile(r"IRQL\s*:")
LEVEL_RE = re.compile(r"\b(PASSIVE_LEVEL|APC_LEVEL|DISPATCH_LEVEL|DIRQL)\b")
LEVEL_RANK = {"PASSIVE_LEVEL": 0, "APC_LEVEL": 1, "DISPATCH_LEVEL": 2, "DIRQL": 3}
PERMIT_GATE_RE = re.compile(r"hw_gate|G5MutationPermit|evo_mutation_permit")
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


def _split_args(text: str, open_paren: int) -> List[str]:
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


def _documented_irql(preceding: List[str], body_first: List[str], module_lines: List[str]) -> Optional[str]:
    best: Optional[str] = None
    for line in preceding + body_first + module_lines:
        if not IRQL_COMMENT_RE.search(line):
            continue
        for level in LEVEL_RE.findall(line):
            if best is None or LEVEL_RANK[level] > LEVEL_RANK[best]:
                best = level
    return best


def scan_file(root: Path, path: Path, raw: Optional[str] = None) -> Tuple[List[Dict[str, object]], List[Dict[str, object]]]:
    """Return (sites, violations) for one kernel-wddm source file."""
    rel = path.relative_to(root).as_posix()
    if raw is None:
        raw = path.read_text(encoding="utf-8", errors="replace")
    cleaned = audit_model_wiring.strip_comments_and_strings(raw)
    raw_lines = raw.splitlines()
    spans = audit_model_wiring.cfg_block_spans(cleaned)
    module_irql_lines = [
        l for l in raw_lines[:32] if l.lstrip().startswith("//!")
    ]
    sites: List[Dict[str, object]] = []
    violations: List[Dict[str, object]] = []

    def add_site(pos: int, fn_name: str, line_no: int, classification: str, detail: str, gated: bool, irql: Optional[str]) -> None:
        sites.append(
            {
                "file": rel,
                "line": line_no,
                "fn": fn_name,
                "classification": classification,
                "detail": detail,
                "gated_by_hw_gate": gated,
                "irql": irql,
                "text": (
                    raw_lines[line_no - 1].strip()[:MAX_TEXT_CHARS]
                    if 0 < line_no <= len(raw_lines)
                    else ""
                ),
            }
        )

    for match in FN_RE.finditer(raw):
        if audit_model_wiring._in_spans(match.start(), spans, True):
            continue
        open_brace, body_end = _body_span(cleaned, match.end())
        if open_brace < 0:
            continue
        fn_name = match.group(1)
        body = cleaned[open_brace:body_end]
        line_idx = cleaned.count("\n", 0, match.start())
        preceding: List[str] = []
        idx = line_idx - 1
        while idx >= 0 and (
            raw_lines[idx].strip().startswith("//")
            or raw_lines[idx].strip().startswith("#[")
        ):
            preceding.append(raw_lines[idx])
            idx -= 1
        preceding.reverse()
        body_line_idx = cleaned.count("\n", 0, open_brace)
        body_first = raw_lines[body_line_idx + 1:body_line_idx + 9]
        irql = _documented_irql(preceding, body_first, module_irql_lines)

        def line_of(pos: int) -> int:
            return line_idx + 1 + body[:pos].count("\n")

        def gated_before(pos: int) -> bool:
            return PERMIT_GATE_RE.search(body[:pos]) is not None

        is_bus_reset_fn = BUS_RESET_IFACE_RE.search(body) is not None

        for call in CONFIG_WRITE_RE.finditer(body):
            pos = call.start()
            violations.append(
                {
                    "file": rel, "line": line_of(pos), "fn": fn_name,
                    "kind": "config_write", "detail": call.group(1),
                    "text": raw_lines[line_of(pos) - 1].strip()[:MAX_TEXT_CHARS] if 0 < line_of(pos) <= len(raw_lines) else "",
                }
            )
            add_site(pos, fn_name, line_of(pos), "shared_resource_risk",
                     f"config write {call.group(1)}", gated_before(pos), irql)

        for call in CONFIG_READ_RE.finditer(body):
            pos = call.start()
            add_site(pos, fn_name, line_of(pos), "own_function_config",
                     f"config/device-property read {call.group(1)}",
                     gated_before(pos), irql)

        for call in MMAP_RE.finditer(body):
            pos = call.start()
            args = _split_args(body, body.find("(", pos))
            first_arg = args[0] if args else ""
            if LITERAL_ADDR_RE.match(first_arg):
                violations.append(
                    {
                        "file": rel, "line": line_of(pos), "fn": fn_name,
                        "kind": "map_literal_address",
                        "detail": f"MmMapIoSpaceEx literal {first_arg}",
                        "text": raw_lines[line_of(pos) - 1].strip()[:MAX_TEXT_CHARS] if 0 < line_of(pos) <= len(raw_lines) else "",
                    }
                )
                classification = "shared_resource_risk"
            else:
                classification = "own_bar_mmio"
            add_site(pos, fn_name, line_of(pos), classification,
                     f"MmMapIoSpaceEx({first_arg[:60]})",
                     gated_before(pos), irql)

        if is_bus_reset_fn:
            add_site(body.find("try_function_level_reset") if "try_function_level_reset" in body else 0,
                     fn_name, line_of(0), "own_function_config",
                     "pci.sys reset interface on own PDO", False, irql)
            for bit_match in SBR_BIT_RE.finditer(body):
                pos = bit_match.start()
                bit = bit_match.group(1)
                violations.append(
                    {
                        "file": rel, "line": line_of(pos), "fn": fn_name,
                        "kind": "secondary_bus_reset_reachable",
                        "detail": f"SecondaryBusReset bit {bit} in priority selection",
                        "text": raw_lines[line_of(pos) - 1].strip()[:MAX_TEXT_CHARS] if 0 < line_of(pos) <= len(raw_lines) else "",
                    }
                )
                add_site(pos, fn_name, line_of(pos), "shared_resource_risk",
                         f"SBR bit {bit} selectable", gated_before(pos), irql)
            # Klog correlation applies only to the selection site itself
            # (callers of try_function_level_reset inherit its records).
            performs_selection = (
                "device_bus_specific_reset" in body
                or SBR_BIT_RE.search(body) is not None
            )
            raw_body = raw[open_brace:body_end] if performs_selection else ""
            for required_tag in ("FlrBus", "FlrDone"):
                if performs_selection and f'b"{required_tag}"' not in raw_body:
                    violations.append(
                        {
                            "file": rel, "line": line_idx + 1, "fn": fn_name,
                            "kind": "missing_flr_klog_correlation",
                            "detail": f"missing {required_tag} klog record in reset-selection fn",
                            "text": fn_name,
                        }
                    )

        for call in COMMAND_REG_RE.finditer(body):
            pos = call.start()
            violations.append(
                {
                    "file": rel, "line": line_of(pos), "fn": fn_name,
                    "kind": "command_register_touch",
                    "detail": "write32 to config offset 4",
                    "text": raw_lines[line_of(pos) - 1].strip()[:MAX_TEXT_CHARS] if 0 < line_of(pos) <= len(raw_lines) else "",
                }
            )
            add_site(pos, fn_name, line_of(pos), "shared_resource_risk",
                     "write32 offset 4 (PCI command register area)",
                     gated_before(pos), irql)

        for call in WRITE32_RE.finditer(body):
            if COMMAND_REG_RE.match(body, call.start()):
                continue
            pos = call.start()
            add_site(pos, fn_name, line_of(pos), "own_bar_mmio",
                     "write32 via mapped BAR window", gated_before(pos), irql)
    return sites, violations


def gap_key(v: Dict[str, object]) -> str:
    return "|".join(
        [
            str(v.get("file", "")),
            str(v.get("fn", "")),
            str(v.get("kind", "")),
            str(v.get("detail", "")),
        ]
    )


def load_baseline(path: Path) -> Set[str]:
    data = json.loads(path.read_text(encoding="utf-8"))
    entries = data.get("gaps", []) if isinstance(data, dict) else []
    return {gap_key(e) for e in entries if isinstance(e, dict)}


def audit_pci_bus_touch(
    root: Optional[Path] = None,
    baseline_path: Optional[Path] = None,
) -> Dict[str, object]:
    """Inventory PCI/bus-touch sites under ``root`` vs the baseline."""
    base = (root or REPO_ROOT).resolve()
    baseline_file = baseline_path or (base / DEFAULT_BASELINE)
    baseline_present = baseline_file.is_file()
    baseline_keys = load_baseline(baseline_file) if baseline_present else set()
    sites: List[Dict[str, object]] = []
    violations: List[Dict[str, object]] = []
    kmd_root = base / KMD_SRC
    files_scanned = 0
    if kmd_root.is_dir():
        registry = load_registry(base)
        for path in sorted(kmd_root.rglob("*.rs")):
            if path.name == "tests.rs":
                continue
            rel = path.relative_to(base).as_posix()
            if is_r2_portion(registry, rel):
                continue
            files_scanned += 1
            raw = read_text_for(registry, base, path, errors="replace")
            file_sites, file_violations = scan_file(base, path, raw=raw)
            sites.extend(file_sites)
            violations.extend(file_violations)
    sites.sort(key=lambda s: (str(s["file"]), int(s["line"]), str(s["fn"])))
    violations.sort(
        key=lambda v: (str(v["file"]), str(v["fn"]), str(v["kind"]), str(v["detail"]))
    )
    deduped: List[Dict[str, object]] = []
    seen: Set[str] = set()
    for violation in violations:
        key = gap_key(violation)
        if key not in seen:
            seen.add(key)
            deduped.append(violation)
    violations = deduped
    new_violations = [v for v in violations if gap_key(v) not in baseline_keys]
    baselined = [v for v in violations if gap_key(v) in baseline_keys]
    stale = sorted(baseline_keys - {gap_key(v) for v in violations})
    by_classification: Dict[str, int] = {}
    for site in sites:
        key = str(site["classification"])
        by_classification[key] = by_classification.get(key, 0) + 1
    by_kind: Dict[str, int] = {}
    for violation in violations:
        by_kind[str(violation["kind"])] = by_kind.get(str(violation["kind"]), 0) + 1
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
            "by_classification": by_classification,
            "by_kind": by_kind,
            "hw_gate_gated_sites": sum(1 for s in sites if s["gated_by_hw_gate"]),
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
            "fn": v["fn"],
            "kind": v["kind"],
            "detail": v["detail"],
        }
        by_key[gap_key(entry)] = entry
    entries = [by_key[k] for k in sorted(by_key)]
    payload = {"version": 1, "gaps": entries}
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    return len(entries)


def render_markdown(report: Dict[str, object]) -> str:
    """Render the deterministic Markdown PCI/bus-touch report."""
    totals = report["totals"]
    assert isinstance(totals, dict)
    by_class = totals.get("by_classification", {})
    by_kind = totals.get("by_kind", {})
    lines = [
        "<!-- generated by tools/audit_pci_bus_touch.py -->",
        "",
        "# PCI / bus touch audit (outside-our-device risk)",
        "",
        "Generated by `tools/audit_pci_bus_touch.py` (read-only, stdlib only).",
        "Regenerate with `python3 tools/audit_pci_bus_touch.py --markdown docs/PCI_BUS_TOUCH_AUDIT.md`.",
        "Baseline: `tools/pci_bus_touch_baseline.json` (shrink-only).",
        "",
        "Every site in `kernel-wddm/src/**` that writes PCI config space,",
        "toggles bus-master/command bits, maps non-resource-list addresses,",
        "or can reset beyond our own function is classified",
        "`own_function_config` / `own_bar_mmio` / `shared_resource_risk` with",
        "its documented IRQL and hw_gate gating. Violations: direct config",
        "writes, secondary-bus-reset reachability, literal-address mappings,",
        "command-register touches, and reset selections missing the",
        "FlrBus/FlrDone klog correlation records.",
        "",
        f"Totals: {totals['files_scanned']} files scanned, {totals['sites']} sites, "
        f"{totals['violations']} violations ({totals['baselined_violations']} baselined, "
        f"{totals['new_violations']} new, {totals['baseline_stale']} stale baseline entries). "
        + ", ".join(f"{k}={by_class[k]}" for k in sorted(by_class))
        + (
            "; kinds: " + ", ".join(f"{k}={by_kind[k]}" for k in sorted(by_kind))
            if by_kind
            else ""
        )
        + ".",
        "",
        "| File:line | Fn | Classification | Detail | IRQL | hw_gate-gated |",
        "|---|---|---|---|---|---|",
    ]
    for site in report["sites"]:
        lines.append(
            f"| `{site['file']}:{site['line']}` | `{site['fn']}` "
            f"| {site['classification']} | {site['detail']} "
            f"| {site['irql'] or '-'} | {'yes' if site['gated_by_hw_gate'] else 'no'} |"
        )
    lines += ["", "## Violations", ""]
    for violation in report["violations"]:
        lines.append(
            f"- `{violation['file']}:{violation['line']}` `{violation['fn']}` "
            f"[{violation['kind']}] {violation['detail']} — `{violation['text']}`"
        )
    if not report["violations"]:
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
    report = audit_pci_bus_touch(args.root, args.baseline)
    if args.write_baseline:
        target = args.baseline or (args.root.resolve() / DEFAULT_BASELINE)
        count = write_baseline(report, target)
        report = audit_pci_bus_touch(args.root, args.baseline)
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
            f"[{verdict}] PCI/bus touch: files={totals['files_scanned']} "
            f"sites={totals['sites']} violations={totals['violations']} "
            f"baselined={totals['baselined_violations']} new={totals['new_violations']} "
            f"stale_baseline={totals['baseline_stale']} "
            f"baseline_present={report['baseline_present']}"
        )
        for violation in report["new_violations"]:
            print(
                f"  [NEW] {violation['file']}:{violation['line']} {violation['fn']} "
                f"[{violation['kind']}] {violation['detail']}"
            )
        for site in report["sites"]:
            print(
                f"  [{site['classification']}] {site['file']}:{site['line']} "
                f"{site['fn']} irql={site['irql'] or '-'} gated={site['gated_by_hw_gate']}"
            )
    if args.strict and (report["new_violations"] or not report["baseline_present"]):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
