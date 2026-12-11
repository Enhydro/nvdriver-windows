#!/usr/bin/env python3
"""Unit tests for the kernel-wddm host type-check gate.

A fake `cargo` executable on a private PATH emits canned
`--message-format=json` compiler messages (known-unwinding only,
real error with span, clean, sleep-for-timeout) so the gate logic
is tested without compiling anything. Real-repo coverage is the
--skip-run CLI smoke only; full compiles run via the scorecard.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from check_kernel_wddm_host import (  # noqa: E402
    check_kernel_wddm_host,
    evaluate_feature_result,
    parse_cargo_messages,
    run_feature_check,
)

TOOL = ROOT / "tools" / "check_kernel_wddm_host.py"

KNOWN_LINE = json.dumps(
    {
        "reason": "compiler-message",
        "message": {
            "level": "error",
            "message": "unwinding panics are not supported without std",
            "code": None,
            "spans": [],
        },
    }
)
WARNING_LINE = json.dumps(
    {
        "reason": "compiler-message",
        "message": {
            "level": "warning",
            "message": "unused variable: `x`",
            "code": {"code": "unused_variables"},
            "spans": [
                {"file_name": "src/lib.rs", "line_start": 7, "is_primary": True}
            ],
        },
    }
)
ERROR_LINE = json.dumps(
    {
        "reason": "compiler-message",
        "message": {
            "level": "error",
            "message": "mismatched types",
            "code": {"code": "E0308"},
            "spans": [
                {"file_name": "src/dxgk.rs", "line_start": 42, "is_primary": True}
            ],
        },
    }
)

FAKE_CARGO = """\
#!/bin/sh
case "$FAKE_CARGO_MODE" in
  known)
    printf '%s\\n' "$FAKE_KNOWN_LINE"
    printf '%s\\n' "$FAKE_WARNING_LINE"
    exit 101
    ;;
  other)
    printf '%s\\n' "$FAKE_ERROR_LINE"
    printf '%s\\n' "$FAKE_KNOWN_LINE"
    exit 101
    ;;
  clean)
    printf '%s\\n' "$FAKE_WARNING_LINE"
    exit 0
    ;;
  sleep)
    sleep 5
    exit 0
    ;;
esac
exit 0
"""


class ParseEvaluateTests(unittest.TestCase):
    def test_parse_cargo_messages(self):
        text = "\n".join(
            [KNOWN_LINE, WARNING_LINE, "not json at all", '{"reason":"build-finished"}']
        )
        messages = parse_cargo_messages(text)
        self.assertEqual(len(messages), 2)
        self.assertEqual(messages[0]["level"], "error")
        self.assertEqual(messages[1]["spans"][0]["file"], "src/lib.rs")

    def test_evaluate_known_only_passes(self):
        result = evaluate_feature_result(parse_cargo_messages(KNOWN_LINE + "\n" + WARNING_LINE))
        self.assertTrue(result["ok"])
        self.assertEqual(result["known_unwinding_errors"], 1)
        self.assertEqual(result["warning_count"], 1)
        self.assertEqual(result["errors"], [])

    def test_evaluate_other_error_fails_with_span(self):
        result = evaluate_feature_result(parse_cargo_messages(KNOWN_LINE + "\n" + ERROR_LINE))
        self.assertFalse(result["ok"])
        self.assertEqual(result["errors"][0]["file"], "src/dxgk.rs")
        self.assertEqual(result["errors"][0]["line"], 42)
        self.assertEqual(result["errors"][0]["code"], "E0308")


class FakeCargoRunTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.root = Path(self._tmp.name)
        self.kernel_dir = self.root / "kernel-wddm"
        self.kernel_dir.mkdir(parents=True)
        self.bin_dir = self.root / "bin"
        self.bin_dir.mkdir()
        fake = self.bin_dir / "cargo"
        fake.write_text(FAKE_CARGO, encoding="utf-8")
        fake.chmod(0o755)

    def env_for(self, mode: str) -> dict:
        env = dict(os.environ)
        env["PATH"] = str(self.bin_dir) + os.pathsep + env.get("PATH", "")
        env["FAKE_CARGO_MODE"] = mode
        env["FAKE_KNOWN_LINE"] = KNOWN_LINE
        env["FAKE_WARNING_LINE"] = WARNING_LINE
        env["FAKE_ERROR_LINE"] = ERROR_LINE
        return env

    def test_run_known_unwinding_only_passes(self):
        feat = run_feature_check(
            self.kernel_dir, "full-wddm", ["--no-default-features"], 30,
            env_extra=self.env_for("known"),
        )
        self.assertTrue(feat["ok"], feat)
        self.assertEqual(feat["exit_code"], 101)
        self.assertEqual(feat["known_unwinding_errors"], 1)
        self.assertEqual(feat["warning_count"], 1)

    def test_run_other_error_fails(self):
        feat = run_feature_check(
            self.kernel_dir, "display-only", [], 30,
            env_extra=self.env_for("other"),
        )
        self.assertFalse(feat["ok"])
        self.assertEqual(feat["errors"][0]["file"], "src/dxgk.rs")

    def test_run_clean_passes(self):
        feat = run_feature_check(
            self.kernel_dir, "display-only", [], 30,
            env_extra=self.env_for("clean"),
        )
        self.assertTrue(feat["ok"], feat)
        self.assertEqual(feat["exit_code"], 0)

    def test_run_timeout(self):
        feat = run_feature_check(
            self.kernel_dir, "display-only", [], 1,
            env_extra=self.env_for("sleep"),
        )
        self.assertTrue(feat["timed_out"])
        self.assertFalse(feat["ok"])

    def test_run_cargo_missing(self):
        empty_bin = self.root / "empty-bin"
        empty_bin.mkdir()
        env = dict(os.environ)
        env["PATH"] = str(empty_bin)
        feat = run_feature_check(
            self.kernel_dir, "display-only", [], 30, env_extra=env
        )
        self.assertTrue(feat["cargo_missing"])
        self.assertFalse(feat["ok"])

    def test_skip_run_report(self):
        report = check_kernel_wddm_host(self.root, skip_run=True)
        self.assertTrue(report["ok"])
        self.assertTrue(report["skipped"])
        self.assertEqual(
            [f["name"] for f in report["features"]],
            ["full-wddm", "display-only"],
        )
        self.assertTrue(all(f["skipped"] for f in report["features"]))


class CliTests(unittest.TestCase):
    def run_cli(self, *args, env=None):
        return subprocess.run(
            [sys.executable, str(TOOL), *args],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
            env=env,
        )

    def test_cli_skip_run_json_real_repo(self):
        proc = self.run_cli("--skip-run", "--json")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertTrue(report["ok"])
        self.assertTrue(report["skipped"])
        self.assertEqual(len(report["features"]), 2)

    def test_cli_missing_kernel_dir_exit_2(self):
        with tempfile.TemporaryDirectory() as tmp:
            proc = self.run_cli("--root", tmp, "--skip-run")
            self.assertEqual(proc.returncode, 2, proc.stdout + proc.stderr)


if __name__ == "__main__":
    unittest.main()
