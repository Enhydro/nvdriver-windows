#!/usr/bin/env python3
"""Source pins and mutation checks for the deny-only gate-5b executor."""

from __future__ import annotations

import sys
import unittest
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from audit_unlock_parity import strip_comments_and_strings  # noqa: E402

SOURCE = ROOT / "kernel-wddm/src/g5b_executor.rs"
LIB = ROOT / "kernel-wddm/src/lib.rs"

# Single shared forbidden-token set for both the per-seat body pin and the
# whole-file pin. Each token names a write/read register, raw/volatile
# pointer access, mapping, RM-control, or stall/delay class.
FORBIDDEN_IO_TOKENS = (
    "ampere_rm_",
    "rm_control(",
    "write32(",
    "write64(",
    "read32(",
    "write_put(",
    "put_ptr",
    "put_pointer",
    "get_ptr",
    "get_pointer",
    "write_volatile(",
    "read_volatile(",
    "ptr::write(",
    "ptr::write_volatile(",
    "ptr::read_volatile(",
    "core::ptr::write(",
    "core::ptr::write_volatile(",
    "core::ptr::read_volatile(",
    "ptr::copy_nonoverlapping(",
    "ptr::write_bytes(",
    "write_unaligned(",
    "unsafe {",
    "as_mut_ptr()",
    "as *mut ",
    "write(",
    "MmMapIoSpace(",
    "MmMapIoSpaceEx(",
    "MmMapLockedPages",
    "MmAllocateContiguousMemory",
    "DxgkCbMapMemory(",
    "READ_REGISTER_",
    "WRITE_REGISTER_",
    "WRITE_PORT_",
    "write_bytes(",
    "KeDelayExecutionThread(",
    "KeStallExecutionProcessor(",
)


def forbidden_io_hits(text: str) -> list[str]:
    """Forbidden I/O tokens found in comment/string-stripped source text."""
    normalized = strip_comments_and_strings(text)
    return [token for token in FORBIDDEN_IO_TOKENS if token in normalized]


def function_body(source: str, name: str) -> str:
    marker = f"fn {name}("
    start = source.find(marker)
    if start < 0:
        return ""
    opening = source.find("{", start)
    if opening < 0:
        return ""
    depth = 0
    for pos in range(opening, len(source)):
        if source[pos] == "{":
            depth += 1
        elif source[pos] == "}":
            depth -= 1
            if depth == 0:
                return source[opening + 1 : pos]
    return ""


def gate_first_and_non_mutating(body: str) -> bool:
    compact = " ".join(body.split())
    if not compact.startswith("let decision = gate.consult_gate6(Gate6Stage::FlipChain);"):
        return False
    return not forbidden_io_hits(body)


def guarded_push_step_count(body: str) -> int:
    pattern = (
        r"if !push_step\((.*?)\)\s*\{\s*"
        r"return G5bSeatOutcome::InvalidPlan;\s*\}"
    )
    return len(re.findall(pattern, body, re.DOTALL))


