#!/usr/bin/env python3
"""Pins for FLIP-6 opt-in persistence wiring (deny by default).

Source-needle pins for the enabling lock:
- no production `opt_in_present: true` literal in `kernel-wddm/src` or
  `src/nvidia/src` outside `#[cfg(test)]`;
- power-on/absent-load deny defaults and explicit-stage authorize only;
- `present_gate` reads both consults from the KMD `OptInState`;
- `clear_gate6_permits` (stop/TDR/surprise) clears opt-in state and the
  core clear advances the epoch (stale-permit pin);
- `note_gate6_authorized` has a single production caller family in
  `optin_state.rs`'s PASSIVE authorize path;
- the abrupt-boot/ack signal stays an explicit `TODO(OPEN)` with no
  invented registry/file probe, and the persistence seam is in-memory only.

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


def _read(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")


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


class OptInPersistencePinTests(unittest.TestCase):
    def setUp(self) -> None:
        self.present_gate = _read("kernel-wddm/src/dxgk/kmdod/present_gate.rs")
        self.kernel_optin = _read("kernel-wddm/src/dxgk/kmdod/optin_state.rs")
        self.core_optin = _read("src/nvidia/src/optin_state.rs")
        self.hw_gate = _read("src/nvidia/src/hw_gate.rs")

    def test_no_production_opt_in_true_literal(self) -> None:
        offenders: list[str] = []
        for base in (KERNEL_SRC, CORE_SRC):
            for path in _rust_files(base):
                if path.name == "tests.rs" or "tests" in path.parts:
                    continue
                prod = _production_text(path.read_text(encoding="utf-8"))
                if re.search(r"opt_in_present\s*:\s*true\b", prod):
                    offenders.append(str(path.relative_to(ROOT)))
        self.assertEqual(
            offenders,
            [],
            f"production opt_in_present: true literals: {offenders}",
        )

    def test_fresh_state_power_on_deny_and_explicit_stage(self) -> None:
        # Power-on deny values live in core `OptInState::new`.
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
            "attempted_this_load: false",
            "boot_kicks: 0",
        ):
            self.assertIn(needle, new_body, needle)
        # load always starts from deny and only applies a validated record.
        load_body = self.core_optin[self.core_optin.index("pub fn load(") :]
        load_body = load_body[: load_body.index("fn commit_load")]
        self.assertIn("let mut state = Self::new();", load_body)
        self.assertIn("record.is_valid()", load_body)
        self.assertIn("self.magic == OPTIN_RECORD_MAGIC", self.core_optin)
        self.assertIn("self.version == OPTIN_RECORD_VERSION", self.core_optin)
        self.assertIn(
            "self.completed_stage <= MAX_COMPLETED_STAGE", self.core_optin
        )
        # No zero-argument path to Allow: authorize takes an explicit
        # Gate6Stage, validates opt-in/lock/ack before the stage ladder.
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
        # authorize commits only on Allow (validate-then-commit).
        authorize = self.core_optin[self.core_optin.index("pub fn authorize(") :]
        authorize = authorize[: authorize.index("fn commit_authorize")]
        self.assertIn("if decision == GateDecision::Allow", authorize)
        self.assertIn("self.commit_authorize(stage);", authorize)

    def test_present_gate_reads_optin_state_no_literals(self) -> None:
        self.assertNotIn("opt_in_present: false", self.present_gate)
        self.assertNotIn("opt_in_present: true", self.present_gate)
        self.assertNotIn("lock_clear: true", self.present_gate)
        self.assertEqual(
            self.present_gate.count("self.optin.opt_in_present()"), 2
        )
        self.assertIn("opt_in_present: self.optin.opt_in_present()", self.present_gate)
        self.assertIn("lock_clear: self.optin.lock_clear()", self.present_gate)
        self.assertIn(
            "previous_boot_abrupt: self.optin.previous_boot_abrupt()",
            self.present_gate,
        )
        self.assertIn(
            "crash_acknowledged: self.optin.crash_acknowledged()",
            self.present_gate,
        )
        self.assertIn("self.permit.authorized_stage()", self.present_gate)
        self.assertIn("self.permit.permit_epoch()", self.present_gate)
        self.assertIn("self.permit.current_epoch()", self.present_gate)
        # Power-on fresh optin + permit deny state.
        self.assertIn("optin: OptInState::new()", self.present_gate)
        self.assertIn("permit: Gate6Permit::new()", self.present_gate)

    def test_clear_on_stop_tdr_surprise_calls_optin_clear(self) -> None:
        self.assertGreaterEqual(self.present_gate.count("self.clear_gate6_permits();"), 3)
        clear_body = self.present_gate[self.present_gate.index("fn clear_gate6_permits") :]
        clear_body = clear_body[: clear_body.index("\n    }")]
        self.assertIn("self.permit.clear();", clear_body)
        self.assertIn("self.optin.clear_all();", clear_body)
        # Core clear advances the epoch (stale-permit mutant guard) and
        # OptInState clear resets to deny.
        permit_clear = self.hw_gate[self.hw_gate.index("pub fn clear(&mut self)") :]
        permit_clear = permit_clear[: permit_clear.index("pub const fn authorized_stage")]
        self.assertIn("self.authorized_stage = 0;", permit_clear)
        self.assertIn("self.current_epoch.saturating_add(1)", permit_clear)
        optin_clear = self.core_optin[self.core_optin.index("pub fn clear_all(") :]
        optin_clear = optin_clear[: optin_clear.index("fn validate_clear")]
        self.assertIn("self.validate_clear();", optin_clear)
        self.assertIn("self.commit_clear();", optin_clear)

    def test_note_gate6_authorized_single_production_caller(self) -> None:
        defs = self.present_gate.count("pub fn note_gate6_authorized(")
        self.assertEqual(defs, 1)
        call_sites: list[tuple[str, int]] = []
        for path in _rust_files(KERNEL_SRC):
            text = _production_text(path.read_text(encoding="utf-8"))
            count = len(re.findall(r"\.note_gate6_authorized\s*\(", text))
            if count:
                call_sites.append((str(path.relative_to(ROOT)), count))
        self.assertEqual(
            call_sites,
            [("kernel-wddm/src/dxgk/kmdod/optin_state.rs", 1)],
        )
        self.assertIn("fn publish_authorization(", self.kernel_optin)
        self.assertIn("gate.note_gate6_authorized(stage);", self.kernel_optin)
        # PASSIVE entry documents lock-held brief publish only.
        self.assertIn("PASSIVE_LEVEL authorize entry", self.kernel_optin)
        self.assertIn("lock-held publish", self.kernel_optin)

    def test_abrupt_boot_signal_open_and_in_memory_store_only(self) -> None:
        self.assertIn("TODO(OPEN)", self.kernel_optin)
        self.assertIn("pub trait OptInStore", self.kernel_optin)
        self.assertIn("pub struct InMemoryOptInStore", self.kernel_optin)
        store_new = self.kernel_optin[self.kernel_optin.index("pub const fn new() -> Self") :]
        store_new = store_new[: store_new.index("}")]
        self.assertIn("record: None", store_new)
        self.assertIn("fn load(store: &impl OptInStore) -> OptInState", self.kernel_optin)
        for forbidden in (
            "load_driver_store_named",
            "ZwCreateFile",
            "ZwOpenFile",
            "ZwQueryValueKey",
            "KeQuerySystemTime",
        ):
            self.assertNotIn(forbidden, self.kernel_optin, forbidden)

    def test_stage_order_helper_and_predicates_unchanged(self) -> None:
        self.assertIn(
            "pub const fn next_gate6_stage_decision(", self.hw_gate
        )
        self.assertIn("completed_stage.checked_add(1)", self.hw_gate)
        # Existing predicate signatures/needles stay intact.
        self.assertIn("pub const fn evaluate_gate(", self.hw_gate)
        self.assertIn("pub const fn evaluate_gate5(", self.hw_gate)
        self.assertIn("pub const fn evaluate_gate6(", self.hw_gate)
        self.assertIn("pub struct Gate6Permit", self.hw_gate)
        self.assertIn("pub const fn new() -> Self", self.hw_gate)


if __name__ == "__main__":
    unittest.main()
