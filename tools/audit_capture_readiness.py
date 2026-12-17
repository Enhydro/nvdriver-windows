#!/usr/bin/env python3
"""Offline screen-capture readiness audit for nvdriver-windows (stdlib only).

Doc-free, read-only static audit for Desktop Duplication and
Windows.Graphics.Capture readiness. It writes no Markdown and makes no
driver/UMD change. Runtime duplication/WGC proof remains `[VM]` work
after Tier 1; this tool only pins the offline gates that must hold
before any capture surface could be exposed or claimed.

Checks:

- ``hdcp_opm_claim`` / ``analog_copy_protection_claim``: HDCP/OPM or
  analog-copy-protection capability claims outside test code
  (``docs/CONTENT_PROTECTION_SPEC.md`` must-not-claim rules). Any new
  claim site beyond the shrink-only baseline fails.
- ``capture_injection``: proprietary capture SDK identifiers
  (NvFBC/ShadowPlay/GameStream/NVENC SDK entry points), public capture
  API identifiers in driver code, or process/DLL injection APIs. This
  project exposes no capture surface and plans no injection; the
  baseline must stay empty.
- ``escape_f1_*`` / ``escape_f4_*``: inventory of the still-unfixed
  Escape F1 raw-pointer/wrapping-add sites and F4 unchecked allocation
  page-rounding sites (``docs/ESCAPE_SECURITY_REVIEW.md``). The
  baseline is shrink-only: a new site fails; fixed sites become stale
  baseline entries. The F1/F2/F3/F4/F5/F6/F7 contract test names must
  stay present.
- Synthetic software-vblank allowance growth: the display-only DDI
  software vsync allowance count and the synthetic-events baseline
  size are capped in ``limits``; exceeding either fails. Any new
  synthetic-event violation also fails.
- Readiness gate: Desktop Duplication / WGC are reported ready only
  when every Escape F1-F7 gate is closed, protection claims are gone,
  and no new violations/allowance growth exist.

Usage:
    python3 tools/audit_capture_readiness.py [--root <dir>] [--json]
        [--baseline <path>] [--write-baseline] [--strict]

Exit 0 when there are no new violations (or always when the baseline
file is absent, for WARN-only runner registration); ``--strict``
exits 1 on any new violation, missing regression test, allowance
growth, or absent baseline.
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

import audit_model_wiring  # noqa: E402
import audit_synthetic_events  # noqa: E402

DEFAULT_BASELINE = Path("tools/capture_readiness_baseline.json")
DEFAULT_LIMITS = {
    "synthetic_vblank_allowlist_max": 1,
    "synthetic_event_baseline_max": 0,
}

SCAN_DIRS = ("src", "kernel-wddm", "umd", "apps", "packaging")
RUST_EXT = ".rs"
TEXT_COMMENT_PREFIX = {".inf": ";", ".ps1": "#"}
EXCLUDED_FILES = {"tools/audit_capture_readiness.py"}
EXCLUDED_DIR_PARTS = {".git", "target", "__pycache__"}
TEST_PARTS = {"tests", "tests.rs"}

MAX_TEXT_CHARS = 140

# Matched against comment/string-stripped source, so `extern "system"` appears
# as `extern` followed by whitespace.
FN_RE = re.compile(
    r"(?m)^[ \t]*(?:pub(?:\s*\([^)]*\))?\s+)?(?:const\s+)?(?:unsafe\s+)?"
    r"(?:async\s+)?(?:extern\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)"
)

# Positive protection claims / OPM interface identifiers (case-sensitive).
PROTECTION_TOKENS = (
    ("GUID_DEVINTERFACE_OPM", re.compile(r"\bGUID_DEVINTERFACE_OPM\b")),
    ("DXGK_OPM_INTERFACE", re.compile(r"\bDXGK_OPM_INTERFACE\b")),
    ("DxgkDdiOPM", re.compile(r"\b(?:DxgkDdi|dxgk_ddi)_?OPM[A-Za-z0-9_]*\b")),
    ("OPMGetCertificate", re.compile(r"\bOPM(?:GetCertificate|CreateProtectedOutput|ConfigureProtectedOutput|GetInformation|DestroyProtectedOutput)\w*")),
    ("DXGKMDT_OPM", re.compile(r"\bDXGKMDT_OPM_[A-Za-z0-9_]*\b")),
    ("OPM_HDCP_ON", re.compile(r"\b(?:DXGKMDT_)?OPM_HDCP_ON\b")),
    ("authenticated_true", re.compile(r"\bauthenticated\s*:\s*true\b")),
    ("encryption_enabled_true", re.compile(r"\bencryption_enabled\s*:\s*true\b")),
    ("support_hdcp_true", re.compile(r"\bsupport_hdcp\s*(?::\s*true|=\s*true)\b")),
)

# Capture/injection surface identifiers outside test code.
CAPTURE_INJECTION_TOKENS = (
    ("IDXGIOutputDuplication", re.compile(r"\bIDXGIOutputDuplication\b")),
    ("DuplicateOutput", re.compile(r"\bDuplicateOutput\b")),
    ("AcquireNextFrame", re.compile(r"\bAcquireNextFrame\b")),
    ("Direct3D11CaptureFramePool", re.compile(r"\bDirect3D11CaptureFramePool\b")),
    ("GraphicsCaptureSession", re.compile(r"\bGraphicsCaptureSession\b")),
    ("GraphicsCaptureItem", re.compile(r"\bGraphicsCaptureItem\b")),
    ("WindowsGraphicsCapture", re.compile(r"Windows\.Graphics\.Capture")),
    ("NvFBC", re.compile(r"\bNvFBC[A-Za-z0-9_]*\b|\bnvfbc[A-Za-z0-9_]*\b")),
    ("ShadowPlay", re.compile(r"\bShadowPlay\b")),
    ("GameStream", re.compile(r"\bGameStream\b")),
    ("NvEncSdk", re.compile(r"\bNvEnc(?:OpenEncodeSession|CreateEncoder|EncodePicture|LockBitstream|UnlockBitstream|DestroyEncoder)\w*\b")),
    ("SetWindowsHookEx", re.compile(r"\bSetWindowsHookEx[A-Za-z]*\b")),
    ("CreateRemoteThread", re.compile(r"\bCreateRemoteThread\b")),
    ("WriteProcessMemory", re.compile(r"\bWriteProcessMemory\b")),
    ("NtWriteVirtualMemory", re.compile(r"\b(?:Nt|Zw)WriteVirtualMemory\b")),
    ("NtSuspendProcess", re.compile(r"\b(?:Nt|Zw)(?:Suspend|Resume)Process\b")),
)

F1_RAW_COPY_RE = re.compile(r"\bcopy_nonoverlapping\s*\(")
F1_WRAPPING_ADD_RE = re.compile(r"\bwrapping_add\s*\(")
F4_UNCHECKED_ROUND_RE = re.compile(r"\+\s*0xfff\b")
IGNORE_F_RE = re.compile(r'#\[ignore\s*=\s*"F([0-9]+)"\s*\]')

EXPECTED_ESCAPE_TESTS = (
    ("escape_f1_test_missing", "src/common/abi/tests/escape_security.rs",
     "f1_pointer_list_parsers_reject_ceiling_crossing_ranges"),
    ("escape_f2_test_missing", "src/nvidia/tests/escape_security.rs",
     "f2_mutating_and_unknown_controls_never_forward_flat"),
    ("escape_f3_test_missing", "src/nvidia/tests/escape_security.rs",
     "f3_dispatch_control_params_rejects_zero_client"),
    ("escape_f4_test_missing", "src/nvidia/tests/escape_security.rs",
     "f4_create_allocation_rejects_absurd_size"),
    ("escape_f4_test_missing", "kernel-wddm/src/dxgk.rs",
     "f4_kernel_alloc_round_must_not_overflow"),
    ("escape_f5_test_missing", "kernel-wddm/src/dxgk.rs",
     "f5_kernel_segment_desc_ptr_must_be_validated"),
    ("escape_f6_test_missing", "src/nvidia/tests/escape_security.rs",
     "f6_query_adapter_fills_zero_the_output_buffer"),
    ("escape_f7_test_missing", "kernel-wddm/src/dxgk.rs",
     "f7_kernel_admin_create_must_require_privilege"),
)


class FnInfo:
    __slots__ = ("name", "start_line", "end_line")

    def __init__(self, name: str, start_line: int, end_line: int):
        self.name = name
        self.start_line = start_line
        self.end_line = end_line


def _body_span(cleaned: str, sig_end: int) -> Tuple[int, int]:
    open_brace = -1
    bracket_depth = 0
    index = sig_end
    while index < len(cleaned):
        ch = cleaned[index]
        if ch in "([":
            bracket_depth += 1
        elif ch in ")]":
            bracket_depth = max(0, bracket_depth - 1)
        elif ch == ";" and bracket_depth == 0:
            return (-1, -1)
        elif ch == "{" and bracket_depth == 0:
            open_brace = index
            break
        index += 1
    if open_brace < 0:
        return (-1, -1)
    depth = 0
    index = open_brace
    while index < len(cleaned):
        if cleaned[index] == "{":
            depth += 1
        elif cleaned[index] == "}":
            depth -= 1
            if depth == 0:
                return (open_brace, index + 1)
        index += 1
    return (open_brace, len(cleaned))


def _cleaned_lines(raw: str, ext: str) -> Tuple[List[str], List[str], List[Tuple[int, int, bool]]]:
    """Return (cleaned_lines, raw_lines, cfg_spans) for one file."""
    if ext == RUST_EXT:
        cleaned = audit_model_wiring.strip_comments_and_strings(raw)
        spans = audit_model_wiring.cfg_block_spans(cleaned)
        return cleaned.splitlines(), raw.splitlines(), spans
    prefix = TEXT_COMMENT_PREFIX.get(ext)
    cleaned_lines: List[str] = []
    raw_lines = raw.splitlines()
    for line in raw_lines:
        if prefix:
            idx = line.find(prefix)
            if idx >= 0:
                line = line[:idx]
        cleaned_lines.append(line)
    return cleaned_lines, raw_lines, []


def _lines_for_file(root: Path, path: Path) -> Tuple[str, str, List[str], List[str], List[FnInfo], List[Tuple[int, int, bool]]]:
    rel = path.relative_to(root).as_posix()
    raw = path.read_text(encoding="utf-8", errors="replace")
    ext = path.suffix.lower()
    cleaned_lines, raw_lines, spans = _cleaned_lines(raw, ext)
    cleaned = "\n".join(cleaned_lines)
    fns: List[FnInfo] = []
    if ext == RUST_EXT:
        for match in FN_RE.finditer(cleaned):
            open_brace, body_end = _body_span(cleaned, match.end())
            if open_brace < 0:
                continue
            start_line = cleaned.count("\n", 0, match.start()) + 1
            end_line = cleaned.count("\n", 0, body_end) + 1
            fns.append(FnInfo(match.group(1), start_line, end_line))
    return rel, ext, cleaned_lines, raw_lines, fns, spans


def _fn_at_line(fns: List[FnInfo], line_no: int) -> str:
    best: Optional[FnInfo] = None
    for fn in fns:
        if fn.start_line <= line_no <= fn.end_line:
            if best is None or fn.start_line >= best.start_line:
                best = fn
    return best.name if best else "-"


def _is_test_path(rel: str) -> bool:
    parts = Path(rel).parts
    if "tests" in parts:
        return True
    if parts and parts[-1] == "tests.rs":
        return True
    return False


def iter_scan_files(root: Path) -> List[Path]:
    files: List[Path] = []
    for rel_dir in SCAN_DIRS:
        base = root / rel_dir
        if not base.is_dir():
            continue
        for path in sorted(base.rglob("*")):
            if not path.is_file():
                continue
            if path.suffix.lower() not in (RUST_EXT, ".h", ".c", ".cpp", ".inf", ".ps1", ".toml", ".cfg"):
                continue
            rel = path.relative_to(root).as_posix()
            parts = Path(rel).parts
            if any(part in EXCLUDED_DIR_PARTS for part in parts):
                continue
            if rel in EXCLUDED_FILES:
                continue
            if _is_test_path(rel):
                continue
            files.append(path)
    return files


def _line_in_test_span(cleaned_lines: List[str], spans: List[Tuple[int, int, bool]], line_no: int) -> bool:
    if not spans:
        return False
    offset = sum(len(line) + 1 for line in cleaned_lines[: line_no - 1])
    return audit_model_wiring._in_spans(offset, spans, True)


def _finding(
    findings: List[Dict[str, object]],
    counters: Dict[Tuple[str, str, str, str], int],
    *,
    file: str,
    fn: str,
    kind: str,
    detail_base: str,
    text: str,
    baseline_eligible: bool = True,
) -> None:
    key = (file, fn, kind, detail_base)
    counters[key] = counters.get(key, 0) + 1
    detail = detail_base if counters[key] == 1 else f"{detail_base}#{counters[key]}"
    findings.append(
        {
            "file": file,
            "fn": fn,
            "kind": kind,
            "detail": detail,
            "text": text.strip()[:MAX_TEXT_CHARS],
            "baseline_eligible": baseline_eligible,
        }
    )


def _normalized(raw_line: str) -> str:
    return " ".join(raw_line.strip().split())[:MAX_TEXT_CHARS]


def scan_protection_and_capture(root: Path) -> List[Dict[str, object]]:
    findings: List[Dict[str, object]] = []
    counters: Dict[Tuple[str, str, str, str], int] = {}
    for path in iter_scan_files(root):
        rel, ext, cleaned_lines, raw_lines, fns, spans = _lines_for_file(root, path)
        for idx, line in enumerate(cleaned_lines, start=1):
            if _line_in_test_span(cleaned_lines, spans, idx):
                continue
            raw_line = raw_lines[idx - 1] if idx - 1 < len(raw_lines) else line
            fn = _fn_at_line(fns, idx)
            for label, pattern in PROTECTION_TOKENS:
                if pattern.search(line):
                    _finding(
                        findings, counters,
                        file=rel, fn=fn, kind="hdcp_opm_claim",
                        detail_base=label, text=raw_line,
                    )
            for label, pattern in CAPTURE_INJECTION_TOKENS:
                if pattern.search(line):
                    _finding(
                        findings, counters,
                        file=rel, fn=fn, kind="capture_injection",
                        detail_base=label, text=raw_line, baseline_eligible=False,
                    )
            # Analog-copy-protection DDI returning bare SUCCESS is a
            # protection claim (CONTENT_PROTECTION_SPEC must-not-claim).
            if (
                ext == RUST_EXT
                and fn == "dxgk_ddi_set_target_analog_copy_protection"
                and "SUCCESS" in line
                and "NOT_SUPPORTED" not in line
            ):
                _finding(
                    findings, counters,
                    file=rel, fn=fn, kind="analog_copy_protection_claim",
                    detail_base="success_without_programming", text=raw_line,
                )
    return findings


def scan_escape_f1_f4(root: Path) -> Tuple[List[Dict[str, object]], Dict[str, int]]:
    findings: List[Dict[str, object]] = []
    counters: Dict[Tuple[str, str, str, str], int] = {}
    f1_open_sites = 0
    f4_open_sites = 0
    targets = (
        ("kernel-wddm/src/dxgk.rs", ("dxgk_ddi_escape",), "f1"),
        (
            "kernel-wddm/src/dxgk.rs",
            ("dxgk_ddi_create_allocation", "dxgk_ddi_open_allocation"),
            "f4",
        ),
        ("src/nvidia/src/wddm_state.rs", ("create_allocation",), "f4"),
    )
    for rel, wanted_fns, family in targets:
        path = root / rel
        if not path.is_file():
            continue
        rel_actual, ext, cleaned_lines, raw_lines, fns, spans = _lines_for_file(root, path)
        for idx, line in enumerate(cleaned_lines, start=1):
            if _line_in_test_span(cleaned_lines, spans, idx):
                continue
            fn = _fn_at_line(fns, idx)
            if fn not in wanted_fns:
                continue
            raw_line = raw_lines[idx - 1] if idx - 1 < len(raw_lines) else line
            snippet = _normalized(raw_line)
            if family == "f1":
                for kind, pattern in (
                    ("escape_f1_raw_copy", F1_RAW_COPY_RE),
                    ("escape_f1_wrapping_add", F1_WRAPPING_ADD_RE),
                ):
                    if pattern.search(line):
                        f1_open_sites += 1
                        _finding(
                            findings, counters,
                            file=rel_actual, fn=fn, kind=kind,
                            detail_base=snippet, text=raw_line,
                        )
            else:
                if F4_UNCHECKED_ROUND_RE.search(line):
                    f4_open_sites += 1
                    _finding(
                        findings, counters,
                        file=rel_actual, fn=fn, kind="escape_f4_unchecked_round",
                        detail_base=snippet, text=raw_line,
                    )
    return findings, {"escape_f1_sites": f1_open_sites, "escape_f4_sites": f4_open_sites}


def check_escape_test_presence(root: Path) -> List[Dict[str, object]]:
    findings: List[Dict[str, object]] = []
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
    open_by_id: Dict[int, List[str]] = {}
    files = (
        "src/common/abi/tests/escape_security.rs",
        "src/nvidia/tests/escape_security.rs",
        "kernel-wddm/src/dxgk.rs",
    )
    for rel in files:
        path = root / rel
        if not path.is_file():
            continue
        text = path.read_text(encoding="utf-8", errors="replace")
        for match in IGNORE_F_RE.finditer(text):
            open_by_id.setdefault(int(match.group(1)), []).append(rel)
    return open_by_id


def check_f7_admin_device(root: Path) -> bool:
    """True when the admin device still uses plain IoCreateDevice."""
    path = root / "kernel-wddm/src/admin.rs"
    if not path.is_file():
        return False
    _, ext, cleaned_lines, _, _, spans = _lines_for_file(root, path)
    for idx, line in enumerate(cleaned_lines, start=1):
        if _line_in_test_span(cleaned_lines, spans, idx):
            continue
        if re.search(r"\bIoCreateDevice\s*\(", line) and "IoCreateDeviceSecure" not in line:
            return True
    return False


def synthetic_summary(root: Path) -> Dict[str, object]:
    report = audit_synthetic_events.audit_synthetic_events(root)
    by_class = report.get("totals", {}).get("by_classification", {})
    baseline_path = root / "tools" / "synthetic_events_baseline.json"
    baseline_gaps = 0
    if baseline_path.is_file():
        try:
            data = json.loads(baseline_path.read_text(encoding="utf-8"))
            gaps = data.get("gaps", []) if isinstance(data, dict) else []
            baseline_gaps = len(gaps) if isinstance(gaps, list) else 0
        except (OSError, ValueError):
            baseline_gaps = 0
    return {
        "baseline_present": bool(report.get("baseline_present")),
        "ok": bool(report.get("ok")),
        "sites": int(report.get("totals", {}).get("sites", 0)),
        "allowlisted_display_only": int(by_class.get("allowlisted_display_only", 0)),
        "synthetic_event_baseline_gaps": baseline_gaps,
        "new_violations": list(report.get("new_violations", [])),
    }


def gap_key(entry: Dict[str, object]) -> str:
    return "|".join(
        str(entry.get(k, "")) for k in ("file", "fn", "kind", "detail")
    )


def load_baseline(path: Path) -> Tuple[List[Dict[str, object]], Dict[str, int]]:
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return [], dict(DEFAULT_LIMITS)
    if not isinstance(data, dict):
        return [], dict(DEFAULT_LIMITS)
    entries = data.get("gaps", [])
    gaps = [e for e in entries if isinstance(e, dict)] if isinstance(entries, list) else []
    raw_limits = data.get("limits", {})
    limits = dict(DEFAULT_LIMITS)
    if isinstance(raw_limits, dict):
        for key in DEFAULT_LIMITS:
            value = raw_limits.get(key)
            if isinstance(value, int) and value >= 0:
                limits[key] = value
    return gaps, limits


def audit_capture_readiness(
    root: Optional[Path] = None,
    baseline_path: Optional[Path] = None,
) -> Dict[str, object]:
    base = (root or REPO_ROOT).resolve()
    baseline_file = baseline_path or (base / DEFAULT_BASELINE)
    baseline_present = baseline_file.is_file()
    baseline_entries, limits = load_baseline(baseline_file) if baseline_present else ([], dict(DEFAULT_LIMITS))
    baseline_keys = {gap_key(e) for e in baseline_entries}

    findings: List[Dict[str, object]] = []
    findings.extend(scan_protection_and_capture(base))
    escape_findings, escape_counts = scan_escape_f1_f4(base)
    findings.extend(escape_findings)
    findings.extend(check_escape_test_presence(base))

    synthetic = synthetic_summary(base)
    hard_violations: List[Dict[str, object]] = []

    # Synthetic software-vblank allowance growth.
    allowed_max = limits["synthetic_vblank_allowlist_max"]
    synth_baseline_max = limits["synthetic_event_baseline_max"]
    if synthetic["allowlisted_display_only"] > allowed_max:
        hard_violations.append(
            {
                "file": "kernel-wddm/src",
                "fn": "-",
                "kind": "synthetic_vblank_allowance_growth",
                "detail": f"allowlisted_display_only={synthetic['allowlisted_display_only']}>max={allowed_max}",
                "text": "display-only software vsync allowance grew",
                "baseline_eligible": False,
            }
        )
    if synthetic["synthetic_event_baseline_gaps"] > synth_baseline_max:
        hard_violations.append(
            {
                "file": "tools/synthetic_events_baseline.json",
                "fn": "-",
                "kind": "synthetic_vblank_baseline_growth",
                "detail": f"gaps={synthetic['synthetic_event_baseline_gaps']}>max={synth_baseline_max}",
                "text": "synthetic events baseline grew",
                "baseline_eligible": False,
            }
        )
    for violation in synthetic["new_violations"]:
        if isinstance(violation, dict):
            hard_violations.append(
                {
                    "file": violation.get("file", "?"),
                    "fn": violation.get("fn", "?"),
                    "kind": "synthetic_event_violation",
                    "detail": f"{violation.get('kind', '?')}:{violation.get('detail', '?')}",
                    "text": str(violation.get("text", ""))[:MAX_TEXT_CHARS],
                    "baseline_eligible": False,
                }
            )

    new_violations: List[Dict[str, object]] = []
    baselined: List[Dict[str, object]] = []
    for finding in findings:
        if finding["baseline_eligible"]:
            key = gap_key(finding)
            if key in baseline_keys:
                baselined.append(finding)
            else:
                new_violations.append(finding)
        else:
            new_violations.append(finding)
    new_violations.extend(hard_violations)
    current_keys = {gap_key(f) for f in findings if f["baseline_eligible"]}
    stale = sorted(baseline_keys - current_keys)

    # Escape F1-F7 gate status.
    ignored = collect_ignored_escape_gates(base)
    f7_admin_plain = check_f7_admin_device(base)
    gates: Dict[str, Dict[str, object]] = {}
    reasons: List[str] = []
    for gate_id in range(1, 8):
        sources: List[str] = list(ignored.get(gate_id, []))
        if gate_id == 1 and escape_counts["escape_f1_sites"] > 0:
            sources.append(f"{escape_counts['escape_f1_sites']} open site(s)")
        if gate_id == 4 and escape_counts["escape_f4_sites"] > 0:
            sources.append(f"{escape_counts['escape_f4_sites']} open site(s)")
        if gate_id == 7 and f7_admin_plain:
            sources.append("plain IoCreateDevice")
        closed = not sources
        gates[f"escape_f{gate_id}"] = {"closed": closed, "sources": sources}
        if not closed:
            reasons.append(f"escape_f{gate_id}_open")

    protection_claims = [
        f for f in findings if f["kind"] in ("hdcp_opm_claim", "analog_copy_protection_claim")
    ]
    if protection_claims:
        reasons.append("protection_claims_open")
    if any(v["kind"] == "capture_injection" for v in new_violations):
        reasons.append("capture_injection_violation")
    if any(v["kind"].startswith("escape_") and v["kind"].endswith("_test_missing") for v in new_violations):
        reasons.append("escape_regression_test_missing")
    if any(v["kind"].startswith("synthetic_") for v in new_violations):
        reasons.append("synthetic_vblank_growth")
    if new_violations:
        reasons.append("new_violations")

    capture_ready = not reasons
    by_kind: Dict[str, int] = {}
    for finding in findings:
        kind = str(finding["kind"])
        by_kind[kind] = by_kind.get(kind, 0) + 1

    return {
        "ok": not new_violations,
        "root": str(base),
        "baseline_present": baseline_present,
        "baseline_file": baseline_file.relative_to(base).as_posix()
        if baseline_present
        else DEFAULT_BASELINE.as_posix(),
        "limits": limits,
        "totals": {
            "sites": len(findings),
            "violations": len(new_violations),
            "new_violations": len(new_violations),
            "baselined": len(baselined),
            "baseline_stale": len(stale),
            "protection_claims": len(protection_claims),
            "by_kind": by_kind,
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
        "capture_ready": capture_ready,
        "reasons": reasons,
        "scope_note": (
            "offline static readiness gate only; Desktop Duplication/WGC "
            "runtime proof is [VM] work after Tier 1 and no capture or "
            "injection surface is implemented by this tool"
        ),
    }


def write_baseline(report: Dict[str, object], path: Path) -> int:
    gaps = [
        {
            "file": f["file"],
            "fn": f["fn"],
            "kind": f["kind"],
            "detail": f["detail"],
        }
        for f in report["findings"]
        if f.get("baseline_eligible")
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


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=REPO_ROOT)
    parser.add_argument("--json", action="store_true", help="print the JSON report")
    parser.add_argument("--baseline", type=Path, help="baseline JSON path override")
    parser.add_argument(
        "--write-baseline",
        action="store_true",
        help="rewrite gaps from the current tree (shrink-only by review)",
    )
    parser.add_argument(
        "--strict",
        action="store_true",
        help="exit 1 on any new violation, regression-test miss, allowance growth, or absent baseline",
    )
    args = parser.parse_args(argv)
    report = audit_capture_readiness(args.root, args.baseline)
    if args.write_baseline:
        target = args.baseline or (args.root.resolve() / DEFAULT_BASELINE)
        count = write_baseline(report, target)
        report = audit_capture_readiness(args.root, args.baseline)
        print(f"wrote baseline {target} ({count} gaps)")
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        totals = report["totals"]
        verdict = "PASS" if report["ok"] else "FAIL"
        print(
            f"[{verdict}] capture readiness: sites={totals['sites']} "
            f"violations={totals['violations']} baselined={totals['baselined']} "
            f"new={totals['new_violations']} stale_baseline={totals['baseline_stale']} "
            f"baseline_present={report['baseline_present']} "
            f"capture_ready={report['capture_ready']}"
        )
        for violation in report["new_violations"]:
            print(
                f"  [NEW] {violation['file']}::{violation['fn']} "
                f"[{violation['kind']}] {violation['detail']}: {violation['text']}"
            )
        if report["reasons"]:
            print("  readiness reasons: " + ", ".join(report["reasons"]))
    if args.strict and (not report["ok"] or not report["baseline_present"]):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
