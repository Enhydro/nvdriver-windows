#!/usr/bin/env python3
"""EVO/display constant cross-checker against the open reference headers.

Scans ``src/nvidia/src/gpu/display/{evo_core,evo_method_stream,evo_window,scanout_plan,
mod,dcb,present_model}.rs`` and ``kernel-wddm/src/gsp_session.rs`` +
``kernel-wddm/src/gsp_session/ampere.rs`` for constants to verify,
resolves each against the read-only open headers under
``<ref-root>/class/cl{c67d,c67e,c67b,c67a,c37d,c57d,c97d,ca7d,ca7e,c670,ca70,
0073,5070,0002}.h``, ``ctrl/ctrl0073/*.h``,
``ctrl/ctrl2080/ctrl2080internal.h``, ``ctrl/ctrl0002.h``, and reports
match/mismatch/unresolved per constant with file:line on both sides.

Extraction rules:

- R1: ``const NV*``/``NVC*`` declarations with a plain integer
  value, compared against the same-named header macro.
- R2: macros named in ``// source:`` comments, paired in order
  with the hex/decimal const decls immediately following the
  comment (only when counts align exactly).
- R3: ``CLASS``/``ROOT``/``DISP`` consts whose value (or
  value >> 16 for pre-shifted class ids) equals a class macro
  value in the searched headers.

Header values handle `(0x..)` wrappers, bare hex/dec, function-like
bases `(BASE + (a)*STEP + (b)*STEP)` (all indices zero), and simple shifts
`(0xN << k)`. Field-range definitions (`31:4`) resolve to no
scalar value and are reported unresolved rather than mismatched.

If the reference tree is absent the audit passes as ``ref-missing``
(exit 0): the gate is skip-clean on machines without the checkout.

Usage:
    python3 tools/audit_evo_constants.py [--root <dir>]
        [--ref-root <dir>] [--json]

Exit 0 when no mismatches (or ref missing), 1 on any mismatch.
Standard library only. Evidence: `[A]` static cross-check.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional, Tuple

REPO_ROOT = Path(__file__).resolve().parent.parent

sys.path.insert(0, str(Path(__file__).resolve().parent))
from refactor2_logical_sources import read_text_for  # noqa: E402
from source_pin_registry import load_registry  # noqa: E402
DEFAULT_REF_ROOT = (
    Path.home()
    / "nvdriver-ref"
    / "open-gpu-kernel-modules"
    / "src"
    / "common"
    / "sdk"
    / "nvidia"
    / "inc"
)

SCAN_FILES = [
    "src/nvidia/src/gpu/display/evo_core.rs",
    "src/nvidia/src/gpu/display/evo_method_stream.rs",
    "src/nvidia/src/gpu/display/present_model.rs",
    "src/nvidia/src/gpu/display/evo_window.rs",
    "src/nvidia/src/gpu/display/evo_channel_model.rs",
    "src/nvidia/src/gpu/display/evo_ctxdma_model.rs",
    "src/nvidia/src/gpu/display/scanout_plan.rs",
    "src/nvidia/src/gpu/display/mod.rs",
    "src/nvidia/src/gpu/display/dcb.rs",
    "kernel-wddm/src/gsp_session/ampere.rs",
    "kernel-wddm/src/gsp_session.rs",
]
CLASS_HEADER_NAMES = [
    "clc67d.h", "clc67e.h", "clc67b.h", "clc67a.h", "clc37d.h", "clc57d.h", "clc97d.h",
    "clca7d.h", "clca7e.h", "clc670.h", "clca70.h", "cl0073.h", "cl5070.h", "cl0002.h",
]
CLASS_CONST_NAMES = {"CLASS", "ROOT", "DISP"}

DEFINE_RE = re.compile(r"^\s*#define\s+([A-Za-z_][A-Za-z0-9_]*)(\([^)]*\))?\s+(.*?)\s*$")
CONST_DECL_RE = re.compile(
    r"^\s*(?:pub\s+)?const\s+([A-Za-z_][A-Za-z0-9_]*)\s*:\s*u(?:8|16|32|64)\s*=\s*([^;]+);"
)
SOURCE_COMMENT_RE = re.compile(r"//\s*source:(.*)$")
HEADER_FIELD_RE = re.compile(
    r"^\s*const\s+[A-Za-z_][A-Za-z0-9_]*\s*:\s*\(u8,\s*u8\)\s*=\s*\((\d+),\s*(\d+)\);\s*//\s*header-field:\s*([A-Za-z_][A-Za-z0-9_]*)\s*$"
)
MACRO_TOKEN_RE = re.compile(r"\b(NV[A-Z0-9_]+|_[A-Z0-9_]+)\b")


def _parse_header_value(expr: str, function_like: bool) -> Tuple[Optional[int], str]:
    """(value, form) for a #define body, or (None, form) if not scalar."""
    text = expr.strip()
    # Strip a trailing /* comment */.
    text = text.split("/*", 1)[0].strip()
    range_match = re.fullmatch(r"\d+\s*:\s*\d+", text)
    if range_match:
        return None, "field-range"
    shift_match = re.fullmatch(
        r"\(?\s*(0x[0-9a-fA-F_]+|\d+)\s*<<\s*(\d+)\s*\)?", text
    )
    if shift_match:
        base = int(shift_match.group(1).replace("_", ""), 0)
        return base << int(shift_match.group(2)), "shifted"
    func_match = re.fullmatch(
        r"\(\s*(0x[0-9a-fA-F_]+)(?:\s*\+\s*\(\w+\)\s*\*\s*0x[0-9a-fA-F_]+)+\s*\)",
        text,
    )
    if func_match and function_like:
        return int(func_match.group(1).replace("_", ""), 16), "function-like-base"
    plain = re.fullmatch(r"\(?\s*(0x[0-9a-fA-F_]+|\d+)\s*U?L{0,2}\s*\)?", text)
    if plain:
        return int(plain.group(1).replace("_", ""), 0), "plain"
    return None, "expression"


