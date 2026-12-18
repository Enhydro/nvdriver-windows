#!/usr/bin/env python3
"""Unit tests for the per-module test-coverage matrix auditor.

Synthetic fixture trees exercise: module discovery (including
``<name>/tests.rs`` companion folding regardless of path sort
order), unit-test counting, integration vs fuzz/differential
presence by name match in ``tests/``, oracle-vector detection,
docs/AGENTS pointer detection, baseline shrink-only semantics
(path-keyed, line-shift immune), and Markdown/JSON shape. The
real-repo test asserts internal consistency and that the committed
baseline has no new gaps.
"""

from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from audit_test_coverage_matrix import (  # noqa: E402
    audit_test_coverage,
    gap_keys,
    load_baseline,
    new_gaps,
    render_markdown,
    write_baseline,
)


def _write(root: Path, rel: str, text: str) -> None:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def _fixture() -> tempfile.TemporaryDirectory:
    td = tempfile.TemporaryDirectory()
    root = Path(td.name)
    _write(
        root,
        "src/nvidia/src/foo_model.rs",
        "pub fn answer() -> u32 { 42 }\n"
        "#[cfg(test)]\nmod tests {\n"
        "    #[test]\n"
        "    fn hand_built_vectors() { assert_eq!(super::answer(), 42); }\n"
        "}\n",
    )
    _write(
        root,
        "src/nvidia/src/bar_model.rs",
        "pub fn value() -> u32 { 1 }\n",
    )
    _write(
        root,
        "src/nvidia/src/bar_model/tests.rs",
        "#[test]\nfn t1() { assert_eq!(super::value(), 1); }\n"
        "#[test]\nfn t2() { assert_eq!(super::value(), 1); }\n",
    )
    _write(
        root,
        "src/nvidia/src/bar_model/tests/sibling.rs",
        "#[test]\nfn t3() { assert_eq!(super::value(), 1); }\n",
    )
    _write(root, "src/nvidia/src/plain.rs", "pub fn go() {}\n")
    _write(
        root,
        "src/nvidia/tests/fuzz_models.rs",
        "use nv_win_core::gpu::foo_model::answer;\n"
        "#[test]\nfn fuzz_foo() { let _ = answer(); }\n",
    )
    _write(
        root,
        "src/nvidia/tests/plain_test.rs",
        "use nv_win_core::plain::go;\n#[test]\nfn t() { go(); }\n",
    )
    _write(root, "src/common/abi/src/baz.rs", "pub fn zed() {}\n")
    _write(
        root,
        "docs/NOTES.md",
        "# Notes\nfoo_model is mentioned here.\n",
    )
    _write(root, "AGENTS.md", "# Rules\nplain is mentioned here too.\n")
    return td


def _by_file(report: dict) -> dict:
    return {str(r["file"]): r for r in report["modules"]}


