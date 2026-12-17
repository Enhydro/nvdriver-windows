#!/usr/bin/env python3
"""Unit tests for the STEP0 dump-validation gate (S0-1..S0-7).

Synthetic packet fixtures only — no VM, guest, kd session, or hardware
access. Each S0 row has an independent failing fixture; the clean
fixture passes all rows and leaves ``gate_escalation`` verdicts
unchanged.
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

from gate_escalation import decode_gate_evidence  # noqa: E402
from step0_validate import (  # noqa: E402
    KLOG_RING_CAP_BYTES,
    validate_step0,
)

TOOL = ROOT / "tools" / "vmrun" / "step0_validate.py"
SELECTOR_AUDIT_OK = json.dumps({"ok": True, "findings": []})
SELECTOR_AUDIT_BAD = json.dumps(
    {
        "ok": False,
        "findings": [{"id": "D2_BARE_LEGACY", "severity": "critical"}],
    }
)
PREFLIGHT_OK = json.dumps(
    {
        "ok": True,
        "blocked": False,
        "checks": [{"name": "launch_gate", "ok": True}],
    }
)
PREFLIGHT_BAD = json.dumps(
    {
        "ok": False,
        "blocked": True,
        "checks": [{"name": "launch_gate", "ok": False}],
    }
)
QEMU_OK = json.dumps(
    {"filename": "disk.qcow2", "check-errors": 0, "leaked-clusters": 0}
)
QEMU_BAD = json.dumps({"filename": "disk.qcow2", "check-errors": 2})
SHA = "a" * 64

KLOG_CLEAN = (
    "EvoGate a=0x4 b=0xff c=0x4 d=0x54\n"
    "EvoAlloc a=0x1 b=0x0 c=0x7ec45000 d=0x0\n"
    "G5Jnl a=0xa b=0x0 c=0x0 d=0x0\n"
    "G5Jnl a=0x1000a b=0x1 c=0x0 d=0x0\n"
    "G5Jnl a=0x6001e b=0x2 c=0x0 d=0x0\n"
)
KDLOG_CLEAN = "0: kd> g\n4: kd> !analyze -v\nno errors\n"
HOST_JOURNAL_CLEAN = "Dec 16 12:00:00 host kernel: nvme0: controller is ready.\n"
MANIFEST = {
    "build_id": "gate-000000",
    "sys_sha256": SHA,
    "ts_unit": "ns",
    "run_kind": "vfio",
}


def clean_inputs(**overrides):
    inputs = dict(
        klog_bytes=KLOG_CLEAN.encode("utf-8"),
        stage="6b",
        kdlog_text=KDLOG_CLEAN,
        host_journal_text=HOST_JOURNAL_CLEAN,
        preflight_json_text=PREFLIGHT_OK,
        qemu_img_check_texts=[QEMU_OK],
        gate_first="4",
        kick_first="1",
        lock_first="D",
        selector_audit_text=SELECTOR_AUDIT_OK,
        manifest_text=json.dumps(MANIFEST),
        deployed_sha256=SHA,
    )
    inputs.update(overrides)
    return inputs


def failed_ids(report):
    return list(report["failed"])


class Step0RowTests(unittest.TestCase):
    def test_clean_fixture_passes_all_rows(self):
        report = validate_step0(**clean_inputs())
        self.assertEqual(report["overall"], "PASS", report)
        self.assertEqual(report["failed"], [])
        self.assertEqual(
            [row["id"] for row in report["rows"]],
            ["S0-1", "S0-2", "S0-3", "S0-4", "S0-5", "S0-6", "S0-7"],
        )
        for row in report["rows"]:
            self.assertTrue(row["ok"], row)

    def test_s0_1_fails_on_full_ring_and_bad_utf8(self):
        padded = KLOG_CLEAN.encode("utf-8") + b"\n" * (
            KLOG_RING_CAP_BYTES - len(KLOG_CLEAN.encode("utf-8"))
        )
        report = validate_step0(**clean_inputs(klog_bytes=padded))
        self.assertEqual(report["overall"], "FAIL")
        self.assertIn("S0-1", failed_ids(report))
        self.assertTrue(next(r for r in report["rows"] if r["id"] == "S0-1")["ok"] is False)

        report_utf8 = validate_step0(
            **clean_inputs(klog_bytes=b"\xff\xfe" + KLOG_CLEAN.encode("utf-8"))
        )
        self.assertIn("S0-1", failed_ids(report_utf8))

        report_missing = validate_step0(**clean_inputs(klog_bytes=None))
        self.assertIn("S0-1", failed_ids(report_missing))

    def test_s0_2_fails_on_unparsed_line(self):
        klog = KLOG_CLEAN + "9invalid a=0x0 b=0x0 c=0x0 d=0x0\n"
        report = validate_step0(**clean_inputs(klog_bytes=klog.encode("utf-8")))
        self.assertEqual(report["overall"], "FAIL")
        self.assertIn("S0-2", failed_ids(report))
        row = next(r for r in report["rows"] if r["id"] == "S0-2")
        self.assertIn("unparsed", row["detail"])
        self.assertTrue(next(r for r in report["rows"] if r["id"] == "S0-1")["ok"])

    def test_s0_3_fails_on_unsealed_open_checkpoint(self):
        klog = (
            "EvoGate a=0x4 b=0xff c=0x4 d=0x54\n"
            "G5Jnl a=0xa b=0x0 c=0x0 d=0x0\n"
        )
        report = validate_step0(**clean_inputs(klog_bytes=klog.encode("utf-8")))
        self.assertEqual(report["overall"], "FAIL")
        self.assertIn("S0-3", failed_ids(report))
        row = next(r for r in report["rows"] if r["id"] == "S0-3")
        self.assertIn("unsealed", row["detail"])
        self.assertIn("step=10", row["detail"])

    def test_s0_3_is_not_applicable_below_stage_5(self):
        report = validate_step0(**clean_inputs(stage="1", gate_first=None))
        self.assertEqual(report["overall"], "PASS", report)

    def test_s0_4_fails_on_busy_lock(self):
        report = validate_step0(**clean_inputs(lock_first="B"))
        self.assertEqual(report["overall"], "FAIL")
        self.assertIn("S0-4", failed_ids(report))
        row = next(r for r in report["rows"] if r["id"] == "S0-4")
        self.assertIn("busy", row["detail"])

    def test_s0_4_fails_on_token_mismatch(self):
        report = validate_step0(**clean_inputs(gate_first="2"))
        self.assertEqual(report["overall"], "FAIL")
        self.assertIn("S0-4", failed_ids(report))
        row = next(r for r in report["rows"] if r["id"] == "S0-4")
        self.assertIn("token", row["detail"])

    def test_s0_4_fails_when_gate6_selector_artifacts_are_missing(self):
        for field, flag in (
            ("gate_first", "--gate-file"),
            ("kick_first", "--kick-file"),
            ("lock_first", "--lock-file"),
        ):
            with self.subTest(missing=field):
                inputs = clean_inputs(stage="6b")
                inputs[field] = None
                report = validate_step0(**inputs)
                self.assertEqual(report["overall"], "FAIL", report)
                self.assertIn("S0-4", failed_ids(report))
                row = next(r for r in report["rows"] if r["id"] == "S0-4")
                self.assertIn("selector artifact missing", row["detail"])
                self.assertIn(flag, row["detail"])

    def test_s0_4_fails_when_all_gate6_selectors_are_missing(self):
        report = validate_step0(
            **clean_inputs(
                stage="6c",
                klog_bytes=KLOG_CLEAN.replace("a=0x4 b=0xff", "a=0x5 b=0xff").encode("utf-8"),
                gate_first=None,
                kick_first=None,
                lock_first=None,
            )
        )
        self.assertIn("S0-4", failed_ids(report))
        row = next(r for r in report["rows"] if r["id"] == "S0-4")
        for flag in ("--gate-file", "--kick-file", "--lock-file"):
            self.assertIn(flag, row["detail"])

    def test_s0_4_fails_on_unparseable_or_failing_selector_audit(self):
        report = validate_step0(
            **clean_inputs(selector_audit_text="{not json")
        )
        self.assertIn("S0-4", failed_ids(report))
        report2 = validate_step0(
            **clean_inputs(selector_audit_text=SELECTOR_AUDIT_BAD)
        )
        self.assertIn("S0-4", failed_ids(report2))
        row = next(r for r in report2["rows"] if r["id"] == "S0-4")
        self.assertIn("D2_BARE_LEGACY", row["detail"])

    def test_s0_5_fails_on_preflight_or_qemu_check(self):
        report = validate_step0(
            **clean_inputs(preflight_json_text=PREFLIGHT_BAD)
        )
        self.assertIn("S0-5", failed_ids(report))
        report2 = validate_step0(
            **clean_inputs(qemu_img_check_texts=[QEMU_BAD])
        )
        self.assertIn("S0-5", failed_ids(report2))
        report3 = validate_step0(
            **clean_inputs(preflight_json_text=None, qemu_img_check_texts=None)
        )
        self.assertIn("S0-5", failed_ids(report3))

    def test_s0_6_fails_on_bugcheck_and_aer_line(self):
        report = validate_step0(
            **clean_inputs(
                kdlog_text="*** Fatal System Error: VIDEO_TDR_FAILURE (0x116)\n"
            )
        )
        self.assertIn("S0-6", failed_ids(report))
        row = next(r for r in report["rows"] if r["id"] == "S0-6")
        self.assertIn("bugcheck", row["detail"])

        report2 = validate_step0(
            **clean_inputs(
                host_journal_text="vfio-pci 0000:08:00.0: Unable to reset device\n"
            )
        )
        self.assertIn("S0-6", failed_ids(report2))

    def test_s0_6_fails_on_hang_signature(self):
        klog = (
            "EvoGate a=0x4 b=0xff c=0x4 d=0x54\n"
            + "SetVis a=0x0 b=0x1 c=0x0 d=0x0\n" * 4
        )
        report = validate_step0(**clean_inputs(klog_bytes=klog.encode("utf-8")))
        self.assertIn("S0-6", failed_ids(report))
        row = next(r for r in report["rows"] if r["id"] == "S0-6")
        self.assertIn("hang signature", row["detail"])

    def test_s0_7_fails_on_bad_manifest_or_hash_mismatch(self):
        bad_manifest = dict(MANIFEST, sys_sha256="not-hex")
        report = validate_step0(
            **clean_inputs(manifest_text=json.dumps(bad_manifest))
        )
        self.assertIn("S0-7", failed_ids(report))
        report2 = validate_step0(
            **clean_inputs(deployed_sha256="b" * 64)
        )
        self.assertIn("S0-7", failed_ids(report2))
        row = next(r for r in report2["rows"] if r["id"] == "S0-7")
        self.assertIn("mismatch", row["detail"].lower())
        report3 = validate_step0(
            **clean_inputs(manifest_text=json.dumps(dict(MANIFEST, ts_unit="ms")))
        )
        self.assertIn("S0-7", failed_ids(report3))

    def test_s0_7_requires_deployed_hash_for_runtime_claims(self):
        # Missing deployed hash on CLI AND manifest must FAIL closed.
        report = validate_step0(
            **clean_inputs(
                manifest_text=json.dumps(MANIFEST),
                deployed_sha256=None,
            )
        )
        self.assertEqual(report["overall"], "FAIL", report)
        self.assertIn("S0-7", failed_ids(report))
        row = next(r for r in report["rows"] if r["id"] == "S0-7")
        self.assertIn("deployed sys hash missing", row["detail"])

        # Supplying it via the manifest field is accepted and must match.
        manifest_bound = dict(MANIFEST, deployed_sys_sha256=SHA)
        report_manifest = validate_step0(
            **clean_inputs(
                manifest_text=json.dumps(manifest_bound),
                deployed_sha256=None,
            )
        )
        self.assertEqual(report_manifest["overall"], "PASS", report_manifest)
        manifest_mismatch = dict(MANIFEST, deployed_sys_sha256="c" * 64)
        report_bad = validate_step0(
            **clean_inputs(
                manifest_text=json.dumps(manifest_mismatch),
                deployed_sha256=None,
            )
        )
        self.assertIn("S0-7", failed_ids(report_bad))

        # Explicit non-runtime mode is the only way to opt out (non-6x stage).
        report_offline = validate_step0(
            **clean_inputs(
                stage="1",
                gate_first=None,
                manifest_text=json.dumps(MANIFEST),
                deployed_sha256=None,
                non_runtime=True,
            )
        )
        self.assertEqual(report_offline["overall"], "PASS", report_offline)

    def test_non_runtime_rejected_with_claimed_gate6_stage(self):
        # Gate-6 packet tokens (docs/GATE6_EVIDENCE_PACKET.md §10.2):
        # 6a=3, 6b=4, 6c=5, 6d=6.
        stage_tokens = {"6a": "3", "6b": "4", "6c": "5", "6d": "6"}
        for stage, token in stage_tokens.items():
            with self.subTest(stage=stage):
                klog = KLOG_CLEAN.replace(
                    "a=0x4 b=0xff", f"a=0x{token} b=0xff"
                )
                report = validate_step0(
                    **clean_inputs(
                        stage=stage,
                        klog_bytes=klog.encode("utf-8"),
                        gate_first=token,
                        deployed_sha256=SHA,
                        non_runtime=True,
                    )
                )
                self.assertEqual(report["overall"], "FAIL", report)
                self.assertEqual(failed_ids(report), ["S0-7"], report)
                row = next(r for r in report["rows"] if r["id"] == "S0-7")
                self.assertIn("non-runtime mode is invalid", row["detail"])
                self.assertIn(stage, row["detail"])

    def test_non_runtime_with_no_stage_still_works(self):
        inputs = clean_inputs(
            gate_first=None,
            deployed_sha256=None,
            non_runtime=True,
        )
        inputs.pop("stage")
        report = validate_step0(**inputs)
        self.assertEqual(report["overall"], "PASS", report)
        self.assertEqual(report["stage"], "1")

    def test_gate_escalation_verdict_unchanged_when_step0_green(self):
        before = decode_gate_evidence(KLOG_CLEAN, expect="6b")
        report = validate_step0(**clean_inputs())
        self.assertEqual(report["overall"], "PASS")
        after = decode_gate_evidence(KLOG_CLEAN, expect="6b")
        self.assertEqual(before, after)


class Step0CliTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.dir = Path(self._tmp.name)
        (self.dir / "klog.txt").write_text(KLOG_CLEAN, encoding="utf-8")
        (self.dir / "kd.log").write_text(KDLOG_CLEAN, encoding="utf-8")
        (self.dir / "host.txt").write_text(HOST_JOURNAL_CLEAN, encoding="utf-8")
        (self.dir / "preflight.json").write_text(PREFLIGHT_OK, encoding="utf-8")
        (self.dir / "qemu.json").write_text(QEMU_OK, encoding="utf-8")
        (self.dir / "gate.txt").write_text("4", encoding="utf-8")
        (self.dir / "kick.txt").write_text("1", encoding="utf-8")
        (self.dir / "lock.txt").write_text("D", encoding="utf-8")
        (self.dir / "audit.json").write_text(SELECTOR_AUDIT_OK, encoding="utf-8")
        (self.dir / "manifest.json").write_text(
            json.dumps(MANIFEST), encoding="utf-8"
        )

    def run_cli(self, *args):
        return subprocess.run(
            [sys.executable, str(TOOL), *args],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            check=False,
        )

    def base_args(self):
        return [
            "--klog", str(self.dir / "klog.txt"),
            "--stage", "6b",
            "--kdlog", str(self.dir / "kd.log"),
            "--host-journal", str(self.dir / "host.txt"),
            "--preflight-json", str(self.dir / "preflight.json"),
            "--qemu-img-check", str(self.dir / "qemu.json"),
            "--gate-file", str(self.dir / "gate.txt"),
            "--kick-file", str(self.dir / "kick.txt"),
            "--lock-file", str(self.dir / "lock.txt"),
            "--selector-audit-json", str(self.dir / "audit.json"),
            "--manifest", str(self.dir / "manifest.json"),
            "--deployed-sha256", SHA,
        ]

    def test_cli_clean_passes_json_exit_zero(self):
        proc = self.run_cli(*self.base_args(), "--json")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertEqual(report["overall"], "PASS")
        self.assertEqual(report["failed"], [])

    def test_cli_missing_deployed_hash_fails_runtime_and_non_runtime_flag(self):
        args = [
            arg for arg in self.base_args()
            if arg not in ("--deployed-sha256", SHA)
        ]
        proc = self.run_cli(*args, "--json")
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertIn("S0-7", report["failed"])
        row = next(r for r in report["rows"] if r["id"] == "S0-7")
        self.assertIn("deployed sys hash missing", row["detail"])

        rejected = self.run_cli(*args, "--non-runtime", "--json")
        self.assertEqual(rejected.returncode, 2, rejected.stdout + rejected.stderr)
        self.assertIn("--non-runtime is invalid", rejected.stderr)

    def test_cli_rejects_non_runtime_with_each_gate6_stage(self):
        for stage in ("6a", "6b", "6c", "6d"):
            with self.subTest(stage=stage):
                base = self.base_args()
                idx = base.index("--stage")
                base[idx + 1] = stage
                proc = self.run_cli(*base, "--non-runtime", "--json")
                self.assertEqual(proc.returncode, 2, proc.stdout + proc.stderr)
                self.assertIn("--non-runtime", proc.stderr)
                self.assertIn(stage, proc.stderr)

    def test_cli_non_runtime_with_no_stage_still_works(self):
        def omit(args, option):
            out = []
            skip = False
            for item in args:
                if skip:
                    skip = False
                    continue
                if item == option:
                    skip = True
                    continue
                out.append(item)
            return out

        args = omit(self.base_args(), "--stage")
        args = omit(args, "--deployed-sha256")
        args = omit(args, "--gate-file")
        proc = self.run_cli(*args, "--non-runtime", "--json")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertEqual(report["overall"], "PASS")
        self.assertEqual(report["stage"], "1")

    def test_cli_gate6_missing_selector_file_fails_s0_4(self):
        base = self.base_args()
        args = []
        skip_value = False
        for item in base:
            if skip_value:
                skip_value = False
                continue
            if item == "--kick-file":
                skip_value = True
                continue
            args.append(item)
        proc = self.run_cli(*args, "--json")
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertIn("S0-4", report["failed"])
        row = next(r for r in report["rows"] if r["id"] == "S0-4")
        self.assertIn("kick selector artifact missing", row["detail"])

    def test_cli_failure_exit_one_and_text_output(self):
        (self.dir / "lock.txt").write_text("B", encoding="utf-8")
        proc = self.run_cli(*self.base_args())
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        self.assertIn("STEP0 validation stage=6b: FAIL", proc.stdout)
        self.assertIn("S0-4", proc.stdout)

    def test_cli_missing_klog_path_is_row_failure(self):
        proc = self.run_cli(
            "--klog", str(self.dir / "does-not-exist"),
            "--json",
        )
        # Missing --klog path is a row failure (exit 1), not a tool crash.
        self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
        self.assertIn("S0-1", json.loads(proc.stdout)["failed"])


if __name__ == "__main__":
    unittest.main()
