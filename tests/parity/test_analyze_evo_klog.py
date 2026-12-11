#!/usr/bin/env python3
"""Unit tests for the Evo scanout-gate klog analyzer.

Fixtures are synthetic text modeled on the documented gate outcomes:
gate 1 and gate 2 results from HANDOFF.md (build #165, tail RESULT
lines and section 0a155 plan), and gate 3 modeled on the proposed
kick/notifier evidence in docs/EVO_CHANNEL_ALLOC_REA.md section 3
(no gate-3 run is documented yet). Negative fixtures cover a
truncated tail, a missing EvoGate, a duplicated/conflicting EvoGate,
and garbled lines.
"""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from analyze_evo_klog import (  # noqa: E402
    analyze_evo_klog,
    load_status_names,
    parse_records,
    render_markdown,
)

TOOL = ROOT / "tools" / "analyze_evo_klog.py"

GATE1_LOG = """\
AmpReady570 a=0x00000000 b=0x00000000 c=0x00000000 d=0x00000000
AmpDspObj a=0x00000000 b=0x00000000 c=0x00000000 d=0x00000000
EvoGate a=0x00000001 b=0x000000ff c=0x00000004 d=0x00000054
EvoClasses a=0x0000001f b=0x00000000 c=0x00000000 d=0x00000004
EvoRoot a=0x00000000 b=0x00000000 c=0x00000000 d=0x00000000
EvoCaps a=0x00000000 b=0x00000024 c=0x00000000 d=0x00000000
"""

GATE2_ALLOC = """\
EvoAlloc a=0x00000001 b=0x00000000 c=0x7ec45000 d=0x00000000
EvoAlloc a=0x00000002 b=0x00000000 c=0x00000004 d=0x00000000
EvoAlloc a=0x00000003 b=0x00000000 c=0x00000000 d=0x00000000
EvoAlloc a=0x00000020 b=0x00000000 c=0x7ec44000 d=0x00000000
EvoAlloc a=0x00000030 b=0x00000000 c=0x00000004 d=0x00000000
EvoAlloc a=0x00000040 b=0x00000000 c=0x00000000 d=0x00000000
"""

GATE2_LOG = GATE1_LOG.replace(
    "EvoGate a=0x00000001", "EvoGate a=0x00000002"
) + GATE2_ALLOC

GATE3_LOG = GATE2_LOG.replace(
    "EvoGate a=0x00000002", "EvoGate a=0x00000003"
) + (
    "EvoKick ms=1000 put=0x40\n"
    "EvoConsumed ms=1012 get=0x40 notifier=FINISHED\n"
)

GATE2_FAIL_LOG = GATE2_LOG.replace(
    "EvoAlloc a=0x00000030 b=0x00000000 c=0x00000004 d=0x00000000\n"
    "EvoAlloc a=0x00000040 b=0x00000000 c=0x00000000 d=0x00000000\n",
    "EvoAlloc a=0x00000030 b=0x00000065 c=0x00001f40 d=0x00000065\n"
    "EvoWinDg a=0x00000000 b=0x0000000000000000 c=0x0000000000000000 "
    "d=0x0000000000000000\n",
)


class StatusTableTests(unittest.TestCase):
    def test_names_loaded_from_abi_table(self) -> None:
        names = load_status_names(ROOT)
        self.assertEqual(names[0], "NV_ERR_OK")
        self.assertEqual(names[0x1F], "NV_ERR_INVALID_ARGUMENT")
        self.assertEqual(names[0x65], "NV_ERR_TIMEOUT")


class GateVerdictTests(unittest.TestCase):
    def test_gate1_pass_with_diagnostic_classes_failure(self) -> None:
        report = analyze_evo_klog(GATE1_LOG, root=ROOT)
        self.assertEqual(report["selected_gate"], 1)
        self.assertTrue(report["ok"], report)
        gate1 = report["gates"]["1"]
        self.assertEqual(gate1["verdict"], "PASS")
        first = gate1["first_failing_status"]
        self.assertEqual(first["status"]["value"], 0x1F)
        self.assertEqual(first["status"]["name"], "NV_ERR_INVALID_ARGUMENT")
        self.assertTrue(
            any("class list" in item for item in gate1["not_verified"])
        )
        self.assertTrue(
            any("monitor output" in item for item in gate1["not_verified"])
        )
        self.assertEqual(report["gates"]["2"]["verdict"], "NOT-RUN")
        self.assertEqual(report["gates"]["3"]["verdict"], "NOT-RUN")

    def test_gate2_pass_put_get_and_scoped_first_failing(self) -> None:
        report = analyze_evo_klog(GATE2_LOG, root=ROOT)
        self.assertEqual(report["selected_gate"], 2)
        gate2 = report["gates"]["2"]
        self.assertEqual(gate2["verdict"], "PASS")
        self.assertEqual(gate2["notifier"]["core_put"], 0)
        self.assertEqual(gate2["notifier"]["core_get"], 0)
        self.assertEqual(gate2["notifier"]["window_put"], 0)
        self.assertEqual(gate2["notifier"]["window_get"], 0)
        self.assertEqual(gate2["notifier"]["window_instance"], 0)
        # Gate 1 diagnostic failure stays scoped to gate 1, not gate 2.
        self.assertIsNone(gate2["first_failing_status"])
        self.assertEqual(report["gates"]["1"]["verdict"], "PASS")
        self.assertEqual(
            report["first_failing_status"]["status"]["value"], 0x1F
        )

    def test_gate2_window_timeout_fails(self) -> None:
        report = analyze_evo_klog(GATE2_FAIL_LOG, root=ROOT)
        gate2 = report["gates"]["2"]
        self.assertEqual(gate2["verdict"], "FAIL")
        self.assertFalse(report["ok"])
        first = gate2["first_failing_status"]
        self.assertEqual(first["status"]["value"], 0x65)
        self.assertEqual(first["status"]["name"], "NV_ERR_TIMEOUT")
        self.assertTrue(any("EvoWinDg" in r for r in gate2["reasons"]))

    def test_gate3_kick_consumed_timing(self) -> None:
        report = analyze_evo_klog(GATE3_LOG, root=ROOT)
        gate3 = report["gates"]["3"]
        self.assertEqual(gate3["verdict"], "PASS")
        self.assertEqual(gate3["timing"]["delta"], 12)
        self.assertEqual(gate3["timing"]["unit"], "ms")
        self.assertEqual(gate3["timing"]["line_distance"], 1)

    def test_gate3_kick_without_consumed_is_inconclusive(self) -> None:
        log = GATE3_LOG.replace(
            "EvoConsumed ms=1012 get=0x40 notifier=FINISHED\n", ""
        )
        report = analyze_evo_klog(log, root=ROOT)
        self.assertEqual(report["gates"]["3"]["verdict"], "INCONCLUSIVE")

    def test_sentinel_status_decodes_through_companion(self) -> None:
        log = GATE1_LOG.replace(
            "EvoRoot a=0x00000000 b=0x00000000",
            "EvoRoot a=0xe0000000 b=0x00000065",
        )
        report = analyze_evo_klog(log, root=ROOT)
        gate1 = report["gates"]["1"]
        self.assertEqual(gate1["verdict"], "FAIL")
        first = report["first_failing_status"]
        # EvoClasses (line 4) still precedes EvoRoot (line 5).
        self.assertEqual(first["tag"], "EvoClasses")
        root_failure = gate1["first_failing_status"]
        self.assertEqual(root_failure["status"]["value"], 0x1F)


