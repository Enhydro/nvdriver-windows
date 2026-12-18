#!/usr/bin/env python3
"""Unit tests for the gate-4a isolation proof.

Synthetic ampere.rs fixtures cover the current dominance structure
(gate<2 before allocs, gate<3 before kicks, no 4a candidate), a
broken-dominance variant, a clean 4a selector branch (read-only
helpers only), a violating 4a branch reaching a kick via a helper,
baseline cover/shrink behaviour, and the CLI. The real-repository
class asserts dominance holds and no candidate selector exists yet.
"""

from __future__ import annotations

import contextlib
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from refactor2_logical_sources import read_logical_or_raw  # noqa: E402
from audit_gate_isolation import (  # noqa: E402
    audit_gate_isolation,
    main,
    write_baseline,
)

CURRENT_STRUCTURE = """\
fn ampere_evo_gates(bar0: u32, gate: u8) {
    if gate < 2 {
        return;
    }
    let _c = self.ampere_evo_core_alloc(bar0);
    let _w = self.ampere_evo_window_alloc(bar0);
    if gate < 3 {
        return;
    }
    self.ampere_evo_kick(bar0, 1);
}
fn ampere_evo_core_alloc(_b: u32) -> bool { true }
fn ampere_evo_window_alloc(_b: u32) -> u32 { 0 }
fn ampere_evo_kick(_b: u32, _x: u32) {}
"""

BROKEN_DOMINANCE = """\
fn ampere_evo_gates(bar0: u32, gate: u8) {
    let _c = self.ampere_evo_core_alloc(bar0);
    if gate < 2 {
        return;
    }
    if gate < 3 {
        return;
    }
    self.ampere_evo_kick(bar0, 1);
}
fn ampere_evo_core_alloc(_b: u32) -> bool { true }
fn ampere_evo_window_alloc(_b: u32) -> u32 { 0 }
fn ampere_evo_kick(_b: u32, _x: u32) {}
"""

CLEAN_4A = """\
fn ampere_evo_gates(bar0: u32, gate: u8) {
    if gate == 5 {
        self.ampere_evo_read_head(bar0);
        return;
    }
    if gate < 2 {
        return;
    }
    let _c = self.ampere_evo_core_alloc(bar0);
    if gate < 3 {
        return;
    }
    self.ampere_evo_kick(bar0, 1);
}
fn ampere_evo_read_head(_b: u32) {}
fn ampere_evo_core_alloc(_b: u32) -> bool { true }
fn ampere_evo_window_alloc(_b: u32) -> u32 { 0 }
fn ampere_evo_kick(_b: u32, _x: u32) {}
"""

BAD_4A = """\
fn ampere_evo_gates(bar0: u32, gate: u8) {
    if gate == 5 {
        self.selector_probe(bar0);
        return;
    }
    if gate < 2 {
        return;
    }
    let _c = self.ampere_evo_core_alloc(bar0);
    if gate < 3 {
        return;
    }
    self.ampere_evo_kick(bar0, 1);
}
fn selector_probe(bar0: u32) {
    self.ampere_evo_kick(bar0, 1);
}
fn ampere_evo_core_alloc(_b: u32) -> bool { true }
fn ampere_evo_kick(_b: u32, _x: u32) {}
"""


