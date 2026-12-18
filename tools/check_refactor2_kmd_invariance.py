#!/usr/bin/env python3
"""Host-only per-file invariance checker for the REFACTOR-2 KMD split.

Compares any two git revisions (base vs head/worktree) of one or more logical
kernel-wddm facade files and all source files owned by each facade after it is
split (`<path>.rs` plus `<path>/` submodules; nested facade roots win over
their parent directory).  Defaults are the five REFACTOR-2 targets:

    kernel-wddm/src/hw_exec.rs
    kernel-wddm/src/gsp_session.rs
    kernel-wddm/src/gsp_session/ampere.rs
    kernel-wddm/src/admin.rs
    kernel-wddm/src/vblank_chain.rs

For every logical file the checker fails on any change to:

1. **items and visibility** (`kind`, enclosing `impl` owner, name, visibility
   category `pub` / `pub(crate)` / `pub(super)` / `private`, plus the resolved
   visibility scope for non-private scopes).  Private and
   `pub(in crate::<facade>)`/facade-scoped `pub(super)` items are classified
   `private`; `pub` is never conflated with `pub(crate)`.  Struct fields are
   included as `field:<Struct>.<field>` items.  New private helper items may be
   allowed explicitly with `--allow-private-additions` for decomposition
   commits; removals, promotions, and all non-private changes still fail.
2. **facade exported surface**: top-level non-private declarations and public
   `pub use` re-exports in each facade root must match base, preserving the
   original module path surface.
3. **unsafe sites**: total covered + uncovered count and uncovered site
   identities (reuses `audit_unsafe_safety`).
4. **klog sites**: total site count, per-function site signatures and
   `klog::*` call counts (reuses `audit_klog_budget` scanners).

It also runs the committed IRQL, stack-frame and panic-site audits against
the head tree and requires `new == 0` / strict zero panic sites.  This checker
is host-only `[A]` prep and does not replace those audits.

Stdlib only; no VM/hardware claims.  Exit 0 iff every invariant holds, 1 on
any mismatch, 2 on input/git errors.

Usage:
    python3 tools/check_refactor2_kmd_invariance.py --base <rev>
        [--head <rev>|WORKTREE] [--repo <path>] [--root-file <path> ...]
        [--allow-private-additions] [--json]
"""

from __future__ import annotations

import argparse
import collections
import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Dict, Iterable, List, Optional, Set, Tuple

TOOLS_DIR = Path(__file__).resolve().parent
REPO_ROOT = TOOLS_DIR.parent
if str(TOOLS_DIR) not in sys.path:
    sys.path.insert(0, str(TOOLS_DIR))

import audit_irql_docs  # noqa: E402
import audit_kernel_stack_frames  # noqa: E402
import audit_klog_budget  # noqa: E402
import audit_panic_sites  # noqa: E402
import audit_unsafe_safety  # noqa: E402
from audit_panic_sites import strip_comments_and_strings  # noqa: E402

DEFAULT_ROOT_FILES = (
    "kernel-wddm/src/hw_exec.rs",
    "kernel-wddm/src/gsp_session.rs",
    "kernel-wddm/src/gsp_session/ampere.rs",
    "kernel-wddm/src/admin.rs",
    "kernel-wddm/src/vblank_chain.rs",
)
KMD_SRC_PREFIX = "kernel-wddm/src/"
KLOG_RS = "kernel-wddm/src/klog.rs"
AUDIT_TREES = (
    "kernel-wddm/src",
    "src/nvidia/src",
    "src/common/abi/src",
    "apps/nvdriver-cpl/src",
)
AUDIT_BASELINES = (
    "tools/irql_baseline.json",
    "tools/stack_frame_baseline.json",
    "tools/panic_sites_baseline.json",
)

