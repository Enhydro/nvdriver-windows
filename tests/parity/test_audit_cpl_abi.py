#!/usr/bin/env python3
"""Unit tests for the Control Panel ABI coverage auditor.

Covers the real repo scan (41 KMD_* IDs; highlighted gaps) and
synthetic fixtures: codec detection via derived struct names and
doc-linked structs, wired-vs-missing kernel/CPL coverage, and the
CLI ``--json`` / ``--markdown`` flags.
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

from audit_cpl_abi import (  # noqa: E402
    analyze_escape_ids,
    build_report,
    derive_codec_candidates,
    extract_escape_ids,
    render_markdown,
)

TOOL = ROOT / "tools" / "audit_cpl_abi.py"

SYNTHETIC_ABI = """\
pub mod esc_id {
    pub const KMD_ADAPTER_INFO: u32 = 0x0100_0001;
    pub const KMD_GET_PCI_LOCATION: u32 = 0x0100_002b;
    pub const KMD_CUDA_GET_P2P_CAPS: u32 = 0x0100_016b;
    pub const KMD_NOWHERE_QUERY: u32 = 0x0100_0999;
}
// `0x01000001` (`KMD_ADAPTER_INFO`) payload.
#[derive(Clone, Copy)]
pub struct KmdAdapterInfo {
    pub driver_version_num: u32,
}
impl Wire for KmdAdapterInfo {
    const SIZE: usize = 4;
}
// `0x0100016b` (`KMD_CUDA_GET_P2P_CAPS`) payload.
pub struct KmdCudaP2pCaps {
    pub peer_gpu_id: u32,
}
"""

SYNTHETIC_RMAPI = """\
pub fn dispatch(id: u32) {
    match id {
        esc_id::KMD_ADAPTER_INFO => {}
        esc_id::KMD_GET_PCI_LOCATION => {}
        esc_id::KMD_CUDA_GET_P2P_CAPS => {}
        _ => {}
    }
}
"""

SYNTHETIC_CPL = """\
fn probe(backend: &mut WinBackend, adapter_id: u32) {
    let info = backend.query_escape(adapter_id, esc_id::KMD_ADAPTER_INFO, 144);
    let caps = backend.query_escape(
        adapter_id,
        esc_id::KMD_CUDA_GET_P2P_CAPS,
        8,
    );
    let _mention = esc_id::KMD_GET_PCI_LOCATION;
}
"""


SYNTHETIC_ABI_MACRO = """\
pub mod esc_id {
    pub const KMD_GET_VRAM_MEMORY_INFO: u32 = 0x0100_0012;
    pub const KMD_GET_DRIVER_VERSION: u32 = KMD_GET_VRAM_MEMORY_INFO;
    pub const KMD_QUERY_WDDM_CAPS: u32 = 0x0100_013e;
    pub const KMD_CUDA_GET_API_VERSION: u32 = 0x0100_0150;
}
pub struct KmdVramMemoryInfo {
    pub total_vram_kb: u32,
}
one_dword_query_wire!(KmdWddmCaps, caps_mask, "KMD_QUERY_WDDM_CAPS");
one_dword_query_wire!(KmdCudaApiVersion, api_version, "KMD_CUDA_GET_API_VERSION");
"""


def synthetic_macro_report():
    return analyze_escape_ids(
        {"abi/wddm.rs": SYNTHETIC_ABI_MACRO},
        "",
        "kernel-wddm/src/dxgk.rs",
        "",
        "src/nvidia/src/rmapi/mod.rs",
        {},
    )


def synthetic_report():
    return analyze_escape_ids(
        {"abi/wddm.rs": SYNTHETIC_ABI},
        "",
        "kernel-wddm/src/dxgk.rs",
        SYNTHETIC_RMAPI,
        "src/nvidia/src/rmapi/mod.rs",
        {"apps/nvdriver-cpl/src/backend.rs": SYNTHETIC_CPL},
    )


def by_id(report):
    return {r["escape_id"]: r for r in report["escapes"]}


class RealRepoScanTests(unittest.TestCase):
    def test_real_scan_counts_and_highlighted_gaps(self):
        # Monotonic non-regression bounds: upcoming P1-6/P3-3 work may
        # only improve coverage (more invokes/covered/codecs), so exact
        # snapshot counts and gap lists must not be asserted here.
        # Exact assertions live in SyntheticFixtureTests.
        report = build_report()
        summary = report["summary"]
        self.assertGreaterEqual(summary["total"], 41)
        self.assertGreaterEqual(summary["cpl_invokes"], 4)
        self.assertGreaterEqual(summary["fully_covered"], 4)
        self.assertEqual(summary["kernel_handled"], summary["total"])
        # P4-26: macro-generated codecs (one_dword_query_wire!) and the
        # KmdCudaUvaRange struct must be detected, not codec_missing.
        self.assertGreaterEqual(summary["codec_exists"], 15)

        records = by_id(report)
        covered = {name for name, r in records.items() if r["covered"]}
        self.assertTrue(
            {
                "KMD_ADAPTER_INFO",
                "KMD_GET_VRAM_MEMORY_INFO",
                "KMD_NVML_GET_TELEMETRY",
                "KMD_NVML_GET_UTILIZATION",
            }
            <= covered,
            covered,
        )

        highlighted_ids = {
            "KMD_GET_PCI_LOCATION",
            "KMD_QUERY_NVENC_CAPS",
            "KMD_CUDA_GET_P2P_CAPS",
        }
        self.assertTrue(highlighted_ids <= set(records), set(records))
        highlighted = {r["escape_id"]: r for r in report["highlighted"]}
        allowed_gaps = {
            "codec_missing",
            "kernel_missing",
            "cpl_missing",
            "cpl_reference_only",
        }
        for escape_id in highlighted_ids:
            rec = records[escape_id]
            self.assertTrue(set(rec["gaps"]) <= allowed_gaps, rec["gaps"])
            # Kernel handling must not regress for the highlighted IDs.
            self.assertTrue(rec["kernel"]["handled"], escape_id)
            if escape_id in highlighted:
                self.assertTrue(set(highlighted[escape_id]["gaps"]) <= allowed_gaps)
        # P2P codec must not regress away.
        self.assertIn(
            "KmdCudaP2pCaps", records["KMD_CUDA_GET_P2P_CAPS"]["codec"]["structs"]
        )
        # Macro-generated codecs must not regress to codec_missing.
        for escape_id, struct_name in (
            ("KMD_QUERY_WDDM_CAPS", "KmdWddmCaps"),
            ("KMD_CUDA_GET_API_VERSION", "KmdCudaApiVersion"),
            ("KMD_CUDA_QUERY_UVA_RANGE", "KmdCudaUvaRange"),
        ):
            with self.subTest(escape_id=escape_id):
                rec = records[escape_id]
                self.assertTrue(rec["codec"]["exists"], rec)
                self.assertIn(struct_name, rec["codec"]["structs"])
                self.assertNotIn("codec_missing", rec["gaps"])
        # Alias const is marked, not a codec gap.
        alias_rec = records["KMD_GET_DRIVER_VERSION"]
        self.assertEqual(alias_rec["alias_of"], "KMD_GET_VRAM_MEMORY_INFO")
        self.assertNotIn("codec_missing", alias_rec["gaps"])


class SyntheticFixtureTests(unittest.TestCase):
    def test_codec_candidate_derivation(self):
        self.assertIn("KmdAdapterInfo", derive_codec_candidates("KMD_ADAPTER_INFO"))
        self.assertIn(
            "KmdCudaP2pCaps", derive_codec_candidates("KMD_CUDA_GET_P2P_CAPS")
        )
        self.assertIn(
            "KmdNvmlTelemetry", derive_codec_candidates("KMD_NVML_GET_TELEMETRY")
        )

    def test_extract_escape_ids_values_and_lines(self):
        decls = extract_escape_ids(SYNTHETIC_ABI, "abi/wddm.rs")
        self.assertEqual(len(decls), 4)
        self.assertEqual(decls[1]["escape_id"], "KMD_GET_PCI_LOCATION")
        self.assertEqual(decls[1]["value"], "0x0100_002b")
        self.assertEqual(decls[1]["line"], 3)

    def test_fully_covered_and_gap_classification(self):
        records = by_id(synthetic_report())
        adapter = records["KMD_ADAPTER_INFO"]
        self.assertTrue(adapter["covered"], adapter)
        self.assertEqual(adapter["gaps"], [])
        self.assertTrue(adapter["cpl"]["invokes_escape"])

        p2p = records["KMD_CUDA_GET_P2P_CAPS"]
        self.assertEqual(p2p["codec"]["structs"], ["KmdCudaP2pCaps"])
        self.assertTrue(p2p["cpl"]["invokes_escape"])  # query_escape 2 lines above
        # Synthetic rmapi handles P2P caps, so it is fully covered:
        self.assertTrue(p2p["covered"], p2p)

        pci = records["KMD_GET_PCI_LOCATION"]
        self.assertEqual(pci["codec"]["structs"], [])
        self.assertTrue(pci["kernel"]["handled"])
        self.assertFalse(pci["cpl"]["invokes_escape"])  # mention only
        self.assertEqual(pci["gaps"], ["codec_missing", "cpl_reference_only"])

        nowhere = records["KMD_NOWHERE_QUERY"]
        self.assertEqual(
            nowhere["gaps"], ["codec_missing", "kernel_missing", "cpl_missing"]
        )

    def test_macro_generated_codecs_detected(self):
        records = by_id(synthetic_macro_report())
        for escape_id, struct_name in (
            ("KMD_QUERY_WDDM_CAPS", "KmdWddmCaps"),
            ("KMD_CUDA_GET_API_VERSION", "KmdCudaApiVersion"),
        ):
            with self.subTest(escape_id=escape_id):
                rec = records[escape_id]
                self.assertTrue(rec["codec"]["exists"], rec)
                self.assertIn(struct_name, rec["codec"]["structs"])
                self.assertTrue(
                    any(e.startswith("macro_wire:") for e in rec["codec"]["evidence"]),
                    rec["codec"]["evidence"],
                )
                self.assertNotIn("codec_missing", rec["gaps"])

    def test_alias_const_marked_and_inherits_codec(self):
        records = by_id(synthetic_macro_report())
        alias = records["KMD_GET_DRIVER_VERSION"]
        self.assertEqual(alias["alias_of"], "KMD_GET_VRAM_MEMORY_INFO")
        self.assertTrue(alias["codec"]["exists"], alias)
        self.assertIn("KmdVramMemoryInfo", alias["codec"]["structs"])
        self.assertTrue(
            any(e.startswith("alias_of:") for e in alias["codec"]["evidence"]),
            alias["codec"]["evidence"],
        )
        self.assertNotIn("codec_missing", alias["gaps"])
        self.assertIsNone(records["KMD_GET_VRAM_MEMORY_INFO"]["alias_of"])

    def test_alias_rendered_in_markdown(self):
        analysis = synthetic_macro_report()
        report = {**analysis, "highlighted": []}
        markdown = render_markdown(report)
        self.assertIn("alias of KMD_GET_VRAM_MEMORY_INFO", markdown)

    def test_summary_counts(self):
        summary = synthetic_report()["summary"]
        self.assertEqual(summary["total"], 4)
        self.assertEqual(summary["codec_exists"], 2)
        self.assertEqual(summary["kernel_handled"], 3)
        self.assertEqual(summary["cpl_invokes"], 2)
        self.assertEqual(summary["fully_covered"], 2)
        self.assertEqual(summary["gap_counts"]["codec_missing"], 2)
        self.assertEqual(summary["gap_counts"]["cpl_missing"], 1)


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
        self.assertEqual(report["summary"]["total"], 41)
        self.assertEqual(len(report["highlighted"]), 3)

    def test_cli_markdown_flag(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "nested" / "CPL_ABI_COVERAGE.md"
            proc = self.run_cli("--markdown", str(out))
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            self.assertTrue(out.is_file())
            content = out.read_text(encoding="utf-8")
            self.assertTrue(content.strip())
            self.assertIn("# Control Panel ABI Coverage Audit", content)
            self.assertIn("KMD_CUDA_GET_P2P_CAPS", content)
            self.assertIn("codec_missing", content)


if __name__ == "__main__":
    unittest.main()