class NegativeFixtureTests(unittest.TestCase):
    def test_truncated_tail_is_inconclusive(self) -> None:
        log = GATE2_LOG.replace(
            "EvoAlloc a=0x00000030 b=0x00000000 c=0x00000004 d=0x00000000\n"
            "EvoAlloc a=0x00000040 b=0x00000000 c=0x00000000 d=0x00000000\n",
            "EvoAlloc a=0x00000030 b=0x00",
        )
        report = analyze_evo_klog(log, root=ROOT)
        self.assertTrue(report["truncated"])
        self.assertEqual(report["gates"]["2"]["verdict"], "INCONCLUSIVE")

    def test_missing_gate_is_not_run(self) -> None:
        log = "AmpReady570 a=0x00000000 b=0x00000000 c=0x00000000 d=0x00000000\n"
        report = analyze_evo_klog(log, root=ROOT)
        self.assertIsNone(report["selected_gate"])
        for gate in report["gates"].values():
            self.assertEqual(gate["verdict"], "NOT-RUN")

    def test_duplicated_conflicting_gate_is_ambiguous(self) -> None:
        log = GATE1_LOG + GATE2_LOG.splitlines()[2] + "\n"
        report = analyze_evo_klog(log, root=ROOT)
        self.assertTrue(report["ambiguous_gate"])
        self.assertIsNone(report["selected_gate"])
        self.assertFalse(report["ok"])

    def test_garbled_lines_counted_and_flagged(self) -> None:
        log = GATE1_LOG + "@@@garbled@@@\nEvoAlloc\x07garbage\n"
        report = analyze_evo_klog(log, root=ROOT)
        self.assertEqual(report["gates"]["1"]["verdict"], "PASS")
        self.assertEqual(len(report["unparsed"]), 2)
        self.assertEqual(len(report["garbled_evo_lines"]), 1)
        self.assertEqual(report["garbled_evo_lines"][0]["line"], 8)


class ParseAndCliTests(unittest.TestCase):
    def test_parse_records_fields(self) -> None:
        events, unparsed = parse_records(GATE1_LOG)
        self.assertEqual(unparsed, [])
        gate = next(e for e in events if e["tag"] == "EvoGate")
        self.assertEqual(gate["fields"], {"a": 1, "b": 0xFF, "c": 4, "d": 0x54})

    def test_markdown_contains_verdicts_and_not_verified(self) -> None:
        markdown = render_markdown(analyze_evo_klog(GATE1_LOG, root=ROOT))
        self.assertIn("### Gate 1: PASS", markdown)
        self.assertIn("NV_ERR_INVALID_ARGUMENT", markdown)
        self.assertIn("monitor output observed", markdown)
        self.assertIn("### Gate 2: NOT-RUN", markdown)

    def test_cli_json_markdown_and_missing_file(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "nvwin_evo_klog.txt"
            path.write_text(GATE2_LOG, encoding="utf-8")
            as_json = subprocess.run(
                [sys.executable, str(TOOL), str(path), "--json"],
                capture_output=True, text=True, check=False,
            )
            self.assertEqual(as_json.returncode, 0, as_json.stderr)
            report = json.loads(as_json.stdout)
            self.assertEqual(report["gates"]["2"]["verdict"], "PASS")
            as_md = subprocess.run(
                [sys.executable, str(TOOL), str(path), "--markdown"],
                capture_output=True, text=True, check=False,
            )
            self.assertEqual(as_md.returncode, 0, as_md.stderr)
            self.assertIn("### Gate 2: PASS", as_md.stdout)
            missing = subprocess.run(
                [sys.executable, str(TOOL), str(Path(tmp) / "nope.txt")],
                capture_output=True, text=True, check=False,
            )
            self.assertEqual(missing.returncode, 2)


if __name__ == "__main__":
    unittest.main()
