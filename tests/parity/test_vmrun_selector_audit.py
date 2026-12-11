#!/usr/bin/env python3
"""Unit tests for the deployed-source selector audit (G5-10).

``tools/vmrun/selector_audit.py`` (runbook §2.1 D2 precondition).
Synthetic source trees only — minimal `evo_gate_model.rs` /
`ampere.rs` fixtures in temp directories, no real tree mutation.
The real-tree smoke test asserts schema only, never a verdict.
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
sys.path.insert(0, str(ROOT / "tools" / "vmrun"))

from selector_audit import audit_source  # noqa: E402

TOOL = ROOT / "tools" / "vmrun" / "selector_audit.py"
MODEL_REL = "src/nvidia/src/gpu/display/evo_gate_model.rs"
AMPERE_REL = "kernel-wddm/src/gsp_session/ampere.rs"

INTERLOCK_DEF = '''
fn evo_kick_begin() -> bool {
    if first(b"nvwin_evo_kick_ok.txt") != Some(b'1') { return false; }
    if first(b"nvwin_evo_lock.txt") == Some(b'B') { return false; }
    true
}
'''


def model_text(mapping: str) -> str:
    return (
        "pub enum EvoGateAction { Off, Probe, AllocateChannels, "
        "NopKick, LegacyBareUpdate, DpTrainingDenied, "
        "LegacyExperiment, LegacyExperimentDenied, Unsupported }\n"
        "pub const fn action_for_gate(gate: u8) -> EvoGateAction {\n"
        "    match gate {\n"
        + mapping
        + "        _ => EvoGateAction::Unsupported,\n"
        "    }\n"
        "}\n"
    )


GOOD_MAPPING = (
    "        0 => EvoGateAction::Off,\n"
    "        1 => EvoGateAction::Probe,\n"
    "        2 => EvoGateAction::AllocateChannels,\n"
    "        3 => EvoGateAction::NopKick,\n"
    "        4 => EvoGateAction::LegacyBareUpdate,\n"
    "        5 => EvoGateAction::DpTrainingDenied,\n"
    "        9 => EvoGateAction::LegacyExperimentDenied,\n"
)


STAGE_GOOD = '''
fn gate5_selector() -> Gate5Selector {
    let Ok(buf) = (unsafe { load_driver_store_named(b"nvwin_g5_stage.txt") }) else {
        return Gate5Selector::Disabled;
    };
    match buf.as_slice() {
        [b'1'] => Gate5Selector::RmOnly,
        [b'2'] => Gate5Selector::FullModeset,
        _ => Gate5Selector::Disabled,
    }
}
fn gate5_deny_dispatch() -> Gate5Disposition {
    match gate5_selector() {
        Gate5Selector::Disabled => Gate5Disposition::Disabled,
        stage => Gate5Disposition::Denied { stage, permit: G5MutationPermit::consult(stage) },
    }
}
fn hw_gate_decision(gate: u8) -> GateDecision {
    evaluate_gate(&GateInputs { opt_in_present: false, boot_kicks: 0,
        prev_boot_abrupt: false, ack_crash: false,
        requested_gate: gate }).decision
}
'''


def ampere_text(legacy_arm: str, deny_arm: str = (
    'klog::record(b"Evo4a", 1, 0, 0, 0);'
), stage: str = STAGE_GOOD) -> str:
    return (
        stage
        + INTERLOCK_DEF
        + "\nfn dispatch(gate: u8) {\n"
        + "    match action_for_gate(gate) {\n"
        + legacy_arm
        + "        EvoGateAction::DpTrainingDenied => {\n"
        + "            " + deny_arm + "\n"
        + "        }\n"
        + "        _ => {}\n"
        + "    }\n"
        + "}\n"
        + "fn ampere_core_channel_legacy(&mut self) { self.kick(); }\n"
    )


BARE9_ARM = (
    "        EvoGateAction::LegacyExperiment => {\n"
    "            self.ampere_core_channel_legacy();\n"
    "        }\n"
)
INTERLOCKED9_ARM = (
    "        EvoGateAction::LegacyExperiment => {\n"
    "            if evo_kick_begin() { self.ampere_core_channel_legacy(); }\n"
    "        }\n"
)


def make_tree(root: Path, model: str, ampere: str) -> Path:
    (root / Path(MODEL_REL).parent).mkdir(parents=True, exist_ok=True)
    (root / Path(AMPERE_REL).parent).mkdir(parents=True, exist_ok=True)
    (root / MODEL_REL).write_text(model)
    (root / AMPERE_REL).write_text(ampere)
    return root


def finding_ids(report) -> list:
    return [str(f["id"]) for f in report["findings"]]


class SelectorAuditTests(unittest.TestCase):
    def audit(self, model: str, ampere: str):
        with tempfile.TemporaryDirectory() as tmp:
            root = make_tree(Path(tmp), model, ampere)
            return audit_source(root, source_sha="testsha")

    def test_bare_digit9_is_no_go(self):
        report = self.audit(model_text(GOOD_MAPPING),
                            ampere_text(BARE9_ARM))
        self.assertFalse(report["ok"])
        self.assertFalse(report["d2_clear"])
        self.assertIn("D2_BARE_LEGACY", finding_ids(report))

    def test_interlocked_digit9_passes(self):
        report = self.audit(model_text(GOOD_MAPPING),
                            ampere_text(INTERLOCKED9_ARM))
        self.assertTrue(report["ok"], report["findings"])
        self.assertTrue(report["d2_clear"])

    def test_absent_digit9_passes(self):
        mapping = GOOD_MAPPING.replace(
            "        9 => EvoGateAction::LegacyExperimentDenied,\n", "")
        report = self.audit(model_text(mapping), ampere_text(""))
        self.assertTrue(report["ok"], report["findings"])
        self.assertIn("D2_ARM_ABSENT", finding_ids(report))

    def test_retired_digit9_passes_without_legacy_arm(self):
        report = self.audit(model_text(GOOD_MAPPING), ampere_text(""))
        self.assertTrue(report["ok"], report["findings"])
        self.assertEqual(report["digit_semantics"].get("9"), "LegacyExperimentDenied")
        self.assertIn("D2_ARM_ABSENT", finding_ids(report))

    def test_semantics_drift_digit5_is_no_go(self):
        mapping = GOOD_MAPPING.replace(
            "5 => EvoGateAction::DpTrainingDenied",
            "5 => EvoGateAction::LegacyBareUpdate")
        report = self.audit(model_text(mapping),
                            ampere_text(INTERLOCKED9_ARM))
        self.assertFalse(report["ok"])
        self.assertIn("SEMANTICS_DRIFT", finding_ids(report))

    def test_explicit_digit6_is_no_go(self):
        mapping = GOOD_MAPPING + "        6 => EvoGateAction::Probe,\n"
        report = self.audit(model_text(mapping),
                            ampere_text(INTERLOCKED9_ARM))
        self.assertFalse(report["ok"])
        self.assertIn("SEMANTICS_DRIFT", finding_ids(report))

    def test_deny_arm_violation_is_no_go(self):
        report = self.audit(
            model_text(GOOD_MAPPING),
            ampere_text(INTERLOCKED9_ARM,
                        deny_arm="self.ampere_evo_gates();"))
        self.assertFalse(report["ok"])
        self.assertIn("DENY_ARM_VIOLATION", finding_ids(report))

    def test_missing_files_fail_closed(self):
        with tempfile.TemporaryDirectory() as tmp:
            report = audit_source(Path(tmp))
        self.assertFalse(report["ok"])
        self.assertIn("SEMANTICS_MISSING_FILE", finding_ids(report))
        self.assertIn("AMPERE_MISSING_FILE", finding_ids(report))

    def test_stage_not_exact_token_is_no_go(self):
        stage = '''
fn gate5_selector() -> Gate5Selector {
    let Ok(buf) = (unsafe { load_driver_store_named(b"nvwin_g5_stage.txt") }) else {
        return Gate5Selector::Disabled;
    };
    match buf.as_slice().first() {
        Some(b'1') => Gate5Selector::RmOnly,
        Some(b'2') => Gate5Selector::FullModeset,
        _ => Gate5Selector::Disabled,
    }
}
fn gate5_deny_dispatch() -> Gate5Disposition { Gate5Disposition::Disabled }
fn hw_gate_decision(gate: u8) -> GateDecision {
    evaluate_gate(&GateInputs { opt_in_present: false, boot_kicks: 0,
        prev_boot_abrupt: false, ack_crash: false,
        requested_gate: gate }).decision
}
'''
        report = self.audit(
            model_text(GOOD_MAPPING),
            ampere_text(INTERLOCKED9_ARM, stage=stage))
        self.assertFalse(report["ok"])
        self.assertIn("STAGE_NOT_EXACT_TOKEN", finding_ids(report))

    def test_stage_missing_is_no_go(self):
        report = self.audit(
            model_text(GOOD_MAPPING),
            ampere_text(INTERLOCKED9_ARM, stage=""))
        self.assertFalse(report["ok"])
        self.assertIn("STAGE_MISSING", finding_ids(report))

    def test_stage_dispatch_violation_is_no_go(self):
        stage = STAGE_GOOD.replace(
            "Gate5Disposition::Denied { stage, permit: G5MutationPermit::consult(stage) }",
            "Gate5Disposition::Denied { stage, permit: G5MutationPermit::consult(stage) };\n"
            "            self.ampere_evo_gates();")
        report = self.audit(
            model_text(GOOD_MAPPING),
            ampere_text(INTERLOCKED9_ARM, stage=stage))
        self.assertFalse(report["ok"])
        self.assertIn("STAGE_ARM_VIOLATION", finding_ids(report))

    def test_stage_permit_granted_is_no_go(self):
        stage = STAGE_GOOD.replace(
            "opt_in_present: false", "opt_in_present: true")
        report = self.audit(
            model_text(GOOD_MAPPING),
            ampere_text(INTERLOCKED9_ARM, stage=stage))
        self.assertFalse(report["ok"])
        self.assertIn("STAGE_PERMIT_GRANTED", finding_ids(report))

    def test_stage6_token_granted_is_no_go(self):
        stage = STAGE_GOOD.replace(
            "        _ => Gate5Selector::Disabled,",
            "        [b'3'] => Gate5Selector::StaticScanout,\n"
            "        _ => Gate5Selector::Disabled,")
        report = self.audit(
            model_text(GOOD_MAPPING),
            ampere_text(INTERLOCKED9_ARM, stage=stage))
        self.assertFalse(report["ok"])
        self.assertFalse(report["stage6_denied"])
        self.assertIn("STAGE6_TOKEN_GRANTED", finding_ids(report))

    def test_stage6_denied_on_good_tree(self):
        report = self.audit(
            model_text(GOOD_MAPPING),
            ampere_text(INTERLOCKED9_ARM))
        self.assertTrue(report["ok"], report["findings"])
        self.assertTrue(report["stage6_denied"])
        self.assertIn("STAGE6_DENIED", finding_ids(report))

    def test_real_tree_schema_only(self):
        report = audit_source(ROOT)
        for key in ("ok", "d2_clear", "digit_semantics", "findings",
                    "stage_clear", "stage_selector"):
            self.assertIn(key, report)
        self.assertEqual(
            report["digit_semantics"].get("5"), "DpTrainingDenied")
        self.assertEqual(
            report["stage_selector"].get("token_1"), "RmOnly")


class CliTests(unittest.TestCase):
    def run_cli(self, *args: str) -> subprocess.CompletedProcess:
        return subprocess.run(
            [sys.executable, str(TOOL), *args],
            capture_output=True, text=True, timeout=60,
        )

    def test_cli_exit_codes_and_json(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = make_tree(Path(tmp), model_text(GOOD_MAPPING),
                             ampere_text(BARE9_ARM))
            bare = self.run_cli("--root", str(root), "--json")
            self.assertEqual(bare.returncode, 1, bare.stderr)
            self.assertFalse(json.loads(bare.stdout)["ok"])
            (root / AMPERE_REL).write_text(ampere_text(INTERLOCKED9_ARM))
            fixed = self.run_cli("--root", str(root), "--json",
                                 "--source-sha", "abc123")
            self.assertEqual(fixed.returncode, 0, fixed.stderr)
            report = json.loads(fixed.stdout)
            self.assertTrue(report["ok"])
            self.assertEqual(report["source_sha"], "abc123")


if __name__ == "__main__":
    unittest.main()