class G5bExecutorContractTests(unittest.TestCase):
    def setUp(self):
        self.source = SOURCE.read_text(encoding="utf-8")

    def test_module_is_compiled_and_uses_pure_evo_plan(self):
        self.assertIn("pub mod g5b_executor;", LIB.read_text(encoding="utf-8"))
        self.assertIn("evo_channel_model::{", self.source)
        self.assertIn("ChannelPlan, EvoChannelKind", self.source)
        self.assertIn("consult_gate6(Gate6Stage::FlipChain)", self.source)
        self.assertIn("G5bStep::RegisterPushbuffer", self.source)
        self.assertIn("G5bStep::AllocateChannel", self.source)

    def test_each_seat_is_gate_first_and_has_no_io(self):
        for name in ("consult_and_plan", "plan_interlocked_publication"):
            body = function_body(self.source, name)
            self.assertTrue(body, f"missing {name}")
            self.assertTrue(gate_first_and_non_mutating(body), name)

    def test_mutant_moving_gate_after_request_read_is_rejected(self):
        body = function_body(self.source, "consult_and_plan")
        mutant = body.replace(
            "let decision = gate.consult_gate6(Gate6Stage::FlipChain);",
            "let _channels = request.channel_plan.channel_count;\n"
            "let decision = gate.consult_gate6(Gate6Stage::FlipChain);",
            1,
        )
        self.assertFalse(gate_first_and_non_mutating(mutant))

    def test_mutant_adding_bar_write_is_rejected(self):
        body = function_body(self.source, "plan_interlocked_publication")
        mutant = body.replace(
            "let decision = gate.consult_gate6(Gate6Stage::FlipChain);",
            "let decision = gate.consult_gate6(Gate6Stage::FlipChain);\n"
            "bar0.write32(0, 1);",
            1,
        )
        self.assertFalse(gate_first_and_non_mutating(mutant))

    def test_mutant_adding_write64_is_rejected(self):
        body = function_body(self.source, "plan_interlocked_publication")
        mutant = body.replace(
            "let decision = gate.consult_gate6(Gate6Stage::FlipChain);",
            "let decision = gate.consult_gate6(Gate6Stage::FlipChain);\n"
            "bar0.write64(0, 1);",
            1,
        )
        self.assertFalse(gate_first_and_non_mutating(mutant))

    def test_mutant_adding_raw_volatile_write_is_rejected(self):
        body = function_body(self.source, "consult_and_plan")
        mutant = body.replace(
            "let decision = gate.consult_gate6(Gate6Stage::FlipChain);",
            "let decision = gate.consult_gate6(Gate6Stage::FlipChain);\n"
            "core::ptr::write_volatile(dst, value);",
            1,
        )
        self.assertFalse(gate_first_and_non_mutating(mutant))

    def test_mutant_adding_ptr_write_is_rejected(self):
        body = function_body(self.source, "plan_interlocked_publication")
        for expression in (
            "ptr::write(dst, value);",
            "core::ptr::write_volatile(dst, value);",
            "core::ptr::read_volatile(src);",
            "*put_ptr = core.put_value;",
            "let raw = target as *mut u32; *raw = value;",
        ):
            with self.subTest(expression=expression):
                mutant = body.replace(
                    "let decision = gate.consult_gate6(Gate6Stage::FlipChain);",
                    "let decision = gate.consult_gate6(Gate6Stage::FlipChain);\n" + expression,
                    1,
                )
                self.assertFalse(gate_first_and_non_mutating(mutant))

    def test_mutant_adding_put_pointer_write_is_rejected(self):
        body = function_body(self.source, "plan_interlocked_publication")
        mutant = body.replace(
            "let decision = gate.consult_gate6(Gate6Stage::FlipChain);",
            "let decision = gate.consult_gate6(Gate6Stage::FlipChain);\n"
            "*put_ptr = core.put_value;",
            1,
        )
        self.assertFalse(gate_first_and_non_mutating(mutant))

    def test_pair_plan_declares_core_then_window_and_finite_reads(self):
        body = function_body(self.source, "plan_interlocked_publication")
        self.assertIn("first: core", body)
        self.assertIn("second: window", body)
        self.assertIn("max_get_reads_per_channel", body)
        self.assertIn("max_get_reads_per_channel == 0", body)

    def test_irql_docs_require_state_lock_for_gate_reads(self):
        compact = " ".join(self.source.split())
        self.assertGreaterEqual(compact.count("`state_lock`"), 3)
        self.assertGreaterEqual(compact.count("reads authorization"), 2)
        self.assertGreaterEqual(compact.count("<= DISPATCH_LEVEL"), 2)

    def test_step_overflow_fails_closed(self):
        push = function_body(self.source, "push_step")
        self.assertEqual(push.count("return false"), 2)
        caller = function_body(self.source, "consult_and_plan")
        self.assertEqual(caller.count("push_step("), 6)
        self.assertEqual(guarded_push_step_count(caller), 6)

    def test_mutant_dropping_a_caller_push_result_is_rejected(self):
        caller = function_body(self.source, "consult_and_plan")
        pattern = (
            r"if !push_step\((.*?)\)\s*\{\s*"
            r"return G5bSeatOutcome::InvalidPlan;\s*\}"
        )
        mutant, replacements = re.subn(
            pattern,
            r"let _ = push_step(\1);",
            caller,
            count=1,
            flags=re.DOTALL,
        )
        self.assertEqual(replacements, 1, "caller-guard mutant did not apply")
        self.assertNotEqual(guarded_push_step_count(mutant), 6)

    def test_mutant_removing_step_capacity_guard_is_rejected(self):
        push = function_body(self.source, "push_step")
        mutant = push.replace(
            "let Some(slot) = plan.steps.get_mut(usize::from(plan.len)) else {\n"
            "        return false;\n"
            "    };",
            "let slot = &mut plan.steps[usize::from(plan.len)];",
            1,
        )
        self.assertNotEqual(mutant, push, "capacity-guard mutant did not apply")
        self.assertNotEqual(mutant.count("return false"), 2)

    def test_whole_file_has_no_io_or_rm_tokens(self):
        # Shared full forbidden-token set, not a narrow subset: covers
        # register read/write, PUT/GET accessors, volatile/pointer access,
        # mapping, RM-control, unsafe, and stall/delay tokens across the
        # whole file (comments/strings stripped first).
        hits = forbidden_io_hits(self.source)
        self.assertEqual(hits, [], f"forbidden I/O tokens in g5b_executor.rs: {hits}")

    def test_whole_file_pin_rejects_each_token_class(self):
        for token in FORBIDDEN_IO_TOKENS:
            synthetic = f"fn synthetic() {{\n    {token}\n}}\n"
            self.assertIn(token, forbidden_io_hits(synthetic), token)

    def test_whole_file_pin_rejects_mapping_and_port_io_families(self):
        synthetic_calls = (
            "let _ = MmMapIoSpace(phys, size, MmNonCached);",
            "let _ = MmMapIoSpaceEx(phys, size, PAGE_READWRITE);",
            "let _ = MmMapLockedPagesSpecifyCache(mdl, 0, MmNonCached, null, 0, 0);",
            "let _ = MmMapLockedPagesWithReservedMapping(addr, tag, mdl, cache);",
            "let _ = MmAllocateContiguousMemory(size, high);",
            "let _ = MmAllocateContiguousMemorySpecifyCache(size, low, high, 0, MmNonCached);",
            "let _ = DxgkCbMapMemory(handle, addr, size, 0, 0, 0, 0);",
            "let _ = READ_REGISTER_ULONG(addr);",
            "let _ = READ_REGISTER_BUFFER_ULONG(addr, buf, n);",
            "WRITE_REGISTER_ULONG(addr, v);",
            "WRITE_REGISTER_BUFFER_ULONG(addr, buf, n);",
            "WRITE_PORT_ULONG(port, v);",
            "WRITE_PORT_BUFFER_ULONG(port, buf, n);",
        )
        for call in synthetic_calls:
            synthetic = f"fn synthetic() {{\n    {call}\n}}\n"
            self.assertTrue(forbidden_io_hits(synthetic), call)

    def test_whole_file_pin_ignores_comments_and_strings(self):
        synthetic = (
            "// bar0.write32(0, 1);\n"
            "fn synthetic() {\n"
            '    let _ = "MmMapIoSpaceEx(";\n'
            "    /* KeStallExecutionProcessor(1); */\n"
            "}\n"
        )
        self.assertEqual(forbidden_io_hits(synthetic), [])

    def test_pair_plan_validation_pins_channel_roles(self):
        body = function_body(self.source, "plan_interlocked_publication")
        self.assertIn("core.channel != G5bPutChannel::Core", body)
        self.assertIn("window.channel != G5bPutChannel::Window", body)


if __name__ == "__main__":
    unittest.main()