VIS_RAW = r"pub(?:\s*\(\s*(?:crate|super|in\s+[^)]*)\s*\))?"
ITEM_RE = re.compile(
    r"^\s*(?P<vis>" + VIS_RAW + r")?\s*"
    r"(?P<quals>(?:(?:const|async|unsafe|default|extern)\s+)*)"
    r"(?P<kind>fn|struct|enum|union|type|trait|const|static)\s+"
    r"(?P<name>[A-Za-z_][A-Za-z0-9_]*)"
)
FIELD_RE = re.compile(
    r"^\s*(?P<vis>" + VIS_RAW + r")?\s*(?P<name>[A-Za-z_][A-Za-z0-9_]*)\s*:"
)
IMPL_RE = re.compile(r"^\s*(?:unsafe\s+)?impl\b")
USE_RE = re.compile(
    r"(?m)^\s*(?P<vis>pub(?:\s*\([^)]*\))?)\s+use\s+(?P<body>[^;]+);"
)
KLOG_CALL_RE = re.compile(r"\bklog::([A-Za-z_][A-Za-z0-9_]*)\s*\(")


def _git(repo: Path, args: List[str]) -> str:
    return subprocess.check_output(
        ["git", "-C", str(repo), *args], text=True, stderr=subprocess.PIPE
    )


def _resolve_rev(repo: Path, rev: str) -> str:
    return _git(repo, ["rev-parse", "--verify", f"{rev}^{{commit}}"]).strip()


def _read_text(repo: Path, rev: str, rel: str) -> str:
    if rev == "WORKTREE":
        return (repo / rel).read_text(encoding="utf-8", errors="replace")
    return _git(repo, ["show", f"{rev}:{rel}"])


def _list_kmd_files(repo: Path, rev: str) -> List[str]:
    if rev == "WORKTREE":
        root = repo / KMD_SRC_PREFIX.rstrip("/")
        if not root.is_dir():
            return []
        return sorted(
            path.relative_to(repo).as_posix()
            for path in root.rglob("*.rs")
        )
    out = _git(
        repo,
        ["ls-tree", "-r", "--name-only", rev, "--", KMD_SRC_PREFIX.rstrip("/")],
    )
    return sorted(
        line for line in out.splitlines() if line.startswith(KMD_SRC_PREFIX)
    )


def _normalize_root(root: str) -> str:
    root = root.replace("\\", "/")
    while root.startswith("./"):
        root = root[2:]
    return root


def _facade_dir(root: str) -> str:
    return root[:-3] + "/" if root.endswith(".rs") else root + "/"


def _discover_groups(
    repo: Path, rev: str, root_files: Iterable[str]
) -> Dict[str, List[str]]:
    roots = sorted({_normalize_root(r) for r in root_files})
    ordered = sorted(roots, key=lambda r: (-len(r), r))
    assignments: Dict[str, List[str]] = {r: [] for r in roots}
    for rel in _list_kmd_files(repo, rev):
        for root in ordered:
            if rel == root or rel.startswith(_facade_dir(root)):
                assignments[root].append(rel)
                break
    return {root: sorted(files) for root, files in assignments.items()}


def _read_files(repo: Path, rev: str, files: Iterable[str]) -> Dict[str, str]:
    return {rel: _read_text(repo, rev, rel) for rel in sorted(files)}


def _module_path(rel: str) -> str:
    if not rel.startswith(KMD_SRC_PREFIX) or not rel.endswith(".rs"):
        return "crate"
    stem = rel[len(KMD_SRC_PREFIX) : -3]
    parts = stem.split("/")
    if parts and parts[-1] == "mod":
        parts = parts[:-1]
    if not parts:
        return "crate"
    return "::".join(["crate", *parts])


def _parent_module(module: str) -> str:
    if module == "crate":
        return "crate"
    parts = module.split("::")
    if len(parts) <= 1:
        return "crate"
    return "::".join(parts[:-1])


def _resolve_visibility_path(module: str, raw_path: str) -> str:
    raw_path = re.sub(r"\s+", "", raw_path)
    if raw_path == "crate":
        return "crate"
    if raw_path.startswith("crate::"):
        return raw_path
    segments = module.split("::")
    for part in raw_path.split("::"):
        if part in ("", "self"):
            continue
        if part == "super":
            if segments and segments[-1] != "crate":
                segments = segments[:-1]
        else:
            segments.append(part)
    return "::".join(segments)


