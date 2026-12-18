#!/usr/bin/env python3
"""Control Panel ABI coverage auditor.

Mechanically reports, for every ``pub const KMD_*`` escape ID declared
in ``src/common/abi/src/``:

(a) whether typed request/response codec struct(s) or ``Wire``
    helpers exist in ``src/common/abi/src/`` — matched by derived
    PascalCase struct names (full and GET/QUERY-verb-dropped
    variants, e.g. ``KMD_CUDA_GET_P2P_CAPS`` -> ``KmdCudaP2pCaps``),
    by doc comments that name the escape ID directly above a
    ``pub struct``, and by ``one_dword_query_wire!(Struct, field,
    "KMD_...")`` macro invocations (which generate the struct/Wire
    impl with no literal `pub struct` text). `pub const KMD_X =
    KMD_Y` alias consts inherit the target's codec evidence and are
    rendered as aliases, not gaps;
(b) whether ``kernel-wddm/src/dxgk.rs`` and/or
    ``src/nvidia/src/rmapi/mod.rs`` reference/handle the escape ID;
(c) whether ``apps/nvdriver-cpl/src/`` references it and whether it
    actively invokes it (an ``esc_id::KMD_*`` argument within a few
    lines of a ``query_escape`` call).

Gaps are classified per escape ID as ``codec_missing``,
``kernel_missing``, ``cpl_missing`` (no CPL reference at all), or
``cpl_reference_only`` (referenced but never invoked via
``query_escape``). A record with no gaps is fully covered.

Evidence tag: ``[A]`` static mechanical audit only — not runtime
``[V]``/``[H]`` verification.

Usage:
    python3 tools/audit_cpl_abi.py [--json] [--markdown <path>]
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional, Tuple

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_DXGK_REL = "kernel-wddm/src/dxgk.rs"
DEFAULT_RMAPI_REL = "src/nvidia/src/rmapi/mod.rs"
DEFAULT_ABI_DIR = REPO_ROOT / "src" / "common" / "abi" / "src"
DEFAULT_DXGK = REPO_ROOT / DEFAULT_DXGK_REL
DEFAULT_RMAPI = REPO_ROOT / DEFAULT_RMAPI_REL
DEFAULT_CPL_DIR = REPO_ROOT / "apps" / "nvdriver-cpl" / "src"

sys.path.insert(0, str(Path(__file__).resolve().parent))

from source_pin_registry import load_registry  # noqa: E402

HIGHLIGHTED_ESCAPES = [
    "KMD_GET_PCI_LOCATION",
    "KMD_QUERY_NVENC_CAPS",
    "KMD_CUDA_GET_P2P_CAPS",
]

ESCAPE_CONST_RE = re.compile(r"pub const (KMD_[A-Z0-9_]+)\s*:\s*u32\s*=\s*([^;]+);")
PUB_CONST_RE = re.compile(r"^\s*pub const\b")
PUB_STRUCT_RE = re.compile(r"pub struct ([A-Z][A-Za-z0-9_]*)")


def _line_of(text: str, offset: int) -> int:
    return text.count("\n", 0, offset) + 1


def derive_codec_candidates(escape_id: str) -> List[str]:
    """PascalCase codec struct-name variants for a KMD_* escape ID."""
    segments = escape_id.split("_")[1:]  # drop the KMD prefix

    def pascal(segs: List[str]) -> str:
        return "".join(s[:1].upper() + s[1:].lower() for s in segs if s)

    candidates = ["Kmd" + pascal(segments)]
    no_verb = [s for s in segments if s not in ("GET", "QUERY")]
    if no_verb != segments:
        candidates.append("Kmd" + pascal(no_verb))
    seen: List[str] = []
    for cand in candidates:
        if cand not in seen:
            seen.append(cand)
    return seen


MACRO_WIRE_RE = re.compile(
    r"\bone_dword_query_wire!\s*\(\s*([A-Za-z_][A-Za-z0-9_]*)\s*,\s*"
    r"([A-Za-z_][A-Za-z0-9_]*)\s*,\s*\"([^\"]+)\"\s*\)"
)
ALIAS_VALUE_RE = re.compile(r"^KMD_[A-Z0-9_]+$")


def extract_escape_ids(text: str, source_name: str) -> List[Dict[str, object]]:
    """Every `pub const KMD_*` declaration in one source text."""
    found = []
    for lineno, line in enumerate(text.splitlines(), start=1):
        match = ESCAPE_CONST_RE.search(line)
        if match:
            value = match.group(2).strip()
            found.append(
                {
                    "escape_id": match.group(1),
                    "value": value,
                    # `pub const KMD_X: u32 = KMD_Y;` is an intentional
                    # alias of KMD_Y, not an independent escape ID.
                    "alias_of": value if ALIAS_VALUE_RE.match(value) else None,
                    "file": source_name,
                    "line": lineno,
                }
            )
    return found


def find_token_refs(text: str, source_name: str, token: str) -> List[Dict[str, object]]:
    pattern = re.compile(rf"\b{re.escape(token)}\b")
    return [
        {"file": source_name, "line": lineno}
        for lineno, line in enumerate(text.splitlines(), start=1)
        if pattern.search(line)
    ]


def find_codec_evidence(
    escape_id: str, abi_texts: Dict[str, str]
) -> Tuple[List[str], List[str]]:
    """(codec struct names, evidence strings) for one escape ID."""
    structs: List[str] = []
    evidence: List[str] = []

    def note_struct(name: str, where: str) -> None:
        if name not in structs:
            structs.append(name)
        marker = f"struct:{name}@{where}"
        if marker not in evidence:
            evidence.append(marker)

    for source_name in sorted(abi_texts):
        text = abi_texts[source_name]
        lines = text.splitlines()
        # Macro-generated codecs: `one_dword_query_wire!(Struct, field,
        # "KMD_...")` expands to a pub struct + Wire impl that no
        # literal `pub struct` scan can see. Parse the string-literal
        # escape ID generically (no per-name special cases).
        for macro_match in MACRO_WIRE_RE.finditer(text):
            struct_name, _field, macro_escape = macro_match.groups()
            if macro_escape == escape_id:
                note_struct(
                    struct_name,
                    f"{source_name}:{_line_of(text, macro_match.start())}",
                )
                marker = (
                    f"macro_wire:{struct_name}@{source_name}:"
                    f"{_line_of(text, macro_match.start())}"
                )
                if marker not in evidence:
                    evidence.append(marker)
        refs = find_token_refs(text, source_name, escape_id)
        for ref in refs:
            lineno = ref["line"]
            line_text = lines[lineno - 1]
            if PUB_CONST_RE.search(line_text):
                continue  # the declaration (or an alias const) itself
            if not line_text.strip().startswith("//"):
                continue  # code mention (e.g. a header test) is not a codec
            marker = f"doc_reference@{source_name}:{lineno}"
            if marker not in evidence:
                evidence.append(marker)
            for ahead in range(lineno, min(lineno + 7, len(lines))):
                struct_match = PUB_STRUCT_RE.search(lines[ahead])
                if struct_match:
                    note_struct(
                        struct_match.group(1),
                        f"{source_name}:{ahead + 1}",
                    )
                    break
        for candidate in derive_codec_candidates(escape_id):
            struct_re = re.compile(rf"\bpub struct {re.escape(candidate)}\b")
            wire_re = re.compile(rf"\bimpl Wire for {re.escape(candidate)}\b")
            for lineno, line in enumerate(lines, start=1):
                if struct_re.search(line):
                    note_struct(candidate, f"{source_name}:{lineno}")
                if wire_re.search(line):
                    marker = f"wire_impl:{candidate}@{source_name}:{lineno}"
                    if marker not in evidence:
                        evidence.append(marker)
    return sorted(structs), evidence


def find_cpl_invokes(
    escape_id: str, cpl_texts: Dict[str, str]
) -> List[Dict[str, object]]:
    """CPL reference sites that actively invoke via query_escape.

    A site counts as an invocation when a `query_escape` call appears
    on the reference line or within the 3 lines above it (the real
    CPL passes the escape ID on its own argument line).
    """
    pattern = re.compile(rf"\b{re.escape(escape_id)}\b")
    invokes: List[Dict[str, object]] = []
    for source_name in sorted(cpl_texts):
        lines = cpl_texts[source_name].splitlines()
        for idx, line in enumerate(lines):
            if not pattern.search(line):
                continue
            window = lines[max(0, idx - 3) : idx + 1]
            if any("query_escape" in w for w in window):
                invokes.append({"file": source_name, "line": idx + 1})
    return invokes


def analyze_escape_ids(
    abi_texts: Dict[str, str],
    dxgk_text: str,
    dxgk_label: str,
    rmapi_text: str,
    rmapi_label: str,
    cpl_texts: Dict[str, str],
) -> Dict[str, object]:
    """Pure-text core: coverage records + summary for all KMD_* IDs."""
    declarations: List[Dict[str, object]] = []
    for source_name in sorted(abi_texts):
        declarations.extend(extract_escape_ids(abi_texts[source_name], source_name))

    # First pass: direct codec evidence per escape ID.
    evidence_by_id: Dict[str, Tuple[List[str], List[str]]] = {}
    for decl in declarations:
        evidence_by_id[str(decl["escape_id"])] = find_codec_evidence(
            str(decl["escape_id"]), abi_texts
        )

    records: List[Dict[str, object]] = []
    for decl in declarations:
        escape_id = decl["escape_id"]
        structs, evidence = evidence_by_id[str(escape_id)]
        # Alias consts (`= KMD_OTHER`) share the target's codec: inherit
        # its evidence instead of reporting a codec gap for the alias.
        alias_of = decl.get("alias_of")
        if alias_of and not evidence:
            target_structs, target_evidence = evidence_by_id.get(
                str(alias_of), ([], [])
            )
            if target_evidence:
                structs = list(target_structs)
                evidence = [*evidence, f"alias_of:{alias_of}"]
        dxgk_refs = find_token_refs(dxgk_text, dxgk_label, escape_id)
        rmapi_refs = find_token_refs(rmapi_text, rmapi_label, escape_id)
        cpl_refs: List[Dict[str, object]] = []
        for source_name in sorted(cpl_texts):
            cpl_refs.extend(find_token_refs(cpl_texts[source_name], source_name, escape_id))
        cpl_invokes = find_cpl_invokes(escape_id, cpl_texts)

        gaps: List[str] = []
        if not evidence:
            gaps.append("codec_missing")
        if not dxgk_refs and not rmapi_refs:
            gaps.append("kernel_missing")
        if not cpl_invokes:
            gaps.append("cpl_reference_only" if cpl_refs else "cpl_missing")

        records.append(
            {
                **decl,
                "codec": {
                    "exists": bool(evidence),
                    "structs": structs,
                    "evidence": evidence,
                },
                "kernel": {
                    "dxgk_refs": dxgk_refs,
                    "rmapi_refs": rmapi_refs,
                    "handled": bool(dxgk_refs or rmapi_refs),
                },
                "cpl": {
                    "refs": cpl_refs,
                    "invokes": cpl_invokes,
                    "invokes_escape": bool(cpl_invokes),
                },
                "gaps": gaps,
                "covered": not gaps,
            }
        )

    gap_counts: Dict[str, int] = {}
    for record in records:
        for gap in record["gaps"]:
            gap_counts[gap] = gap_counts.get(gap, 0) + 1
    summary = {
        "total": len(records),
        "codec_exists": sum(1 for r in records if r["codec"]["exists"]),
        "kernel_handled": sum(1 for r in records if r["kernel"]["handled"]),
        "cpl_invokes": sum(1 for r in records if r["cpl"]["invokes_escape"]),
        "fully_covered": sum(1 for r in records if r["covered"]),
        "gap_counts": gap_counts,
    }
    return {"escapes": records, "summary": summary}


def _read_texts(root: Path, subdir: Path) -> Dict[str, str]:
    texts: Dict[str, str] = {}
    for path in sorted(Path(subdir).rglob("*.rs")):
        try:
            rel = path.resolve().relative_to(Path(root).resolve()).as_posix()
        except (ValueError, TypeError):
            rel = str(path)
        texts[rel] = path.read_text(encoding="utf-8-sig", errors="replace")
    return texts


def _display_path(path: Path, root: Path) -> str:
    try:
        return Path(path).resolve().relative_to(Path(root).resolve()).as_posix()
    except (ValueError, TypeError):
        return str(path)


def build_report(
    abi_dir: Optional[Path] = None,
    dxgk_path: Optional[Path] = None,
    rmapi_path: Optional[Path] = None,
    cpl_dir: Optional[Path] = None,
    repo_root: Optional[Path] = None,
) -> Dict[str, object]:
    root = Path(repo_root) if repo_root is not None else REPO_ROOT
    abi_dir = Path(abi_dir) if abi_dir is not None else DEFAULT_ABI_DIR
    registry = load_registry(root)
    if dxgk_path is None:
        dxgk_label = DEFAULT_DXGK_REL
        dxgk_text = registry.read_logical_source(root, DEFAULT_DXGK_REL)
    else:
        dxgk_path = Path(dxgk_path)
        dxgk_label = _display_path(dxgk_path, root)
        dxgk_text = dxgk_path.read_text(encoding="utf-8-sig", errors="replace")
    if rmapi_path is None:
        rmapi_label = DEFAULT_RMAPI_REL
        rmapi_text = registry.read_logical_source(root, DEFAULT_RMAPI_REL)
    else:
        rmapi_path = Path(rmapi_path)
        rmapi_label = _display_path(rmapi_path, root)
        rmapi_text = rmapi_path.read_text(encoding="utf-8-sig", errors="replace")
    cpl_dir = Path(cpl_dir) if cpl_dir is not None else DEFAULT_CPL_DIR

    abi_texts = _read_texts(root, abi_dir)
    cpl_texts = _read_texts(root, cpl_dir)
    analysis = analyze_escape_ids(
        abi_texts,
        dxgk_text,
        dxgk_label,
        rmapi_text,
        rmapi_label,
        cpl_texts,
    )
    by_id = {r["escape_id"]: r for r in analysis["escapes"]}
    return {
        "tool": "tools/audit_cpl_abi.py",
        "evidence": "[A] static mechanical audit (not runtime [V]/[H] verification)",
        "sources": {
            "abi_dir": _display_path(abi_dir, root),
            "dxgk": dxgk_label,
            "rmapi": rmapi_label,
            "cpl_dir": _display_path(cpl_dir, root),
        },
        "highlighted": [by_id[name] for name in HIGHLIGHTED_ESCAPES if name in by_id],
        **analysis,
    }


def _refs_text(refs: List[Dict[str, object]]) -> str:
    if not refs:
        return "none"
    return ", ".join(f"{r['file']}:{r['line']}" for r in refs)


def render_markdown(report: Dict[str, object]) -> str:
    summary = report["summary"]
    lines: List[str] = []
    lines.append("# Control Panel ABI Coverage Audit")
    lines.append("")
    lines.append(
        "Machine-generated by `tools/audit_cpl_abi.py` from static source "
        "scanning. Evidence tag: `[A]` (static mechanical audit) — not "
        "runtime `[V]` or bare-metal `[H]` verification."
    )
    lines.append("")
    lines.append("## Methodology")
    lines.append("")
    lines.append(
        "- Escape IDs: every `pub const KMD_*` in " + "`src/common/abi/src/`."
    )
    lines.append(
        "- Codec evidence: derived PascalCase `pub struct` / `impl Wire` "
        "names (full and GET/QUERY-dropped variants) in the ABI crate, "
        "plus doc comments naming the escape ID above a struct."
    )
    lines.append(
        "- Kernel handling: token references in `kernel-wddm/src/dxgk.rs` "
        "and/or `src/nvidia/src/rmapi/mod.rs`."
    )
    lines.append(
        "- CPL invocation: `esc_id::KMD_*` within 3 lines of a "
        "`query_escape` call in `apps/nvdriver-cpl/src/`."
    )
    lines.append("")
    lines.append("## Summary")
    lines.append("")
    lines.append(f"- Total `KMD_*` escape IDs: {summary['total']}")
    lines.append(f"- With codec evidence: {summary['codec_exists']}")
    lines.append(f"- Handled in kernel (dxgk.rs and/or rmapi): {summary['kernel_handled']}")
    lines.append(f"- Actively invoked by CPL: {summary['cpl_invokes']}")
    lines.append(f"- Fully covered (codec + kernel + CPL invoke): {summary['fully_covered']}")
    for gap in ("codec_missing", "kernel_missing", "cpl_missing", "cpl_reference_only"):
        lines.append(f"- Gap `{gap}`: {summary['gap_counts'].get(gap, 0)}")
    lines.append("")
    lines.append("## Highlighted Gaps")
    lines.append("")
    lines.append("| Escape ID | Declared | Codec | Kernel refs | CPL invokes | Gaps |")
    lines.append("|---|---|---|---|---|---|")
    for rec in report["highlighted"]:
        codec = ", ".join(rec["codec"]["structs"]) or "none"
        kernel_refs = rec["kernel"]["dxgk_refs"] + rec["kernel"]["rmapi_refs"]
        lines.append(
            f"| `{rec['escape_id']}` | `{rec['file']}:{rec['line']}` | {codec} | "
            f"{_refs_text(kernel_refs)} | {_refs_text(rec['cpl']['invokes'])} | "
            f"{', '.join(rec['gaps']) or 'none'} |"
        )
    lines.append("")
    lines.append("## All Escape IDs")
    lines.append("")
    lines.append(
        "| Escape ID | Value | Codec structs | Kernel refs | CPL refs | CPL invokes | Gaps |"
    )
    lines.append("|---|---|---|---|---|---|---|")
    for rec in report["escapes"]:
        codec = ", ".join(rec["codec"]["structs"]) or "none"
        kernel_refs = rec["kernel"]["dxgk_refs"] + rec["kernel"]["rmapi_refs"]
        value = (
            f"alias of {rec['alias_of']}" if rec.get("alias_of") else rec["value"]
        )
        lines.append(
            f"| `{rec['escape_id']}` | `{value}` | {codec} | "
            f"{len(kernel_refs)} | {len(rec['cpl']['refs'])} | "
            f"{len(rec['cpl']['invokes'])} | {', '.join(rec['gaps']) or 'none'} |"
        )
    lines.append("")
    return "\n".join(lines)


def _print_text_summary(report: Dict[str, object]) -> None:
    summary = report["summary"]
    print(f"KMD_* escape IDs: {summary['total']}")
    print(f"  codec_exists={summary['codec_exists']} kernel_handled={summary['kernel_handled']} "
          f"cpl_invokes={summary['cpl_invokes']} fully_covered={summary['fully_covered']}")
    print(f"  gaps={summary['gap_counts']}")
    for rec in report["highlighted"]:
        print(f"  highlighted {rec['escape_id']}: gaps={rec['gaps'] or 'none'}")


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Audit Control Panel (nvdriver-cpl) ABI escape coverage."
    )
    parser.add_argument("--json", action="store_true", help="print JSON report")
    parser.add_argument("--markdown", metavar="PATH", default=None,
                        help="write markdown report")
    args = parser.parse_args(argv)

    try:
        report = build_report()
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
