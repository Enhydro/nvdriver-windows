#!/usr/bin/env python3
"""Pins for the S2 register seat (impl/s2-register-seat).

Normalized-source pins (kernel glue cannot host-test): the S2
executor consults the StaticScanout gate before step 1, runs
steps 2-3 before step 5, and the promoted step 5 registers the
presenter-built backing and marks it resident, unregistering
on resident failure. Behavioral proof remains the Windows-gate
kernel tests plus core flip-chain tests, not this pin.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def _read(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")


class S2RegisterSeatTests(unittest.TestCase):
    def setUp(self) -> None:
        self.ampere = _read("kernel-wddm/src/gsp_session/ampere.rs")
        self.vblank = _read("kernel-wddm/src/vblank_chain.rs")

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


if __name__ == "__main__":
    unittest.main()
