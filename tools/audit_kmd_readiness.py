#!/usr/bin/env python3
"""DDI-to-model implementation readiness matrix (stdlib only, read-only).

Cross-references three read-only sources:

- ``docs/PARITY_CHECKLIST.md`` — the 34 non-implemented DDI handlers
  (``trivial_noop`` / ``logging_or_partial`` / ``not_supported``) with
  P0/P1/P2 priorities and inventory ``file:line`` locations;
- ``tools/audit_model_wiring.py`` data — every pure model discovered
  under ``src/nvidia/src/`` (crate ``nv_win_core``) with its wiring
  status in ``kernel-wddm/src/``;
- ``kernel-wddm/src/dxgk.rs`` — the actual ``dxgk_ddi_*`` handler
  definitions (line numbers re-derived from source, never trusted
  from the checklist).

It also tracks six key partial DDIs that already have handler bodies
in ``dxgk.rs`` but still need their pure-model backing completed:
``QueryAdapterInfo``, ``Present``, ``SubmitCommand``,
``BuildPagingBuffer``, ``SetPowerState``, ``StopDevice``.

Each item is mapped to the exact pure model(s) that should back it
(``HANDLER_MODELS`` below; an empty list means no ``src/nvidia``
model covers that handler today) and classified strictly as:

- ``READY_TO_WIRE`` — the primary mapped model exists, has offline
  test evidence (``#[cfg(test)]`` code or a ``tests.rs`` companion),
  and its ``docs/*.md`` does not flag a pending WDK probe; only KMD
  glue in ``kernel-wddm/`` remains. (Unverified items the model
  deliberately keeps out of its encoding do not block wiring the
  verified subset; they are counted in the item's ``reason``.)
- ``NEEDS_WDK_PROBE`` — no mapped model exists, the primary model is
  missing on disk, has no offline test evidence, or its doc
  explicitly requires a WDK probe / header match (``WDK probe``,
  ``must be matched to ... WDK``, ``measure against ... WDK``) for
  the values the KMD glue must produce.
- ``NEEDS_HARDWARE_GATE`` — the handler inherently requires live
  GPU/EVO/interrupt verification (``[VM]``/``[H]``) to implement the
  KMD side correctly: interrupt routine, device reset,
  present-to-hardware-queue, and system-display enable/write
  (live scanout). See ``HARDWARE_GATED_HANDLERS``.

A checklist handler absent from ``HANDLER_MODELS`` is reported with
``unknown=true`` and empty models (classification
``NEEDS_WDK_PROBE``); the real-repo sanity test asserts this never
happens for the committed checklist.

Usage:
    python3 tools/audit_kmd_readiness.py [--root <dir>] [--json]
        [--markdown <path>] [--strict]

``--markdown <path>`` writes the Markdown matrix (repo-relative or
absolute) backing ``docs/KMD_WIRING_READINESS.md``. Output is
deterministic (checklist order, then key partials in fixed order).
Exit 0 always, except ``--strict`` exits 1 when any item is not
``READY_TO_WIRE`` or any handler is unknown. Evidence: ``[A]``
static cross-reference; ``READY_TO_WIRE`` is not ``[VM]``/``[H]``
runtime evidence.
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

import audit_model_wiring  # noqa: E402
from source_pin_registry import load_registry  # noqa: E402

CHECKLIST_REL = Path("docs/PARITY_CHECKLIST.md")
DXGK_REL = Path("kernel-wddm/src/dxgk.rs")
DXGK_LOGICAL_REL = DXGK_REL.as_posix()
CORE_SRC = Path("src/nvidia/src")

HANDLER_RE = re.compile(r"dxgk_ddi_[a-z0-9_]+")
DXGK_FN_RE = re.compile(r"\bfn\s+(dxgk_ddi_[a-z0-9_]+)\s*\(")
WDK_PROBE_RE = re.compile(
    r"(?i)(wdk\s+probe|must be matched to[^.\n]{0,40}wdk|"
    r"matched to the selected wdk|measure against[^.\n]{0,40}wdk|"
    r"needs?\s+(?:the\s+|a\s+)?wdk)"
)
UNVERIFIED_RE = re.compile(r"(?i)\bunverified\b")

# DDI handler suffix (after ``dxgk_ddi_``) -> backing pure model(s),
# primary first. Empty list: no src/nvidia model covers the handler
# (verified by module/symbol search at authoring time).
HANDLER_MODELS: Dict[str, List[str]] = {
    "query_child_relations": ["child_model", "edid", "mode_list"],
    "update_active_vid_pn_present_path": ["vidpn_model", "present_model"],
    "system_display_enable": ["vidpn_model", "scanout_plan", "evo_bringup"],
    "system_display_write": ["scanout_plan", "evo_bringup"],
    "query_connection_change": ["child_model"],
    "update_monitor_link_info": ["dp_link_model", "child_model"],
    "query_vid_pn_hw_capability": ["vidpn_model"],
    "recommend_vid_pn_topology": ["vidpn_model", "mode_list"],
    "set_target_gamma": [],
    "set_target_content_type": [],
    "set_target_adjusted_colorimetry": [],
    "display_detect_control": ["child_model", "dp_link_model"],
    "set_palette": [],
    "set_pointer_position": [],
    "set_pointer_shape": [],
    "set_target_analog_copy_protection": [],
    "exchange_pre_start_info": [],
    "render": ["present_model", "submit_model"],
    "present_to_hw_queue": ["present_model", "scanout_plan", "evo_ring"],
    "patch": ["vidmm_model", "submit_model"],
    "open_allocation": ["vidmm_model"],
    "get_root_page_table_size": ["vidmm_model", "gmmu_ga10x"],
    "close_allocation": ["vidmm_model"],
    "acquire_swizzling_range": ["vidmm_model", "gmmu_ga10x"],
    "release_swizzling_range": ["vidmm_model", "gmmu_ga10x"],
    "reset_device": ["power_lifecycle_model", "submit_model"],
    "query_current_fence": ["fence_tracker", "sync_timeline"],
    "cancel_command": ["submit_model"],
    "set_stable_power_state": ["power_lifecycle_model", "rtd3_pm"],
    "query_dependent_engine_group": ["submit_model", "channel_alloc_model"],
    "query_engine_status": ["submit_model", "telemetry"],
    "interrupt_routine": ["sync_timeline", "evo_notifier", "present_model"],
    "dispatch_io_request": [],
    "collect_dbg_info": ["telemetry"],
    # Key partial DDIs with existing handler bodies in dxgk.rs.
    "query_adapter_info": ["telemetry", "hw_gate"],
    "present": ["present_model", "scanout_plan", "mpo_model"],
    "submit_command": ["submit_model", "engine_push_model", "channel_alloc_model"],
    "build_paging_buffer": ["vidmm_model", "gmmu_ga10x", "submit_model"],
    "set_power_state": ["power_lifecycle_model", "rtd3_pm"],
    "stop_device": ["power_lifecycle_model", "hw_gate"],
}

KEY_PARTIAL_HANDLERS = (
    "dxgk_ddi_query_adapter_info",
    "dxgk_ddi_present",
    "dxgk_ddi_submit_command",
    "dxgk_ddi_build_paging_buffer",
    "dxgk_ddi_set_power_state",
    "dxgk_ddi_stop_device",
)

# Handlers whose KMD side cannot be implemented correctly without
# live GPU/EVO/interrupt verification ([VM]/[H]).
HARDWARE_GATED_HANDLERS = {
    "dxgk_ddi_interrupt_routine": "live interrupt delivery/acknowledgement must be verified on a VM/clock-driven adapter",
    "dxgk_ddi_reset_device": "live device reset/TDR recovery must be verified on hardware",
    "dxgk_ddi_present_to_hw_queue": "hardware-queue present requires live flip/scanout verification",
    "dxgk_ddi_system_display_enable": "system-display enable requires live scanout verification",
    "dxgk_ddi_system_display_write": "system-display writes require live scanout verification",
}

MODEL_DOCS: Dict[str, str] = {
    "vidpn_model": "docs/VIDPN_MODEL.md",
    "present_model": "docs/PRESENT_MODEL.md",
    "dp_link_model": "docs/DP_LINK_MODEL.md",
    "child_model": "docs/CHILD_MODEL.md",
    "vidmm_model": "docs/VIDMM_MODEL.md",
    "submit_model": "docs/SUBMIT_MODEL.md",
    "channel_alloc_model": "docs/CHANNEL_ALLOC_MODEL.md",
    "engine_push_model": "docs/ENGINE_PUSH_MODEL.md",
    "mpo_model": "docs/MPO_MODEL.md",
    "hdmi_audio_model": "docs/HDMI_AUDIO_MODEL.md",
    "power_lifecycle_model": "docs/POWER_LIFECYCLE_MODEL.md",
    "sim_gpu_model": "docs/SIM_GPU_MODEL.md",
    "edid": "docs/EDID_PARSER.md",
    "telemetry": "docs/TASKMGR_GPU_TELEMETRY.md",
    "evo_bringup": "docs/EVO_BRINGUP.md",
}

STATUSES = ("READY_TO_WIRE", "NEEDS_WDK_PROBE", "NEEDS_HARDWARE_GATE")
CHECKLIST_CLASSES = ("trivial_noop", "logging_or_partial", "not_supported")


def parse_checklist(text: str) -> List[Dict[str, object]]:
    """Parse the non-implemented handler rows of PARITY_CHECKLIST.md."""
    rows: List[Dict[str, object]] = []
    for line_no, line in enumerate(text.splitlines(), start=1):
        if not line.lstrip().startswith("|"):
            continue
        cells = [c.strip() for c in line.strip().strip("|").split("|")]
        if len(cells) < 5:
            continue
        handler_match = HANDLER_RE.search(cells[0])
        if not handler_match:
            continue
        if cells[2] not in CHECKLIST_CLASSES or cells[3] not in ("P0", "P1", "P2"):
            continue
        rows.append(
            {
                "handler": handler_match.group(0),
                "checklist_location": cells[1].strip("`"),
                "checklist_line": line_no,
                "class": cells[2],
                "priority": cells[3],
                "note": cells[4],
                "scope": "checklist",
            }
        )
    return rows


def dxgk_handler_lines(text: str) -> Dict[str, int]:
    """Map ``dxgk_ddi_*`` handler name -> first definition line."""
    lines: Dict[str, int] = {}
    for match in DXGK_FN_RE.finditer(text):
        name = match.group(1)
        if name not in lines:
            lines[name] = text.count("\n", 0, match.start()) + 1
    return lines


def model_doc_path(root: Path, model: str) -> Optional[Path]:
    rel = MODEL_DOCS.get(model) or f"docs/{model.upper()}.md"
    path = root / rel
    return path if path.is_file() else None


def model_has_tests(root: Path, model_rel_file: str) -> bool:
    """Offline test evidence: ``#[cfg(test)]`` code or a tests.rs file."""
    path = root / model_rel_file
    try:
        text = path.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return False
    if "#[cfg(test)]" in text:
        return True
    stem = path.stem
    return (path.parent / stem / "tests.rs").is_file() or (
        path.parent / "tests.rs"
    ).is_file()