class FixtureTests(unittest.TestCase):
    def test_presence_matrix(self) -> None:
        with _fixture() as td:
            report = audit_test_coverage(Path(td))
            rows = _by_file(report)
            foo = rows["src/nvidia/src/foo_model.rs"]
            self.assertEqual(foo["unit_tests"], 1)
            self.assertTrue(foo["vectors"])
            self.assertEqual(
                foo["fuzz_diff_tests"], ["src/nvidia/tests/fuzz_models.rs"]
            )
            self.assertTrue(foo["docs"])
            self.assertFalse(foo["in_agents"])

            bar = rows["src/nvidia/src/bar_model.rs"]
            self.assertEqual(
                bar["unit_tests"],
                3,
                "companion tests.rs and sibling tests/*.rs must fold",
            )
            self.assertNotIn(
                "src/nvidia/src/bar_model/tests/sibling.rs",
                rows,
                "sibling test modules must not become production rows",
            )

            plain = rows["src/nvidia/src/plain.rs"]
            self.assertEqual(plain["unit_tests"], 0)
            self.assertEqual(plain["integration_tests"], ["src/nvidia/tests/plain_test.rs"])
            self.assertEqual(plain["fuzz_diff_tests"], [])
            self.assertTrue(plain["in_agents"])

            baz = rows["src/common/abi/src/baz.rs"]
            self.assertEqual(baz["crate"], "nv-win-abi")
            self.assertEqual(baz["fuzz_diff_tests"], [])

            gaps = gap_keys(report)
            self.assertIn("src/nvidia/src/plain.rs", gaps)
            self.assertIn("src/common/abi/src/baz.rs", gaps)
            self.assertNotIn("src/nvidia/src/foo_model.rs", gaps)
            self.assertEqual(report["totals"]["no_fuzz_diff"], len(gaps))

    def test_baseline_shrink_only_and_line_shift_immune(self) -> None:
        with _fixture() as td:
            root = Path(td)
            report = audit_test_coverage(root)
            baseline_path = root / "tools/test_coverage_baseline.json"
            count = write_baseline(report, baseline_path)
            self.assertEqual(count, len(gap_keys(report)))
            known = load_baseline(baseline_path)
            self.assertEqual(new_gaps(report, known), [])

            # Shrinking the gap set (adding a fuzz mention) stays ok.
            _write(
                root,
                "src/nvidia/tests/fuzz_more.rs",
                "use nv_win_core::plain::go;\n#[test]\nfn f() { go(); }\n",
            )
            shrunk = audit_test_coverage(root)
            self.assertEqual(new_gaps(shrunk, known), [])
            self.assertNotIn(
                "src/nvidia/src/plain.rs", gap_keys(shrunk)
            )

            # A brand-new gap module is detected against the baseline.
            _write(root, "src/nvidia/src/new_gap.rs", "pub fn n() {}\n")
            grown = audit_test_coverage(root)
            self.assertEqual(
                new_gaps(grown, known), ["src/nvidia/src/new_gap.rs"]
            )

            # Baseline file shape is stable JSON with sorted modules.
            data = json.loads(baseline_path.read_text(encoding="utf-8"))
            self.assertEqual(data["modules"], sorted(data["modules"]))

    def test_markdown_shape(self) -> None:
        with _fixture() as td:
            report = audit_test_coverage(Path(td))
            md = render_markdown(report)
            self.assertIn("Machine-generated by `tools/audit_test_coverage_matrix.py`", md)
            self.assertIn("| foo_model | nv-win-core | 1 | yes | yes | yes |", md)
            self.assertIn("## Modules without fuzz/differential tests", md)
            self.assertIn("`src/common/abi/src/baz.rs`", md)


def _write_registry(root: Path, rows) -> None:
    _write(
        root,
        "tools/source_pin_registry.tsv",
        "# test registry\n" + "\n".join(rows) + "\n",
    )