def _classify_visibility(
    vis_raw: Optional[str], module: str, group_root_module: str
) -> Tuple[str, str]:
    """Return (category, scope) with category in pub/pub(crate)/pub(super)/private.

    Effective visibility is normalized relative to the logical facade module:
    private, `pub(in crate::<facade>)`, and child-module `pub(super)` targeting
    the facade all classify as `private` (same effective scope as a private
    root item).  Restricted visibility targeting an ancestor outside the facade
    (e.g. `pub(super)` in `gsp_session/ampere.rs` targeting `gsp_session`)
    classifies as `pub(super)` with that resolved scope.
    """
    if not vis_raw:
        return "private", ""
    vis = re.sub(r"\s+", "", vis_raw)
    if vis == "pub":
        return "pub", ""
    if vis == "pub(crate)":
        return "pub(crate)", ""
    target: Optional[str] = None
    if vis == "pub(super)":
        target = _parent_module(module)
    else:
        match = re.match(r"pub\(in(.+)\)$", vis)
        if match is not None:
            target = _resolve_visibility_path(module, match.group(1))
    if target is None:
        return "private", ""
    if target == "crate":
        return "pub(crate)", ""
    if target == group_root_module or target.startswith(group_root_module + "::"):
        return "private", ""
    return "pub(super)", target


def _norm_ws(text: str) -> str:
    return re.sub(r"\s+", " ", text.strip())


def _scan_items(
    rel: str, raw: str, group_root_rel: str
) -> Tuple[List[Dict[str, str]], List[Dict[str, str]]]:
    """Parse named items (and struct fields) with effective visibility."""
    module = _module_path(rel)
    group_root = _module_path(group_root_rel)
    cleaned = strip_comments_and_strings(raw)
    lines = cleaned.splitlines()
    items: List[Dict[str, str]] = []
    fields: List[Dict[str, str]] = []
    depth = 0
    current_impl: Optional[str] = None
    impl_header_lines: List[str] = []
    pending_struct: Optional[str] = None
    current_struct: Optional[str] = None
    impl_collecting = False

    for line in lines:
        stripped = line.strip()
        if depth == 0 and IMPL_RE.match(line):
            impl_collecting = True
            impl_header_lines = [line.split("{", 1)[0]]
            current_impl = _norm_ws(impl_header_lines[0])
        elif impl_collecting and depth == 0 and "{" not in line:
            if stripped and not stripped.startswith("#"):
                impl_header_lines.append(line.split("{", 1)[0])
                current_impl = _norm_ws(" ".join(impl_header_lines))
        if "{" in line and impl_collecting:
            impl_collecting = False

        if depth == 0 or (depth == 1 and current_impl is not None):
            match = ITEM_RE.match(line)
            if match is not None:
                vis_raw = match.group("vis")
                kind = match.group("kind")
                name = match.group("name")
                category, scope = _classify_visibility(
                    vis_raw, module, group_root
                )
                owner = current_impl if depth == 1 and current_impl else ""
                items.append(
                    {
                        "kind": kind,
                        "owner": owner,
                        "name": name,
                        "visibility": category,
                        "scope": scope,
                    }
                )
                if kind == "struct":
                    pending_struct = name

        if current_struct is not None and depth == 1:
            field_match = FIELD_RE.match(line)
            if field_match is not None:
                vis_raw = field_match.group("vis")
                name = field_match.group("name")
                if name not in ("where",):
                    category, scope = _classify_visibility(
                        vis_raw, module, group_root
                    )
                    fields.append(
                        {
                            "kind": "field",
                            "owner": current_struct,
                            "name": name,
                            "visibility": category,
                            "scope": scope,
                        }
                    )

        opens = line.count("{")
        closes = line.count("}")
        depth += opens - closes
        if pending_struct is not None and depth > 0:
            current_struct = pending_struct
            pending_struct = None
        if depth == 0:
            current_impl = None
            impl_collecting = False
            current_struct = None
            pending_struct = None
    return items, fields


