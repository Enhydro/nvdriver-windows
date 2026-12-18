#!/usr/bin/env python3
"""Fail if known state-changing RM controls are called by the gate-1 probe path."""

from __future__ import annotations

import re
import sys
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
AMPERE_REL = "kernel-wddm/src/gsp_session/ampere.rs"
AMPERE = ROOT / AMPERE_REL

sys.path.insert(0, str(Path(__file__).resolve().parent))
from refactor2_logical_sources import read_text_for  # noqa: E402
from source_pin_registry import load_registry  # noqa: E402

# RM control IDs with a state-changing operation or request-dependent mutation.
# DP_AUXCH_CTRL is intentionally included because write requests mutate the sink;
# the gate-1 functions must not issue it.
MUTATING_IDS = {
    0x20800A49: "INTERNAL_DISPLAY_WRITE_INST_MEM",
    0x20800A58: "INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER",
    0x731152: "DFP_ASSIGN_SOR",
    0x731343: "DP_CTRL",
    0x731341: "DP_AUXCH_CTRL",
    0x731356: "DP_MAIN_LINK_CTRL",
    0x731365: "DP_SET_MANUAL_DISPLAYPORT",
    0x731144: "DFP_SET_ELD_AUDIO_CAPS",
    0x73136A: "DP_SET_MSA_PROPERTIES",
}

# These functions execute for gate 1, directly or from its discovery/logging path.
# Higher-gate helpers are deliberately excluded and have separate explicit guards below.
GATE1_FUNCTIONS = (
    "ampere_display_probe",
    "ampere_evo_gates",
    "ampere_evo_classes",
    "ampere_evo_root",
    "ampere_evo_head_readback",
    "ampere_evo_connector_probe",
    "ampere_evo_one_connector",
    "ampere_log_output",
    "ampere_log_edid",
)


def function_body(source: str, name: str) -> str:
    match = re.search(rf"\bfn\s+{re.escape(name)}\s*\(", source)
    if not match:
        raise AssertionError(f"missing audited function: {name}")
    start = source.find("{", match.end())
    if start < 0:
        raise AssertionError(f"missing function body: {name}")
    depth = 0
    for pos in range(start, len(source)):
        if source[pos] == "{":
            depth += 1
        elif source[pos] == "}":
            depth -= 1
            if depth == 0:
                return source[start + 1 : pos]
    raise AssertionError(f"unterminated function body: {name}")


def normalize_id(text: str) -> int:
    return int(text.replace("_", ""), 16)


def instance_memory_guarded(display_probe_body: str) -> bool:
    """True when instance-memory setup is reachable only at gate >= 2.

    Two accepted spellings: the original literal `if gate >= 2` guard,
    and the current dispatch form, where `action_for_gate` maps gates
    2/3/4 to `AllocateChannels`/`NopKick`/`LegacyBareUpdate`
    (`evo_gate_model.rs`) and the call additionally requires the
    deny-by-default `mutation_allowed` permit — equivalent or
    stronger, never weaker.
    """
    if re.search(
        r"if\s+gate\s*>=\s*2\s*\{\s*self\.ampere_display_instance_memory_setup\(",
        display_probe_body,
        re.S,
    ):
        return True
    return bool(
        re.search(
            r"if\s+mutation_allowed\s+&&\s+matches!\(\s*action,\s*"
            r"EvoGateAction::AllocateChannels\s*\|\s*"
            r"EvoGateAction::NopKick\s*\|\s*"
            r"EvoGateAction::LegacyBareUpdate\s*\)\s*\{"
            r"\s*self\.ampere_display_instance_memory_setup\(",
            display_probe_body,
            re.S,
        )
    )


def main() -> int:
    registry = load_registry(ROOT)
    source = read_text_for(registry, ROOT, AMPERE_REL, encoding="utf-8")
    failures: list[str] = []

    for name in GATE1_FUNCTIONS:
        body = function_body(source, name)
        for literal in re.findall(r"0x(?=[0-9a-fA-F_]*[0-9a-fA-F])[0-9a-fA-F_]+", body):
            control_id = normalize_id(literal)
            if control_id in MUTATING_IDS:
                failures.append(
                    f"{name} reaches mutating RM control {literal} "
                    f"({MUTATING_IDS[control_id]})"
                )

    display_probe = function_body(source, "ampere_display_probe")
    if not instance_memory_guarded(display_probe):
        failures.append("display instance-memory setup is not guarded by gate >= 2")

    gates = function_body(source, "ampere_evo_gates")
    before_core_alloc = gates.find("self.ampere_evo_core_alloc(")
    if before_core_alloc < 0 or not re.search(r"if\s+gate\s*<\s*2\s*\|\|[^\{]*\{\s*return", gates[:before_core_alloc], re.S):
        failures.append("Core/Window allocation is not blocked below gate 2")
    before_kick = gates.find("self.ampere_evo_kick(")
    if before_kick < 0 or not re.search(r"if\s+gate\s*<\s*3\s*\|\|", gates[:before_kick], re.S):
        failures.append("EVO kick is not blocked below gate 3")

    if failures:
        print("gate-1 RM-control audit: FAIL")
        for failure in failures:
            print(f"  - {failure}")
        return 1

    print(f"gate-1 RM-control audit: PASS ({len(GATE1_FUNCTIONS)} functions)")
    print("mutating controls are absent from gate-1 helpers; alloc and kick gates are guarded")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
