#!/usr/bin/env python3
"""Proposed complete INF PCI hardware-ID block generator.

Reads the PCI device-ID table from ``src/nvidia/`` (the same
sources `audit_arch_matrix.py` uses: product-table
``p(0xXXXX, ...)`` constructors, ``pci_device_id: 0xXXXX`` fields,
and vendor-device composites) and the existing hardware-ID lines
in ``packaging/inf/nvdriver_wddm.inf``, then emits a proposed
complete hardware-ID block to
``packaging/inf/generated/pci_ids.proposed.inc``:

- the INF's existing models section (name and install-section
  token derived from the INF itself), with every existing model
  line preserved verbatim plus one new line per missing device
  ID in the INF's existing naming scheme
  (``%NV_..._DESC% = <InstallSection>, PCI\\VEN_10DE&DEV_xxxx``);
- the matching ``[Strings]`` entries (existing definitions reused
  verbatim; new descriptions taken from product names already in
  `src/nvidia/src/hardware.rs`, otherwise the neutral
  ``NVIDIA Graphics Device 10DE:xxxx``).

The tracked template INF is never modified by this tool. Apply
the `.inc` block into the INF only after the current gate, by the
orchestrator (see ``docs/INF_PCI_COVERAGE.md``).

``--check`` exits 1 if the proposed block would drop an ID already
in the INF, add a duplicate device ID, or leave any core ID
missing from / extra in the INF.

Usage:
    python3 tools/gen_inf_pci_ids.py [--root <dir>] [--inf <path>]
        [--out <path>] [--check] [--json]

Exit 0 on success/pass, 1 on --check failure, 2 on unreadable input.
Standard library only. Evidence: `[A]` static generation.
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

import audit_arch_matrix  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_INF_REL = Path("packaging/inf/nvdriver_wddm.inf")
DEFAULT_OUT_REL = Path("packaging/inf/generated/pci_ids.proposed.inc")
HARDWARE_REL = Path("src/nvidia/src/hardware.rs")

PCI_LINE_RE = re.compile(
    r"^\s*(%\S+%)\s*=\s*([^,]+?)\s*,\s*PCI\\VEN_10DE&DEV_([0-9A-Fa-f]{4})\b"
)
SECTION_HEADER_RE = re.compile(r"^\s*\[([^\]]+)\]\s*$")
PRODUCT_RE = re.compile(
    r'\bp\(\s*(0x[0-9a-fA-F]+)\s*,\s*"([^"]+)"\s*,\s*ArchFamily::(\w+)', re.DOTALL
)


def parse_inf_pci_lines(text: str) -> Dict[str, object]:
    """Existing PCI model lines from an INF text.

    Returns models section name, install-section token, per-device
    verbatim lines/keys in INF order, [Strings] definitions, and
    duplicate device IDs.
    """
    lines = text.splitlines()
    section = ""
    models_section = ""
    install_section = ""
    ordered_devs: List[str] = []
    line_by_dev: Dict[str, str] = {}
    key_by_dev: Dict[str, str] = {}
    string_lines: Dict[str, str] = {}
    string_order: List[str] = []

    for line in lines:
        header = SECTION_HEADER_RE.match(line)
        if header:
            section = header.group(1).strip()
            continue
        pci_match = PCI_LINE_RE.match(line)
        if pci_match and "pci" in line.lower():
            dev = "DEV_" + pci_match.group(3).upper()
            ordered_devs.append(dev)
            if dev not in line_by_dev:
                line_by_dev[dev] = line
                key_by_dev[dev] = pci_match.group(1).strip("%").upper()
                if not models_section:
                    models_section = section
                    install_section = pci_match.group(2).strip()
            continue
        if section.lower() == "strings" and "=" in line and line.strip():
            key = line.split("=", 1)[0].strip().upper()
            if key and key not in string_lines:
                string_lines[key] = line
                string_order.append(key)

    counts = Counter(ordered_devs)
    return {
        "models_section": models_section,
        "install_section": install_section,
        "ordered_devs": list(dict.fromkeys(ordered_devs)),
        "line_by_dev": line_by_dev,
        "key_by_dev": key_by_dev,
        "string_lines": string_lines,
        "string_order": string_order,
        "duplicate_devs": sorted(d for d, n in counts.items() if n > 1),
    }


def parse_product_names(text: str) -> Tuple[List[str], Dict[str, str]]:
    """(dev IDs in table order, dev -> product name) from hardware.rs."""
    order: List[str] = []
    names: Dict[str, str] = {}
    for match in PRODUCT_RE.finditer(text):
        dev = "DEV_" + match.group(1)[2:].upper().zfill(4)
        if dev not in names:
            names[dev] = match.group(2)
            order.append(dev)
    return order, names


def _core_ids(root: Path) -> Tuple[List[str], Dict[str, str]]:
    """Core device IDs (arch-auditor sources) + hardware.rs names."""
    src_dir = root / "src" / "nvidia" / "src"
    texts: Dict[str, str] = {}
    if src_dir.is_dir():
        for path in sorted(src_dir.rglob("*.rs")):
            texts[path.as_posix()] = path.read_text(
                encoding="utf-8-sig", errors="replace"
            )
    core_set = audit_arch_matrix.extract_src_device_ids(texts)
    order: List[str] = []
    names: Dict[str, str] = {}
    hardware = root / HARDWARE_REL
    if hardware.is_file():
        order, names = parse_product_names(
            hardware.read_text(encoding="utf-8-sig", errors="replace")
        )
    for dev in sorted(core_set):
        if dev not in order:
            order.append(dev)
    # Core list = table order first, then any extra IDs the wider
    # src scan found (sorted), matching audit_arch_matrix's set.
    ordered = order + [d for d in sorted(core_set) if d not in order]
    return ordered, names


def _slugify(product_name: str) -> str:
    base = re.sub(r"^NVIDIA\s+", "", product_name, flags=re.IGNORECASE)
    slug = re.sub(r"[^A-Z0-9]+", "_", base.upper()).strip("_")
    return re.sub(r"_+", "_", slug) or "DEVICE"


def _new_key_and_value(
    dev: str, names: Dict[str, str], existing_keys: set, used_keys: set
) -> Tuple[str, str, bool]:
    """(string key, description, is_neutral_fallback) for a missing ID."""
    product = names.get(dev)
    if product:
        base_key = f"NV_{_slugify(product)}_DESC"
        hex_part = dev.removeprefix("DEV_")
        key = (
            f"NV_{_slugify(product)}_DEV_{hex_part}_DESC"
            if base_key in existing_keys or base_key in used_keys
            else base_key
        )
        return key, f"{product} (nvdriver-windows)", False
    hex_part = dev.removeprefix("DEV_")
    return f"NV_DEV_{hex_part}_DESC", f"NVIDIA Graphics Device 10DE:{hex_part}", True


def build_proposed_block(
    inf_info: Dict[str, object], core_order: List[str], names: Dict[str, str]
) -> Tuple[str, Dict[str, object]]:
    """Proposed .inc text + coverage accounting."""
    in_inf: List[str] = list(inf_info["ordered_devs"])  # type: ignore[arg-type]
    missing = [d for d in core_order if d not in set(in_inf)]
    extra = [d for d in in_inf if d not in set(core_order)]

    existing_keys = set(inf_info["string_lines"].keys())  # type: ignore[attr-defined]
    used_keys: set = set()
    model_lines: List[str] = []
    for dev in in_inf:
        model_lines.append(str(inf_info["line_by_dev"][dev]))  # type: ignore[index]
        used_keys.add(str(inf_info["key_by_dev"][dev]))  # type: ignore[index]

    new_string_lines: List[str] = []
    for dev in missing:
        key, value, _neutral = _new_key_and_value(dev, names, existing_keys, used_keys)
        used_keys.add(key)
        install = str(inf_info["install_section"]) or "NvDriver_WDDM_Install"
        model_lines.append(f"%{key}% = {install}, PCI\\VEN_10DE&DEV_{dev.removeprefix('DEV_')}")
        new_string_lines.append(f'{key} = "{value}"')

    string_lines_map: Dict[str, str] = inf_info["string_lines"]  # type: ignore[assignment]
    used_string_lines = [
        string_lines_map[key]
        for key in inf_info["string_order"]  # type: ignore[union-attr]
        if key in used_keys
    ]

    lines = [
        "; GENERATED by tools/gen_inf_pci_ids.py — DO NOT EDIT BY HAND.",
        "; Regenerate: python3 tools/gen_inf_pci_ids.py",
        "; Apply: merge the sections below into the staged INF only after",
        "; the current gate passes (see docs/INF_PCI_COVERAGE.md).",
        "",
        f"[{inf_info['models_section']}]",
        *model_lines,
        "",
        "[Strings]",
        *used_string_lines,
        *new_string_lines,
        "",
    ]
    proposed_devs = in_inf + missing
    accounting = {
        "in_inf": in_inf,
        "in_core": list(core_order),
        "missing_in_inf": sorted(missing),
        "extra_in_inf": sorted(extra),
        "proposed_devs": proposed_devs,
        "duplicate_in_inf": list(inf_info["duplicate_devs"]),  # type: ignore[arg-type]
        "duplicate_proposed": sorted(
            d for d, n in Counter(proposed_devs).items() if n > 1
        ),
    }
    return "\n".join(lines), accounting


def check_failures(accounting: Dict[str, object]) -> List[str]:
    failures: List[str] = []
    dropped = sorted(set(accounting["in_inf"]) - set(accounting["proposed_devs"]))  # type: ignore[arg-type]
    if dropped:
        failures.append(f"proposed block would drop existing INF IDs: {dropped}")
    if accounting["duplicate_proposed"]:
        failures.append(f"duplicate device IDs in proposed block: {accounting['duplicate_proposed']}")
    if accounting["duplicate_in_inf"]:
        failures.append(f"duplicate device IDs already in INF: {accounting['duplicate_in_inf']}")
    if accounting["missing_in_inf"]:
        failures.append(f"core IDs missing from INF: {accounting['missing_in_inf']}")
    if accounting["extra_in_inf"]:
        failures.append(f"INF IDs not in core table: {accounting['extra_in_inf']}")
    return failures


def generate(root: Optional[Path] = None, inf_path: Optional[Path] = None,
             out_path: Optional[Path] = None, check_only: bool = False) -> Dict[str, object]:
    """Build the proposed block (and write it unless check_only)."""
    scan_root = Path(root) if root is not None else REPO_ROOT
    inf = Path(inf_path) if inf_path is not None else scan_root / DEFAULT_INF_REL
    out = Path(out_path) if out_path is not None else scan_root / DEFAULT_OUT_REL

    inf_text = inf.read_text(encoding="utf-8-sig", errors="replace")
    inf_info = parse_inf_pci_lines(inf_text)
    if not inf_info["ordered_devs"]:
        raise ValueError(f"no PCI hardware-ID lines found in {inf}")
    core_order, names = _core_ids(scan_root)
    block, accounting = build_proposed_block(inf_info, core_order, names)
    failures = check_failures(accounting)
    if not check_only:
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(block, encoding="utf-8")
    return {
        "ok": not failures,
        "check_failures": failures,
        "in_inf": accounting["in_inf"],
        "in_core": accounting["in_core"],
        "missing_in_inf": accounting["missing_in_inf"],
        "extra_in_inf": accounting["extra_in_inf"],
        "in_inf_count": len(accounting["in_inf"]),
        "in_core_count": len(accounting["in_core"]),
        "proposed_path": None if check_only else str(out),
        "models_section": inf_info["models_section"],
        "install_section": inf_info["install_section"],
    }


def _print_text_report(report: Dict[str, object]) -> None:
    status = "PASS" if report["ok"] else "FAIL"
    print(
        f"[{status}] INF PCI IDs: in_inf={report['in_inf_count']} "
        f"in_core={report['in_core_count']} "
        f"missing_in_inf={len(report['missing_in_inf'])} "
        f"extra_in_inf={len(report['extra_in_inf'])}"
    )
    if report.get("proposed_path"):
        print(f"  proposed block written to {report['proposed_path']}")
    for failure in report["check_failures"]:
        print(f"  - {failure}")


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Generate a proposed complete INF PCI hardware-ID block."
    )
    parser.add_argument("--root", default=None, help="tree to scan (default: repo root)")
    parser.add_argument("--inf", default=None, help="INF path (default: packaging template)")
    parser.add_argument("--out", default=None, help="proposed .inc output path")
    parser.add_argument("--check", action="store_true",
                        help="fail on dropped/duplicate/missing/extra IDs (no write)")
    parser.add_argument("--json", action="store_true", help="print JSON report")
    args = parser.parse_args(argv)

    root_path = Path(args.root) if args.root else None
    scan_root = root_path if root_path is not None else REPO_ROOT
    inf_path = Path(args.inf) if args.inf else None
    if inf_path is not None and not inf_path.is_absolute():
        inf_path = scan_root / inf_path
    out_path = Path(args.out) if args.out else None
    if out_path is not None and not out_path.is_absolute():
        out_path = scan_root / out_path
    try:
        report = generate(root_path, inf_path, out_path, check_only=args.check)
    except (OSError, ValueError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2

    if args.json:
        print(json.dumps(report, indent=2))
    else:
        _print_text_report(report)
    if args.check:
        return 0 if report["ok"] else 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
