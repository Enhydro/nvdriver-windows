#!/usr/bin/env python3
"""Offline decoder/verdict for the staged hardware-escalation evidence.

Implements the evidence rules of ``docs/GATE_ESCALATION_RUNBOOK.md``
for one ladder step (gate 1 read-only readback, gate 2 allocation,
gate 3 NOP kick, gate 4a AUX training only, gate 5 EVO modeset) from
copied-out text artifacts only. This tool never touches a VM, a guest,
or hardware: every input is a local file the operator collected.

Inputs (all optional except the klog):

- ``--klog PATH`` (or positional / stdin): the per-gate flush
  ``nvwin_evo_klog.txt`` (preferred) or a ring dump
  ``nvwin_klog.txt``. Parsed with the single-source-of-truth line
  parser in ``tools/klog_summary.py`` via
  ``tools/analyze_evo_klog.py:parse_records``.
- ``--kdlog PATH``: WinDbg/kd session log; bugcheck/TDR/transport
  hard stops are extracted with ``tools/analyze_vm_run.py``.
- ``--gate-file`` / ``--kick-file`` / ``--lock-file PATH``: copies of
  the guest selector files. Only the first byte is read, mirroring
  ``evo_gate()`` / ``evo_kick_begin()`` in
  ``kernel-wddm/src/gsp_session/ampere.rs`` (gate digit, kick ``'1'``,
  lock ``'B'`` busy / ``'D'`` done).
- ``--host-journal PATH``: host ``journalctl -k`` excerpt; lines
  matching vfio/PCIe AER error patterns are hard stops.
- ``--preflight-json PATH``: captured
  ``tools/host_safety_report.py --json`` output (runbook §2.1a);
  overall ``ok=false`` or ``blocked=true`` is a hard stop, as is
  unparseable JSON (fail closed on a present-but-invalid artifact).
- ``--qemu-img-check PATH`` (repeatable): captured
  ``qemu-img check --output=json`` output per guest disk (§2.1b);
  ``check-errors > 0`` or an ``error`` field is a hard stop,
  leaked clusters are recorded as a warning, never a stop.
- ``--stability-attestation PATH``: the recorded user CPU/RAM
  stability confirmation (§2.1a). Presence is recorded, content
  is never judged by this tool (stability is user-attested).
- ``--selector-audit-json PATH``: captured
  ``tools/vmrun/selector_audit.py --json`` output (§2.1 D2);
  ``ok`` not true or unparseable JSON is a hard stop.
- ``--g5-journal PATH``: binary gate-5 journal dump
  (``nvwin_g5_journal.bin``, ``tools/vmrun/g5_journal.py``);
  folded into the report as ``g5_journal`` evidence (hung step
  bisect). Absent is fine: the G5 text records already in the
  klog are folded from the text alone. Never a hard stop.
- ``--guest-events PATH``: guest event-log excerpt (text);
  explorer/DWM Application Hang (1002) lines are counted for
  gate-6 verdicts (absent input = AppHang unknown, never PASS).
- ``--panel-observed-minutes N``: operator-attested minutes the
  panel was human-observed (recorded-not-judged, like the
  stability attestation); required leg for gate-6 PASS.
- ``--expect {1,2,3,4a,5,5a,5b,6a,6b,6c,6d}``: ladder step to verdict.
  Default: infer from the first ``EvoGate a=`` record (digit 5
  infers 4a on the deny-only selector design; digit 4 is the
  legacy bare-UPDATE path and is reported as its own warning,
  never as 4a or 5). `5a`/`5b` are the selectable-but-deny-only
  stages of gate 5 (true) (`nvwin_g5_stage.txt` exact tokens
  `1`/`2`, `G5Deny` records); `5` remains the umbrella. The 5a
  verdict is strictly capped below PASS without journal
  evidence, and capped at WARN in all cases today.

Verdict caps mirror the Rust oracle
``src/nvidia/src/gpu/vm_evidence.rs:derive_gates``: gates 1 and 2 can
reach PASS; the NOP-kick step is capped at WARN (the 8-hex klog
fields discard the high halves of PUT/GET and of the
``done << 32`` bit, so consumption cannot be proven from the dump);
gate 5 is capped at WARN (visibility/Present records do not prove
monitor pixel delivery, and ``KdVsync`` today is the display-only
software timer, not a hardware vblank). A capped WARN with its
consistency sub-checks listed is the strongest honest claim this
decoder ever makes for steps 3/4a/5.

Hard stops (any one forces overall FAIL): bugcheck or TDR in the
kdlog, kd transport drop, vfio/AER error lines in the host journal,
a failing preflight artifact, a qemu-img check with errors, a busy
kick lock (``'B'``), or the vm_evidence hang signature
(repeated identical progress DDI with pending work but no
control-interrupt enable, no vsync record, and no DMA completion).

Usage:
    python3 tools/vmrun/gate_escalation.py --klog nvwin_evo_klog.txt \
        --kdlog kd.log --gate-file nvwin_evo_gate.txt \
        --kick-file nvwin_evo_kick_ok.txt \
        --lock-file nvwin_evo_lock.txt [--expect 3] [--json]

Exit 0 when analysis completes (the verdict is data, not tool
failure, matching ``tools/analyze_vm_run.py``); 2 on unreadable
input. ``--strict`` exits 1 when the overall verdict is not PASS.
Standard library only.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional, Tuple

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
sys.path.insert(0, str(Path(__file__).resolve().parent))

import analyze_evo_klog  # noqa: E402
import analyze_vm_run  # noqa: E402
import g5_journal  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parent.parent.parent

# DDI tags classified by vm_evidence::is_ddi_tag (ampere.rs oracle);
# aggregate DdiCnt*/DdiPres* rows are intentionally excluded there.
DDI_TAGS = {
    "DdiCrDev", "DdiCrAlloc", "DdiOpenAl", "DdiRender", "DdiSubmit",
    "DdiPres0", "PresFl", "DdiCrProc", "DdiCrCtx", "DdiEscape",
    "DdiPower", "DdiQDEG", "DdiQEng", "KdDescAl", "SetVis", "SetVisN",
    "FlipVis", "SetSrcMpo", "CommitVP", "SetTimng", "IsSupVPn",
    "EnumCofn", "RecVidPn", "RecMonM", "QDevDesc", "ChildStat",
    "ChildRel", "CtrlInt", "CtrlInt2", "CtrlInt3", "Preempt",
    "UpdMonLI", "QryConnC", "GetScanL", "UpdActVP", "DdiPresent",
}
PROGRESS_TAGS = {
    "SetVis", "SetVisN", "FlipVis", "SetSrcMpo", "DdiSubmit",
    "DdiRender", "DdiPres0", "PresFl",
}
# EvoKick ring-error codes in d bits 16.. (ampere_evo_kick):
# (e+1)<<16 generic, 0x7f<<16 not-a-packet, 0x7e<<16 staging OOB,
# 0x7d<<16 publish failed. The 1<<63 refusal bit is in the discarded
# high half, so a refusal can look like d==0 here; see runbook.
KICK_ERROR_CODES = {0x7D, 0x7E, 0x7F}
HOST_ERROR_RE = re.compile(
    r"(vfio.*(error|fail|unable)|AER.*(error|fatal|correctable.*\b[1-9])"
    r"|PCIe Bus Error.*severity=(Fatal|Non-Fatal))",
    re.IGNORECASE,
)
DISPLAY_ID_800 = 0x800


def _first_byte(path: Optional[str]) -> Optional[str]:
    if path is None:
        return None
    try:
        data = Path(path).read_bytes()
    except OSError as exc:
        raise _InputError(f"cannot read {path}: {exc}") from exc
    if not data:
        return None
    return chr(data[0])


class _InputError(Exception):
    pass


def _events_by_tag(events: List[Dict[str, object]], tag: str) -> List[Dict[str, object]]:
    return [e for e in events if e["tag"] == tag]


def _field(event: Dict[str, object], key: str) -> Optional[int]:
    fields = event["fields"]  # type: ignore[assignment]
    value = fields.get(key)  # type: ignore[attr-defined]
    return int(value) if value is not None else None


def _hang_signature(events: List[Dict[str, object]], census: Dict[str, int]) -> Dict[str, object]:
    """vm_evidence hang_signature, replicated over the python census.

    Divergence note: the Rust decoder counts KdVsync only inside
    update_ddi(), whose is_ddi_tag() list excludes KdVsync, so the
    Rust vsync_event_records is always 0. This decoder counts the
    KdVsync census directly; the runbook records the discrepancy.
    """
    last_fields: Dict[str, Optional[tuple]] = {}
    max_run = 0
    max_run_tag: Optional[str] = None
    run = 0
    pending_work = False
    ctrl_enabled = 0
    for event in events:
        tag = str(event["tag"])
        if tag not in DDI_TAGS:
            continue
        values = tuple(_field(event, k) for k in ("a", "b", "c", "d"))
        if tag in PROGRESS_TAGS:
            pending_work = True
        if last_fields.get(tag) == values:
            run += 1
        else:
            run = 1
            last_fields[tag] = values
        if tag in PROGRESS_TAGS and run > max_run:
            max_run = run
            max_run_tag = tag
        if tag == "CtrlInt" and values[1] not in (None, 0):
            ctrl_enabled += 1
        elif tag in ("CtrlInt2", "CtrlInt3") and values[1] == 0:
            ctrl_enabled += 1
    vsync = census.get("KdVsync", 0)
    dma = sum(census.get(t, 0) for t in ("DmaDone", "DmaComp", "DmaNotify"))
    signature = bool(
        max_run >= 3 and pending_work and ctrl_enabled == 0
        and vsync == 0 and dma == 0
    )
    return {
        "signature": signature,
        "max_identical_run": max_run,
        "max_identical_tag": max_run_tag,
        "control_interrupt_enable_calls": ctrl_enabled,
        "vsync_records": vsync,
        "dma_completion_records": dma,
    }


def _gate1_2_verdict(evo_report: Dict[str, object], step: str) -> Dict[str, object]:
    gates = evo_report["gates"]  # type: ignore[assignment]
    entry = gates.get(step, {})  # type: ignore[attr-defined]
    raw = str(entry.get("verdict", "NOT-RUN"))
    mapping = {"PASS": "PASS", "FAIL": "FAIL", "INCONCLUSIVE": "WARN",
               "NOT-RUN": "WARN"}
    reasons = list(entry.get("reasons", []))  # type: ignore[attr-defined]
    if raw == "NOT-RUN":
        reasons.append("step was not the selected gate and is not "
                       "evidenced by a later gate's log")
    if raw == "INCONCLUSIVE":
        reasons.append("required evidence missing without a recorded "
                       "failure (truncated/saturated ring or absent tags)")
    return {
        "step": step,
        "verdict": mapping.get(raw, "WARN"),
        "source_verdict": raw,
        "reasons": reasons,
    }


def _gate3_verdict(events, kick_first, lock_first) -> Dict[str, object]:
    reasons: List[str] = []
    safe = [_field(e, "a") for e in _events_by_tag(events, "EvoSafe")]
    kicks = _events_by_tag(events, "EvoKick")
    nop_stages = [e for e in kicks if _field(e, "a") in (1, 0x10)
                  or (_field(e, "a") or 0) < 0x10]
    error_kicks = [
        e for e in kicks
        if ((_field(e, "d") or 0) >> 16) & 0xFFFF in KICK_ERROR_CODES
        or ((_field(e, "d") or 0) >> 16) != 0 and ((_field(e, "d") or 0) >> 16) < 0x7D
    ]
    deny_reasons = {1: "kick opt-in file absent or not '1'",
                    2: "kick lock already busy",
                    3: "second kick in same driver load refused",
                    4: "kick lock write failed",
                    5: "no active head before kick"}
    for reason in safe:
        if reason in deny_reasons:
            reasons.append(f"EvoSafe a={reason}: {deny_reasons[reason]}")
    for event in error_kicks:
        reasons.append(
            f"EvoKick line {event['line']} stage={_field(event, 'a')} "
            f"ring-error d=0x{_field(event, 'd') or 0:x} (bits 16..)")
    consistent = (
        0 in safe and 0x10 in safe and bool(nop_stages)
        and not error_kicks and kick_first == "1" and lock_first == "D"
        and 5 not in safe
    )
    failed = bool(reasons) or lock_first == "B"
    if lock_first == "B":
        reasons.append("kick lock file reads 'B' (busy): an earlier kick "
                       "did not finish; a human must clear it")
    if kick_first is not None and kick_first != "1":
        reasons.append("kick opt-in file does not start with '1'")
    verdict = "FAIL" if failed else "WARN"
    if consistent:
        reasons.append("consistent with a consumed NOP kick (EvoSafe "
                       "a=0 then a=0x10, EvoKick NOP stage, lock 'D'); "
                       "capped at WARN because truncated 8-hex fields "
                       "cannot prove GET progress (vm_evidence policy)")
    elif not failed:
        reasons.append("incomplete kick evidence in this dump")
    return {"step": "3", "verdict": verdict, "consistent": consistent,
            "reasons": reasons,
            "kick_records": len(kicks), "evo_safe": safe}


def _gate4a_verdict(events, selected_gate) -> Dict[str, object]:
    reasons: List[str] = []
    deny = [e for e in _events_by_tag(events, "Evo4a") if _field(e, "a") == 1]
    allocs = _events_by_tag(events, "EvoAlloc")
    kicks = _events_by_tag(events, "EvoKick")
    if selected_gate == 4:
        return {"step": "4a", "verdict": "FAIL", "reasons": [
            "selected gate digit is 4 (legacy NOP + bare UPDATE path), "
            "not the 4a AUX-only selector; never relabel it"]}
    if allocs or kicks:
        reasons.append(
            f"isolation breach: {len(allocs)} EvoAlloc and "
            f"{len(kicks)} EvoKick records in a 4a-selected log")
        return {"step": "4a", "verdict": "FAIL", "reasons": reasons}
    if deny:
        reasons.append("deny-only 4a confirmed (Evo4a a=1, no alloc/kick); "
                       "DP training has NOT run and is NOT proven")
        return {"step": "4a", "verdict": "WARN", "reasons": reasons}
    reasons.append("no Evo4a deny record and no training-executor record "
                   "known to this tree; 4a evidence not present")
    return {"step": "4a", "verdict": "WARN", "reasons": reasons}


def _training_sub_evidence(
    events: List[Dict[str, object]], census: Dict[str, int],
    g5_summary: Optional[Dict[str, object]] = None,
) -> Dict[str, object]:
    """Gate 5 (true) training sub-evidence, capped below PASS.

    Uses only documented records: `EvoHeadLk` link readbacks and
    the G5-6 journal tag family (`G5Jnl`/`G5Rb`/`G5Fail`, see
    docs/GATE5_ROLLBACK.md). Trained+aligned and payload can never
    be proven here: `EvoHeadLk` discards the lanes high half in
    the 8-hex klog format (vm_evidence.rs), and no current KMD
    build emits a VerifyLinkConfig outcome record.
    """
    link_records = census.get("EvoHeadLk", 0)
    journal = {t: census.get(t, 0) for t in ("G5Jnl", "G5Rb", "G5Fail")}
    present = link_records > 0 or any(journal.values())
    g5deny = [e for e in events if e["tag"] == "G5Deny"]
    deny_stage = _field(g5deny[-1], "a") if g5deny else None
    deny_reason = _field(g5deny[-1], "b") if g5deny else None
    out: Dict[str, object] = {
        "present": present,
        "link_readback_records": link_records,
        "journal_records": journal,
        "journal_present": any(journal.values()),
        "g5deny_records": len(g5deny),
        "g5deny_last_stage_code": deny_stage,
        "g5deny_last_reason_code": deny_reason,
        "trained_aligned_proven": False,
        "payload_proven": False,
        "reason": (
            "training sub-evidence present but unproven from klog: "
            "EvoHeadLk truncates the lanes high half and no KMD "
            "VerifyLinkConfig outcome record exists yet"
            if present else
            "no link-readback (EvoHeadLk) or G5 journal records "
            "in this dump"
        ),
    }
    if g5_summary is not None:
        out["g5_journal_summary"] = g5_summary
    return out


def _gate5a_verdict(
    events: List[Dict[str, object]], census: Dict[str, int],
    g5_summary: Optional[Dict[str, object]] = None,
) -> Dict[str, object]:
    """Proposed 5a (RM-only training): FAIL if EVO was touched."""
    reasons: List[str] = []
    allocs = _events_by_tag(events, "EvoAlloc")
    kicks = _events_by_tag(events, "EvoKick")
    sub = _training_sub_evidence(events, census, g5_summary)
    if allocs or kicks:
        reasons.append(
            f"not RM-only: {len(allocs)} EvoAlloc and {len(kicks)} "
            "EvoKick records (5a must not allocate channels or "
            "submit EVO work)")
        return {"step": "5a", "verdict": "FAIL", "reasons": reasons,
                "training_sub_evidence": sub}
    reasons.append(sub["reason"])
    if sub.get("g5deny_last_stage_code") == 1:
        reasons.append(
            "stage 1 selected and denied (G5Deny a=1): deny-only "
            "today, training did not run")
    if not sub.get("journal_present"):
        reasons.append(
            "strictly capped below PASS without the journal: no "
            "G5Jnl/G5Rb/G5Fail evidence in this dump")
    else:
        reasons.append(
            "journal present, still capped below PASS: no KMD "
            "VerifyLinkConfig outcome record exists yet")
    reasons.append("5a verdict is WARN at best in all cases: "
                   "RM-only training has no KMD executor yet")
    return {"step": "5a", "verdict": "WARN", "reasons": reasons,
            "training_sub_evidence": sub}


def _preflight_hard_stops(text: str) -> List[str]:
    """Hard stops from a captured host_safety_report --json artifact."""
    try:
        report = json.loads(text)
    except (ValueError, TypeError) as exc:
        return [f"preflight artifact unparseable (fail closed): {exc}"]
    if not isinstance(report, dict):
        return ["preflight artifact unparseable (fail closed): not an object"]
    stops: List[str] = []
    if report.get("blocked") is True:
        stops.append("preflight artifact: launch blocked=true")
    if report.get("ok") is not True:
        failed = [
            str(c.get("name")) for c in report.get("checks", [])
            if isinstance(c, dict) and c.get("ok") is not True
        ]
        stops.append(
            "preflight artifact: ok=false (failed checks: "
            + (", ".join(failed) if failed else "none listed") + ")")
    return stops


def _selector_audit_hard_stops(text: str) -> List[str]:
    """Hard stops from a selector_audit --json artifact (§2.1 D2)."""
    try:
        report = json.loads(text)
    except (ValueError, TypeError) as exc:
        return [f"selector audit unparseable (fail closed): {exc}"]
    if not isinstance(report, dict):
        return ["selector audit unparseable (fail closed): not an object"]
    if report.get("ok") is True:
        return []
    critical_ids = [
        str(f.get("id")) for f in report.get("findings", [])
        if isinstance(f, dict) and f.get("severity") == "critical"
    ]
    detail = ", ".join(critical_ids) if critical_ids else "no critical findings listed"
    return [f"selector audit NO-GO (ok=false): {detail}"]


def _qemu_img_verdicts(
    texts: List[str],
) -> Tuple[List[str], List[Dict[str, object]]]:
    """(hard stops, per-disk summaries) from qemu-img check JSON."""
    stops: List[str] = []
    summaries: List[Dict[str, object]] = []
    for idx, text in enumerate(texts):
        label = f"qemu-img check #{idx + 1}"
        try:
            parsed = json.loads(text)
        except (ValueError, TypeError) as exc:
            stops.append(f"{label} unparseable (fail closed): {exc}")
            continue
        entries = parsed if isinstance(parsed, list) else [parsed]
        for entry in entries:
            if not isinstance(entry, dict):
                stops.append(f"{label} unparseable (fail closed): entry not an object")
                continue
            errors = entry.get("check-errors", 0)
            leaked = entry.get("leaked-clusters", entry.get("leaked_clusters", 0))
            summary: Dict[str, object] = {
                "filename": entry.get("filename"),
                "check_errors": errors,
                "leaked_clusters": leaked,
            }
            summaries.append(summary)
            where = entry.get("filename") or label
            if entry.get("error"):
                stops.append(f"{where}: qemu-img error: {entry['error']}")
            if isinstance(errors, int) and errors > 0:
                stops.append(f"{where}: qemu-img check-errors={errors}")
    return stops, summaries


def _gate5_verdict(events, census: Dict[str, int],
                   g5_summary: Optional[Dict[str, object]] = None,
                   ) -> Dict[str, object]:
    reasons: List[str] = []
    disp800 = [
        e for e in events
        if e["tag"] in ("EvoTyp", "EvoOr", "EvoIdx", "EvoDfp")
        and _field(e, "a") == DISPLAY_ID_800
    ]
    bad_status = [e for e in disp800 if _field(e, "b") not in (0, None)]
    vsync = census.get("KdVsync", 0)
    synthetic = census.get("KdVsCtl", 0) > 0
    if bad_status:
        for event in bad_status:
            reasons.append(
                f"{event['tag']} line {event['line']} display 0x800 "
                f"status b=0x{_field(event, 'b'):x}")
    if not disp800:
        reasons.append("no display-0x800 readback records in this dump")
    if vsync:
        source = ("display-only software timer (KdVsCtl present); NOT a "
                  "hardware vblank" if synthetic else
                  "source not proven hardware-sourced by this dump")
        reasons.append(f"KdVsync records={vsync}: {source}")
    else:
        reasons.append("no KdVsync records: no vblank evidence at all")
    reasons.append("capped at WARN: klog records cannot prove monitor "
                   "pixel delivery; gate 5 PASS requires a human [VM] "
                   "observation of the panel plus a hardware-sourced "
                   "vblank chain (runbook gate 5)")
    verdict = "FAIL" if bad_status else "WARN"
    return {"step": "5", "verdict": verdict, "reasons": reasons,
            "display800_records": len(disp800), "kdvsync_records": vsync,
            "kdvsync_synthetic_display_only": synthetic,
            "training_sub_evidence": _training_sub_evidence(events, census, g5_summary)}


def _apphang_count(guest_events_text: Optional[str]) -> Optional[int]:
    """Explorer/DWM Application Hang (1002) count, or None if unknown."""
    if guest_events_text is None:
        return None
    count = 0
    for line in guest_events_text.splitlines():
        low = line.lower()
        if "1002" in line and ("explorer" in low or "dwm" in low):
            count += 1
    return count


def _stage6_sub_evidence(
    events: List[Dict[str, object]],
    census: Dict[str, int],
    guest_events_text: Optional[str],
) -> Dict[str, object]:
    """Gate-6 sub-evidence from documented + proposed records.

    Real today: `ScanC` (a=callcount/1024, c=scanline, d=in_vblank),
    `KdVsync`+`KdVsCtl` (display-only synthetic timer), `G5Deny`,
    journal tags. Proposed (future executor must emit, runbook §6):
    `HwVblank a=<counter> b=<ts_ms> c=<head>` hardware-sourced
    vblank and `FlipTok a=<seq> b=<0 issued|1 retired> c=<flip_id>`.
    """
    hw = [e for e in events if e["tag"] == "HwVblank"]
    a_vals = [_field(e, "a") for e in hw]
    b_vals = [_field(e, "b") for e in hw]
    def _mono(vals, strict):
        pairs = [(x, y) for x, y in zip(vals, vals[1:])
                 if x is not None and y is not None]
        if strict:
            return all(y > x for x, y in pairs)
        return all(y >= x for x, y in pairs)
    flips = [e for e in events if e["tag"] == "FlipTok"]
    issued = {_field(e, "c") for e in flips if _field(e, "b") == 0}
    retired = {_field(e, "c") for e in flips if _field(e, "b") == 1}
    issued.discard(None)
    retired.discard(None)
    scan = [e for e in events if e["tag"] == "ScanC"]
    scan_values = {_field(e, "c") for e in scan}
    scan_values.discard(None)
    setvisn = [e for e in events if e["tag"] == "SetVisN"]
    latest_visible = _field(setvisn[-1], "b") if setvisn else None
    return {
        "hw_vblank": {
            "count": len(hw),
            "counter_monotonic": _mono(a_vals, True) if len(hw) >= 2 else False,
            "ts_monotonic": _mono(b_vals, False) if len(hw) >= 2 else False,
        },
        "flip_tokens": {
            "records": len(flips),
            "issued": len(issued),
            "retired": len(retired),
            "paired": len(issued & retired),
        },
        "scanline": {
            "scanc_records": len(scan),
            "distinct_scanlines": len(scan_values),
            "getscanl_calls": census.get("GetScanL", 0),
        },
        "synthetic_vblank_only": bool(
            census.get("KdVsync", 0) > 0
            and census.get("KdVsCtl", 0) > 0
            and not hw),
        "latest_visibility_true": latest_visible,
        "apphang_explorer_dwm": _apphang_count(guest_events_text),
        "proposed_6c_records": sum(
            census.get(t, 0) for t in ("CursorSet", "GammaSet", "ModeTok")),
        "kdstop_records": census.get("KdStopP", 0),
    }


def _gate6_verdict(
    step: str,
    events: List[Dict[str, object]],
    census: Dict[str, int],
    guest_events_text: Optional[str],
    panel_observed_minutes: Optional[float],
) -> Dict[str, object]:
    """Gate-6 stage verdicts. WARN here reads as INCONCLUSIVE
    (missing evidence, no recorded failure); FAIL is a recorded
    wrong-source/contrary signal. PASS legs are in the runbook §6.
    """
    sub = _stage6_sub_evidence(events, census, guest_events_text)
    reasons: List[str] = []
    failed = False
    legs: List[Tuple[str, bool]] = []

    apphang = sub["apphang_explorer_dwm"]
    if apphang is None:
        legs.append(("guest-events input absent (AppHang unknown)", False))
    elif apphang > 0:
        failed = True
        reasons.append(
            f"explorer/DWM AppHang count={apphang} in guest events")
        legs.append(("zero explorer/DWM AppHang", False))
    else:
        legs.append(("zero explorer/DWM AppHang", True))

    def panel_leg(minutes_needed: float) -> None:
        if panel_observed_minutes is None:
            legs.append((f"panel observation >= {minutes_needed:g} min "
                         "attested", False))
        else:
            legs.append((f"panel observation >= {minutes_needed:g} min "
                         "attested", panel_observed_minutes >= minutes_needed))

    if step == "6a":
        visible = sub["latest_visibility_true"]
        if visible is None:
            legs.append(("SetVisN visibility-true record", False))
        elif visible:
            legs.append(("SetVisN visibility-true record", True))
        else:
            failed = True
            reasons.append(
                "latest SetVisN visibility is FALSE and no scanout "
                "visible-true evidence (static scanout never lit)")
            legs.append(("SetVisN visibility-true record", False))
        panel_leg(1.0)
    elif step == "6b":
        hw = sub["hw_vblank"]
        if sub["synthetic_vblank_only"]:
            failed = True
            reasons.append(
                "vblank is synthetic-only (KdVsync display-only "
                "timer, no HwVblank): hardware vblank required")
        legs.append(("HwVblank records >= 2 monotonic counter+ts",
                     hw["count"] >= 2 and hw["counter_monotonic"]
                     and hw["ts_monotonic"]))
        ft = sub["flip_tokens"]
        if ft["issued"] > 0 and ft["paired"] == 0:
            failed = True
            reasons.append(
                "flip tokens issued but never retired (DWM token "
                "wait shape): paired=0")
        legs.append(("FlipTok issued and paired retired >= 1",
                     ft["paired"] >= 1))
        legs.append(("ScanC progression (distinct scanlines >= 2)",
                     sub["scanline"]["distinct_scanlines"] >= 2))
        panel_leg(10.0)
    elif step == "6c":
        legs.append(("CursorSet/GammaSet/ModeTok records (proposed; "
                     "no KMD emitter today)",
                     sub["proposed_6c_records"] > 0))
        panel_leg(1.0)
    else:  # 6d
        legs.append(("KdStopP lifecycle records present",
                     sub["kdstop_records"] > 0))
        panel_leg(1.0)

    for name, ok in legs:
        reasons.append(f"{'PASS' if ok else 'MISSING'}: {name}")
    if failed:
        verdict = "FAIL"
    elif all(ok for _, ok in legs):
        verdict = "PASS"
    else:
        verdict = "WARN"
    return {"step": step, "verdict": verdict, "reasons": reasons,
            "stage6_sub_evidence": sub}


def _gate5b_verdict(
    events: List[Dict[str, object]], census: Dict[str, int],
    g5_summary: Optional[Dict[str, object]] = None,
) -> Dict[str, object]:
    """Proposed 5b (EVO modeset): gate-5 checks plus 5a-first."""
    result = _gate5_verdict(events, census, g5_summary)
    result = dict(result)
    result["step"] = "5b"
    sub = result["training_sub_evidence"]  # type: ignore[assignment]
    reasons = list(result["reasons"])  # type: ignore[attr-defined]
    if not sub["present"]:  # type: ignore[index]
        reasons.append("no training sub-evidence in dump: 5b requires "
                       "5a (RM-only training) evidence first")
    reasons.append("5b is capped at WARN: EVO modeset is proposed "
                   "staging with no KMD executor/selector yet")
    result["reasons"] = reasons
    return result


def decode_gate_evidence(
    klog_text: str,
    kdlog_text: Optional[str] = None,
    host_journal_text: Optional[str] = None,
    gate_first: Optional[str] = None,
    kick_first: Optional[str] = None,
    lock_first: Optional[str] = None,
    expect: Optional[str] = None,
    root: Optional[Path] = None,
    preflight_json_text: Optional[str] = None,
    qemu_img_check_texts: Optional[List[str]] = None,
    stability_attestation_present: bool = False,
    selector_audit_json_text: Optional[str] = None,
    g5_journal_bytes: Optional[bytes] = None,
    guest_events_text: Optional[str] = None,
    panel_observed_minutes: Optional[float] = None,
) -> Dict[str, object]:
    """Build the ladder verdict report from raw input texts."""
    evo_report = analyze_evo_klog.analyze_evo_klog(klog_text, root=root)
    events, _unparsed = analyze_evo_klog.parse_records(klog_text)
    census = {
        str(t["tag"]): int(t["count"])  # type: ignore[attr-defined]
        for t in evo_report["census"]["tags"]  # type: ignore[index]
    }
    selected = evo_report["selected_gate"]  # type: ignore[assignment]
    selected = int(selected) if selected is not None else None

    if expect is None:
        if selected == 5:
            expect = "4a"
        elif selected == 4:
            expect = "4a"  # reported as FAIL with the legacy-path reason
        elif selected in (1, 2, 3):
            expect = str(selected)
        else:
            expect = "1"

    hard_stops: List[str] = []
    health = None
    if kdlog_text is not None:
        health = analyze_vm_run.analyze_kdlog(kdlog_text)
        if int(health["bugcheck_count"]) > 0:  # type: ignore[attr-defined]
            code = health["bugcheck"]["code"] if health["bugcheck"] else None  # type: ignore[index]
            hard_stops.append(f"bugcheck in kdlog (code={code})")
        if int(health["transport_drop_count"]) > 0:  # type: ignore[attr-defined]
            hard_stops.append("kd transport drop in kdlog")
    if host_journal_text is not None:
        for lineno, line in enumerate(host_journal_text.splitlines(), 1):
            if HOST_ERROR_RE.search(line):
                hard_stops.append(f"host journal line {lineno}: {line.strip()}")
    if preflight_json_text is not None:
        hard_stops.extend(_preflight_hard_stops(preflight_json_text))
    if selector_audit_json_text is not None:
        hard_stops.extend(
            _selector_audit_hard_stops(selector_audit_json_text))
    qemu_summaries: List[Dict[str, object]] = []
    if qemu_img_check_texts:
        qemu_stops, qemu_summaries = _qemu_img_verdicts(qemu_img_check_texts)
        hard_stops.extend(qemu_stops)
    if lock_first == "B":
        hard_stops.append("kick lock file reads 'B' (busy): a previous "
                          "kick did not finish")
    g5_summary = g5_journal.summarize(klog_text, g5_journal_bytes)
    hang = _hang_signature(events, census)
    if hang["signature"]:
        hard_stops.append(
            f"hang signature: {hang['max_identical_tag']} repeated "
            f"{hang['max_identical_run']}x with pending work, no "
            "control-interrupt enable, vsync, or DMA completion")

    if gate_first is not None and selected is not None:
        # ASCII digits only: str.isdigit() also accepts Unicode digits
        # (e.g. '²') that int() rejects -- never crash on hostile input.
        if gate_first.isascii() and gate_first.isdigit():
            digit = int(gate_first)
            if digit != selected:
                hard_stops.append(
                    f"gate file digit {digit} != klog EvoGate a={selected}")
        else:
            hard_stops.append(
                f"gate file unreadable token {gate_first!r} (fail closed)")

    extra: List[str] = []
    if selected == 4 and expect == "4a":
        result = _gate4a_verdict(events, 4)
    elif expect in ("1", "2"):
        result = _gate1_2_verdict(evo_report, expect)
    elif expect == "3":
        result = _gate3_verdict(events, kick_first, lock_first)
    elif expect == "4a":
        result = _gate4a_verdict(events, selected)
    elif expect == "5a":
        result = _gate5a_verdict(events, census, g5_summary)
    elif expect == "5b":
        result = _gate5b_verdict(events, census, g5_summary)
    elif expect in ("6a", "6b", "6c", "6d"):
        result = _gate6_verdict(
            expect, events, census, guest_events_text,
            panel_observed_minutes)
    else:
        result = _gate5_verdict(events, census, g5_summary)

    verdict = str(result["verdict"])
    overall = verdict
    if hard_stops:
        overall = "FAIL"
        extra = hard_stops + [f"step {expect} verdict was {verdict} "
                              "before hard stops were applied"]
        result = dict(result)
        result["reasons"] = list(result["reasons"]) + hard_stops  # type: ignore[attr-defined]

    return {
        "expect": expect,
        "selected_gate": selected,
        "ambiguous_gate": bool(evo_report["ambiguous_gate"]),
        "overall": overall,
        "result": result,
        "hard_stops": hard_stops,
        "hang_signature": hang,
        "evo_gates_1_3": evo_report["gates"],
        "truncated": bool(evo_report["truncated"]),
        "unparsed_count": len(evo_report["unparsed"]),  # type: ignore[arg-type]
        "census": census,
        "g5_journal": g5_summary,
        "guest_events_present": guest_events_text is not None,
        "panel_observed_minutes": panel_observed_minutes,
        "kdlog_health": (
            {k: health[k] for k in ("bugcheck_count", "tdr_detected",
                                    "transport_drop_count",
                                    "kd_refresh_count")}
            if health is not None else None
        ),
        "gate_file_first_byte": gate_first,
        "kick_file_first_byte": kick_first,
        "lock_file_first_byte": lock_first,
        "preflight_artifact_present": preflight_json_text is not None,
        "selector_audit_artifact_present":
            selector_audit_json_text is not None,
        "qemu_img_checks": qemu_summaries,
        "stability_attestation": (
            "recorded-not-judged" if stability_attestation_present
            else "absent"),
        "not_verified": [
            "monitor pixel delivery is never proven by a klog dump",
            "no [VM] or [H] claim follows from this offline verdict alone",
            "host stability attestation, if present, is "
            "recorded-not-judged (user-attested, runbook §2.1a)",
        ],
    }


def render_markdown(report: Dict[str, object]) -> str:
    result = report["result"]  # type: ignore[assignment]
    lines = [
        "# Gate Escalation Evidence Verdict",
        "",
        "Generated by `tools/vmrun/gate_escalation.py`. Evidence tag: "
        "`[A]` static decoding of copied-out log text. This report "
        "states what the artifacts show; it runs no VM and proves no "
        "pixels. See `docs/GATE_ESCALATION_RUNBOOK.md`.",
        "",
        f"- Expected step: `{report['expect']}` "
        f"(klog EvoGate a=`{report['selected_gate']}`)",
        f"- Overall verdict: **{report['overall']}**",
        f"- Step verdict: {result['verdict']}",
        f"- Hard stops: {report['hard_stops'] or 'none'}",
        f"- Hang signature: {report['hang_signature']}",
        f"- Gate/kick/lock first bytes: {report['gate_file_first_byte']!r}/"
        f"{report['kick_file_first_byte']!r}/{report['lock_file_first_byte']!r}",
        f"- Preflight artifact present: {report['preflight_artifact_present']}",
        f"- qemu-img checks: {report['qemu_img_checks']}",
        f"- Stability attestation: {report['stability_attestation']}",
        "",
        "## Reasons",
        "",
    ]
    g5 = report.get("g5_journal") or {}
    if g5.get("text", {}).get("records") or g5.get("binary") is not None:  # type: ignore[attr-defined]
        lines.insert(len(lines) - 2, f"- G5 journal: hung_step={g5.get('hung_step_id')} "
                         f"(source {g5.get('hung_source')}), "
                         f"sealed={g5.get('sealed_status')}")
    for reason in result["reasons"]:  # type: ignore[attr-defined]
        lines.append(f"- {reason}")
    lines += ["", "## Not verified", ""]
    for item in report["not_verified"]:  # type: ignore[attr-defined]
        lines.append(f"- {item}")
    return "\n".join(lines) + "\n"


def _read_text(path_str: str) -> str:
    return Path(path_str).read_text(encoding="utf-8-sig", errors="replace")


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Offline gate-escalation evidence decoder/verdict.")
    parser.add_argument("--klog", default=None,
                        help="klog dump path (default: positional or stdin)")
    parser.add_argument("klog_positional", nargs="?", default=None,
                        help="klog dump path (alternative to --klog)")
    parser.add_argument("--kdlog", default=None, help="kd/WinDbg log path")
    parser.add_argument("--host-journal", default=None,
                        help="host journalctl -k excerpt path")
    parser.add_argument("--gate-file", default=None,
                        help="copy of guest nvwin_evo_gate.txt")
    parser.add_argument("--kick-file", default=None,
                        help="copy of guest nvwin_evo_kick_ok.txt")
    parser.add_argument("--lock-file", default=None,
                        help="copy of guest nvwin_evo_lock.txt")
    parser.add_argument("--preflight-json", default=None,
                        help="captured host_safety_report --json artifact")
    parser.add_argument("--qemu-img-check", action="append", default=None,
                        help="captured qemu-img check --output=json "
                             "artifact (repeatable, one per disk)")
    parser.add_argument("--stability-attestation", default=None,
                        help="recorded user stability confirmation file "
                             "(presence recorded, content not judged)")
    parser.add_argument("--selector-audit-json", default=None,
                        help="captured selector_audit --json artifact")
    parser.add_argument("--g5-journal", default=None,
                        help="binary nvwin_g5_journal.bin dump path")
    parser.add_argument("--guest-events", default=None,
                        help="guest event-log excerpt (AppHang counts)")
    parser.add_argument("--panel-observed-minutes", type=float,
                        default=None,
                        help="operator-attested panel observation "
                             "minutes (recorded-not-judged)")
    parser.add_argument("--expect", default=None,
                        choices=["1", "2", "3", "4a", "5", "5a", "5b",
                                 "6a", "6b", "6c", "6d"],
                        help="ladder step (default: infer from EvoGate)")
    parser.add_argument("--json", action="store_true",
                        help="print JSON report")
    parser.add_argument("--strict", action="store_true",
                        help="exit 1 unless overall verdict is PASS")
    args = parser.parse_args(argv)

    klog_path = args.klog or args.klog_positional
    try:
        if klog_path:
            klog_text = _read_text(klog_path)
        else:
            klog_text = sys.stdin.buffer.read().decode(
                "utf-8", errors="replace")
        kdlog_text = _read_text(args.kdlog) if args.kdlog else None
        journal_text = (_read_text(args.host_journal)
                        if args.host_journal else None)
        preflight_text = (_read_text(args.preflight_json)
                          if args.preflight_json else None)
        selector_text = (_read_text(args.selector_audit_json)
                         if args.selector_audit_json else None)
        guest_events = (_read_text(args.guest_events)
                        if args.guest_events else None)
        qemu_texts = ([_read_text(p) for p in args.qemu_img_check]
                      if args.qemu_img_check else None)
        attestation_present = False
        if args.stability_attestation:
            attestation_present = bool(
                Path(args.stability_attestation)
                .read_bytes().strip())
        report = decode_gate_evidence(
            klog_text,
            kdlog_text=kdlog_text,
            host_journal_text=journal_text,
            gate_first=_first_byte(args.gate_file),
            kick_first=_first_byte(args.kick_file),
            lock_first=_first_byte(args.lock_file),
            expect=args.expect,
            root=REPO_ROOT,
            preflight_json_text=preflight_text,
            qemu_img_check_texts=qemu_texts,
            stability_attestation_present=attestation_present,
            selector_audit_json_text=selector_text,
            g5_journal_bytes=(Path(args.g5_journal).read_bytes()
                              if args.g5_journal else None),
            guest_events_text=guest_events,
            panel_observed_minutes=args.panel_observed_minutes,
        )
    except (OSError, _InputError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2

    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print(render_markdown(report))
    if args.strict and report["overall"] != "PASS":
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
