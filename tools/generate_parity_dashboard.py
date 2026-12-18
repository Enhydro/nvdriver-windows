#!/usr/bin/env python3
"""Unified offline parity dashboard generator.

Aggregates the fast in-process offline auditors from ``tools/``
(no subprocesses, no nested unittest runs):

- ``check_inf_hygiene`` — INF Hygiene
- ``audit_arch_matrix`` + ``audit_wddm_stubs`` (PCI parity) —
  Architecture & PCI Matrix
- ``audit_wddm_stubs`` (DDI counts) + ``audit_display_ddis`` —
  WDDM DDI & Display Coverage
- ``audit_umd_abi`` — Clean-Room UMD ABI
- ``audit_cpl_abi`` — Control Panel ABI Coverage (informational:
  the section passes when the scan completes; coverage counts are
  reported monotonically, never as a hard failure)
- ``audit_unlock_parity`` — Unlock Parity
- ``check_pure_rust_invariants`` + ``check_zero_external_deps`` —
  Pure-Rust & Zero-External-Deps
- ``check_provenance_and_scripts`` — Provenance & Host Safety
- ``check_docs_links`` — Docs Links
- ``audit_klog_tags`` — Klog Tags
- ``audit_generated_docs_fresh`` — Generated Docs Freshness
  (``docs/PARITY_STATUS.md`` itself is excluded there as
  self-referential)
- ``audit_model_wiring`` — Model-to-KMD Wiring (informational:
  the section passes when the scan completes over the full model
  set; WIRED/PARTIAL/UNWIRED counts are reported monotonically,
  since offline models land before KMD wiring)
- ``audit_kmd_readiness`` — KMD Wiring Readiness (informational:
  the section passes when every checklist handler maps cleanly;
  READY/PROBE/GATE counts are reported monotonically)

Usage:
    python3 tools/generate_parity_dashboard.py [--root <dir>] [--json]
        [--markdown] [--write <path>]

Exit 0 when ``overall_ok`` is true, 1 otherwise. ``--write`` writes
the Markdown dashboard to a file (deterministic content). Evidence
tags: ``[A]`` static audits aggregated here; ``[V]`` offline test
verification. Offline green sections do **not** constitute ``[VM]``
or ``[H]`` runtime verification on any live adapter.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path
from typing import Callable, Dict, List, Optional

sys.path.insert(0, str(Path(__file__).resolve().parent))

import audit_arch_matrix  # noqa: E402
import audit_cpl_abi  # noqa: E402
import audit_display_ddis  # noqa: E402
import audit_generated_docs_fresh  # noqa: E402
import audit_klog_tags  # noqa: E402
import audit_kmd_readiness  # noqa: E402
import audit_model_wiring  # noqa: E402
import audit_umd_abi  # noqa: E402
import audit_unlock_parity  # noqa: E402
import audit_wddm_stubs  # noqa: E402
import check_docs_links  # noqa: E402
import check_inf_hygiene  # noqa: E402
import check_provenance_and_scripts  # noqa: E402
import check_pure_rust_invariants  # noqa: E402
import check_zero_external_deps  # noqa: E402
from source_pin_registry import RegistryError, load_registry  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parent.parent
DXGK_LOGICAL_REL = "kernel-wddm/src/dxgk.rs"

SECTION_NAMES = [
    "INF Hygiene",
    "Architecture & PCI Matrix",
    "WDDM DDI & Display Coverage",
    "Clean-Room UMD ABI",
    "Control Panel ABI Coverage",
    "Unlock Parity",
    "Pure-Rust & Zero-External-Deps",
    "Provenance & Host Safety",
    "Docs Links",
    "Klog Tags",
    "Generated Docs Freshness",
    "Model-to-KMD Wiring",
    "KMD Wiring Readiness",
]

DISCLAIMER = (
    "Offline `[A]`/`[V]` green checks do not constitute `[VM]`/`[H]` "
    "runtime verification on any live adapter or VM."
)


def make_section(name: str, ok: bool, summary: str, details: Optional[List[str]] = None,
                 data: Optional[Dict[str, object]] = None) -> Dict[str, object]:
    return {
        "name": name,
        "ok": bool(ok),
        "status": "PASS" if ok else "FAIL",
        "summary": summary,
        "details": list(details or []),
        "data": dict(data or {}),
    }


def build_dashboard(sections: List[Dict[str, object]], root: Optional[Path] = None) -> Dict[str, object]:
    """Aggregate section payloads into the dashboard report (pure)."""
    passed = sum(1 for s in sections if s.get("ok"))
    overall = bool(sections) and passed == len(sections)
    return {
        "ok": overall,
        "overall_ok": overall,
        "root": str(root) if root is not None else None,
        "sections": sections,
        "summary": {
            "sections_total": len(sections),
            "sections_passed": passed,
            "sections_failed": len(sections) - passed,
        },
    }


def _safe_section(name: str, collector: Callable[[], Dict[str, object]]) -> Dict[str, object]:
    try:
        return collector()
    except Exception as exc:  # keep the dashboard complete on any auditor failure
        return make_section(name, False, f"collector failed: {exc}")


def collect_section_payloads(root: Optional[Path] = None) -> List[Dict[str, object]]:
    """Run every offline auditor in-process and build section payloads."""
    scan_root = Path(root) if root is not None else REPO_ROOT
    try:
        load_registry(scan_root).read_logical_source(scan_root, DXGK_LOGICAL_REL)
    except (OSError, RegistryError) as exc:
        detail = f"logical dxgk source unavailable: {exc}"
        return [
            make_section(name, False, detail) for name in SECTION_NAMES
        ]
    inf = scan_root / "packaging" / "inf" / "nvdriver_wddm.inf"
    rmapi = scan_root / "src" / "nvidia" / "src" / "rmapi" / "mod.rs"

    def inf_section() -> Dict[str, object]:
        report = check_inf_hygiene.validate_inf(inf)
        checks = report.get("checks", {})
        passed = sum(1 for v in checks.values() if v)
        return make_section(
            "INF Hygiene", bool(report.get("ok")),
            f"{passed}/{len(checks)} hygiene checks passed",
            details=[f"{k}: {'PASS' if v else 'FAIL'}" for k, v in checks.items()],
            data={"checks": checks},
        )

    def arch_section() -> Dict[str, object]:
        arch = audit_arch_matrix.audit_arch_matrix(scan_root)
        wddm = audit_wddm_stubs.build_report(
            inf_path=inf,
            src_root=scan_root / "src" / "nvidia" / "src", repo_root=scan_root,
        )
        pci = wddm.get("pci", {})
        pci_ok = not pci.get("in_src_not_in_inf") and not pci.get("in_inf_not_in_src")
        return make_section(
            "Architecture & PCI Matrix",
            bool(arch.get("ok")) and bool(pci_ok),
            f"arch_count={arch.get('arch_count')} pci_matched={arch.get('pci_matched')}",
            details=[
                f"architectures fully mapped: {arch.get('arch_count')}",
                f"PCI matched: {arch.get('pci_matched')} "
                f"(wddm-stub auditor matched_count={pci.get('matched_count')})",
            ],
            data={
                "arch_count": arch.get("arch_count"),
                "pci_matched": arch.get("pci_matched"),
                "pci": arch.get("pci", {}),
                "wddm_pci_matched_count": pci.get("matched_count"),
            },
        )

    def display_section() -> Dict[str, object]:
        wddm = audit_wddm_stubs.build_report(
            inf_path=inf,
            src_root=scan_root / "src" / "nvidia" / "src", repo_root=scan_root,
        )
        display = audit_display_ddis.build_report(
            rmapi_path=rmapi, repo_root=scan_root
        )
        slots = display.get("slot_summary", {})
        callbacks = display.get("vsync_callbacks", {})
        by_class = wddm.get("ddi", {}).get("by_classification", {})
        ok = slots.get("null") == 0 and slots.get("total", 0) > 0
        return make_section(
            "WDDM DDI & Display Coverage", bool(ok),
            f"display slots wired={slots.get('wired')}/{slots.get('total')} "
            f"null={slots.get('null')} (slot wiring only; scanout [VM] pending)",
            details=[
                f"DDI handlers total={wddm.get('ddi', {}).get('total')} by_classification={by_class}",
                f"DxgkCbNotifyInterrupt call sites: {callbacks.get('notify_interrupt_call_count')}",
                f"DxgkCbNotifyDpc call sites: {callbacks.get('notify_dpc_call_count')}",
                f"VSync timer-fallback sites: {callbacks.get('vsync_timer_fallback_count')}",
                "Slot wiring is a code-coverage metric; scanout/presentation remains [VM] pending (GATE_ACCEPTANCE_AUDIT.md O11)",
            ],
            data={
                "ddi_total": wddm.get("ddi", {}).get("total"),
                "ddi_by_classification": by_class,
                "display_slots": slots,
                "vsync_callbacks": {
                    k: callbacks.get(k)
                    for k in (
                        "notify_interrupt_call_count",
                        "notify_dpc_call_count",
                        "vsync_timer_fallback_count",
                    )
                },
            },
        )

    def umd_section() -> Dict[str, object]:
        report = audit_umd_abi.audit_umd_abi(scan_root)
        return make_section(
            "Clean-Room UMD ABI", bool(report.get("ok")),
            f"device_func_slots={report.get('device_func_slots')} "
            f"violations={len(report.get('violations', []))}",
            details=[str(v) for v in report.get("violations", [])],
            data={"device_func_slots": report.get("device_func_slots")},
        )

    def cpl_section() -> Dict[str, object]:
        report = audit_cpl_abi.build_report(
            abi_dir=scan_root / "src" / "common" / "abi" / "src",
            rmapi_path=rmapi,
            cpl_dir=scan_root / "apps" / "nvdriver-cpl" / "src",
            repo_root=scan_root,
        )
        summary = report.get("summary", {})
        ok = summary.get("total", 0) > 0
        return make_section(
            "Control Panel ABI Coverage", bool(ok),
            f"covered={summary.get('fully_covered')}/{summary.get('total')} "
            f"codecs={summary.get('codec_exists')} cpl_invokes={summary.get('cpl_invokes')}",
            details=[
                f"kernel_handled={summary.get('kernel_handled')}",
                f"gap_counts={summary.get('gap_counts')}",
                "highlighted: " + ", ".join(
                    f"{h['escape_id']} gaps={h['gaps'] or 'none'}"
                    for h in report.get("highlighted", [])
                ),
            ],
            data={"summary": summary},
        )

    def unlock_section() -> Dict[str, object]:
        report = audit_unlock_parity.audit_unlock_parity(scan_root)
        return make_section(
            "Unlock Parity", bool(report.get("ok")),
            f"violations={len(report.get('violations', []))}",
            details=[str(v) for v in report.get("violations", [])],
            data={"checks_passed": sum(1 for c in report.get("checks", []) if c.get("ok"))},
        )

    def pure_section() -> Dict[str, object]:
        pure = check_pure_rust_invariants.check_pure_rust_invariants(scan_root)
        zero = check_zero_external_deps.check_zero_external_deps(scan_root)
        return make_section(
            "Pure-Rust & Zero-External-Deps",
            bool(pure.get("ok")) and bool(zero.get("ok")),
            f"c_cpp_files={len(pure.get('c_cpp_files', []))} "
            f"cargo_toml={zero.get('cargo_toml_count')} "
            f"cargo_lock={zero.get('cargo_lock_count')} "
            f"violations={len(pure.get('violations', [])) + len(zero.get('violations', []))}",
            details=[f"inventory checks: {pure.get('checks')}"],
            data={
                "c_cpp_files": pure.get("c_cpp_files", []),
                "cargo_toml_count": zero.get("cargo_toml_count"),
                "cargo_lock_count": zero.get("cargo_lock_count"),
            },
        )

    def provenance_section() -> Dict[str, object]:
        report = check_provenance_and_scripts.validate_repo(scan_root)
        checks = report.get("checks", [])
        passed = sum(1 for c in checks if c.get("ok"))
        return make_section(
            "Provenance & Host Safety", bool(report.get("ok")),
            f"{passed}/{len(checks)} provenance/script checks passed",
            details=[str(e) for e in report.get("errors", [])],
            data={"checks_passed": passed, "checks_total": len(checks)},
        )

    def docs_section() -> Dict[str, object]:
        report = check_docs_links.check_docs_links(scan_root)
        broken = report.get("broken_links", [])
        return make_section(
            "Docs Links", bool(report.get("ok")),
            f"files={report.get('files_scanned')} checked={report.get('links_checked')} "
            f"broken={report.get('broken_count')}",
            details=[
                f"{b['file']}:{b['line']}: {b['target']}" for b in broken
            ],
            data={
                "files_scanned": report.get("files_scanned"),
                "links_checked": report.get("links_checked"),
                "broken_count": report.get("broken_count"),
            },
        )

    def klog_section() -> Dict[str, object]:
        report = audit_klog_tags.audit_klog_tags(scan_root)
        return make_section(
            "Klog Tags", bool(report.get("ok")),
            f"unique={report.get('tag_count')} sites={report.get('site_count')} "
            f"violations={len(report.get('violations', []))}",
            details=[
                f"long_tags (>8 bytes, warnings): {len(report.get('long_tags', []))}",
                f"8-byte-prefix collisions (warnings): "
                f"{len(report.get('truncation_collisions_8', []))}",
                f"unresolved param-tag calls: {report.get('unresolved_call_count')}",
            ],
            data={
                "tag_count": report.get("tag_count"),
                "site_count": report.get("site_count"),
                "long_tag_count": len(report.get("long_tags", [])),
                "truncation_collision_count": len(
                    report.get("truncation_collisions_8", [])
                ),
                "unresolved_call_count": report.get("unresolved_call_count"),
            },
        )

    def freshness_section() -> Dict[str, object]:
        report = audit_generated_docs_fresh.check_generated_docs_fresh(scan_root)
        stale_docs = [str(s["doc"]) for s in report.get("stale", [])]
        return make_section(
            "Generated Docs Freshness", bool(report.get("ok")),
            f"checked={report.get('checked_count')} stale={len(stale_docs)}",
            details=(
                [f"stale: {d}" for d in stale_docs]
                + [f"uncheckable: {u['doc']}" for u in report.get("uncheckable", [])]
            ),
            data={
                "checked_count": report.get("checked_count"),
                "stale_count": len(stale_docs),
                "fresh_count": len(report.get("fresh", [])),
            },
        )

    def model_wiring_section() -> Dict[str, object]:
        report = audit_model_wiring.audit_model_wiring(scan_root)
        totals = report.get("totals", {})
        models = report.get("models", [])
        active = [
            m for m in models
            if isinstance(m, dict) and m.get("status") in ("WIRED", "PARTIAL")
        ]
        ok = bool(report.get("ok")) and totals.get("models", 0) >= 20
        return make_section(
            "Model-to-KMD Wiring", ok,
            f"models={totals.get('models')} wired={totals.get('WIRED')} "
            f"partial={totals.get('PARTIAL')} unwired={totals.get('UNWIRED')}",
            details=[
                f"{m['name']}: {m['status']} coverage={m['coverage']:.0%} "
                f"call_sites={m['call_sites']}"
                for m in active
            ] + [
                "UNWIRED models are offline-only by design until wired "
                "into kernel-wddm; counts are informational, not a failure."
            ],
            data={
                "total_models": totals.get("models"),
                "wired_count": totals.get("WIRED"),
                "partial_count": totals.get("PARTIAL"),
                "unwired_count": totals.get("UNWIRED"),
                "active_models": [m["name"] for m in active],
            },
        )

    def kmd_readiness_section() -> Dict[str, object]:
        report = audit_kmd_readiness.audit_kmd_readiness(scan_root)
        totals = report.get("totals", {})
        by_priority = report.get("by_priority", {})
        ok = (
            bool(report.get("ok"))
            and totals.get("items", 0) >= 34
            and not report.get("unknown_handlers")
            and not report.get("missing_in_dxgk")
        )
        p0 = by_priority.get("P0", {})
        return make_section(
            "KMD Wiring Readiness", ok,
            f"items={totals.get('items')} ready={totals.get('READY_TO_WIRE')} "
            f"wdk_probe={totals.get('NEEDS_WDK_PROBE')} "
            f"hardware_gate={totals.get('NEEDS_HARDWARE_GATE')}",
            details=[
                f"P0: {p0.get('total', 0)} handlers "
                f"(ready={p0.get('READY_TO_WIRE', 0)}, "
                f"wdk_probe={p0.get('NEEDS_WDK_PROBE', 0)}, "
                f"hardware_gate={p0.get('NEEDS_HARDWARE_GATE', 0)})",
                "Counts are informational: blocked handlers are tracked "
                "work, not dashboard failures.",
            ],
            data={
                "total": totals.get("items"),
                "ready_count": totals.get("READY_TO_WIRE"),
                "wdk_probe_count": totals.get("NEEDS_WDK_PROBE"),
                "hardware_gate_count": totals.get("NEEDS_HARDWARE_GATE"),
                "unknown_count": len(report.get("unknown_handlers", [])),
                "missing_count": len(report.get("missing_in_dxgk", [])),
                "by_priority": by_priority,
            },
        )

    collectors = [
        ("INF Hygiene", inf_section),
        ("Architecture & PCI Matrix", arch_section),
        ("WDDM DDI & Display Coverage", display_section),
        ("Clean-Room UMD ABI", umd_section),
        ("Control Panel ABI Coverage", cpl_section),
        ("Unlock Parity", unlock_section),
        ("Pure-Rust & Zero-External-Deps", pure_section),
        ("Provenance & Host Safety", provenance_section),
        ("Docs Links", docs_section),
        ("Klog Tags", klog_section),
        ("Generated Docs Freshness", freshness_section),
        ("Model-to-KMD Wiring", model_wiring_section),
        ("KMD Wiring Readiness", kmd_readiness_section),
    ]
    return [_safe_section(name, fn) for name, fn in collectors]


def collect_dashboard(root: Optional[Path] = None) -> Dict[str, object]:
    scan_root = Path(root) if root is not None else REPO_ROOT
    return build_dashboard(collect_section_payloads(scan_root), root=scan_root)


def render_markdown(report: Dict[str, object]) -> str:
    summary = report["summary"]
    lines = [
        "# Parity Status Dashboard",
        "",
        "Aggregated offline audit status. Evidence tags: `[A]` static "
        "mechanical audits, `[V]` offline test verification. " + DISCLAIMER,
        "",
        f"Overall: **{'PASS' if report['overall_ok'] else 'FAIL'}** "
        f"({summary['sections_passed']}/{summary['sections_total']} sections passing)",
        "",
        "| Section | Status | Summary |",
        "|---|---|---|",
    ]
    for section in report["sections"]:
        detail = str(section["summary"]).replace("|", "\\|")
        lines.append(f"| {section['name']} | {section['status']} | {detail} |")
    for section in report["sections"]:
        lines.append("")
        lines.append(f"## {section['name']}")
        lines.append("")
        lines.append(
            f"Status: **{section['status']}** `[V]` — {section['summary']}"
        )
        for detail in section.get("details", []):
            lines.append(f"- {detail}")
    lines.append("")
    lines.append(DISCLAIMER)
    lines.append("")
    return "\n".join(lines)


def _print_text_report(report: Dict[str, object]) -> None:
    verdict = "PASS" if report["overall_ok"] else "FAIL"
    print(f"Parity dashboard: {verdict} "
          f"({report['summary']['sections_passed']}/{report['summary']['sections_total']} sections)")
    for section in report["sections"]:
        print(f"  [{section['status']}] {section['name']}: {section['summary']}")


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Generate the unified offline parity dashboard."
    )
    parser.add_argument("--root", default=None, help="tree to scan (default: repo root)")
    parser.add_argument("--json", action="store_true", help="print JSON dashboard")
    parser.add_argument("--markdown", action="store_true",
                        help="print the Markdown dashboard to stdout")
    parser.add_argument("--write", metavar="PATH", default=None,
                        help="write the Markdown dashboard to PATH")
    args = parser.parse_args(argv)

    report = collect_dashboard(Path(args.root) if args.root else None)

    if args.write:
        out = Path(args.write)
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(render_markdown(report), encoding="utf-8")

    if args.json:
        print(json.dumps(report, indent=2))
    elif args.markdown:
        print(render_markdown(report))
    elif args.write:
        print(f"wrote {args.write} (overall_ok={report['overall_ok']})")
    else:
        _print_text_report(report)
    return 0 if report["overall_ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
