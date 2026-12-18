#!/usr/bin/env python3
"""Unit tests for the offline capture-readiness auditor.

Synthetic trees cover the clean ready gate, HDCP/OPM and analog
protection claims (including comment/string non-claims), capture or
injection surface detection, Escape F1/F4 regression inventory,
baseline cover/shrink behaviour, missing contract tests, synthetic
vblank allowance growth, and the CLI. The real-repository test asserts
the committed baseline is fresh and the readiness gate stays closed on
F1-F7 open items.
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

from audit_capture_readiness import (  # noqa: E402
    audit_capture_readiness,
    main,
    write_baseline,
)


def write(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def write_dxgk_fixture(root: Path, text: str) -> None:
    """Place the combined fixture in both the facade and the escape portion."""
    write(root, "kernel-wddm/src/dxgk.rs", text)
    write(root, "kernel-wddm/src/dxgk/escape.rs", text)


DXGK_CLEAN = """\
unsafe extern "system" fn dxgk_ddi_escape(_adapter: Pvoid, _args: Pvoid) -> NtStatusRaw {
    NtStatus::SUCCESS.raw()
}
unsafe extern "system" fn dxgk_ddi_create_allocation(_a: Pvoid, _b: Pvoid) -> NtStatusRaw {
    let raw: u64 = 0;
    let aligned = raw.saturating_add(0xfff) & !0xfff;
    let _ = aligned;
    NtStatus::SUCCESS.raw()
}
unsafe extern "system" fn dxgk_ddi_open_allocation(_a: Pvoid, _b: Pvoid) -> NtStatusRaw {
    NtStatus::SUCCESS.raw()
}
#[cfg(test)]
mod tests {
    #[test]
    fn f4_kernel_alloc_round_must_not_overflow() {}
    #[test]
    fn f5_kernel_segment_desc_ptr_must_be_validated() {}
    #[test]
    fn f7_kernel_admin_create_must_require_privilege() {}
}
"""

VSYNC_DISPLAY_ONLY = """\
const INTERRUPT_DISPLAYONLY_VSYNC: u32 = 5;
unsafe extern "system" fn sync_notify(_context: Pvoid) -> u8 {
    let mut buf = [0u64; 1];
    buf[0] = u64::from(INTERRUPT_DISPLAYONLY_VSYNC);
    if let Some(notify) = ctx.dxgk_interface.dxgk_cb_notify_interrupt {
        unsafe { notify(ctx.dxgk_interface.device_handle, data) };
    }
    1
}
"""

VSYNC_SECOND = """\
const INTERRUPT_DISPLAYONLY_VSYNC_2: u32 = 5;
unsafe extern "system" fn sync_notify_two(_context: Pvoid) -> u8 {
    buf[0] = u64::from(INTERRUPT_DISPLAYONLY_VSYNC_2);
    if let Some(notify) = ctx.dxgk_interface.dxgk_cb_notify_interrupt {
        unsafe { notify(ctx.dxgk_interface.device_handle, data) };
    }
    1
}
"""

ABI_ESCAPE_TESTS = """\
#[test]
#[ignore = "F1"]
fn f1_pointer_list_parsers_reject_ceiling_crossing_ranges() {}
"""

NVIDIA_ESCAPE_TESTS = """\
#[test]
fn f2_mutating_and_unknown_controls_never_forward_flat() {}
#[test]
fn f3_dispatch_control_params_rejects_zero_client() {}
#[test]
fn f4_create_allocation_rejects_absurd_size() {}
#[test]
fn f6_query_adapter_fills_zero_the_output_buffer() {}
"""


def make_root(base: Path, *, clean_gates: bool) -> Path:
    dxgk = DXGK_CLEAN
    abi_tests = ABI_ESCAPE_TESTS
    nvidia_tests = NVIDIA_ESCAPE_TESTS
    if clean_gates:
        dxgk = dxgk.replace('    #[test]\n    fn f4_kernel', '    #[test]\n    fn f4_kernel')
        abi_tests = abi_tests.replace('#[ignore = "F1"]\n', "")
        # Gate F7 is closed when the admin device uses the secure create.
    write_dxgk_fixture(base, dxgk)
    write(base, "kernel-wddm/src/admin.rs", "fn create() { IoCreateDeviceSecure(); }\n")
    write(base, "kernel-wddm/src/dxgk/kmdod/vsync.rs", VSYNC_DISPLAY_ONLY)
    write(base, "src/common/abi/tests/escape_security.rs", abi_tests)
    write(base, "src/nvidia/tests/escape_security.rs", nvidia_tests)
    write(
        base,
        "src/nvidia/src/gpu/display/hdcp.rs",
        "pub struct H {}\n",
    )
    write(
        base,
        "src/nvidia/src/wddm_state.rs",
        "pub fn create_allocation() { let aligned = raw.saturating_add(0xfff); }\n",
    )
    write(
        base,
        "tools/synthetic_events_baseline.json",
        '{"version": 1, "gaps": []}\n',
    )
    return base


def kinds(report) -> list:
    return sorted(str(v["kind"]) for v in report["new_violations"])


class SyntheticTreeTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = make_root(Path(self.tmp.name), clean_gates=True)
        self.baseline = self.root / "tools" / "capture_readiness_baseline.json"

    def audit(self):
        return audit_capture_readiness(self.root, self.baseline)

    def test_clean_tree_ready_and_closed_gates(self) -> None:
        report = self.audit()
        self.assertTrue(report["ok"], report["new_violations"])
        self.assertTrue(report["capture_ready"], report["reasons"])
        self.assertEqual(report["reasons"], [])
        self.assertEqual(report["totals"]["violations"], 0)
        self.assertEqual(report["synthetic_events"]["allowlisted_display_only"], 1)
        for gate in range(1, 8):
            entry = report["escape_gates"][f"escape_f{gate}"]
            self.assertTrue(entry["closed"], (gate, entry))

    def test_protection_claims_detected_and_comment_strings_ignored(self) -> None:
        # Comments and strings are not claims.
        write(
            self.root,
            "src/nvidia/src/gpu/display/hdcp.rs",
            '// GUID_DEVINTERFACE_OPM authenticated: true\n'
            'const S: &str = "OPMCreateProtectedOutput support_hdcp: true";\n',
        )
        self.assertTrue(self.audit()["ok"])

        write(
            self.root,
            "src/nvidia/src/gpu/display/hdcp.rs",
            "pub fn authenticate_head() {\n"
            "    let _ = H { authenticated: true, encryption_enabled: true };\n"
            "}\n",
        )
        report = self.audit()
        self.assertFalse(report["ok"])
        self.assertIn("hdcp_opm_claim", kinds(report))
        self.assertIn("protection_claims_open", report["reasons"])
        self.assertFalse(report["capture_ready"])

        write(
            self.root,
            "kernel-wddm/src/dxgk.rs",
            DXGK_CLEAN
            + "\nunsafe extern \"system\" fn dxgk_ddi_set_target_analog_copy_protection("
            "_a: Pvoid) -> NtStatusRaw { NtStatus::SUCCESS.raw() }\n",
        )
        report = self.audit()
        kinds_now = kinds(report)
        self.assertIn("analog_copy_protection_claim", kinds_now)
        self.assertIn("hdcp_opm_claim", kinds_now)

    def test_escape_f1_f4_regression_and_baseline_shrink(self) -> None:
        dirty = DXGK_CLEAN.replace(
            "unsafe extern \"system\" fn dxgk_ddi_escape(_adapter: Pvoid, _args: Pvoid) -> NtStatusRaw {\n",
            "unsafe extern \"system\" fn dxgk_ddi_escape(_adapter: Pvoid, _args: Pvoid) -> NtStatusRaw {\n"
            "    let ea = uptr.wrapping_add(i);\n"
            "    core::ptr::copy_nonoverlapping(p as *const u8, q as *mut u8, 16);\n",
        ).replace(
            "let aligned = raw.saturating_add(0xfff) & !0xfff;",
            "let aligned = (raw + 0xfff) & !0xfff;",
        )
        write_dxgk_fixture(self.root, dirty)
        report = self.audit()
        self.assertFalse(report["ok"])
        self.assertEqual(
            kinds(report),
            [
                "escape_f1_raw_copy",
                "escape_f1_wrapping_add",
                "escape_f4_unchecked_round",
            ],
        )
        self.assertEqual(write_baseline(report, self.baseline), 3)
        covered = self.audit()
        self.assertTrue(covered["ok"], covered["new_violations"])
        self.assertEqual(covered["totals"]["baselined"], 3)

        # Fix the sites: baseline becomes stale, still ok (shrink-only).
        clean = DXGK_CLEAN
        write_dxgk_fixture(self.root, clean)
        shrunk = self.audit()
        self.assertTrue(shrunk["ok"], shrunk["new_violations"])
        self.assertEqual(shrunk["totals"]["baseline_stale"], 3)

        # A new raw copy beyond the baseline fails again.
        newer = clean.replace(
            "unsafe extern \"system\" fn dxgk_ddi_escape(_adapter: Pvoid, _args: Pvoid) -> NtStatusRaw {\n",
            "unsafe extern \"system\" fn dxgk_ddi_escape(_adapter: Pvoid, _args: Pvoid) -> NtStatusRaw {\n"
            "    core::ptr::copy_nonoverlapping(a as *const u8, b as *mut u8, 8);\n",
        )
        write_dxgk_fixture(self.root, newer)
        regressed = self.audit()
        self.assertFalse(regressed["ok"])
        self.assertEqual(kinds(regressed), ["escape_f1_raw_copy"])

    def test_capture_injection_surface_fails_even_if_baseline_written(self) -> None:
        write(
            self.root,
            "kernel-wddm/src/capture_hook.rs",
            "pub fn dup() { let _ = IDXGIOutputDuplication; }\n"
            "pub fn hook() { SetWindowsHookExW(); }\n",
        )
        report = self.audit()
        self.assertFalse(report["ok"])
        self.assertEqual(kinds(report), ["capture_injection", "capture_injection"])
        self.assertIn("capture_injection_violation", report["reasons"])
        self.assertEqual(write_baseline(report, self.baseline), 0)
        rerun = self.audit()
        self.assertFalse(rerun["ok"])
        self.assertEqual(kinds(rerun), ["capture_injection", "capture_injection"])

    def test_missing_escape_contract_test_is_a_hard_violation(self) -> None:
        write(
            self.root,
            "src/common/abi/tests/escape_security.rs",
            "#[test]\nfn unrelated() {}\n",
        )
        report = self.audit()
        self.assertFalse(report["ok"])
        self.assertEqual(kinds(report), ["escape_f1_test_missing"])
        self.assertIn("escape_regression_test_missing", report["reasons"])
        self.assertEqual(write_baseline(report, self.baseline), 0)
        self.assertFalse(self.audit()["ok"])

    def test_synthetic_vblank_allowance_growth_fails(self) -> None:
        write(
            self.root,
            "kernel-wddm/src/dxgk/kmdod/vsync.rs",
            VSYNC_DISPLAY_ONLY + "\n" + VSYNC_SECOND,
        )
        report = self.audit()
        self.assertFalse(report["ok"])
        self.assertIn("synthetic_vblank_allowance_growth", kinds(report))
        self.assertIn("synthetic_vblank_growth", report["reasons"])
        self.assertFalse(report["capture_ready"])
        self.assertEqual(write_baseline(report, self.baseline), 0)
        self.assertFalse(self.audit()["ok"])

    def test_synthetic_baseline_growth_fails(self) -> None:
        write(
            self.root,
            "tools/synthetic_events_baseline.json",
            '{"version": 1, "gaps": [{"file": "x", "fn": "y", "kind": "z", "detail": "d"}]}\n',
        )
        report = self.audit()
        self.assertFalse(report["ok"])
        self.assertIn("synthetic_vblank_baseline_growth", kinds(report))

    def test_cli_json_and_strict(self) -> None:
        write(
            self.root,
            "src/nvidia/src/gpu/display/hdcp.rs",
            "pub fn f() { let _ = H { authenticated: true }; }\n",
        )
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(
                main([
                    "--root", str(self.root),
                    "--baseline", str(self.baseline),
                    "--json",
                ]),
                0,
            )
        parsed = json.loads(out.getvalue())
        self.assertFalse(parsed["ok"])
        self.assertEqual(parsed["totals"]["new_violations"], 1)

        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(
                main([
                    "--root", str(self.root),
                    "--baseline", str(self.baseline),
                    "--strict",
                ]),
                1,
            )

        # Strict fails when the baseline file is absent even on a clean tree.
        clean_root = make_root(Path(self.tmp.name) / "clean", clean_gates=True)
        clean_baseline = clean_root / "tools" / "capture_readiness_baseline.json"
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(
                main([
                    "--root", str(clean_root),
                    "--baseline", str(clean_baseline),
                    "--strict",
                ]),
                1,
            )


class RealRepoTests(unittest.TestCase):
    def test_real_repo_baseline_fresh_and_gate_closed(self) -> None:
        report = audit_capture_readiness(ROOT)
        self.assertTrue(report["baseline_present"])
        self.assertTrue(report["ok"], report["new_violations"])
        self.assertEqual(report["new_violations"], [])
        self.assertEqual(report["totals"]["baseline_stale"], 0)
        # Sites floor lowered 16 -> 11 after the ESC F4/F9 allocation fix
        # removed the five escape_f4_unchecked_round sites (shrink only).
        self.assertGreaterEqual(report["totals"]["sites"], 11)
        self.assertFalse(report["capture_ready"])
        self.assertFalse(report["escape_gates"]["escape_f1"]["closed"])
        self.assertTrue(report["escape_gates"]["escape_f2"]["closed"])
        self.assertTrue(report["escape_gates"]["escape_f3"]["closed"])
        # F4 gate closes once its unchecked-rounding sites are gone (F4/F9 fix).
        self.assertTrue(report["escape_gates"]["escape_f4"]["closed"])
        self.assertFalse(report["escape_gates"]["escape_f7"]["closed"])
        self.assertEqual(report["synthetic_events"]["allowlisted_display_only"], 1)
        self.assertNotIn("capture_injection", report["totals"]["by_kind"])
        self.assertIn("protection_claims_open", report["reasons"])


if __name__ == "__main__":
    unittest.main()
