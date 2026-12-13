#!/usr/bin/env python3
"""Gate-6e evidence-packet checker (stdlib only, fail-closed).

Validates a gate-6 evidence packet directory (see
``docs/GATE6_EVIDENCE_PACKET.md``) and prints a PASS / FAIL /
INCONCLUSIVE verdict per stage (6a-6d) plus an overall verdict.
The 5b substrate verdict, klog census, hang signature, hard stops,
and g5_journal summary are REUSED from
``tools/vmrun/gate_escalation.py:decode_gate_evidence`` — never
forked. Missing artifacts fail closed: a claimed stage with a
missing leg is FAIL; an unclaimed stage is INCONCLUSIVE, never PASS.

Exit codes: 0 = every claimed stage PASS; 1 = any claimed stage
FAIL; 2 = INCONCLUSIVE overall (no PASS, or packet unreadable).

Usage:
    python3 tools/audit_gate6_packet.py --packet <dir> [--json]
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional

REPO_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(Path(__file__).resolve().parent))
sys.path.insert(0, str(Path(__file__).resolve().parent / "vmrun"))

import analyze_evo_klog  # noqa: E402
import gate_escalation  # noqa: E402

STAGES = ("6a", "6b", "6c", "6d")
STAGE_TOKENS = {"6a": "3", "6b": "4", "6c": "5", "6d": "6"}
STAGE_PANEL_MIN_MINUTES = {"6a": 1, "6b": 10, "6c": 1, "6d": 1}
PRIOR_STAGE = {"6b": "6a", "6c": "6b", "6d": "6c"}
# klog.rs retains only the first 10 SetVis records over the driver's
# lifetime. The counter is not reset with the ring, and there is no drop
# marker, so any retained SetVis tail can be stale.
SETVIS_KLOG_CAP = 10
KLOG_RING_CAP_BYTES = 16384
SHA256_RE = re.compile(r"^[0-9a-fA-F]{64}$")
APPHANG_RE = re.compile(r"(?i)\b1002\b")
APPHANG_PROC_RE = re.compile(r"(?i)\b(explorer|dwm)\b")


def _mono_strict(values: List[Optional[int]]) -> bool:
    vals = [v for v in values if v is not None]
    return len(vals) >= 2 and all(b > a for a, b in zip(vals, vals[1:]))


def _mono_nondec(values: List[Optional[int]]) -> bool:
    vals = [v for v in values if v is not None]
    return len(vals) >= 2 and all(b >= a for a, b in zip(vals, vals[1:]))


def _field(event: Dict[str, object], key: str) -> Optional[int]:
    fields = event.get("fields")
    source = fields if isinstance(fields, dict) else event
    value = source.get(key)
    return int(value) if isinstance(value, int) else None


def _count_apphang(text: Optional[str]) -> Optional[int]:
    if text is None:
        return None
    count = 0
    for line in text.splitlines():
        if APPHANG_RE.search(line) and APPHANG_PROC_RE.search(line):
            count += 1
    return count


def _read_optional(packet: Path, name: str) -> Optional[str]:
    path = packet / name
    if not path.is_file():
        return None
    return path.read_text(encoding="utf-8", errors="replace")


def validate_packet(packet_dir: Path) -> Dict[str, object]:
    """Validate one packet directory; fail-closed verdicts per stage."""
    packet = packet_dir
    report: Dict[str, object] = {
        "packet": str(packet),
        "stages": {
            s: {"verdict": "INCONCLUSIVE", "reasons": ["not claimed"]}
            for s in STAGES
        },
        "overall": "INCONCLUSIVE",
        "errors": [],
    }
    errors: List[str] = report["errors"]  # type: ignore[assignment]

    manifest_text = _read_optional(packet, "manifest.json")
    if manifest_text is None:
        errors.append("manifest.json missing")
        return report
    try:
        manifest = json.loads(manifest_text)
    except json.JSONDecodeError as exc:
        errors.append(f"manifest.json invalid JSON: {exc}")
        return report
    if not isinstance(manifest, dict):
        errors.append("manifest.json is not an object")
        return report

    stages_claimed = manifest.get("stages")
    if not isinstance(stages_claimed, dict) or not stages_claimed:
        errors.append("manifest stages missing or empty")
        return report

    # Manifest-level legs (apply to every claimed stage).
    manifest_failures: List[str] = []
    sys_sha = manifest.get("sys_sha256")
    if not isinstance(sys_sha, str) or not SHA256_RE.match(sys_sha):
        manifest_failures.append("sys_sha256 missing or not 64-hex")
    if not manifest.get("build_id"):
        manifest_failures.append("build_id missing")
    approvals = manifest.get("approvals")
    if not isinstance(approvals, list) or not approvals:
        manifest_failures.append("approvals empty or missing")
    else:
        for entry in approvals:
            if (
                not isinstance(entry, dict)
                or not entry.get("role")
                or not entry.get("action")
                or not entry.get("when")
            ):
                manifest_failures.append(
                    "approval entry missing role/action/when"
                )
                break
    highest_token = manifest.get("gate_selector_token")
    window_minutes = manifest.get("window_minutes")

    # Evidence-class tags (fail-closed): packet artifacts are real-run
    # [VM] evidence; [V]/[A] are not substitutes, and [H] is never
    # valid on a VFIO run. [O] is reserved for the human panel record.
    run_kind = manifest.get("run_kind")
    if run_kind not in ("vfio", "bare_metal"):
        manifest_failures.append("run_kind missing or not vfio/bare_metal")
    artifact_tags = manifest.get("artifact_tags", [])
    if artifact_tags is None:
        artifact_tags = []
    if not isinstance(artifact_tags, list):
        manifest_failures.append("artifact_tags must be a list")
        artifact_tags = []
    else:
        for entry in artifact_tags:
            if (
                not isinstance(entry, dict)
                or not entry.get("name")
                or not entry.get("tag")
            ):
                manifest_failures.append(
                    "artifact_tags entry missing name/tag"
                )
                continue
            name = entry["name"]
            tag = entry["tag"]
            if tag in ("[V]", "[A]"):
                manifest_failures.append(
                    f"artifact_tags[{name}] tag {tag} is not [VM] "
                    "packet evidence"
                )
            elif tag == "[H]" and run_kind == "vfio":
                manifest_failures.append(
                    f"artifact_tags[{name}] tag [H] is invalid on a "
                    "VFIO run"
                )
            elif tag not in ("[VM]", "[O]", "[H]"):
                manifest_failures.append(
                    f"artifact_tags[{name}] has unknown evidence tag "
                    f"{tag!r}"
                )
            elif tag == "[O]" and name != "panel_attestation.json":
                manifest_failures.append(
                    f"artifact_tags[{name}] tag [O] is reserved for "
                    "panel_attestation.json"
                )

    # Keep the raw size for ring saturation: read_text() would normalize
    # CRLF and could make a full-sized artifact look smaller than KLOG_CAP.
    klog_path = packet / "klog.txt"
    klog_bytes = klog_path.read_bytes() if klog_path.is_file() else None
    klog_text = (
        klog_bytes.decode("utf-8", errors="replace")
        if klog_bytes is not None
        else None
    )
    klog_ring_saturated = (
        klog_bytes is not None and len(klog_bytes) >= KLOG_RING_CAP_BYTES
    )
    substrate_overall: Optional[str] = None
    substrate_hard_stops: List[str] = []
    census: Dict[str, int] = {}
    events: List[Dict[str, object]] = []
    if klog_text is not None:
        decoded = gate_escalation.decode_gate_evidence(
            klog_text, expect="5b"
        )
        substrate_overall = str(decoded["overall"])
        substrate_hard_stops = [str(s) for s in decoded["hard_stops"]]
        census = {
            str(k): int(v) for k, v in dict(decoded["census"]).items()  # type: ignore[attr-defined]
        }
        events, _unparsed = analyze_evo_klog.parse_records(klog_text)
        report["substrate"] = {
            "overall": substrate_overall,
            "hard_stops": substrate_hard_stops,
            "g5_journal": decoded["g5_journal"],
        }
        if isinstance(decoded.get("stage6_sub_evidence"), dict):
            report["stage6_sub_evidence"] = decoded["stage6_sub_evidence"]

    # Packet-local counters (same tags/census the decoder parsed).
    def _events(tag: str) -> List[Dict[str, object]]:
        return [e for e in events if e.get("tag") == tag]

    hw = _events("HwVblank")
    flips = _events("FlipTok")
    flip_issued = {
        _field(e, "c") for e in flips if _field(e, "b") == 0
    }
    flip_retired = {
        _field(e, "c") for e in flips if _field(e, "b") == 1
    }
    flip_issued.discard(None)
    flip_retired.discard(None)
    scan_values = {_field(e, "c") for e in _events("ScanC")}
    scan_values.discard(None)
    # The kernel's per-call visible flag is SetVis b (arg.visible);
    # SetVisN b is the cumulative TRUE count and is not a boolean.
    setvis = _events("SetVis")
    setvis_cap_reached = len(setvis) >= SETVIS_KLOG_CAP
    synthetic_only = (
        census.get("KdVsync", 0) > 0
        and census.get("KdVsCtl", 0) > 0
        and not hw
    )
    emitter_records = sum(
        census.get(t, 0) for t in ("CursorSet", "GammaSet", "ModeTok")
    )

    apphang = _count_apphang(_read_optional(packet, "guest_events.txt"))

    panel: Dict[str, object] = {}
    panel_text = _read_optional(packet, "panel_attestation.json")
    if panel_text is not None:
        try:
            parsed_panel = json.loads(panel_text)
            if isinstance(parsed_panel, dict):
                panel = parsed_panel
        except json.JSONDecodeError:
            panel = {}

    dump_summary = _read_optional(packet, "dump_summary.txt")

    verdicts: Dict[str, Dict[str, object]] = {}

    def stage_result(stage: str) -> Dict[str, object]:
        return verdicts.setdefault(
            stage, {"verdict": "INCONCLUSIVE", "reasons": []}
        )

    for stage in STAGES:
        claim = stages_claimed.get(stage)
        if not isinstance(claim, dict) or not claim.get("claimed"):
            continue
        result = stage_result(stage)
        reasons: List[str] = result["reasons"]  # type: ignore[assignment]
        failures: List[str] = list(manifest_failures)
        evidence_tag = claim.get("evidence_tag")
        if evidence_tag != "[VM]":
            failures.append(
                f"stage {stage} evidence_tag {evidence_tag!r} != [VM]"
            )

        if klog_text is None:
            failures.append("klog.txt missing")
        elif klog_ring_saturated:
            failures.append(
                "klog ring reached 16384-byte capacity; older records may be missing"
            )
        if substrate_overall == "FAIL":
            failures.append(
                f"substrate 5b verdict FAIL ({'; '.join(substrate_hard_stops)})"
            )
        if str(highest_token) != STAGE_TOKENS[stage] and stage == max(
            (s for s in STAGES if isinstance(stages_claimed.get(s), dict)
             and stages_claimed[s].get("claimed")),
            default="",
        ):
            failures.append(
                f"gate_selector_token {highest_token!r} != expected "
                f"{STAGE_TOKENS[stage]!r} for highest claimed stage"
            )
        if apphang is None:
            failures.append("guest_events.txt missing")
        elif apphang > 0:
            failures.append(f"AppHang explorer/dwm count {apphang} > 0")

        panel_minutes = panel.get("minutes")
        if not panel.get("observer") or panel.get("visible") is not True:
            failures.append("panel attestation observer/visible missing")
        elif not isinstance(panel_minutes, (int, float)) or float(
            panel_minutes
        ) < STAGE_PANEL_MIN_MINUTES[stage]:
            failures.append(
                f"panel minutes {panel_minutes!r} < "
                f"{STAGE_PANEL_MIN_MINUTES[stage]} for {stage}"
            )

        if stage == "6a":
            failures.append(
                "SetVis klog is capped at 10 per driver lifetime without a "
                "dropped-record marker; latest visibility cannot be proven"
            )
            if setvis_cap_reached:
                failures.append(
                    "10 retained SetVis records confirm the logging cap was reached"
                )
        elif stage == "6b":
            if synthetic_only:
                failures.append(
                    "synthetic-only vblank (KdVsync+KdVsCtl, no HwVblank)"
                )
            if len(hw) < 2:
                failures.append(f"HwVblank records {len(hw)} < 2")
            elif not _mono_strict([_field(e, "a") for e in hw]):
                failures.append("HwVblank counter a= not strictly monotonic")
            elif not _mono_nondec([_field(e, "b") for e in hw]):
                failures.append("HwVblank ts b= decreasing")
            if not (flip_issued & flip_retired):
                failures.append(
                    "FlipTok issued/retired pairing empty "
                    f"(issued={len(flip_issued)} retired={len(flip_retired)})"
                )
            if len(scan_values) < 2:
                failures.append(
                    f"ScanC distinct scanlines {len(scan_values)} < 2"
                )
            if not isinstance(window_minutes, (int, float)) or float(
                window_minutes
            ) < 10:
                failures.append(
                    f"window_minutes {window_minutes!r} < 10 for 6b"
                )
            if not dump_summary or not dump_summary.strip():
                failures.append("dump_summary.txt missing or empty")
        elif stage == "6c":
            if emitter_records == 0:
                reasons.append(
                    "no CursorSet/GammaSet/ModeTok emitter records "
                    "(INCONCLUSIVE until an emitter exists)"
                )
        elif stage == "6d":
            if census.get("KdStopP", 0) == 0:
                failures.append("KdStopP records missing")

        if failures:
            result["verdict"] = "FAIL"
            reasons.extend(failures)
        elif stage == "6c" and emitter_records == 0:
            result["verdict"] = "INCONCLUSIVE"
        else:
            result["verdict"] = "PASS"
            reasons.append("all legs pass")

    # Chain rule: a stage PASS requires the prior stage PASS in this
    # packet or an explicit prior_packet_pass reference.
    for stage in ("6b", "6c", "6d"):
        claim = stages_claimed.get(stage)
        if not isinstance(claim, dict) or not claim.get("claimed"):
            continue
        result = stage_result(stage)
        if result["verdict"] != "PASS":
            continue
        prior = PRIOR_STAGE[stage]
        prior_ok = (
            verdicts.get(prior, {}).get("verdict") == "PASS"
            or claim.get("prior_packet_pass") is True
        )
        if not prior_ok:
            result["verdict"] = "INCONCLUSIVE"
            result["reasons"].append(  # type: ignore[attr-defined]
                f"prior stage {prior} not PASS in packet and no "
                "prior_packet_pass reference"
            )

    for stage, result in verdicts.items():
        report["stages"][stage] = result  # type: ignore[index]

    claimed_verdicts = [v["verdict"] for v in verdicts.values()]
    if claimed_verdicts and all(v == "PASS" for v in claimed_verdicts):
        report["overall"] = "PASS"
    elif any(v == "FAIL" for v in claimed_verdicts):
        report["overall"] = "FAIL"
    else:
        report["overall"] = "INCONCLUSIVE"
    return report


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--packet", type=Path, required=True)
    parser.add_argument("--json", action="store_true", help="print JSON report")
    args = parser.parse_args(argv)
    report = validate_packet(args.packet)
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        print(f"gate-6 packet: {args.packet}")
        for stage in STAGES:
            entry = report["stages"][stage]  # type: ignore[index]
            print(f"  {stage}: {entry['verdict']}")
            for reason in entry["reasons"]:  # type: ignore[attr-defined]
                print(f"    - {reason}")
        for error in report["errors"]:  # type: ignore[attr-defined]
            print(f"  error: {error}")
        print(f"overall: {report['overall']}")
    overall = report["overall"]
    if overall == "PASS":
        return 0
    if overall == "FAIL":
        return 1
    return 2


if __name__ == "__main__":
    sys.exit(main())
