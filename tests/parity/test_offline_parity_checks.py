#!/usr/bin/env python3
"""Unit tests for the unified offline parity runner.

Covers the clean-room tracked-file checker, scorecard aggregation,
and a real ``--skip-cargo --json`` CLI invocation. The CLI test
is a cascade (it runs the whole nested scorecard, ~410 s on the
DS-W2 J4 loaded-host timing): it is opt-in via
``NVDRIVER_PARITY_RUN_CASCADE=1`` (G6-6 split — default discover
skips it, the scorecard path sets the env), and its nested run
pops the opt-in and sets ``NVDRIVER_OFFLINE_PARITY_RUNNER=1``
so recursion depth stays bounded at one nested scorecard.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

import run_offline_parity_checks as runner  # noqa: E402
from run_offline_parity_checks import (  # noqa: E402
    _clean_room_sources_check_entry,
    CASCADE_ENV,
    PARITY_RUNNER_ENV,
    _arch_matrix_check_entry,
    _display_audit_check_entry,
    _docs_links_check_entry,
    _docs_metadata_check_entry,
    _evo_constants_check_entry,
    _generated_docs_freshness_check_entry,
    _handoff_structure_check_entry,
    _inf_lint_check_entry,
    _inf_pci_ids_check_entry,
    _irql_docs_check_entry,
    _blocking_calls_check_entry,
    _klog_budget_check_entry,
    _kernel_wddm_host_check_entry,
    _klog_tags_check_entry,
    _kmd_readiness_check_entry,
    _model_wiring_check_entry,
    _panic_sites_baseline_check_entry,
    _provenance_check_entry,
    _rust_crate_hygiene_check_entry,
    _pure_rust_invariants_check_entry,
    _umd_abi_check_entry,
    _unlock_parity_check_entry,
    _zero_external_deps_check_entry,
    build_scorecard,
    find_forbidden_tracked_files,
    summarize_checks,
)

TOOL = ROOT / "tools" / "run_offline_parity_checks.py"


class CleanRoomTrackedFileTests(unittest.TestCase):
    def test_rejects_forbidden_extensions(self):
        paths = [
            "drivers/nvdriver_wddm.sys",
            "bin/tool.EXE",
            "libs/some.dll",
            "firmware/gsp_x.bin",
            "fw/blob.fw",
            "packaging/nvdriver_wddm.cat",
            "certs/test.pfx",
            "certs/test.pvk",
        ]
        self.assertEqual(find_forbidden_tracked_files(paths), paths)

    def test_accepts_clean_source_and_docs(self):
        paths = [
            "tools/check_inf_hygiene.py",
            "kernel-wddm/src/dxgk.rs",
            "src/nvidia/src/hardware.rs",
            "packaging/inf/nvdriver_wddm.inf",
            "docs/WDDM_STUB_INVENTORY.md",
            "Cargo.toml",
            "tests/parity/test_inf_hygiene.py",
        ]
        self.assertEqual(find_forbidden_tracked_files(paths), [])
        self.assertEqual(find_forbidden_tracked_files([]), [])


class ScorecardAggregationTests(unittest.TestCase):
    def test_all_pass_aggregates_ok(self):
        checks = [
            {"name": "a", "ok": True, "skipped": False},
            {"name": "b", "ok": True, "skipped": True},
        ]
        aggregate = summarize_checks(checks)
        self.assertTrue(aggregate["ok"])
        self.assertEqual(
            aggregate["summary"],
            {"total": 2, "passed": 1, "failed": 0, "skipped": 1},
        )
        scorecard = build_scorecard(checks)
        self.assertTrue(scorecard["ok"])
        self.assertEqual(scorecard["checks"], checks)

    def test_one_failure_aggregates_not_ok(self):
        checks = [
            {"name": "a", "ok": True, "skipped": False},
            {"name": "b", "ok": False, "skipped": False},
            {"name": "c", "ok": False, "skipped": True},
        ]
        aggregate = summarize_checks(checks)
        self.assertFalse(aggregate["ok"])
        self.assertEqual(
            aggregate["summary"],
            {"total": 3, "passed": 1, "failed": 1, "skipped": 1},
        )
        self.assertFalse(build_scorecard(checks)["ok"])

    def test_skipped_failure_does_not_fail_scorecard(self):
        checks = [{"name": "cargo", "ok": False, "skipped": True}]
        self.assertTrue(summarize_checks(checks)["ok"])

    def test_warn_only_failure_does_not_fail_scorecard(self):
        checks = [
            {"name": "handoff_structure", "ok": False, "skipped": False,
             "warn_only": True},
            {"name": "a", "ok": True, "skipped": False},
        ]
        aggregate = summarize_checks(checks)
        self.assertTrue(aggregate["ok"], aggregate)
        self.assertEqual(aggregate["summary"]["failed"], 0)
        self.assertEqual(aggregate["summary"]["passed"], 1)
        self.assertEqual(aggregate["summary"]["total"], 2)


class NewScorecardCheckEntryTests(unittest.TestCase):
    """Pass/fail enforcement for the provenance + display-audit entries."""

    def test_provenance_entry_passes_when_ok_true(self):
        report = {"ok": True, "checks": [{"ok": True}, {"ok": True}]}
        entry = _provenance_check_entry(report, 0)
        self.assertEqual(entry["name"], "provenance_and_scripts")
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(entry["checks_passed"], 2)

    def test_provenance_entry_fails_when_ok_false_or_nonzero_exit(self):
        report = {"ok": False, "checks": [{"ok": True}, {"ok": False}]}
        self.assertFalse(_provenance_check_entry(report, 0)["ok"])
        self.assertFalse(_provenance_check_entry(report, 1)["ok"])
        passing = {"ok": True, "checks": [{"ok": True}]}
        self.assertFalse(_provenance_check_entry(passing, 1)["ok"])

    def test_display_entry_passes_when_all_wired(self):
        report = {"slot_summary": {"total": 35, "wired": 35, "null": 0}}
        entry = _display_audit_check_entry(report, 0)
        self.assertEqual(entry["name"], "display_ddi_audit")
        self.assertTrue(entry["ok"], entry)
        self.assertTrue(entry["all_wired"])
        self.assertEqual(entry["null_slots"], 0)

    def test_display_entry_fails_on_null_slot(self):
        report = {"slot_summary": {"total": 35, "wired": 34, "null": 1}}
        entry = _display_audit_check_entry(report, 0)
        self.assertFalse(entry["ok"])
        self.assertEqual(entry["null_slots"], 1)
        self.assertIn("null=1", entry["detail"])

    def test_zero_external_deps_entry_pass_and_fail(self):
        passing = {
            "ok": True,
            "cargo_toml_count": 7,
            "cargo_lock_count": 5,
            "violations": [],
        }
        entry = _zero_external_deps_check_entry(passing, 0)
        self.assertEqual(entry["name"], "zero_external_deps")
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(entry["violation_count"], 0)

        failing = dict(passing, ok=False, violations=["x: serde is external"])
        entry = _zero_external_deps_check_entry(failing, 1)
        self.assertFalse(entry["ok"])
        self.assertEqual(entry["violation_count"], 1)
        # exit_code must be 0 even when the report claims ok.
        self.assertFalse(_zero_external_deps_check_entry(passing, 1)["ok"])

    def test_pure_rust_invariants_entry_pass_and_fail(self):
        passing = {"ok": True, "c_cpp_files": [], "violations": []}
        entry = _pure_rust_invariants_check_entry(passing, 0)
        self.assertEqual(entry["name"], "pure_rust_invariants")
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(entry["c_cpp_file_count"], 0)

        failing = {
            "ok": False,
            "c_cpp_files": ["kernel-wddm/src/bad.c"],
            "violations": ["c_cpp_file: kernel-wddm/src/bad.c"],
        }
        entry = _pure_rust_invariants_check_entry(failing, 1)
        self.assertFalse(entry["ok"])
        self.assertEqual(entry["c_cpp_file_count"], 1)
        self.assertFalse(_pure_rust_invariants_check_entry(passing, 1)["ok"])

    def test_umd_abi_entry_pass_and_fail(self):
        passing = {"ok": True, "device_func_slots": 150, "violations": []}
        entry = _umd_abi_check_entry(passing, 0)
        self.assertEqual(entry["name"], "umd_abi_audit")
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(entry["device_func_slots"], 150)

        failing = {
            "ok": False,
            "device_func_slots": 149,
            "violations": ["abi_device_funcs_size_and_slots: slots=149"],
        }
        entry = _umd_abi_check_entry(failing, 1)
        self.assertFalse(entry["ok"])
        self.assertEqual(entry["violation_count"], 1)
        self.assertFalse(_umd_abi_check_entry(passing, 1)["ok"])

    def test_unlock_parity_entry_pass_and_fail(self):
        passing = {"ok": True, "violations": []}
        entry = _unlock_parity_check_entry(passing, 0)
        self.assertEqual(entry["name"], "unlock_parity_audit")
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(entry["violation_count"], 0)

        failing = {"ok": False, "violations": ["no_lock_antipatterns: bIsGeForce@x:1"]}
        entry = _unlock_parity_check_entry(failing, 1)
        self.assertFalse(entry["ok"])
        self.assertEqual(entry["violation_count"], 1)
        self.assertFalse(_unlock_parity_check_entry(passing, 1)["ok"])

    def test_arch_matrix_entry_pass_and_fail(self):
        passing = {"ok": True, "arch_count": 11, "pci_matched": 95, "violations": []}
        entry = _arch_matrix_check_entry(passing, 0)
        self.assertEqual(entry["name"], "arch_matrix_audit")
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(entry["arch_count"], 11)
        self.assertEqual(entry["pci_matched"], 95)

        failing = {
            "ok": False,
            "arch_count": 10,
            "pci_matched": 94,
            "violations": ["pci_ids_match_inf: missing_from_inf=['DEV_3000']"],
        }
        entry = _arch_matrix_check_entry(failing, 1)
        self.assertFalse(entry["ok"])
        self.assertEqual(entry["violation_count"], 1)
        self.assertFalse(_arch_matrix_check_entry(passing, 1)["ok"])

    def test_docs_links_entry_pass_and_fail(self):
        passing = {
            "ok": True,
            "files_scanned": 23,
            "links_checked": 29,
            "broken_count": 0,
            "broken_links": [],
        }
        entry = _docs_links_check_entry(passing, 0)
        self.assertEqual(entry["name"], "docs_links")
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(entry["broken_count"], 0)

        failing = dict(
            passing, ok=False, broken_count=1,
            broken_links=[{"file": "docs/x.md", "line": 5, "target": "gone.md", "resolved": "x"}],
        )
        entry = _docs_links_check_entry(failing, 1)
        self.assertFalse(entry["ok"])
        self.assertEqual(entry["broken_count"], 1)
        self.assertFalse(_docs_links_check_entry(passing, 1)["ok"])

    def test_klog_tags_entry_pass_and_fail(self):
        passing = {
            "ok": True,
            "tag_count": 311,
            "site_count": 369,
            "violations": [],
        }
        entry = _klog_tags_check_entry(passing, 0)
        self.assertEqual(entry["name"], "klog_tags")
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(entry["tag_count"], 311)
        self.assertEqual(entry["violation_count"], 0)

        failing = dict(passing, ok=False, violations=["tag 'Bad-Tag' is not [A-Za-z0-9]+"])
        entry = _klog_tags_check_entry(failing, 1)
        self.assertFalse(entry["ok"])
        self.assertEqual(entry["violation_count"], 1)
        self.assertFalse(_klog_tags_check_entry(passing, 1)["ok"])

    def test_generated_docs_freshness_entry_pass_and_fail(self):
        passing = {"ok": True, "checked_count": 7, "stale": [], "fresh": []}
        entry = _generated_docs_freshness_check_entry(passing, 0)
        self.assertEqual(entry["name"], "generated_docs_freshness")
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(entry["stale_count"], 0)

        failing = {
            "ok": False,
            "checked_count": 7,
            "stale": [{"doc": "docs/KLOG_TAGS.md", "reason": "content differs"}],
            "fresh": [],
        }
        entry = _generated_docs_freshness_check_entry(failing, 1)
        self.assertFalse(entry["ok"])
        self.assertEqual(entry["stale_count"], 1)
        self.assertFalse(_generated_docs_freshness_check_entry(passing, 1)["ok"])

    def test_evo_constants_entry_pass_and_fail(self):
        passing = {"ok": True, "checked": 10, "mismatches": [], "ref_missing": False}
        entry = _evo_constants_check_entry(passing, 0)
        self.assertEqual(entry["name"], "evo_constants_audit")
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(entry["mismatch_count"], 0)

        # Ref-missing skip-clean also passes.
        skipped = {"ok": True, "checked": 0, "mismatches": [], "ref_missing": True}
        entry = _evo_constants_check_entry(skipped, 0)
        self.assertTrue(entry["ok"], entry)
        self.assertTrue(entry["ref_missing"])

        failing = {
            "ok": False,
            "checked": 10,
            "mismatches": [{"macro": "NV_FOO"}],
            "ref_missing": False,
        }
        entry = _evo_constants_check_entry(failing, 1)
        self.assertFalse(entry["ok"])
        self.assertEqual(entry["mismatch_count"], 1)
        self.assertFalse(_evo_constants_check_entry(passing, 1)["ok"])

    def test_inf_lint_entry_pass_and_fail(self):
        passing = {
            "ok": True,
            "checks": {
                "version": True,
                "decoration": True,
                "run_from_store": True,
                "section_references": True,
                "source_disks": True,
                "wrong_inf_style": True,
            },
            "errors": [],
        }
        entry = _inf_lint_check_entry(passing, 0)
        self.assertEqual(entry["name"], "inf_lint")
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(entry["checks_passed"], 6)
        self.assertEqual(entry["checks_total"], 6)
        self.assertEqual(entry["error_count"], 0)

        # A single failing rule group (or any reported error) turns RED.
        failing_group = dict(passing, checks=dict(passing["checks"], source_disks=False))
        self.assertFalse(_inf_lint_check_entry(failing_group, 0)["ok"])
        with_errors = dict(passing, ok=False, errors=["wrong_inf_style: bad signature"])
        self.assertFalse(_inf_lint_check_entry(with_errors, 1)["ok"])
        self.assertFalse(_inf_lint_check_entry(passing, 1)["ok"])
        self.assertFalse(_inf_lint_check_entry(dict(passing, ok=False), 0)["ok"])
        self.assertFalse(_inf_lint_check_entry(dict(passing, checks={}), 0)["ok"])

        # Missing one expected rule group must fail even if all
        # remaining groups are truthy.
        missing_group = dict(passing, checks=dict(passing["checks"]))
        del missing_group["checks"]["version"]
        entry = _inf_lint_check_entry(missing_group, 0)
        self.assertFalse(entry["ok"])
        self.assertEqual(entry["checks_passed"], 5)
        self.assertFalse(entry["checks_exact"])

        # Extra or substituted key names must fail despite six truthy values.
        extra_key = dict(passing, checks=dict(passing["checks"], unexpected=True))
        self.assertFalse(_inf_lint_check_entry(extra_key, 0)["ok"])
        substituted = dict(passing, checks=dict(passing["checks"]))
        del substituted["checks"]["version"]
        substituted["checks"]["bogus_rule"] = True
        entry = _inf_lint_check_entry(substituted, 0)
        self.assertFalse(entry["ok"])
        self.assertFalse(entry["checks_exact"])

        # Truthy non-bool values (e.g. 1 or a non-empty string) must fail.
        for bad_value in (1, "yes", [True], {"ok": True}):
            with self.subTest(bad_value=bad_value):
                non_bool = dict(passing, checks=dict(passing["checks"], version=bad_value))
                entry = _inf_lint_check_entry(non_bool, 0)
                self.assertFalse(entry["ok"])
                self.assertEqual(entry["checks_passed"], 5)

        # Malformed or missing errors fields must fail closed, not normalize.
        for bad_errors in ("none", None, {"error": "x"}, 0):
            with self.subTest(bad_errors=bad_errors):
                malformed = dict(passing, errors=bad_errors)
                entry = _inf_lint_check_entry(malformed, 0)
                self.assertFalse(entry["ok"])
                self.assertFalse(entry["errors_valid"])
        missing_errors = dict(passing)
        del missing_errors["errors"]
        entry = _inf_lint_check_entry(missing_errors, 0)
        self.assertFalse(entry["ok"])
        self.assertFalse(entry["errors_valid"])
        self.assertFalse(_inf_lint_check_entry(dict(passing, errors=["x"]), 0)["ok"])

    def test_inf_pci_ids_entry_pass_and_fail(self):
        passing = {
            "ok": True,
            "in_inf_count": 95,
            "in_core_count": 95,
            "missing_in_inf": [],
            "extra_in_inf": [],
            "check_failures": [],
        }
        entry = _inf_pci_ids_check_entry(passing, 0)
        self.assertEqual(entry["name"], "inf_pci_ids")
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(entry["missing_count"], 0)

        failing = dict(
            passing, ok=False,
            missing_in_inf=["DEV_3000"],
            check_failures=["core IDs missing from INF: ['DEV_3000']"],
        )
        entry = _inf_pci_ids_check_entry(failing, 1)
        self.assertFalse(entry["ok"])
        self.assertEqual(entry["missing_count"], 1)
        self.assertFalse(_inf_pci_ids_check_entry(passing, 1)["ok"])

    def test_handoff_structure_entry_pass_warn_and_fail(self):
        passing = {
            "ok": True,
            "entries": 156,
            "duplicates": [],
            "out_of_order": [],
            "unnumbered": [],
            "unresolved_refs": [],
            "unknown_tags": [],
            "vm_h_missing": [],
            "weak_claims": [],
        }
        entry = _handoff_structure_check_entry(passing, 0)
        self.assertEqual(entry["name"], "handoff_structure")
        self.assertTrue(entry["ok"], entry)
        self.assertTrue(entry["warn_only"])
        self.assertEqual(entry["violation_count"], 0)
        self.assertEqual(entry["entries"], 156)

        failing = dict(
            passing,
            ok=False,
            out_of_order=[{"line": 60, "number": 155}],
            weak_claims=[{"line": 33, "word": "passed"}],
        )
        entry = _handoff_structure_check_entry(failing, 1)
        self.assertFalse(entry["ok"])
        # WARN-only: the entry reports the failure but the aggregate
        # scorecard never fails on it (known HANDOFF ordering issues).
        self.assertTrue(entry["warn_only"])
        self.assertEqual(entry["out_of_order_count"], 1)
        self.assertEqual(entry["weak_claim_count"], 1)
        self.assertEqual(entry["violation_count"], 1)
        self.assertIn("out_of_order=1", entry["detail"])
        self.assertTrue(summarize_checks([entry])["ok"])
        self.assertFalse(_handoff_structure_check_entry(passing, 1)["ok"])

    def test_panic_sites_baseline_entry_pass_and_fail(self):
        passing = {"ok": True, "baseline_known": 617, "baseline_new_count": 0}
        entry = _panic_sites_baseline_check_entry(passing, 0)
        self.assertEqual(entry["name"], "panic_sites_baseline")
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(entry["new_count"], 0)
        self.assertEqual(entry["violation_count"], 0)

        failing = {"ok": False, "baseline_known": 617, "baseline_new_count": 2}
        entry = _panic_sites_baseline_check_entry(failing, 1)
        self.assertFalse(entry["ok"])
        self.assertEqual(entry["new_count"], 2)
        self.assertEqual(entry["violation_count"], 2)
        self.assertFalse(_panic_sites_baseline_check_entry(passing, 1)["ok"])

    def test_model_wiring_entry_passes_with_unwired_models(self):
        # Check #20: UNWIRED pure models are expected offline (models
        # land before KMD wiring) and must not fail the scorecard.
        passing = {
            "ok": True,
            "totals": {"WIRED": 0, "PARTIAL": 3, "UNWIRED": 21, "models": 24},
            "models": [],
        }
        entry = _model_wiring_check_entry(passing, 0)
        self.assertEqual(entry["name"], "model_wiring_audit")
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(entry["total_models"], 24)
        self.assertEqual(entry["wired_count"], 0)
        self.assertEqual(entry["partial_count"], 3)
        self.assertEqual(entry["unwired_count"], 21)
        self.assertIn("unwired=21", entry["detail"])
        self.assertTrue(summarize_checks([entry])["ok"])

        too_few = dict(passing, totals={"WIRED": 0, "PARTIAL": 0, "UNWIRED": 5, "models": 5})
        self.assertFalse(_model_wiring_check_entry(too_few, 0)["ok"])
        self.assertFalse(_model_wiring_check_entry(passing, 1)["ok"])
        self.assertFalse(_model_wiring_check_entry(dict(passing, ok=False), 0)["ok"])

    def test_model_wiring_entry_derives_counts_from_models_list(self):
        report = {
            "ok": True,
            "models": [
                {"name": "a_model", "status": "WIRED"},
                {"name": "b_model", "status": "PARTIAL"},
                *[{"name": f"m{i}", "status": "UNWIRED"} for i in range(18)],
            ],
        }
        entry = _model_wiring_check_entry(report, 0)
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(entry["total_models"], 20)
        self.assertEqual(entry["unwired_count"], 18)

    def test_kmd_readiness_entry_pass_and_fail(self):
        # Check #21: blocked handlers (WDK probe / hardware gate) are
        # informational; structural mapping failures fail the check.
        passing = {
            "ok": True,
            "totals": {
                "READY_TO_WIRE": 24,
                "NEEDS_WDK_PROBE": 11,
                "NEEDS_HARDWARE_GATE": 5,
                "items": 40,
            },
            "unknown_handlers": [],
            "missing_in_dxgk": [],
        }
        entry = _kmd_readiness_check_entry(passing, 0)
        self.assertEqual(entry["name"], "kmd_readiness_audit")
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(entry["total"], 40)
        self.assertEqual(entry["ready_count"], 24)
        self.assertEqual(entry["wdk_probe_count"], 11)
        self.assertEqual(entry["hardware_gate_count"], 5)
        self.assertEqual(entry["unknown_count"], 0)
        self.assertEqual(entry["missing_count"], 0)
        self.assertTrue(summarize_checks([entry])["ok"])

        too_few = dict(
            passing,
            totals={"READY_TO_WIRE": 10, "NEEDS_WDK_PROBE": 0,
                    "NEEDS_HARDWARE_GATE": 0, "items": 10},
        )
        self.assertFalse(_kmd_readiness_check_entry(too_few, 0)["ok"])
        unknown = dict(passing, unknown_handlers=["dxgk_ddi_mystery"])
        self.assertFalse(_kmd_readiness_check_entry(unknown, 0)["ok"])
        missing = dict(passing, missing_in_dxgk=["dxgk_ddi_present"])
        self.assertFalse(_kmd_readiness_check_entry(missing, 0)["ok"])
        self.assertFalse(_kmd_readiness_check_entry(passing, 1)["ok"])
        self.assertFalse(_kmd_readiness_check_entry(dict(passing, ok=False), 0)["ok"])

    def test_docs_metadata_entry_pass_and_fail(self):
        # Check #22: zero violations across all four docs gates.
        passing = {
            "ok": True,
            "totals": {
                "model_docs": 16,
                "docs_scanned": 64,
                "untagged_violations": 0,
                "docs_without_disclosure": 0,
                "negated_disclosures": 4,
                "cleanroom_violations": 0,
                "broken_generated_headers": 0,
            },
        }
        entry = _docs_metadata_check_entry(passing, 0)
        self.assertEqual(entry["name"], "docs_metadata_audit")
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(entry["model_docs"], 16)
        self.assertEqual(entry["negated_count"], 4)
        self.assertIn("untagged=0", entry["detail"])

        for key in (
            "untagged_violations",
            "docs_without_disclosure",
            "cleanroom_violations",
            "broken_generated_headers",
        ):
            bad = {
                "ok": True,
                "totals": dict(passing["totals"], **{key: 1}),
            }
            self.assertFalse(
                _docs_metadata_check_entry(bad, 0)["ok"], key
            )
        too_few = {
            "ok": True,
            "totals": dict(passing["totals"], model_docs=3),
        }
        self.assertFalse(_docs_metadata_check_entry(too_few, 0)["ok"])
        self.assertFalse(_docs_metadata_check_entry(passing, 1)["ok"])
        self.assertFalse(
            _docs_metadata_check_entry(dict(passing, ok=False), 0)["ok"]
        )

    def test_clean_room_sources_entry_pass_and_fail(self):
        # Check #23: zero violations/orphans; dump-path hits are
        # reported but do not fail when backed by the shrink-only baseline.
        passing = {
            "ok": True,
            "totals": {
                "files_scanned": 222,
                "violations": 0,
                "allowlisted": 4,
                "orphan_modules": 0,
            },
            "violations": [],
            "orphan_modules": [],
            "allowlisted_firmware_test_paths": [
                {"file": "src/nvidia/src/gpu/gsp_image.rs", "line": 228}
            ]
            * 4,
        }
        entry = _clean_room_sources_check_entry(passing, 0)
        self.assertEqual(entry["name"], "clean_room_sources_audit")
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(entry["files_scanned"], 222)
        self.assertEqual(entry["violation_count"], 0)
        self.assertEqual(entry["allowlisted_count"], 4)
        self.assertEqual(entry["orphan_count"], 0)

        dirty = dict(
            passing,
            ok=False,
            violations=[{"file": "src/x.rs", "line": 1, "kind": "decompiler_artifact"}],
        )
        self.assertFalse(_clean_room_sources_check_entry(dirty, 0)["ok"])
        orphan = dict(
            passing,
            ok=False,
            orphan_modules=[{"file": "src/nvidia/src/gpu/ghost.rs"}],
        )
        self.assertFalse(_clean_room_sources_check_entry(orphan, 0)["ok"])
        too_few = dict(
            passing, totals=dict(passing["totals"], files_scanned=3)
        )
        self.assertFalse(_clean_room_sources_check_entry(too_few, 0)["ok"])
        self.assertFalse(_clean_room_sources_check_entry(passing, 1)["ok"])
        self.assertFalse(
            _clean_room_sources_check_entry(dict(passing, ok=False), 0)["ok"]
        )

    def test_kernel_wddm_host_entry_pass_warn_and_fail(self):
        def report(ok=True, elapsed=10.0, cargo_missing=False, timed_out=False):
            return {
                "ok": ok,
                "cargo_missing": cargo_missing,
                "timed_out": timed_out,
                "elapsed_total_s": elapsed,
                "features": [
                    {"name": "full-wddm", "ok": ok},
                    {"name": "display-only", "ok": ok},
                ],
            }

        entry = _kernel_wddm_host_check_entry(report(), 0)
        self.assertEqual(entry["name"], "kernel_wddm_host")
        self.assertTrue(entry["ok"], entry)
        self.assertFalse(entry["warn_only"])

        # Slow compile: still ok, but WARN-only.
        entry = _kernel_wddm_host_check_entry(report(elapsed=300.0), 0)
        self.assertTrue(entry["ok"])
        self.assertTrue(entry["warn_only"])

        # Cargo missing: not ok, WARN-only, never fails aggregate.
        entry = _kernel_wddm_host_check_entry(report(ok=False, cargo_missing=True), 1)
        self.assertFalse(entry["ok"])
        self.assertTrue(entry["warn_only"])
        self.assertTrue(summarize_checks([entry])["ok"])

        # Real compile failure: hard failure.
        entry = _kernel_wddm_host_check_entry(report(ok=False), 1)
        self.assertFalse(entry["ok"])
        self.assertFalse(entry["warn_only"])
        self.assertFalse(summarize_checks([entry])["ok"])

    def test_rust_crate_hygiene_entry_pass_and_fail(self):
        # Check #24: zero violations across crates, files, manifests.
        passing = {
            "ok": True,
            "totals": {
                "crates_checked": 3,
                "files_scanned": 127,
                "manifests_checked": 2,
                "violations": 0,
            },
            "violations": [],
        }
        entry = _rust_crate_hygiene_check_entry(passing, 0)
        self.assertEqual(entry["name"], "rust_crate_hygiene_audit")
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(entry["crates_checked"], 3)
        self.assertEqual(entry["files_scanned"], 127)
        self.assertEqual(entry["violation_count"], 0)

        dirty = dict(
            passing,
            ok=False,
            violations=[{"file": "src/nvidia/src/lib.rs", "line": 0,
                         "kind": "missing_forbid_unsafe_code"}],
        )
        self.assertFalse(_rust_crate_hygiene_check_entry(dirty, 0)["ok"])
        too_few_files = dict(
            passing, totals=dict(passing["totals"], files_scanned=5)
        )
        self.assertFalse(_rust_crate_hygiene_check_entry(too_few_files, 0)["ok"])
        missing_manifest = dict(
            passing, totals=dict(passing["totals"], manifests_checked=1)
        )
        self.assertFalse(_rust_crate_hygiene_check_entry(missing_manifest, 0)["ok"])
        self.assertFalse(_rust_crate_hygiene_check_entry(passing, 1)["ok"])
        self.assertFalse(
            _rust_crate_hygiene_check_entry(dict(passing, ok=False), 0)["ok"]
        )

    def test_blocking_calls_entry_pass_and_fail(self):
        passing = {
            "ok": True, "new_findings": [], "baseline_present": True,
            "totals": {"handlers": 113, "findings": 21, "baselined_findings": 21},
        }
        entry = _blocking_calls_check_entry(passing, 0)
        self.assertEqual(entry["name"], "blocking_calls_audit")
        self.assertTrue(entry["ok"], entry)
        self.assertFalse(_blocking_calls_check_entry(dict(passing, new_findings=[{"k": 1}]), 0)["ok"])
        self.assertFalse(_blocking_calls_check_entry(dict(passing, totals={"handlers": 5}), 0)["ok"])
        self.assertFalse(_blocking_calls_check_entry(passing, 1)["ok"])

    def test_klog_budget_entry_pass_and_fail(self):
        passing = {
            "ok": True, "new_violations": [], "violations": 67,
            "baselined_violations": 67, "baseline_present": True,
            "totals": {"sites": 450, "files_scanned": 20},
        }
        entry = _klog_budget_check_entry(passing, 0)
        self.assertEqual(entry["name"], "klog_budget_audit")
        self.assertTrue(entry["ok"], entry)
        self.assertFalse(_klog_budget_check_entry(dict(passing, new_violations=[{"k": 1}]), 0)["ok"])
        self.assertFalse(_klog_budget_check_entry(dict(passing, totals={"sites": 10, "files_scanned": 20}), 0)["ok"])
        self.assertFalse(_klog_budget_check_entry(passing, 1)["ok"])
        self.assertFalse(_klog_budget_check_entry(dict(passing, ok=False), 0)["ok"])

    def test_irql_docs_entry_pass_and_fail(self):
        # Check #26: zero new gaps vs the reviewed baseline.
        passing = {
            "ok": True,
            "baseline_present": True,
            "totals": {
                "files_scanned": 18,
                "gaps": 103,
                "baselined_gaps": 103,
                "new_gaps": 0,
                "baseline_stale": 0,
                "by_kind": {"missing_irql_doc": 103},
            },
            "new_gaps": [],
        }
        entry = _irql_docs_check_entry(passing, 0)
        self.assertEqual(entry["name"], "irql_docs_audit")
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(entry["new_count"], 0)
        self.assertEqual(entry["baselined_count"], 103)

        dirty = dict(
            passing,
            ok=False,
            new_gaps=[{"file": "kernel-wddm/src/dxgk.rs", "line": 1,
                       "handler": "dxgk_ddi_new", "kind": "missing_irql_doc"}],
        )
        self.assertFalse(_irql_docs_check_entry(dirty, 0)["ok"])
        too_few = dict(
            passing, totals=dict(passing["totals"], files_scanned=2)
        )
        self.assertFalse(_irql_docs_check_entry(too_few, 0)["ok"])
        self.assertFalse(_irql_docs_check_entry(passing, 1)["ok"])
        self.assertFalse(_irql_docs_check_entry(dict(passing, ok=False), 0)["ok"])

    def test_display_entry_fails_when_wired_mismatches_total(self):
        report = {"slot_summary": {"total": 35, "wired": 35, "null": 0}}
        self.assertFalse(_display_audit_check_entry(report, 1)["ok"])
        empty = {"slot_summary": {"total": 0, "wired": 0, "null": 0}}
        self.assertFalse(_display_audit_check_entry(empty, 0)["ok"])


class RealCliInvocationTests(unittest.TestCase):
    def test_cli_skip_cargo_json_exits_zero_without_recursion(self):
        # G6-6 split: this cascade runs a full nested scorecard
        # (~410 s, DS-W2 J4 loaded-host timing). Default discover
        # skips it; the scorecard path sets CASCADE_ENV=1. The
        # nested run pops the opt-in and sets the recursion guard.
        if os.environ.get(CASCADE_ENV) != "1" or (
            os.environ.get(PARITY_RUNNER_ENV) == "1"
        ):
            self.skipTest(
                "cascade nested parity run is opt-in in default "
                "discover (G6-6); scorecard sets "
                + CASCADE_ENV
                + "=1, set it manually to run standalone"
            )
        env = {k: v for k, v in os.environ.items() if k != CASCADE_ENV}
        env[PARITY_RUNNER_ENV] = "1"
        proc = subprocess.run(
            [sys.executable, str(TOOL), "--skip-cargo", "--json"],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
            timeout=900,
            env=env,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout[-2000:] + proc.stderr)
        scorecard = json.loads(proc.stdout)
        self.assertTrue(scorecard["ok"], scorecard)
        names = {c["name"] for c in scorecard["checks"]}
        self.assertEqual(
            names,
            {
                "inf_hygiene",
                "inf_lint",
                "wddm_stub_audit_pci_parity",
                "provenance_and_scripts",
                "display_ddi_audit",
                "zero_external_deps",
                "pure_rust_invariants",
                "umd_abi_audit",
                "unlock_parity_audit",
                "arch_matrix_audit",
                "docs_links",
                "klog_tags",
                "generated_docs_freshness",
                "evo_constants_audit",
                "inf_pci_ids",
                "pe_gate_tests",
                "parity_tests",
                "clean_room_tracked_files",
                "handoff_structure",
                "cargo_test_workspace",
                "panic_sites_baseline",
                "model_wiring_audit",
                "kmd_readiness_audit",
                "docs_metadata_audit",
                "clean_room_sources_audit",
                "rust_crate_hygiene_audit",
                "kernel_wddm_host",
                "irql_docs_audit",
                "kernel_stack_frames_audit",
                "unsafe_safety_baseline",
                "test_coverage_baseline",
                "klog_budget_audit",
                "blocking_calls_audit",
                "synthetic_events_audit",
                "gate_isolation_audit",
                "pci_bus_touch_audit",
                "debug_break_audit",
                "gate_ledger_audit",
                "display_test_coverage",
                "dma_allocation_audit",
            },
        )
        cargo = next(c for c in scorecard["checks"] if c["name"] == "cargo_test_workspace")
        self.assertTrue(cargo["skipped"])
        wiring = next(c for c in scorecard["checks"] if c["name"] == "model_wiring_audit")
        self.assertTrue(wiring["ok"], wiring)
        self.assertGreaterEqual(wiring["total_models"], 20)
        readiness = next(
            c for c in scorecard["checks"] if c["name"] == "kmd_readiness_audit"
        )
        self.assertTrue(readiness["ok"], readiness)
        self.assertGreaterEqual(readiness["total"], 34)
        self.assertEqual(readiness["unknown_count"], 0)
        self.assertEqual(readiness["missing_count"], 0)
        metadata = next(
            c for c in scorecard["checks"] if c["name"] == "docs_metadata_audit"
        )
        self.assertTrue(metadata["ok"], metadata)
        self.assertGreaterEqual(metadata["model_docs"], 14)
        self.assertEqual(metadata["untagged_count"], 0)
        self.assertEqual(metadata["no_disclosure_count"], 0)
        clean_room = next(
            c for c in scorecard["checks"] if c["name"] == "clean_room_sources_audit"
        )
        self.assertTrue(clean_room["ok"], clean_room)
        self.assertGreaterEqual(clean_room["files_scanned"], 100)
        self.assertEqual(clean_room["violation_count"], 0)
        self.assertEqual(clean_room["orphan_count"], 0)
        inf_lint = next(
            c for c in scorecard["checks"] if c["name"] == "inf_lint"
        )
        self.assertTrue(inf_lint["ok"], inf_lint)
        self.assertEqual(inf_lint["checks_passed"], 6)
        self.assertEqual(inf_lint["checks_total"], 6)
        self.assertEqual(inf_lint["error_count"], 0)
        hygiene = next(
            c for c in scorecard["checks"] if c["name"] == "rust_crate_hygiene_audit"
        )
        self.assertTrue(hygiene["ok"], hygiene)
        self.assertEqual(hygiene["crates_checked"], 3)
        self.assertGreaterEqual(hygiene["files_scanned"], 100)
        self.assertEqual(hygiene["manifests_checked"], 2)
        self.assertEqual(hygiene["violation_count"], 0)
        kw_host = next(
            c for c in scorecard["checks"] if c["name"] == "kernel_wddm_host"
        )
        # Fast pass, or WARN-only (slow compile / cargo missing).
        self.assertTrue(kw_host["ok"] or kw_host["warn_only"], kw_host)
        irql = next(
            c for c in scorecard["checks"] if c["name"] == "irql_docs_audit"
        )
        self.assertTrue(irql["ok"], irql)
        self.assertEqual(irql["new_count"], 0)
        stack = next(
            c for c in scorecard["checks"] if c["name"] == "kernel_stack_frames_audit"
        )
        self.assertTrue(stack["ok"], stack)
        self.assertEqual(stack["new_count"], 0)
        unsafe = next(
            c for c in scorecard["checks"] if c["name"] == "unsafe_safety_baseline"
        )
        self.assertTrue(unsafe["ok"], unsafe)
        self.assertEqual(unsafe["new_count"], 0)
        pci_touch = next(
            c for c in scorecard["checks"] if c["name"] == "pci_bus_touch_audit"
        )
        self.assertTrue(pci_touch["ok"], pci_touch)
        self.assertEqual(pci_touch["new_count"], 0)
        dbg_break = next(
            c for c in scorecard["checks"] if c["name"] == "debug_break_audit"
        )
        self.assertTrue(dbg_break["ok"], dbg_break)
        self.assertEqual(dbg_break["new_count"], 0)
        dma_alloc = next(
            c for c in scorecard["checks"] if c["name"] == "dma_allocation_audit"
        )
        self.assertTrue(dma_alloc["ok"], dma_alloc)
        self.assertEqual(dma_alloc["new_count"], 0)


class SyntheticEventsAndGateIsolationEntryTests(unittest.TestCase):
    def test_synthetic_events_entry_ok_and_fail(self):
        good = {"ok": True, "totals": {"sites": 3, "violations": 0,
                "baselined_violations": 0, "new_violations": 0}, "new_violations": []}
        e = runner._synthetic_events_check_entry(good, 0)
        self.assertEqual(e["name"], "synthetic_events_audit")
        self.assertTrue(e["ok"])
        bad = dict(good, new_violations=[{"x": 1}])
        self.assertFalse(runner._synthetic_events_check_entry(bad, 1)["ok"])
        empty = dict(good, totals={"sites": 0})
        self.assertFalse(runner._synthetic_events_check_entry(empty, 0)["ok"])

    def test_gate_isolation_entry_ok_and_fail(self):
        good = {"ok": True, "gate_file": "a.rs", "gate4a_present": False,
                "totals": {"violations": 0, "baselined_violations": 0, "new_violations": 0},
                "new_violations": []}
        e = runner._gate_isolation_check_entry(good, 0)
        self.assertEqual(e["name"], "gate_isolation_audit")
        self.assertTrue(e["ok"])
        self.assertFalse(runner._gate_isolation_check_entry(dict(good, gate_file=""), 0)["ok"])
        self.assertFalse(runner._gate_isolation_check_entry(dict(good, new_violations=[1]), 1)["ok"])

    def test_pci_bus_touch_entry_ok_and_fail(self):
        good = {"ok": True, "baseline_present": True,
                "totals": {"sites": 53, "violations": 2,
                           "baselined_violations": 2, "new_violations": 0},
                "new_violations": []}
        e = runner._pci_bus_touch_check_entry(good, 0)
        self.assertEqual(e["name"], "pci_bus_touch_audit")
        self.assertTrue(e["ok"])
        self.assertEqual(e["violation_count"], 2)
        bad = dict(good, new_violations=[{"x": 1}])
        self.assertFalse(runner._pci_bus_touch_check_entry(bad, 1)["ok"])
        self.assertFalse(runner._pci_bus_touch_check_entry(dict(good, ok=False), 0)["ok"])

    def test_debug_break_entry_ok_and_fail(self):
        good = {"ok": True, "baseline_present": True,
                "totals": {"sites": 10, "violations": 1,
                           "baselined_violations": 1, "new_violations": 0},
                "new_violations": []}
        e = runner._debug_break_check_entry(good, 0)
        self.assertEqual(e["name"], "debug_break_audit")
        self.assertTrue(e["ok"])
        self.assertEqual(e["violation_count"], 1)
        bad = dict(good, new_violations=[{"x": 1}])
        self.assertFalse(runner._debug_break_check_entry(bad, 1)["ok"])
        self.assertFalse(runner._debug_break_check_entry(dict(good, ok=False), 0)["ok"])

    def test_dma_allocation_entry_ok_and_fail(self):
        good = {"ok": True, "baseline_present": True,
                "totals": {"sites": 90, "violations": 90,
                           "baselined_violations": 90, "new_violations": 0},
                "new_violations": []}
        e = runner._dma_allocation_check_entry(good, 0)
        self.assertEqual(e["name"], "dma_allocation_audit")
        self.assertTrue(e["ok"])
        self.assertEqual(e["baselined_count"], 90)
        bad = dict(good, new_violations=[{"x": 1}])
        self.assertFalse(runner._dma_allocation_check_entry(bad, 1)["ok"])
        self.assertFalse(runner._dma_allocation_check_entry(dict(good, ok=False), 0)["ok"])


class ParityTimeoutEnvTests(unittest.TestCase):
    """Pin the ``NVDRIVER_PARITY_TIMEOUT_S`` override for parity_tests.

    The nested parity suite timeout defaults to 300 s and can be
    raised via the ``NVDRIVER_PARITY_TIMEOUT_S`` environment variable
    (e.g. 1200 under heavy host load); unset, unparsable, or
    non-positive values fall back to 300. No other check's timeout
    changes.
    """

    def test_default_when_env_unset(self) -> None:
        self.assertEqual(runner.DEFAULT_PARITY_TIMEOUT_S, 300)
        self.assertEqual(runner._parity_timeout_s({}), 300)

    def test_override_parsed(self) -> None:
        env = {runner.PARITY_TIMEOUT_ENV: "1200"}
        self.assertEqual(runner.PARITY_TIMEOUT_ENV, "NVDRIVER_PARITY_TIMEOUT_S")
        self.assertEqual(runner._parity_timeout_s(env), 1200)

    def test_invalid_or_nonpositive_falls_back_to_default(self) -> None:
        for raw in ("abc", "", "0", "-5", "1.5"):
            env = {runner.PARITY_TIMEOUT_ENV: raw}
            self.assertEqual(runner._parity_timeout_s(env), 300, raw)

    def test_check_unittest_suite_forwards_timeout(self) -> None:
        captured = {}

        def fake_run(argv, root, env_extra=None, **kwargs):
            captured.update(kwargs)
            return SimpleNamespace(
                returncode=0, stdout="", stderr="Ran 3 tests in 0.1s"
            )

        with mock.patch.object(runner, "_run", fake_run):
            entry = runner._check_unittest_suite(
                ROOT, "parity_tests", "tests/parity", timeout=1200
            )
        self.assertTrue(entry["ok"], entry)
        self.assertEqual(captured.get("timeout"), 1200)

        captured.clear()
        with mock.patch.object(runner, "_run", fake_run):
            entry = runner._check_unittest_suite(
                ROOT, "pe_gate_tests", "tests/kernel-module-gate"
            )
        self.assertTrue(entry["ok"], entry)
        self.assertNotIn("timeout", captured)


if __name__ == "__main__":
    unittest.main()
