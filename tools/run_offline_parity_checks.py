#!/usr/bin/env python3
"""Unified offline parity runner for nvdriver-windows.

Runs the local, offline-only parity scorecard:

- ``tools/check_inf_hygiene.py --json`` (INF hygiene; ``ok`` required)
- ``tools/check_inf_lint.py --json`` (check #38; offline Windows INF
  lint: all six rule groups pass with zero errors, fail-closed)
- ``tools/audit_wddm_stubs.py --json`` (PCI parity enforced:
  ``in_src_not_in_inf == 0`` and ``in_inf_not_in_src == 0``)
- ``tools/check_provenance_and_scripts.py --json`` (``"ok": true``
  enforced)
- ``tools/audit_display_ddis.py --json`` (zero null display slots:
  ``slot_summary.null == 0`` and ``wired == total``)
- ``tools/check_zero_external_deps.py --json`` (``"ok": true``
  enforced: zero external Cargo dependencies)
- ``tools/check_pure_rust_invariants.py --json`` (``"ok": true``
  enforced: zero C/C++ files, crate-root attributes, panic=abort)
- ``tools/audit_umd_abi.py --json`` (``"ok": true`` enforced: UMD
  manifest/export/ABI/warp-delegate contract, zero violations)
- ``tools/audit_unlock_parity.py --json`` (``"ok": true`` enforced:
  required unlock constants/modules/tests, zero lock anti-patterns)
- ``tools/audit_arch_matrix.py --json`` (``"ok": true`` enforced:
  11 arch families mapped, PCI parity, parity-doc arch codes)
- ``tools/check_docs_links.py --root <root> --json`` (``"ok": true``
  enforced: zero broken relative Markdown links)
- ``tools/audit_klog_tags.py --check --root <root> --json``
  (``"ok": true`` enforced: klog tag charset invariants, zero violations)
- ``tools/audit_generated_docs_fresh.py --root <root> --json``
  (``"ok": true`` enforced: generated docs match generator output)
- ``tools/audit_evo_constants.py --json`` (``"ok": true`` enforced:
  EVO/display constants match open reference headers; skip-clean
  when the reference tree is absent)
- ``tools/gen_inf_pci_ids.py --check --root <root> --json``
  (``"ok": true`` enforced: zero INF/core PCI-ID drift or duplicates)
- ``tools/check_kernel_wddm_host.py --root <root> --json`` (check #25;
  WARN-only when compile time > 240 s or cargo is missing, so a slow
  or toolchain-less host never hangs/fails the scorecard on this gate)
- ``tools/audit_irql_docs.py --root <root> --json`` (check #26;
  kernel-wddm handlers/callbacks carry IRQL docs and never call
  pageable helpers at/above DISPATCH vs ``tools/irql_baseline.json``;
  WARN-only while the baseline file is absent)
- ``tools/audit_kernel_stack_frames.py --root <root> --json`` (check #27;
  kernel stack-frame estimator vs ``tools/stack_frame_baseline.json``;
  WARN-only while the baseline file is absent)
- ``tools/audit_unsafe_safety.py --baseline tools/unsafe_safety_baseline.json``
  (check #28; every kernel-wddm ``unsafe`` site carries a SAFETY
  justification beyond the reviewed baseline, which may only shrink)
- ``tools/audit_test_coverage_matrix.py --baseline tools/test_coverage_baseline.json``
  (check #29; modules lacking fuzz/differential tests beyond the
  reviewed baseline, which may only shrink)
- ``tools/audit_debug_break_sites.py --root <root> --json`` (check #36;
  debug-break/halt hazards beyond ``tools/debug_break_baseline.json``;
  WARN-only while the baseline file is absent)
- ``tools/audit_gate_ledger.py --root <root> --json`` (check #37;
  gate-claim docs vs HANDOFF evidence tags beyond
  ``tools/gate_ledger_baseline.json``; WARN-only while the baseline
  file is absent)
- ``tools/audit_pci_bus_touch.py --root <root> --json`` (check #35;
  outside-our-device PCI/bus-touch sites beyond
  ``tools/pci_bus_touch_baseline.json``; WARN-only while the
  baseline file is absent)
- ``tools/audit_dma_allocation.py --root <root> --json`` (check #39;
  raw-Mm DMA / ``DmaAllocation::alloc_*`` inventory sites beyond
  ``tools/dma_allocation_baseline.json``; WARN-only while the
  baseline file is absent)
- ``tests/kernel-module-gate/test_pe_gate_cases.py`` (unittest discover)
- ``tests/parity/`` unittest suite — invoked with
  ``NVDRIVER_PARITY_RUN_CASCADE=1`` so cascade tests that spawn a
  nested full parity/dashboard run execute on the scorecard path;
  default discover skips them (G6-6 timing split, DS-W2 J4:
  dashboard trio 697 s of an 1139 s loaded-host suite). Nested
  cascades pop the opt-in and set ``NVDRIVER_OFFLINE_PARITY_RUNNER=1``
  so ``--skip-cargo --json`` never recurses. Its timeout defaults to
  300 s and can be raised via ``NVDRIVER_PARITY_TIMEOUT_S`` (e.g.
  ``NVDRIVER_PARITY_TIMEOUT_S=1200`` under heavy host load); unset,
  unparsable, or non-positive values fall back to 300. No other
  check's timeout is affected.
- Clean-room tracked-files check via read-only ``git ls-files -z``:
  zero tracked ``.sys`` / ``.exe`` / ``.dll`` / ``.bin`` / ``.fw`` /
  ``.cat`` / ``.pfx`` / ``.pvk`` files.
- ``tools/audit_handoff_structure.py --root <root> --json``
  (``"ok": true`` reported, but WARN-only for now: findings never
  fail the scorecard while HANDOFF.md ordering is being fixed)
- Optional ``cargo test --workspace`` (skipped with ``--skip-cargo``;
  also skipped if the workspace were to include ``apps/nvdriver-cpl``,
  which must never be cargo-built by this runner).
- ``tools/audit_panic_sites.py --baseline tools/panic_sites_baseline.json``
  (``"ok": true`` enforced: zero new panic/indexing sites vs baseline).
- ``tools/audit_model_wiring.py --root <root> --json`` (valid JSON,
  ``ok``, and ``total_models >= 20`` enforced; UNWIRED pure models do
  not fail — offline models land before KMD wiring).
- ``tools/audit_kmd_readiness.py --root <root> --json`` (valid JSON,
  ``ok``, ``total >= 34``, zero unknown handlers and zero handlers
  missing from ``dxgk.rs`` enforced; READY/PROBE/GATE counts are
  informational).
- ``tools/audit_docs_metadata.py --root <root> --json`` (``"ok":
  true`` enforced: model docs carry evidence tags and UNVERIFIED
  disclosures; zero clean-room/generated-header violations).
- ``tools/audit_clean_room_sources.py --root <root> --json``
  (``"ok": true`` enforced: zero proprietary strings, decompiler
  artifacts or dump paths outside the pinned firmware-test
  allowlist, and zero orphan Rust modules in ``gpu/``).
- ``tools/audit_rust_crate_hygiene.py --root <root> --json``
  (``"ok": true`` enforced: ``#![no_std]``/``#![forbid(unsafe_code)]``
  crate roots, zero non-test ``std``/``unsafe``/``alloc`` in the
  pure crates, path-only UMD/CPL manifests).

Usage:
    python3 tools/run_offline_parity_checks.py [--skip-cargo] [--json]

Exit code is 0 iff every non-skipped check passed. Standard library
only; no network access.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
from pathlib import Path
from typing import Dict, Iterable, List, Optional, Tuple

REPO_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(Path(__file__).resolve().parent))

from source_pin_registry import RegistryError, load_registry  # noqa: E402

DXGK_LOGICAL_REL = "kernel-wddm/src/dxgk.rs"
PARITY_RUNNER_ENV = "NVDRIVER_OFFLINE_PARITY_RUNNER"
# Opt-in for cascade tests that spawn a full nested parity/dashboard
# run inside unittest discover (G6-6 timing split, DS-W2 J4 numbers:
# dashboard trio alone 697 s of an 1139 s loaded-host suite). Default
# discover skips them; the parity_tests check below sets this to "1"
# so the scorecard path still runs them. Nested runs pop it and set
# PARITY_RUNNER_ENV=1 as the recursion marker.
CASCADE_ENV = "NVDRIVER_PARITY_RUN_CASCADE"
# Env override for the nested parity_tests suite timeout (seconds);
# see _parity_timeout_s. Default stays 300.
PARITY_TIMEOUT_ENV = "NVDRIVER_PARITY_TIMEOUT_S"
DEFAULT_PARITY_TIMEOUT_S = 300

FORBIDDEN_TRACKED_EXTENSIONS = {
    ".sys",
    ".exe",
    ".dll",
    ".bin",
    ".fw",
    ".cat",
    ".pfx",
    ".pvk",
}

UNITTEST_RAN_RE = re.compile(r"Ran (\d+) tests?")
# `cargo test --workspace` must never build the control-panel app in
# this cycle; the workspace is guarded against it explicitly.
CARGO_GUARDED_MEMBER = "nvdriver-cpl"


# ---------------------------------------------------------------------------
# Clean-room tracked-files checker (pure; unit-testable)
# ---------------------------------------------------------------------------

def find_forbidden_tracked_files(paths: Iterable[str]) -> List[str]:
    """Tracked paths whose extension is a forbidden binary/cert type."""
    violations: List[str] = []
    for raw in paths:
        path = str(raw).strip()
        if not path:
            continue
        suffix = Path(path).suffix.lower()
        if suffix in FORBIDDEN_TRACKED_EXTENSIONS:
            violations.append(path)
    return violations


def list_tracked_files(root: Path) -> List[str]:
    """Read-only `git ls-files -z` listing (no other git commands)."""
    proc = subprocess.run(
        ["git", "ls-files", "-z"],
        cwd=str(root),
        capture_output=True,
        text=True,
        check=False,
    )
    if proc.returncode != 0:
        raise RuntimeError(f"git ls-files failed ({proc.returncode}): {proc.stderr.strip()}")
    return [p for p in proc.stdout.split("\0") if p]


# ---------------------------------------------------------------------------
# Scorecard aggregation (pure; unit-testable)
# ---------------------------------------------------------------------------

def summarize_checks(checks: List[Dict[str, object]]) -> Dict[str, object]:
    """Aggregate check entries into {ok, summary}; skipped never fails.

    WARN-only entries (``warn_only``) report their real ok/fail state
    but never fail the aggregate scorecard.
    """
    passed = sum(1 for c in checks if not c.get("skipped") and c.get("ok"))
    failed = sum(
        1 for c in checks
        if not c.get("skipped") and not c.get("ok") and not c.get("warn_only")
    )
    skipped = sum(1 for c in checks if c.get("skipped"))
    return {
        "ok": failed == 0,
        "summary": {
            "total": len(checks),
            "passed": passed,
            "failed": failed,
            "skipped": skipped,
        },
    }


def build_scorecard(checks: List[Dict[str, object]]) -> Dict[str, object]:
    aggregate = summarize_checks(checks)
    return {"ok": aggregate["ok"], "checks": checks, "summary": aggregate["summary"]}


# ---------------------------------------------------------------------------
# Subprocess check helpers
# ---------------------------------------------------------------------------

def _entry(name: str, ok: bool, detail: str, exit_code: Optional[int] = None,
           skipped: bool = False, **extra: object) -> Dict[str, object]:
    entry: Dict[str, object] = {
        "name": name,
        "ok": True if skipped else bool(ok),
        "skipped": bool(skipped),
        "detail": detail,
        "exit_code": exit_code,
    }
    entry.update(extra)
    return entry


def _run(argv: List[str], root: Path, env_extra: Optional[Dict[str, str]] = None,
         timeout: int = 300) -> subprocess.CompletedProcess:
    env = dict(os.environ)
    if env_extra:
        env.update(env_extra)
    return subprocess.run(
        argv,
        cwd=str(root),
        capture_output=True,
        text=True,
        check=False,
        timeout=timeout,
        env=env,
    )


def _tail(text: str, limit: int = 500) -> str:
    stripped = (text or "").strip()
    return stripped[-limit:] if len(stripped) > limit else stripped


def _check_inf_hygiene(root: Path) -> Dict[str, object]:
    name = "inf_hygiene"
    try:
        proc = _run([sys.executable, str(root / "tools" / "check_inf_hygiene.py"), "--json"], root)
    except (OSError, subprocess.TimeoutExpired) as exc:
        return _entry(name, False, f"invocation failed: {exc}")
    try:
        report = json.loads(proc.stdout)
    except (json.JSONDecodeError, ValueError):
        return _entry(name, False, f"unparseable JSON output: {_tail(proc.stdout or proc.stderr)}", proc.returncode)
    ok = proc.returncode == 0 and bool(report.get("ok"))
    passed_checks = sum(1 for v in report.get("checks", {}).values() if v)
    total_checks = len(report.get("checks", {}))
    return _entry(
        name, ok, f"{passed_checks}/{total_checks} hygiene checks passed",
        proc.returncode, checks_passed=passed_checks, checks_total=total_checks,
    )


INF_LINT_CHECK_NAMES = frozenset({
    "version",
    "decoration",
    "run_from_store",
    "section_references",
    "source_disks",
    "wrong_inf_style",
})


def _inf_lint_checks_status(checks: object) -> Tuple[int, bool]:
    """Return (strict-boolean passes, exact expected-key-set match)."""
    if not isinstance(checks, dict):
        return 0, False
    passed = sum(
        1 for name in INF_LINT_CHECK_NAMES if checks.get(name) is True
    )
    exact = set(checks) == INF_LINT_CHECK_NAMES and passed == len(INF_LINT_CHECK_NAMES)
    return passed, exact


def _inf_lint_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for the offline Windows INF lint (check #38).

    Pass condition is fail-closed: exit 0, ``ok`` true, ``checks`` is a
    dict with the exact six expected rule-group names all mapped to
    literal ``True``, and ``errors`` is a list of length zero. A dropped
    or substituted rule group, truthy non-bool value, or malformed
    ``errors`` field fails. There is no known-error baseline, so any new
    lint error fails the scorecard (shrink-only at zero).
    """
    report_dict = report if isinstance(report, dict) else {}
    passed, checks_exact = _inf_lint_checks_status(report_dict.get("checks"))
    errors = report_dict.get("errors")
    errors_is_list = isinstance(errors, list)
    error_count = len(errors) if errors_is_list else 0
    ok = (
        exit_code == 0
        and isinstance(report, dict)
        and report.get("ok") is True
        and checks_exact
        and errors_is_list
        and error_count == 0
    )
    detail_errors = str(error_count) if errors_is_list else "<malformed>"
    return _entry(
        "inf_lint", ok,
        f"{passed}/{len(INF_LINT_CHECK_NAMES)} lint checks passed, errors={detail_errors}",
        exit_code,
        checks_passed=passed,
        checks_total=len(INF_LINT_CHECK_NAMES),
        error_count=error_count if errors_is_list else None,
        checks_exact=checks_exact,
        errors_valid=errors_is_list,
    )