def model_info(root: Path, wiring_models: Dict[str, Dict[str, object]], name: str) -> Dict[str, object]:
    """Existence, test evidence and doc flags for one mapped model."""
    entry = wiring_models.get(name)
    doc = model_doc_path(root, name)
    wdk_probe = False
    unverified_lines = 0
    if doc is not None:
        doc_text = doc.read_text(encoding="utf-8", errors="replace")
        wdk_probe = WDK_PROBE_RE.search(doc_text) is not None
        unverified_lines = len(UNVERIFIED_RE.findall(doc_text))
    return {
        "name": name,
        "exists": entry is not None,
        "file": entry.get("file") if entry else None,
        "wiring_status": entry.get("status") if entry else None,
        "has_tests": model_has_tests(root, str(entry["file"])) if entry else False,
        "doc": doc.relative_to(root).as_posix() if doc is not None else None,
        "wdk_probe_required": wdk_probe,
        "unverified_mentions": unverified_lines,
    }


def classify_item(
    handler: str,
    unknown: bool,
    infos: List[Dict[str, object]],
) -> Dict[str, object]:
    """Return {status, reason} for one DDI item (strict trio)."""
    if handler in HARDWARE_GATED_HANDLERS:
        return {
            "status": "NEEDS_HARDWARE_GATE",
            "reason": HARDWARE_GATED_HANDLERS[handler],
        }
    if unknown or not infos:
        return {
            "status": "NEEDS_WDK_PROBE",
            "reason": "no pure model mapped in HANDLER_MODELS; WDK surface must be probed/modeled first",
        }
    primary = infos[0]
    if not primary["exists"]:
        return {
            "status": "NEEDS_WDK_PROBE",
            "reason": f"primary model `{primary['name']}` not found under src/nvidia/src",
        }
    if primary["wdk_probe_required"]:
        return {
            "status": "NEEDS_WDK_PROBE",
            "reason": f"`{primary['doc']}` requires a WDK probe/header match for the KMD-side values",
        }
    if not primary["has_tests"]:
        return {
            "status": "NEEDS_WDK_PROBE",
            "reason": f"primary model `{primary['name']}` has no offline test evidence (no #[cfg(test)]/tests.rs)",
        }
    reason = (
        f"primary model `{primary['name']}` exists with offline tests; "
        "only kernel-wddm glue remains"
    )
    if primary["unverified_mentions"]:
        reason += (
            f" ({primary['unverified_mentions']} UNVERIFIED exclusion(s) "
            f"in {primary['doc']} stay out of the wiring)"
        )
    return {"status": "READY_TO_WIRE", "reason": reason}


