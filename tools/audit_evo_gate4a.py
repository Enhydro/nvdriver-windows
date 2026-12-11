#!/usr/bin/env python3
"""Fail closed if the gate-4a selector can reach channel allocation or EVO."""

from __future__ import annotations

import re
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
AMPERE = ROOT / "kernel-wddm/src/gsp_session/ampere.rs"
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
    ampere = AMPERE.read_text(encoding="utf-8")

    selector = function_body(policy, "action_for_gate")
    if not re.search(r"5\s*=>\s*EvoGateAction::DpTrainingDenied", selector):
        failures.append("selector 5 is not the dedicated deny-only DP-training action")
    if re.search(r"\d+\s*\.\.=?\s*4|gate\s*>=\s*4", selector):
        failures.append("selector policy contains a broad gate>=4 range")

    probe = function_body(ampere, "ampere_display_probe")
    if "match action_for_gate(gate)" not in probe:
        failures.append("ampere_display_probe does not dispatch through the audited selector policy")
    if re.search(r"if\s+gate\s*>=\s*2\s*\{\s*self\.ampere_display_instance_memory_setup", probe, re.S):
        failures.append("selector 5 reaches display instance-memory setup through a broad gate>=2 guard")
    if not re.search(
        r"matches!\(\s*action_for_gate\(gate\),(?:(?!\)\s*\{).)*EvoGateAction::AllocateChannels.*?EvoGateAction::LegacyExperiment\s*\)\s*\{\s*self\.ampere_display_instance_memory_setup",
        probe,
        re.S,
    ):
        failures.append("display instance-memory setup is not restricted to explicit non-4a actions")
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

    # Ensure all current channel/EVO gate work remains confined to the explicit 1..4 arms.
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
    print("selector 5 is deny-only and cannot reach channel allocation, EVO methods, or UPDATE")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