def parse_header_macros(text: str, source_name: str) -> Dict[str, Dict[str, object]]:
    """Macro name -> {value, form, file, line} for one header text."""
    macros: Dict[str, Dict[str, object]] = {}
    for lineno, line in enumerate(text.splitlines(), start=1):
        match = DEFINE_RE.match(line)
        if not match:
            continue
        name = match.group(1)
        if name in macros:
            continue
        value, form = _parse_header_value(match.group(3), bool(match.group(2)))
        macros[name] = {
            "value": value,
            "form": form,
            "file": source_name,
            "line": lineno,
        }
    return macros


def collect_header_macros(ref_root: Path) -> Dict[str, Dict[str, object]]:
    """All resolvable macros from the searched reference headers."""
    inc = Path(ref_root)
    files: List[Path] = []
    for name in CLASS_HEADER_NAMES:
        candidate = inc / "class" / name
        if candidate.is_file():
            files.append(candidate)
    ctrl0073_dir = inc / "ctrl" / "ctrl0073"
    if ctrl0073_dir.is_dir():
        files.extend(sorted(ctrl0073_dir.glob("*.h")))
    internal = inc / "ctrl" / "ctrl2080" / "ctrl2080internal.h"
    if internal.is_file():
        files.append(internal)
    ctrl0002 = inc / "ctrl" / "ctrl0002.h"
    if ctrl0002.is_file():
        files.append(ctrl0002)

    macros: Dict[str, Dict[str, object]] = {}
    for path in files:
        rel = path.relative_to(inc).as_posix() if path.is_relative_to(inc) else str(path)
        text = path.read_text(encoding="utf-8-sig", errors="replace")
        for name, info in parse_header_macros(text, rel).items():
            macros.setdefault(name, info)
    return macros


def _parse_const_value(raw: str) -> Optional[int]:
    text = raw.strip()
    shift = re.fullmatch(r"\(?\s*(0x[0-9a-fA-F_]+|\d+)\s*<<\s*(\d+)\s*\)?", text)
    if shift:
        return int(shift.group(1).replace("_", ""), 0) << int(shift.group(2))
    if re.fullmatch(r"0x[0-9a-fA-F_]+", text):
        return int(text.replace("_", ""), 16)
    if re.fullmatch(r"\d+", text):
        return int(text)
    return None


