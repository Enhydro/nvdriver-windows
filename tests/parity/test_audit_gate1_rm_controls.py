#!/usr/bin/env python3
"""Unit tests for the gate-1 RM-control audit guard recognition.

The audit accepts both the literal `if gate >= 2` spelling and the
current `action_for_gate` dispatch (gates 2/3/4) plus mutation
permit, and rejects an unguarded call. The G5-4d probe control
`0x20800a5c` must stay out of the mutating set. The real-repository
class asserts the audit passes on this tree.
"""

from __future__ import annotations

import contextlib
import io
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from audit_gate1_rm_controls import (  # noqa: E402
    MUTATING_IDS,
    instance_memory_guarded,
    main,
)

OLD_GUARD = """\
if gate >= 2 {
    self.ampere_display_instance_memory_setup(bar0, ic, isub);
}
"""

NEW_GUARD = """\
if mutation_allowed
    && matches!(
        action,
        EvoGateAction::AllocateChannels
            | EvoGateAction::NopKick
            | EvoGateAction::LegacyBareUpdate
    )
{
    self.ampere_display_instance_memory_setup(bar0, ic, isub);
}
"""

UNGUARDED = """\
self.ampere_display_instance_memory_setup(bar0, ic, isub);
"""

WRONG_GATE = """\
if gate >= 1 {
    self.ampere_display_instance_memory_setup(bar0, ic, isub);
}
"""


class GuardRecognitionTests(unittest.TestCase):
    def test_literal_gate_guard_accepted(self) -> None:
        self.assertTrue(instance_memory_guarded(OLD_GUARD))

    def test_dispatch_guard_accepted(self) -> None:
        self.assertTrue(instance_memory_guarded(NEW_GUARD))

    def test_unguarded_call_rejected(self) -> None:
        self.assertFalse(instance_memory_guarded(UNGUARDED))

    def test_gate_one_guard_rejected(self) -> None:
        self.assertFalse(instance_memory_guarded(WRONG_GATE))

    def test_vector_table_probe_control_is_read_only(self) -> None:
        self.assertNotIn(0x20800A5C, MUTATING_IDS)


class RealRepoTests(unittest.TestCase):
    def test_real_repo_audit_passes(self) -> None:
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(main(), 0, out.getvalue())


if __name__ == "__main__":
    unittest.main()
