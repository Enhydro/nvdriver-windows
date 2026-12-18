#!/usr/bin/env python3
"""Unit tests for the display/VidPn/Present/VSync DDI auditor.

Covers the real repo scan plus synthetic fixtures: wired-vs-null
slot extraction, missing VSync callback call sites, caps term
extraction, and the CLI ``--json`` / ``--markdown`` flags.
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

from audit_display_ddis import (  # noqa: E402
    build_report,
    extract_occurrences_from_text,
    extract_slots,
    find_callback_call_sites,
)
from source_pin_registry import read_logical_source  # noqa: E402

TOOL = ROOT / "tools" / "audit_display_ddis.py"

SYNTHETIC_DXGK = """\
pub struct DxgkInterface {
    pub dxgk_cb_notify_interrupt: Option<unsafe extern "system" fn(Handle, *const u32)>,
    pub dxgk_cb_notify_dpc: Option<unsafe extern "system" fn(Handle)>,
}
impl DxgkInterface {
    pub const fn empty() -> Self {
        Self { dxgk_cb_notify_interrupt: None, dxgk_cb_notify_dpc: None }
    }
}
pub struct DriverInitializationData {
    /// +0x170 (slot 51): `DxgkDdiGetScanLine`
    pub dxgk_ddi_get_scan_line: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    pub dxgk_ddi_present: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    pub dxgk_ddi_control_interrupt2: Option<unsafe extern "system" fn(Pvoid) -> NtStatusRaw>,
}
impl DriverInitializationData {
    pub unsafe fn init_in_place(dst: *mut Self) {
        let table = &mut *dst;
        table.dxgk_ddi_present =
            Some(dxgk_ddi_present);
        table.dxgk_ddi_control_interrupt2 = Some(dxgk_ddi_control_interrupt2);
    }
}
unsafe extern "system" fn dxgk_ddi_present(a: Pvoid, b: Pvoid) -> NtStatusRaw {
    klog::record(b"Present", 0, 0, 0, 0);
    NtStatus::SUCCESS.raw()
}
unsafe extern "system" fn dxgk_ddi_control_interrupt2(ctx: Pvoid) -> NtStatusRaw {
    let ctx = unsafe { &mut *ctx.cast::<WddmAdapterContext>() };
    let _ = ctx.display.control_vsync(0, true);
    NtStatus::SUCCESS.raw()
}
"""

SYNTHETIC_RMAPI = """\
pub fn fill_driver_caps_baseline(out: &mut [u8]) -> Result<(), NvStatus> {
    // +0x038: MaxQueuedFlipOnVSync = 1, +0x03c: FlipCaps = 0x2
    out[0x038..0x03C].copy_from_slice(&1u32.to_le_bytes());
    // +0x150: WDDMVersion = DXGKDDI_WDDMv2_6 (0x2600)
    out[0x150..0x154].copy_from_slice(&0x2600u32.to_le_bytes());
    Ok(())
}
"""


def slots_by_name(text: str):
    return {s["slot"]: s for s in extract_slots(text, source_name="synthetic.rs")}


class RealRepoScanTests(unittest.TestCase):
    def test_real_scan_finds_display_slots_and_callbacks(self):
        report = build_report()
        summary = report["slot_summary"]
        self.assertEqual(summary["total"], len(report["slots"]))
        self.assertGreater(summary["total"], 0)
        # signal_monitored_fence is a fence/scheduling slot, not a
        # display-monitor slot, despite containing "monitored".
        names = {s["slot"] for s in report["slots"]}
        self.assertNotIn("dxgk_ddi_signal_monitored_fence", names)

        by_name = {s["slot"]: s for s in report["slots"]}
        ctrl2 = by_name["dxgk_ddi_control_interrupt2"]
        self.assertTrue(ctrl2["wired"])
        self.assertEqual(ctrl2["assigned_function"], "dxgk_ddi_control_interrupt2")
        self.assertIsInstance(ctrl2["function_line"], int)
        self.assertTrue(ctrl2["flags"]["uses_vsync"])
        self.assertTrue(by_name["dxgk_ddi_get_scan_line"]["flags"]["uses_display_engine"])
        self.assertTrue(by_name["dxgk_ddi_present"]["wired"])

        # Monotonic non-regression bounds: upcoming display/VSync work
        # may only add callback sites / caps terms, so exact counts
        # must not be asserted here. Exact assertions live in the
        # synthetic fixture tests.
        callbacks = report["vsync_callbacks"]
        self.assertGreaterEqual(callbacks["notify_interrupt_call_count"], 1)
        self.assertGreaterEqual(callbacks["notify_dpc_call_count"], 1)
        # The full-WDDM path must not synthesize CRTC_VSYNC from a software
        # timer (removed in e11ab8e); only the display-only DDI may keep one.
        self.assertEqual(callbacks["vsync_timer_fallback_count"], 0)

        counts = report["occurrence_counts"]
        self.assertGreaterEqual(counts["DxgkCbNotifyInterrupt"]["total"], 1)
        self.assertGreaterEqual(counts["MaxQueuedFlipOnVSync"]["rmapi"], 1)
        self.assertGreaterEqual(counts["WDDMVersion"]["total"], 1)
        # Caps terms are tracked even while absent; future work may
        # legitimately start reporting them (no `== 0` snapshot).
        self.assertIn("PresentationCaps", counts)
        self.assertIn("SupportPerEngineTdr", counts)
        self.assertIn("FlipCaps", counts)


    def test_glm_honest_return_needles(self):
        # G5-7 F1/F3/F5/F7 handler-level pins (source needles; the
        # kernel handlers themselves are compile-checked only):
        # descriptor end-of-data status, visibility ID_ALL both
        # directions, and DDC verdict-aware logging.
        dxgk = read_logical_source(ROOT, "kernel-wddm/src/dxgk.rs")
        abi = (ROOT / "src" / "common" / "abi" / "src" / "lib.rs").read_text(encoding="utf-8")
        child = (
            ROOT / "src/nvidia/src/gpu/display/child_model.rs"
        ).read_text(encoding="utf-8")
        # F1: documented numeric, not the old Win32 PVP code.
        self.assertIn("MONITOR_NO_MORE_DESCRIPTOR_DATA", abi)
        self.assertIn("0xC01D_0008", abi)
        self.assertIn("NtStatus::MONITOR_NO_MORE_DESCRIPTOR_DATA.raw()", dxgk)
        self.assertNotIn("0xC026_2507", dxgk)
        # F3: ID_ALL applies in both directions (no FALSE-only guard).
        self.assertIn("vis_all = Some(u64::from(show))", dxgk)
        self.assertNotIn("arg.vid_pn_source_id == u32::MAX && arg.visible == 0", dxgk)
        # F7: KdDetCtl logs the post-verdict outcome.
        self.assertIn("u64::from(!refused)", dxgk)
        # F5: production verdict fn exists with the corrected rule.
        # Rule-body needle (G5-7 re-check): the old AlwaysConnected
        # poll-refusal must not be reintroducible by silent revert.
        self.assertIn("pub const fn display_detect_verdict", child)
        self.assertIn("ty > DISPLAYDETECTCONTROL_DISABLEHPD", child)
        self.assertNotIn(
            "poll && matches!(awareness, HpdAwareness::AlwaysConnected)", child
        )
        self.assertIn("display_detect_verdict(word, awareness)", dxgk)


class SyntheticSlotTests(unittest.TestCase):
    def test_wired_vs_null_slots(self):
        slots = slots_by_name(SYNTHETIC_DXGK)
        present = slots["dxgk_ddi_present"]
        self.assertTrue(present["wired"])
        self.assertEqual(present["assigned_function"], "dxgk_ddi_present")
        self.assertTrue(present["flags"]["calls_klog_record"])
        self.assertIsInstance(present["function_line"], int)

        scanline = slots["dxgk_ddi_get_scan_line"]
        self.assertFalse(scanline["wired"])
        self.assertIsNone(scanline["assigned_function"])
        self.assertIsNone(scanline["function_line"])
        self.assertEqual(scanline["offset"], "0x170")

        ctrl2 = slots["dxgk_ddi_control_interrupt2"]
        self.assertTrue(ctrl2["wired"])
        self.assertTrue(ctrl2["flags"]["uses_vsync"])
        self.assertTrue(ctrl2["flags"]["uses_display_engine"])

    def test_missing_vsync_callback_call_site(self):
        sites = find_callback_call_sites(
            SYNTHETIC_DXGK, "synthetic.rs", "dxgk_cb_notify_interrupt"
        )
        self.assertEqual(sites, [])
        # The field declaration itself is still a term occurrence.
        occurrences = extract_occurrences_from_text(SYNTHETIC_DXGK, "synthetic.rs")
        self.assertTrue(
            any(o["term"] == "DxgkCbNotifyInterrupt" for o in occurrences)
        )

    def test_vsync_callback_call_site_detected(self):
        text = SYNTHETIC_DXGK + (
            "\nunsafe fn fire(ctx: Pvoid) {\n"
            "    if let Some(notify) = iface.dxgk_cb_notify_interrupt {\n"
            "        unsafe { notify(handle, data) };\n"
            "    }\n"
            "}\n"
        )
        sites = find_callback_call_sites(text, "synthetic.rs", "dxgk_cb_notify_interrupt")
        self.assertEqual(len(sites), 1)
        self.assertIn("iface.dxgk_cb_notify_interrupt", sites[0]["expression"])


class SyntheticCapsTests(unittest.TestCase):
    def test_caps_terms_extracted_with_lines(self):
        occurrences = extract_occurrences_from_text(SYNTHETIC_RMAPI, "synthetic.rs")
        by_term = {}
        for occ in occurrences:
            by_term.setdefault(occ["term"], []).append(occ["line"])
        self.assertIn("MaxQueuedFlipOnVSync", by_term)
        self.assertIn("FlipCaps", by_term)
        self.assertIn("WDDMVersion", by_term)
        # Comment line 2 carries MaxQueuedFlipOnVSync + FlipCaps.
        self.assertEqual(by_term["MaxQueuedFlipOnVSync"], [2])
        self.assertEqual(by_term["FlipCaps"], [2])
        self.assertEqual(by_term["WDDMVersion"], [4])
        self.assertNotIn("PresentationCaps", by_term)
        self.assertNotIn("SupportPerEngineTdr", by_term)


class CliFlagTests(unittest.TestCase):
    def run_cli(self, *args):
        return subprocess.run(
            [sys.executable, str(TOOL), *args],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )

    def test_cli_json_flag(self):
        proc = self.run_cli("--json")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertGreater(report["slot_summary"]["total"], 0)
        self.assertIn("vsync_callbacks", report)

    def test_cli_markdown_flag(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "nested" / "DISPLAY_DDI_AUDIT.md"
            proc = self.run_cli("--markdown", str(out))
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            self.assertTrue(out.is_file())
            content = out.read_text(encoding="utf-8")
            self.assertTrue(content.strip())
            self.assertIn("# Display DDI Audit", content)
            self.assertIn("dxgk_ddi_control_interrupt2", content)
            self.assertIn("DxgkCbNotifyInterrupt", content)


if __name__ == "__main__":
    unittest.main()