def extract_const_decls(text: str, source_name: str) -> List[Dict[str, object]]:
    """Const declarations with plain integer values: {name,value,file,line}."""
    decls: List[Dict[str, object]] = []
    for lineno, line in enumerate(text.splitlines(), start=1):
        match = CONST_DECL_RE.match(line)
        if not match:
            continue
        value = _parse_const_value(match.group(2))
        if value is None:
            continue
        decls.append(
            {
                "name": match.group(1),
                "value": value,
                "file": source_name,
                "line": lineno,
            }
        )
    return decls


def _entry(kind: str, macro: str, scan: Dict[str, object], header: Optional[Dict[str, object]], status: str, note: str = "") -> Dict[str, object]:
    return {
        "kind": kind,
        "macro": macro,
        "scan": scan,
        "header": header,
        "status": status,
        "note": note,
    }


def audit_evo_constants(root: Optional[Path] = None, ref_root: Optional[Path] = None) -> Dict[str, object]:
    """Cross-check scan-file constants against the reference headers."""
    scan_root = Path(root) if root is not None else REPO_ROOT
    ref = Path(ref_root) if ref_root is not None else DEFAULT_REF_ROOT
    if not ref.is_dir():
        return {
            "ok": True,
            "ref_missing": True,
            "checked": 0,
            "mismatches": [],
            "unresolved": [],
            "matches": [],
        }

    macros = collect_header_macros(ref)
    value_to_macros: Dict[int, List[str]] = {}
    for name, info in macros.items():
        if info["value"] is not None:
            value_to_macros.setdefault(int(info["value"]), []).append(name)  # type: ignore[arg-type]

    entries: List[Dict[str, object]] = []
    seen_keys = set()

    def add(entry: Dict[str, object]) -> None:
        key = (
            entry["kind"],
            entry["macro"],
            entry["scan"].get("file"),
            entry["scan"].get("line"),
        )
        if key not in seen_keys:
            seen_keys.add(key)
            entries.append(entry)

    registry = load_registry(scan_root)
    for rel in SCAN_FILES:
        path = scan_root / rel
        if not path.is_file():
            continue
        text = read_text_for(
            registry, scan_root, path,
            encoding="utf-8-sig", errors="replace",
        )
        decls = extract_const_decls(text, rel)
        decl_by_line = {int(d["line"]): d for d in decls}

        # R4: explicitly paired `(MSB, LSB)` field ranges. This verifies
        # method bit positions that scalar-constant extraction cannot encode.
        for lineno, line in enumerate(text.splitlines(), start=1):
            field_match = HEADER_FIELD_RE.match(line)
            if not field_match:
                continue
            ours = (int(field_match.group(1)), int(field_match.group(2)))
            macro_name = field_match.group(3)
            info = macros.get(macro_name)
            scan = {"file": rel, "line": lineno, "value": list(ours), "name": macro_name}
            if info is None:
                add(_entry("field-range", macro_name, scan, None, "unresolved", "macro not found in searched headers"))
                continue
            expr = str(info.get("form", ""))
            # Header field ranges are retained as the original macro expression
            # in `value`-less entries; reload its source line for exact parsing.
            header_path = Path(ref) / "class" / str(info["file"]).split("/")[-1]
            if not header_path.is_file():
                add(_entry("field-range", macro_name, scan, info, "unresolved", "header file unavailable"))
                continue
            header_lines = header_path.read_text(encoding="utf-8-sig", errors="replace").splitlines()
            header_line = header_lines[int(info["line"]) - 1]
            range_match = re.search(r"\s(\d+)\s*:\s*(\d+)\s*$", header_line)
            if not range_match:
                add(_entry("field-range", macro_name, scan, info, "unresolved", f"header form is {expr}"))
            elif ours == (int(range_match.group(1)), int(range_match.group(2))):
                add(_entry("field-range", macro_name, scan, info, "match"))
            else:
                add(_entry("field-range", macro_name, scan, info, "mismatch",
                           f"ours={ours[0]}:{ours[1]} header={range_match.group(1)}:{range_match.group(2)}"))

        # R1: NV-macros declared as consts in our sources.
        for decl in decls:
            name = str(decl["name"])
            if not name.startswith("NV"):
                continue
            info = macros.get(name)
            scan = {"file": rel, "line": decl["line"], "value": decl["value"], "name": name}
            if info is None:
                add(_entry("const", name, scan, None, "unresolved", "macro not found in searched headers"))
            elif info["value"] is None:
                add(_entry("const", name, scan, info, "unresolved", f"header form is {info['form']} (no scalar value)"))
            elif int(info["value"]) == int(decl["value"]):  # type: ignore[arg-type]
                add(_entry("const", name, scan, info, "match"))
            else:
                add(_entry("const", name, scan, info, "mismatch",
                           f"ours={decl['value']:#x} header={int(info['value']):#x}"))  # type: ignore[arg-type]

        # R3: class-id consts (CLASS/ROOT/DISP) by value lookup.
        for decl in decls:
            name = str(decl["name"])
            if name not in CLASS_CONST_NAMES:
                continue
            value = int(decl["value"])  # type: ignore[arg-type]
            scan = {"file": rel, "line": decl["line"], "value": value, "name": name}
            candidates = value_to_macros.get(value, [])
            lookup_value = value
            if not candidates and value > 0xFFFF:
                lookup_value = value >> 16
                candidates = value_to_macros.get(lookup_value, [])
            if candidates:
                chosen = sorted(candidates)[0]
                add(_entry(
                    "class-id", chosen, scan, macros[chosen], "match",
                    f"value {value:#x}" + (f" >>16 = {lookup_value:#x}" if lookup_value != value else ""),
                ))
            else:
                add(_entry("class-id", name, scan, None, "unresolved",
                           f"no header macro with value {value:#x}"))

        # R2: // source: comments pairing macros with following consts.
        lines = text.splitlines()
        for idx, line in enumerate(lines):
            source_match = SOURCE_COMMENT_RE.search(line)
            if not source_match:
                continue
            tokens = MACRO_TOKEN_RE.findall(source_match.group(1))
            full_macros = [t for t in tokens if t.startswith("NV")]
            following: List[Dict[str, object]] = []
            lookahead = idx + 1
            while lookahead < len(lines) and lookahead <= idx + 6:
                if int(lookahead + 1) in decl_by_line:
                    following.append(decl_by_line[lookahead + 1])
                    if len(following) >= len(full_macros):
                        break
                lookahead += 1
            if len(full_macros) != len(following) or not full_macros:
                for macro_name in full_macros:
                    scan = {"file": rel, "line": idx + 1, "value": None, "name": macro_name}
                    info = macros.get(macro_name)
                    add(_entry("source-comment", macro_name, scan, info, "unresolved",
                               "no unambiguous paired const decl after source comment"))
                continue
            for macro_name, decl in zip(full_macros, following):
                scan = {"file": rel, "line": decl["line"], "value": decl["value"], "name": decl["name"]}
                info = macros.get(macro_name)
                if info is None:
                    add(_entry("source-comment", macro_name, scan, None, "unresolved", "macro not found in searched headers"))
                elif info["value"] is None:
                    add(_entry("source-comment", macro_name, scan, info, "unresolved",
                               f"header form is {info['form']} (no scalar value)"))
                elif int(info["value"]) == int(decl["value"]):  # type: ignore[arg-type]
                    add(_entry("source-comment", macro_name, scan, info, "match"))
                else:
                    add(_entry("source-comment", macro_name, scan, info, "mismatch",
                               f"ours={decl['value']:#x} header={int(info['value']):#x}"))  # type: ignore[arg-type]

    mismatches = [e for e in entries if e["status"] == "mismatch"]
    unresolved = [e for e in entries if e["status"] == "unresolved"]
    matches = [e for e in entries if e["status"] == "match"]
    return {
        "ok": not mismatches,
        "ref_missing": False,
        "checked": len(entries),
        "mismatches": mismatches,
        "unresolved": unresolved,
        "matches": matches,
    }