def _parse_use_names(body: str) -> List[str]:
    names: List[str] = []
    body = body.strip()
    if not body:
        return names
    if "{" in body and "}" in body:
        brace_start = body.find("{")
        brace_end = body.rfind("}")
        prefix = body[:brace_start].rstrip(": ")
        inner = body[brace_start + 1 : brace_end]
        for piece in inner.split(","):
            piece = piece.strip()
            if not piece:
                continue
            name = piece.split(" as ")[-1].strip() if " as " in piece else piece.split("::")[-1].strip()
            if name == "self" and prefix:
                name = prefix.split("::")[-1]
            if name:
                names.append(name)
        return names
    for piece in body.split(","):
        piece = piece.strip()
        if not piece:
            continue
        name = piece.split(" as ")[-1].strip() if " as " in piece else piece.split("::")[-1].strip()
        if name:
            names.append(name)
    return names


def _facade_surface(raw: str, rel: str) -> List[Tuple[str, str, str]]:
    """(name, visibility, scope) for top-level non-private items and pub uses."""
    module = _module_path(rel)
    items, _fields = _scan_items(rel, raw, rel)
    surface: List[Tuple[str, str, str]] = []
    for item in items:
        if item["owner"] == "" and item["visibility"] != "private":
            surface.append((item["name"], item["visibility"], item["scope"]))
    cleaned = strip_comments_and_strings(raw)
    for match in USE_RE.finditer(cleaned):
        raw_vis = match.group("vis")
        category, scope = _classify_visibility(raw_vis, module, module)
        for name in _parse_use_names(match.group("body")):
            if category != "private":
                surface.append((name, category, scope))
    return sorted(surface)


def _item_inventory(files: Dict[str, str], root: str) -> Dict[str, object]:
    items: List[Dict[str, str]] = []
    surface: Optional[List[Tuple[str, str, str]]] = None
    for rel, raw in sorted(files.items()):
        parsed_items, parsed_fields = _scan_items(rel, raw, root)
        items.extend(parsed_items)
        items.extend(parsed_fields)
        if rel == root:
            surface = _facade_surface(raw, rel)
    if surface is None:
        surface = []
    return {"items": items, "surface": surface}


def _item_key(item: Dict[str, str]) -> Tuple[str, str, str]:
    return (
        str(item["kind"]),
        str(item["owner"]),
        str(item["name"]),
    )


def _item_visibility(item: Dict[str, str]) -> Tuple[str, str]:
    return (str(item["visibility"]), str(item["scope"]))


def _compare_items(
    base_items: List[Dict[str, str]],
    head_items: List[Dict[str, str]],
    failures: List[str],
    allow_private_additions: bool,
) -> None:
    base_map: Dict[Tuple[str, str, str], collections.Counter] = {}
    head_map: Dict[Tuple[str, str, str], collections.Counter] = {}
    for item in base_items:
        base_map.setdefault(_item_key(item), collections.Counter())[
            _item_visibility(item)
        ] += 1
    for item in head_items:
        head_map.setdefault(_item_key(item), collections.Counter())[
            _item_visibility(item)
        ] += 1
    for key in sorted(set(base_map) | set(head_map)):
        base_vis = base_map.get(key, collections.Counter())
        head_vis = head_map.get(key, collections.Counter())
        if not base_vis:
            if allow_private_additions and all(v == ("private", "") for v in head_vis):
                continue
            failures.append(
                f"  added item {key[0]} {key[1]}.{key[2]} visibility="
                f"{sorted(head_vis.elements())}"
            )
            continue
        if not head_vis:
            failures.append(
                f"  removed item {key[0]} {key[1]}.{key[2]} visibility="
                f"{sorted(base_vis.elements())}"
            )
            continue
        if base_vis != head_vis:
            failures.append(
                f"  visibility changed for {key[0]} {key[1]}.{key[2]}: "
                f"base={sorted(base_vis.elements())} "
                f"head={sorted(head_vis.elements())}"
            )