def audit_kmd_readiness(root: Optional[Path] = None) -> Dict[str, object]:
    """Cross-reference checklist, model wiring and dxgk.rs under ``root``."""
    base = (root or REPO_ROOT).resolve()
    checklist_text = (base / CHECKLIST_REL).read_text(
        encoding="utf-8", errors="replace"
    )
    registry = load_registry(base)
    dxgk_text = registry.read_logical_source(base, DXGK_LOGICAL_REL)
    handler_lines = dxgk_handler_lines(dxgk_text)
    wiring = audit_model_wiring.audit_model_wiring(base)
    wiring_models = {
        str(m["name"]): m for m in wiring["models"] if isinstance(m, dict)
    }
    info_cache: Dict[str, Dict[str, object]] = {}

    def info_for(name: str) -> Dict[str, object]:
        if name not in info_cache:
            info_cache[name] = model_info(base, wiring_models, name)
        return info_cache[name]

    items: List[Dict[str, object]] = []

    def add_item(row: Dict[str, object]) -> None:
        handler = str(row["handler"])
        suffix = handler[len("dxgk_ddi_"):]
        unknown = suffix not in HANDLER_MODELS
        mapped = [] if unknown else HANDLER_MODELS[suffix]
        infos = [info_for(name) for name in mapped]
        verdict = classify_item(handler, unknown, infos)
        line = handler_lines.get(handler)
        items.append(
            {
                **row,
                "suffix": suffix,
                "unknown": unknown,
                "models": mapped,
                "model_info": infos,
                "status": verdict["status"],
                "reason": verdict["reason"],
                "dxgk_line": line,
                "dxgk_location": (
                    f"kernel-wddm/src/dxgk.rs:{line}" if line else None
                ),
            }
        )

    for row in parse_checklist(checklist_text):
        add_item(row)
    for handler in KEY_PARTIAL_HANDLERS:
        add_item(
            {
                "handler": handler,
                "checklist_location": None,
                "checklist_line": None,
                "class": "key_partial",
                "priority": "key_partial",
                "note": "Key partial DDI with an existing handler body; pure-model backing tracked here",
                "scope": "key_partial",
            }
        )

    totals = {status: 0 for status in STATUSES}
    by_priority: Dict[str, Dict[str, int]] = {}
    for item in items:
        totals[str(item["status"])] += 1
        bucket = by_priority.setdefault(str(item["priority"]), {"total": 0})
        bucket["total"] += 1
        bucket[str(item["status"])] = bucket.get(str(item["status"]), 0) + 1
    unknown_handlers = [str(i["handler"]) for i in items if i["unknown"]]
    missing_in_dxgk = [
        str(i["handler"]) for i in items if i["dxgk_location"] is None
    ]
    return {
        "ok": not unknown_handlers and not missing_in_dxgk,
        "root": str(base),
        "totals": {**totals, "items": len(items)},
        "by_priority": by_priority,
        "unknown_handlers": unknown_handlers,
        "missing_in_dxgk": missing_in_dxgk,
        "items": items,
    }


