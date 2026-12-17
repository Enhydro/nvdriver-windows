#!/usr/bin/env python3
"""STEP0 dump-validation gate (S0-1..S0-7) over existing decoders.

Offline only: inputs are locally copied artifacts, never a live VM.
Wraps the single-source decoders rather than adding new parsing:

- S0-1 klog artifact present, raw byte length below the 16 KiB ring
  capacity, UTF-8 decodable (measured on raw bytes before decoding;
  see docs/GATE6_EVIDENCE_PACKET.md and kernel-wddm/src/klog.rs).
- S0-2 klog decodes with ``tools/klog_summary.py`` via
  ``tools/analyze_evo_klog.py:parse_records`` and the accounting
  identities hold (nonblank lines == parsed + unparsed == tag sum).
- S0-3 gate-5 journal (when claimed stage is >= 5) seals and bisects
  via ``tools/vmrun/g5_journal.py:summarize``; an unsealed journal with
  an open checkpoint fails.
- S0-4 selector files follow first-byte rules (gate token, kick opt-in
  ``'1'``, no busy lock ``'B'``) and the selector audit is ok, via
  ``tools/vmrun/selector_audit.py`` (captured JSON or live audit of
  ``--source-root``).
- S0-5 preflight and qemu-img artifacts pass, via the hard-stop helpers
  in ``tools/vmrun/gate_escalation.py``.
- S0-6 no bugcheck/TDR/transport-drop/AER hard stop and no
  vm_evidence hang signature, via ``tools/analyze_vm_run.py`` and
  ``gate_escalation.decode_gate_evidence``.
- S0-7 build identity bound: packet ``manifest.json`` carries a 64-hex
  ``sys_sha256``, ``build_id``, ``ts_unit:"ns"`` and ``run_kind``.
  Runtime claims require a deployed `.sys` hash (CLI arg or manifest
  ``deployed_sha256``/``deployed_sys_sha256``) that is 64-hex and equal
  to ``sys_sha256``; offline/non-runtime packets must opt in explicitly
  with ``--non-runtime``. ``--non-runtime`` is never valid with a
  claimed gate-6 stage (6a-6d) and is rejected fail-closed.

Usage:
    python3 tools/vmrun/step0_validate.py --klog nvwin_klog.txt \
        --stage 6b --kdlog kd.log --host-journal host-journal.txt \
        --preflight-json preflight.json --qemu-img-check disk.json \
        --gate-file nvwin_evo_gate.txt --kick-file nvwin_evo_kick_ok.txt \
        --lock-file nvwin_evo_lock.txt --selector-audit-json sel.json \
        [--g5-journal nvwin_g5_journal.bin] \
        --manifest packet/manifest.json --deployed-sha256 <64-hex> \
        [--non-runtime] [--json]

For claimed stages 6a-6d the captured gate/kick/lock selector files
are mandatory evidence; missing selector first bytes fail S0-4 closed.

Exit 0 = STEP0 PASS, 1 = STEP0 FAIL (rows list blockers), 2 = usage
or unreadable input path. Standard library only.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional

TOOLS_DIR = Path(__file__).resolve().parent.parent
VMRUN_DIR = Path(__file__).resolve().parent
for path in (TOOLS_DIR, VMRUN_DIR):
    if str(path) not in sys.path:
        sys.path.insert(0, str(path))

import analyze_evo_klog  # noqa: E402
import analyze_vm_run  # noqa: E402
import gate_escalation  # noqa: E402
import g5_journal  # noqa: E402
import klog_summary  # noqa: E402
import selector_audit  # noqa: E402

REPO_ROOT = TOOLS_DIR.parent
KLOG_RING_CAP_BYTES = 16384
SHA256_RE = re.compile(r"^[0-9a-fA-F]{64}$")
STAGES = ("1", "2", "3", "4a", "5", "5a", "5b", "6a", "6b", "6c", "6d")
STAGE_GATE_TOKEN = {
    "1": "1",
    "2": "2",
    "3": "3",
    "4a": "5",
    "5": "5",
    "5a": "5",
    "5b": "5",
    "6a": "3",
    "6b": "4",
    "6c": "5",
    "6d": "6",
}
# Claimed gate-6 stages require all three captured selector first bytes
# (gate token, kick opt-in, lock state) and a deployed .sys hash binding.
GATE6_STAGES = ("6a", "6b", "6c", "6d")


def _row(row_id: str, name: str, ok: bool, detail: str) -> Dict[str, object]:
    return {
        "id": row_id,
        "name": name,
        "status": "PASS" if ok else "FAIL",
        "ok": bool(ok),
        "detail": detail,
    }


def _validate_s0_1_klog(
    klog_bytes: Optional[bytes],
) -> tuple[Dict[str, object], Optional[str]]:
    if klog_bytes is None:
        return _row("S0-1", "klog_present_raw_cap_utf8", False, "klog artifact missing"), None
    if len(klog_bytes) >= KLOG_RING_CAP_BYTES:
        return _row(
            "S0-1",
            "klog_present_raw_cap_utf8",
            False,
            f"klog raw size {len(klog_bytes)} >= {KLOG_RING_CAP_BYTES}-byte ring "
            "capacity (completeness unknown; no truncation marker)",
        ), None
    try:
        text = klog_bytes.decode("utf-8")
    except UnicodeDecodeError as exc:
        return _row(
            "S0-1",
            "klog_present_raw_cap_utf8",
            False,
            f"klog is not valid UTF-8: {exc}",
        ), None
    return _row(
        "S0-1",
        "klog_present_raw_cap_utf8",
        True,
        f"klog present, {len(klog_bytes)} raw bytes < {KLOG_RING_CAP_BYTES}, UTF-8 decodable",
    ), text


def _validate_s0_2_klog_decode(klog_text: Optional[str]) -> Dict[str, object]:
    if klog_text is None:
        return _row(
            "S0-2",
            "klog_decode_and_accounting",
            False,
            "klog text unavailable from S0-1",
        )
    summary = klog_summary.summarize_klog(klog_text)
    events, unparsed = analyze_evo_klog.parse_records(klog_text)
    problems: List[str] = []
    if summary["unparsed_count"]:
        problems.append(f"unparsed lines={summary['unparsed_count']}")
    if len(unparsed) != summary["unparsed_count"]:
        problems.append(
            f"unparsed count mismatch parse_records={len(unparsed)} "
            f"summary={summary['unparsed_count']}"
        )
    total = int(summary["total_lines"])
    parsed = int(summary["parsed_lines"])
    if parsed + int(summary["unparsed_count"]) != total:
        problems.append(
            f"parsed+unparsed != total ({parsed}+{summary['unparsed_count']}!={total})"
        )
    if len(events) + len(unparsed) != total:
        problems.append(
            f"parse_records events+unparsed != total ({len(events)}+{len(unparsed)}!={total})"
        )
    tag_sum = sum(int(t["count"]) for t in summary["tags"])
    if tag_sum != parsed:
        problems.append(f"tag count sum {tag_sum} != parsed {parsed}")
    if len(events) != parsed:
        problems.append(f"events {len(events)} != parsed {parsed}")
    if problems:
        return _row(
            "S0-2",
            "klog_decode_and_accounting",
            False,
            "; ".join(problems),
        )
    return _row(
        "S0-2",
        "klog_decode_and_accounting",
        True,
        f"klog decoded: lines={total} parsed={parsed} unparsed=0 tag_sum={tag_sum}",
    )


def _validate_s0_3_g5_journal(
    stage: str,
    klog_text: Optional[str],
    g5_journal_bytes: Optional[bytes],
) -> Dict[str, object]:
    if stage not in ("5", "5a", "5b", "6a", "6b", "6c", "6d"):
        return _row(
            "S0-3",
            "g5_journal_seal_and_bisect",
            True,
            f"not applicable for stage {stage} (<5)",
        )
    if klog_text is None:
        return _row(
            "S0-3",
            "g5_journal_seal_and_bisect",
            False,
            "klog text unavailable for G5 journal text fold",
        )
    summary = g5_journal.summarize(klog_text, g5_journal_bytes)
    text_records = int(summary["text"]["records"])
    binary = summary["binary"]
    if text_records == 0 and binary is None:
        return _row(
            "S0-3",
            "g5_journal_seal_and_bisect",
            False,
            f"no G5 journal evidence for stage {stage} (text records=0, no binary dump)",
        )
    hung = summary["hung_step_id"]
    sealed = summary["sealed_status"]
    if hung is not None and sealed is None:
        return _row(
            "S0-3",
            "g5_journal_seal_and_bisect",
            False,
            f"unsealed G5 journal with open checkpoint step={hung} "
            f"(source={summary['hung_source']}) claimed as passed stage",
        )
    return _row(
        "S0-3",
        "g5_journal_seal_and_bisect",
        True,
        f"G5 journal present: hung_step={hung} source={summary['hung_source']} "
        f"sealed={sealed} text_records={text_records}",
    )


def _selector_audit_ok(
    selector_audit_text: Optional[str],
    source_root: Optional[Path],
) -> tuple[bool, str]:
    if selector_audit_text is not None:
        try:
            report = json.loads(selector_audit_text)
        except (ValueError, TypeError) as exc:
            return False, f"selector audit unparseable (fail closed): {exc}"
        if not isinstance(report, dict):
            return False, "selector audit unparseable (fail closed): not an object"
        if report.get("ok") is not True:
            findings = [
                str(f.get("id")) for f in report.get("findings", [])
                if isinstance(f, dict) and f.get("severity") == "critical"
            ]
            return False, "selector audit NO-GO (ok=false): " + (
                ", ".join(findings) if findings else "no critical findings listed"
            )
        return True, "captured selector audit ok=true"
    report = selector_audit.audit_source(source_root or REPO_ROOT)
    if report.get("ok") is not True:
        findings = [
            str(f.get("id")) for f in report.get("findings", [])
            if isinstance(f, dict) and f.get("severity") == "critical"
        ]
        return False, "live selector audit NO-GO: " + (
            ", ".join(findings) if findings else "no critical findings listed"
        )
    return True, f"live selector audit ok=true ({source_root or REPO_ROOT})"


def _validate_s0_4_selectors(
    stage: str,
    klog_text: Optional[str],
    gate_first: Optional[str],
    kick_first: Optional[str],
    lock_first: Optional[str],
    selector_audit_text: Optional[str],
    source_root: Optional[Path],
) -> Dict[str, object]:
    problems: List[str] = []
    if stage in GATE6_STAGES:
        for label, value, flag in (
            ("gate", gate_first, "--gate-file"),
            ("kick", kick_first, "--kick-file"),
            ("lock", lock_first, "--lock-file"),
        ):
            if value is None:
                problems.append(
                    f"{label} selector artifact missing ({flag}); required "
                    f"for claimed stage {stage}"
                )
    if gate_first is not None:
        if not (gate_first.isascii() and gate_first.isdigit()):
            problems.append(f"gate file unreadable token {gate_first!r}")
        else:
            expected = STAGE_GATE_TOKEN.get(stage)
            if expected is not None and gate_first != expected:
                problems.append(
                    f"gate file token {gate_first} != expected token {expected} "
                    f"for stage {stage}"
                )
            if klog_text is not None:
                report = analyze_evo_klog.analyze_evo_klog(klog_text, root=REPO_ROOT)
                selected = report.get("selected_gate")
                if selected is not None and int(selected) != int(gate_first):
                    problems.append(
                        f"gate file token {gate_first} != klog EvoGate a={selected}"
                    )
    if kick_first is not None and kick_first != "1":
        problems.append(f"kick opt-in token {kick_first!r} != '1'")
    if lock_first == "B":
        problems.append("kick lock file reads 'B' (busy)")
    elif lock_first is not None and lock_first not in ("D",):
        problems.append(f"lock file first byte {lock_first!r} not 'B'/'D'")
    audit_ok, audit_detail = _selector_audit_ok(selector_audit_text, source_root)
    if not audit_ok:
        problems.append(audit_detail)
    if problems:
        return _row("S0-4", "selector_files_consistent", False, "; ".join(problems))
    tokens = (
        f"gate={gate_first!r} kick={kick_first!r} lock={lock_first!r}"
    )
    return _row(
        "S0-4",
        "selector_files_consistent",
        True,
        f"selector first-byte rules hold ({tokens}); {audit_detail}",
    )


def _validate_s0_5_host_artifacts(
    preflight_json_text: Optional[str],
    qemu_img_check_texts: Optional[List[str]],
) -> Dict[str, object]:
    problems: List[str] = []
    if preflight_json_text is None:
        problems.append("preflight artifact missing (--preflight-json)")
    else:
        problems.extend(gate_escalation._preflight_hard_stops(preflight_json_text))
    if not qemu_img_check_texts:
        problems.append("qemu-img check artifact missing (--qemu-img-check)")
    else:
        stops, _summaries = gate_escalation._qemu_img_verdicts(qemu_img_check_texts)
        problems.extend(stops)
    if problems:
        return _row("S0-5", "preflight_and_qemu_img", False, "; ".join(problems))
    return _row(
        "S0-5",
        "preflight_and_qemu_img",
        True,
        f"preflight ok; {len(qemu_img_check_texts or [])} qemu-img check artifact(s) pass",
    )


def _validate_s0_6_hard_stops(
    stage: str,
    klog_text: Optional[str],
    kdlog_text: Optional[str],
    host_journal_text: Optional[str],
) -> Dict[str, object]:
    problems: List[str] = []
    if kdlog_text is None:
        problems.append("kdlog artifact missing (--kdlog)")
    else:
        health = analyze_vm_run.analyze_kdlog(kdlog_text)
        if int(health["bugcheck_count"]) > 0:
            code = health["bugcheck"]["code"] if health["bugcheck"] else None
            problems.append(f"bugcheck in kdlog (code={code})")
        if health["tdr_detected"]:
            problems.append(f"TDR in kdlog ({health['tdr_codes']})")
        if int(health["transport_drop_count"]) > 0:
            problems.append("kd transport drop in kdlog")
    if host_journal_text is None:
        problems.append("host journal artifact missing (--host-journal)")
    else:
        for lineno, line in enumerate(host_journal_text.splitlines(), 1):
            if gate_escalation.HOST_ERROR_RE.search(line):
                problems.append(f"host journal line {lineno}: {line.strip()}")
    if klog_text is not None:
        expect = stage if stage in STAGES else "5b"
        decoded = gate_escalation.decode_gate_evidence(
            klog_text, expect=expect
        )
        hang = decoded["hang_signature"]
        if hang.get("signature"):
            problems.append(
                f"vm_evidence hang signature: {hang['max_identical_tag']} repeated "
                f"{hang['max_identical_run']}x"
            )
    if problems:
        return _row("S0-6", "no_hard_stop", False, "; ".join(problems))
    return _row(
        "S0-6",
        "no_hard_stop",
        True,
        "no bugcheck/TDR/transport-drop/AER hard stop and no hang signature",
    )


def _validate_s0_7_manifest(
    manifest_text: Optional[str],
    deployed_sha256: Optional[str],
    require_deployed: bool = True,
    *,
    stage: Optional[str] = None,
    non_runtime: bool = False,
) -> Dict[str, object]:
    if non_runtime and stage in GATE6_STAGES:
        return _row(
            "S0-7",
            "build_identity_bound",
            False,
            f"non-runtime mode is invalid for claimed gate-6 stage {stage}; "
            f"deployed .sys hash binding is mandatory (cannot combine "
            f"--non-runtime / non_runtime=True with claimed stage {stage})",
        )
    if manifest_text is None:
        return _row(
            "S0-7",
            "build_identity_bound",
            False,
            "manifest.json missing (--manifest)",
        )
    try:
        manifest = json.loads(manifest_text)
    except (ValueError, TypeError) as exc:
        return _row(
            "S0-7",
            "build_identity_bound",
            False,
            f"manifest.json unparseable (fail closed): {exc}",
        )
    if not isinstance(manifest, dict):
        return _row(
            "S0-7",
            "build_identity_bound",
            False,
            "manifest.json is not a JSON object",
        )
    problems: List[str] = []
    sys_sha = manifest.get("sys_sha256")
    if not isinstance(sys_sha, str) or not SHA256_RE.match(sys_sha):
        problems.append("sys_sha256 missing or not 64-hex")
    if not manifest.get("build_id"):
        problems.append("build_id missing")
    if manifest.get("ts_unit") != "ns":
        problems.append(f"ts_unit {manifest.get('ts_unit')!r} != 'ns'")
    if manifest.get("run_kind") not in ("vfio", "bare_metal"):
        problems.append("run_kind missing or not vfio/bare_metal")
    deployed = deployed_sha256
    if deployed is None:
        for key in ("deployed_sha256", "deployed_sys_sha256"):
            value = manifest.get(key)
            if isinstance(value, str) and value:
                deployed = value
                break
    if deployed is None:
        if require_deployed:
            problems.append(
                "deployed sys hash missing (required for runtime claims; pass "
                "--deployed-sha256 or manifest deployed_sha256; use "
                "--non-runtime only for offline/non-runtime packets)"
            )
    else:
        if not SHA256_RE.match(deployed):
            problems.append("deployed sys hash malformed (not 64-hex)")
        elif isinstance(sys_sha, str) and SHA256_RE.match(sys_sha):
            if deployed.lower() != sys_sha.lower():
                problems.append(
                    f"sys_sha256 {sys_sha.lower()} mismatches deployed hash "
                    f"{deployed.lower()}"
                )
    if problems:
        return _row("S0-7", "build_identity_bound", False, "; ".join(problems))
    bound = (
        f"manifest identity valid (build_id={manifest.get('build_id')!r}, "
        f"sys_sha256={str(sys_sha).lower()})"
    )
    if deployed is not None:
        bound += " and matches deployed hash"
    else:
        bound += " (non-runtime mode: deployed hash not required)"
    return _row("S0-7", "build_identity_bound", True, bound)


def validate_step0(
    *,
    klog_bytes: Optional[bytes],
    stage: str = "1",
    kdlog_text: Optional[str] = None,
    host_journal_text: Optional[str] = None,
    preflight_json_text: Optional[str] = None,
    qemu_img_check_texts: Optional[List[str]] = None,
    gate_first: Optional[str] = None,
    kick_first: Optional[str] = None,
    lock_first: Optional[str] = None,
    selector_audit_text: Optional[str] = None,
    source_root: Optional[Path] = None,
    g5_journal_bytes: Optional[bytes] = None,
    manifest_text: Optional[str] = None,
    deployed_sha256: Optional[str] = None,
    non_runtime: bool = False,
) -> Dict[str, object]:
    """Run S0-1..S0-7 over provided artifacts and return the report."""
    row1, klog_text = _validate_s0_1_klog(klog_bytes)
    rows = [
        row1,
        _validate_s0_2_klog_decode(klog_text),
        _validate_s0_3_g5_journal(stage, klog_text, g5_journal_bytes),
        _validate_s0_4_selectors(
            stage, klog_text, gate_first, kick_first, lock_first,
            selector_audit_text, source_root,
        ),
        _validate_s0_5_host_artifacts(preflight_json_text, qemu_img_check_texts),
        _validate_s0_6_hard_stops(stage, klog_text, kdlog_text, host_journal_text),
        _validate_s0_7_manifest(
            manifest_text,
            deployed_sha256,
            require_deployed=not non_runtime,
            stage=stage,
            non_runtime=non_runtime,
        ),
    ]
    failed = [row["id"] for row in rows if not row["ok"]]
    return {
        "validator": "step0",
        "stage": stage,
        "overall": "PASS" if not failed else "FAIL",
        "rows": rows,
        "failed": failed,
        "not_verified": [
            "STEP0 validates copied artifacts only; it never proves monitor "
            "pixels or any [VM]/[H] hardware outcome",
        ],
    }


def _read_text(path: Optional[str]) -> Optional[str]:
    data = _read_bytes(path)
    if data is None:
        return None
    return data.decode("utf-8", errors="replace")


def _read_bytes(path: Optional[str]) -> Optional[bytes]:
    if path is None:
        return None
    try:
        return Path(path).read_bytes()
    except OSError:
        return None


def _first_byte(path: Optional[str]) -> Optional[str]:
    data = _read_bytes(path)
    if not data:
        return None
    return chr(data[0])


def _manifest_text(path: Optional[str]) -> Optional[str]:
    if path is None:
        return None
    target = Path(path)
    if target.is_dir():
        target = target / "manifest.json"
    try:
        return target.read_text(encoding="utf-8-sig", errors="replace")
    except OSError:
        return None


def _print_text(report: Dict[str, object]) -> None:
    print(f"STEP0 validation stage={report['stage']}: {report['overall']}")
    for row in report["rows"]:
        print(f"[{row['status']}] {row['id']} {row['name']}: {row['detail']}")
    if report["failed"]:
        print("Failed rows: " + ", ".join(report["failed"]))


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="STEP0 dump-validation gate (S0-1..S0-7) over existing decoders."
    )
    parser.add_argument("--klog", default=None, help="klog dump path")
    parser.add_argument("--stage", default="1", choices=STAGES,
                        help="claimed stage (default 1)")
    parser.add_argument("--kdlog", default=None, help="kd/WinDbg log path")
    parser.add_argument("--host-journal", default=None,
                        help="host journalctl -k excerpt path")
    parser.add_argument("--preflight-json", default=None,
                        help="captured host_safety_report --json artifact")
    parser.add_argument("--qemu-img-check", action="append", default=None,
                        help="captured qemu-img check --output=json (repeatable)")
    parser.add_argument("--gate-file", default=None,
                        help="copy of guest nvwin_evo_gate.txt")
    parser.add_argument("--kick-file", default=None,
                        help="copy of guest nvwin_evo_kick_ok.txt")
    parser.add_argument("--lock-file", default=None,
                        help="copy of guest nvwin_evo_lock.txt")
    parser.add_argument("--selector-audit-json", default=None,
                        help="captured selector_audit --json artifact")
    parser.add_argument("--source-root", default=None,
                        help="source tree for live selector audit (default repo root)")
    parser.add_argument("--g5-journal", default=None,
                        help="binary nvwin_g5_journal.bin dump path")
    parser.add_argument("--manifest", default=None,
                        help="packet manifest.json path (or packet directory)")
    parser.add_argument("--deployed-sha256", "--deployed-hash",
                        dest="deployed_sha256", default=None,
                        help="deployed .sys SHA-256 to bind against manifest")
    parser.add_argument("--deployed-sha256-file", default=None,
                        help="file containing deployed .sys SHA-256")
    parser.add_argument("--non-runtime", action="store_true",
                        help="explicit offline/non-runtime mode: allow a packet "
                             "without a deployed .sys hash binding (invalid "
                             "with claimed gate-6 stages 6a-6d)")
    parser.add_argument("--json", action="store_true", help="print JSON report")
    args = parser.parse_args(argv)
    if args.non_runtime and args.stage in GATE6_STAGES:
        print(
            f"error: --non-runtime is invalid for claimed gate-6 stage "
            f"{args.stage}; deployed .sys hash binding is mandatory",
            file=sys.stderr,
        )
        return 2

    try:
        deployed = args.deployed_sha256
        if deployed is None and args.deployed_sha256_file:
            deployed = Path(args.deployed_sha256_file).read_text(
                encoding="utf-8", errors="replace"
            ).strip()
        report = validate_step0(
            klog_bytes=_read_bytes(args.klog),
            stage=args.stage,
            kdlog_text=_read_text(args.kdlog),
            host_journal_text=_read_text(args.host_journal),
            preflight_json_text=_read_text(args.preflight_json),
            qemu_img_check_texts=(
                [_read_text(p) or "" for p in args.qemu_img_check]
                if args.qemu_img_check else None
            ),
            gate_first=_first_byte(args.gate_file),
            kick_first=_first_byte(args.kick_file),
            lock_first=_first_byte(args.lock_file),
            selector_audit_text=_read_text(args.selector_audit_json),
            source_root=Path(args.source_root) if args.source_root else None,
            g5_journal_bytes=_read_bytes(args.g5_journal),
            manifest_text=_manifest_text(args.manifest),
            deployed_sha256=deployed,
            non_runtime=args.non_runtime,
        )
    except OSError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2

    if args.json:
        print(json.dumps(report, indent=2))
    else:
        _print_text(report)
    return 0 if report["overall"] == "PASS" else 1


if __name__ == "__main__":
    raise SystemExit(main())