class RegistryPortionRegressionTests(unittest.TestCase):
    """RED/GREEN regression for split companions/portions (c799db14 defects)."""

    def test_registered_companion_chunks_keep_unit_tests_at_40(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            _write(root, "src/nvidia/src/gpu/vram_vaspace_model.rs", "pub fn go() {}\n")
            _write(
                root,
                "src/nvidia/src/gpu/vram_vaspace_model/tests.rs",
                "// split companion root (no tests here)\n",
            )
            chunks = []
            for part in range(4):
                tests = "\n".join(
                    f"#[test]\nfn vram_t_{part}_{i}() {{}}\n" for i in range(10)
                )
                rel = f"src/nvidia/src/gpu/vram_vaspace_model/tests/chunk_{part}.rs"
                _write(root, rel, tests)
                chunks.append(rel)
            row = (
                "src/nvidia/src/gpu/vram_vaspace_model/tests.rs\t"
                "src/nvidia/src/gpu/vram_vaspace_model/tests.rs\t"
                + ",".join(chunks)
            )
            # With the chunks registered as portions of tests.rs, the
            # companion must expand via registry.paths_for() to all 4 chunks.
            # (This row was 40 -> 0 before the c799db14 fix.)
            _write_registry(root, [row])
            report = audit_test_coverage(root)
            rows = _by_file(report)
            vram = rows["src/nvidia/src/gpu/vram_vaspace_model.rs"]
            self.assertEqual(vram["unit_tests"], 40, vram)
            for chunk in chunks:
                self.assertNotIn(chunk, rows)
            self.assertIn(
                "src/nvidia/src/gpu/vram_vaspace_model.rs",
                gap_keys(report),
                "no fuzz/diff test mentions vram in this fixture",
            )

            # RED control: the same 4 chunk files without registration fold via
            # the legacy sibling branch only because their path contains
            # tests/; the registered-portion case above is the regression.
            _write_registry(root, [])
            legacy = audit_test_coverage(root)
            self.assertEqual(
                _by_file(legacy)["src/nvidia/src/gpu/vram_vaspace_model.rs"]["unit_tests"],
                40,
            )

    def test_registered_fuzz_portion_inherits_facade_flag_even_common_stem(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            _write(root, "src/nvidia/src/foo_model.rs", "pub fn go() {}\n")
            _write(root, "src/nvidia/src/bar_model.rs", "pub fn go() {}\n")
            _write(root, "src/nvidia/tests/fuzz_models.rs", "// split suite root\n")
            core_rel = "src/nvidia/tests/fuzz_models/core_models.rs"
            common_rel = "src/nvidia/tests/fuzz_models/common.rs"
            _write(root, core_rel, "fn f() { foo_model::go(); }\n")
            _write(root, common_rel, "fn g() { bar_model::go(); }\n")
            _write_registry(
                root,
                [
                    "src/nvidia/tests/fuzz_models.rs\tsrc/nvidia/tests/fuzz_models.rs\t"
                    f"{core_rel},{common_rel}"
                ],
            )
            report = audit_test_coverage(root)
            rows = _by_file(report)
            foo = rows["src/nvidia/src/foo_model.rs"]
            bar = rows["src/nvidia/src/bar_model.rs"]
            self.assertEqual(foo["fuzz_diff_tests"], [core_rel], foo)
            self.assertEqual(bar["fuzz_diff_tests"], [common_rel], bar)
            self.assertEqual(new_gaps(report, set()), [])
            self.assertNotIn("src/nvidia/src/foo_model.rs", gap_keys(report))
            self.assertNotIn("src/nvidia/src/bar_model.rs", gap_keys(report))

            # RED mutant: unregister the portions; the facade has no mentions
            # and the non-fuzz chunk stems must no longer count as fuzz/diff.
            _write_registry(
                root,
                ["src/nvidia/tests/fuzz_models.rs\tsrc/nvidia/tests/fuzz_models.rs"],
            )
            mutant = audit_test_coverage(root)
            mrows = _by_file(mutant)
            self.assertEqual(mrows["src/nvidia/src/foo_model.rs"]["fuzz_diff_tests"], [])
            self.assertEqual(mrows["src/nvidia/src/bar_model.rs"]["fuzz_diff_tests"], [])
            self.assertIn("src/nvidia/src/foo_model.rs", gap_keys(mutant))
            self.assertIn("src/nvidia/src/bar_model.rs", gap_keys(mutant))


class RealRepoTests(unittest.TestCase):
    # The real-repo scan is the expensive part of this module; both tests
    # assert read-only properties of the same deterministic report, so it is
    # computed once per process instead of once per test.
    _report = None

    @classmethod
    def real_report(cls):
        if cls._report is None:
            cls._report = audit_test_coverage(ROOT)
        return cls._report

    def test_internal_consistency(self) -> None:
        report = self.real_report()
        rows = report["modules"]
        totals = report["totals"]
        self.assertEqual(totals["modules"], len(rows))
        self.assertEqual(totals["no_fuzz_diff"], len(report["gap_modules"]))
        self.assertEqual(
            totals["with_fuzz_diff_tests"] + totals["no_fuzz_diff"],
            totals["modules"],
        )
        self.assertEqual(
            totals["wired"] + totals["partial"] + totals["unwired"] + totals["wired_na"],
            totals["modules"],
        )
        for row in rows:
            for key in (
                "key", "name", "crate", "file", "unit_tests",
                "integration_tests", "fuzz_diff_tests", "vectors",
                "docs", "in_agents", "wired",
            ):
                self.assertIn(key, row)

    def test_committed_baseline_has_no_new_gaps(self) -> None:
        baseline_path = ROOT / "tools/test_coverage_baseline.json"
        if not baseline_path.exists():
            self.skipTest("baseline not yet generated")
        report = self.real_report()
        known = load_baseline(baseline_path)
        self.assertEqual(new_gaps(report, known), [])

    def test_committed_baseline_equals_gap_set(self) -> None:
        # Shrink-only enforcement, growth side (G5-3 hardening): the
        # committed baseline must be EXACTLY the current gap set
        # (generator output), so baseline growth without a
        # corresponding gap (re-adding a covered module) is RED just
        # like a dropped real gap. new_gaps alone is growth-blind by
        # construction (gaps - baseline).
        baseline_path = ROOT / "tools/test_coverage_baseline.json"
        if not baseline_path.exists():
            self.skipTest("baseline not yet generated")
        report = self.real_report()
        known = load_baseline(baseline_path)
        gaps = gap_keys(report)
        self.assertEqual(
            sorted(known),
            sorted(gaps),
            "committed baseline must equal generator gap set exactly: "
            f"extra={sorted(known - gaps)} missing={sorted(gaps - known)}",
        )


if __name__ == "__main__":
    unittest.main()
