#!/usr/bin/env python3
"""Evo scanout-gate analyzer for nvdriver kernel klog dumps.

Inputs (one file, positional argument; ``-`` or omitted reads stdin):

- an ``nvwin_evo_klog.txt`` per-gate flush (see
  ``kernel-wddm/src/klog.rs::flush_to_evo_file``), or
- a klog ring dump read oldest-to-newest (``IOCTL_NV_ADMIN_READ_KLOG``).

Line formats come from ``kernel-wddm/src/klog.rs`` and are parsed by
the single source of truth, ``tools/klog_summary.py`` (reused here via
``tools/analyze_vm_run.py`` helpers, not duplicated):

- ``record``: ``<tag> a=0x<8 hex> b=0x<8 hex> c=0x<8 hex> d=0x<8 hex>``
- ``record_u64x2``: ``<tag> x=0x<16 hex> y=0x<16 hex>``
- ``record_str``: ``<tag> <printable text>``

Gate records (``kernel-wddm/src/gsp_session/ampere.rs``, read-only
reference): ``EvoGate a=gate b=windowPresentMask c=numHeads
d=numDispChannels`` is logged first; gate 1 adds ``EvoClasses``
(diagnostic only), ``EvoRoot``, ``EvoCaps``; gate 2 adds ``EvoAlloc``
stages 1/2/3 (Core PB / alloc / PUT-GET), ``0x20|inst``/``0x30|inst``/
``0x40|inst`` (Window PB / alloc / PUT-GET) and ``EvoWinDg`` failure
diagnostics; gate 3 evidence is whatever kick/consumed records a
future build emits (proposed ``EvoKick``/``EvoNotify`` tags).

The report groups events by gate and emits, per gate 1-3 (plus the
selected gate when it is outside 1-3):

- a verdict: ``PASS`` / ``FAIL(reason)`` / ``NOT-RUN`` /
  ``INCONCLUSIVE`` (truncated log, missing required records without a
  recorded failure, ambiguous duplicated ``EvoGate``);
- the first failing ``NV_STATUS`` in log order, named from the
  ``NvStatus`` table in ``src/common/abi/src/lib.rs`` when present
  (the ``0xe0000000`` helper-failure sentinel decodes through its
  companion field);
- notifier / PUT / GET values from the stage-3/``0x40|inst`` records;
- kick-to-consumed timing when both lines carry an explicit
  ``t=``/``ms=``/``us=`` token (the klog record format itself has no
  timestamps — otherwise the line distance is reported and timing is
  stated as not derivable);
- an explicit ``not_verified`` list (this log never proves, e.g.,
  monitor output).

Output is Markdown by default (``--markdown``) or structured JSON
(``--json``). Exit 0 on successful analysis (a FAIL verdict is data,
not tool failure), 2 on unreadable input. Standard library only.
Evidence tag for statements derived from log text: ``[A]``.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional

sys.path.insert(0, str(Path(__file__).resolve().parent))

import klog_summary  # noqa: E402
from analyze_vm_run import _read_text, analyze_klog  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parent.parent

SENTINEL = 0xE000_0000
DMA_FAIL_SENTINEL = 0xDEAD

EVO_TAGS = {"EvoGate", "EvoClasses", "EvoRoot", "EvoCaps", "EvoAlloc", "EvoWinDg"}

FIELD_RE = re.compile(r"\b([a-dxy])=0x([0-9a-fA-F]+)")
TIME_TOKEN_RE = re.compile(r"\b(ms|us|t)=(0x[0-9a-fA-F]+|\d+)")
NVSTATUS_CONST_RE = re.compile(r"pub const (\w+): Self = Self\((0x[0-9a-fA-F_]+|\d+)\)")

COMMON_NOT_VERIFIED = [
    "monitor output observed (klog contains no pixel evidence)",
    "wall-clock duration beyond explicit t/ms/us tokens (klog records carry no timestamps)",
]


def load_status_names(root: Optional[Path] = None) -> Dict[int, str]:
    """NV_STATUS value -> display name, parsed from the abi source table."""
    scan_root = Path(root) if root is not None else REPO_ROOT
    path = scan_root / "src" / "common" / "abi" / "src" / "lib.rs"
    names: Dict[int, str] = {0: "NV_ERR_OK"}
    try:
        text = path.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return names
    in_nvstatus = False
    for line in text.splitlines():
        if "pub struct NvStatus" in line:
            in_nvstatus = True
        elif in_nvstatus and line.startswith("impl NtStatus"):
            break
        if not in_nvstatus:
            continue
        match = NVSTATUS_CONST_RE.search(line)
        if match and match.group(1) != "OK":
            value = int(match.group(2).replace("_", ""), 0)
            names[value] = f"NV_ERR_{match.group(1)}"
    return names


def parse_records(text: str) -> tuple:
    """Parse dump text into (events, unparsed) reusing klog_summary."""
    events: List[Dict[str, object]] = []
    unparsed: List[Dict[str, object]] = []
    for lineno, line in enumerate(text.splitlines(), start=1):
        if not line.strip():
            continue
        parsed = klog_summary.parse_klog_line(line)
        if parsed is None:
            unparsed.append({"line": lineno, "text": line.strip()})
            continue
        tag = str(parsed["tag"])
        kind = str(parsed["kind"])
        rest = line.split(None, 1)[1] if len(line.split(None, 1)) > 1 else ""
        fields: Dict[str, int] = {}
        if kind in ("record", "record_u64x2"):
            for key, digits in FIELD_RE.findall(rest):
                fields[key] = int(digits, 16)
        events.append(
            {
                "line": lineno,
                "tag": tag,
                "kind": kind,
                "fields": fields,
                "text": rest.strip(),
            }
        )
    return events, unparsed


def _decode_status(
    value: Optional[int], companion: Optional[int], names: Dict[int, str]
) -> Optional[Dict[str, object]]:
    """Decode an NV_STATUS field, resolving the 0xe0000000 sentinel."""
    if value is None:
        return None
    sentinel = value == SENTINEL
    effective = companion if sentinel and companion is not None else value
    return {
        "value": effective,
        "name": names.get(effective, "NV_ERR_UNKNOWN") if effective is not None else None,
        "sentinel": sentinel,
        "raw": value,
    }


def _status_events(
    events: List[Dict[str, object]], names: Dict[int, str]
) -> List[Dict[str, object]]:
    """Ordered (tag, line, decoded status) for status-bearing records."""
    found: List[Dict[str, object]] = []
    for event in events:
        tag = str(event["tag"])
        fields: Dict[str, int] = event["fields"]  # type: ignore[assignment]
        decoded = None
        if tag in ("EvoClasses", "EvoRoot", "EvoCaps"):
            decoded = _decode_status(fields.get("a"), fields.get("b"), names)
        elif tag == "EvoAlloc":
            stage = fields.get("a")
            if stage is not None and (
                stage in (1, 2) or (stage & ~0xF) in (0x20, 0x30)
            ):
                # Stages 1/2 (Core) and 0x20|i/0x30|i (Window): b is the
                # status (0x30 retries decode through d on the sentinel).
                companion = fields.get("d") if (stage & ~0xF) == 0x30 else fields.get("b")
                if stage == 0x1 and fields.get("b") == DMA_FAIL_SENTINEL:
                    decoded = {
                        "value": None,
                        "name": "DMA_ALLOC_FAILED",
                        "sentinel": False,
                        "raw": DMA_FAIL_SENTINEL,
                    }
                else:
                    decoded = _decode_status(fields.get("b"), companion, names)
        if decoded is not None and decoded["value"] not in (0, None) or (
            decoded is not None and decoded.get("name") == "DMA_ALLOC_FAILED"
        ):
            found.append(
                {"tag": tag, "line": event["line"], "status": decoded}
            )
    return found


def _last(events: List[Dict[str, object]], tag: str) -> Optional[Dict[str, object]]:
    matches = [e for e in events if e["tag"] == tag]
    return matches[-1] if matches else None


def _stage_events(events: List[Dict[str, object]], stage: int) -> List[Dict[str, object]]:
    return [
        e
        for e in events
        if e["tag"] == "EvoAlloc" and e["fields"].get("a") == stage  # type: ignore[attr-defined]
    ]


def _stage_status(
    records: List[Dict[str, object]], names: Dict[int, str], companion_key: str = "b"
) -> Optional[Dict[str, object]]:
    """Final decoded status for a stage (last record wins; retries noted)."""
    if not records:
        return None
    last: Dict[str, int] = records[-1]["fields"]  # type: ignore[assignment]
    if last.get("b") == DMA_FAIL_SENTINEL:
        return {"value": None, "name": "DMA_ALLOC_FAILED", "sentinel": False, "raw": DMA_FAIL_SENTINEL}
    return _decode_status(last.get("b"), last.get(companion_key), names)


def _time_token(text_value: str) -> Optional[tuple]:
    match = TIME_TOKEN_RE.search(text_value)
    if not match:
        return None
    raw = match.group(2)
    return match.group(1), int(raw, 16) if raw.lower().startswith("0x") else int(raw)


def _gate1_verdict(
    events: List[Dict[str, object]], names: Dict[int, str]
) -> tuple:
    """(verdict, reasons, not_verified extras) for gate 1 evidence."""
    reasons: List[str] = []
    root = _last(events, "EvoRoot")
    caps = _last(events, "EvoCaps")
    root_status = (
        _decode_status(root["fields"].get("a"), root["fields"].get("b"), names)  # type: ignore[attr-defined]
        if root
        else None
    )
    caps_status = (
        _decode_status(caps["fields"].get("a"), caps["fields"].get("b"), names)  # type: ignore[attr-defined]
        if caps
        else None
    )
    if root_status is not None and root_status["value"] not in (0, None):
        reasons.append(
            f"EvoRoot failed: {root_status['name']} "
            f"(0x{int(root_status['value']):x}) at line {root['line']}"
        )
        return "FAIL", reasons, []
    if caps_status is not None and caps_status["value"] not in (0, None):
        reasons.append(
            f"EvoCaps failed: {caps_status['name']} "
            f"(0x{int(caps_status['value']):x}) at line {caps['line']}"
        )
        return "FAIL", reasons, []
    if root is None or caps is None:
        missing = "EvoRoot" if root is None else "EvoCaps"
        reasons.append(f"required {missing} record missing (log may be truncated)")
        return "INCONCLUSIVE", reasons, []
    return "PASS", reasons, []


def _gate2_verdict(
    events: List[Dict[str, object]], names: Dict[int, str]
) -> tuple:
    """(verdict, reasons, put_get evidence) for gate 2 evidence."""
    reasons: List[str] = []
    put_get: Dict[str, object] = {}
    # Core stages 1 (PB), 2 (alloc, retried), 3 (PUT/GET).
    core_final: Dict[str, Optional[Dict[str, object]]] = {}
    for stage, label in ((1, "Core PB registration"), (2, "Core channel alloc")):
        records = _stage_events(events, stage)
        core_final[label] = _stage_status(records, names)
        if records and core_final[label] is not None and core_final[label]["value"] not in (0, None):  # type: ignore[index]
            st = core_final[label]
            reasons.append(
                f"{label} failed: {st['name']} (0x{int(st['value']):x})"
                if st["value"] is not None
                else f"{label} failed: DMA allocation returned no buffer (0xdead sentinel)"
            )
    stage3 = _stage_events(events, 3)
    if stage3:
        fields3: Dict[str, int] = stage3[-1]["fields"]  # type: ignore[assignment]
        put_get["core_put"] = fields3.get("b")
        put_get["core_get"] = fields3.get("c")
    # Window stages: any instance with a successful 0x30 and its 0x40 page.
    win_dg = [e for e in events if e["tag"] == "EvoWinDg"]
    window_ok = False
    window_put_get: Dict[str, object] = {}
    for event in events:
        if event["tag"] != "EvoAlloc":
            continue
        stage = event["fields"].get("a")  # type: ignore[attr-defined]
        if stage is not None and (stage & ~0xF) == 0x40:
            inst = stage & 0xF
            if _stage_events(events, 0x30 | inst):
                final = _stage_status(_stage_events(events, 0x30 | inst), names, "d")
                if final is not None and final["value"] == 0:
                    window_ok = True
                    fields: Dict[str, int] = event["fields"]  # type: ignore[assignment]
                    window_put_get = {
                        "window_instance": inst,
                        "window_put": fields.get("b"),
                        "window_get": fields.get("c"),
                    }
    put_get.update(window_put_get)
    if win_dg and not window_ok:
        inst = win_dg[-1]["fields"].get("a")  # type: ignore[attr-defined]
        reasons.append(
            f"Window alloc failed for instance {inst} (EvoWinDg diagnostics present, no later success)"
        )
    if reasons:
        return "FAIL", reasons, put_get
    missing = []
    if not _stage_events(events, 1):
        missing.append("EvoAlloc stage 1 (Core PB)")
    if not _stage_events(events, 2):
        missing.append("EvoAlloc stage 2 (Core alloc)")
    if not stage3:
        missing.append("EvoAlloc stage 3 (Core PUT/GET)")
    if not window_ok:
        missing.append("successful Window alloc stage 0x30|inst with 0x40|inst PUT/GET")
    if missing:
        return "INCONCLUSIVE", [f"required evidence missing: {', '.join(missing)}"], put_get
    return "PASS", [], put_get


def _gate3_evidence(events: List[Dict[str, object]]) -> Dict[str, object]:
    """Kick/consumed evidence and timing for gate 3 (generic heuristic)."""

    def is_kick(event: Dict[str, object]) -> bool:
        tag = str(event["tag"]).lower()
        text = str(event["text"]).lower()
        return "kick" in tag or "kick" in text

    def is_consumed(event: Dict[str, object]) -> bool:
        tag = str(event["tag"]).lower()
        text = str(event["text"]).lower()
        return (
            "consum" in tag
            or "consumed" in text
            or ("notify" in tag and "finish" in text)
        )

    kicks = [e for e in events if is_kick(e)]
    consumed = [e for e in events if is_consumed(e)]
    timing: Dict[str, object] = {"kick_lines": [e["line"] for e in kicks],
                                 "consumed_lines": [e["line"] for e in consumed],
                                 "delta": None, "unit": None, "line_distance": None}
    if kicks and consumed:
        timing["line_distance"] = int(consumed[0]["line"]) - int(kicks[0]["line"])
        kick_tok = _time_token(str(kicks[0]["text"]))
        cons_tok = _time_token(str(consumed[0]["text"]))
        if kick_tok and cons_tok and kick_tok[0] == cons_tok[0]:
            timing["delta"] = cons_tok[1] - kick_tok[1]
            timing["unit"] = kick_tok[0]
    return {"kick": bool(kicks), "consumed": bool(consumed), "timing": timing}


def analyze_evo_klog(
    text: str, root: Optional[Path] = None
) -> Dict[str, object]:
    """Build the Evo gate report from one klog dump text."""
    names = load_status_names(root)
    events, unparsed = parse_records(text)
    census = analyze_klog(text)
    lines = text.splitlines()
    last_nonblank = None
    for lineno, line in enumerate(lines, start=1):
        if line.strip():
            last_nonblank = lineno
    def looks_partial_record(event: Dict[str, object]) -> bool:
        # A tail cut mid-record parses as record_str in klog_summary
        # (any printable rest), so recognize partial a=/b=... text.
        if event["kind"] != "record_str":
            return False
        rest = str(event["text"]).strip()
        return bool(
            re.match(
                r"^[a-d]=0x[0-9a-fA-F]{0,16}"
                r"(\s+[a-d]=0x[0-9a-fA-F]{0,16}){0,3}$",
                rest,
            )
            or re.match(
                r"^[xy]=0x[0-9a-fA-F]{0,16}(\s+[xy]=0x[0-9a-fA-F]{0,16})?$",
                rest,
            )
        )

    truncated = bool(
        last_nonblank is not None
        and (
            any(u["line"] == last_nonblank for u in unparsed)
            or (
                events
                and int(events[-1]["line"]) == last_nonblank
                and looks_partial_record(events[-1])
            )
        )
    )
    garbled_evo = [u for u in unparsed if "Evo" in str(u["text"])]

    gate_records = [e for e in events if e["tag"] == "EvoGate"]
    gate_values = [e["fields"].get("a") for e in gate_records if "a" in e["fields"]]  # type: ignore[attr-defined]
    ambiguous = len(set(gate_values)) > 1
    selected = gate_values[0] if gate_values and not ambiguous else None

    evo_events = [
        e for e in events if str(e["tag"]).startswith("Evo")
    ]
    failures = _status_events(events, names)
    first_failing = failures[0] if failures else None

    gates: Dict[str, object] = {}
    for gate_no in (1, 2, 3):
        entry: Dict[str, object] = {
            "verdict": "NOT-RUN",
            "reasons": [],
            "first_failing_status": first_failing,
            "notifier": {},
            "timing": None,
            "not_verified": list(COMMON_NOT_VERIFIED),
        }
        if selected is not None and gate_no == selected:
            if gate_no == 1:
                verdict, reasons, _ = _gate1_verdict(events, names)
                entry["verdict"] = verdict
                entry["reasons"] = reasons
                classes = _last(events, "EvoClasses")
                if classes is not None:
                    cst = _decode_status(
                        classes["fields"].get("a"), classes["fields"].get("b"), names  # type: ignore[attr-defined]
                    )
                    if cst is not None and cst["value"] not in (0, None):
                        entry["not_verified"].append(
                            "display class list obtained (EvoClasses failed; diagnostic only)"
                        )
            elif gate_no == 2:
                g1_verdict, g1_reasons, _ = _gate1_verdict(events, names)
                verdict, reasons, put_get = _gate2_verdict(events, names)
                entry["notifier"] = put_get
                if verdict == "PASS" and g1_verdict == "FAIL":
                    entry["verdict"] = "FAIL"
                    entry["reasons"] = g1_reasons
                elif verdict == "PASS" and g1_verdict == "INCONCLUSIVE":
                    entry["verdict"] = "INCONCLUSIVE"
                    entry["reasons"] = g1_reasons
                else:
                    entry["verdict"] = verdict
                    entry["reasons"] = reasons
            else:  # gate >= 3
                evidence = _gate3_evidence(events)
                entry["timing"] = evidence["timing"]
                if evidence["kick"] and evidence["consumed"]:
                    entry["verdict"] = "PASS"
                elif evidence["kick"]:
                    entry["verdict"] = "INCONCLUSIVE"
                    entry["reasons"] = [
                        "kick recorded but no consumed/notifier evidence "
                        "(timeout vs truncated log cannot be distinguished)"
                    ]
                else:
                    entry["verdict"] = "INCONCLUSIVE"
                    entry["reasons"] = [
                        "no kick/consumed evidence for gate >= 3 in this log"
                    ]
                entry["not_verified"].append(
                    "notifier FINISHED semantics beyond the consumed record"
                )
        elif selected is not None and gate_no < selected and gate_no <= 2:
            # Earlier gates are also evidenced by a later gate's log
            # (gate 2/3 runs re-record gate 1 records).
            if gate_no == 1:
                verdict, reasons, _ = _gate1_verdict(events, names)
                entry["verdict"] = verdict
                entry["reasons"] = reasons
            elif gate_no == 2:
                verdict, reasons, put_get = _gate2_verdict(events, names)
                entry["verdict"] = verdict
                entry["reasons"] = reasons
                entry["notifier"] = put_get
        gates[str(gate_no)] = entry

    # Scope the first failing status per gate (the top-level field
    # keeps the overall first failure in log order).
    scoped_tags = {
        1: {"EvoClasses", "EvoRoot", "EvoCaps"},
        2: {"EvoAlloc"},
        3: set(),
    }
    for gate_no, tags in scoped_tags.items():
        scoped = next((f for f in failures if f["tag"] in tags), None)
        gates[str(gate_no)]["first_failing_status"] = scoped  # type: ignore[index]
    classes_event = _last(events, "EvoClasses")
    if classes_event is not None:
        cst = _decode_status(
            classes_event["fields"].get("a"),  # type: ignore[attr-defined]
            classes_event["fields"].get("b"),  # type: ignore[attr-defined]
            names,
        )
        if cst is not None and cst["value"] not in (0, None):
            gates["1"]["not_verified"].append(  # type: ignore[index]
                "display class list obtained (EvoClasses failed; diagnostic only)"
            )

    if ambiguous:
        for entry in gates.values():  # type: ignore[union-attr]
            if entry["verdict"] != "NOT-RUN":  # type: ignore[index]
                entry["verdict"] = "INCONCLUSIVE"  # type: ignore[index]
                entry["reasons"] = list(entry["reasons"]) + [  # type: ignore[index]
                    f"ambiguous duplicated EvoGate records with differing gate values {sorted(set(gate_values))}"
                ]

    selected_entry = gates.get(str(selected)) if selected is not None else None
    ok = not (
        ambiguous
        or (selected_entry is not None and selected_entry["verdict"] == "FAIL")  # type: ignore[index]
    )
    return {
        "ok": ok,
        "selected_gate": selected,
        "ambiguous_gate": ambiguous,
        "truncated": truncated,
        "unparsed": unparsed,
        "garbled_evo_lines": garbled_evo,
        "events": evo_events,
        "first_failing_status": first_failing,
        "gates": gates,
        "census": census,
    }


def _fmt_status(failure: Optional[Dict[str, object]]) -> str:
    if not failure:
        return "none"
    status = failure["status"]  # type: ignore[assignment]
    value = status.get("value")
    rendered = f"0x{int(value):x} ({status.get('name')})" if value is not None else str(status.get("name"))
    if status.get("sentinel"):
        rendered += " via 0xe0000000 sentinel"
    return f"{rendered} at {failure['tag']} line {failure['line']}"


def render_markdown(report: Dict[str, object]) -> str:
    lines = [
        "# Evo Scanout Gate Analysis",
        "",
        "Generated by `tools/analyze_evo_klog.py`. Evidence: `[A]` static "
        "extraction from klog dump text. Verdicts describe only what the "
        "log records; hardware outcomes the log cannot prove are listed "
        "under NOT VERIFIED per gate.",
        "",
    ]
    lines.append(f"- Selected gate (EvoGate a=): {report['selected_gate']}")
    lines.append(f"- Ambiguous duplicated EvoGate: {report['ambiguous_gate']}")
    lines.append(f"- Truncated tail (last line unparsed): {report['truncated']}")
    lines.append(f"- Unparsed lines: {len(report['unparsed'])}")  # type: ignore[arg-type]
    lines.append(f"- First failing NV_STATUS overall: {_fmt_status(report['first_failing_status'])}")  # type: ignore[arg-type]
    lines.append("")
    lines.append("## Gates")
    lines.append("")
    for gate_no, entry in report["gates"].items():  # type: ignore[union-attr]
        verdict = entry["verdict"]  # type: ignore[index]
        lines.append(f"### Gate {gate_no}: {verdict}")
        lines.append("")
        for reason in entry["reasons"]:  # type: ignore[index]
            lines.append(f"- Reason: {reason}")
        lines.append(f"- First failing NV_STATUS: {_fmt_status(entry['first_failing_status'])}")  # type: ignore[index]
        notifier = entry["notifier"]  # type: ignore[index]
        if notifier:
            lines.append(
                "- NOTIFIER/PUT/GET: "
                + ", ".join(f"{k}={v}" for k, v in sorted(notifier.items()))  # type: ignore[union-attr]
            )
        timing = entry["timing"]  # type: ignore[index]
        if timing is not None:
            if timing.get("delta") is not None:  # type: ignore[attr-defined]
                lines.append(
                    f"- Kick->consumed timing: {timing['delta']} {timing['unit']} "
                    f"(kick lines {timing['kick_lines']}, consumed lines {timing['consumed_lines']})"
                )
            elif timing.get("line_distance") is not None:  # type: ignore[attr-defined]
                lines.append(
                    f"- Kick->consumed timing: not derivable from klog fields "
                    f"(no t/ms/us tokens); line distance {timing['line_distance']} lines "
                    f"(kick lines {timing['kick_lines']}, consumed lines {timing['consumed_lines']})"
                )
            else:
                lines.append("- Kick->consumed timing: no kick/consumed pair recorded")
        lines.append("- NOT VERIFIED:")
        for item in entry["not_verified"]:  # type: ignore[index]
            lines.append(f"  - {item}")
        lines.append("")
    if report["garbled_evo_lines"]:
        lines.append("## Garbled Evo Lines (unparsed)")
        lines.append("")
        for item in report["garbled_evo_lines"]:  # type: ignore[union-attr]
            lines.append(f"- line {item['line']}: `{item['text']}`")  # type: ignore[index]
        lines.append("")
    census = report["census"]
    lines.append("## klog Tag Census (reused from analyze_vm_run)")
    lines.append("")
    lines.append(
        f"Parsed {census['parsed_lines']}/{census['total_lines']} lines "
        f"(unparsed={census['unparsed_count']})."
    )
    lines.append("")
    lines.append("| Tag | Count | First | Last | Kinds |")
    lines.append("|---|---|---|---|---|")
    for entry in census["tags"]:  # type: ignore[index]
        kinds = ",".join(f"{k}:{v}" for k, v in sorted(entry["kinds"].items()))  # type: ignore[index]
        lines.append(
            f"| `{entry['tag']}` | {entry['count']} | {entry['first_line']} | "
            f"{entry['last_line']} | {kinds} |"
        )
    lines.append("")
    lines.append(
        "NOT VERIFIED by any klog dump: monitor output observed on "
        "physical hardware, pixel correctness, and wall-clock timing "
        "beyond explicit t/ms/us tokens."
    )
    lines.append("")
    return "\n".join(lines)


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Analyze an Evo scanout-gate klog dump (nvwin_evo_klog.txt or ring dump)."
    )
    parser.add_argument(
        "input", nargs="?", default="-",
        help="klog dump file to read (default: stdin; '-' also means stdin)",
    )
    parser.add_argument("--root", default=None,
                        help="tree for the NvStatus name table (default: repo root)")
    parser.add_argument("--json", action="store_true", help="print JSON report")
    parser.add_argument("--markdown", action="store_true",
                        help="print Markdown report (default output format)")
    args = parser.parse_args(argv)

    try:
        if args.input == "-":
            text = sys.stdin.buffer.read().decode("utf-8", errors="replace")
        else:
            text = _read_text(args.input)
    except OSError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2

    report = analyze_evo_klog(text, root=Path(args.root) if args.root else None)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print(render_markdown(report))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
