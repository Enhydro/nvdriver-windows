#!/usr/bin/env python3
"""Pins for the FLIP-5 C4 fast publication executor (`g5b_publish.rs`).

Normalized-source pins: the publication function consults gate 6 first,
appends Core then Window and issues adjacent Core->Window PUTs with no
GET/read between, samples bounded GETs in a numeric range (never a
while/spin), observes coherent Core/Window FINISHED records through the
pure `evo_publish_ack` contract, and maps only published+both-FINISHED to
`PublishedFinished`. The module contains no raw MMIO/RM/allocation/wait/
unsafe tokens and no concrete `G5bPublishIo` implementation (channel state
is absent: BLOCKED-ON-CHANNEL-STATE).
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


def _fn_body(normalized: str, name: str) -> str:
    match = re.search(rf"\bfn\s+{re.escape(name)}\b", normalized)
    if match is None:
        raise AssertionError(f"fn {name} missing")
    open_at = normalized.index("{", match.start())
    depth = 0
    index = open_at
    while index < len(normalized):
        if normalized[index] == "{":
            depth += 1
        elif normalized[index] == "}":
            depth -= 1
            if depth == 0:
                return normalized[open_at + 1:index]
        index += 1
    raise AssertionError(f"unclosed fn {name}")


class Flip5C4PushTests(unittest.TestCase):
    def setUp(self) -> None:
        self.raw = _read("kernel-wddm/src/g5b_publish.rs")
        self.norm = _normalized(self.raw)

    def test_no_raw_io_alloc_wait_tokens(self) -> None:
        for needle in (
            "write32(",
            "write64(",
            "write_volatile(",
            "read_volatile(",
            "ptr::write",
            "unsafe {",
            "MmMapIoSpace",
            "MmMapLockedPages",
            "DxgkCbMapMemory",
            "KeStallExecutionProcessor",
            "KeDelayExecutionThread",
            "KeWaitForSingleObject",
            "ExAllocatePool",
            "IoAllocate",
            "ampere_rm_",
            "rm_control(",
            "DxgkCbNotifyInterrupt",
        ):
            self.assertNotIn(needle, self.norm, needle)
        # Only the trait is declared: no concrete hardware/channel impl.
        self.assertIn("pub trait G5bPublishIo", self.norm)
        self.assertNotIn("impl G5bPublishIo for", self.norm)
        for path in sorted(KERNEL_SRC.rglob("*.rs")):
            normalized = _normalized(path.read_text(encoding="utf-8"))
            self.assertNotIn(
                "impl G5bPublishIo for",
                normalized,
                f"concrete publisher unexpectedly wired in {path}",
            )

    def test_gate_consults_first_and_no_io_on_deny(self) -> None:
        body = _fn_body(self.norm, "publish_interlocked_pair").strip()
        self.assertRegex(
            body,
            r"^let decision = gate\.consult_gate6\(Gate6Stage::FlipChain\);"
            r" if decision != GateDecision::Allow \{ return G5bPublishVerdict::Denied; \}",
        )
        deny_at = body.index("return G5bPublishVerdict::Denied")
        first_io = min(
            body.index("io.append_core("),
            body.index("io.append_window("),
            body.index("io.publish_core_put("),
            body.index("io.publish_window_put("),
            body.index("io.read_core_get("),
        )
        self.assertLess(deny_at, first_io, "gate deny must precede every IO call")

    def test_adjacent_core_window_puts_and_no_get_between(self) -> None:
        body = _fn_body(self.norm, "publish_interlocked_pair")
        core_put = body.index("io.publish_core_put(")
        window_put = body.index("io.publish_window_put(")
        self.assertLess(core_put, window_put)
        between = body[core_put:window_put]
        for forbidden in ("read_core_get(", "read_window_get(", "read_core_notifier(", "read_window_notifier("):
            self.assertNotIn(forbidden, between, forbidden)
        # GET sampling is strictly after the paired PUTs.
        self.assertLess(window_put, body.index("io.read_core_get("))
        self.assertLess(window_put, body.index("io.read_window_get("))
        # Notifier records are observed after GET sampling.
        self.assertLess(body.index("io.read_core_get("), body.index("io.read_core_notifier("))
        self.assertLess(body.index("io.read_core_get("), body.index("seq.observe_finished_records("))
        # Core PUT then Window PUT are not separated by a wait/sleep/stall.
        for state_token in ("KeStall", "KeDelay", "sleep", "spin_loop", "yield_now"):
            self.assertNotIn(state_token, body, state_token)

    def test_get_sampling_is_bounded_and_exhaustion_holds(self) -> None:
        self.assertIn(
            "pub const GET_READ_CEILING_PER_CHANNEL: u16 = DEFAULT_GET_READ_CEILING_PER_CHANNEL;",
            self.raw,
        )
        # Documentation identifies the numeric ceiling as a test-contract bound.
        self.assertRegex(
            self.raw,
            r"(?s)test-contract.*not a hardware|not hardware-derived",
        )
        body = _fn_body(self.norm, "publish_interlocked_pair")
        self.assertIn("for _ in 0..GET_READ_CEILING_PER_CHANNEL {", body)
        self.assertNotIn("while ", body)
        self.assertNotIn("loop {", body)
        self.assertIn("let over = GET_READ_CEILING_PER_CHANNEL.saturating_add(1);", body)
        self.assertIn("seq.sample_gets(over, over, false, false)", body)
        # Budget exhaustion and non-InProgress sampling both return Held.
        self.assertGreaterEqual(body.count("return G5bPublishVerdict::Held"), 3)

    def test_receipts_and_finished_records_classified_by_core_contract(self) -> None:
        body = _fn_body(self.norm, "publish_interlocked_pair")
        self.assertIn("EvoPublishAck::new(GET_READ_CEILING_PER_CHANNEL)", body)
        self.assertIn("PublishReceipt {", body)
        self.assertIn("seq.note_rearmed()", body)
        self.assertIn("seq.publish_pair_with_receipt(", body)
        self.assertIn("PublishOutcome::NotPublished => return G5bPublishVerdict::Refused", body)
        self.assertIn(
            "PublishOutcome::PutUncertain | PublishOutcome::HoldForQuiescence => { return G5bPublishVerdict::Held; }",
            body,
        )
        self.assertIn("seq.observe_finished_records(", body)
        self.assertIn(
            "seq.observe_finished_records(&core_record, &window_record, epoch)",
            body,
        )
        self.assertNotIn("PresentCountEpoch::new", body)
        self.assertNotIn("epoch.note_rearmed", body)
        self.assertIn(
            "Ok(PublishOutcome::InProgress) => G5bPublishVerdict::PublishedFinished",
            body,
        )
        self.assertIn("_ => G5bPublishVerdict::Held", body)
        self.assertNotIn("PublishOutcome::Accepted => G5bPublishVerdict::PublishedFinished", body)


if __name__ == "__main__":
    unittest.main()
