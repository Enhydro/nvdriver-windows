#!/usr/bin/env python3
"""Synthetic deny-only stage-boot klog fixture generator (G5-12).

Emits the klog shape a deny-only stage boot produces on current
builds: legacy gate absent (selector 0 discovery readbacks,
modelled on the documented excerpt in
``src/nvidia/src/gpu/vm_evidence.rs`` tests) plus exactly one
``G5Deny`` record from ``gate5_deny_dispatch`` (``ampere.rs``:
``a`` = stage code 1/2, ``b`` = hw_gate reason code, 1 =
NoOptIn — the only code reachable while the permit constructs
deny). No ``EvoAlloc``/``EvoKick``/journal records: deny-only
dispatch reaches none of them.

This is a *synthetic* fixture for regression-pinning
``tools/vmrun/gate_escalation.py``'s deny path before any VM
run. It is NOT a recorded boot log and claims no [VM] evidence.

Usage:
    python3 tools/vmrun/gen_deny_boot_fixture.py [--stage 1|2]
        [--reason-code N] [--out PATH]

Exit 0 on success, 2 on usage/output errors. Standard library
only; writes nothing unless ``--out`` is given.
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path
from typing import Dict, List

# Gate-1-shaped discovery readbacks with the legacy selector off
# (EvoGate a=0). Values mirror the documented vm_evidence excerpt
# (GA104 chip 0x174, display 0x800 DP-A); they are fixture shape,
# not measurements.
_TEMPLATE: Dict[str, str] = {
    "head": (
        "ProbeOK a=0x00000001 b=0x174a1000 c=0x174 d=0x5\n"
        "G5Deny a=0x{stage:x} b=0x{reason:x} c=0x00000000 d=0x00000000\n"
        "EvoGate a=0x0 b=0xff c=0x4 d=0x54\n"
    ),
    "tail": (
        "EvoSup a=0x0 b=0x7f00 c=0x7f00 d=0x0\n"
        "EvoHot a=0x0 b=0x800 c=0x0 d=0x0\n"
        "EvoAct a=0x1f b=0x0 c=0x0 d=0x0\n"
        "EvoTyp a=0x800 b=0x0 c=0x2 d=0x0\n"
        "EvoOr a=0x800 b=0x0 c=0x2 d=0x8\n"
        "EvoIdx a=0x800 b=0x0 c=0x3 d=0x1\n"
        "EvoDfp a=0x800 b=0x0 c=0x0208001b d=0x0\n"
    ),
}


def generate_recorded_shape_0a186() -> str:
    """Recorded-shape fixture from HANDOFF 0a186 (stage-1 run).

    The retained ring (16,386 B, SHA-256 in HANDOFF 0a186)
    contained ordinary DDI churn and **no** `G5Deny`/`EvoAlloc`/
    `EvoKick` records (ring churn: absence is inconclusive for
    those DDIs, but confirms heavy escape/context churn). Tag
    counts are the HANDOFF-recorded census; field values are
    zero except the recorded `SetRootPT` status-looking `a`
    values. This is a shape pin, not verbatim recorded bytes.
    """
    lines: List[str] = []

    def emit(tag: str, count: int, a: int = 0) -> None:
        for _ in range(count):
            lines.append(
                f"{tag} a=0x{a:08x} b=0x00000000 c=0x00000000 d=0x00000000")

    emit("DdiEscape", 44)
    emit("WarpEsc", 44)
    emit("CreateProc", 11)
    emit("CreateDev", 11)
    emit("CreateCtx", 11)
    emit("DestrCtx", 10)
    emit("KdAllocD", 22)
    emit("KdPageOp", 20)
    emit("CtrlInt2", 3)
    emit("HwNoCh", 2)
    for i in range(6):
        emit("SetRootPT", 1, a=0xC000000C if i % 2 == 0 else 0xC000000E)
    return "\n".join(lines) + "\n"


def generate_deny_boot_klog(stage: int = 1, reason_code: int = 1) -> str:
    """Deterministic synthetic deny-only boot klog text."""
    if stage not in (1, 2):
        raise ValueError(f"stage must be 1 or 2, got {stage!r}")
    if not 0 <= reason_code <= 4:
        raise ValueError(
            f"reason_code must be 0..4 (G5Deny b), got {reason_code!r}")
    head = _TEMPLATE["head"].format(stage=stage, reason=reason_code)
    return head + _TEMPLATE["tail"]


def main(argv: "list[str] | None" = None) -> int:
    parser = argparse.ArgumentParser(
        description="Generate a synthetic deny-only stage-boot "
                    "klog fixture (not a recorded boot).")
    parser.add_argument("--stage", type=int, default=1, choices=[1, 2],
                        help="stage code for G5Deny a= (default: 1)")
    parser.add_argument("--reason-code", type=int, default=1,
                        help="G5Deny b= hw_gate reason (default: 1 NoOptIn)")
    parser.add_argument("--out", default=None,
                        help="write fixture to PATH (default: stdout)")
    parser.add_argument("--recorded-0a186", action="store_true",
                        help="emit the recorded-shape 0a186 fixture "
                             "instead of the synthetic deny template")
    args = parser.parse_args(argv)
    try:
        text = (generate_recorded_shape_0a186()
                if args.recorded_0a186
                else generate_deny_boot_klog(args.stage,
                                              args.reason_code))
    except ValueError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2
    if args.out:
        try:
            Path(args.out).write_text(text, encoding="utf-8")
        except OSError as exc:
            print(f"error: cannot write {args.out}: {exc}", file=sys.stderr)
            return 2
    else:
        sys.stdout.write(text)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
