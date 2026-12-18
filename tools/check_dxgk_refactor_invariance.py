#!/usr/bin/env python3
"""Host-only invariance gate for the REFACTOR-1 `dxgk.rs` split.

Compares any two git revisions (base vs head/worktree) of the dxgk-owned
source set (`kernel-wddm/src/dxgk.rs` + `kernel-wddm/src/dxgk/**/*.rs`) and
fails on any change to:

1. the exported DDI symbol set (`dxgk_ddi_*` definitions, the
   `DriverInitializationData` DDI fields, their slot wiring, and the
   compile-time slot offsets), plus every named item's visibility.
   `pub` and `pub(crate)` stay exact (no widening/narrowing); module-internal
   `private` / `pub(super)` / `pub(in crate::dxgk)` may relocate between
   dxgk-owned files when a portion needs parent/sibling access;
2. total covered + uncovered `unsafe` sites (reuses
   `tools/audit_unsafe_safety.py` scanners);
3. klog record sites and `klog::*` call counts (per enclosing function,
   ignoring only file path and line numbers, which move when code is
   split; reuses `tools/audit_klog_budget.py` scanners).

This checker does NOT replace the per-commit IRQL / stack-frame / panic
audits. Every STEP 2 commit must also run and record `new=0` for:
  tools/audit_irql_docs.py --baseline tools/irql_baseline.json --strict
  tools/audit_kernel_stack_frames.py --baseline tools/stack_frame_baseline.json --strict
  tools/audit_panic_sites.py --baseline tools/panic_sites_baseline.json --strict
  tools/audit_unsafe_safety.py --baseline tools/unsafe_safety_baseline.json --strict
  tools/audit_klog_budget.py --baseline tools/klog_budget_baseline.json --strict
Pass `--run-companion-audits` to invoke those five on a clean HEAD/worktree
and fail the script if any exits non-zero.

Stdlib only; host-only static proof `[A]`, no VM/hardware claims.
Usage:
    python3 tools/check_dxgk_refactor_invariance.py --base <rev> [--head <rev>]
        [--repo <path>] [--json] [--run-companion-audits]

`--head WORKTREE` reads the working tree instead of a git revision.
Exit 0 iff all invariants match; exit 1 on any mismatch/error.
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
from typing import Dict, List, Optional, Tuple

TOOLS_DIR = Path(__file__).resolve().parent
REPO_ROOT = TOOLS_DIR.parent
if str(TOOLS_DIR) not in sys.path:
    sys.path.insert(0, str(TOOLS_DIR))

import audit_klog_budget  # noqa: E402
import audit_unsafe_safety  # noqa: E402
from audit_panic_sites import strip_comments_and_strings  # noqa: E402

DXGK_ROOT = "kernel-wddm/src/dxgk.rs"
DXGK_DIR = "kernel-wddm/src/dxgk/"
KLOG_RS = "kernel-wddm/src/klog.rs"

DDI_DEF_RE = re.compile(r"\bfn\s+(dxgk_ddi_[A-Za-z0-9_]+)\s*\(")
TABLE_FIELD_RE = re.compile(r"\bpub\s+(dxgk_ddi_[A-Za-z0-9_]+)\s*:\s*Option\s*<")
TABLE_WIRE_RE = re.compile(
    r"\btable\.(dxgk_ddi_[A-Za-z0-9_]+)\s*=\s*Some\s*\(\s*(dxgk_ddi_[A-Za-z0-9_]+)\s*\)"
)
TABLE_OFFSET_RE = re.compile(
    r"offset_of!\s*\(\s*DriverInitializationData\s*,\s*(dxgk_ddi_[A-Za-z0-9_]+)\s*\)\s*==\s*(0x[0-9A-Fa-f_]+)"
)
ITEM_RE = re.compile(
    r"(?m)^[ \t]*(?P<vis>pub(?:\s*\(\s*(?:crate|super|self|in\s+[^)]*?)\s*\))?)?"
    r"\s*(?:(?:const|async|unsafe)\s+)*"
    r"(?:extern\s+\"[^\"]*\"\s+)?"
    r"(?P<kind>fn|struct|enum|union|type|trait|const|static)\s+"
    r"(?P<name>[A-Za-z_][A-Za-z0-9_]*)"
)
KLOG_CALL_RE = re.compile(r"\bklog::([A-Za-z_][A-Za-z0-9_]*)\s*\(")

COMPANION_AUDITS = (
    ("irql_docs", "tools/audit_irql_docs.py", "tools/irql_baseline.json"),
    (
        "kernel_stack_frames",
        "tools/audit_kernel_stack_frames.py",
        "tools/stack_frame_baseline.json",
    ),
    ("panic_sites", "tools/audit_panic_sites.py", "tools/panic_sites_baseline.json"),
    (
        "unsafe_safety",
        "tools/audit_unsafe_safety.py",
        "tools/unsafe_safety_baseline.json",
    ),
    ("klog_budget", "tools/audit_klog_budget.py", "tools/klog_budget_baseline.json"),
)


def _normalize_visibility(raw: Optional[str]) -> str:
    if not raw:
        return "private"
    compact = re.sub(r"\s+", "", raw)
    if compact == "pub(self)":
        return "private"
    return compact


def _git(repo: Path, args: List[str]) -> str:
    return subprocess.check_output(
        ["git", "-C", str(repo), *args], text=True, stderr=subprocess.PIPE
    )


def _git_show(repo: Path, rev: str, rel: str) -> str:
    return _git(repo, ["show", f"{rev}:{rel}"])


def _resolve_rev(repo: Path, rev: str) -> str:
    return _git(repo, ["rev-parse", "--verify", f"{rev}^{{commit}}"]).strip()


def _list_dxgk_files(repo: Path, rev: str) -> List[str]:
    if rev == "WORKTREE":
        root = repo / "kernel-wddm" / "src"
        paths = []
        if (root / "dxgk.rs").is_file():
            paths.append(DXGK_ROOT)
        for path in sorted((root / "dxgk").rglob("*.rs")) if (root / "dxgk").is_dir() else []:
            rel = path.relative_to(repo).as_posix()
            if rel.startswith(DXGK_DIR):
                paths.append(rel)
        return sorted(paths)
    out = _git(repo, ["ls-tree", "-r", "--name-only", rev, "--", "kernel-wddm/src"])
    return sorted(
        line
        for line in out.splitlines()
        if line == DXGK_ROOT or line.startswith(DXGK_DIR)
    )


def _read_text(repo: Path, rev: str, rel: str) -> str:
    if rev == "WORKTREE":
        return (repo / rel).read_text(encoding="utf-8", errors="replace")
    return _git_show(repo, rev, rel)


def _read_files(repo: Path, rev: str, files: List[str]) -> Dict[str, str]:
    return {rel: _read_text(repo, rev, rel) for rel in files}


def _ddi_and_export_inventory(files: Dict[str, str]) -> Dict[str, object]:
    ddi_defs: set = set()
    table_fields: set = set()
    wiring: Dict[str, str] = {}
    offsets: Dict[str, str] = {}
    item_vis: Dict[str, List[str]] = {}
    for rel, raw in sorted(files.items()):
        cleaned = strip_comments_and_strings(raw)
        for match in DDI_DEF_RE.finditer(cleaned):
            ddi_defs.add(match.group(1))
        for match in TABLE_FIELD_RE.finditer(cleaned):
            table_fields.add(match.group(1))
        for match in TABLE_WIRE_RE.finditer(cleaned):
            field, target = match.group(1), match.group(2)
            if field in wiring and wiring[field] != target:
                raise SystemExit(f"conflicting wiring for {field}: {wiring[field]} vs {target}")
            wiring[field] = target
        for match in TABLE_OFFSET_RE.finditer(cleaned):
            field, value = match.group(1), match.group(2)
            if field in offsets and offsets[field] != value:
                raise SystemExit(f"conflicting offset for {field}: {offsets[field]} vs {value}")
            offsets[field] = value
        for match in ITEM_RE.finditer(cleaned):
            vis = _normalize_visibility(match.group("vis"))
            kind = match.group("kind")
            name = match.group("name")
            item_vis.setdefault(f"{kind}:{name}", []).append(vis)
    for values in item_vis.values():
        values.sort()
    return {
        "ddi_defs": sorted(ddi_defs),
        "table_fields": sorted(table_fields),
        "wiring": dict(sorted(wiring.items())),
        "offsets": dict(sorted(offsets.items())),
        "item_visibility": dict(sorted(item_vis.items())),
    }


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
    with tempfile.TemporaryDirectory(prefix="dxgk-klog-inv-") as tmp:
        root = Path(tmp)
        materialized = dict(files)
        # audit_klog_budget.scan_file needs klog.rs only for noisy_tags().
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
        # Include non-record klog:: calls (e.g. flush_to_file) as global counts.
        klog_calls: collections.Counter = collections.Counter()
        for raw in files.values():
            cleaned = strip_comments_and_strings(raw)
            for match in KLOG_CALL_RE.finditer(cleaned):
                klog_calls[match.group(1)] += 1
        return {
            "site_count": site_count,
            "per_fn": {fn: list(sites) for fn, sites in sorted(per_fn.items())},
            "klog_call_counts": dict(sorted(klog_calls.items())),
        }


INTERNAL_VISIBILITIES = frozenset(
    {"private", "pub(super)", "pub(insuper)", "pub(incrate::dxgk)"}
)


def _visibility_class(vis: str) -> str:
    """Collapse module-internal visibility; exported classes stay exact."""
    return "internal" if vis in INTERNAL_VISIBILITIES else vis


def _diff_visibility(
    label: str,
    base: Dict[str, List[str]],
    head: Dict[str, List[str]],
    failures: List[str],
) -> None:
    details: List[str] = []
    for key in sorted(set(base) | set(head)):
        base_list = base.get(key, [])
        head_list = head.get(key, [])
        if [_visibility_class(v) for v in base_list] != [
            _visibility_class(v) for v in head_list
        ]:
            details.append(f"  {key}: {base_list!r} -> {head_list!r}")
    if details:
        failures.append(f"{label} changed")
        failures.extend(details)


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
                failures.append(f"  {key}: {base.get(key)!r} -> {head.get(key)!r}")
    else:
        failures.append(f"  base={base!r} head={head!r}")


def run(repo: Path, base: str, head: str) -> Tuple[int, Dict[str, object]]:
    base_rev = _resolve_rev(repo, base)
    head_rev = "WORKTREE" if head == "WORKTREE" else _resolve_rev(repo, head)
    base_files = _list_dxgk_files(repo, base_rev)
    head_files = _list_dxgk_files(repo, head_rev)
    base_texts = _read_files(repo, base_rev, base_files)
    head_texts = _read_files(repo, head_rev, head_files)

    base_ddi = _ddi_and_export_inventory(base_texts)
    head_ddi = _ddi_and_export_inventory(head_texts)
    base_unsafe = _unsafe_inventory(base_texts)
    head_unsafe = _unsafe_inventory(head_texts)
    base_klog = _klog_inventory(repo, base_rev, base_texts)
    head_klog = _klog_inventory(repo, head_rev, head_texts)

    failures: List[str] = []
    _diff("DDI handler set", base_ddi["ddi_defs"], head_ddi["ddi_defs"], failures)
    _diff(
        "DriverInitializationData DDI fields",
        base_ddi["table_fields"],
        head_ddi["table_fields"],
        failures,
    )
    _diff("DDI table wiring", base_ddi["wiring"], head_ddi["wiring"], failures)
    _diff("DDI slot offsets", base_ddi["offsets"], head_ddi["offsets"], failures)
    _diff_visibility(
        "item visibility inventory",
        base_ddi["item_visibility"],
        head_ddi["item_visibility"],
        failures,
    )
    _diff("unsafe-site count", base_unsafe["total"], head_unsafe["total"], failures)
    _diff(
        "uncovered unsafe sites",
        base_unsafe["uncovered"],
        head_unsafe["uncovered"],
        failures,
    )
    _diff(
        "klog record site count", base_klog["site_count"], head_klog["site_count"], failures
    )
    _diff(
        "klog record sites per enclosing function",
        base_klog["per_fn"],
        head_klog["per_fn"],
        failures,
    )
    _diff(
        "klog:: call counts",
        base_klog["klog_call_counts"],
        head_klog["klog_call_counts"],
        failures,
    )

    visibility_counts = collections.Counter(
        vis for vis_list in head_ddi["item_visibility"].values() for vis in vis_list
    )
    report = {
        "tool": "tools/check_dxgk_refactor_invariance.py",
        "evidence": "[A] static host-only invariance proof",
        "base": {"rev": base_rev, "files": base_files},
        "head": {"rev": head_rev, "files": head_files},
        "own_scope_note": "DDI symbols/table, per-item visibility, unsafe sites and klog sites compared; file moves of unchanged items are expected",
        "companion_audits_required": [
            {
                "name": name,
                "script": script,
                "baseline": baseline,
                "command": f"python3 {script} --root <repo> --baseline <repo>/{baseline} --strict",
            }
            for name, script, baseline in COMPANION_AUDITS
        ],
        "companion_audits": [],
        "ok": not failures,
        "failures": failures,
        "summary": {
            "ddi_handlers": len(head_ddi["ddi_defs"]),
            "table_fields": len(head_ddi["table_fields"]),
            "wired_slots": len(head_ddi["wiring"]),
            "slot_offsets": len(head_ddi["offsets"]),
            "items": len(head_ddi["item_visibility"]),
            "item_visibility_counts": dict(sorted(visibility_counts.items())),
            "unsafe_sites": head_unsafe["total"],
            "unsafe_uncovered": len(head_unsafe["uncovered"]),
            "klog_record_sites": head_klog["site_count"],
            "klog_call_counts": head_klog["klog_call_counts"],
        },
    }
    return (0 if not failures else 1), report


def _head_is_worktree_state(repo: Path, head: str) -> bool:
    if head == "WORKTREE":
        return True
    try:
        head_commit = _resolve_rev(repo, head)
    except subprocess.CalledProcessError:
        return False
    current = _git(repo, ["rev-parse", "HEAD"]).strip()
    dirty = _git(repo, ["status", "--porcelain"]).strip()
    return head_commit == current and not dirty


def _run_companion_audits(repo: Path) -> List[Dict[str, object]]:
    results: List[Dict[str, object]] = []
    for name, script, baseline in COMPANION_AUDITS:
        argv = [
            sys.executable,
            str(repo / script),
            "--root",
            str(repo),
            "--baseline",
            str(repo / baseline),
            "--strict",
        ]
        proc = subprocess.run(
            argv, cwd=str(repo), capture_output=True, text=True, check=False
        )
        results.append(
            {
                "name": name,
                "script": script,
                "baseline": baseline,
                "ok": proc.returncode == 0,
                "returncode": proc.returncode,
                "output_tail": (proc.stdout + proc.stderr).strip()[-600:],
            }
        )
    return results


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--repo", type=Path, default=REPO_ROOT)
    parser.add_argument("--base", required=True, help="base git revision")
    parser.add_argument(
        "--head",
        default="HEAD",
        help="head git revision, or WORKTREE to read working tree",
    )
    parser.add_argument("--json", action="store_true", help="print JSON report")
    parser.add_argument(
        "--run-companion-audits",
        action="store_true",
        help="also run IRQL/stack/panic/unsafe/klog baseline audits (requires clean HEAD/WORKTREE)",
    )
    args = parser.parse_args(argv)
    repo = args.repo.resolve()
    try:
        rc, report = run(repo, args.base, args.head)
    except (subprocess.CalledProcessError, FileNotFoundError, SystemExit) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2
    if args.run_companion_audits:
        if not _head_is_worktree_state(repo, args.head):
            report["failures"].append(
                "--run-companion-audits requires --head WORKTREE or clean HEAD"
            )
            report["ok"] = False
            rc = 1
        else:
            results = _run_companion_audits(repo)
            report["companion_audits"] = results
            for result in results:
                if not result["ok"]:
                    report["failures"].append(
                        f"companion audit {result['name']} failed rc={result['returncode']}"
                    )
                    report["ok"] = False
                    rc = 1
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        print(
            f"dxgk refactor invariance: base={report['base']['rev']} "
            f"head={report['head']['rev']}"
        )
        s = report["summary"]
        print(
            "  DDI handlers={ddi_handlers} table_fields={table_fields} "
            "wired_slots={wired_slots} offsets={slot_offsets} "
            "items={items} visibility={item_visibility_counts}".format(**s)
        )
        print(
            "  unsafe_sites={unsafe_sites} uncovered={unsafe_uncovered} "
            "klog_record_sites={klog_record_sites} klog_calls={klog_call_counts}".format(
                **s
            )
        )
        print("  companion audits required per commit (not replaced by this checker):")
        for audit in report["companion_audits_required"]:
            print(f"    {audit['command']}")
        if report["companion_audits"]:
            for audit in report["companion_audits"]:
                print(
                    "  companion audit {name}: {state}".format(
                        name=audit["name"], state="PASS" if audit["ok"] else "FAIL"
                    )
                )
        if report["ok"]:
            print(
                "RESULT: PASS (symbols/table/offsets/item visibility/unsafe/klog unchanged)"
            )
        else:
            print("RESULT: FAIL")
            for line in report["failures"]:
                print(f"  {line}")
    return int(rc)


if __name__ == "__main__":
    raise SystemExit(main())