def _check_inf_lint(root: Path) -> Dict[str, object]:
    return _run_json_tool_check(
        root, "inf_lint",
        "tools/check_inf_lint.py", _inf_lint_check_entry,
    )


def _check_wddm_audit(root: Path) -> Dict[str, object]:
    name = "wddm_stub_audit_pci_parity"
    try:
        load_registry(root).read_logical_source(root, DXGK_LOGICAL_REL)
    except (OSError, RegistryError) as exc:
        return _entry(name, False, f"logical dxgk source unavailable: {exc}", 2)
    try:
        proc = _run([sys.executable, str(root / "tools" / "audit_wddm_stubs.py"), "--json"], root)
    except (OSError, subprocess.TimeoutExpired) as exc:
        return _entry(name, False, f"invocation failed: {exc}")
    try:
        report = json.loads(proc.stdout)
    except (json.JSONDecodeError, ValueError):
        return _entry(name, False, f"unparseable JSON output: {_tail(proc.stdout or proc.stderr)}", proc.returncode)
    pci = report.get("pci", {})
    missing = pci.get("in_src_not_in_inf", [])
    extra = pci.get("in_inf_not_in_src", [])
    ok = proc.returncode == 0 and missing == [] and extra == []
    return _entry(
        name, ok,
        f"matched={pci.get('matched_count')} missing={len(missing)} extra={len(extra)} "
        f"ddi_total={report.get('ddi', {}).get('total')}",
        proc.returncode,
        inf_count=pci.get("inf_count"), src_count=pci.get("src_count"),
        matched_count=pci.get("matched_count"),
        missing_count=len(missing), extra_count=len(extra),
    )