def _print_text_report(report: Dict[str, object]) -> None:
    if report.get("ref_missing"):
        print("[SKIP] EVO constants audit: ref-missing (reference header tree not found)")
        return
    status = "PASS" if report["ok"] else "FAIL"
    print(
        f"[{status}] EVO constants: checked={report['checked']} "
        f"matches={len(report['matches'])} mismatches={len(report['mismatches'])} "
        f"unresolved={len(report['unresolved'])}"
    )
    for entry in report["mismatches"]:
        print(f"  [MISMATCH] {entry['macro']} scan={entry['scan']} header={entry['header']}")
    for entry in report["unresolved"]:
        print(f"  [UNRESOLVED] {entry['macro']} scan={entry['scan']} note={entry['note']}")


def render_markdown(report: Dict[str, object]) -> str:
    """Markdown audit summary for docs/EVO_CONSTANTS_AUDIT.md."""
    lines = [
        "# EVO Constants Audit",
        "",
        "Static cross-check by `tools/audit_evo_constants.py` against the "
        "open reference headers. Evidence tag: `[A]` static mechanical "
        "audit. Regenerate with: `python3 tools/audit_evo_constants.py "
        "--write-doc docs/EVO_CONSTANTS_AUDIT.md`.",
        "",
    ]
    if report.get("ref_missing"):
        lines.append("Result: **SKIP (ref-missing)** — reference header tree not found.")
        lines.append("")
        return "\n".join(lines)
    lines.append(
        f"Result: **{'PASS' if report['ok'] else 'FAIL'}** — "
        f"checked={report['checked']} matches={len(report['matches'])} "
        f"mismatches={len(report['mismatches'])} unresolved={len(report['unresolved'])}"
    )
    lines.append("")
    lines.append("## Mismatches")
    lines.append("")
    if report["mismatches"]:
        lines.append("| Macro | Scan site | Ours | Header | Header site |")
        lines.append("|---|---|---|---|---|")
        for entry in report["mismatches"]:
            scan, header = entry["scan"], entry["header"] or {}
            lines.append(
                f"| `{entry['macro']}` | `{scan.get('file')}:{scan.get('line')}` | "
                f"{scan.get('value')} | {header.get('value')} | "
                f"`{header.get('file')}:{header.get('line')}` |"
            )
    else:
        lines.append("None — no real mismatches found.")
    lines.append("")
    lines.append("## Matches")
    lines.append("")
    lines.append("| Macro | Scan site | Value | Header site |")
    lines.append("|---|---|---|---|")
    for entry in report["matches"]:
        scan, header = entry["scan"], entry["header"] or {}
        lines.append(
            f"| `{entry['macro']}` | `{scan.get('file')}:{scan.get('line')}` | "
            f"{scan.get('value')} | `{header.get('file')}:{header.get('line')}` |"
        )
    lines.append("")
    lines.append("## Unresolved")
    lines.append("")
    if report["unresolved"]:
        lines.append("| Macro | Scan site | Note |")
        lines.append("|---|---|---|")
        for entry in report["unresolved"]:
            scan = entry["scan"]
            lines.append(
                f"| `{entry['macro']}` | `{scan.get('file')}:{scan.get('line')}` | "
                f"{str(entry['note']).replace('|', chr(92) + '|')} |"
            )
    else:
        lines.append("None.")
    lines.append("")
    return "\n".join(lines)


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Cross-check EVO/display constants against open reference headers."
    )
    parser.add_argument("--root", default=None, help="tree to scan (default: repo root)")
    parser.add_argument("--ref-root", default=None,
                        help="reference headers root (default: ~/nvdriver-ref/...)")
    parser.add_argument("--json", action="store_true", help="print JSON report")
    parser.add_argument("--write-doc", metavar="PATH", default=None,
                        help="write the Markdown audit summary to PATH")
    args = parser.parse_args(argv)

    report = audit_evo_constants(
        Path(args.root) if args.root else None,
        Path(args.ref_root) if args.ref_root else None,
    )
    if args.write_doc:
        out = Path(args.write_doc)
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(render_markdown(report), encoding="utf-8")
    if args.json:
        print(json.dumps(report, indent=2))
    elif not args.write_doc:
        _print_text_report(report)
    else:
        print(f"wrote {args.write_doc}")
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
