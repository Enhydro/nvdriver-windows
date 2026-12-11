#!/usr/bin/env python3
"""klog tag dictionary auditor.

Scans ``kernel-wddm/src/**/*.rs`` for ``klog::record`` /
``klog::record_u64x2`` / ``klog::record_str`` calls whose first
argument is a byte-string tag literal (including multi-line calls
where the tag sits on a following line), plus calls through a
same-file ``const TAG: &[u8] = b"..."`` alias. Calls through a
function-parameter tag cannot be resolved statically and are
reported separately as unresolved.

``klog.rs`` verification ([A]): the three record functions take
``tag: &[u8]`` and write the whole slice — there is **no** 8-byte
tag limit or truncation anywhere in the writer or the readback
paths, and real call sites legitimately use tags up to 12 bytes.
The 8-byte rule is therefore reported as warnings (tags longer
than 8 bytes, and distinct tags sharing an 8-byte prefix), not as
failures. ``--strict-length`` additionally promotes those warnings
to check violations for callers that want the stricter convention.

Checks (--check): every resolved tag matches ``[A-Za-z0-9]+``;
with ``--strict-length``, also every tag is <= 8 bytes and no two
distinct tags share an 8-byte truncated form.

Usage:
    python3 tools/audit_klog_tags.py [--root <dir>] [--json]
        [--markdown <path>] [--check] [--strict-length]

Exit 0 on pass (or informational scan without --check when there
are no violations), 1 on check violations. Standard library only.
Evidence: ``[A]`` static audit.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional, Tuple

REPO_ROOT = Path(__file__).resolve().parent.parent
SCAN_REL = Path("kernel-wddm/src")
TAG_CHARSET_RE = re.compile(r"^[A-Za-z0-9]+$")
CONST_TAG_RE = re.compile(
    r"\bconst\s+([A-Za-z_][A-Za-z0-9_]*)\s*:\s*&\[u8(?:\s*;\s*\d+)?\]\s*=\s*b\"([^\"]*)\""
)
CALL_RE = re.compile(
    r"\bklog::(record_u64x2|record_str|record)\s*\((?:\s|//[^\n]*\n)*"
    r"(?:b\"(?P<literal>[^\"]*)\"|(?P<ident>[A-Za-z_][A-Za-z0-9_]*))"
)


def _line_of(text: str, offset: int) -> int:
    return text.count("\n", 0, offset) + 1


def extract_call_sites(text: str, source_name: str) -> Tuple[List[Dict[str, object]], List[Dict[str, object]]]:
    """(literal/const-resolved sites, unresolved call sites) for one file."""
    const_tags = {name: value for name, value in CONST_TAG_RE.findall(text)}
    lines = text.splitlines()
    sites: List[Dict[str, object]] = []
    unresolved: List[Dict[str, object]] = []
    for match in CALL_RE.finditer(text):
        kind = match.group(1)
        call_line = _line_of(text, match.start())
        literal = match.group("literal")
        ident = match.group("ident")
        if literal is not None:
            tag = literal
            tag_line = _line_of(text, match.start("literal"))
            resolved_via = "literal"
        elif ident in const_tags:
            tag = const_tags[ident]
            tag_line = _line_of(text, match.start("ident"))
            resolved_via = f"const:{ident}"
        else:
            unresolved.append(
                {
                    "file": source_name,
                    "line": call_line,
                    "kind": kind,
                    "argument": ident,
                }
            )
            continue
        doc_comment = None
        if call_line >= 2:
            above = lines[call_line - 2].strip()
            if above.startswith("//"):
                doc_comment = above
        sites.append(
            {
                "tag": tag,
                "kind": kind,
                "file": source_name,
                "line": call_line,
                "tag_line": tag_line,
                "doc_comment": doc_comment,
                "resolved_via": resolved_via,
            }
        )
    return sites, unresolved


def audit_klog_tags(root: Optional[Path] = None, strict_length: bool = False) -> Dict[str, object]:
    """Scan a tree's kernel-wddm sources and build the tag dictionary."""
    scan_root = Path(root) if root is not None else REPO_ROOT
    src_dir = scan_root / SCAN_REL
    all_sites: List[Dict[str, object]] = []
    unresolved: List[Dict[str, object]] = []
    if src_dir.is_dir():
        for path in sorted(src_dir.rglob("*.rs")):
            rel = path.relative_to(scan_root).as_posix()
            text = path.read_text(encoding="utf-8-sig", errors="replace")
            sites, unres = extract_call_sites(text, rel)
            all_sites.extend(sites)
            unresolved.extend(unres)
    all_sites.sort(key=lambda s: (str(s["tag"]), str(s["file"]), int(s["line"])))

    tags: Dict[str, Dict[str, object]] = {}
    for site in all_sites:
        entry = tags.setdefault(
            str(site["tag"]),
            {
                "tag": site["tag"],
                "bytes": len(str(site["tag"]).encode("utf-8")),
                "sites": [],
                "kinds": {},
            },
        )
        entry["sites"].append(site)  # type: ignore[union-attr]
        kinds: Dict[str, int] = entry["kinds"]  # type: ignore[assignment]
        kinds[str(site["kind"])] = kinds.get(str(site["kind"]), 0) + 1

    long_tags = [
        {"tag": tag, "bytes": info["bytes"], "sites": len(info["sites"])}
        for tag, info in sorted(tags.items())
        if int(info["bytes"]) > 8
    ]
    by_prefix: Dict[str, List[str]] = {}
    for tag in tags:
        by_prefix.setdefault(tag.encode("utf-8")[:8].decode("utf-8", errors="replace"), []).append(tag)
    truncation_collisions = [
        {"prefix": prefix, "tags": sorted(members)}
        for prefix, members in sorted(by_prefix.items())
        if len(members) > 1
    ]

    violations: List[str] = []
    for tag in sorted(tags):
        if not TAG_CHARSET_RE.match(tag):
            violations.append(f"tag {tag!r} is not [A-Za-z0-9]+")
    if strict_length:
        for entry in long_tags:
            violations.append(
                f"tag {entry['tag']!r} is {entry['bytes']} bytes (> 8) "
                f"at {entry['sites']} site(s)"
            )
        for collision in truncation_collisions:
            violations.append(
                f"tags {collision['tags']} share 8-byte truncated form "
                f"{collision['prefix']!r}"
            )

    return {
        "ok": not violations,
        "root": str(scan_root),
        "strict_length": strict_length,
        "tag_count": len(tags),
        "site_count": len(all_sites),
        "unresolved_call_count": len(unresolved),
        "unresolved_calls": unresolved,
        "tags": tags,
        "long_tags": long_tags,
        "truncation_collisions_8": truncation_collisions,
        "violations": violations,
        "note": (
            "klog.rs record/record_u64x2/record_str take tag: &[u8] and write "
            "the whole slice; no 8-byte limit or truncation exists in the "
            "writer or readback paths, so >8-byte tags and 8-byte-prefix "
            "collisions are warnings unless --strict-length is given."
        ),
    }


