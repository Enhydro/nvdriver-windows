"""Audit composition, baseline handling, and report assembly."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Dict, List, Optional, Set, Tuple

from .constants import DEFAULT_BASELINE, DEFAULT_LIMITS, MAX_TEXT_CHARS
from .scans import (
    Finding,
    check_escape_test_presence,
    check_f7_admin_device,
    collect_ignored_escape_gates,
    scan_escape_f1_f4,
    scan_protection_and_capture,
    synthetic_summary,
)

REPO_ROOT = Path(__file__).resolve().parents[2]


def gap_key(entry: Dict[str, object]) -> str:
    """Stable baseline key for one finding."""
    return "|".join(str(entry.get(k, "")) for k in ("file", "fn", "kind", "detail"))


def load_baseline(path: Path) -> Tuple[List[Dict[str, object]], Dict[str, int]]:
    """Load shrink-only gap entries and pinned limits from a baseline."""
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return [], dict(DEFAULT_LIMITS)
    if not isinstance(data, dict):
        return [], dict(DEFAULT_LIMITS)
    entries = data.get("gaps", [])
    gaps = [e for e in entries if isinstance(e, dict)] if isinstance(entries, list) else []
    limits = dict(DEFAULT_LIMITS)
    raw_limits = data.get("limits", {})
    if isinstance(raw_limits, dict):
        for key in DEFAULT_LIMITS:
            value = raw_limits.get(key)
            if isinstance(value, int) and value >= 0:
                limits[key] = value
    return gaps, limits


def _hard_violation(
    file: str, fn: str, kind: str, detail: str, text: str
) -> Finding:
    return {
        "file": file,
        "fn": fn,
        "kind": kind,
        "detail": detail,
        "text": text[:MAX_TEXT_CHARS],
        "baseline_eligible": False,
    }


def _synthetic_hard_violations(
    synthetic: Dict[str, object], limits: Dict[str, int]
) -> List[Finding]:
    violations: List[Finding] = []
    allowed = int(synthetic["allowlisted_display_only"])
    allowed_max = limits["synthetic_vblank_allowlist_max"]
    if allowed > allowed_max:
        violations.append(
            _hard_violation(
                "kernel-wddm/src",
                "-",
                "synthetic_vblank_allowance_growth",
                f"allowlisted_display_only={allowed}>max={allowed_max}",
                "display-only software vsync allowance grew",
            )
        )
    gaps = int(synthetic["synthetic_event_baseline_gaps"])
    gaps_max = limits["synthetic_event_baseline_max"]
    if gaps > gaps_max:
        violations.append(
            _hard_violation(
                "tools/synthetic_events_baseline.json",
                "-",
                "synthetic_vblank_baseline_growth",
                f"gaps={gaps}>max={gaps_max}",
                "synthetic events baseline grew",
            )
        )
    for violation in synthetic.get("new_violations", []):
        if isinstance(violation, dict):
            violations.append(
                _hard_violation(
                    str(violation.get("file", "?")),
                    str(violation.get("fn", "?")),
                    "synthetic_event_violation",
                    f"{violation.get('kind', '?')}:{violation.get('detail', '?')}",
                    str(violation.get("text", "")),
                )
            )
    return violations


def _partition_findings(
    findings: List[Finding],
    baseline_keys: Set[str],
    hard_violations: List[Finding],
) -> Tuple[List[Finding], List[Finding], List[str]]:
    new_violations: List[Finding] = []
    baselined: List[Finding] = []
    for finding in findings:
        if finding["baseline_eligible"] and gap_key(finding) in baseline_keys:
            baselined.append(finding)
        else:
            new_violations.append(finding)
    new_violations.extend(hard_violations)
    current_keys = {gap_key(f) for f in findings if f["baseline_eligible"]}
    stale = sorted(baseline_keys - current_keys)
    return new_violations, baselined, stale


def _build_escape_gates(
    root: Path, escape_counts: Dict[str, int]
) -> Tuple[Dict[str, Dict[str, object]], List[str]]:
    ignored = collect_ignored_escape_gates(root)
    f7_plain_create = check_f7_admin_device(root)
    gates: Dict[str, Dict[str, object]] = {}
    reasons: List[str] = []
    for gate_id in range(1, 8):
        sources = list(ignored.get(gate_id, []))
        if gate_id == 1 and escape_counts["escape_f1_sites"] > 0:
            sources.append(f"{escape_counts['escape_f1_sites']} open site(s)")
        if gate_id == 4 and escape_counts["escape_f4_sites"] > 0:
            sources.append(f"{escape_counts['escape_f4_sites']} open site(s)")
        if gate_id == 7 and f7_plain_create:
            sources.append("plain IoCreateDevice")
        closed = not sources
        gates[f"escape_f{gate_id}"] = {"closed": closed, "sources": sources}
        if not closed:
            reasons.append(f"escape_f{gate_id}_open")
    return gates, reasons


def _readiness_reasons(
    findings: List[Finding],
    new_violations: List[Finding],
    gate_reasons: List[str],
) -> Tuple[List[str], List[Finding]]:
    protection_claims = [
        f
        for f in findings
        if f["kind"] in ("hdcp_opm_claim", "analog_copy_protection_claim")
    ]
    reasons = list(gate_reasons)
    if protection_claims:
        reasons.append("protection_claims_open")
    if any(v["kind"] == "capture_injection" for v in new_violations):
        reasons.append("capture_injection_violation")
    missing_tests = any(
        str(v["kind"]).startswith("escape_")
        and str(v["kind"]).endswith("_test_missing")
        for v in new_violations
    )
    if missing_tests:
        reasons.append("escape_regression_test_missing")
    if any(str(v["kind"]).startswith("synthetic_") for v in new_violations):
        reasons.append("synthetic_vblank_growth")
    if new_violations:
        reasons.append("new_violations")
    return reasons, protection_claims


def _counts_by_kind(findings: List[Finding]) -> Dict[str, int]:
    counts: Dict[str, int] = {}
    for finding in findings:
        kind = str(finding["kind"])
        counts[kind] = counts.get(kind, 0) + 1
    return counts


def audit_capture_readiness(
    root: Optional[Path] = None,
    baseline_path: Optional[Path] = None,
) -> Dict[str, object]:
    """Run all capture-readiness checks and return a JSON-ready report."""
    base = (root or REPO_ROOT).resolve()
    baseline_file = baseline_path or (base / DEFAULT_BASELINE)
    baseline_present = baseline_file.is_file()
    if baseline_present:
        entries, limits = load_baseline(baseline_file)
    else:
        entries, limits = [], dict(DEFAULT_LIMITS)
    baseline_keys = {gap_key(e) for e in entries}

    findings = scan_protection_and_capture(base)
    escape_findings, escape_counts = scan_escape_f1_f4(base)
    findings.extend(escape_findings)
    findings.extend(check_escape_test_presence(base))

    synthetic = synthetic_summary(base)
    hard = _synthetic_hard_violations(synthetic, limits)
    new_violations, baselined, stale = _partition_findings(
        findings, baseline_keys, hard
    )
    gates, gate_reasons = _build_escape_gates(base, escape_counts)
    reasons, protection_claims = _readiness_reasons(
        findings, new_violations, gate_reasons
    )

    return {
        "ok": not new_violations,
        "root": str(base),
        "baseline_present": baseline_present,
        "baseline_file": baseline_file.relative_to(base).as_posix()
        if baseline_present
        else DEFAULT_BASELINE,
        "limits": limits,
        "totals": {
            "sites": len(findings),
            "violations": len(new_violations),
            "new_violations": len(new_violations),
            "baselined": len(baselined),
            "baseline_stale": len(stale),
            "protection_claims": len(protection_claims),
            "by_kind": _counts_by_kind(findings),
        },
        "findings": findings,
        "new_violations": new_violations,
        "baselined": baselined,
        "baseline_stale_keys": stale,
        "synthetic_events": {
            "baseline_present": synthetic["baseline_present"],
            "ok": synthetic["ok"],
            "sites": synthetic["sites"],
            "allowlisted_display_only": synthetic["allowlisted_display_only"],
            "synthetic_event_baseline_gaps": synthetic["synthetic_event_baseline_gaps"],
        },
        "escape_gates": gates,
        "capture_ready": not reasons,
        "reasons": reasons,
        "scope_note": (
            "offline static readiness gate only; Desktop Duplication/WGC "
            "runtime proof is [VM] work after Tier 1 and no capture or "
            "injection surface is implemented by this tool"
        ),
    }


def write_baseline(report: Dict[str, object], path: Path) -> int:
    """Write current baseline-eligible findings, preserving pinned limits."""
    findings = report["findings"]
    assert isinstance(findings, list)
    gaps = [
        {
            "file": f["file"],
            "fn": f["fn"],
            "kind": f["kind"],
            "detail": f["detail"],
        }
        for f in findings
        if isinstance(f, dict) and f.get("baseline_eligible")
    ]
    gaps.sort(key=gap_key)
    existing_limits = dict(DEFAULT_LIMITS)
    if path.is_file():
        _, existing_limits = load_baseline(path)
    payload = {
        "version": 1,
        "limits": existing_limits,
        "gaps": gaps,
    }
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    return len(gaps)
