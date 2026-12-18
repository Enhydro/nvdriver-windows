#!/usr/bin/env python3
"""Gate isolation proof for legacy EVO and the deny-only G5 selector (stdlib only).

The EVO bring-up path in ``kernel-wddm/src/gsp_session/ampere.rs``
is driven by a runtime gate byte (``nvwin_evo_gate.txt``):
gate 1 = read-only diagnostics, gate 2 = channel allocation (no
UPDATE submitted), gate 3 = NOP kick, gate 4 = NOP + bare UPDATE,
gate 9 = legacy experiment. A future "gate 4a" selector value must
never reach EVO UPDATE submission or channel allocation — it is a
selector/diagnostic path, not a modeset path.

This audit proves that statically, against the current
``ampere_evo_gates`` structure, so it turns on automatically when
4a lands:

1. Dominance invariants in ``ampere_evo_gates``: the
   ``gate < 2`` early return must precede every channel-alloc call,
   and the ``gate < 3`` early return must precede every kick call.
2. Candidate-selector isolation: any gate-value branch that is not
   a known legacy value (``== N`` for N outside {0,1,2,3,4,9},
   ``>= N`` for N > 4, or a ``4A``-named constant) is treated as a
   4a-like selector. Its branch body plus same-file callees to
   depth 4 must contain no channel-alloc call, no ``*_kick*`` call,
   and no ``*update*`` call.
3. Gate-5 surface (when present): the ``nvwin_g5_stage.txt``
   selector file may only be read inside ``gate5_selector()``, which
   must parse by exact byte-slice tokens (``[b'1']`` / ``[b'2']``);
   the legacy ``nvwin_evo_gate.txt`` may only be read inside
   ``evo_gate()``. ``gate5_deny_dispatch()`` must consult
   ``G5MutationPermit``/``hw_gate`` and must not reach any mutating
   (alloc/kick/update) call within depth 4 — it is deny-only by
   design until a future executor lands behind the permit.

Findings are keyed by (file, fn, kind, detail) and diffed against
``tools/gate_isolation_baseline.json`` (shrink-only). When no
candidate selector exists yet the report records
``gate4a_present=false`` and passes on dominance alone — the check
arms itself the moment a 4a branch appears.

Usage:
    python3 tools/audit_gate_isolation.py [--root <dir>] [--json]
        [--markdown <path>] [--baseline <path>]
        [--write-baseline] [--strict]

``--markdown <path>`` writes the report backing
``docs/GATE_ISOLATION_AUDIT.md``. Exit 0 when there are no new
violations (or always when the baseline file is absent, for
WARN-only runner registration); ``--strict`` exits 1 on any new
violation or absent baseline.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional, Set, Tuple

REPO_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(Path(__file__).resolve().parent))

import audit_gate1_rm_controls as gate1_audit  # noqa: E402
import audit_model_wiring  # noqa: E402
from refactor2_logical_sources import is_r2_portion, read_text_for  # noqa: E402
from source_pin_registry import load_registry  # noqa: E402

KMD_SRC = Path("kernel-wddm/src")
DEFAULT_BASELINE = Path("tools/gate_isolation_baseline.json")
GATES_FN = "ampere_evo_gates"
KNOWN_GATE_VALUES = {0, 1, 2, 3, 4, 9}
MAX_DEPTH = 4

FN_RE = re.compile(
    r"(?m)^[ \t]*(?:pub(?:\s*\([^)]*\))?\s+)?(?:const\s+)?(?:unsafe\s+)?"
    r"(?:async\s+)?(?:extern\s+\"[^\"]*\"\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)"
)
CALL_RE = re.compile(r"([A-Za-z_][A-Za-z0-9_]*)\s*\(")
GATE_CMP_RE = re.compile(
    r"\bgate\s*(==|>=)\s*([A-Za-z_][A-Za-z0-9_]*|[0-9][0-9_]*)"
)
ALLOC_CALL_RE = re.compile(r"\b(self\.)?(ampere_evo_\w*alloc\w*)\s*\(")
KICK_CALL_RE = re.compile(r"\b(self\.)?(ampere_evo_kick)\s*\(")
MAX_TEXT_CHARS = 140

# Explicit gate-1 allocation allowlist. Every entry needs a justification;
# a new allocation (or a new class) reachable below gate 2 fails the proof.
GATE1_ALLOWED_ALLOCS = {
    ("ampere_display_probe", 0x0000): "RM client object for the read-only discovery path",
    ("ampere_display_probe", 0x0080): "RM device object for the read-only discovery path",
    ("ampere_display_probe", 0x2080): "RM subdevice object for the read-only discovery path",
    ("ampere_display_probe", 0x0073): "NV04_DISPLAY_COMMON object for the read-only queries",
    ("ampere_evo_root", 0xC670): "GA102_DISPLAY root for the NV5070 caps readback; the only display-class allocation",
}

# Functions reachable from ampere_display_probe that are not in the gate-1
# control audit's read-only function list. Each is justified below; adding a
# new reachable function without updating this set fails the proof.
GATE1_REACHABLE_ALLOW = {
    "ampere_rm_alloc_r570": "RM allocation relay; every call site/class is checked against GATE1_ALLOWED_ALLOCS",
    "ampere_rm_ctrl_r570": "RM control relay; every 0x... control ID is checked against the gate-1 READ-ONLY set",
    "ampere_rm_ctrl_r570_raw": "RM control relay (raw reply); control IDs are checked at the gate-1 call sites",
    "ampere_rpc_r570": "transport relay; issues no control of its own",
    "ampere_push_r570": "transport relay; stages only caller-built bytes",
    "ampere_display_instance_memory_setup": "mutating setup; guarded by the gate-1 instance-memory check below",
    "ampere_evo_register_pb": "mutating channel setup; reached only through ampere_evo_core_alloc behind the gate<2/permit guard",
    "ampere_evo_core_alloc": "gate<2 dominance checked in ampere_evo_gates",
    "ampere_evo_window_alloc": "gate<2 dominance checked in ampere_evo_gates",
    "ampere_evo_kick": "gate<3 dominance checked in ampere_evo_gates",
    "evo_kick_begin": "kick interlock bookkeeping; no hardware write",
    "evo_kick_end": "kick lock bookkeeping; no hardware write",
    "evo_mutation_permit": "permit consult; deny-by-default",
    "hw_gate_decision": "permit consult; deny-by-default",
    "gate5_deny_dispatch": "G5 deny-only dispatch; no executor",
    "gate5_selector": "exact-token selector parser",
    "evo_gate": "legacy selector parser",
    "consult": "G5 permit consult; deny-by-default",
    "fail": "error-return helper; no hardware write",
    "alloc": "local buffer helper; no RM class allocation",
    "read32": "BAR0 read helper",
    "write32": "BAR0 write helper; reached only through the guarded paths above",
    "scratch_u32": "scratch read helper",
}

ALLOC_CLASS_RE = re.compile(
    r"ampere_rm_alloc_r570\s*\(\s*bar0\s*,\s*\[([^\]]*)\]"
)


def _body_span(cleaned: str, sig_end: int) -> Tuple[int, int]:
    open_brace = cleaned.find("{", sig_end)
    semi = cleaned.find(";", sig_end)
    if open_brace < 0 or (0 <= semi < open_brace):
        return (-1, -1)
    depth = 0
    index = open_brace
    while index < len(cleaned):
        if cleaned[index] == "{":
            depth += 1
        elif cleaned[index] == "}":
            depth -= 1
            if depth == 0:
                return (open_brace, index + 1)
        index += 1
    return (open_brace, len(cleaned))


def _brace_block(text: str, open_brace: int) -> int:
    depth = 0
    index = open_brace
    while index < len(text):
        if text[index] == "{":
            depth += 1
        elif text[index] == "}":
            depth -= 1
            if depth == 0:
                return index + 1
        index += 1
    return len(text)


class GateFile:
    def __init__(self, root: Path, rel: str, raw: str, cleaned: str):
        self.rel = rel
        self.raw = raw
        self.raw_lines = raw.splitlines()
        self.cleaned = cleaned
        self.fns: Dict[str, Tuple[str, int]] = {}
        # (name, body_start, body_end) — offsets align raw<->cleaned
        # because the stripper blanks in place without resizing.
        self.spans: List[Tuple[str, int, int]] = []
        for match in FN_RE.finditer(raw):
            open_brace, body_end = _body_span(cleaned, match.end())
            if open_brace < 0:
                continue
            line = cleaned.count("\n", 0, match.start()) + 1
            self.fns[match.group(1)] = (cleaned[open_brace:body_end], line)
            self.spans.append((match.group(1), open_brace, body_end))

    def enclosing_fn(self, offset: int) -> str:
        for name, start, end in self.spans:
            if start <= offset < end:
                return name
        return ""

    def raw_body(self, fn_name: str) -> str:
        for name, start, end in self.spans:
            if name == fn_name:
                return self.raw[start:end]
        return ""


def find_gate_file(root: Path) -> Optional[GateFile]:
    """The kernel-wddm file defining ampere_evo_gates (sorted first)."""
    kmd_root = root / KMD_SRC
    if not kmd_root.is_dir():
        return None
    registry = load_registry(root)
    for path in sorted(kmd_root.rglob("*.rs")):
        if path.name == "tests.rs":
            continue
        rel = path.relative_to(root).as_posix()
        if is_r2_portion(registry, rel):
            continue
        raw = read_text_for(registry, root, path, errors="replace")
        if GATES_FN not in raw:
            continue
        cleaned = audit_model_wiring.strip_comments_and_strings(raw)
        gate = GateFile(root, rel, raw, cleaned)
        if GATES_FN in gate.fns:
            return gate
    return None


def _reachable_names(seed_text: str, gate: GateFile, depth: int = MAX_DEPTH) -> Set[str]:
    """Call names reachable from seed_text through same-file fns."""
    seen: Set[str] = set()
    frontier_texts = [seed_text]
    for _ in range(depth):
        next_texts: List[str] = []
        for text in frontier_texts:
            for name in CALL_RE.findall(text):
                if name in seen:
                    continue
                seen.add(name)
                if name in gate.fns:
                    next_texts.append(gate.fns[name][0])
        frontier_texts = next_texts
        if not frontier_texts:
            break
    return seen


def _is_forbidden_call(name: str) -> bool:
    lowered = name.lower()
    return (
        "alloc" in lowered
        and "evo" in lowered
        or name == "ampere_evo_kick"
        or "kick" in lowered and "evo" in lowered
        or "update" in lowered and "evo" in lowered
    )


def _guard_dominates(body: str, guard_literal: str, call_re: re.Pattern) -> Optional[bool]:
    """True if a `guard_literal ... return` precedes the first call."""
    guard = re.search(re.escape(guard_literal), body)
    call = call_re.search(body)
    if call is None:
        return True
    if guard is None:
        return False
    between = body[guard.start():call.start()]
    return re.search(r"\breturn\b", between) is not None


def _candidate_selectors(gate: GateFile) -> List[Dict[str, object]]:
    """4a-like gate branches: unknown == values, >=5, or 4A-named."""
    candidates: List[Dict[str, object]] = []
    for match in GATE_CMP_RE.finditer(gate.cleaned):
        op, token = match.group(1), match.group(2)
        is_4a_named = "4A" in token.upper() or "FOUR_A" in token.upper()
        numeric: Optional[int] = None
        try:
            numeric = int(token.replace("_", ""), 0)
        except ValueError:
            numeric = None
        if is_4a_named:
            candidate = True
        elif numeric is not None:
            candidate = (
                (op == "==" and numeric not in KNOWN_GATE_VALUES)
                or (op == ">=" and numeric > 4)
            )
        else:
            candidate = False
        if not candidate:
            continue
        brace = gate.cleaned.find("{", match.end())
        if brace < 0:
            continue
        end = _brace_block(gate.cleaned, brace)
        branch_text = gate.cleaned[brace:end]
        line = gate.cleaned.count("\n", 0, match.start()) + 1
        reachable = _reachable_names(branch_text, gate)
        forbidden = sorted(n for n in reachable if _is_forbidden_call(n))
        candidates.append(
            {
                "value": token,
                "op": op,
                "line": line,
                "forbidden_reachable": forbidden,
                "text": (
                    gate.raw_lines[line - 1].strip()[:MAX_TEXT_CHARS]
                    if 0 < line <= len(gate.raw_lines)
                    else ""
                ),
            }
        )
    return candidates


def gap_key(v: Dict[str, object]) -> str:
    return "|".join(
        [
            str(v.get("file", "")),
            str(v.get("fn", "")),
            str(v.get("kind", "")),
            str(v.get("detail", "")),
        ]
    )


def load_baseline(path: Path) -> Set[str]:
    data = json.loads(path.read_text(encoding="utf-8"))
    entries = data.get("gaps", []) if isinstance(data, dict) else []
    return {gap_key(e) for e in entries if isinstance(e, dict)}


def _normalize_hex(text: str) -> Optional[int]:
    try:
        return int(text.replace("_", ""), 16)
    except ValueError:
        return None


def _gate1_probe_proof(gate: GateFile) -> Dict[str, object]:
    """Structural gate-1 read-only proof.

    The gate-1 control audit owns the READ-ONLY control-ID list and the
    function allowlist. This proof closes the text-order gap: every function
    reachable from ``ampere_display_probe`` below gate 2 must either be in
    that allowlist or in ``GATE1_REACHABLE_ALLOW`` (with justification), every
    RM control literal must be outside ``MUTATING_IDS``, every allocation must
    match ``GATE1_ALLOWED_ALLOCS``, and the instance-memory/alloc/kick guards
    must dominate. Synthetic fixtures without ``ampere_display_probe`` skip.
    """
    result: Dict[str, object] = {
        "present": False,
        "functions": [],
        "reachable": [],
        "allocations": [],
        "violations": [],
    }
    if "ampere_display_probe" not in gate.fns:
        return result
    result["present"] = True
    present = [name for name in gate1_audit.GATE1_FUNCTIONS if name in gate.fns]
    result["functions"] = present
    violations: List[Dict[str, object]] = result["violations"]  # type: ignore[assignment]

    def add(kind: str, detail: str, fn: str) -> None:
        line = gate.fns.get(fn, ("", 1))[1]
        violations.append(
            {
                "file": gate.rel,
                "line": line,
                "fn": fn,
                "kind": kind,
                "detail": detail,
                "text": fn,
            }
        )

    for name in present:
        body = gate.fns[name][0]
        for literal in re.findall(
            r"0x(?=[0-9a-fA-F_]*[0-9a-fA-F])[0-9a-fA-F_]+", body
        ):
            control_id = _normalize_hex(literal)
            if control_id in gate1_audit.MUTATING_IDS:
                add(
                    "gate1_mutating_control",
                    f"{name} reaches mutating RM control {literal} "
                    f"({gate1_audit.MUTATING_IDS[control_id]})",
                    name,
                )
        for match in ALLOC_CLASS_RE.finditer(body):
            parts = [part.strip() for part in match.group(1).split(",")]
            if len(parts) < 4:
                add("gate1_allocation_shape", f"{name} has an unparseable allocation handles list", name)
                continue
            class_id = _normalize_hex(parts[3])
            allowed = GATE1_ALLOWED_ALLOCS.get((name, class_id if class_id is not None else -1))
            allocations = result["allocations"]  # type: ignore[assignment]
            allocations.append(
                {
                    "fn": name,
                    "class": f"0x{class_id:x}" if class_id is not None else parts[3],
                    "allowed": bool(allowed),
                    "justification": allowed or "",
                }
            )
            if not allowed:
                add(
                    "gate1_allocation_not_allowlisted",
                    f"{name} allocates class {parts[3]} without a gate-1 allowlist entry",
                    name,
                )

    probe_body = gate.fns["ampere_display_probe"][0]
    if not gate1_audit.instance_memory_guarded(probe_body):
        add(
            "gate1_instance_memory_unguarded",
            "display instance-memory setup is not gated below gate 2",
            "ampere_display_probe",
        )
    gates_body = gate.fns.get(GATES_FN, ("", 1))[0]
    if not _guard_dominates(gates_body, "gate < 2", ALLOC_CALL_RE):
        add(
            "gate1_alloc_not_dominated",
            "channel allocation is not dominated by the gate<2 return",
            GATES_FN,
        )
    if not _guard_dominates(gates_body, "gate < 3", KICK_CALL_RE):
        add(
            "gate1_kick_not_dominated",
            "EVO kick is not dominated by the gate<3 return",
            GATES_FN,
        )

    reachable = sorted(
        name
        for name in _reachable_names(probe_body, gate)
        if name in gate.fns and name != "ampere_display_probe"
    )
    result["reachable"] = reachable
    for name in reachable:
        if name in gate1_audit.GATE1_FUNCTIONS or name in GATE1_REACHABLE_ALLOW:
            continue
        add(
            "gate1_unlisted_reachable_function",
            f"{name} is reachable from the gate-1 probe but is not in the "
            "read-only function allowlist",
            name,
        )
    result["ok"] = not violations
    return result


def audit_gate_isolation(
    root: Optional[Path] = None,
    baseline_path: Optional[Path] = None,
) -> Dict[str, object]:
    """Prove gate dominance + 4a isolation under ``root``."""
    base = (root or REPO_ROOT).resolve()
    baseline_file = baseline_path or (base / DEFAULT_BASELINE)
    baseline_present = baseline_file.is_file()
    baseline_keys = load_baseline(baseline_file) if baseline_present else set()
    gate = find_gate_file(base)
    violations: List[Dict[str, object]] = []
    candidates: List[Dict[str, object]] = []
    alloc_dominated = kick_dominated = False
    gate_file_rel = ""
    mutation_permit_dominated = False
    gate9_closed = False
    selectors_distinct = False
    g5_present = False
    selector_reads: List[Dict[str, object]] = []
    deny_forbidden: List[str] = []
    if gate is None:
        violations.append(
            {
                "file": "",
                "line": 0,
                "fn": GATES_FN,
                "kind": "gates_fn_missing",
                "detail": "ampere_evo_gates not found in kernel-wddm/src",
                "text": "",
            }
        )
    else:
        gate_file_rel = gate.rel
        body, gates_line = gate.fns[GATES_FN]

        def add_violation(kind: str, detail: str, fn: str, line: int = 1) -> None:
            violations.append(
                {
                    "file": gate.rel,
                    "line": line,
                    "fn": fn,
                    "kind": kind,
                    "detail": detail,
                    "text": fn,
                }
            )

        probe = gate.fns.get("ampere_display_probe", ("", 1))[0]
        permit = gate.fns.get("evo_mutation_permit", ("", 1))[0]
        decision = gate.fns.get("hw_gate_decision", ("", 1))[0]
        model_path = base / "src/nvidia/src/gpu/display/evo_gate_model.rs"
        model = model_path.read_text(encoding="utf-8", errors="replace") if model_path.is_file() else ""
        # Synthetic dominance fixtures intentionally omit the kernel policy
        # and runtime dispatcher; apply the additional KMD integration proof
        # only when that policy exists in the audited repository.
        if model_path.is_file():
            permit_pos = probe.find("evo_mutation_permit(gate)")
            deny_pos = probe.find("if experimental && !mutation_allowed")
            deny_return = probe.find("return", deny_pos) if deny_pos >= 0 else -1
            mutating_sites = [
                pos
                for needle in ("ampere_display_instance_memory_setup", "ampere_evo_gates(")
                if (pos := probe.find(needle)) >= 0
            ]
            mutation_permit_dominated = bool(
                permit
                and "hw_gate_decision(gate)" in permit
                and "GateDecision::Deny" in permit
                and "evaluate_gate(&GateInputs" in decision
                and "opt_in_present: false" in decision
                and permit_pos >= 0
                and deny_pos > permit_pos
                and deny_return > deny_pos
                and mutating_sites
                and all(deny_return < pos for pos in mutating_sites)
            )
            if not mutation_permit_dominated:
                add_violation(
                    "mutation_permit_not_dominating",
                    "hw_gate deny-by-default must return before selector-controlled allocation/EVO paths",
                    "ampere_display_probe",
                    gate.fns.get("ampere_display_probe", ("", 1))[1],
                )

            gate9_closed = bool(
                "ampere_core_channel_legacy" not in gate.fns
                and "ampere_core_channel_legacy" not in probe
                and re.search(r"9\s*=>\s*EvoGateAction::LegacyExperimentDenied", model)
            )
            if not gate9_closed:
                add_violation(
                    "legacy_gate9_reachable",
                    "selector 9 must map to deny-only and have no legacy channel call path",
                    "ampere_display_probe",
                    gate.fns.get("ampere_display_probe", ("", 1))[1],
                )

            source_path = base / gate.rel
            source = source_path.read_text(encoding="utf-8", errors="replace")
            selectors_distinct = bool(
                'b"nvwin_evo_gate.txt"' in source
                and 'b"nvwin_g5_stage.txt"' in source
                and "Gate5Selector::RmOnly" in source
                and "Gate5Selector::FullModeset" in source
                and "match buf.as_slice()" in source
                and "struct G5MutationPermit" in source
                and "fn gate5_deny_dispatch(" in source
                and "Gate5Disposition::Denied" in source
                and "consult_gate6" in source
                and "requested_stage" in source
                and re.search(r"4\s*=>\s*EvoGateAction::LegacyBareUpdate", model)
                and re.search(r"5\s*=>\s*EvoGateAction::DpTrainingDenied", model)
                and re.search(r"9\s*=>\s*EvoGateAction::LegacyExperimentDenied", model)
                and "ampere_gate5_dispatch" not in source
            )
            if not selectors_distinct:
                add_violation(
                    "g5_selector_alias_or_enabled",
                    "G5 selector must be a separate deny-only file; legacy digit 4 remains distinct",
                    "gate5_selector",
                    1,
                )

        # Gate-5 surface confinement (runs whenever the G5 selector
        # surface is present in the gate file): selector files may
        # only be read inside their exact-token parser fns, the G5
        # parser must match whole-slice tokens, and the deny-only
        # dispatch must consult the mutation permit without reaching
        # any mutating alloc/kick/update call.
        g5_present = (
            "nvwin_g5_stage" in gate.raw or "gate5_selector" in gate.fns
        )
        selector_reads: List[Dict[str, object]] = []
        deny_forbidden: List[str] = []
        if g5_present:
            read_re = re.compile(
                r'load_driver_store_named\s*\(\s*b"(nvwin_g5_stage|nvwin_evo_gate)\.txt"'
            )
            parser_for = {
                "nvwin_g5_stage": "gate5_selector",
                "nvwin_evo_gate": "evo_gate",
            }
            for read_match in read_re.finditer(gate.raw):
                selector_key = read_match.group(1)
                enclosing = gate.enclosing_fn(read_match.start())
                line_no = gate.raw.count("\n", 0, read_match.start()) + 1
                selector_reads.append(
                    {
                        "selector": f"{selector_key}.txt",
                        "parser": parser_for[selector_key],
                        "enclosing_fn": enclosing,
                        "line": line_no,
                    }
                )
                if enclosing != parser_for[selector_key]:
                    add_violation(
                        "selector_read_outside_parser",
                        f"{selector_key}.txt read in {enclosing or '<module>'}",
                        enclosing or parser_for[selector_key],
                        line_no,
                    )
            if "gate5_selector" not in gate.fns:
                add_violation(
                    "selector_parser_missing",
                    "nvwin_g5_stage.txt referenced without gate5_selector()",
                    "gate5_selector",
                    1,
                )
            else:
                raw_body = gate.raw_body("gate5_selector")
                if not (
                    re.search(r"\[\s*b'1'\s*\]", raw_body)
                    and re.search(r"\[\s*b'2'\s*\]", raw_body)
                ):
                    add_violation(
                        "selector_not_exact_token",
                        "gate5_selector must match exact [b'1']/[b'2'] slice tokens",
                        "gate5_selector",
                        gate.fns["gate5_selector"][1],
                    )
            if "gate5_deny_dispatch" in gate.fns:
                dispatch_body, dispatch_line = gate.fns["gate5_deny_dispatch"]
                if "G5MutationPermit" not in dispatch_body and "hw_gate" not in dispatch_body:
                    add_violation(
                        "g5_dispatch_without_permit",
                        "gate5_deny_dispatch must consult G5MutationPermit/hw_gate",
                        "gate5_deny_dispatch",
                        dispatch_line,
                    )
                reachable = _reachable_names(dispatch_body, gate)
                deny_forbidden = sorted(
                    n for n in reachable if _is_forbidden_call(n)
                )
                for forbidden in deny_forbidden:
                    add_violation(
                        "g5_dispatch_reaches_mutating",
                        forbidden,
                        "gate5_deny_dispatch",
                        dispatch_line,
                    )

        gate1_proof = _gate1_probe_proof(gate)
        for violation in gate1_proof.get("violations", []):
            violations.append(violation)

        alloc_dominated = bool(
            _guard_dominates(body, "gate < 2", ALLOC_CALL_RE)
        )
        kick_dominated = bool(
            _guard_dominates(body, "gate < 3", KICK_CALL_RE)
        )
        if not alloc_dominated:
            violations.append(
                {
                    "file": gate.rel,
                    "line": gates_line,
                    "fn": GATES_FN,
                    "kind": "alloc_not_dominated",
                    "detail": "channel alloc not preceded by gate<2 return",
                    "text": GATES_FN,
                }
            )
        if not kick_dominated:
            violations.append(
                {
                    "file": gate.rel,
                    "line": gates_line,
                    "fn": GATES_FN,
                    "kind": "kick_not_dominated",
                    "detail": "evo kick not preceded by gate<3 return",
                    "text": GATES_FN,
                }
            )
        candidates = _candidate_selectors(gate)
        for candidate in candidates:
            for forbidden in candidate["forbidden_reachable"]:
                violations.append(
                    {
                        "file": gate.rel,
                        "line": int(candidate["line"]),
                        "fn": GATES_FN,
                        "kind": "gate4a_reaches_forbidden",
                        "detail": forbidden,
                        "text": str(candidate["text"]),
                    }
                )
    violations.sort(
        key=lambda v: (str(v["file"]), str(v["fn"]), str(v["kind"]), str(v["detail"]))
    )
    deduped: List[Dict[str, object]] = []
    seen: Set[str] = set()
    for violation in violations:
        key = gap_key(violation)
        if key not in seen:
            seen.add(key)
            deduped.append(violation)
    violations = deduped
    new_violations = [v for v in violations if gap_key(v) not in baseline_keys]
    baselined = [v for v in violations if gap_key(v) in baseline_keys]
    stale = sorted(baseline_keys - {gap_key(v) for v in violations})
    return {
        "ok": not new_violations,
        "root": str(base),
        "baseline_present": baseline_present,
        "baseline_file": baseline_file.relative_to(base).as_posix()
        if baseline_present
        else DEFAULT_BASELINE.as_posix(),
        "gate_file": gate_file_rel,
        "gate4a_present": bool(candidates),
        "gate4a_candidates": candidates,
        "dominance": {
            "alloc_dominated_by_gate_lt_2": alloc_dominated,
            "kick_dominated_by_gate_lt_3": kick_dominated,
        },
        "safety": {
            "mutation_permit_dominated": mutation_permit_dominated,
            "legacy_gate9_closed": gate9_closed,
            "g5_selector_distinct_deny_only": selectors_distinct,
        },
        "gate1_proof": gate1_proof,
        "g5": {
            "present": g5_present,
            "selector_reads": selector_reads,
            "deny_dispatch_forbidden_reachable": deny_forbidden,
        },
        "totals": {
            "violations": len(violations),
            "new_violations": len(new_violations),
            "baselined_violations": len(baselined),
            "baseline_stale": len(stale),
            "candidates": len(candidates),
        },
        "violations": violations,
        "new_violations": new_violations,
        "baselined_violations": baselined,
        "baseline_stale_keys": stale,
    }


def write_baseline(report: Dict[str, object], path: Path) -> int:
    """Write current violations as the new baseline (sorted, deduped)."""
    violations = report["violations"]
    assert isinstance(violations, list)
    by_key: Dict[str, Dict[str, object]] = {}
    for v in violations:
        entry = {
            "file": v["file"],
            "fn": v["fn"],
            "kind": v["kind"],
            "detail": v["detail"],
        }
        by_key[gap_key(entry)] = entry
    entries = [by_key[k] for k in sorted(by_key)]
    payload = {"version": 1, "gaps": entries}
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    return len(entries)


def render_markdown(report: Dict[str, object]) -> str:
    """Render the deterministic Markdown gate-isolation report."""
    totals = report["totals"]
    assert isinstance(totals, dict)
    dominance = report.get("dominance", {})
    safety = report.get("safety", {})
    lines = [
        "<!-- generated by tools/audit_gate_isolation.py -->",
        "",
        "# Gate-4a isolation audit",
        "",
        "Generated by `tools/audit_gate_isolation.py` (read-only, stdlib only).",
        "Regenerate with `python3 tools/audit_gate_isolation.py --markdown docs/GATE_ISOLATION_AUDIT.md`.",
        "Baseline: `tools/gate_isolation_baseline.json` (shrink-only).",
        "",
        "Static proof over `ampere_evo_gates` in `kernel-wddm/src/gsp_session/ampere.rs`:",
        "channel allocation is dominated by the `gate < 2` early return and ",
        "EVO kicks by the `gate < 3` early return. Any future 4a-like selector",
        "branch (unknown `gate ==` value, `gate >= 5`, or a `4A`-named constant)",
        "must not reach channel-alloc, kick, or UPDATE call sites within",
        "depth 4 — this check arms itself when such a branch lands.",
        "",
        f"Gate file: `{report['gate_file']}`. Gate-4a present: "
        f"{str(report['gate4a_present']).lower()} "
        f"({totals['candidates']} candidate selector(s)).",
        f"Dominance: alloc-by-gate<2 = {str(dominance.get('alloc_dominated_by_gate_lt_2')).lower()}, "
        f"kick-by-gate<3 = {str(dominance.get('kick_dominated_by_gate_lt_3')).lower()}.",
        f"Safety: hw_gate-before-mutation = {str(safety.get('mutation_permit_dominated')).lower()}, "
        f"legacy gate 9 closed = {str(safety.get('legacy_gate9_closed')).lower()}, "
        f"separate deny-only G5 selector = {str(safety.get('g5_selector_distinct_deny_only')).lower()}.",
        f"Gate-5 surface present: {str(report.get('g5', {}).get('present')).lower()}; "
        f"selector reads confined to exact-token parsers (see below); "
        f"deny-dispatch forbidden reachable: "
        f"{report.get('g5', {}).get('deny_dispatch_forbidden_reachable') or 'none'}.",
        "",
        f"Gate-1 structural proof: present={str(report.get('gate1_proof', {}).get('present')).lower()}, "
        f"read-only functions={len(report.get('gate1_proof', {}).get('functions') or [])}, "
        f"allowlisted allocations={sum(1 for a in (report.get('gate1_proof', {}).get('allocations') or []) if a.get('allowed'))}.",
        "",
        f"Totals: {totals['violations']} violations ({totals['baselined_violations']} baselined, "
        f"{totals['new_violations']} new, {totals['baseline_stale']} stale baseline entries).",
        "",
        "## Violations",
        "",
    ]
    for violation in report["violations"]:
        lines.append(
            f"- `{violation['file']}:{violation['line']}` `{violation['fn']}` "
            f"[{violation['kind']}] {violation['detail']}"
        )
    if not report["violations"]:
        lines.append("- none")
    lines += ["", "## Gate-4a candidates", ""]
    for candidate in report["gate4a_candidates"]:
        forbidden = ", ".join(candidate["forbidden_reachable"]) or "none"
        lines.append(
            f"- line {candidate['line']}: `gate {candidate['op']} {candidate['value']}` "
            f"reaches forbidden: {forbidden} — `{candidate['text']}`"
        )
    if not report["gate4a_candidates"]:
        lines.append("- none present in the current tree (check arms itself when 4a lands)")
    lines += ["", "## Gate-1 structural proof", ""]
    gate1 = report.get("gate1_proof", {})
    if not gate1.get("present"):
        lines.append("- not present in this fixture (synthetic trees without ampere_display_probe)")
    else:
        for alloc in gate1.get("allocations") or []:
            justification = alloc.get("justification") or ""
            lines.append(
                f"- allocation `{alloc['fn']}` class `{alloc['class']}`: "
                f"{'allowlisted' if alloc.get('allowed') else 'NOT ALLOWLISTED'}"
                f"{(' — ' + justification) if justification else ''}"
            )
        if not gate1.get("allocations"):
            lines.append("- no allocation call sites in the gate-1 function set")
    lines += ["", "## Gate-5 selector reads", ""]
    g5_reads = report.get("g5", {}).get("selector_reads") or []
    for read in g5_reads:
        lines.append(
            f"- line {read['line']}: `{read['selector']}` read in "
            f"`{read['enclosing_fn'] or '<module>'}` (parser: `{read['parser']}`)"
        )
    if not g5_reads:
        lines.append("- none")
    lines.append("")
    return "\n".join(lines)


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=REPO_ROOT)
    parser.add_argument("--json", action="store_true", help="print the JSON report")
    parser.add_argument("--markdown", type=Path, help="also write the Markdown report here")
    parser.add_argument("--baseline", type=Path, help="baseline JSON path override")
    parser.add_argument(
        "--write-baseline",
        action="store_true",
        help="rewrite the baseline from the current tree (shrinking only by review)",
    )
    parser.add_argument(
        "--strict",
        action="store_true",
        help="exit 1 on any new violation (or when the baseline is absent)",
    )
    args = parser.parse_args(argv)
    report = audit_gate_isolation(args.root, args.baseline)
    if args.write_baseline:
        target = args.baseline or (args.root.resolve() / DEFAULT_BASELINE)
        count = write_baseline(report, target)
        report = audit_gate_isolation(args.root, args.baseline)
        print(f"wrote baseline {target} ({count} violations)")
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
        verdict = "PASS" if report["ok"] else "FAIL"
        print(
            f"[{verdict}] gate isolation: gate4a_present={report['gate4a_present']} "
            f"candidates={totals['candidates']} violations={totals['violations']} "
            f"new={totals['new_violations']} stale_baseline={totals['baseline_stale']} "
            f"baseline_present={report['baseline_present']}"
        )
        for violation in report["new_violations"]:
            print(
                f"  [NEW] {violation['file']}:{violation['line']} {violation['fn']} "
                f"[{violation['kind']}] {violation['detail']}"
            )
    if args.strict and (report["new_violations"] or not report["baseline_present"]):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
