#!/usr/bin/env python3
"""Unit fixture tests for tools/check_dxgk_refactor_invariance.py.

Host-only static fixtures (temp git repos, no kernel build / VM / GPU):
- GREEN: moving a function between dxgk-owned files preserves all invariants.
- RED: changed klog tag, removed unsafe site, pub -> pub(crate), private -> pub.
Also verifies the script documents the companion IRQL/stack/panic/unsafe/klog
audits and exposes --run-companion-audits.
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

import check_dxgk_refactor_invariance as inv  # noqa: E402

TOOL = ROOT / "tools" / "check_dxgk_refactor_invariance.py"

BASE_DXGK = """\
pub struct DriverInitializationData {
    pub dxgk_ddi_foo: Option<u32>,
}
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_foo) == 0x10);
impl DriverInitializationData {
    fn init_in_place() {
        table.dxgk_ddi_foo = Some(dxgk_ddi_foo);
    }
}
pub fn exported() -> u32 { 1 }
pub(crate) fn crate_only() -> u32 { 2 }
pub(super) fn super_only() -> u32 { 3 }
fn private_helper() -> u32 { 4 }
unsafe extern "system" fn dxgk_ddi_foo(a: u32) -> u32 {
    klog::record(b"FooT", u64::from(a), 0, 0, 0);
    // SAFETY: fixture unsafe block is intentional and covered.
    unsafe { crate::nt::KeStallExecutionProcessor(1) };
    a
}
"""

BASE_KLOG = """\
const NOISY: [&[u8]; 1] = [b"X"];
"""


def git(repo: Path, *args: str) -> str:
    return subprocess.check_output(
        ["git", "-C", str(repo), *args], text=True, stderr=subprocess.STDOUT
    )


class RefactorInvarianceFixtureTests(unittest.TestCase):
    def _make_repo(self) -> Path:
        repo = Path(tempfile.mkdtemp(prefix="dxgk-inv-test-"))
        git(repo, "init", "-q")
        git(repo, "config", "user.email", "fixture@example.invalid")
        git(repo, "config", "user.name", "fixture")
        src = repo / "kernel-wddm" / "src"
        (src / "dxgk").mkdir(parents=True)
        (src / "dxgk.rs").write_text(BASE_DXGK, encoding="utf-8")
        (src / "klog.rs").write_text(BASE_KLOG, encoding="utf-8")
        git(repo, "add", ".")
        git(repo, "commit", "-qm", "base")
        return repo

    def _write_head(self, repo: Path, files: dict) -> None:
        src = repo / "kernel-wddm" / "src"
        for rel, text in files.items():
            path = src / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8")
        git(repo, "add", ".")
        git(repo, "commit", "-qm", "head")

    def _run(self, repo: Path, head: str = "HEAD") -> tuple[int, dict]:
        return inv.run(repo, "HEAD~1", head)

    def test_moved_function_green(self) -> None:
        repo = self._make_repo()
        sub = BASE_DXGK[BASE_DXGK.index("unsafe extern") :]
        facade = BASE_DXGK[: BASE_DXGK.index("unsafe extern")] + "pub use sub::*;\n"
        self._write_head(repo, {"dxgk.rs": facade, "dxgk/sub.rs": sub})
        rc, report = self._run(repo)
        self.assertEqual(rc, 0, report["failures"])
        self.assertTrue(report["ok"])
        self.assertGreaterEqual(len(report["head"]["files"]), 2)
        self.assertEqual(report["summary"]["ddi_handlers"], 1)
        self.assertEqual(report["summary"]["unsafe_sites"], 1)

    def test_changed_klog_tag_red(self) -> None:
        repo = self._make_repo()
        self._write_head(
            repo,
            {"dxgk.rs": BASE_DXGK.replace('b"FooT"', 'b"BadT"')},
        )
        rc, report = self._run(repo)
        self.assertEqual(rc, 1)
        self.assertFalse(report["ok"])
        joined = "\n".join(report["failures"])
        self.assertIn("klog record sites per enclosing function changed", joined)
        self.assertIn("BadT", joined)

    def test_removed_unsafe_site_red(self) -> None:
        repo = self._make_repo()
        changed = BASE_DXGK.replace(
            "    // SAFETY: fixture unsafe block is intentional and covered.\n"
            "    unsafe { crate::nt::KeStallExecutionProcessor(1) };\n",
            "",
        )
        self.assertNotEqual(changed, BASE_DXGK)
        self._write_head(repo, {"dxgk.rs": changed})
        rc, report = self._run(repo)
        self.assertEqual(rc, 1)
        joined = "\n".join(report["failures"])
        self.assertIn("unsafe-site count changed", joined)

    def test_visibility_narrowing_pub_to_pub_crate_red(self) -> None:
        repo = self._make_repo()
        changed = BASE_DXGK.replace(
            "pub fn exported() -> u32 { 1 }",
            "pub(crate) fn exported() -> u32 { 1 }",
        )
        self._write_head(repo, {"dxgk.rs": changed})
        rc, report = self._run(repo)
        self.assertEqual(rc, 1)
        joined = "\n".join(report["failures"])
        self.assertIn("item visibility inventory changed", joined)
        self.assertIn("fn:exported", joined)
        self.assertIn("['pub'] -> ['pub(crate)']", joined)

    def test_internal_visibility_relocation_private_to_pub_in_dxgk_green(self) -> None:
        repo = self._make_repo()
        helper = "fn private_helper() -> u32 { 4 }\n"
        self.assertIn(helper, BASE_DXGK)
        facade = BASE_DXGK.replace(helper, "")
        self._write_head(
            repo,
            {
                "dxgk.rs": facade,
                "dxgk/context.rs": "pub(in crate::dxgk) fn private_helper() -> u32 { 4 }\n",
            },
        )
        rc, report = self._run(repo)
        self.assertEqual(rc, 0, report["failures"])
        self.assertTrue(report["ok"])

    def test_exported_visibility_narrowed_to_pub_in_crate_dxgk_red(self) -> None:
        repo = self._make_repo()
        func = "pub(crate) fn crate_only() -> u32 { 2 }\n"
        self.assertIn(func, BASE_DXGK)
        facade = BASE_DXGK.replace(func, "")
        self._write_head(
            repo,
            {
                "dxgk.rs": facade,
                "dxgk/context.rs": "pub(in crate::dxgk) fn crate_only() -> u32 { 2 }\n",
            },
        )
        rc, report = self._run(repo)
        self.assertEqual(rc, 1)
        joined = "\n".join(report["failures"])
        self.assertIn("item visibility inventory changed", joined)
        self.assertIn("fn:crate_only", joined)
        self.assertIn("['pub(crate)'] -> ['pub(incrate::dxgk)']", joined)

    def test_visibility_widening_private_to_pub_red(self) -> None:
        repo = self._make_repo()
        changed = BASE_DXGK.replace(
            "fn private_helper() -> u32 { 4 }",
            "pub fn private_helper() -> u32 { 4 }",
        )
        self._write_head(repo, {"dxgk.rs": changed})
        rc, report = self._run(repo)
        self.assertEqual(rc, 1)
        joined = "\n".join(report["failures"])
        self.assertIn("item visibility inventory changed", joined)
        self.assertIn("fn:private_helper", joined)
        self.assertIn("['private'] -> ['pub']", joined)

    def test_companion_audits_documented_and_json(self) -> None:
        repo = self._make_repo()
        rc, report = inv.run(repo, "HEAD", "HEAD")
        self.assertEqual(rc, 0)
        names = {entry["name"] for entry in report["companion_audits_required"]}
        self.assertEqual(
            names,
            {
                "irql_docs",
                "kernel_stack_frames",
                "panic_sites",
                "unsafe_safety",
                "klog_budget",
            },
        )
        # CLI exposes --run-companion-audits and prints the required list.
        proc = subprocess.run(
            [
                sys.executable,
                str(TOOL),
                "--repo",
                str(repo),
                "--base",
                "HEAD",
                "--head",
                "HEAD",
            ],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("companion audits required per commit", proc.stdout)
        self.assertIn("--run-companion-audits", Path(TOOL).read_text(encoding="utf-8"))
        self.assertIn(
            "companion_audits_required",
            json.loads(
                subprocess.check_output(
                    [
                        sys.executable,
                        str(TOOL),
                        "--repo",
                        str(repo),
                        "--base",
                        "HEAD",
                        "--head",
                        "HEAD",
                        "--json",
                    ],
                    text=True,
                )
            ),
        )


if __name__ == "__main__":
    unittest.main()
