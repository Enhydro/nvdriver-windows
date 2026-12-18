#!/usr/bin/env python3
"""Parity pins for FLIP-2 S2 plumbing (arena, dispatch caller, handle binding).

Normalized-source pins (kernel glue cannot host-test; core predicates
are host-tested in `src/nvidia/src/gpu/display/scanout_register_model/
tests.rs`). They pin:

- the future S2 dispatch caller is consult-first (StaticScanout
  dominates the step-1 call) and is implemented as a validate-then-run
  function pair, with zero callers in kernel/DDI code today;
- the session S2 GMMU arena is allocated lazily at first allowed
  dispatch (never eagerly in session setup), stores the fallible Option
  directly (failure stays None and step 2 refuses before arena access),
  and is freed on the existing release_dma path;
- a raw u64 cannot be bound: the slot stores Option<ValidatedAllocHandle>
  and the setter/core binder take the validated wrapper constructed only
  by validate_caller_handle through a real DxgkHandleDataResolver
  (kernel adapter calls DXGKCB_GETHANDLEDATA; NULL -> STATUS_INVALID_HANDLE);
- step 5 has NO planner-id fallback: an unbound slot denies with the
  distinct core `UnboundDxgkHandle` label, the planner `alloc_id` stays
  the presenter planner id, and the validated DXGK handle is bound to
  planner (slot, alloc_id) through the explicit AllocationIdentityMap.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
KERNEL_SRC = ROOT / "kernel-wddm" / "src"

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


class S2PlumbingTests(unittest.TestCase):
    def setUp(self) -> None:
        self.ampere = _normalized(_read("kernel-wddm/src/gsp_session/ampere.rs"))
        self.dispatch = _normalized(
            _read("kernel-wddm/src/gsp_session/ampere_s2_dispatch.rs")
        )
        self.session = _normalized(_read("kernel-wddm/src/gsp_session.rs"))
        self.steps = _normalized(_read("kernel-wddm/src/gsp_session/ampere_s2_steps.rs"))
        self.dxgk = _normalized(_read("kernel-wddm/src/dxgk.rs"))
        self.core_raw = _read(
            "src/nvidia/src/gpu/display/scanout_register_model/mod.rs"
        )
        self.core = _normalized(self.core_raw)

    def test_dispatch_consults_first_and_splits_validate_then_run(self) -> None:
        validate = _between(
            self.dispatch,
            "fn ampere_s2_dispatch_allowed(",
            "fn ampere_s2_ensure_arena(",
        )
        self.assertIn(
            "consult_gate6(nv_win_core::hw_gate::Gate6Stage::StaticScanout) "
            "== nv_win_core::hw_gate::GateDecision::Allow",
            validate,
        )
        ensure = _between(
            self.dispatch,
            "fn ampere_s2_ensure_arena(",
            "fn ampere_s2_dispatch_run(",
        )
        self.assertIn(
            "if session.s2_arena_dma.is_some() { return true; }", ensure
        )
        self.assertIn(
            "session.s2_arena_dma = super::alloc_s2_arena();", ensure
        )
        self.assertIn("session.s2_arena_dma.is_some()", ensure)
        run = _between(
            self.dispatch,
            "fn ampere_s2_dispatch_run(",
            "pub fn ampere_s2_dispatch(",
        )
        ensure_at = run.index("if !ampere_s2_ensure_arena(session) { return 2; }")
        exec_at = run.index(
            "session.ampere_s2_register_scanout(gate, state, lock, cap, request)"
        )
        self.assertLess(ensure_at, exec_at)
        entry = _between(
            self.dispatch,
            "pub fn ampere_s2_dispatch(",
            "pub(crate) fn ampere_s2_bind_dxgk_handle(",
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
            "ampere_s2_dispatch_run(session, gate, state, lock, cap, request)"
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
            "ampere_s2_bind_dxgk_handle(",
            "ampere_s2_dxgk_handle(",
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

    def test_arena_lazy_at_first_dispatch_not_eager_in_session_setup(self) -> None:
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
        # No eager arena allocation in any session/setup site.
        for text in (self.session, self.ampere):
            self.assertNotIn("self.s2_arena_dma = alloc_s2_arena();", text)
            self.assertNotIn("self.s2_arena_dma = super::alloc_s2_arena();", text)
        # Only the dispatch run half allocates lazily (after consult,
        # pre-consult deny allocates nothing).
        self.assertEqual(
            self.dispatch.count("session.s2_arena_dma = super::alloc_s2_arena();"), 1
        )
        validate = _between(
            self.dispatch,
            "fn ampere_s2_dispatch_allowed(",
            "fn ampere_s2_ensure_arena(",
        )
        self.assertNotIn("s2_arena_dma", validate)
        self.assertNotIn("alloc_s2_arena", validate)

    def test_step2_refuses_without_arena_before_any_access(self) -> None:
        # Arena allocation failure must store None (never Some): the
        # lazy dispatch store is the fallible Option directly, so
        # absence stays a fail-closed step-2 refusal before any arena
        # access.
        self.assertIn(
            "session.s2_arena_dma = super::alloc_s2_arena();", self.dispatch
        )
        for text in (self.session, self.ampere, self.dispatch):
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
        self.assertIn(
            "let Some(arena_dma) = self.s2_arena_dma.as_mut() else { return 2; }",
            body,
        )

    def test_arena_freed_on_existing_release_path(self) -> None:
        release = _between(
            self.session,
            "pub fn release_dma(&mut self) {",
            "pub unsafe fn destroy(",
        )
        self.assertIn(
            "if let Some(mut d) = self.s2_arena_dma.take() { d.free(); }", release
        )

    def test_step5_denies_unbound_and_never_falls_back_to_planner_id(self) -> None:
        step5 = self.ampere[self.ampere.index("fn ampere_s2_step5_register("):]
        identity_match = re.search(
            r"registration_alloc_id\(\s*slot\.dxgk_handle", step5
        )
        self.assertIsNotNone(identity_match)
        identity_at = identity_match.start()
        register_match = re.search(
            r"crate::vblank_chain::register_buffer\(\s*state,\s*"
            r"request\.slot,\s*dxgk_handle,\s*backing\s*\)",
            step5,
        )
        self.assertIsNotNone(register_match)
        register_at = register_match.start()
        self.assertLess(identity_at, register_at)
        # The backing keeps the presenter planner alloc_id; no rewrite to
        # the DXGK handle inside the backing identity field.
        self.assertNotIn("backing.alloc_id=", step5)
        self.assertNotIn("slot.alloc.id", step5)
        self.assertNotIn("preferred_alloc_id", self.ampere)
        self.assertNotIn("ampere_s2_step5_apply_identity", self.ampere)
        self.assertNotIn("ampere_s2_step5_alloc_id", self.ampere)

        # Core: bound validated handle resolves to the registration key;
        # None is the distinct UnboundDxgkHandle deny (no planner fallback).
        self.assertIn(
            "pub fn registration_alloc_id(handle: Option<ValidatedAllocHandle>) "
            "-> Result<u64, RegisterError> { match handle { "
            "Some(handle) => Ok(handle.dxgk_handle()), "
            "None => Err(RegisterError::UnboundDxgkHandle), } }",
            self.core,
        )

    def test_validated_handle_requires_gethandledata_resolution(self) -> None:
        # Slot/binder type-level gate retained from FLIP-B2.
        self.assertIn(
            "pub dxgk_handle: Option<nv_win_core::gpu::display::scanout_register_model::ValidatedAllocHandle>",
            self.session,
        )
        self.assertNotIn("dxgkrnl_handle", self.session)
        self.assertIn("dxgk_handle: None", self.ampere)
        self.assertNotIn("dxgkrnl_handle", self.ampere)

        # Core: only constructor requires a real resolver; nonzero alone
        # no longer validates, and failed/NULL resolution denies.
        self.assertIn(
            "pub struct ValidatedAllocHandle { dxgk_handle: u64, }", self.core
        )
        self.assertNotIn("pub dxgk_handle: u64", self.core)
        self.assertIn("pub trait DxgkHandleDataResolver", self.core)
        self.assertIn("UnresolvedObject", self.core)
        self.assertIn(
            "pub fn validate_caller_handle<R: DxgkHandleDataResolver>(",
            self.core,
        )
        self.assertRegex(
            self.core,
            r"validate_caller_handle<R: DxgkHandleDataResolver>\(\s*"
            r"dxgk_handle: u64,\s*resolver: &R,?\s*\) -> "
            r"Result<Self, ValidatedAllocHandleError>",
        )
        self.assertRegex(
            self.core,
            r"match resolver\.resolve_alloc_handle_data\(dxgk_handle\)",
        )
        self.assertIn(
            "Some(private_data) if private_data != 0 => Ok(Self { dxgk_handle }),",
            self.core,
        )
        self.assertIn(
            "_ => Err(ValidatedAllocHandleError::UnresolvedObject),",
            self.core,
        )
        self.assertNotIn("TODO(OPEN)", self.core_raw)
        self.assertRegex(
            self.core,
            r"pub fn bind_dxgk_handle\(\s*bound: &mut Option<ValidatedAllocHandle>,"
            r"\s*handle: ValidatedAllocHandle,?\s*\)",
        )

        # Kernel DXGKCB_GETHANDLEDATA contract: typed +0x68 callback,
        # exact 12-B DXGKARGCB_GETHANDLEDATA layout, NULL => invalid
        # handle, and the resolver-backed constructor only.
        dxgk_raw = _read("kernel-wddm/src/dxgk.rs")
        self.assertIn(
            "https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkcb_gethandledata",
            dxgk_raw,
        )
        self.assertIn(
            "https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkargcb_gethandledata",
            dxgk_raw,
        )
        self.assertIn("pub struct DxgkArgCbGetHandleData", self.dxgk)
        self.assertIn(
            "offset_of!(DxgkArgCbGetHandleData, h_object) == 0", self.dxgk
        )
        self.assertIn(
            "offset_of!(DxgkArgCbGetHandleData, handle_type) == 4", self.dxgk
        )
        self.assertIn("offset_of!(DxgkArgCbGetHandleData, flags) == 8", self.dxgk)
        self.assertIn("size_of::<DxgkArgCbGetHandleData>() == 12", self.dxgk)
        self.assertIn("const DXGK_HANDLE_ALLOCATION: u32 = 1;", self.dxgk)
        self.assertIn(
            "const DXGKCB_GETHANDLEDATA_FLAG_DEVICE_SPECIFIC: u32 = 1;",
            self.dxgk,
        )
        self.assertIn(
            "pub dxgk_cb_get_handle_data: Option<unsafe extern \"\" fn(*const DxgkArgCbGetHandleData) -> Pvoid>,",
            self.dxgk,
        )
        self.assertIn(
            "offset_of!(DxgkInterface, dxgk_cb_get_handle_data) == 0x68",
            self.dxgk,
        )
        self.assertIn("let data = unsafe { callback(&args) };", self.dxgk)
        self.assertIn(
            "if data.is_null() { None } else { Some(data as usize) }",
            self.dxgk,
        )
        self.assertRegex(
            self.dxgk,
            r"ValidatedAllocHandle::validate_caller_handle\(\s*"
            r"dxgk_handle,\s*&resolver,?\s*\)",
        )
        self.assertIn(
            "map_err(|_| NtStatus::INVALID_HANDLE.raw())", self.dxgk
        )
        # Non-enabling: validation helper has zero callers (definition only).
        self.assertEqual(self.dxgk.count("dxgk_validate_caller_alloc_handle("), 1)
        for path in sorted(KERNEL_SRC.rglob("*.rs")):
            if path.name == "dxgk.rs":
                continue
            self.assertNotIn(
                "dxgk_validate_caller_alloc_handle(",
                _normalized(path.read_text(encoding="utf-8")),
                f"unexpected caller in {path.relative_to(ROOT)}",
            )

        setter = _between(
            self.dispatch,
            "pub(crate) fn ampere_s2_bind_dxgk_handle(",
            "pub(crate) fn ampere_s2_dxgk_handle(",
        )
        self.assertIn("handle: ValidatedAllocHandle", setter)
        self.assertNotIn("dxgk_handle: u64", setter)
        self.assertNotIn("handle: u64", setter)
        self.assertIn("bind_dxgk_handle(&mut state.dxgk_handle, handle)", setter)
        self.assertIn("return Err(RegisterError::BadSlot);", setter)
        getter = self.dispatch[
            self.dispatch.index("pub(crate) fn ampere_s2_dxgk_handle("):
        ]
        self.assertIn("-> Option<ValidatedAllocHandle>", getter)
        self.assertIn(".and_then(|s| s.dxgk_handle)", getter)

if __name__ == "__main__":
    unittest.main()