def _provenance_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for a parsed provenance-validator report."""
    checks = report.get("checks", []) if isinstance(report, dict) else []
    passed = sum(1 for c in checks if isinstance(c, dict) and c.get("ok"))
    ok = exit_code == 0 and report.get("ok") is True
    return _entry(
        "provenance_and_scripts", ok,
        f"{passed}/{len(checks)} provenance/script checks passed",
        exit_code, checks_passed=passed, checks_total=len(checks),
    )


def _display_audit_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for a parsed display-audit report.

    Enforces zero null display DDI slots (``null == 0`` and every
    declared slot wired: ``wired == total`` with ``total > 0``).
    """
    summary = report.get("slot_summary", {}) if isinstance(report, dict) else {}
    total = summary.get("total", 0)
    wired = summary.get("wired", 0)
    null_slots = summary.get("null", 0)
    ok = exit_code == 0 and total > 0 and null_slots == 0 and wired == total
    return _entry(
        "display_ddi_audit", ok,
        f"slots={total} wired={wired} null={null_slots}",
        exit_code, slot_count=total, wired_count=wired, null_slots=null_slots,
        all_wired=(null_slots == 0 and wired == total),
    )


def _run_json_tool_check(root: Path, name: str, relative_path: str, builder, extra_argv=None) -> Dict[str, object]:
    try:
        proc = _run(
            [sys.executable, str(root / relative_path), *(extra_argv or []), "--json"],
            root,
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        return _entry(name, False, f"invocation failed: {exc}")
    try:
        report = json.loads(proc.stdout)
    except (json.JSONDecodeError, ValueError):
        return _entry(name, False, f"unparseable JSON output: {_tail(proc.stdout or proc.stderr)}", proc.returncode)
    if not isinstance(report, dict):
        return _entry(name, False, "JSON output is not an object", proc.returncode)
    return builder(report, proc.returncode)


def _check_provenance_and_scripts(root: Path) -> Dict[str, object]:
    return _run_json_tool_check(
        root, "provenance_and_scripts",
        "tools/check_provenance_and_scripts.py", _provenance_check_entry,
    )


def _check_display_ddi_audit(root: Path) -> Dict[str, object]:
    return _run_json_tool_check(
        root, "display_ddi_audit",
        "tools/audit_display_ddis.py", _display_audit_check_entry,
    )


def _zero_external_deps_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for a parsed zero-external-deps report."""
    violations = report.get("violations", []) if isinstance(report, dict) else []
    ok = exit_code == 0 and report.get("ok") is True
    return _entry(
        "zero_external_deps", ok,
        f"cargo_toml={report.get('cargo_toml_count')} "
        f"cargo_lock={report.get('cargo_lock_count')} "
        f"violations={len(violations)}",
        exit_code,
        cargo_toml_count=report.get("cargo_toml_count"),
        cargo_lock_count=report.get("cargo_lock_count"),
        violation_count=len(violations),
    )


def _check_zero_external_deps(root: Path) -> Dict[str, object]:
    return _run_json_tool_check(
        root, "zero_external_deps",
        "tools/check_zero_external_deps.py", _zero_external_deps_check_entry,
    )


def _pure_rust_invariants_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for a parsed pure-Rust invariants report."""
    violations = report.get("violations", []) if isinstance(report, dict) else []
    c_cpp_files = report.get("c_cpp_files", []) if isinstance(report, dict) else []
    ok = exit_code == 0 and report.get("ok") is True
    return _entry(
        "pure_rust_invariants", ok,
        f"c_cpp_files={len(c_cpp_files)} violations={len(violations)}",
        exit_code,
        c_cpp_file_count=len(c_cpp_files),
        violation_count=len(violations),
    )


def _check_pure_rust_invariants(root: Path) -> Dict[str, object]:
    return _run_json_tool_check(
        root, "pure_rust_invariants",
        "tools/check_pure_rust_invariants.py", _pure_rust_invariants_check_entry,
    )


def _umd_abi_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for a parsed UMD ABI audit report."""
    violations = report.get("violations", []) if isinstance(report, dict) else []
    ok = exit_code == 0 and report.get("ok") is True
    return _entry(
        "umd_abi_audit", ok,
        f"device_func_slots={report.get('device_func_slots')} "
        f"violations={len(violations)}",
        exit_code,
        device_func_slots=report.get("device_func_slots"),
        violation_count=len(violations),
    )


def _check_umd_abi_audit(root: Path) -> Dict[str, object]:
    return _run_json_tool_check(
        root, "umd_abi_audit",
        "tools/audit_umd_abi.py", _umd_abi_check_entry,
    )


def _unlock_parity_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for a parsed unlock-parity audit report."""
    violations = report.get("violations", []) if isinstance(report, dict) else []
    ok = exit_code == 0 and report.get("ok") is True
    return _entry(
        "unlock_parity_audit", ok,
        f"violations={len(violations)}",
        exit_code,
        violation_count=len(violations),
    )


def _check_unlock_parity_audit(root: Path) -> Dict[str, object]:
    return _run_json_tool_check(
        root, "unlock_parity_audit",
        "tools/audit_unlock_parity.py", _unlock_parity_check_entry,
    )


def _arch_matrix_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for a parsed architecture-matrix audit report."""
    violations = report.get("violations", []) if isinstance(report, dict) else []
    ok = exit_code == 0 and report.get("ok") is True
    return _entry(
        "arch_matrix_audit", ok,
        f"arch_count={report.get('arch_count')} "
        f"pci_matched={report.get('pci_matched')} violations={len(violations)}",
        exit_code,
        arch_count=report.get("arch_count"),
        pci_matched=report.get("pci_matched"),
        violation_count=len(violations),
    )


def _check_arch_matrix_audit(root: Path) -> Dict[str, object]:
    return _run_json_tool_check(
        root, "arch_matrix_audit",
        "tools/audit_arch_matrix.py", _arch_matrix_check_entry,
    )


def _kernel_wddm_host_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for the kernel-wddm host type-check (check #25).

    Pass condition: valid JSON with ``ok`` (both feature sets fail
    at most with the known unwinding-panics message). WARN-only
    when cargo is missing or total compile time exceeds 240 s, so
    a slow/toolchain-less host never hangs or fails the aggregate.
    """
    elapsed = float(report.get("elapsed_total_s", 0) or 0) if isinstance(report, dict) else 0.0
    warn_only = bool(
        isinstance(report, dict)
        and (report.get("cargo_missing") or report.get("timed_out") or elapsed > 240)
    )
    ok = exit_code == 0 and isinstance(report, dict) and report.get("ok") is True
    features = report.get("features", []) if isinstance(report, dict) else []
    by_name = {str(f.get("name")): f for f in features if isinstance(f, dict)}
    return _entry(
        "kernel_wddm_host", ok,
        f"full_wddm_ok={by_name.get('full-wddm', {}).get('ok')} "
        f"display_only_ok={by_name.get('display-only', {}).get('ok')} "
        f"elapsed={elapsed}s"
        + (" (WARN only)" if warn_only else ""),
        exit_code,
        warn_only=warn_only,
        elapsed_total_s=elapsed,
        cargo_missing=bool(report.get("cargo_missing")) if isinstance(report, dict) else False,
        timed_out=bool(report.get("timed_out")) if isinstance(report, dict) else False,
    )


def _check_kernel_wddm_host(root: Path) -> Dict[str, object]:
    # Bounded well above the tool's own 2x300 s per-feature timeouts so
    # the aggregate completes; the tool itself enforces per-check bounds.
    try:
        proc = _run(
            [sys.executable, str(root / "tools" / "check_kernel_wddm_host.py"),
             "--root", str(root), "--json"],
            root,
            timeout=900,
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        return _entry(
            "kernel_wddm_host", False,
            f"invocation failed (WARN only): {exc}",
            None, warn_only=True,
        )
    try:
        report = json.loads(proc.stdout)
    except (json.JSONDecodeError, ValueError):
        return _entry(
            "kernel_wddm_host", False,
            f"unparseable JSON output (WARN only): {_tail(proc.stdout or proc.stderr)}",
            proc.returncode, warn_only=True,
        )
    if not isinstance(report, dict):
        return _entry(
            "kernel_wddm_host", False,
            "JSON output is not an object (WARN only)", proc.returncode,
            warn_only=True,
        )
    return _kernel_wddm_host_check_entry(report, proc.returncode)


def _irql_docs_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for a parsed IRQL-docs audit report.

    Pass condition (check #26): valid JSON with ``ok`` — meaning
    zero gaps beyond the reviewed ``tools/irql_baseline.json`` —
    and a non-trivial number of files/gaps keyed. The caller marks
    the entry WARN-only while the baseline file is absent.
    """
    totals = report.get("totals", {}) if isinstance(report, dict) else {}
    if not isinstance(totals, dict):
        totals = {}
    new_gaps = report.get("new_gaps", []) if isinstance(report, dict) else []
    files_scanned = totals.get("files_scanned", 0)
    ok = (
        exit_code == 0
        and report.get("ok") is True
        and isinstance(files_scanned, int)
        and files_scanned >= 10
        and not new_gaps
    )
    return _entry(
        "irql_docs_audit", ok,
        f"files={files_scanned} gaps={totals.get('gaps')} "
        f"baselined={totals.get('baselined_gaps')} "
        f"new={len(new_gaps) if isinstance(new_gaps, list) else totals.get('new_gaps')}",
        exit_code,
        files_scanned=files_scanned,
        gap_count=totals.get("gaps"),
        baselined_count=totals.get("baselined_gaps"),
        new_count=len(new_gaps) if isinstance(new_gaps, list) else totals.get("new_gaps"),
        baseline_present=bool(report.get("baseline_present")) if isinstance(report, dict) else False,
    )


def _check_irql_docs(root: Path) -> Dict[str, object]:
    entry = _run_json_tool_check(
        root, "irql_docs_audit",
        "tools/audit_irql_docs.py", _irql_docs_check_entry,
        extra_argv=["--root", str(root)],
    )
    if not (root / "tools" / "irql_baseline.json").is_file():
        entry["warn_only"] = True
    return entry


def _kernel_stack_frames_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for the kernel stack-frame estimator (check #27)."""
    totals = report.get("totals", {}) if isinstance(report, dict) else {}
    if not isinstance(totals, dict):
        totals = {}
    new_findings = report.get("new_findings", []) if isinstance(report, dict) else []
    files_scanned = totals.get("files_scanned", 0)
    ok = (
        exit_code == 0
        and report.get("ok") is True
        and isinstance(files_scanned, int)
        and files_scanned >= 100
        and not new_findings
    )
    return _entry(
        "kernel_stack_frames_audit", ok,
        f"files={files_scanned} findings={totals.get('findings')} "
        f"new={len(new_findings) if isinstance(new_findings, list) else totals.get('new_findings')}",
        exit_code,
        files_scanned=files_scanned,
        gap_count=totals.get("findings"),
        baselined_count=totals.get("baselined_findings"),
        new_count=len(new_findings) if isinstance(new_findings, list) else totals.get("new_findings"),
        baseline_present=bool(report.get("baseline_present")) if isinstance(report, dict) else False,
    )


def _check_kernel_stack_frames(root: Path) -> Dict[str, object]:
    entry = _run_json_tool_check(
        root, "kernel_stack_frames_audit",
        "tools/audit_kernel_stack_frames.py", _kernel_stack_frames_check_entry,
        extra_argv=["--root", str(root)],
    )
    if not (root / "tools" / "stack_frame_baseline.json").is_file():
        entry["warn_only"] = True
    return entry


def _unsafe_safety_baseline_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for the unsafe SAFETY-coverage baseline (check #28)."""
    new_count = report.get("baseline_new_count", 0) if isinstance(report, dict) else 0
    ok = exit_code == 0 and report.get("ok") is True and new_count == 0
    return _entry(
        "unsafe_safety_baseline", ok,
        f"known={report.get('baseline_known')} new={new_count}",
        exit_code,
        baseline_known=report.get("baseline_known"),
        new_count=new_count,
        violation_count=new_count,
    )


def _check_unsafe_safety_baseline(root: Path) -> Dict[str, object]:
    return _run_json_tool_check(
        root, "unsafe_safety_baseline",
        "tools/audit_unsafe_safety.py", _unsafe_safety_baseline_check_entry,
        extra_argv=[
            "--baseline", "tools/unsafe_safety_baseline.json",
            "--root", str(root),
        ],
    )


def _test_coverage_baseline_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for the test-coverage baseline (check #29)."""
    new_count = report.get("baseline_new_count", 0) if isinstance(report, dict) else 0
    ok = exit_code == 0 and report.get("ok") is True and new_count == 0
    return _entry(
        "test_coverage_baseline", ok,
        f"known={report.get('baseline_known')} new={new_count}",
        exit_code,
        baseline_known=report.get("baseline_known"),
        new_count=new_count,
        violation_count=new_count,
    )


def _check_test_coverage_baseline(root: Path) -> Dict[str, object]:
    return _run_json_tool_check(
        root, "test_coverage_baseline",
        "tools/audit_test_coverage_matrix.py", _test_coverage_baseline_check_entry,
        extra_argv=[
            "--baseline", "tools/test_coverage_baseline.json",
            "--root", str(root),
        ],
    )


def _klog_budget_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for the klog pressure budget audit (check #30)."""
    totals = report.get("totals", {}) if isinstance(report, dict) else {}
    new_count = report.get("new_violations", 0) if isinstance(report, dict) else 0
    if isinstance(new_count, list):
        new_count = len(new_count)
    sites = totals.get("sites", 0) if isinstance(totals, dict) else 0
    files = totals.get("files_scanned", 0) if isinstance(totals, dict) else 0
    ok = (
        exit_code == 0 and report.get("ok") is True and new_count == 0
        and isinstance(sites, int) and sites >= 400
        and isinstance(files, int) and files >= 15
    )
    return _entry(
        "klog_budget_audit", ok,
        f"files={files} sites={sites} new={new_count}",
        exit_code,
        files_scanned=files,
        sites=sites,
        violation_count=report.get("violations") if isinstance(report, dict) else None,
        baselined_count=report.get("baselined_violations") if isinstance(report, dict) else None,
        new_count=new_count,
        baseline_present=report.get("baseline_present") if isinstance(report, dict) else None,
    )


def _check_klog_budget(root: Path) -> Dict[str, object]:
    return _run_json_tool_check(
        root, "klog_budget_audit",
        "tools/audit_klog_budget.py", _klog_budget_check_entry,
        extra_argv=[
            "--baseline", "tools/klog_budget_baseline.json",
            "--root", str(root),
        ],
    )


def _blocking_calls_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for the static blocking-calls audit (check #31)."""
    totals = report.get("totals", {}) if isinstance(report, dict) else {}
    handlers = totals.get("handlers", 0) if isinstance(totals, dict) else 0
    new_findings = report.get("new_findings", []) if isinstance(report, dict) else []
    new_count = len(new_findings) if isinstance(new_findings, list) else 0
    ok = (
        exit_code == 0 and report.get("ok") is True and new_count == 0
        and isinstance(handlers, int) and handlers >= 90
    )
    return _entry(
        "blocking_calls_audit", ok,
        f"handlers={handlers} new={new_count}",
        exit_code,
        handlers=handlers,
        gap_count=totals.get("findings") if isinstance(totals, dict) else None,
        baselined_count=totals.get("baselined_findings") if isinstance(totals, dict) else None,
        new_count=new_count,
        baseline_present=report.get("baseline_present") if isinstance(report, dict) else None,
    )


def _check_blocking_calls(root: Path) -> Dict[str, object]:
    return _run_json_tool_check(
        root, "blocking_calls_audit",
        "tools/audit_blocking_calls.py", _blocking_calls_check_entry,
        extra_argv=[
            "--baseline", "tools/blocking_baseline.json",
            "--root", str(root),
        ],
    )


def _synthetic_events_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for the no-synthetic-hardware-events audit (check #32)."""
    totals = report.get("totals", {}) if isinstance(report, dict) else {}
    if not isinstance(totals, dict):
        totals = {}
    new_violations = report.get("new_violations", []) if isinstance(report, dict) else []
    sites = totals.get("sites", 0)
    ok = (
        exit_code == 0 and report.get("ok") is True and not new_violations
        and isinstance(sites, int) and sites >= 1
    )
    return _entry(
        "synthetic_events_audit", ok,
        f"sites={sites} violations={totals.get('violations')} "
        f"baselined={totals.get('baselined_violations')} new={totals.get('new_violations')}",
        exit_code,
        sites=sites,
        violation_count=totals.get("violations"),
        baselined_count=totals.get("baselined_violations"),
        new_count=totals.get("new_violations"),
        baseline_present=bool(report.get("baseline_present")) if isinstance(report, dict) else False,
    )


def _check_synthetic_events(root: Path) -> Dict[str, object]:
    entry = _run_json_tool_check(
        root, "synthetic_events_audit",
        "tools/audit_synthetic_events.py", _synthetic_events_check_entry,
        extra_argv=["--root", str(root)],
    )
    if not (root / "tools" / "synthetic_events_baseline.json").is_file():
        entry["warn_only"] = True
    return entry


def _gate_isolation_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for the gate-4a isolation audit (check #33)."""
    totals = report.get("totals", {}) if isinstance(report, dict) else {}
    if not isinstance(totals, dict):
        totals = {}
    new_violations = report.get("new_violations", []) if isinstance(report, dict) else []
    gate_file = report.get("gate_file") if isinstance(report, dict) else None
    ok = (
        exit_code == 0 and report.get("ok") is True and not new_violations
        and bool(gate_file)
    )
    return _entry(
        "gate_isolation_audit", ok,
        f"violations={totals.get('violations')} baselined={totals.get('baselined_violations')} "
        f"new={totals.get('new_violations')} gate4a_present={report.get('gate4a_present')}",
        exit_code,
        violation_count=totals.get("violations"),
        baselined_count=totals.get("baselined_violations"),
        new_count=totals.get("new_violations"),
        baseline_present=bool(report.get("baseline_present")) if isinstance(report, dict) else False,
        gate4a_present=report.get("gate4a_present") if isinstance(report, dict) else None,
    )


def _check_gate_isolation(root: Path) -> Dict[str, object]:
    entry = _run_json_tool_check(
        root, "gate_isolation_audit",
        "tools/audit_gate_isolation.py", _gate_isolation_check_entry,
        extra_argv=["--root", str(root)],
    )
    if not (root / "tools" / "gate_isolation_baseline.json").is_file():
        entry["warn_only"] = True
    return entry


def _display_test_coverage_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for the display-model unit-test coverage audit (check #34)."""
    new_gaps = report.get("new_gaps", []) if isinstance(report, dict) else []
    ok = exit_code == 0 and report.get("ok") is True and not new_gaps
    return _entry(
        "display_test_coverage", ok,
        f"baselined={len(report.get('baselined_gaps', []))} new={len(new_gaps)}",
        exit_code,
        new_count=len(new_gaps),
        violation_count=len(new_gaps),
    )


def _check_display_test_coverage(root: Path) -> Dict[str, object]:
    entry = _run_json_tool_check(
        root, "display_test_coverage",
        "tools/audit_display_test_coverage.py", _display_test_coverage_check_entry,
        extra_argv=["--root", str(root)],
    )
    if not (root / "tools" / "display_test_coverage_baseline.json").is_file():
        entry["warn_only"] = True
    return entry


def _pci_bus_touch_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for the outside-our-device PCI/bus-touch audit (check #35)."""
    new_violations = report.get("new_violations", []) if isinstance(report, dict) else []
    totals = report.get("totals", {}) if isinstance(report, dict) else {}
    if not isinstance(totals, dict):
        totals = {}
    ok = exit_code == 0 and report.get("ok") is True and not new_violations
    return _entry(
        "pci_bus_touch_audit", ok,
        f"sites={totals.get('sites')} violations={totals.get('violations')} "
        f"baselined={totals.get('baselined_violations')} new={len(new_violations)}",
        exit_code,
        sites=totals.get("sites"),
        violation_count=totals.get("violations"),
        baselined_count=totals.get("baselined_violations"),
        new_count=len(new_violations),
        baseline_present=bool(report.get("baseline_present")) if isinstance(report, dict) else False,
    )


def _check_pci_bus_touch(root: Path) -> Dict[str, object]:
    entry = _run_json_tool_check(
        root, "pci_bus_touch_audit",
        "tools/audit_pci_bus_touch.py", _pci_bus_touch_check_entry,
        extra_argv=["--root", str(root)],
    )
    if not (root / "tools" / "pci_bus_touch_baseline.json").is_file():
        entry["warn_only"] = True
    return entry


def _debug_break_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for the debug-break/halt-hazard audit (check #36)."""
    new_violations = report.get("new_violations", []) if isinstance(report, dict) else []
    totals = report.get("totals", {}) if isinstance(report, dict) else {}
    if not isinstance(totals, dict):
        totals = {}
    ok = exit_code == 0 and report.get("ok") is True and not new_violations
    return _entry(
        "debug_break_audit", ok,
        f"sites={totals.get('sites')} violations={totals.get('violations')} "
        f"baselined={totals.get('baselined_violations')} new={len(new_violations)}",
        exit_code,
        sites=totals.get("sites"),
        violation_count=totals.get("violations"),
        baselined_count=totals.get("baselined_violations"),
        new_count=len(new_violations),
        baseline_present=bool(report.get("baseline_present")) if isinstance(report, dict) else False,
    )


def _check_debug_break(root: Path) -> Dict[str, object]:
    entry = _run_json_tool_check(
        root, "debug_break_audit",
        "tools/audit_debug_break_sites.py", _debug_break_check_entry,
        extra_argv=["--root", str(root)],
    )
    if not (root / "tools" / "debug_break_baseline.json").is_file():
        entry["warn_only"] = True
    return entry


def _dma_allocation_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for the raw-Mm/DmaAllocation allocation audit (check #38)."""
    new_violations = report.get("new_violations", []) if isinstance(report, dict) else []
    totals = report.get("totals", {}) if isinstance(report, dict) else {}
    if not isinstance(totals, dict):
        totals = {}
    ok = exit_code == 0 and report.get("ok") is True and not new_violations
    return _entry(
        "dma_allocation_audit", ok,
        f"sites={totals.get('sites')} violations={totals.get('violations')} "
        f"baselined={totals.get('baselined_violations')} new={len(new_violations)}",
        exit_code,
        sites=totals.get("sites"),
        violation_count=totals.get("violations"),
        baselined_count=totals.get("baselined_violations"),
        new_count=len(new_violations),
        baseline_present=bool(report.get("baseline_present")) if isinstance(report, dict) else False,
    )


def _check_dma_allocation(root: Path) -> Dict[str, object]:
    entry = _run_json_tool_check(
        root, "dma_allocation_audit",
        "tools/audit_dma_allocation.py", _dma_allocation_check_entry,
        extra_argv=["--root", str(root)],
    )
    if not (root / "tools" / "dma_allocation_baseline.json").is_file():
        entry["warn_only"] = True
    return entry


def _gate_ledger_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for the gate parity/acceptance ledger audit (check #37)."""
    new_violations = report.get("new_violations", []) if isinstance(report, dict) else []
    totals = report.get("totals", {}) if isinstance(report, dict) else {}
    if not isinstance(totals, dict):
        totals = {}
    ok = exit_code == 0 and report.get("ok") is True and not new_violations
    return _entry(
        "gate_ledger_audit", ok,
        f"sites={totals.get('sites')} violations={totals.get('violations')} "
        f"baselined={totals.get('baselined_violations')} new={len(new_violations)}",
        exit_code,
        sites=totals.get("sites"),
        violation_count=totals.get("violations"),
        baselined_count=totals.get("baselined_violations"),
        new_count=len(new_violations),
        baseline_present=bool(report.get("baseline_present")) if isinstance(report, dict) else False,
    )


def _check_gate_ledger(root: Path) -> Dict[str, object]:
    entry = _run_json_tool_check(
        root, "gate_ledger_audit",
        "tools/audit_gate_ledger.py", _gate_ledger_check_entry,
        extra_argv=["--root", str(root)],
    )
    if not (root / "tools" / "gate_ledger_baseline.json").is_file():
        entry["warn_only"] = True
    return entry


def _docs_links_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for a parsed docs-links report."""
    broken = report.get("broken_links", []) if isinstance(report, dict) else []
    ok = exit_code == 0 and report.get("ok") is True
    return _entry(
        "docs_links", ok,
        f"files={report.get('files_scanned')} "
        f"checked={report.get('links_checked')} broken={report.get('broken_count')}",
        exit_code,
        files_scanned=report.get("files_scanned"),
        links_checked=report.get("links_checked"),
        broken_count=report.get("broken_count"),
    )


def _klog_tags_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for a parsed klog-tag audit report."""
    violations = report.get("violations", []) if isinstance(report, dict) else []
    ok = exit_code == 0 and report.get("ok") is True
    return _entry(
        "klog_tags", ok,
        f"unique_tags={report.get('tag_count')} "
        f"sites={report.get('site_count')} violations={len(violations)}",
        exit_code,
        tag_count=report.get("tag_count"),
        site_count=report.get("site_count"),
        violation_count=len(violations),
    )


def _check_klog_tags(root: Path) -> Dict[str, object]:
    try:
        proc = _run(
            [sys.executable, str(root / "tools" / "audit_klog_tags.py"),
             "--check", "--root", str(root), "--json"],
            root,
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        return _entry("klog_tags", False, f"invocation failed: {exc}")
    try:
        report = json.loads(proc.stdout)
    except (json.JSONDecodeError, ValueError):
        return _entry("klog_tags", False, f"unparseable JSON output: {_tail(proc.stdout or proc.stderr)}", proc.returncode)
    if not isinstance(report, dict):
        return _entry("klog_tags", False, "JSON output is not an object", proc.returncode)
    return _klog_tags_check_entry(report, proc.returncode)


def _generated_docs_freshness_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for a parsed generated-docs freshness report."""
    stale = report.get("stale", []) if isinstance(report, dict) else []
    ok = exit_code == 0 and report.get("ok") is True
    return _entry(
        "generated_docs_freshness", ok,
        f"checked={report.get('checked_count')} stale={len(stale)}",
        exit_code,
        checked_count=report.get("checked_count"),
        stale_count=len(stale),
    )


def _check_generated_docs_freshness(root: Path) -> Dict[str, object]:
    return _run_json_tool_check(
        root, "generated_docs_freshness",
        "tools/audit_generated_docs_fresh.py", _generated_docs_freshness_check_entry,
        extra_argv=["--root", str(root)],
    )


def _evo_constants_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for a parsed EVO-constants audit report."""
    mismatches = report.get("mismatches", []) if isinstance(report, dict) else []
    ok = exit_code == 0 and report.get("ok") is True
    return _entry(
        "evo_constants_audit", ok,
        f"checked={report.get('checked')} mismatches={len(mismatches)} "
        f"ref_missing={report.get('ref_missing', False)}",
        exit_code,
        checked_count=report.get("checked"),
        mismatch_count=len(mismatches),
        ref_missing=report.get("ref_missing", False),
    )


def _check_evo_constants_audit(root: Path) -> Dict[str, object]:
    return _run_json_tool_check(
        root, "evo_constants_audit",
        "tools/audit_evo_constants.py", _evo_constants_check_entry,
    )


def _inf_pci_ids_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for a parsed INF PCI-ID generation check."""
    failures = report.get("check_failures", []) if isinstance(report, dict) else []
    ok = exit_code == 0 and report.get("ok") is True
    return _entry(
        "inf_pci_ids", ok,
        f"in_inf={report.get('in_inf_count')} in_core={report.get('in_core_count')} "
        f"missing={len(report.get('missing_in_inf', []))} "
        f"extra={len(report.get('extra_in_inf', []))}",
        exit_code,
        in_inf_count=report.get("in_inf_count"),
        in_core_count=report.get("in_core_count"),
        missing_count=len(report.get("missing_in_inf", [])),
        extra_count=len(report.get("extra_in_inf", [])),
        check_failure_count=len(failures),
    )


def _check_inf_pci_ids(root: Path) -> Dict[str, object]:
    return _run_json_tool_check(
        root, "inf_pci_ids",
        "tools/gen_inf_pci_ids.py", _inf_pci_ids_check_entry,
        extra_argv=["--check", "--root", str(root)],
    )


def _check_docs_links(root: Path) -> Dict[str, object]:
    try:
        proc = _run(
            [sys.executable, str(root / "tools" / "check_docs_links.py"),
             "--root", str(root), "--json"],
            root,
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        return _entry("docs_links", False, f"invocation failed: {exc}")
    try:
        report = json.loads(proc.stdout)
    except (json.JSONDecodeError, ValueError):
        return _entry("docs_links", False, f"unparseable JSON output: {_tail(proc.stdout or proc.stderr)}", proc.returncode)
    if not isinstance(report, dict):
        return _entry("docs_links", False, "JSON output is not an object", proc.returncode)
    return _docs_links_check_entry(report, proc.returncode)


def _unittest_detail(proc: subprocess.CompletedProcess) -> str:
    output = (proc.stderr or "") + (proc.stdout or "")
    match = UNITTEST_RAN_RE.search(output)
    ran = match.group(1) if match else "?"
    verdict = "OK" if proc.returncode == 0 else "FAILED"
    return f"Ran {ran} tests: {verdict}"


def _parity_timeout_s(env: Optional[Dict[str, str]] = None) -> int:
    """Timeout (seconds) for the nested ``parity_tests`` suite.

    Reads ``NVDRIVER_PARITY_TIMEOUT_S`` from ``env`` (default:
    ``os.environ``); unset, unparsable, or non-positive values fall
    back to ``DEFAULT_PARITY_TIMEOUT_S`` (300). Only the
    ``parity_tests`` check uses this override; every other check
    keeps its own timeout.
    """
    source = os.environ if env is None else env
    raw = source.get(PARITY_TIMEOUT_ENV)
    if raw is None:
        return DEFAULT_PARITY_TIMEOUT_S
    try:
        value = int(str(raw).strip())
    except (TypeError, ValueError):
        return DEFAULT_PARITY_TIMEOUT_S
    return value if value > 0 else DEFAULT_PARITY_TIMEOUT_S


def _check_unittest_suite(root: Path, name: str, start_dir: str,
                          env_extra: Optional[Dict[str, str]] = None,
                          timeout: Optional[int] = None,
                          parallel: bool = False) -> Dict[str, object]:
    try:
        kwargs = {} if timeout is None else {"timeout": timeout}
        if parallel:
            # Capped-parallel runner (tools/run_parity_tests.py): same
            # discovered tests and summary contract, cap
            # min(cores//2, 4) by default (NVDRIVER_PARITY_JOBS
            # overrides; 1 = serial fallback inside the runner).
            argv = [
                sys.executable, str(root / "tools" / "run_parity_tests.py"),
                "--start-dir", start_dir, "--top-level", start_dir,
            ]
            timing_json = os.environ.get("NVDRIVER_PARITY_TIMING_JSON")
            if timing_json:
                argv += ["--timing-json", timing_json]
        else:
            argv = [sys.executable, "-m", "unittest", "discover", "-s", start_dir]
        proc = _run(argv, root, env_extra=env_extra, **kwargs)
    except (OSError, subprocess.TimeoutExpired) as exc:
        return _entry(name, False, f"invocation failed: {exc}")
    return _entry(name, proc.returncode == 0, _unittest_detail(proc), proc.returncode)


def _check_clean_room_tracked(root: Path) -> Dict[str, object]:
    name = "clean_room_tracked_files"
    try:
        tracked = list_tracked_files(root)
    except (OSError, RuntimeError) as exc:
        return _entry(name, False, f"invocation failed: {exc}")
    violations = find_forbidden_tracked_files(tracked)
    detail = (
        f"{len(violations)} forbidden tracked file(s): {', '.join(violations[:5])}"
        if violations
        else f"0 forbidden tracked files among {len(tracked)} tracked files"
    )
    return _entry(name, not violations, detail, 0, tracked_count=len(tracked),
                  violations=violations)


def _handoff_structure_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for a parsed HANDOFF-structure audit report.

    WARN-only for now: the entry carries its real ok state plus
    ``warn_only=True`` so findings (known HANDOFF ordering issues the
    KMD lead is fixing) never fail the aggregate scorecard.
    """
    duplicates = report.get("duplicates", []) if isinstance(report, dict) else []
    out_of_order = report.get("out_of_order", []) if isinstance(report, dict) else []
    unnumbered = report.get("unnumbered", []) if isinstance(report, dict) else []
    unresolved = report.get("unresolved_refs", []) if isinstance(report, dict) else []
    unknown_tags = report.get("unknown_tags", []) if isinstance(report, dict) else []
    vm_h_missing = report.get("vm_h_missing", []) if isinstance(report, dict) else []
    weak_claims = report.get("weak_claims", []) if isinstance(report, dict) else []
    violations = (
        len(duplicates) + len(out_of_order) + len(unnumbered)
        + len(unresolved) + len(unknown_tags) + len(vm_h_missing)
    )
    ok = exit_code == 0 and report.get("ok") is True
    return _entry(
        "handoff_structure", ok,
        f"entries={report.get('entries')} duplicates={len(duplicates)} "
        f"out_of_order={len(out_of_order)} unnumbered={len(unnumbered)} "
        f"unresolved={len(unresolved)} unknown_tags={len(unknown_tags)} "
        f"vm_h={len(vm_h_missing)} weak_claims={len(weak_claims)} (WARN only)",
        exit_code,
        warn_only=True,
        entries=report.get("entries"),
        duplicate_count=len(duplicates),
        out_of_order_count=len(out_of_order),
        unnumbered_count=len(unnumbered),
        unresolved_count=len(unresolved),
        unknown_tag_count=len(unknown_tags),
        vm_h_count=len(vm_h_missing),
        weak_claim_count=len(weak_claims),
        violation_count=violations,
    )


def _check_handoff_structure(root: Path) -> Dict[str, object]:
    return _run_json_tool_check(
        root, "handoff_structure",
        "tools/audit_handoff_structure.py", _handoff_structure_check_entry,
        extra_argv=["--root", str(root)],
    )


def _cargo_workspace_includes_guarded_member(root: Path) -> bool:
    cargo_toml = root / "Cargo.toml"
    try:
        return CARGO_GUARDED_MEMBER in cargo_toml.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return False


def _panic_sites_baseline_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for a panic-sites baseline comparison."""
    new_count = report.get("baseline_new_count", 0) if isinstance(report, dict) else 0
    ok = exit_code == 0 and report.get("ok") is True and new_count == 0
    return _entry(
        "panic_sites_baseline", ok,
        f"known={report.get('baseline_known')} new={new_count}",
        exit_code,
        baseline_known=report.get("baseline_known"),
        new_count=new_count,
        violation_count=new_count,
    )


def _check_panic_sites_baseline(root: Path) -> Dict[str, object]:
    return _run_json_tool_check(
        root, "panic_sites_baseline",
        "tools/audit_panic_sites.py", _panic_sites_baseline_check_entry,
        extra_argv=[
            "--baseline", "tools/panic_sites_baseline.json",
            "--root", str(root),
        ],
    )


def _model_wiring_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for a parsed model-wiring audit report.

    Pass condition (check #20): valid JSON with ``ok`` and at least
    20 scanned models, zero tool errors. The WIRED/PARTIAL/UNWIRED
    distribution is reported only: offline pure models routinely land
    before their KMD wiring, so UNWIRED models must not fail the
    scorecard.
    """
    totals = report.get("totals", {}) if isinstance(report, dict) else {}
    models = report.get("models", []) if isinstance(report, dict) else []
    if not isinstance(totals, dict):
        totals = {}
    if not isinstance(models, list):
        models = []
    total_models = totals.get("models", len(models))
    wired = totals.get("WIRED", sum(1 for m in models if isinstance(m, dict) and m.get("status") == "WIRED"))
    partial = totals.get("PARTIAL", sum(1 for m in models if isinstance(m, dict) and m.get("status") == "PARTIAL"))
    unwired = totals.get("UNWIRED", sum(1 for m in models if isinstance(m, dict) and m.get("status") == "UNWIRED"))
    ok = exit_code == 0 and report.get("ok") is True and isinstance(total_models, int) and total_models >= 20
    return _entry(
        "model_wiring_audit", ok,
        f"models={total_models} wired={wired} partial={partial} unwired={unwired}",
        exit_code,
        total_models=total_models,
        wired_count=wired,
        partial_count=partial,
        unwired_count=unwired,
    )


def _check_model_wiring(root: Path) -> Dict[str, object]:
    return _run_json_tool_check(
        root, "model_wiring_audit",
        "tools/audit_model_wiring.py", _model_wiring_check_entry,
        extra_argv=["--root", str(root)],
    )


def _kmd_readiness_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for a parsed KMD-readiness audit report.

    Pass condition (check #21): valid JSON with ``ok``, at least 34
    mapped items (the 34-stub checklist floor), zero unknown
    handlers and zero handlers missing from ``dxgk.rs``. The
    READY_TO_WIRE / NEEDS_WDK_PROBE / NEEDS_HARDWARE_GATE counts are
    informational: blocked handlers are tracked work, not tool
    failures.
    """
    totals = report.get("totals", {}) if isinstance(report, dict) else {}
    if not isinstance(totals, dict):
        totals = {}
    unknown = report.get("unknown_handlers", []) if isinstance(report, dict) else []
    missing = report.get("missing_in_dxgk", []) if isinstance(report, dict) else []
    unknown = unknown if isinstance(unknown, list) else []
    missing = missing if isinstance(missing, list) else []
    total = totals.get("items", 0)
    ok = (
        exit_code == 0
        and report.get("ok") is True
        and isinstance(total, int)
        and total >= 34
        and len(unknown) == 0
        and len(missing) == 0
    )
    return _entry(
        "kmd_readiness_audit", ok,
        f"items={total} ready={totals.get('READY_TO_WIRE')} "
        f"wdk_probe={totals.get('NEEDS_WDK_PROBE')} "
        f"hardware_gate={totals.get('NEEDS_HARDWARE_GATE')} "
        f"unknown={len(unknown)} missing={len(missing)}",
        exit_code,
        total=total,
        ready_count=totals.get("READY_TO_WIRE"),
        wdk_probe_count=totals.get("NEEDS_WDK_PROBE"),
        hardware_gate_count=totals.get("NEEDS_HARDWARE_GATE"),
        unknown_count=len(unknown),
        missing_count=len(missing),
    )


def _check_kmd_readiness(root: Path) -> Dict[str, object]:
    return _run_json_tool_check(
        root, "kmd_readiness_audit",
        "tools/audit_kmd_readiness.py", _kmd_readiness_check_entry,
        extra_argv=["--root", str(root)],
    )


def _docs_metadata_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for a parsed docs-metadata audit report.

    Pass condition (check #22): valid JSON with ``ok``, the full
    model-doc set scanned (>= 14 docs), and zero untagged evidence
    violations, missing UNVERIFIED disclosures, clean-room
    violations or broken generated headers.
    """
    totals = report.get("totals", {}) if isinstance(report, dict) else {}
    if not isinstance(totals, dict):
        totals = {}
    model_docs = totals.get("model_docs", 0)
    untagged = totals.get("untagged_violations", 0)
    no_disclosure = totals.get("docs_without_disclosure", 0)
    cleanroom = totals.get("cleanroom_violations", 0)
    broken = totals.get("broken_generated_headers", 0)
    ok = (
        exit_code == 0
        and report.get("ok") is True
        and isinstance(model_docs, int)
        and model_docs >= 14
        and untagged == 0
        and no_disclosure == 0
        and cleanroom == 0
        and broken == 0
    )
    return _entry(
        "docs_metadata_audit", ok,
        f"model_docs={model_docs} untagged={untagged} "
        f"no_disclosure={no_disclosure} cleanroom={cleanroom} "
        f"broken_headers={broken} negated={totals.get('negated_disclosures')}",
        exit_code,
        model_docs=model_docs,
        untagged_count=untagged,
        no_disclosure_count=no_disclosure,
        cleanroom_count=cleanroom,
        broken_header_count=broken,
        negated_count=totals.get("negated_disclosures"),
    )


def _check_docs_metadata(root: Path) -> Dict[str, object]:
    return _run_json_tool_check(
        root, "docs_metadata_audit",
        "tools/audit_docs_metadata.py", _docs_metadata_check_entry,
        extra_argv=["--root", str(root)],
    )


def _clean_room_sources_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for a parsed clean-room source audit report.

    Pass condition (check #23): valid JSON with ``ok`` (zero
    violations, every dump-path hit backed by a current shrink-only
    baseline entry with no stale entries, zero orphan modules) and a
    non-trivial number of files actually scanned.
    """
    totals = report.get("totals", {}) if isinstance(report, dict) else {}
    if not isinstance(totals, dict):
        totals = {}
    violations = report.get("violations", []) if isinstance(report, dict) else []
    orphans = report.get("orphan_modules", []) if isinstance(report, dict) else []
    allowlisted = (
        report.get("allowlisted_firmware_test_paths", [])
        if isinstance(report, dict)
        else []
    )
    files_scanned = totals.get("files_scanned", 0)
    ok = (
        exit_code == 0
        and report.get("ok") is True
        and isinstance(files_scanned, int)
        and files_scanned >= 100
        and not violations
        and not orphans
    )
    return _entry(
        "clean_room_sources_audit", ok,
        f"files={files_scanned} violations={len(violations) if isinstance(violations, list) else totals.get('violations')} "
        f"allowlisted={len(allowlisted) if isinstance(allowlisted, list) else totals.get('allowlisted')} "
        f"orphans={len(orphans) if isinstance(orphans, list) else totals.get('orphan_modules')}",
        exit_code,
        files_scanned=files_scanned,
        violation_count=len(violations) if isinstance(violations, list) else totals.get("violations"),
        allowlisted_count=len(allowlisted) if isinstance(allowlisted, list) else totals.get("allowlisted"),
        orphan_count=len(orphans) if isinstance(orphans, list) else totals.get("orphan_modules"),
    )


def _check_clean_room_sources(root: Path) -> Dict[str, object]:
    return _run_json_tool_check(
        root, "clean_room_sources_audit",
        "tools/audit_clean_room_sources.py", _clean_room_sources_check_entry,
        extra_argv=["--root", str(root)],
    )


def _rust_crate_hygiene_check_entry(report: Dict[str, object], exit_code: Optional[int]) -> Dict[str, object]:
    """Scorecard entry for a parsed rust-crate-hygiene audit report.

    Pass condition (check #24): valid JSON with ``ok``, all three
    crate roots checked, at least 100 files scanned, both manifests
    checked, and zero violations (missing crate attributes,
    non-test std/unsafe/alloc usage, external dependencies).
    """
    totals = report.get("totals", {}) if isinstance(report, dict) else {}
    if not isinstance(totals, dict):
        totals = {}
    violations = report.get("violations", []) if isinstance(report, dict) else []
    crates_checked = totals.get("crates_checked", 0)
    files_scanned = totals.get("files_scanned", 0)
    manifests_checked = totals.get("manifests_checked", 0)
    violation_count = (
        len(violations) if isinstance(violations, list)
        else totals.get("violations")
    )
    ok = (
        exit_code == 0
        and report.get("ok") is True
        and crates_checked == 3
        and isinstance(files_scanned, int)
        and files_scanned >= 100
        and manifests_checked == 2
        and violation_count == 0
    )
    return _entry(
        "rust_crate_hygiene_audit", ok,
        f"crates={crates_checked} files={files_scanned} "
        f"manifests={manifests_checked} violations={violation_count}",
        exit_code,
        crates_checked=crates_checked,
        files_scanned=files_scanned,
        manifests_checked=manifests_checked,
        violation_count=violation_count,
    )


def _check_rust_crate_hygiene(root: Path) -> Dict[str, object]:
    return _run_json_tool_check(
        root, "rust_crate_hygiene_audit",
        "tools/audit_rust_crate_hygiene.py", _rust_crate_hygiene_check_entry,
        extra_argv=["--root", str(root)],
    )


def _check_cargo(root: Path, skip_cargo: bool) -> Dict[str, object]:
    name = "cargo_test_workspace"
    if skip_cargo:
        return _entry(name, True, "skipped (--skip-cargo)", None, skipped=True)
    if _cargo_workspace_includes_guarded_member(root):
        return _entry(
            name, True,
            "skipped: workspace includes apps/nvdriver-cpl (never cargo-built by this runner)",
            None, skipped=True,
        )
    try:
        proc = _run(["cargo", "test", "--workspace"], root, timeout=1800)
    except (OSError, subprocess.TimeoutExpired) as exc:
        return _entry(name, False, f"invocation failed: {exc}")
    detail = "cargo test --workspace passed" if proc.returncode == 0 else _tail(proc.stderr or proc.stdout)
    return _entry(name, proc.returncode == 0, detail, proc.returncode)


def run_all_checks(skip_cargo: bool = False, root: Optional[Path] = None) -> Dict[str, object]:
    """Execute every offline check and return the scorecard dict."""
    repo = Path(root) if root is not None else REPO_ROOT
    checks = [
        _check_inf_hygiene(repo),
        _check_wddm_audit(repo),
        _check_provenance_and_scripts(repo),
        _check_display_ddi_audit(repo),
        _check_zero_external_deps(repo),
        _check_pure_rust_invariants(repo),
        _check_umd_abi_audit(repo),
        _check_unlock_parity_audit(repo),
        _check_arch_matrix_audit(repo),
        _check_docs_links(repo),
        _check_klog_tags(repo),
        _check_generated_docs_freshness(repo),
        _check_evo_constants_audit(repo),
        _check_inf_pci_ids(repo),
        _check_unittest_suite(repo, "pe_gate_tests", "tests/kernel-module-gate"),
        # Cascade opt-in (G6-6): nested-parity/dashboard cascade tests
        # skip in default discover; the scorecard path enables them
        # here — unless already nested (PARITY_RUNNER_ENV set by a
        # cascade test's subprocess), where cascades stay off so
        # depth is bounded at one nested scorecard (DS-W2 J4 timing:
        # dashboard trio alone is 697 s under load).
        _check_unittest_suite(
            repo, "parity_tests", "tests/parity",
            env_extra=(
                {}
                if os.environ.get(PARITY_RUNNER_ENV) == "1"
                else {CASCADE_ENV: "1"}
            ),
            timeout=_parity_timeout_s(),
            parallel=True,
        ),
        _check_clean_room_tracked(repo),
        # Parity check 18 (WARN-only for now; see _handoff_structure_check_entry).
        _check_handoff_structure(repo),
        _check_cargo(repo, skip_cargo),
        # Check #19 (next free at authoring time; renumber at merge if
        # a concurrent check took this slot first).
        _check_panic_sites_baseline(repo),
        # Check #20: model-to-KMD wiring coverage (distribution is
        # informational; see _model_wiring_check_entry).
        _check_model_wiring(repo),
        # Check #21: DDI-to-model readiness matrix (counts are
        # informational; see _kmd_readiness_check_entry).
        _check_kmd_readiness(repo),
        # Check #22: docs evidence-tag/disclosure parity gate.
        _check_docs_metadata(repo),
        # Check #23: clean-room source audit + orphan module gate.
        _check_clean_room_sources(repo),
        # Check #24: rust crate hygiene (#![no_std] / forbid unsafe /
        # zero alloc / path-only manifests).
        _check_rust_crate_hygiene(repo),
        # Check #25: kernel-wddm host type-check (known unwinding
        # message only; WARN-only if slow or cargo missing).
        _check_kernel_wddm_host(repo),
        # Check #26: IRQL documentation audit vs reviewed baseline
        # (WARN-only while the baseline file is absent).
        _check_irql_docs(repo),
        # Check #27: kernel stack-frame estimator vs reviewed baseline.
        _check_kernel_stack_frames(repo),
        # Check #28: unsafe SAFETY-coverage baseline (may only shrink).
        _check_unsafe_safety_baseline(repo),
        # Check #29: test-coverage baseline (modules without fuzz/diff tests).
        _check_test_coverage_baseline(repo),
        # Check #30: klog pressure budget (hot/loop unguarded record sites; may only shrink).
        _check_klog_budget(repo),
        # Check #31: static blocking-calls audit (unbounded loops/waits; may only shrink).
        _check_blocking_calls(repo),
        # Check #32: no synthetic hardware events outside the display-only DDI.
        _check_synthetic_events(repo),
        # Check #33: gate-4a isolation (no EVO alloc/kick/update reachable from 4a).
        _check_gate_isolation(repo),
        # Check #34: display-model unit-test coverage (new gaps fail; baseline may only shrink).
        _check_display_test_coverage(repo),
        # Check #35: outside-our-device PCI/bus touch (new violations fail; baseline may only shrink).
        _check_pci_bus_touch(repo),
        # Check #36: debug-break & halt hazards (new violations fail; baseline may only shrink).
        _check_debug_break(repo),
        # Check #37: gate-claim docs vs HANDOFF evidence tags (new violations fail; baseline may only shrink).
        _check_gate_ledger(repo),
        # Check #38: offline Windows INF lint (all six rule groups pass; zero errors, fail-closed).
        _check_inf_lint(repo),
        # Check #39: raw-Mm DMA / DmaAllocation inventory (new sites fail; baseline may only shrink).
        _check_dma_allocation(repo),
    ]
    return build_scorecard(checks)


def _print_text_report(scorecard: Dict[str, object]) -> None:
    print("Offline parity scorecard")
    for entry in scorecard["checks"]:
        if entry.get("skipped"):
            status = "SKIP"
        elif entry.get("warn_only") and not entry.get("ok"):
            status = "WARN"
        elif entry.get("ok"):
            status = "PASS"
        else:
            status = "FAIL"
        print(f"[{status}] {entry['name']}: {entry['detail']}")
    summary = scorecard["summary"]
    verdict = "PASSED" if scorecard["ok"] else "FAILED"
    print(
        f"Scorecard {verdict} "
        f"(passed={summary['passed']} failed={summary['failed']} "
        f"skipped={summary['skipped']} total={summary['total']})"
    )


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Unified offline parity runner (INF hygiene, WDDM audit, "
                    "PE-gate + parity tests, clean-room tracked-file check, "
                    "optional cargo tests)."
    )
    parser.add_argument("--json", action="store_true", help="print JSON scorecard")
    parser.add_argument(
        "--skip-cargo", action="store_true",
        help="skip `cargo test --workspace`",
    )
    args = parser.parse_args(argv)

    scorecard = run_all_checks(skip_cargo=args.skip_cargo)
    if args.json:
        print(json.dumps(scorecard, indent=2))
    else:
        _print_text_report(scorecard)
    return 0 if scorecard["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
