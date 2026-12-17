"""Individual offline scans for the capture-readiness audit."""

from __future__ import annotations

import json
import re
from pathlib import Path
from typing import Dict, List, Tuple

import audit_synthetic_events

from .constants import (
    ADMIN_DEVICE_FILE,
    ADMIN_PLAIN_CREATE_RE,
    ANALOG_COPY_FN,
    CAPTURE_INJECTION_TOKENS,
    ESCAPE_TARGETS,
    ESCAPE_TEST_FILES,
    EXPECTED_ESCAPE_TESTS,
    F1_RAW_COPY_RE,
    F1_WRAPPING_ADD_RE,
    F4_UNCHECKED_ROUND_RE,
    IGNORE_F_RE,
    MAX_TEXT_CHARS,
    PROTECTION_TOKENS,
    RUST_EXT,
    SYNTHETIC_BASELINE_FILE,
)
from .source import (
    SourceView,
    add_finding,
    iter_code_lines,
    iter_scan_files,
    load_source_view,
    normalized_line,
)

Finding = Dict[str, object]
Counters = Dict[Tuple[str, str, str, str], int]


def _match_tokens(
    findings: List[Finding],
    counters: Counters,
    *,
    file: str,
    fn: str,
    line: str,
    raw: str,
    tokens: Tuple[Tuple[str, re.Pattern[str]], ...],
    kind: str,
    baseline_eligible: bool,
) -> None:
    for label, pattern in tokens:
        if pattern.search(line):
            add_finding(
                findings,
                counters,
                file=file,
                fn=fn,
                kind=kind,
                detail_base=label,
                text=raw,
                baseline_eligible=baseline_eligible,
            )


def _is_analog_copy_success(ext: str, fn: str, line: str) -> bool:
    return (
        ext == RUST_EXT
        and fn == ANALOG_COPY_FN
        and "SUCCESS" in line
        and "NOT_SUPPORTED" not in line
    )


def scan_protection_and_capture(root: Path) -> List[Finding]:
    """Scan production source for protection claims and capture/injection."""
    findings: List[Finding] = []
    counters: Counters = {}
    for path in iter_scan_files(root):
        view = load_source_view(root, path)
        for _, line, raw, fn in iter_code_lines(view):
            _match_tokens(
                findings,
                counters,
                file=view.rel,
                fn=fn,
                line=line,
                raw=raw,
                tokens=PROTECTION_TOKENS,
                kind="hdcp_opm_claim",
                baseline_eligible=True,
            )
            _match_tokens(
                findings,
                counters,
                file=view.rel,
                fn=fn,
                line=line,
                raw=raw,
                tokens=CAPTURE_INJECTION_TOKENS,
                kind="capture_injection",
                baseline_eligible=False,
            )
            if _is_analog_copy_success(view.ext, fn, line):
                add_finding(
                    findings,
                    counters,
                    file=view.rel,
                    fn=fn,
                    kind="analog_copy_protection_claim",
                    detail_base="success_without_programming",
                    text=raw,
                )
    return findings


def _scan_escape_view(
    view: SourceView,
    wanted_fns: Tuple[str, ...],
    family: str,
    findings: List[Finding],
    counters: Counters,
) -> int:
    open_sites = 0
    patterns: Tuple[Tuple[str, re.Pattern[str]], ...]
    if family == "f1":
        patterns = (
            ("escape_f1_raw_copy", F1_RAW_COPY_RE),
            ("escape_f1_wrapping_add", F1_WRAPPING_ADD_RE),
        )
    else:
        patterns = (("escape_f4_unchecked_round", F4_UNCHECKED_ROUND_RE),)
    for _, line, raw, fn in iter_code_lines(view):
        if fn not in wanted_fns:
            continue
        snippet = normalized_line(raw)
        for kind, pattern in patterns:
            if pattern.search(line):
                open_sites += 1
                add_finding(
                    findings,
                    counters,
                    file=view.rel,
                    fn=fn,
                    kind=kind,
                    detail_base=snippet,
                    text=raw,
                )
    return open_sites


def scan_escape_f1_f4(root: Path) -> Tuple[List[Finding], Dict[str, int]]:
    """Inventory remaining Escape F1/F4 kernel/model sites."""
    findings: List[Finding] = []
    counters: Counters = {}
    counts = {"escape_f1_sites": 0, "escape_f4_sites": 0}
    for rel, wanted_fns, family in ESCAPE_TARGETS:
        path = root / rel
        if not path.is_file():
            continue
        view = load_source_view(root, path)
        open_sites = _scan_escape_view(view, wanted_fns, family, findings, counters)
        counts[f"escape_{family}_sites"] += open_sites
    return findings, counts


def check_escape_test_presence(root: Path) -> List[Finding]:
    """Require the F1-F7 Escape security contract tests to stay present."""
    findings: List[Finding] = []
    for kind, rel, fn_name in EXPECTED_ESCAPE_TESTS:
        path = root / rel
        present = False
        if path.is_file():
            text = path.read_text(encoding="utf-8", errors="replace")
            present = re.search(r"\bfn\s+" + re.escape(fn_name) + r"\s*\(", text) is not None
        if not present:
            findings.append(
                {
                    "file": rel,
                    "fn": fn_name,
                    "kind": kind,
                    "detail": "expected regression test missing",
                    "text": f"fn {fn_name}",
                    "baseline_eligible": False,
                }
            )
    return findings


def collect_ignored_escape_gates(root: Path) -> Dict[int, List[str]]:
    """Map open Escape finding ids (from ``#[ignore = "Fn"]``) to files."""
    open_by_id: Dict[int, List[str]] = {}
    for rel in ESCAPE_TEST_FILES:
        path = root / rel
        if not path.is_file():
            continue
        text = path.read_text(encoding="utf-8", errors="replace")
        for match in IGNORE_F_RE.finditer(text):
            open_by_id.setdefault(int(match.group(1)), []).append(rel)
    return open_by_id


def check_f7_admin_device(root: Path) -> bool:
    """True when the admin device still uses plain ``IoCreateDevice``."""
    path = root / ADMIN_DEVICE_FILE
    if not path.is_file():
        return False
    view = load_source_view(root, path)
    for _, line, _, _ in iter_code_lines(view):
        if ADMIN_PLAIN_CREATE_RE.search(line) and "IoCreateDeviceSecure" not in line:
            return True
    return False


def _synthetic_baseline_gap_count(root: Path) -> int:
    path = root / SYNTHETIC_BASELINE_FILE
    if not path.is_file():
        return 0
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return 0
    gaps = data.get("gaps", []) if isinstance(data, dict) else []
    return len(gaps) if isinstance(gaps, list) else 0


def synthetic_summary(root: Path) -> Dict[str, object]:
    """Re-use the synthetic-events audit and expose the allowance totals."""
    report = audit_synthetic_events.audit_synthetic_events(root)
    by_class = report.get("totals", {}).get("by_classification", {})
    return {
        "baseline_present": bool(report.get("baseline_present")),
        "ok": bool(report.get("ok")),
        "sites": int(report.get("totals", {}).get("sites", 0)),
        "allowlisted_display_only": int(by_class.get("allowlisted_display_only", 0)),
        "synthetic_event_baseline_gaps": _synthetic_baseline_gap_count(root),
        "new_violations": list(report.get("new_violations", [])),
    }
