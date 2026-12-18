#!/usr/bin/env python3
"""Read-only deployed-source selector audit (runbook §2.1 D2 precondition).

Checks, against an arbitrary source tree (the exact tree whose
``.sys`` is about to be deployed), the two properties the
gate-escalation runbook requires before any VM run:

1. **Digit semantics vs the model** — ``action_for_gate`` in
   ``src/nvidia/src/gpu/display/evo_gate_model.rs`` must map the
   KMD selector digits as pinned here: 0=Off, 1=Probe,
   2=AllocateChannels, 3=NopKick, 4=LegacyBareUpdate (mutating,
   never 4a), 5=DpTrainingDenied (deny-only 4a), 9=
   LegacyExperimentDenied (retired/fail-closed). Unknown digits 6/7/8 must
   fall through to the Unsupported default. Any drift is a
   critical finding: the runbook's digit table (§0, X6) is only
   valid while this mapping holds.
2. **Digit-9 interlock reachability (D2)** — in
   ``kernel-wddm/src/gsp_session/ampere.rs``, the
   ``LegacyExperiment`` dispatch arm must either be absent or be
   dominated by ``evo_kick_begin()`` (in the arm body before the
   legacy call, or at the head of the callee) with a real
   interlock definition (kick-opt-in file + persisted lock). A
   bare digit-9 path to `ampere_core_channel_legacy` is the
   G5-7 D2 finding and is NO-GO for any VM run. The
   `DpTrainingDenied` arm likewise must not call allocation,
   legacy, kick, or UPDATE paths.
3. **G5 stage selector** — ``nvwin_g5_stage.txt`` must be parsed
   by exact single-token match (`[b'1']` = RmOnly/5a,
   `[b'2']` = FullModeset/5b, anything else Disabled) in
   ``gate5_selector()``, and `gate5_deny_dispatch()` must stay
   deny-only today: no EVO allocation/kick/UPDATE reachability,
   and the shared permit must still construct deny
   (`opt_in_present: false`, never a hardcoded Allow). Proposed
   6x tokens (`3`-`6` in the same file, runbook §6) must fail
   closed today: no arm may map them anywhere but Disabled.

This tool only reads files under ``--root``; it never builds,
deploys, or touches a VM or GPU. A safe tree maps digit 9 to
``LegacyExperimentDenied`` and has no ``LegacyExperiment`` dispatch
arm. Digit 4 remains the legacy bare-UPDATE selector; future G5 uses a
separate deny-only selector namespace.

Usage:
    python3 tools/vmrun/selector_audit.py [--root <dir>]
        [--source-sha <sha>] [--json]

Exit 0 when the audit passes (``ok=true``), 1 when it finds a
NO-GO condition, 2 on usage/input errors (missing tree/files are
findings, exit 1 — fail closed). The JSON verdict is consumed by
``tools/vmrun/gate_escalation.py --selector-audit-json`` as a
hard-stop input. Standard library only.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional, Tuple

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
MODEL_REL = "src/nvidia/src/gpu/display/evo_gate_model.rs"
AMPERE_REL = "kernel-wddm/src/gsp_session/ampere.rs"

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from refactor2_logical_sources import read_text_for  # noqa: E402
from source_pin_registry import load_registry  # noqa: E402

EXPECTED_SEMANTICS = {
    0: "Off",
    1: "Probe",
    2: "AllocateChannels",
    3: "NopKick",
    4: "LegacyBareUpdate",
    5: "DpTrainingDenied",
    9: "LegacyExperimentDenied",
}
FORBIDDEN_DIGITS = (6, 7, 8)
ARM_RE = re.compile(r"(\d+)\s*=>\s*EvoGateAction::(\w+)")
DEFAULT_ARM_RE = re.compile(r"_\s*=>\s*EvoGateAction::(\w+)")


def _finding(
    fid: str, severity: str, detail: str,
    rel_file: Optional[str] = None, line: Optional[int] = None,
) -> Dict[str, object]:
    return {
        "id": fid,
        "severity": severity,
        "detail": detail,
        "file": rel_file,
        "line": line,
    }


def _line_of(text: str, pos: int) -> int:
    return text.count("\n", 0, pos) + 1


def parse_semantics(model_text: str) -> Tuple[Dict[int, str], Optional[str]]:
    """Explicit digit arms + default arm from action_for_gate."""
    semantics: Dict[int, str] = {}
    for match in ARM_RE.finditer(model_text):
        semantics[int(match.group(1))] = match.group(2)
    default_match = DEFAULT_ARM_RE.search(model_text)
    default = default_match.group(1) if default_match else None
    return semantics, default


def _extract_arm_body(text: str, variant: str) -> Optional[Tuple[str, int]]:
    """Body of `EvoGateAction::<variant> => { ... }` (brace-matched).

    Returns (body, start_line) or None when the arm is absent.
    Brace matching is deliberately simple (no string/comment
    awareness beyond skipping `//` line comments); audit fixtures
    and the KMD dispatch use plain blocks.
    """
    match = re.search(r"EvoGateAction::" + re.escape(variant) + r"\s*=>\s*\{", text)
    if not match:
        return None
    depth = 0
    start = match.end() - 1
    i = start
    while i < len(text):
        ch = text[i]
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return text[start + 1:i], _line_of(text, start)
        i += 1
    return None


def _function_body(text: str, fn_name: str) -> Optional[str]:
    """Body of `fn <fn_name>(...) { ... }` via brace matching."""
    match = re.search(r"fn\s+" + re.escape(fn_name) + r"\b", text)
    if not match:
        return None
    brace = text.find("{", match.end())
    if brace < 0:
        return None
    depth = 0
    i = brace
    while i < len(text):
        ch = text[i]
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return text[brace + 1:i]
        i += 1
    return None


def audit_source(root: Path, source_sha: Optional[str] = None) -> Dict[str, object]:
    """Run both selector checks against the tree at ``root``."""
    root = Path(root)
    findings: List[Dict[str, object]] = []
    semantics: Dict[int, str] = {}
    default_action: Optional[str] = None

    model_path = root / MODEL_REL
    ampere_path = root / AMPERE_REL
    model_text = ""
    ampere_text = ""
    if model_path.is_file():
        model_text = model_path.read_text(encoding="utf-8", errors="replace")
    else:
        findings.append(_finding(
            "SEMANTICS_MISSING_FILE", "critical",
            f"selector model not found: {MODEL_REL}", MODEL_REL))
    if ampere_path.is_file():
        registry = load_registry(root)
        ampere_text = read_text_for(
            registry, root, AMPERE_REL, errors="replace")
    else:
        findings.append(_finding(
            "AMPERE_MISSING_FILE", "critical",
            f"KMD dispatch file not found: {AMPERE_REL}", AMPERE_REL))

    # ---- 1. digit semantics vs evo_gate_model -------------------
    if model_text:
        semantics, default_action = parse_semantics(model_text)
        if default_action != "Unsupported":
            findings.append(_finding(
                "SEMANTICS_DEFAULT", "critical",
                f"default arm is {default_action!r}, expected "
                "'Unsupported' (unknown digits must fail closed)",
                MODEL_REL))
        for digit, expected in EXPECTED_SEMANTICS.items():
            actual = semantics.get(digit)
            if actual is None:
                if digit == 9:
                    findings.append(_finding(
                        "SEMANTICS_NO_DIGIT9", "info",
                        "digit 9 has no explicit arm (falls to "
                        "default Unsupported)", MODEL_REL))
                else:
                    findings.append(_finding(
                        "SEMANTICS_MISSING_DIGIT", "critical",
                        f"digit {digit} has no explicit arm, "
                        f"expected {expected}", MODEL_REL))
            elif actual != expected:
                findings.append(_finding(
                    "SEMANTICS_DRIFT", "critical",
                    f"digit {digit} maps to {actual}, expected "
                    f"{expected} (runbook §0 digit table invalid)",
                    MODEL_REL))
        for digit in FORBIDDEN_DIGITS:
            if digit in semantics and semantics[digit] != "Unsupported":
                findings.append(_finding(
                    "SEMANTICS_DRIFT", "critical",
                    f"digit {digit} maps to {semantics[digit]}, "
                    "expected Unsupported fallthrough", MODEL_REL))

    # ---- 2. digit-9 interlock reachability (D2) -----------------
    d2_clear = False
    interlock_def_ok = False
    if ampere_text:
        def_body = _function_body(ampere_text, "evo_kick_begin") or ""
        interlock_def_ok = bool(
            "nvwin_evo_kick_ok.txt" in def_body
            and "nvwin_evo_lock.txt" in def_body)
        legacy_arm = _extract_arm_body(ampere_text, "LegacyExperiment")
        if legacy_arm is None:
            findings.append(_finding(
                "D2_ARM_ABSENT", "info",
                "no LegacyExperiment dispatch arm in ampere.rs",
                AMPERE_REL))
            d2_clear = True
        else:
            body, arm_line = legacy_arm
            calls = re.findall(r"self\.(\w+)\s*\(", body)
            interlock_in_arm = (
                body.find("evo_kick_begin()") >= 0
                and (not calls
                     or body.find("evo_kick_begin()")
                     < body.find(f"self.{calls[0]}("))
            )
            interlock_in_callee = False
            for callee in calls:
                callee_body = _function_body(ampere_text, callee) or ""
                head = callee_body[:2000]
                if "evo_kick_begin()" in head:
                    interlock_in_callee = True
            if interlock_in_arm or interlock_in_callee:
                if interlock_def_ok:
                    findings.append(_finding(
                        "D2_INTERLOCKED", "info",
                        "LegacyExperiment arm is dominated by "
                        "evo_kick_begin() with a real interlock "
                        "definition", AMPERE_REL, arm_line))
                    d2_clear = True
                else:
                    findings.append(_finding(
                        "D2_INTERLOCK_DEF_MISSING", "critical",
                        "LegacyExperiment is gated by evo_kick_begin "
                        "but the interlock definition (kick file + "
                        "lock file) was not found", AMPERE_REL,
                        arm_line))
            else:
                findings.append(_finding(
                    "D2_BARE_LEGACY", "critical",
                    "digit 9 reaches " +
                    (", ".join(calls) if calls else "legacy path") +
                    " without evo_kick_begin() (G5-7 D2: interlock "
                    "bypass, blocks any VM run)",
                    AMPERE_REL, arm_line))
        # Deny arm must stay deny-only in the dispatch itself.
        deny_arm = _extract_arm_body(ampere_text, "DpTrainingDenied")
        if semantics.get(5) == "DpTrainingDenied" and deny_arm is None:
            findings.append(_finding(
                "DENY_ARM_MISSING", "critical",
                "model maps digit 5 to DpTrainingDenied but the "
                "KMD dispatch has no such arm", AMPERE_REL))
        elif deny_arm is not None:
            deny_body, deny_line = deny_arm
            forbidden = [
                name for name in (
                    "ampere_evo_gates", "ampere_core_channel_legacy",
                    "evo_kick_begin",
                ) if name in deny_body
            ]
            if "kick" in deny_body or "UPDATE" in deny_body:
                forbidden.append("kick/UPDATE text")
            if forbidden:
                findings.append(_finding(
                    "DENY_ARM_VIOLATION", "critical",
                    "DpTrainingDenied arm references: "
                    + ", ".join(sorted(set(forbidden))),
                    AMPERE_REL, deny_line))

    # ---- 3. G5 stage selector: exact-token, deny-only today -----
    stage_info: Dict[str, object] = {
        "present": False, "exact_token": False, "deny_only": False,
        "token_1": None, "token_2": None,
    }
    stage_clear = False
    stage6_denied = False
    if ampere_text:
        if "nvwin_g5_stage.txt" not in ampere_text:
            findings.append(_finding(
                "STAGE_MISSING", "critical",
                "no nvwin_g5_stage.txt stage selector in ampere.rs "
                "(tree predates the exact-token G5 selector)",
                AMPERE_REL))
        else:
            stage_info["present"] = True
            sel_body = _function_body(ampere_text, "gate5_selector") or ""
            m1 = re.search(
                r"\[\s*b'1'\s*\]\s*=>\s*Gate5Selector::(\w+)", sel_body)
            m2 = re.search(
                r"\[\s*b'2'\s*\]\s*=>\s*Gate5Selector::(\w+)", sel_body)
            stage_info["token_1"] = m1.group(1) if m1 else None
            stage_info["token_2"] = m2.group(1) if m2 else None
            if not (m1 and m2):
                findings.append(_finding(
                    "STAGE_NOT_EXACT_TOKEN", "critical",
                    "stage parser is not exact single-token "
                    "([b'1']/[b'2'] slice match required); "
                    "prefix/first-byte parsing can smuggle stages",
                    AMPERE_REL))
            elif (m1.group(1), m2.group(1)) != ("RmOnly", "FullModeset"):
                findings.append(_finding(
                    "STAGE_SEMANTICS_DRIFT", "critical",
                    f"stage tokens map to {m1.group(1)}/{m2.group(1)}, "
                    "expected RmOnly/FullModeset", AMPERE_REL))
            else:
                stage_info["exact_token"] = True
            dispatch_body = (
                _function_body(ampere_text, "gate5_deny_dispatch") or "")
            forbidden_stage = [
                name for name in (
                    "ampere_evo_gates", "ampere_core_channel_legacy",
                ) if name in dispatch_body
            ]
            if "_kick(" in dispatch_body or "UPDATE" in dispatch_body \
                    or "write32" in dispatch_body:
                forbidden_stage.append("kick/UPDATE/write32 text")
            if forbidden_stage:
                findings.append(_finding(
                    "STAGE_ARM_VIOLATION", "critical",
                    "gate5_deny_dispatch references: "
                    + ", ".join(sorted(set(forbidden_stage)))
                    + " (stage dispatch must stay deny-only today)",
                    AMPERE_REL))
            permit_body = (
                _function_body(ampere_text, "hw_gate_decision") or "")
            permit_ok = bool(
                "opt_in_present: false" in permit_body
                and "opt_in_present: true" not in permit_body)
            if not permit_body:
                findings.append(_finding(
                    "STAGE_PERMIT_MISSING", "critical",
                    "hw_gate_decision not found; stage permit "
                    "construction cannot be verified deny-default",
                    AMPERE_REL))
            elif not permit_ok:
                findings.append(_finding(
                    "STAGE_PERMIT_GRANTED", "critical",
                    "hw_gate_decision does not construct deny "
                    "(opt_in_present must be false today)",
                    AMPERE_REL))
            # Proposed 6x tokens must fail closed today: no
            # [b'3']..[b'6'] arm may map anywhere but Disabled.
            granted_6x = []
            for tok in "3456":
                m6 = re.search(
                    r"\[\s*b'" + tok + r"'\s*\]\s*=>\s*Gate5Selector::(\w+)",
                    sel_body)
                if m6 and m6.group(1) != "Disabled":
                    granted_6x.append(f"{tok}->{m6.group(1)}")
            if granted_6x:
                findings.append(_finding(
                    "STAGE6_TOKEN_GRANTED", "critical",
                    "proposed 6x stage token(s) already map to an "
                    "executor variant today: " + ", ".join(granted_6x)
                    + " (6x must fail closed until an executor "
                    "ticket lands)", AMPERE_REL))
            stage6_denied = not granted_6x
            if stage6_denied and stage_info["exact_token"]:
                findings.append(_finding(
                    "STAGE6_DENIED", "info",
                    "proposed 6x tokens 3-6 fail closed (Disabled) "
                    "on this build", AMPERE_REL))
            stage_info["deny_only"] = bool(
                stage_info["exact_token"] and dispatch_body
                and not forbidden_stage and permit_ok)
            if stage_info["deny_only"]:
                findings.append(_finding(
                    "STAGE_DENY_ONLY", "info",
                    "exact-token stage selector present; dispatch "
                    "is deny-only today (no stage executor)",
                    AMPERE_REL))
            stage_clear = bool(stage_info["deny_only"])

    critical = [f for f in findings if f["severity"] == "critical"]
    return {
        "ok": not critical,
        "d2_clear": d2_clear,
        "stage_clear": stage_clear,
        "stage6_denied": stage6_denied,
        "stage_selector": stage_info,
        "root": str(root),
        "source_sha": source_sha,
        "digit_semantics": {str(k): v for k, v in sorted(semantics.items())},
        "default_action": default_action,
        "interlock_definition_ok": interlock_def_ok,
        "findings": findings,
        "not_verified": [
            "static text audit only; proves no runtime behavior",
            "no [VM] or [H] claim follows from this audit",
        ],
    }


def render_text(report: Dict[str, object]) -> str:
    lines = [
        "# Selector Audit (runbook §2.1 D2)",
        "",
        f"- Root: {report['root']}  Source SHA: {report['source_sha']}",
        f"- Digit semantics: {report['digit_semantics']} "
        f"(default: {report['default_action']})",
        f"- D2 clear: {report['d2_clear']}  "
        f"Stage clear: {report['stage_clear']}  "
        f"Overall ok: {report['ok']}",
        f"- Stage selector: {report['stage_selector']}",
        "",
        "## Findings",
        "",
    ]
    for finding in report["findings"]:  # type: ignore[attr-defined]
        where = finding["file"] or ""
        if finding["line"]:
            where += f":{finding['line']}"
        lines.append(
            f"- [{finding['severity']}] {finding['id']} ({where}): "
            f"{finding['detail']}")
    return "\n".join(lines) + "\n"


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Read-only deployed-source selector audit "
                    "(runbook §2.1 D2 precondition).")
    parser.add_argument("--root", default=str(REPO_ROOT),
                        help="source tree to audit (default: repo root)")
    parser.add_argument("--source-sha", default=None,
                        help="deployed source SHA to record verbatim")
    parser.add_argument("--json", action="store_true",
                        help="print JSON verdict")
    args = parser.parse_args(argv)

    root = Path(args.root)
    if not root.is_dir():
        print(f"error: --root {args.root} is not a directory",
              file=sys.stderr)
        return 2
    report = audit_source(root, source_sha=args.source_sha)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print(render_text(report))
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
