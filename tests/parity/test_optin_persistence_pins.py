#!/usr/bin/env python3
"""Pins for FLIP-6 opt-in persistence wiring (deny by default).

Source-needle pins for the enabling lock and FLIP-B6 review rulings:
- no production `opt_in_present: true` literal in `kernel-wddm/src` or
  `src/nvidia/src` outside `#[cfg(test)]`;
- ONE authoritative OptInState instance owned by PresentGate: load fills it,
  authorize mutates it, consult reads it; no external state handle;
- power-on/absent-load deny defaults and explicit-stage authorize only;
- separate authorization vs durable completion (`mark_stage_complete`);
- per-loaded-image mutation latch set immediately before mutation, kept
  across clear/restart/TDR, reset only at genuine image load;
- clear_gate6_permits (stop/TDR/surprise) clears authorization and advances
  the epoch while preserving latch/progress;
- `note_gate6_authorized` has a single production caller family in
  `optin_state.rs`'s PASSIVE authorize path; no escape/UMD/DDI/startup path
  reaches authorize;
- persistence ruling: Driver Store rejected, DriverRegKeyPersistentState
  TODO(OPEN: supported-baseline/API check) behind OptInStore, in-memory only;
- abrupt-boot/ack stays TODO(OPEN) deny; boot_kicks volatile/diagnostic and
  unknown boot identity denies.

Kernel tests cannot run on this host (E0152); these are `[A]` + pins and
the behavioral coverage is the core host suite `nv_win_core::optin_state`.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
KERNEL_SRC = ROOT / "kernel-wddm" / "src"
CORE_SRC = ROOT / "src" / "nvidia" / "src"

import sys
sys.path.insert(0, str(ROOT / "tools"))
from refactor2_logical_sources import is_r2_portion, read_logical_or_raw  # noqa: E402
from source_pin_registry import load_registry  # noqa: E402


def _read(rel: str) -> str:
    return read_logical_or_raw(ROOT, rel, encoding="utf-8")


def _strip_comments_and_strings(src: str) -> str:
    out: list[str] = []
    i = 0
    n = len(src)
    while i < n:
        c = src[i]
        if c == "/" and i + 1 < n and src[i + 1] == "/":
            j = src.find("\n", i)
            if j < 0:
                break
            out.append("\n")
            i = j + 1
        elif c == "/" and i + 1 < n and src[i + 1] == "*":
            depth = 1
            i += 2
            while i < n and depth:
                if src.startswith("/*", i):
                    depth += 1
                    i += 2
                elif src.startswith("*/", i):
                    depth -= 1
                    i += 2
                else:
                    if src[i] == "\n":
                        out.append("\n")
                    i += 1
        elif c == '"':
            out.append('""')
            i += 1
            while i < n:
                if src[i] == "\\":
                    i += 2
                elif src[i] == '"':
                    i += 1
                    break
                else:
                    if src[i] == "\n":
                        out.append("\n")
                    i += 1
        else:
            out.append(c)
            i += 1
    return "".join(out)


def _production_text(src: str) -> str:
    """Blank `#[cfg(test)]` items after stripping comments and strings."""
    cleaned = _strip_comments_and_strings(src)
    out = list(cleaned)
    marker = "#[cfg(test)]"
    search = 0
    while True:
        idx = cleaned.find(marker, search)
        if idx < 0:
            break
        i = idx + len(marker)
        paren = 0
        end = len(cleaned)
        while i < len(cleaned):
            ch = cleaned[i]
            if ch in "([":
                paren += 1
            elif ch in ")]":
                paren -= 1
            elif paren == 0 and ch == ";":
                end = i + 1
                break
            elif paren == 0 and ch == "{":
                depth = 1
                i += 1
                while i < len(cleaned) and depth:
                    if cleaned[i] == "{":
                        depth += 1
                    elif cleaned[i] == "}":
                        depth -= 1
                    i += 1
                end = i
                break
            i += 1
        for k in range(idx, end):
            if out[k] != "\n":
                out[k] = " "
        search = max(end, idx + len(marker))
    return "".join(out)


def _rust_files(root: Path) -> list[Path]:
    return sorted(root.rglob("*.rs"))


def _production_files(root: Path) -> list[Path]:
    files = []
    registry = load_registry(ROOT)
    for path in _rust_files(root):
        if path.name == "tests.rs" or "tests" in path.parts:
            continue
        if is_r2_portion(registry, path.relative_to(ROOT).as_posix()):
            continue
        files.append(path)
    return files


class OptInPersistencePinTests(unittest.TestCase):
    def setUp(self) -> None:
        self.present_gate = _read("kernel-wddm/src/dxgk/kmdod/present_gate.rs")
        self.kernel_optin_raw = _read("kernel-wddm/src/dxgk/kmdod/optin_state.rs")
        self.kernel_optin = _production_text(self.kernel_optin_raw)
        self.core_optin_raw = _read("src/nvidia/src/optin_state.rs")
        self.core_optin = _production_text(self.core_optin_raw)
        self.hw_gate = _read("src/nvidia/src/hw_gate.rs")

    def test_no_production_opt_in_true_literal(self) -> None:
        offenders: list[str] = []
        for base in (KERNEL_SRC, CORE_SRC):
            for path in _production_files(base):
                prod = _production_text(_read(path.relative_to(ROOT).as_posix()))
                if re.search(r"opt_in_present\s*:\s*true\b", prod):
                    offenders.append(str(path.relative_to(ROOT)))
        self.assertEqual(
            offenders,
            [],
            f"production opt_in_present: true literals: {offenders}",
        )

    def test_single_optin_state_owner_in_present_gate(self) -> None:
        # Exactly one OptInState field/instance, constructed only in
        # PresentGate::new; no second permit object and no external handle.
        self.assertEqual(self.present_gate.count("optin: OptInState,"), 1)
        self.assertEqual(self.present_gate.count("optin: OptInState::new()"), 1)
        self.assertNotIn("Gate6Permit", self.present_gate)
        self.assertNotIn("permit:", self.present_gate)
        self.assertIn("self.optin.consult_gate6(requested)", self.present_gate)
        self.assertIn("self.optin.load_into(record)", self.present_gate)
        self.assertIn("self.optin.validate_authorize(stage)", self.present_gate)
        self.assertIn("self.optin.note_authorized(stage)", self.present_gate)
        # Kernel seam only operates on &mut PresentGate, never on a separate
        # OptInState, and cannot return one.
        self.assertNotIn("-> OptInState", self.kernel_optin)
        self.assertNotIn("&mut OptInState", self.kernel_optin)
        self.assertIn("pub fn load(gate: &mut PresentGate", self.kernel_optin)
        self.assertIn(
            "pub fn authorize(gate: &mut PresentGate, stage: Gate6Stage)",
            self.kernel_optin,
        )
        self.assertIn("gate.load_optin(", self.kernel_optin)
        self.assertIn("gate.validate_gate6_authorize(stage)", self.kernel_optin)
        self.assertIn("gate.note_gate6_authorized(stage)", self.kernel_optin)
        self.assertIn("gate.mark_gate6_stage_complete(stage)", self.kernel_optin)
        self.assertIn("gate.note_optin_mutation_attempt()", self.kernel_optin)
        # Exactly one production OptInState construction across kernel-wddm.
        constructions = 0
        for path in _production_files(KERNEL_SRC):
            prod = _production_text(_read(path.relative_to(ROOT).as_posix()))
            constructions += prod.count("OptInState::new()")
        self.assertEqual(constructions, 1)

    def test_fresh_state_power_on_deny_and_explicit_stage(self) -> None:
        new_body = self.core_optin[
            self.core_optin.index("pub const fn new() -> Self") :
        ]
        new_body = new_body[: new_body.index("}")]
        for needle in (
            "opt_in_present: false",
            "lock_clear: false",
            "previous_boot_abrupt: false",
            "crash_acknowledged: false",
            "completed_stage: 0",
            "authorized_stage: 0",
            "attempted_this_load: false",
            "boot_kicks: 0",
            "boot_identity: None",
        ):
            self.assertIn(needle, new_body, needle)
        load_body = self.core_optin[self.core_optin.index("pub fn load_into(") :]
        load_body = load_body[: load_body.index("fn commit_load")]
        self.assertIn("*self = Self::new();", load_body)
        self.assertIn("record.is_valid()", load_body)
        self.assertIn("self.magic == OPTIN_RECORD_MAGIC", self.core_optin)
        self.assertIn("self.version == OPTIN_RECORD_VERSION", self.core_optin)
        self.assertIn(
            "self.completed_stage <= MAX_COMPLETED_STAGE", self.core_optin
        )
        self.assertIn(
            "pub fn authorize(&mut self, stage: Gate6Stage) -> GateDecision",
            self.core_optin,
        )
        validate = self.core_optin[
            self.core_optin.index("pub fn validate_authorize") :
        ]
        validate = validate[: validate.index("pub fn authorize")]
        no_optin = validate.index("Deny(DenyReason::NoOptIn)")
        stage_order = validate.index("next_gate6_stage_decision")
        self.assertLess(no_optin, stage_order)
        self.assertIn("if !self.opt_in_present", validate)
        authorize = self.core_optin[self.core_optin.index("pub fn authorize(") :]
        authorize = authorize[: authorize.index("pub fn note_authorized")]
        self.assertIn("if decision == GateDecision::Allow", authorize)
        self.assertIn("self.note_authorized(stage);", authorize)

    def test_authorization_separate_from_completion(self) -> None:
        note_body = self.core_optin[self.core_optin.index("pub fn note_authorized(") :]
        note_body = note_body[: note_body.index("pub fn mark_stage_complete")]
        self.assertNotIn("completed_stage", note_body)
        self.assertNotIn("attempted_this_load", note_body)
        complete_body = self.core_optin[
            self.core_optin.index("pub fn mark_stage_complete(") :
        ]
        complete_body = complete_body[: complete_body.index("pub fn note_mutation_attempt")]
        self.assertIn("self.completed_stage = stage.code();", complete_body)
        self.assertIn("self.authorized_stage = 0;", complete_body)
        self.assertIn("self.permit_epoch != self.current_epoch", complete_body)
        # completed_stage advances only in mark_stage_complete.
        production = self.core_optin
        set_completed = re.findall(
            r"self\.completed_stage\s*=\s*([^;]+);", production
        )
        self.assertEqual(set_completed, ["record.completed_stage", "stage.code()"])
        self.assertEqual(
            production.count("self.completed_stage = stage.code();"), 1
        )
        self.assertNotIn(
            "mark_stage_complete", self.core_optin[
                self.core_optin.index("pub fn authorize(") :
                self.core_optin.index("pub fn note_authorized(")
            ]
        )

    def test_present_gate_reads_optin_state_no_literals(self) -> None:
        self.assertNotIn("opt_in_present: false", self.present_gate)
        self.assertNotIn("opt_in_present: true", self.present_gate)
        self.assertNotIn("lock_clear: true", self.present_gate)
        self.assertNotIn("lock_clear: false", self.present_gate)
        self.assertIn("opt_in_present: self.optin.kick_opt_in_present()", self.present_gate)
        self.assertIn("self.optin.consult_gate6(requested)", self.present_gate)
        self.assertIn("optin: OptInState::new()", self.present_gate)
        # PresentGate no longer builds Gate6Inputs itself.
        self.assertNotIn("Gate6Inputs", self.present_gate)

    def test_latch_set_before_mutation_survives_restart_clear(self) -> None:
        # Latch reset site count: exactly one `attempted_this_load = false`
        # in production (OptInState::new -> genuine image load), one setter
        # (`note_mutation_attempt`), zero assignments in kernel production.
        self.assertEqual(
            len(re.findall(r"attempted_this_load:\s*false", self.core_optin)), 1
        )
        self.assertEqual(
            len(re.findall(r"self\.attempted_this_load = false", self.core_optin)), 0
        )
        self.assertEqual(
            len(re.findall(r"self\.attempted_this_load = true", self.core_optin)), 1
        )
        latch_fn = self.core_optin[
            self.core_optin.index("pub fn note_mutation_attempt(") :
        ]
        latch_fn = latch_fn[: latch_fn.index("pub fn consult_gate6")]
        self.assertIn("self.attempted_this_load = true;", latch_fn)
        # Latch is not set by authorize/completion/clear.
        for body_start, body_end in (
            ("pub fn authorize(", "pub fn note_authorized"),
            ("pub fn note_authorized(", "pub fn mark_stage_complete"),
            ("pub fn mark_stage_complete(", "pub fn note_mutation_attempt"),
            ("pub fn clear_all(", "impl Default"),
        ):
            body = self.core_optin[self.core_optin.index(body_start) :]
            body = body[: body.index(body_end)]
            self.assertNotIn("note_mutation_attempt", body, body_start)
        self.assertEqual(
            len(re.findall(r"attempted_this_load\s*=", self.kernel_optin)), 0
        )
        # reset_for_restart must NOT replace/reload the state (which would
        # drop the per-image latch): same instance + clear_all only.
        restart_body = self.present_gate[
            self.present_gate.index("pub fn reset_for_restart") :
        ]
        restart_body = restart_body[: restart_body.index("\n    }")]
        self.assertIn("self.optin.clear_all();", restart_body)
        for forbidden in (
            "OptInState::new",
            "Self::new",
            "load_into",
            "load_optin",
        ):
            self.assertNotIn(forbidden, restart_body, forbidden)
        # clear_all preserves latch and durable progress (no reset there).
        clear_body = self.core_optin[self.core_optin.index("pub fn clear_all(") :]
        clear_body = clear_body[: clear_body.index("impl Default")]
        self.assertNotIn("attempted_this_load", clear_body)
        self.assertNotIn("completed_stage", clear_body)

    def test_clear_on_stop_tdr_surprise_calls_optin_clear(self) -> None:
        self.assertGreaterEqual(self.present_gate.count("self.clear_gate6_permits();"), 3)
        clear_body = self.present_gate[self.present_gate.index("fn clear_gate6_permits") :]
        clear_body = clear_body[: clear_body.index("\n    }")]
        self.assertIn("self.optin.clear_all();", clear_body)
        optin_clear = self.core_optin[self.core_optin.index("pub fn clear_all(") :]
        optin_clear = optin_clear[: optin_clear.index("impl Default")]
        self.assertIn("self.validate_clear();", optin_clear)
        self.assertIn("self.commit_clear();", optin_clear)
        commit_clear = optin_clear[optin_clear.index("fn commit_clear") :]
        self.assertIn("self.authorized_stage = 0;", commit_clear)
        self.assertIn("self.current_epoch.saturating_add(1)", commit_clear)
        self.assertIn("self.permit_epoch = self.current_epoch;", commit_clear)

    def test_note_gate6_authorized_single_production_caller(self) -> None:
        defs = self.present_gate.count("pub fn note_gate6_authorized(")
        self.assertEqual(defs, 1)
        call_sites: list[tuple[str, int]] = []
        for path in _production_files(KERNEL_SRC):
            text = _production_text(_read(path.relative_to(ROOT).as_posix()))
            count = len(re.findall(r"\.note_gate6_authorized\s*\(", text))
            if count:
                call_sites.append((str(path.relative_to(ROOT)), count))
        self.assertEqual(
            call_sites,
            [("kernel-wddm/src/dxgk/kmdod/optin_state.rs", 1)],
        )
        self.assertIn("fn publish_authorization(", self.kernel_optin)
        self.assertIn("gate.note_gate6_authorized(stage);", self.kernel_optin)
        self.assertIn("PASSIVE_LEVEL authorize entry", self.kernel_optin_raw)
        self.assertIn("lock-held publish", self.kernel_optin_raw)

    def test_no_escape_umd_or_startup_path_reaches_authorize(self) -> None:
        # Only the optin seam (and PresentGate definitions) may reference
        # the authorize/load/latch/complete surface in production code.
        allowed = {
            "kernel-wddm/src/dxgk/kmdod/optin_state.rs",
            "kernel-wddm/src/dxgk/kmdod/present_gate.rs",
        }
        needles = (
            "optin_state::authorize",
            ".validate_gate6_authorize(",
            ".note_gate6_authorized(",
            ".load_optin(",
            ".mark_gate6_stage_complete(",
            ".note_optin_mutation_attempt(",
            "OptInState::",
        )
        offenders: list[str] = []
        for path in _production_files(KERNEL_SRC):
            rel = str(path.relative_to(ROOT))
            if rel in allowed:
                continue
            prod = _production_text(_read(path.relative_to(ROOT).as_posix()))
            for needle in needles:
                if needle in prod:
                    offenders.append(f"{rel}:{needle}")
        self.assertEqual(offenders, [])
        # UMD/escape files specifically: no authorize/optin surface at all.
        for rel in (
            "kernel-wddm/src/dxgk/umd_private.rs",
            "kernel-wddm/src/dxgk.rs",
            "kernel-wddm/src/gsp_session/ampere.rs",
        ):
            text = _production_text(_read(rel))
            for needle in (
                "optin_state",
                "OptInState",
                "note_gate6_authorized",
                "validate_gate6_authorize",
            ):
                self.assertNotIn(needle, text, f"{rel}:{needle}")
        # authorize itself has zero production callers (enabling locked).
        all_prod = "\n".join(
            _production_text(_read(p.relative_to(ROOT).as_posix()))
            for p in _production_files(KERNEL_SRC)
        )
        self.assertNotIn("optin_state::authorize", all_prod)
        self.assertEqual(
            len(re.findall(r"\.validate_gate6_authorize\s*\(", all_prod)), 1
        )

    def test_persistence_ruling_registry_todo_in_memory_only(self) -> None:
        for needle in (
            "Driver Store",
            "DriverRegKeyPersistentState",
            "TODO(OPEN: supported-baseline/API check)",
            "OptInStore",
            "InMemoryOptInStore",
            "record: None",
            "CRC is not authentication",
            "authenticated",
            "UMD/user escape",
        ):
            self.assertIn(needle, self.kernel_optin_raw, needle)
        # Ruling text lives in doc comments (stripped in self.kernel_optin).
        prod = self.kernel_optin
        for forbidden in (
            "load_driver_store_named",
            "ZwCreateFile",
            "ZwOpenFile",
            "ZwQueryValueKey",
            "IoOpenDriverRegistryKey(",
            "KeQuerySystemTime",
        ):
            self.assertNotIn(forbidden, prod, forbidden)
        self.assertIn("fn load_record(&self) -> Option<PersistedOptIn>", prod)
        self.assertIn("pub fn load(gate: &mut PresentGate, store: &impl OptInStore)", prod)
        self.assertEqual(prod.count("pub fn authorize("), 1)

    def test_abrupt_boot_and_boot_kicks_rulings_pinned(self) -> None:
        self.assertIn("TODO(OPEN)", self.kernel_optin_raw)
        self.assertIn("abrupt-boot", self.kernel_optin_raw)
        self.assertIn("explicit", self.kernel_optin_raw)
        # Persisted record cannot carry boot_kicks or a trusted identity.
        rec = self.core_optin[
            self.core_optin.index("pub struct PersistedOptIn") :
        ]
        rec = rec[: rec.index("impl PersistedOptIn")]
        self.assertNotIn("boot_kicks", rec)
        self.assertNotIn("boot_identity", rec)
        commit_load = self.core_optin[self.core_optin.index("fn commit_load") :]
        commit_load = commit_load[: commit_load.index("pub const fn opt_in_present")]
        self.assertNotIn("boot_kicks", commit_load)
        self.assertIn(
            "self.opt_in_present && self.boot_identity.is_some()",
            self.core_optin,
        )
        self.assertIn("self.optin.kick_opt_in_present()", self.present_gate)
        self.assertIn("boot_kicks: 0", self.core_optin)
        self.assertIn("boot_identity: None", self.core_optin)

    def test_stage_order_helper_and_predicates_unchanged(self) -> None:
        self.assertIn("pub const fn next_gate6_stage_decision(", self.hw_gate)
        self.assertIn("completed_stage.checked_add(1)", self.hw_gate)
        self.assertIn("pub const fn evaluate_gate(", self.hw_gate)
        self.assertIn("pub const fn evaluate_gate5(", self.hw_gate)
        self.assertIn("pub const fn evaluate_gate6(", self.hw_gate)
        # Permit state now lives in the single OptInState owner.
        self.assertNotIn("pub struct Gate6Permit", self.hw_gate)


if __name__ == "__main__":
    unittest.main()