def write(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def make_root(base: Path, src: str = CURRENT_STRUCTURE) -> Path:
    write(base, "kernel-wddm/src/gsp_session/ampere.rs", src)
    return base


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = make_root(Path(self.tmp.name))
        self.baseline = self.root / "tools" / "gate_isolation_baseline.json"

    def audit(self):
        return audit_gate_isolation(self.root, self.baseline)

    def test_current_structure_dominance_holds_no_candidate(self) -> None:
        report = self.audit()
        self.assertTrue(report["ok"], report["violations"])
        self.assertFalse(report["gate4a_present"])
        self.assertTrue(report["dominance"]["alloc_dominated_by_gate_lt_2"])
        self.assertTrue(report["dominance"]["kick_dominated_by_gate_lt_3"])

    def test_broken_dominance_flagged(self) -> None:
        write(
            self.root,
            "kernel-wddm/src/gsp_session/ampere.rs",
            BROKEN_DOMINANCE,
        )
        report = self.audit()
        self.assertFalse(report["ok"])
        kinds = [v["kind"] for v in report["violations"]]
        self.assertIn("alloc_not_dominated", kinds)

    def test_clean_4a_branch_passes_and_is_detected(self) -> None:
        write(self.root, "kernel-wddm/src/gsp_session/ampere.rs", CLEAN_4A)
        report = self.audit()
        self.assertTrue(report["ok"], report["violations"])
        self.assertTrue(report["gate4a_present"])
        self.assertEqual(report["gate4a_candidates"][0]["value"], "5")
        self.assertEqual(
            report["gate4a_candidates"][0]["forbidden_reachable"], []
        )

    def test_4a_reaching_kick_via_helper_fails(self) -> None:
        write(self.root, "kernel-wddm/src/gsp_session/ampere.rs", BAD_4A)
        report = self.audit()
        self.assertFalse(report["ok"])
        kinds = [v["kind"] for v in report["violations"]]
        self.assertIn("gate4a_reaches_forbidden", kinds)
        details = [v["detail"] for v in report["violations"]]
        self.assertIn("ampere_evo_kick", details)

    def test_baseline_covers_then_shrinks(self) -> None:
        write(
            self.root,
            "kernel-wddm/src/gsp_session/ampere.rs",
            BROKEN_DOMINANCE,
        )
        first = self.audit()
        self.assertEqual(write_baseline(first, self.baseline), 1)
        covered = self.audit()
        self.assertTrue(covered["ok"], covered)

        write(
            self.root,
            "kernel-wddm/src/gsp_session/ampere.rs",
            CURRENT_STRUCTURE,
        )
        shrunk = self.audit()
        self.assertTrue(shrunk["ok"], shrunk)
        self.assertEqual(shrunk["totals"]["baseline_stale"], 1)
        self.assertEqual(shrunk["violations"], [])

    def test_cli_json_markdown_and_strict(self) -> None:
        write(self.root, "kernel-wddm/src/gsp_session/ampere.rs", BAD_4A)
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(main(["--root", str(self.root), "--json"]), 0)
        parsed = json.loads(out.getvalue())
        self.assertTrue(parsed["gate4a_present"])
        self.assertEqual(parsed["totals"]["new_violations"], 1)

        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(main(["--root", str(self.root), "--strict"]), 1)

        md = self.root / "docs" / "GATE_ISOLATION_AUDIT.md"
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(
                main(["--root", str(self.root), "--markdown", str(md)]), 0
            )
        text = md.read_text(encoding="utf-8")
        self.assertIn(
            "generated by tools/audit_gate_isolation.py", text.splitlines()[0]
        )
        self.assertIn("gate4a_reaches_forbidden", text)


G5_CLEAN = """\
fn evo_gate() -> u8 {
    match unsafe { load_driver_store_named(b"nvwin_evo_gate.txt") } {
        Ok(_) => 1,
        Err(_) => 0,
    }
}
fn gate5_selector() -> u32 {
    let Ok(buf) = unsafe { load_driver_store_named(b"nvwin_g5_stage.txt") } else {
        return 0;
    };
    match buf.as_slice() {
        [b'1'] => 1,
        [b'2'] => 2,
        _ => 0,
    }
}
fn gate5_deny_dispatch() -> u32 {
    G5MutationPermit::consult(1).decision_value()
}
fn ampere_evo_gates(bar0: u32, gate: u8) {
    if gate < 2 {
        return;
    }
    let _c = self.ampere_evo_core_alloc(bar0);
    if gate < 3 {
        return;
    }
    self.ampere_evo_kick(bar0, 1);
}
fn ampere_evo_core_alloc(_b: u32) -> bool { true }
fn ampere_evo_kick(_b: u32, _x: u32) {}
"""

G5_BAD = """\
fn rogue_read() {
    let _ = unsafe { load_driver_store_named(b"nvwin_g5_stage.txt") };
}
fn gate5_selector() -> u32 {
    let Ok(buf) = unsafe { load_driver_store_named(b"nvwin_g5_stage.txt") } else {
        return 0;
    };
    match buf.as_slice() {
        [b'1'] => 1,
        _ => 0,
    }
}
fn gate5_deny_dispatch() -> u32 {
    self.ampere_evo_kick(0, 1)
}
fn ampere_evo_gates(bar0: u32, gate: u8) {
    if gate < 2 {
        return;
    }
    let _c = self.ampere_evo_core_alloc(bar0);
    if gate < 3 {
        return;
    }
    self.ampere_evo_kick(bar0, 1);
}
fn ampere_evo_core_alloc(_b: u32) -> bool { true }
fn ampere_evo_kick(_b: u32, _x: u32) {}
"""


class Gate5SyntheticTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = make_root(Path(self.tmp.name), CURRENT_STRUCTURE)
        self.baseline = self.root / "tools" / "gate_isolation_baseline.json"

    def audit(self):
        return audit_gate_isolation(self.root, self.baseline)

    def test_g5_clean_surface_passes(self) -> None:
        write(
            self.root,
            "kernel-wddm/src/gsp_session/ampere.rs",
            G5_CLEAN,
        )
        report = self.audit()
        self.assertTrue(report["ok"], report["violations"])
        self.assertTrue(report["g5"]["present"])
        self.assertEqual(len(report["g5"]["selector_reads"]), 2)
        self.assertEqual(report["g5"]["deny_dispatch_forbidden_reachable"], [])

    def test_g5_violations_flagged(self) -> None:
        write(self.root, "kernel-wddm/src/gsp_session/ampere.rs", G5_BAD)
        report = self.audit()
        self.assertFalse(report["ok"])
        kinds = [v["kind"] for v in report["violations"]]
        self.assertIn("selector_read_outside_parser", kinds)
        self.assertIn("selector_not_exact_token", kinds)
        self.assertIn("g5_dispatch_without_permit", kinds)
        self.assertIn("g5_dispatch_reaches_mutating", kinds)


class RealRepoTests(unittest.TestCase):
    def test_real_repo_dominance_holds_no_candidate(self) -> None:
        report = audit_gate_isolation(ROOT)
        self.assertTrue(report["baseline_present"])
        self.assertTrue(report["ok"], report["violations"])
        self.assertEqual(report["new_violations"], [])
        self.assertTrue(report["dominance"]["alloc_dominated_by_gate_lt_2"])
        self.assertTrue(report["dominance"]["kick_dominated_by_gate_lt_3"])
        self.assertFalse(report["gate4a_present"], report["gate4a_candidates"])
        self.assertTrue(report["g5"]["present"])
        self.assertGreaterEqual(len(report["g5"]["selector_reads"]), 2)
        self.assertEqual(report["g5"]["deny_dispatch_forbidden_reachable"], [])


if __name__ == "__main__":
    unittest.main()


class Gate1StructuralTests(unittest.TestCase):
    """K4: structural gate-1 proof over a copy of the real gate file."""

    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        for rel in (
            "kernel-wddm/src/gsp_session/ampere.rs",
            "src/nvidia/src/gpu/display/evo_gate_model.rs",
        ):
            write(self.root, rel, read_logical_or_raw(ROOT, rel, encoding="utf-8"))
        write(
            self.root,
            "tools/gate_isolation_baseline.json",
            '{"gaps": [], "version": 1}\n',
        )
        self.baseline = self.root / "tools" / "gate_isolation_baseline.json"

    def audit(self):
        return audit_gate_isolation(self.root, self.baseline)

    def source(self) -> Path:
        return self.root / "kernel-wddm/src/gsp_session/ampere.rs"

    def test_probe_out_of_experimental_passes_and_allowlists_root(self) -> None:
        report = self.audit()
        self.assertTrue(report["ok"], report["violations"])
        proof = report["gate1_proof"]
        self.assertTrue(proof["present"])
        self.assertTrue(proof["ok"], proof["violations"])
        classes = {(a["fn"], a["class"]) for a in proof["allocations"]}
        self.assertIn(("ampere_evo_root", "0xc670"), classes)
        self.assertTrue(proof["allocations"][0]["justification"])
        self.assertTrue(all(a["allowed"] for a in proof["allocations"]))
        self.assertEqual(report["new_violations"], [])
        self.assertEqual(report["baseline_stale_keys"], [])

    def test_probe_in_experimental_still_passes_readonly_proof(self) -> None:
        text = self.source().read_text(encoding="utf-8")
        text = text.replace(
            "            EvoGateAction::AllocateChannels\n",
            "            EvoGateAction::Probe\n"
            "                | EvoGateAction::AllocateChannels\n",
            1,
        )
        self.source().write_text(text, encoding="utf-8")
        report = self.audit()
        self.assertTrue(report["ok"], report["violations"])
        self.assertTrue(report["gate1_proof"]["ok"])

    def test_readded_old_dispatch_fails(self) -> None:
        text = self.source().read_text(encoding="utf-8")
        text += "\nfn ampere_gate5_dispatch() {}\n"
        self.source().write_text(text, encoding="utf-8")
        report = self.audit()
        self.assertFalse(report["ok"])
        kinds = [v["kind"] for v in report["violations"]]
        self.assertIn("g5_selector_alias_or_enabled", kinds)

    def test_new_mutating_control_below_gate2_fails(self) -> None:
        text = self.source().read_text(encoding="utf-8")
        old = (
            "    fn ampere_log_output(&mut self, bar0: &mut MappedBar0, "
            "client: u32, disp: u32, bit: u32) {\n"
        )
        self.assertIn(old, text)
        text = text.replace(
            old,
            old + "        let _bad = 0x731152u32;\n",
            1,
        )
        self.source().write_text(text, encoding="utf-8")
        report = self.audit()
        self.assertFalse(report["ok"])
        kinds = [v["kind"] for v in report["violations"]]
        self.assertIn("gate1_mutating_control", kinds)

    def test_new_allocation_below_gate2_fails(self) -> None:
        text = self.source().read_text(encoding="utf-8")
        old = "        const ROOT: u32 = 0xc670_0000;\n"
        self.assertIn(old, text)
        text = text.replace(
            old,
            old
            + "        let _bad = self.ampere_rm_alloc_r570("
            "bar0, [client, device, ROOT, 0x1234], &[]);\n",
            1,
        )
        self.source().write_text(text, encoding="utf-8")
        report = self.audit()
        self.assertFalse(report["ok"])
        kinds = [v["kind"] for v in report["violations"]]
        self.assertIn("gate1_allocation_not_allowlisted", kinds)