def _unsafe_inventory(files: Dict[str, str]) -> Dict[str, object]:
    total = 0
    uncovered: List[Tuple[str, str]] = []
    for rel, raw in sorted(files.items()):
        total += audit_unsafe_safety.covered_count(raw, rel)
        for site in audit_unsafe_safety.scan_text(raw, rel):
            uncovered.append((str(site["kind"]), str(site["text"])))
    return {"total": total, "uncovered": sorted(uncovered)}


def _klog_inventory(
    repo: Path, rev: str, files: Dict[str, str]
) -> Dict[str, object]:
    with tempfile.TemporaryDirectory(prefix="refactor2-klog-inv-") as tmp:
        root = Path(tmp)
        materialized = dict(files)
        try:
            materialized[KLOG_RS] = _read_text(repo, rev, KLOG_RS)
        except (subprocess.CalledProcessError, FileNotFoundError):
            pass
        for rel, text in materialized.items():
            path = root / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8")
        noisy = audit_klog_budget.noisy_tags(root)
        per_fn: Dict[str, List[Tuple[str, str, bool, bool]]] = {}
        site_count = 0
        for rel in sorted(files):
            path = root / rel
            sites, _violations = audit_klog_budget.scan_file(root, path, noisy)
            for site in sites:
                fn = str(site["fn"])
                sig = (
                    str(site["api"]),
                    str(site["tag"]),
                    bool(site["in_loop"]),
                    bool(site["guarded"]),
                )
                per_fn.setdefault(fn, []).append(sig)
                site_count += 1
        klog_calls: collections.Counter = collections.Counter()
        for raw in files.values():
            cleaned = strip_comments_and_strings(raw)
            for match in KLOG_CALL_RE.finditer(cleaned):
                klog_calls[match.group(1)] += 1
        return {
            "site_count": site_count,
            "per_fn": {fn: sorted(sites) for fn, sites in sorted(per_fn.items())},
            "klog_call_counts": dict(sorted(klog_calls.items())),
        }


def _diff(label: str, base: object, head: object, failures: List[str]) -> None:
    if base == head:
        return
    failures.append(f"{label} changed")
    if isinstance(base, list) and isinstance(head, list):
        bset, hset = set(base), set(head)
        if bset - hset:
            failures.append(f"  removed: {sorted(bset - hset)}")
        if hset - bset:
            failures.append(f"  added: {sorted(hset - bset)}")
    elif isinstance(base, dict) and isinstance(head, dict):
        for key in sorted(set(base) | set(head)):
            if base.get(key) != head.get(key):
                failures.append(
                    f"  {key}: {base.get(key)!r} -> {head.get(key)!r}"
                )
    else:
        failures.append(f"  base={base!r} head={head!r}")


def _materialize_audit_root(repo: Path, rev: str) -> Path:
    tmp = Path(tempfile.mkdtemp(prefix="refactor2-audit-"))
    for tree in AUDIT_TREES:
        try:
            names = _git(
                repo, ["ls-tree", "-r", "--name-only", rev, "--", tree]
            ).splitlines()
        except subprocess.CalledProcessError:
            names = []
        for rel in names:
            if not rel.endswith(".rs"):
                continue
            dest = tmp / rel
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_text(_read_text(repo, rev, rel), encoding="utf-8")
    for rel in AUDIT_BASELINES:
        try:
            text = _read_text(repo, rev, rel)
        except subprocess.CalledProcessError:
            continue
        dest = tmp / rel
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(text, encoding="utf-8")
    # Portions in the audited revision resolve through the source-pin registry;
    # without it the materialized audit root scans portion files separately.
    try:
        registry_text = _read_text(repo, rev, "tools/source_pin_registry.tsv")
    except subprocess.CalledProcessError:
        pass
    else:
        dest = tmp / "tools" / "source_pin_registry.tsv"
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(registry_text, encoding="utf-8")
    return tmp


