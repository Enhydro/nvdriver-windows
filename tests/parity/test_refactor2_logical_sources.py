#!/usr/bin/env python3
"""RED/GREEN tests for REFACTOR-2 logical-source routing of raw readers."""

from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
sys.path.insert(0, str(ROOT))

import audit_evo_constants  # noqa: E402
import audit_irql_docs  # noqa: E402
from capture_readiness.scans import check_f7_admin_device  # noqa: E402
from refactor2_logical_sources import (  # noqa: E402
    R2_LOGICAL_SOURCES,
    is_r2_portion,
    read_logical_or_raw,
    read_text_for,
)
from source_pin_registry import load_registry  # noqa: E402
from vmrun import selector_audit  # noqa: E402


def write(root: Path, rel: str, text: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


def write_registry(root: Path, rows: list[str]) -> None:
    write(root, "tools/source_pin_registry.tsv", "# test registry\n" + "\n".join(rows) + "\n")


class RealRepoIdentityTests(unittest.TestCase):
    def test_r2_logical_sources_equal_files_and_split_rows(self):
        registry = load_registry(ROOT)
        split_rows = {
            "kernel-wddm/src/admin.rs": (
                "kernel-wddm/src/admin.rs",
                "kernel-wddm/src/admin/state.rs",
                "kernel-wddm/src/admin/device_lifecycle.rs",
                "kernel-wddm/src/admin/irp.rs",
                "kernel-wddm/src/admin/device_control.rs",
                "kernel-wddm/src/admin/nvos54.rs",
            ),
            "kernel-wddm/src/hw_exec.rs": (
                "kernel-wddm/src/hw_exec.rs",
                "kernel-wddm/src/hw_exec/layout.rs",
                "kernel-wddm/src/hw_exec/types.rs",
                "kernel-wddm/src/hw_exec/mmu.rs",
                "kernel-wddm/src/hw_exec/readback.rs",
                "kernel-wddm/src/hw_exec/gr_global.rs",
                "kernel-wddm/src/hw_exec/gr_promote.rs",
                "kernel-wddm/src/hw_exec/siblings_alloc.rs",
                "kernel-wddm/src/hw_exec/siblings_ring.rs",
                "kernel-wddm/src/hw_exec/channel_live.rs",
                "kernel-wddm/src/hw_exec/vaspace_bind.rs",
                "kernel-wddm/src/hw_exec/submit.rs",
                "kernel-wddm/src/hw_exec/submit_async.rs",
                "kernel-wddm/src/hw_exec/submit_d3d.rs",
                "kernel-wddm/src/hw_exec/destroy.rs",
                "kernel-wddm/src/hw_exec/manager.rs",
            ),
        }
        for rel in sorted(R2_LOGICAL_SOURCES):
            with self.subTest(rel=rel):
                expected = split_rows.get(rel)
                if expected is not None:
                    self.assertEqual(registry.paths_for(rel), expected)
                    parts = [
                        (ROOT / part).read_text(encoding="utf-8")
                        for part in expected
                    ]
                    joined = "".join(
                        part if idx == 0 or parts[idx - 1].endswith("\n")
                        else "\n" + part
                        for idx, part in enumerate(parts)
                    )
                    self.assertEqual(
                        registry.read_logical_source(ROOT, rel), joined
                    )
                else:
                    self.assertEqual(
                        registry.paths_for(rel),
                        (rel,),
                        "unsplit REFACTOR-2 portion columns must stay empty",
                    )
                    self.assertEqual(
                        registry.read_logical_source(ROOT, rel),
                        (ROOT / rel).read_text(encoding="utf-8"),
                        "logical source must equal the file while portions are empty",
                    )


class HelperRedGreenTests(unittest.TestCase):
    def test_helpers_fold_r2_portions_only(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write(root, "kernel-wddm/src/admin.rs", "// admin facade\n")
            write(root, "kernel-wddm/src/admin/part.rs", "fn admin_part() {}\n")
            write(root, "kernel-wddm/src/dxgk.rs", "// dxgk facade\n")
            write(root, "kernel-wddm/src/dxgk/part.rs", "fn dxgk_part() {}\n")
            write_registry(
                root,
                [
                    "kernel-wddm/src/admin.rs\tkernel-wddm/src/admin.rs\t"
                    "kernel-wddm/src/admin/part.rs",
                    "kernel-wddm/src/dxgk.rs\tkernel-wddm/src/dxgk.rs\t"
                    "kernel-wddm/src/dxgk/part.rs",
                ],
            )
            registry = load_registry(root)
            self.assertTrue(is_r2_portion(registry, "kernel-wddm/src/admin/part.rs"))
            self.assertFalse(is_r2_portion(registry, "kernel-wddm/src/dxgk/part.rs"))
            self.assertEqual(
                read_text_for(registry, root, "kernel-wddm/src/admin.rs"),
                "// admin facade\nfn admin_part() {}\n",
            )
            # Default reader folds only the five R2 logical sources.
            self.assertEqual(
                read_text_for(registry, root, "kernel-wddm/src/dxgk.rs"),
                "// dxgk facade\n",
            )
            self.assertEqual(
                read_text_for(
                    registry, root, "kernel-wddm/src/dxgk.rs",
                    all_registered=True,
                ),
                "// dxgk facade\nfn dxgk_part() {}\n",
            )
            self.assertEqual(
                read_logical_or_raw(root, "kernel-wddm/src/admin.rs"),
                "// admin facade\nfn admin_part() {}\n",
            )


class ToolRoutingRedGreenTests(unittest.TestCase):
    def test_irql_audit_folds_r2_portion_into_facade_label(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write(root, "kernel-wddm/src/admin.rs", "//! facade\nmod part;\n")
            write(
                root,
                "kernel-wddm/src/admin/part.rs",
                'unsafe extern "system" fn admin_probe() {}\n',
            )
            write_registry(
                root,
                [
                    "kernel-wddm/src/admin.rs\tkernel-wddm/src/admin.rs\t"
                    "kernel-wddm/src/admin/part.rs"
                ],
            )
            report = audit_irql_docs.audit_irql_docs(root)
            self.assertEqual(report["totals"]["files_scanned"], 1)
            self.assertEqual(
                [g["file"] for g in report["gaps"]],
                ["kernel-wddm/src/admin.rs"],
            )
            # RED mutant: unregister the portion; it is scanned as its own file.
            write_registry(
                root,
                ["kernel-wddm/src/admin.rs\tkernel-wddm/src/admin.rs"],
            )
            mutant = audit_irql_docs.audit_irql_docs(root)
            self.assertEqual(
                [g["file"] for g in mutant["gaps"]],
                ["kernel-wddm/src/admin/part.rs"],
            )

    def test_selector_audit_reads_r2_logical_ampere_portion(self):
        from tests.parity.test_vmrun_selector_audit import (
            GOOD_MAPPING,
            INTERLOCKED9_ARM,
            ampere_text,
            model_text,
        )

        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write(
                root,
                "src/nvidia/src/gpu/display/evo_gate_model.rs",
                model_text(GOOD_MAPPING),
            )
            write(root, "kernel-wddm/src/gsp_session/ampere.rs", "// facade\n")
            write(
                root,
                "kernel-wddm/src/gsp_session/ampere/part.rs",
                ampere_text(INTERLOCKED9_ARM),
            )
            write_registry(
                root,
                [
                    "kernel-wddm/src/gsp_session/ampere.rs\t"
                    "kernel-wddm/src/gsp_session/ampere.rs\t"
                    "kernel-wddm/src/gsp_session/ampere/part.rs"
                ],
            )
            report = selector_audit.audit_source(root)
            self.assertTrue(report["ok"], report["findings"])
            # RED mutant: drop the portion row; the empty facade fails closed.
            write_registry(
                root,
                [
                    "kernel-wddm/src/gsp_session/ampere.rs\t"
                    "kernel-wddm/src/gsp_session/ampere.rs"
                ],
            )
            mutant = selector_audit.audit_source(root)
            self.assertFalse(mutant["ok"])

    def test_capture_readiness_reads_admin_logical_portion(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write(root, "kernel-wddm/src/admin.rs", "// facade\n")
            write(
                root,
                "kernel-wddm/src/admin/part.rs",
                "fn create() { IoCreateDevice(0, 0, 0, 0, 0, 0, 0); }\n",
            )
            write_registry(
                root,
                [
                    "kernel-wddm/src/admin.rs\tkernel-wddm/src/admin.rs\t"
                    "kernel-wddm/src/admin/part.rs"
                ],
            )
            self.assertTrue(check_f7_admin_device(root))
            write_registry(
                root,
                ["kernel-wddm/src/admin.rs\tkernel-wddm/src/admin.rs"],
            )
            self.assertFalse(check_f7_admin_device(root))

    def test_evo_constants_reads_r2_logical_gsp_portion(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            ref = root / "ref"
            write(ref, "class/clc670.h", "#define NVC670_DISPLAY (0xc670U)\n")
            write(root, "kernel-wddm/src/gsp_session.rs", "// facade\n")
            write(
                root,
                "kernel-wddm/src/gsp_session/part.rs",
                "pub const NVC670_DISPLAY: u32 = 0xc670;\n",
            )
            write_registry(
                root,
                [
                    "kernel-wddm/src/gsp_session.rs\t"
                    "kernel-wddm/src/gsp_session.rs\t"
                    "kernel-wddm/src/gsp_session/part.rs"
                ],
            )
            report = audit_evo_constants.audit_evo_constants(root, ref)
            self.assertTrue(report["ok"], report["mismatches"])
            self.assertGreaterEqual(report["checked"], 1)
            write_registry(
                root,
                [
                    "kernel-wddm/src/gsp_session.rs\t"
                    "kernel-wddm/src/gsp_session.rs"
                ],
            )
            mutant = audit_evo_constants.audit_evo_constants(root, ref)
            self.assertEqual(mutant["checked"], 0)


if __name__ == "__main__":
    unittest.main()
