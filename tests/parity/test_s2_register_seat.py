#!/usr/bin/env python3
"""Pins for the S2 register seat and FLIP-3 steps 2-3 capability/teardown.

Normalized-source pins (kernel glue cannot host-test): the S2
executor consults the StaticScanout gate before step 1, runs steps
2-3 before step 5, and the promoted step 5 registers the
presenter-built backing and marks it resident, unregistering on
resident failure. Per-function pins replace the whole-skeleton
denylist (plan s10.2): step 2 derives arch from the session and calls
the core plan before any arena direct write / BAR write; step 3
carries the NV01_CONTEXT_DMA alloc + 0x20102 bind via the landed
encoders with no register/resident calls in the slice; teardown is
execute-then-apply over the core walker. Behavioral proof remains
the Windows-gate kernel tests plus core host tests, not this pin.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

import sys
sys.path.insert(0, str(ROOT / "tools"))
from refactor2_logical_sources import read_logical_or_raw  # noqa: E402


def _read(rel: str) -> str:
    return read_logical_or_raw(ROOT, rel, encoding="utf-8")


def _normalized(text: str) -> str:
    no_strings = re.sub(r'"(?:\\.|[^"\\])*"', '""', text)
    no_comments = re.sub(r"//[^\n]*", "", no_strings)
    no_comments = re.sub(r"/\*.*?\*/", "", no_comments, flags=re.S)
    return re.sub(r"\s+", " ", no_comments).strip()


def _between(text: str, start: str, end: str) -> str:
    begin = text.index(start)
    stop = text.index(end, begin)
    return text[begin:stop]


class S2RegisterSeatTests(unittest.TestCase):
    def setUp(self) -> None:
        self.ampere = _read("kernel-wddm/src/gsp_session/ampere.rs")
        self.vblank = _read("kernel-wddm/src/vblank_chain.rs")
        self.steps_raw = _read("kernel-wddm/src/gsp_session/ampere_s2_steps.rs")
        self.steps = _normalized(self.steps_raw)
        self.teardown = _normalized(
            _read("kernel-wddm/src/gsp_session/ampere_s2_teardown.rs")
        )

    def test_executor_gate_first_and_step_order(self) -> None:
        body = self.ampere[self.ampere.index("fn ampere_s2_register_scanout"):]
        consult = body.index("consult_gate6(nv_win_core::hw_gate::Gate6Stage::StaticScanout)")
        step1 = body.index("ampere_s2_step1_alloc_pin(state, request)")
        step2 = body.index("ampere_s2_step2_gmmu_map(cap, request)")
        step3 = body.index("ampere_s2_step3_ctxdma_bind(cap, request)")
        step5 = body.index("ampere_s2_step5_register(state, request)")
        self.assertLess(consult, step1)
        self.assertLess(step1, step2)
        self.assertLess(step2, step3)
        self.assertLess(step3, step5)

    def test_exactly_four_executor_undo_sites(self) -> None:
        body = self.ampere[self.ampere.index("fn ampere_s2_register_scanout"):]
        body = body[: body.index("\n    }\n")]
        self.assertEqual(
            body.count("ampere_s2_step1_undo(cap, state, request.slot)"), 4
        )

    def test_step5_registers_then_resident_with_unregister_rollback(self) -> None:
        body = self.ampere[self.ampere.index("fn ampere_s2_step5_register"):]
        body = body[: body.index("\n}\n")]
        compact = "".join(body.split())
        self.assertIn("registration_alloc_id(slot.dxgk_handle", compact)
        self.assertNotIn("backing.alloc_id=", compact)
        self.assertNotIn("request.dxgk_allocation_handle", compact)
        backing = compact.index("plan_registration_backing")
        slot_alloc = compact.index("&slot.alloc")
        identity = compact.index("registration_alloc_id(slot.dxgk_handle")
        register = compact.index(
            "vblank_chain::register_buffer(state,request.slot,"
            "dxgk_handle,backing"
        )
        resident = compact.index(
            "vblank_chain::note_buffer_resident(state,request.slot,true)"
        )
        unregister = compact.index(
            "vblank_chain::unregister_buffer(state,request.slot)"
        )
        self.assertLess(identity, register)
        self.assertLess(backing, register)
        self.assertLess(slot_alloc, register)
        self.assertLess(register, resident)
        self.assertLess(resident, unregister)

    def test_unregister_wrapper_exists(self) -> None:
        self.assertIn("pub fn unregister_buffer(", self.vblank)

    def test_step2_core_plan_arch_from_session_no_direct_writes(self) -> None:
        step2 = _normalized(
            _between(
                self.steps_raw,
                "pub(crate) fn ampere_s2_step2_impl(",
                "pub(crate) fn ampere_s2_step3_impl(",
            )
        )
        arch_at = step2.index("ampere_s2_scanout_arch()")
        plan_at = step2.index("step2_gmmu_map(")
        self.assertLess(arch_at, plan_at)
        self.assertNotIn("PageTableBuilder::new(", step2)
        self.assertNotIn("V3PageTableBuilder::new(", step2)
        for forbidden in (
            ".write32(",
            "ptr::write",
            "register_buffer(",
            "note_buffer_resident(",
            "note_notifier_binding(",
            "MmMapLockedPages",
            "arena[",
            "arena_bytes[",
        ):
            self.assertNotIn(forbidden, step2, forbidden)

    def test_step3_slice_ctxdma_alloc_bind_via_encoders(self) -> None:
        step3 = _normalized(
            _between(
                self.steps_raw,
                "fn alloc_surface_ctxdma(",
                "fn ampere_s2_clear_arena(",
            )
        )
        for needle in (
            "NV01_CONTEXT_DMA",
            "NV0002_CTRL_CMD_BIND_CONTEXTDMA",
            "CtxDmaAllocParams",
            "encode_ctxdma_bind",
            "ampere_rm_alloc_r570",
            "ampere_rm_ctrl_r570",
            "ampere_rm_free_r570",
            "step3_ctxdma_bind(",
        ):
            self.assertIn(needle, step3, needle)
        for forbidden in (
            "register_buffer(",
            "note_buffer_resident(",
            "note_notifier_binding(",
            ".write32(",
            "ptr::write",
        ):
            self.assertNotIn(forbidden, step3, forbidden)

    def test_validate_then_issue_split_for_each_capability_op(self) -> None:
        for fn_name in (
            "fn validate_root_pa(",
            "fn install_gmmu_root_issue(",
            "fn validate_ctxdma_alloc_args(",
            "fn alloc_surface_ctxdma_issue(",
            "fn validate_ctxdma_bind_args(",
            "fn bind_ctxdma_issue(",
            "fn validate_ctxdma_free_args(",
            "fn free_ctxdma_issue(",
        ):
            self.assertIn(fn_name, self.steps, fn_name)
        for call in (
            "validate_root_pa(root_pa)?; self.install_gmmu_root_issue(root_pa)",
            "validate_ctxdma_alloc_args(pa, size, flags, limit_inclusive)?;",
            "validate_ctxdma_bind_args(ctxdma, channel, client, live)?;",
            "self.bind_ctxdma_issue(ctxdma, channel, client)",
            "validate_ctxdma_free_args(ctxdma, client, live)?;",
            "self.free_ctxdma_issue(ctxdma, client)",
        ):
            self.assertIn(call, self.steps, call)

    def test_teardown_seat_execute_then_apply(self) -> None:
        self.assertIn("next_teardown_action(", self.teardown)
        self.assertIn("execute_teardown_action(", self.teardown)
        self.assertIn("apply_teardown_action(", self.teardown)
        self.assertLess(
            self.teardown.index("if !execute_teardown_action(session, cap, chain, action)"),
            self.teardown.index("apply_teardown_action(model, event, action)"),
        )
        for needle in (
            "cap.free_ctxdma(",
            "ampere_s2_clear_arena(",
            "planner.free(handle).is_ok()",
            "TeardownEvent::TdrReset",
        ):
            self.assertIn(needle, self.teardown, needle)
        self.assertNotIn("zero_arena", self.teardown)
        undo = _normalized(
            _between(
                self.ampere,
                "fn ampere_s2_step1_undo(",
                "fn ampere_s2_step2_gmmu_map(",
            )
        )
        self.assertIn(
            "super::ampere_s2_teardown::ampere_s2_teardown_slot(self, cap, state, slot)",
            undo,
        )


if __name__ == "__main__":
    unittest.main()