def _run_audits(repo: Path, head_rev: str) -> Tuple[Dict[str, object], List[str]]:
    if head_rev == "WORKTREE":
        audit_root = repo
    else:
        audit_root = _materialize_audit_root(repo, head_rev)
    irql = audit_irql_docs.audit_irql_docs(audit_root)
    stack = audit_kernel_stack_frames.audit_kernel_stack_frames(audit_root)
    panic = audit_panic_sites.audit_panic_sites(audit_root)
    failures: List[str] = []
    if not irql.get("ok") or irql.get("new_gaps"):
        failures.append(
            f"IRQL audit new gaps={len(irql.get('new_gaps', []))}"
        )
    if not stack.get("ok") or stack.get("new_findings"):
        failures.append(
            f"stack-frame audit new findings={len(stack.get('new_findings', []))}"
        )
    panic_sites = panic.get("sites", [])
    if not panic.get("ok") or panic_sites:
        failures.append(f"panic audit sites={len(panic_sites)}")
    summary = {
        "irql": {
            "ok": bool(irql.get("ok")),
            "new_gaps": len(irql.get("new_gaps", [])),
            "baseline_present": bool(irql.get("baseline_present")),
        },
        "stack": {
            "ok": bool(stack.get("ok")),
            "new_findings": len(stack.get("new_findings", [])),
            "baseline_present": bool(stack.get("baseline_present")),
        },
        "panic": {
            "ok": bool(panic.get("ok")),
            "sites": len(panic_sites),
        },
    }
    if head_rev != "WORKTREE":
        # Caller owns cleanup for materialized roots; keep it simple by leaving
        # the temp root for the process lifetime (host-only one-shot tool).
        pass
    return summary, failures


