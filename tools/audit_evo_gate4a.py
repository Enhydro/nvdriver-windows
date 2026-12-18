#!/usr/bin/env python3
"""Fail closed if the gate-4a selector can reach channel allocation or EVO."""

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
POLICY = ROOT / "src/nvidia/src/gpu/display/evo_gate_model.rs"


def function_body(source: str, name: str) -> str:
    match = re.search(rf"\bfn\s+{re.escape(name)}\s*\(", source)
    if not match:
        raise AssertionError(f"missing function {name}")
    start = source.find("{", match.end())
    depth = 0
    for pos in range(start, len(source)):
        if source[pos] == "{":
            depth += 1
        elif source[pos] == "}":
            depth -= 1
            if depth == 0:
                return source[start + 1 : pos]
    raise AssertionError(f"unterminated function {name}")


def main() -> int:
    failures: list[str] = []
    policy = POLICY.read_text(encoding="utf-8")
    registry = load_registry(ROOT)
    ampere = read_text_for(registry, ROOT, AMPERE_REL, encoding="utf-8")

    selector = function_body(policy, "action_for_gate")
    if not re.search(r"5\s*=>\s*EvoGateAction::DpTrainingDenied", selector):
        failures.append("selector 5 is not the dedicated deny-only DP-training action")
    if re.search(r"\d+\s*\.\.=?\s*4|gate\s*>=\s*4", selector):
        failures.append("selector policy contains a broad gate>=4 range")
    if not re.search(r"4\s*=>\s*EvoGateAction::LegacyBareUpdate", selector):
        failures.append("legacy digit 4 no longer maps to its distinct bare-UPDATE action")
    if not re.search(r"9\s*=>\s*EvoGateAction::LegacyExperimentDenied", selector):
        failures.append("legacy digit 9 is not fail-closed")

    probe = function_body(ampere, "ampere_display_probe")
    if "let action = action_for_gate(gate);" not in probe or "match action {" not in probe:
        failures.append("ampere_display_probe does not dispatch through the audited selector policy")
    if "ampere_core_channel_legacy" in ampere:
        failures.append("retired gate-9 legacy channel implementation remains in the KMD")
    if 'b"nvwin_g5_stage.txt"' not in ampere or 'b"nvwin_evo_gate.txt"' not in ampere:
        failures.append("G5 does not use a selector file distinct from the legacy EVO digits")
    if re.search(r"if\s+gate\s*>=\s*2\s*\{\s*self\.ampere_display_instance_memory_setup", probe, re.S):
        failures.append("selector 5 reaches display instance-memory setup through a broad gate>=2 guard")
    permit = probe.find("evo_mutation_permit(gate)")
    deny_return = probe.find("if experimental && !mutation_allowed")
    instance_setup = probe.find("self.ampere_display_instance_memory_setup")
    evo_dispatch = probe.find("self.ampere_evo_gates(")
    if not (0 <= permit < deny_return < instance_setup and deny_return < evo_dispatch):
        failures.append("hw_gate deny does not dominate selector-controlled instance setup and EVO dispatch")
    denied = re.search(
        r"EvoGateAction::DpTrainingDenied\s*=>\s*\{(?P<body>.*?)\n\s*\}",
        probe,
        re.S,
    )
    if not denied:
        failures.append("missing explicit deny-only selector-5 arm")
    else:
        body = denied.group("body")
        for forbidden in (
            "ampere_evo_gates(",
            "ampere_evo_core_alloc(",
            "ampere_evo_window_alloc(",
            "ampere_evo_kick(",
            "ampere_rm_ctrl_r570(",
            "ampere_rm_alloc_r570(",
        ):
            if forbidden in body:
                failures.append(f"selector-5 arm reaches forbidden operation {forbidden}")
        if 'klog::record(b"Evo4a"' not in body:
            failures.append("selector-5 arm lacks the deny-only Evo4a marker")

    # Ensure all current channel/EVO gate work remains confined to explicit legacy actions.
    call = "self.ampere_evo_gates(bar0, CLIENT, DEVICE, ic, isub, gate, win_mask, nheads);"
    if probe.count(call) != 1:
        failures.append("expected exactly one channel/EVO dispatch call")
    else:
        action_arm = re.search(
            r"EvoGateAction::Probe\s*\|\s*EvoGateAction::AllocateChannels\s*\|\s*"
            r"EvoGateAction::NopKick\s*\|\s*EvoGateAction::LegacyBareUpdate\s*=>\s*\{(?P<body>.*?)\n\s*\}",
            probe,
            re.S,
        )
        if not action_arm or call not in action_arm.group("body"):
            failures.append("channel/EVO dispatch is not restricted to explicit actions 1-4")

    if failures:
        print("gate-4a EVO reachability audit: FAIL")
        for item in failures:
            print(f"  - {item}")
        return 1

    print("gate-4a EVO reachability audit: PASS")
    print("selector 5 is deny-only; hw_gate denial precedes selector-controlled allocation/EVO paths")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
