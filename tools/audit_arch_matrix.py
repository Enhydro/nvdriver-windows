#!/usr/bin/env python3
"""Multi-generational GPU architecture matrix auditor.

Enforces, over the real tree:

- All 11 target architecture families are present in
  ``src/nvidia/src/gpu/chip_arch.rs`` ``ArchFamily`` and mapped from
  their ``PMC_BOOT_42`` arch codes (Maxwell1 ``0x11``, Maxwell2
  ``0x12``, Pascal ``0x13``, Volta ``0x14``, Turing ``0x16``,
  Ampere ``0x17``, Hopper ``0x18``, Ada ``0x19``, Blackwell1
  ``0x1a``, Blackwell2 ``0x1b``, Rubin ``0x1c``), with the expected
  MMU format (Ver1/Ver2/Ver3) and boot-path predicates
  (Pre-GSP vs GSP-RM-required vs dual-capable).
- Every PCI device ID declared in ``src/nvidia/src/`` (product-table
  ``p(0xXXXX, ...)`` constructors, ``pci_device_id: 0xXXXX`` fields,
  vendor-device composites) matches ``packaging/inf/nvdriver_wddm.inf``
  exactly (zero missing, zero extra).
- ``docs/PARITY_AND_UNLOCKS.md`` documents all 11 arch codes.

Usage:
    python3 tools/audit_arch_matrix.py [--root <dir>] [--json] [--markdown]

``--markdown`` prints the Markdown matrix summary to stdout. Exit 0
on pass, 1 on violations. Standard library only. Evidence: ``[A]``
static audit.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional, Tuple

REPO_ROOT = Path(__file__).resolve().parent.parent
CHIP_ARCH_REL = Path("src/nvidia/src/gpu/chip_arch.rs")
NVIDIA_SRC_REL = Path("src/nvidia/src")
INF_REL = Path("packaging/inf/nvdriver_wddm.inf")
PARITY_DOC_REL = Path("docs/PARITY_AND_UNLOCKS.md")

# (variant, boot42 code, MMU format, is_pre_gsp, requires_gsp)
EXPECTED_ARCHITECTURES = [
    ("Maxwell1", 0x11, "Ver1", True, False),
    ("Maxwell2", 0x12, "Ver1", True, False),
    ("Pascal", 0x13, "Ver2", True, False),
    ("Volta", 0x14, "Ver2", True, False),
    ("Turing", 0x16, "Ver2", False, False),
    ("Ampere", 0x17, "Ver2", False, False),
    ("Ada", 0x19, "Ver2", False, False),
    ("Hopper", 0x18, "Ver3", False, True),
    ("Blackwell1", 0x1A, "Ver3", False, True),
    ("Blackwell2", 0x1B, "Ver3", False, True),
    ("Rubin", 0x1C, "Ver3", False, True),
]
# Keep canonical code order 0x11..0x1c for reporting.
EXPECTED_ARCHITECTURES.sort(key=lambda row: row[1])

INF_DEVICE_RE = re.compile(r"PCI\\VEN_10DE&DEV_([0-9A-Fa-f]{4})", re.IGNORECASE)
SRC_PRODUCT_RE = re.compile(r"\bp\(\s*(0x[0-9a-fA-F]{1,4})\s*,")
SRC_FIELD_RE = re.compile(r"\bpci_device_id\s*:\s*(0x[0-9a-fA-F]{4})\b")
SRC_COMPOSITE_RE = re.compile(
    r"\(\s*(0x[0-9a-fA-F]{4})\s*<<\s*16\s*\)\s*\|\s*0x10de\b"
    r"|\b0x([0-9a-fA-F]{4})_10de\b",
    re.IGNORECASE,
)


def _entry(name: str, ok: bool, detail: str, **extra: object) -> Dict[str, object]:
    entry: Dict[str, object] = {"name": name, "ok": bool(ok), "detail": detail}
    entry.update(extra)
    return entry


def _slice_between(text: str, start_marker: str, end_marker: str) -> str:
    start = text.find(start_marker)
    if start == -1:
        return ""
    end = text.find(end_marker, start + len(start_marker))
    return text[start : end if end != -1 else len(text)]


def parse_arch_enum_variants(text: str) -> List[str]:
    """Variant names declared in `pub enum ArchFamily { ... }`."""
    start = text.find("pub enum ArchFamily")
    if start == -1:
        return []
    open_idx = text.find("{", start)
    if open_idx == -1:
        return []
    depth = 0
    for idx in range(open_idx, len(text)):
        if text[idx] == "{":
            depth += 1
        elif text[idx] == "}":
            depth -= 1
            if depth == 0:
                body = text[open_idx + 1 : idx]
                return re.findall(r"^\s*([A-Z][A-Za-z0-9]*)\s*,", body, re.MULTILINE)
    return []


def parse_boot42_mapping(text: str) -> Dict[int, str]:
    """boot42 arch code -> ArchFamily variant, from from_boot42_arch."""
    body = _slice_between(text, "fn from_boot42_arch", "fn mmu_format")
    mapping: Dict[int, str] = {}
    arm_re = re.compile(
        r"((?:0x[0-9a-fA-F]+\s*(?:\|\s*0x[0-9a-fA-F]+)?))\s*=>\s*Some\(Self::(\w+)\)"
    )
    for codes_text, variant in arm_re.findall(body):
        for code_text in re.findall(r"0x([0-9a-fA-F]+)", codes_text):
            mapping[int(code_text, 16)] = variant
    return mapping


def parse_mmu_format_mapping(text: str) -> Dict[str, str]:
    """ArchFamily variant -> MmuFormat name, from mmu_format()."""
    body = _slice_between(text, "fn mmu_format", "fn is_pre_gsp")
    mapping: Dict[str, str] = {}
    arm_re = re.compile(r"((?:Self::\w+(?:\s*\|\s*Self::\w+)*))\s*=>\s*MmuFormat::(Ver\d)")
    for variants_text, fmt in arm_re.findall(body):
        for variant in re.findall(r"Self::(\w+)", variants_text):
            mapping[variant] = fmt
    return mapping


def _predicate_variants(text: str, fn_name: str, next_fn: str) -> set:
    body = _slice_between(text, f"fn {fn_name}", f"fn {next_fn}")
    return set(re.findall(r"Self::(\w+)", body))


def parse_arch_table(text: str) -> Dict[str, object]:
    """All parsed arch mappings from one chip_arch.rs text."""
    return {
        "variants": parse_arch_enum_variants(text),
        "boot42": parse_boot42_mapping(text),
        "mmu": parse_mmu_format_mapping(text),
        "pre_gsp": _predicate_variants(text, "is_pre_gsp", "requires_gsp"),
        "requires_gsp": _predicate_variants(text, "requires_gsp", "live_gsp_boot_supported"),
    }


def extract_src_device_ids(texts: Dict[str, str]) -> set:
    """Normalized DEV_xxxx IDs declared anywhere in src/nvidia texts."""
    found = set()
    for text in texts.values():
        for pattern in (SRC_PRODUCT_RE, SRC_FIELD_RE):
            for match in pattern.finditer(text):
                found.add("DEV_" + match.group(1)[2:].upper().zfill(4))
        for match in SRC_COMPOSITE_RE.finditer(text):
            raw = match.group(1) or match.group(2)
            if raw:
                hex_part = raw[2:] if raw.lower().startswith("0x") else raw
                found.add("DEV_" + hex_part.upper().zfill(4))
    return found


def extract_inf_device_ids(text: str) -> set:
    return {
        "DEV_" + match.group(1).upper()
        for match in INF_DEVICE_RE.finditer(text)
    }


def _boot_label(is_pre_gsp: bool, requires_gsp: bool) -> str:
    if is_pre_gsp:
        return "Pre-GSP"
    if requires_gsp:
        return "GSP-RM required"
    return "Dual-capable"


def audit_arch_matrix(root: Optional[Path] = None) -> Dict[str, object]:
    """Full architecture-matrix audit for a tree."""
    scan_root = Path(root) if root is not None else REPO_ROOT
    checks: List[Dict[str, object]] = []
    violations: List[str] = []

    def record(entry: Dict[str, object]) -> None:
        checks.append(entry)
        if not entry["ok"]:
            violations.append(f"{entry['name']}: {entry['detail']}")

    # --- chip_arch.rs ---------------------------------------------------
    chip_path = scan_root / CHIP_ARCH_REL
    table: Dict[str, object] = {
        "variants": [], "boot42": {}, "mmu": {}, "pre_gsp": set(), "requires_gsp": set(),
    }
    if chip_path.is_file():
        table = parse_arch_table(
            chip_path.read_text(encoding="utf-8-sig", errors="replace")
        )
    variants = table["variants"]
    boot42 = table["boot42"]
    mmu = table["mmu"]
    pre_gsp = table["pre_gsp"]
    requires_gsp = table["requires_gsp"]

    architectures: List[Dict[str, object]] = []
    family_problems: List[str] = []
    boot_problems: List[str] = []
    for variant, code, expected_mmu, expected_pre, expected_req in EXPECTED_ARCHITECTURES:
        present = variant in variants
        mapped_code = boot42.get(code)
        actual_mmu = mmu.get(variant)
        actual_pre = variant in pre_gsp
        actual_req = variant in requires_gsp
        fully_mapped = (
            present and mapped_code == variant and actual_mmu == expected_mmu
            and actual_pre == expected_pre and actual_req == expected_req
        )
        if not present:
            family_problems.append(f"{variant}: missing ArchFamily variant")
        elif mapped_code != variant:
            family_problems.append(
                f"{variant}: boot42 code 0x{code:02x} maps to {mapped_code!r}"
            )
        if present and (
            actual_mmu != expected_mmu
            or actual_pre != expected_pre
            or actual_req != expected_req
        ):
            boot_problems.append(
                f"{variant}: mmu={actual_mmu!r} (want {expected_mmu}) "
                f"pre_gsp={actual_pre} (want {expected_pre}) "
                f"requires_gsp={actual_req} (want {expected_req})"
            )
        architectures.append(
            {
                "variant": variant,
                "boot42_code": f"0x{code:02x}",
                "mmu_format": actual_mmu,
                "expected_mmu_format": expected_mmu,
                "is_pre_gsp": actual_pre,
                "requires_gsp": actual_req,
                "boot_path": _boot_label(actual_pre, actual_req),
                "present": present,
                "mapped": mapped_code == variant,
                "fully_mapped": fully_mapped,
            }
        )
    arch_count = sum(1 for a in architectures if a["fully_mapped"])
    record(_entry(
        "arch_families_mapped", not family_problems,
        (
            f"{len(EXPECTED_ARCHITECTURES) - len(family_problems)}/"
            f"{len(EXPECTED_ARCHITECTURES)} families present and boot42-mapped"
            if not family_problems
            else "; ".join(family_problems)
        ),
        arch_count=arch_count,
        expected_count=len(EXPECTED_ARCHITECTURES),
    ))
    record(_entry(
        "arch_mmu_and_boot_paths", not boot_problems,
        (
            "MMU formats and Pre-GSP/GSP-RM predicates match expected matrix"
            if not boot_problems
            else "; ".join(boot_problems)
        ),
    ))

    # --- PCI parity -------------------------------------------------------
    src_texts: Dict[str, str] = {}
    nvidia_src = scan_root / NVIDIA_SRC_REL
    if nvidia_src.is_dir():
        for path in sorted(nvidia_src.rglob("*.rs")):
            src_texts[path.as_posix()] = path.read_text(
                encoding="utf-8-sig", errors="replace"
            )
    src_ids = extract_src_device_ids(src_texts)
    inf_path = scan_root / INF_REL
    inf_text = (
        inf_path.read_text(encoding="utf-8-sig", errors="replace")
        if inf_path.is_file()
        else ""
    )
    inf_ids = extract_inf_device_ids(inf_text)
    matched = sorted(src_ids & inf_ids)
    missing_from_inf = sorted(src_ids - inf_ids)
    extra_in_inf = sorted(inf_ids - src_ids)
    pci_ok = not missing_from_inf and not extra_in_inf and bool(src_ids)
    record(_entry(
        "pci_ids_match_inf", pci_ok,
        f"src={len(src_ids)} inf={len(inf_ids)} matched={len(matched)} "
        f"missing_from_inf={missing_from_inf} extra_in_inf={extra_in_inf}",
        src_count=len(src_ids),
        inf_count=len(inf_ids),
        matched_count=len(matched),
        missing_from_inf=missing_from_inf,
        extra_in_inf=extra_in_inf,
    ))

    # --- PARITY_AND_UNLOCKS.md arch codes --------------------------------
    doc_path = scan_root / PARITY_DOC_REL
    if doc_path.is_file():
        doc_text = doc_path.read_text(encoding="utf-8-sig", errors="replace")
        missing_codes = [
            f"0x{code:02x}"
            for _variant, code, _mmu, _pre, _req in EXPECTED_ARCHITECTURES
            if not re.search(rf"`0x{code:02x}`", doc_text, re.IGNORECASE)
        ]
    else:
        missing_codes = [f"0x{code:02x}" for _v, code, _m, _p, _r in EXPECTED_ARCHITECTURES]
    record(_entry(
        "parity_doc_arch_codes", not missing_codes,
        (
            "all 11 arch codes documented in PARITY_AND_UNLOCKS.md"
            if not missing_codes
            else f"missing arch codes in PARITY_AND_UNLOCKS.md: {missing_codes}"
        ),
        missing_codes=missing_codes,
    ))

    return {
        "ok": not violations,
        "root": str(scan_root),
        "checks": checks,
        "violations": violations,
        "arch_count": arch_count,
        "pci_matched": len(matched),
        "architectures": architectures,
        "pci": {
            "src_count": len(src_ids),
            "inf_count": len(inf_ids),
            "matched_count": len(matched),
            "missing_from_inf": missing_from_inf,
            "extra_in_inf": extra_in_inf,
        },
    }


def render_markdown(report: Dict[str, object]) -> str:
    lines = [
        "# GPU Architecture Matrix Audit",
        "",
        "Static audit by `tools/audit_arch_matrix.py`. Evidence tags: `[A]` "
        "static mechanical audit; `[V]` offline test verification. Not a "
        "runtime claim about live silicon behavior per architecture.",
        "",
        f"Result: **{'PASS' if report['ok'] else 'FAIL'}**",
        "",
        "| Check | Status | Detail |",
        "|---|---|---|",
    ]
    for entry in report["checks"]:
        status = "PASS" if entry["ok"] else "FAIL"
        detail = str(entry["detail"]).replace("|", "\\|")
        lines.append(f"| `{entry['name']}` | {status} | {detail} |")
    lines.append("")
    lines.append("## Architecture Matrix")
    lines.append("")
    lines.append("| Family | Code | MMU | Boot path | Pre-GSP | GSP required | Mapped |")
    lines.append("|---|---|---|---|---|---|---|")
    for arch in report["architectures"]:
        lines.append(
            f"| `{arch['variant']}` | `{arch['boot42_code']}` | {arch['mmu_format']} | "
            f"{arch['boot_path']} | {'yes' if arch['is_pre_gsp'] else 'no'} | "
            f"{'yes' if arch['requires_gsp'] else 'no'} | "
            f"{'yes' if arch['fully_mapped'] else 'NO'} |"
        )
    lines.append("")
    pci = report["pci"]
    lines.append(
        f"PCI parity: src={pci['src_count']} inf={pci['inf_count']} "
        f"matched={pci['matched_count']} "
        f"missing_from_inf={len(pci['missing_from_inf'])} "
        f"extra_in_inf={len(pci['extra_in_inf'])}"
    )
    lines.append("")
    return "\n".join(lines)


def _print_text_report(report: Dict[str, object]) -> None:
    status = "PASS" if report["ok"] else "FAIL"
    print(
        f"[{status}] arch matrix: families={report['arch_count']}/"
        f"{len(EXPECTED_ARCHITECTURES)} pci_matched={report['pci_matched']}"
    )
    for entry in report["checks"]:
        mark = "PASS" if entry["ok"] else "FAIL"
        print(f"  [{mark}] {entry['name']}: {entry['detail']}")


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Audit the multi-generational GPU architecture matrix."
    )
    parser.add_argument("--root", default=None, help="tree to scan (default: repo root)")
    parser.add_argument("--json", action="store_true", help="print JSON report")
    parser.add_argument("--markdown", action="store_true",
                        help="print the Markdown matrix summary to stdout")
    args = parser.parse_args(argv)

    report = audit_arch_matrix(Path(args.root) if args.root else None)
    if args.json:
        print(json.dumps(report, indent=2))
    elif args.markdown:
        print(render_markdown(report))
    else:
        _print_text_report(report)
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