def render_markdown(report: Dict[str, object]) -> str:
    lines = [
        "# klog Tag Dictionary",
        "",
        "Static audit by `tools/audit_klog_tags.py`. Evidence tag: `[A]` "
        "static mechanical audit. " + str(report["note"]),
        "",
        f"- Unique tags: {report['tag_count']}",
        f"- Call sites resolved: {report['site_count']}",
        f"- Unresolved calls (parameter tags): {report['unresolved_call_count']}",
        f"- Tags longer than 8 bytes: {len(report['long_tags'])}",
        f"- 8-byte-prefix collisions: {len(report['truncation_collisions_8'])}",
        f"- Check violations: {len(report['violations'])}",
        "",
        "## Long Tags (>8 bytes)",
        "",
    ]
    if report["long_tags"]:
        lines.append("| Tag | Bytes | Sites |")
        lines.append("|---|---|---|")
        for entry in report["long_tags"]:
            lines.append(f"| `{entry['tag']}` | {entry['bytes']} | {entry['sites']} |")
    else:
        lines.append("None.")
    lines.append("")
    lines.append("## 8-Byte Truncation Collisions")
    lines.append("")
    if report["truncation_collisions_8"]:
        lines.append("| Prefix | Tags |")
        lines.append("|---|---|")
        for collision in report["truncation_collisions_8"]:
            tags = ", ".join(f"`{t}`" for t in collision["tags"])
            lines.append(f"| `{collision['prefix']}` | {tags} |")
    else:
        lines.append("None.")
    lines.append("")
    lines.append("## All Call Sites")
    lines.append("")
    lines.append("| Tag | Location | Kind | Doc comment above |")
    lines.append("|---|---|---|---|")
    sites = [
        site
        for info in report["tags"].values()
        for site in info["sites"]
    ]
    sites.sort(key=lambda s: (str(s["tag"]), str(s["file"]), int(s["line"])))
    for site in sites:
        doc = str(site["doc_comment"]).replace("|", "\\|") if site["doc_comment"] else ""
        lines.append(
            f"| `{site['tag']}` | `{site['file']}:{site['line']}` | {site['kind']} | {doc} |"
        )
    lines.append("")
    return "\n".join(lines)


def _print_text_report(report: Dict[str, object]) -> None:
    status = "PASS" if report["ok"] else "FAIL"
    print(
        f"[{status}] klog tags: unique={report['tag_count']} "
        f"sites={report['site_count']} unresolved={report['unresolved_call_count']} "
        f"long_tags={len(report['long_tags'])} "
        f"truncation_collisions_8={len(report['truncation_collisions_8'])} "
        f"violations={len(report['violations'])}"
    )
    for violation in report["violations"]:
        print(f"  - {violation}")


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Audit klog tag literals across kernel-wddm sources."
    )
    parser.add_argument("--root", default=None, help="tree to scan (default: repo root)")
    parser.add_argument("--json", action="store_true", help="print JSON report")
    parser.add_argument("--markdown", metavar="PATH", default=None,
                        help="write Markdown tag dictionary to PATH")
    parser.add_argument("--check", action="store_true",
                        help="exit 1 when check violations exist")
    parser.add_argument("--strict-length", action="store_true",
                        help="also fail --check on >8-byte tags / 8-byte collisions")
    args = parser.parse_args(argv)

    report = audit_klog_tags(
        Path(args.root) if args.root else None,
        strict_length=args.strict_length,
    )
    if args.markdown:
        out = Path(args.markdown)
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(render_markdown(report), encoding="utf-8")

    if args.json:
        print(json.dumps(report, indent=2))
    elif not args.markdown:
        _print_text_report(report)
    else:
        print(f"wrote {args.markdown}")

    if args.check and report["violations"]:
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