def render_markdown(report: Dict[str, object]) -> str:
    """Render the deterministic Markdown readiness matrix."""
    totals = report["totals"]
    assert isinstance(totals, dict)
    items = report["items"]
    assert isinstance(items, list)
    lines = [
        "<!-- generated by tools/audit_kmd_readiness.py -->",
        "",
        "# KMD wiring readiness matrix",
        "",
        "Generated by `tools/audit_kmd_readiness.py` (read-only, stdlib only).",
        "Regenerate with `python3 tools/audit_kmd_readiness.py --markdown docs/KMD_WIRING_READINESS.md`.",
        "",
        "Cross-reference of `docs/PARITY_CHECKLIST.md` (34 non-implemented DDI",
        "handlers), the pure-model inventory from `tools/audit_model_wiring.py`,",
        "and the `dxgk_ddi_*` definitions in `kernel-wddm/src/dxgk.rs`, plus six",
        "key partial DDIs. Each item maps to the exact pure model(s) that should",
        "back it and is classified `READY_TO_WIRE` (model exists with offline",
        "tests; only KMD glue remains), `NEEDS_WDK_PROBE` (no model, no test",
        "evidence, or the model's doc requires a WDK probe/header match), or",
        "`NEEDS_HARDWARE_GATE` (live GPU/EVO/interrupt verification `[VM]`/`[H]`",
        "required). `READY_TO_WIRE` is offline `[A]`/`[V]` readiness only, not",
        "runtime evidence.",
        "",
        f"Totals: {totals['items']} items — READY_TO_WIRE {totals['READY_TO_WIRE']}, "
        f"NEEDS_WDK_PROBE {totals['NEEDS_WDK_PROBE']}, "
        f"NEEDS_HARDWARE_GATE {totals['NEEDS_HARDWARE_GATE']}.",
        "",
        "| Handler | Priority | Class | Status | Models | dxgk.rs |",
        "|---|---|---|---|---|---|",
    ]
    for item in items:
        models = ", ".join(f"`{m}`" for m in item["models"]) or "—"
        lines.append(
            f"| `{item['handler']}` | {item['priority']} | {item['class']} "
            f"| {item['status']} | {models} | {item['dxgk_location'] or 'MISSING'} |"
        )
    for item in items:
        lines += [
            "",
            f"## `{item['handler']}` — {item['status']}",
            "",
            f"- Priority/scope: {item['priority']} ({item['scope']}); class: {item['class']}",
            f"- Checklist: `docs/PARITY_CHECKLIST.md:{item['checklist_line']}`"
            if item["checklist_line"]
            else "- Checklist: key partial DDI (not on the 34-stub checklist)",
            f"- dxgk.rs: `{item['dxgk_location']}`"
            if item["dxgk_location"]
            else "- dxgk.rs: `MISSING` (handler not found)",
            f"- Models: {', '.join(item['models']) if item['models'] else 'none mapped'}",
            f"- Reason: {item['reason']}",
        ]
        for info in item["model_info"]:
            lines.append(
                f"  - `{info['name']}`: exists={str(info['exists']).lower()} "
                f"wiring={info['wiring_status']} tests={str(info['has_tests']).lower()} "
                f"doc={info['doc'] or 'none'} "
                f"wdk_probe={str(info['wdk_probe_required']).lower()} "
                f"unverified={info['unverified_mentions']}"
            )
    lines.append("")
    return "\n".join(lines)


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=REPO_ROOT)
    parser.add_argument("--json", action="store_true", help="print the JSON report")
    parser.add_argument("--markdown", type=Path, help="also write the Markdown matrix here")
    parser.add_argument(
        "--strict",
        action="store_true",
        help="exit 1 when any item is not READY_TO_WIRE or any handler is unknown/missing",
    )
    args = parser.parse_args(argv)
    report = audit_kmd_readiness(args.root)
    if args.markdown:
        target = args.markdown
        if not target.is_absolute():
            target = args.root.resolve() / target
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(render_markdown(report), encoding="utf-8")
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        totals = report["totals"]
        assert isinstance(totals, dict)
        print(
            f"items={totals['items']} READY_TO_WIRE={totals['READY_TO_WIRE']} "
            f"NEEDS_WDK_PROBE={totals['NEEDS_WDK_PROBE']} "
            f"NEEDS_HARDWARE_GATE={totals['NEEDS_HARDWARE_GATE']} "
            f"unknown={len(report['unknown_handlers'])} "
            f"missing_in_dxgk={len(report['missing_in_dxgk'])}"
        )
        for item in report["items"]:
            assert isinstance(item, dict)
            print(
                f"{item['status']:<21} {item['priority']:<12} {item['handler']:<48} "
                f"models={','.join(item['models']) or '-'}"
            )
    if args.strict:
        totals = report["totals"]
        assert isinstance(totals, dict)
        if totals["NEEDS_WDK_PROBE"] or totals["NEEDS_HARDWARE_GATE"]:
            return 1
        if report["unknown_handlers"] or report["missing_in_dxgk"]:
            return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