def run(
    repo: Path,
    base: str,
    head: str = "WORKTREE",
    root_files: Optional[Iterable[str]] = None,
    allow_private_additions: bool = False,
) -> Tuple[int, Dict[str, object]]:
    roots = tuple(root_files) if root_files is not None else DEFAULT_ROOT_FILES
    roots = tuple(_normalize_root(r) for r in roots)
    base_rev = _resolve_rev(repo, base)
    head_rev = "WORKTREE" if head == "WORKTREE" else _resolve_rev(repo, head)
    base_groups = _discover_groups(repo, base_rev, roots)
    head_groups = _discover_groups(repo, head_rev, roots)

    failures: List[str] = []
    group_reports: Dict[str, object] = {}
    total_unsafe_base = 0
    total_unsafe_head = 0
    total_klog_base = 0
    total_klog_head = 0
    for root in sorted(roots):
        base_files = base_groups.get(root, [])
        head_files = head_groups.get(root, [])
        base_texts = _read_files(repo, base_rev, base_files)
        head_texts = _read_files(repo, head_rev, head_files)
        group_failures: List[str] = []

        base_items = _item_inventory(base_texts, root)
        head_items = _item_inventory(head_texts, root)
        _compare_items(
            base_items["items"],
            head_items["items"],
            group_failures,
            allow_private_additions,
        )
        _diff(
            "facade exported surface",
            base_items["surface"],
            head_items["surface"],
            group_failures,
        )

        base_unsafe = _unsafe_inventory(base_texts)
        head_unsafe = _unsafe_inventory(head_texts)
        _diff(
            "unsafe-site count",
            base_unsafe["total"],
            head_unsafe["total"],
            group_failures,
        )
        _diff(
            "uncovered unsafe sites",
            base_unsafe["uncovered"],
            head_unsafe["uncovered"],
            group_failures,
        )
        total_unsafe_base += int(base_unsafe["total"])
        total_unsafe_head += int(head_unsafe["total"])

        base_klog = _klog_inventory(repo, base_rev, base_texts)
        head_klog = _klog_inventory(repo, head_rev, head_texts)
        _diff(
            "klog record site count",
            base_klog["site_count"],
            head_klog["site_count"],
            group_failures,
        )
        _diff(
            "klog record sites per enclosing function",
            base_klog["per_fn"],
            head_klog["per_fn"],
            group_failures,
        )
        _diff(
            "klog:: call counts",
            base_klog["klog_call_counts"],
            head_klog["klog_call_counts"],
            group_failures,
        )
        total_klog_base += int(base_klog["site_count"])
        total_klog_head += int(head_klog["site_count"])
        group_failures.sort()
        if group_failures:
            failures.append(f"group {root}:")
            failures.extend(f"  {line}" for line in group_failures)
        group_reports[root] = {
            "base_files": base_files,
            "head_files": head_files,
            "items": len(head_items["items"]),
            "surface": len(head_items["surface"]),
            "unsafe_sites": head_unsafe["total"],
            "klog_sites": head_klog["site_count"],
            "failures": group_failures,
            "ok": not group_failures,
        }

    _diff("total unsafe-site count", total_unsafe_base, total_unsafe_head, failures)
    _diff("total klog record site count", total_klog_base, total_klog_head, failures)

    audit_summary, audit_failures = _run_audits(repo, head_rev)
    if audit_failures:
        failures.append("global audits:")
        failures.extend(f"  {line}" for line in audit_failures)

    report = {
        "tool": "tools/check_refactor2_kmd_invariance.py",
        "evidence": "[A] static host-only invariance proof",
        "base": {"rev": base_rev},
        "head": {"rev": head_rev},
        "root_files": list(roots),
        "ok": not failures,
        "failures": failures,
        "groups": group_reports,
        "audits": audit_summary,
        "summary": {
            "groups": len(roots),
            "unsafe_sites_base": total_unsafe_base,
            "unsafe_sites_head": total_unsafe_head,
            "klog_sites_base": total_klog_base,
            "klog_sites_head": total_klog_head,
        },
    }
    return (0 if not failures else 1), report


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--repo", type=Path, default=REPO_ROOT)
    parser.add_argument("--base", required=True, help="base git revision")
    parser.add_argument(
        "--head",
        default="WORKTREE",
        help="head git revision, or WORKTREE to read working tree (default)",
    )
    parser.add_argument(
        "--root-file",
        action="append",
        dest="root_files",
        help="logical facade root path (repeatable; defaults to the five REFACTOR-2 files)",
    )
    parser.add_argument(
        "--allow-private-additions",
        action="store_true",
        help="permit newly added private helper items (decomposition commits only)",
    )
    parser.add_argument("--json", action="store_true", help="print JSON report")
    args = parser.parse_args(argv)
    try:
        rc, report = run(
            args.repo.resolve(),
            args.base,
            args.head,
            args.root_files,
            args.allow_private_additions,
        )
    except (subprocess.CalledProcessError, FileNotFoundError, SystemExit) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        print(
            f"REFACTOR-2 invariance: base={report['base']['rev']} "
            f"head={report['head']['rev']}"
        )
        for root in sorted(report["groups"]):
            group = report["groups"][root]
            print(
                f"  {root}: files {len(group['base_files'])}->{len(group['head_files'])} "
                f"items={group['items']} surface={group['surface']} "
                f"unsafe={group['unsafe_sites']} klog={group['klog_sites']} "
                f"ok={group['ok']}"
            )
        audits = report["audits"]
        print(
            "  audits: irql_new={} stack_new={} panic_sites={}".format(
                audits["irql"]["new_gaps"],
                audits["stack"]["new_findings"],
                audits["panic"]["sites"],
            )
        )
        if report["ok"]:
            print("RESULT: PASS (items/visibility/surface/unsafe/klog/audits unchanged)")
        else:
            print("RESULT: FAIL")
            for line in report["failures"]:
                print(f"  {line}")
    return int(rc)


if __name__ == "__main__":
    raise SystemExit(main())
