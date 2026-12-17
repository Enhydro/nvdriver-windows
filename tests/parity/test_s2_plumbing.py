#!/usr/bin/env python3
"""Parity pins for FLIP-2 S2 plumbing (arena, dispatch caller, handle binding).

Normalized-source pins (kernel glue cannot host-test; core predicates
are host-tested in `src/nvidia/src/gpu/display/scanout_register_model/
tests.rs`). They pin:

- the future S2 dispatch caller is consult-first (StaticScanout
  dominates the step-1 call) and is implemented as a validate-then-run
  function pair, with zero callers in kernel/DDI code today;
- the session allocates the S2 GMMU arena at the core bound with the
  existing coherent-DMA precedent, leaves None on failure (step-2
  refuses before touching the arena), and frees on release_dma;
- step 5 prefers the bound dxgkrnl handle over the planner id through
  the two-function identity pair, with the slot field initialized
  unbound and the setter/getter seam living in the dispatch module.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
KERNEL_SRC = ROOT / "kernel-wddm" / "src"


def _read(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")


def _normalized(text: str) -> str:
    no_strings = re.sub(r'"(?:\\.|[^"\\])*"', '""', text)
    no_comments = re.sub(r"//[^\n]*", "", no_strings)
    no_comments = re.sub(r"/\*.*?\*/", "", no_comments, flags=re.S)
    return re.sub(r"\s+", " ", no_comments).strip()


def _between(text: str, start: str, end: str) -> str:
    begin = text.index(start)
    stop = text.index(end, begin)
    return text[begin:stop]


class S2PlumbingTests(unittest.TestCase):
    def setUp(self) -> None:
        self.ampere = _normalized(_read("kernel-wddm/src/gsp_session/ampere.rs"))
        self.dispatch = _normalized(
            _read("kernel-wddm/src/gsp_session/ampere_s2_dispatch.rs")
        )
        self.session = _normalized(_read("kernel-wddm/src/gsp_session.rs"))
        self.steps = _normalized(_read("kernel-wddm/src/gsp_session/ampere_s2_steps.rs"))
        self.dxgk = _normalized(_read("kernel-wddm/src/dxgk.rs"))
        self.core = _normalized(
            _read("src/nvidia/src/gpu/display/scanout_register_model/mod.rs")
        )

    def test_dispatch_consults_first_and_splits_validate_then_run(self) -> None:
        validate = _between(
            self.dispatch,
            "fn ampere_s2_dispatch_allowed(",
            "fn ampere_s2_dispatch_run(",
        )
        self.assertIn(
            "consult_gate6(nv_win_core::hw_gate::Gate6Stage::StaticScanout) "
            "== nv_win_core::hw_gate::GateDecision::Allow",
            validate,
        )
        run = _between(
            self.dispatch,
            "fn ampere_s2_dispatch_run(",
            "pub fn ampere_s2_dispatch(",
        )
        self.assertIn(
            "session.ampere_s2_register_scanout(gate, state, cap, request)", run
        )
        entry = _between(
            self.dispatch,
            "pub fn ampere_s2_dispatch(",
            "pub(crate) fn ampere_s2_bind_dxgkrnl_handle(",
        )
        for needle in (
            "session: &mut GspRuntimeSession",
            "gate: &PresentGate",
            "state: &mut VblankChainState",
            "cap: &mut dyn S2StepIo",
            "request: &S2RegisterRequest",
        ):
            self.assertIn(needle, entry, needle)
        allowed_at = entry.index("ampere_s2_dispatch_allowed(gate)")
        deny_at = entry.index("return 2;")
        run_at = entry.index(
            "ampere_s2_dispatch_run(session, gate, state, cap, request)"
        )
        self.assertLess(allowed_at, deny_at)
        self.assertLess(deny_at, run_at)

        executor = _between(
            self.ampere,
            "pub(super) fn ampere_s2_register_scanout(",
            "fn ampere_s2_step1_alloc_pin(",
        )
        consult_at = executor.index(
            "consult_gate6(nv_win_core::hw_gate::Gate6Stage::StaticScanout)"
        )
        self.assertIn("GateDecision::Allow", executor)
        step1_at = executor.index("ampere_s2_step1_alloc_pin(state, request)")
        self.assertLess(consult_at, step1_at)

    def test_dispatch_has_zero_kernel_or_ddi_callers(self) -> None:
        for needle in (
            "ampere_s2_dispatch(",
            "ampere_s2_bind_dxgkrnl_handle(",
            "ampere_s2_dxgkrnl_handle(",
        ):
            self.assertNotIn(needle, self.dxgk, needle)
            for path in sorted(KERNEL_SRC.rglob("*.rs")):
                if path.name == "ampere_s2_dispatch.rs":
                    continue
                normalized = _normalized(path.read_text(encoding="utf-8"))
                self.assertNotIn(
                    needle,
                    normalized,
                    f"{needle} has an unexpected caller in {path.relative_to(ROOT)}",
                )
        self.assertIn("mod ampere_s2_dispatch;", self.session)

    def test_arena_allocated_at_core_bound_and_none_on_failure(self) -> None:
        helper = _between(
            self.session,
            "fn alloc_s2_arena() -> Option<DmaAllocation>",
            "pub struct GspRuntimeSession",
        )
        self.assertIn(
            "nv_win_core::gpu::display::scanout_register_model::S2_ARENA_BYTES",
            helper,
        )
        self.assertRegex(
            helper,
            r"DmaAllocation::alloc_coherent\(bytes, 0xffff_ffff\)\s*"
            r"\.or_else\(\|\|\s*DmaAllocation::alloc_coherent"
            r"\(bytes, DEFAULT_DMA_MAX_PHYS\)\)",
        )
        self.assertIn("-> Option<DmaAllocation>", helper)

    def test_step2_refuses_without_arena_before_any_access(self) -> None:
        # Arena allocation failure must store None (never Some): the
        # setup stores the fallible Option directly, so absence stays
        # a fail-closed step-2 refusal before any arena access.
        self.assertEqual(self.session.count("self.s2_arena_dma = alloc_s2_arena();"), 1)
        self.assertEqual(self.ampere.count("self.s2_arena_dma = alloc_s2_arena();"), 2)
        for text in (self.session, self.ampere):
            self.assertNotIn("Some(alloc_s2_arena", text)
            self.assertNotIn("s2_arena_dma.unwrap", text)
        body = _between(
            self.steps,
            "pub(crate) fn ampere_s2_step2_impl(",
            "pub(crate) fn ampere_s2_step3_impl(",
        )
        guard_at = body.index("if self.s2_arena_dma.is_none() { return 2; }")
        arena_at = body.index("arena_dma.as_bytes_mut()")
        self.assertLess(guard_at, arena_at)
        self.assertIn("let Some(arena_dma) = self.s2_arena_dma.as_mut() else { return 2; }", body)

    def test_arena_freed_on_existing_release_path(self) -> None:
        release = _between(
            self.session,
            "pub fn release_dma(&mut self) {",
            "pub unsafe fn destroy(",
        )
        self.assertIn(
            "if let Some(mut d) = self.s2_arena_dma.take() { d.free(); }", release
        )

    def test_step5_prefers_bound_handle_over_planner_id(self) -> None:
        step5 = _between(
            self.ampere,
            "fn ampere_s2_step5_register(",
            "fn ampere_s2_step5_apply_identity(",
        )
        apply_at = step5.index(
            "ampere_s2_step5_apply_identity(&mut backing, slot.dxgkrnl_handle, slot.alloc.id);"
        )
        register_at = step5.index(
            "crate::vblank_chain::register_buffer(state, request.slot, backing)"
        )
        self.assertLess(apply_at, register_at)

        apply_fn = _between(
            self.ampere,
            "fn ampere_s2_step5_apply_identity(",
            "fn ampere_s2_step5_alloc_id(",
        )
        self.assertIn(
            "backing.alloc_id = ampere_s2_step5_alloc_id(dxgkrnl_handle, planner_id);",
            apply_fn,
        )
        alloc_fn = self.ampere[self.ampere.index("fn ampere_s2_step5_alloc_id("):]
        self.assertRegex(
            alloc_fn,
            r"preferred_alloc_id\(\s*dxgkrnl_handle,\s*u64::from\(planner_id\),?\s*\)",
        )

        # Core predicate: bound dxgkrnl handle wins, zero falls back.
        self.assertIn(
            "pub const fn preferred_alloc_id(dxgkrnl_handle: u64, planner_id: u64) -> u64 { "
            "if dxgkrnl_handle != 0 { dxgkrnl_handle } else { planner_id } }",
            self.core,
        )

    def test_handle_slot_field_init_and_setter_getter_seam(self) -> None:
        self.assertIn("pub dxgkrnl_handle: u64", self.session)
        self.assertIn("dxgkrnl_handle: 0", self.ampere)
        setter = _between(
            self.dispatch,
            "pub(crate) fn ampere_s2_bind_dxgkrnl_handle(",
            "pub(crate) fn ampere_s2_dxgkrnl_handle(",
        )
        self.assertIn("bind_dxgkrnl_handle(&mut state.dxgkrnl_handle, handle)", setter)
        self.assertIn("return Err(RegisterError::BadSlot);", setter)
        getter = self.dispatch[self.dispatch.index("pub(crate) fn ampere_s2_dxgkrnl_handle("):]
        self.assertIn(".map(|s| s.dxgkrnl_handle)", getter)
        self.assertIn(".unwrap_or(0)", getter)


if __name__ == "__main__":
    unittest.main()
