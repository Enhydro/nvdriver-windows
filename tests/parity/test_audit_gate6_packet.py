#!/usr/bin/env python3
"""Unit tests for the gate-6 evidence-packet checker.

Synthetic packet fixtures only — no VM, guest, kd session, or
hardware access. The 5b substrate verdict is produced by the reused
G5-8 decoder (``decode_gate_evidence``); fixtures use gate-2-shaped
klog lines (substrate WARN, never FAIL) plus packet-specific legs.
Covers: claimed 6a fail-closed on capped visibility evidence, 6b
validation with a prior-stage reference, synthetic-only vblank FAIL,
missing artifact FAIL, chain-rule INCONCLUSIVE, 6c-no-emitter
INCONCLUSIVE, unreadable packet, and the CLI exit codes.
"""

from __future__ import annotations

import contextlib
import io
import json
import re
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from audit_gate6_packet import (  # noqa: E402
    KLOG_RING_CAP_BYTES,
    SETVIS_KLOG_CAP,
    main,
    validate_packet,
)
from refactor2_logical_sources import is_r2_portion, read_text_for  # noqa: E402
from source_pin_registry import load_registry, read_logical_source  # noqa: E402

SHA = "a" * 64

KLOG_BASE = (
    "EvoGate a=0x2 b=0xff c=0x4 d=0x54\n"
    "EvoAlloc a=0x1 b=0x0 c=0x7ec45000 d=0x0\n"
    "EvoAlloc a=0x2 b=0x0 c=0x0 d=0x0\n"
    "EvoAlloc a=0x3 b=0x4 c=0x4 d=0x0\n"
    "EvoAlloc a=0x20 b=0x0 c=0x7ec44000 d=0x0\n"
    "EvoAlloc a=0x30 b=0x0 c=0x4 d=0x0\n"
    "EvoAlloc a=0x40 b=0x0 c=0x0 d=0x0\n"
    "SetVis a=0x0 b=0x1 c=0x0 d=0x0\n"
    "SetVisN a=0x0 b=0x1 c=0x0 d=0x0\n"
)

KLOG_6B_OK = KLOG_BASE + (
    "HwVblank a=0x1 b=0x1000 c=0x0 d=0x0\n"
    "HwVblank a=0x2 b=0x2000 c=0x0 d=0x0\n"
    "HwVblank a=0x3 b=0x3000 c=0x0 d=0x0\n"
    "FlipTok a=0x0 b=0x0 c=0x7 d=0x0\n"
    "FlipTok a=0x0 b=0x1 c=0x7 d=0x0\n"
    "ScanC a=0x0 b=0x0 c=0x3c d=0x0\n"
    "ScanC a=0x0 b=0x0 c=0x1f4 d=0x0\n"
)

KLOG_SYNTHETIC_ONLY = KLOG_BASE + (
    "KdVsync a=0x0 b=0x0 c=0x0 d=0x0\n"
    "KdVsCtl a=0x0 b=0x0 c=0x0 d=0x0\n"
    "FlipTok a=0x0 b=0x0 c=0x7 d=0x0\n"
    "FlipTok a=0x0 b=0x1 c=0x7 d=0x0\n"
    "ScanC a=0x0 b=0x0 c=0x3c d=0x0\n"
    "ScanC a=0x0 b=0x0 c=0x1f4 d=0x0\n"
)


def make_packet(
    base: Path,
    *,
    stages: dict,
    token: str,
    klog: str = KLOG_6B_OK,
    events: str = "no hang events\n",
    panel_minutes: int = 12,
    dump_summary: str = "DWM token thread: not waiting (kd -z)\n",
    window_minutes: int = 12,
    run_kind: str | None = "vfio",
    evidence_tag: str | None = "[VM]",
    artifact_tags: list | None = None,
) -> Path:
    packet = base / "packet"
    packet.mkdir(parents=True, exist_ok=True)
    tagged_stages: dict = {}
    for stage, claim in stages.items():
        if isinstance(claim, dict) and evidence_tag is not None:
            claim = dict(claim)
            claim.setdefault("evidence_tag", evidence_tag)
        tagged_stages[stage] = claim
    manifest = {
        "build_id": "gate-000000",
        "sys_sha256": SHA,
        "gate_selector_token": token,
        "ts_unit": "ns",
        "window_minutes": window_minutes,
        "stages": tagged_stages,
        "approvals": [
            {"role": "user", "action": "enable", "when": "2026-12-11T00:00Z"}
        ],
    }
    if run_kind is not None:
        manifest["run_kind"] = run_kind
    if artifact_tags is not None:
        manifest["artifact_tags"] = artifact_tags
    (packet / "manifest.json").write_text(
        json.dumps(manifest), encoding="utf-8"
    )
    (packet / "klog.txt").write_text(klog, encoding="utf-8")
    (packet / "guest_events.txt").write_text(events, encoding="utf-8")
    (packet / "panel_attestation.json").write_text(
        json.dumps(
            {
                "observer": "operator",
                "minutes": panel_minutes,
                "visible": True,
                "description": "1920x1080@60 desktop visible",
            }
        ),
        encoding="utf-8",
    )
    if dump_summary is not None:
        (packet / "dump_summary.txt").write_text(
            dump_summary, encoding="utf-8"
        )
    return packet


class PacketVerdictTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name)

    def test_6a_claim_fails_without_uncapped_visibility_trace(self) -> None:
        packet = make_packet(
            self.base,
            stages={"6a": {"claimed": True}},
            token="3",
        )
        report = validate_packet(packet)
        self.assertEqual(report["overall"], "FAIL", report)
        self.assertEqual(report["stages"]["6a"]["verdict"], "FAIL")
        reasons = " ".join(report["stages"]["6a"]["reasons"])
        self.assertIn("latest visibility cannot be proven", reasons)

    def test_setvis_visible_flag_not_setvisn_count(self) -> None:
        # The kernel SetVis b is the per-call visible flag; SetVisN b is
        # a cumulative TRUE count and must not be read as a boolean.
        # SetVisN's cumulative count cannot repair the capped SetVis trace.
        klog = KLOG_6B_OK.replace(
            "SetVisN a=0x0 b=0x1 c=0x0 d=0x0",
            "SetVisN a=0x0 b=0x5 c=0x0 d=0x0",
        )
        packet = make_packet(
            self.base,
            stages={"6a": {"claimed": True}},
            token="3",
            klog=klog,
        )
        report = validate_packet(packet)
        self.assertEqual(report["overall"], "FAIL", report)
        reasons = " ".join(report["stages"]["6a"]["reasons"])
        self.assertIn("latest visibility cannot be proven", reasons)

    def test_setvis_log_cap_fails_closed_when_latest_may_be_dropped(self) -> None:
        # The kernel retains only the first ten SetVis records over the
        # driver lifetime. Later false calls can be absent even if the ring
        # has fewer than ten retained SetVis records.
        visible = "SetVis a=0x0 b=0x1 c=0x0 d=0x0\n"
        klog = KLOG_6B_OK.replace(visible, "", 1).replace(
            "SetVisN a=0x0 b=0x1 c=0x0 d=0x0\n", "", 1
        )
        klog += visible * SETVIS_KLOG_CAP
        packet = make_packet(
            self.base,
            stages={"6a": {"claimed": True}},
            token="3",
            klog=klog,
        )
        report = validate_packet(packet)
        self.assertEqual(report["overall"], "FAIL", report)
        reasons = " ".join(report["stages"]["6a"]["reasons"])
        self.assertIn("SetVis klog is capped at 10 per driver lifetime", reasons)
        self.assertIn("logging cap was reached", reasons)

    def test_crlf_full_klog_ring_fails_closed_for_claimed_6b(self) -> None:
        # Measure on-disk bytes, not decoded text: universal-newline
        # translation would shrink this saturated CRLF artifact below cap.
        klog_lf = KLOG_6B_OK + " " * (
            KLOG_RING_CAP_BYTES - len(KLOG_6B_OK.encode("utf-8")) - 1
        )
        klog_bytes = klog_lf.encode("utf-8").replace(b"\n", b"\r\n")
        self.assertGreaterEqual(len(klog_bytes), KLOG_RING_CAP_BYTES)
        self.assertLess(
            len(klog_bytes.decode("utf-8").replace("\r\n", "\n").encode()),
            KLOG_RING_CAP_BYTES,
        )
        packet = make_packet(
            self.base,
            stages={"6b": {"claimed": True, "prior_packet_pass": True}},
            token="4",
            klog=KLOG_6B_OK,
        )
        (packet / "klog.txt").write_bytes(klog_bytes)
        report = validate_packet(packet)
        self.assertEqual(report["overall"], "FAIL", report)
        self.assertEqual(report["stages"]["6b"]["verdict"], "FAIL")
        reasons = " ".join(report["stages"]["6b"]["reasons"])
        self.assertIn("klog ring reached 16384-byte capacity", reasons)

    def test_synthetic_only_vblank_fails_6b(self) -> None:
        packet = make_packet(
            self.base,
            stages={"6a": {"claimed": True}, "6b": {"claimed": True}},
            token="4",
            klog=KLOG_SYNTHETIC_ONLY,
        )
        report = validate_packet(packet)
        self.assertEqual(report["overall"], "FAIL", report)
        self.assertEqual(report["stages"]["6b"]["verdict"], "FAIL")
        reasons = " ".join(report["stages"]["6b"]["reasons"])
        self.assertIn("synthetic-only", reasons)

    def test_missing_dump_summary_fails_6b(self) -> None:
        packet = make_packet(
            self.base,
            stages={"6a": {"claimed": True}, "6b": {"claimed": True}},
            token="4",
            dump_summary=None,
        )
        report = validate_packet(packet)
        self.assertEqual(report["stages"]["6b"]["verdict"], "FAIL")

    def test_chain_rule_without_prior_is_inconclusive(self) -> None:
        packet = make_packet(
            self.base,
            stages={"6b": {"claimed": True}},
            token="4",
        )
        report = validate_packet(packet)
        self.assertEqual(report["stages"]["6b"]["verdict"], "INCONCLUSIVE")
        self.assertEqual(report["overall"], "INCONCLUSIVE")

    def test_6c_without_emitter_records_is_inconclusive(self) -> None:
        packet = make_packet(
            self.base,
            stages={
                "6a": {"claimed": True},
                "6b": {"claimed": True},
                "6c": {"claimed": True},
            },
            token="5",
        )
        report = validate_packet(packet)
        self.assertEqual(report["stages"]["6c"]["verdict"], "INCONCLUSIVE")

    def test_apphang_event_fails_claimed_stage(self) -> None:
        packet = make_packet(
            self.base,
            stages={"6a": {"claimed": True}},
            token="3",
            events="Application Hang 1002 explorer.exe faulting\n",
            panel_minutes=2,
        )
        report = validate_packet(packet)
        self.assertEqual(report["overall"], "FAIL", report)
        self.assertEqual(report["stages"]["6a"]["verdict"], "FAIL")

    def test_stage_tag_v_is_rejected(self) -> None:
        packet = make_packet(
            self.base,
            stages={
                "6a": {"claimed": True, "evidence_tag": "[V]"}
            },
            token="3",
        )
        report = validate_packet(packet)
        self.assertEqual(report["overall"], "FAIL", report)
        reasons = " ".join(report["stages"]["6a"]["reasons"])
        self.assertIn("evidence_tag", reasons)

    def test_stage_tag_a_is_rejected(self) -> None:
        packet = make_packet(
            self.base,
            stages={
                "6a": {"claimed": True, "evidence_tag": "[A]"}
            },
            token="3",
        )
        report = validate_packet(packet)
        self.assertEqual(report["overall"], "FAIL", report)
        reasons = " ".join(report["stages"]["6a"]["reasons"])
        self.assertIn("evidence_tag", reasons)

    def test_missing_evidence_tag_is_rejected(self) -> None:
        packet = make_packet(
            self.base,
            stages={"6a": {"claimed": True}},
            token="3",
            evidence_tag=None,
        )
        report = validate_packet(packet)
        self.assertEqual(report["overall"], "FAIL", report)
        reasons = " ".join(report["stages"]["6a"]["reasons"])
        self.assertIn("evidence_tag", reasons)

    def test_missing_run_kind_is_rejected(self) -> None:
        packet = make_packet(
            self.base,
            stages={"6a": {"claimed": True}},
            token="3",
            run_kind=None,
        )
        report = validate_packet(packet)
        self.assertEqual(report["overall"], "FAIL", report)
        reasons = " ".join(report["stages"]["6a"]["reasons"])
        self.assertIn("run_kind", reasons)

    def test_vfio_h_stage_tag_is_rejected(self) -> None:
        packet = make_packet(
            self.base,
            stages={
                "6a": {"claimed": True, "evidence_tag": "[H]"}
            },
            token="3",
            run_kind="vfio",
        )
        report = validate_packet(packet)
        self.assertEqual(report["overall"], "FAIL", report)
        reasons = " ".join(report["stages"]["6a"]["reasons"])
        self.assertIn("evidence_tag", reasons)

    def test_vfio_h_artifact_tag_is_rejected(self) -> None:
        packet = make_packet(
            self.base,
            stages={"6a": {"claimed": True}, "6b": {"claimed": True}},
            token="4",
            run_kind="vfio",
            artifact_tags=[{"name": "klog.txt", "tag": "[H]"}],
        )
        report = validate_packet(packet)
        self.assertEqual(report["overall"], "FAIL", report)
        reasons = " ".join(report["stages"]["6a"]["reasons"])
        self.assertIn("artifact_tags", reasons)

    def test_artifact_v_tag_is_rejected(self) -> None:
        packet = make_packet(
            self.base,
            stages={"6a": {"claimed": True}, "6b": {"claimed": True}},
            token="4",
            artifact_tags=[{"name": "klog.txt", "tag": "[V]"}],
        )
        report = validate_packet(packet)
        self.assertEqual(report["overall"], "FAIL", report)
        reasons = " ".join(report["stages"]["6a"]["reasons"])
        self.assertIn("artifact_tags", reasons)

    def test_panel_o_artifact_is_allowed(self) -> None:
        packet = make_packet(
            self.base,
            stages={"6b": {"claimed": True, "prior_packet_pass": True}},
            token="4",
            artifact_tags=[
                {"name": "panel_attestation.json", "tag": "[O]"}
            ],
        )
        report = validate_packet(packet)
        self.assertEqual(report["overall"], "PASS", report)

    def test_bare_metal_h_artifact_is_allowed(self) -> None:
        packet = make_packet(
            self.base,
            stages={"6b": {"claimed": True, "prior_packet_pass": True}},
            token="4",
            run_kind="bare_metal",
            artifact_tags=[{"name": "klog.txt", "tag": "[H]"}],
        )
        report = validate_packet(packet)
        self.assertEqual(report["overall"], "PASS", report)

    def test_unreadable_packet_is_inconclusive(self) -> None:
        report = validate_packet(self.base / "does-not-exist")
        self.assertEqual(report["overall"], "INCONCLUSIVE")
        self.assertTrue(report["errors"])

    def test_cli_exit_codes(self) -> None:
        packet = make_packet(
            self.base,
            stages={"6b": {"claimed": True, "prior_packet_pass": True}},
            token="4",
        )
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(main(["--packet", str(packet)]), 0)
        self.assertIn("overall: PASS", out.getvalue())

        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(
                main(["--packet", str(self.base / "missing")]), 2
            )


class RealRepoTests(unittest.TestCase):
    def test_no_packet_in_repo_is_inconclusive(self) -> None:
        report = validate_packet(ROOT / "no-such-packet-dir")
        self.assertEqual(report["overall"], "INCONCLUSIVE")
        for stage in ("6a", "6b", "6c", "6d"):
            self.assertEqual(
                report["stages"][stage]["verdict"], "INCONCLUSIVE"
            )


def _rewrite_manifest(packet: Path, mutate) -> None:
    path = packet / "manifest.json"
    data = json.loads(path.read_text(encoding="utf-8"))
    mutate(data)
    path.write_text(json.dumps(data), encoding="utf-8")


def _delete_artifact(packet: Path, name: str) -> None:
    (packet / name).unlink()


class Gate6FixtureMatrixTests(unittest.TestCase):
    """Named synthetic fixture matrix for docs/GATE6_EVIDENCE_PACKET.md §10.2.

    Fixtures are generated in-test under tempfile (never committed):
    PASS coverage for stages 6b/6c/6d and one failing fixture per
    documented FAIL trigger. 6a stays fail-closed because the kernel
    SetVis klog is capped at 10 records per driver lifetime.
    """

    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name)

    def build(self, name: str, **kwargs) -> Path:
        return make_packet(self.base / name, **kwargs)

    def assert_stage_verdict(
        self,
        packet: Path,
        stage: str,
        verdict: str,
        reason_substr: str | None = None,
    ) -> dict:
        report = validate_packet(packet)
        self.assertEqual(
            report["stages"][stage]["verdict"], verdict, report
        )
        if reason_substr is not None:
            reasons = " ".join(report["stages"][stage]["reasons"])
            self.assertIn(reason_substr, reasons, reasons)
        return report

    def test_pass_fixtures_per_claimable_stage(self) -> None:
        cases = [
            (
                "pass_6b",
                dict(
                    stages={"6b": {"claimed": True, "prior_packet_pass": True}},
                    token="4",
                    klog=KLOG_6B_OK,
                ),
                "6b",
            ),
            (
                "pass_6c",
                dict(
                    stages={"6c": {"claimed": True, "prior_packet_pass": True}},
                    token="5",
                    panel_minutes=2,
                    klog=KLOG_6B_OK
                    + "CursorSet a=0x0 b=0x0 c=0x0 d=0x0\n",
                ),
                "6c",
            ),
            (
                "pass_6d",
                dict(
                    stages={"6d": {"claimed": True, "prior_packet_pass": True}},
                    token="6",
                    panel_minutes=2,
                    klog=KLOG_6B_OK + "KdStopP a=0x0 b=0x0 c=0x0 d=0x0\n",
                ),
                "6d",
            ),
        ]
        for name, kwargs, stage in cases:
            with self.subTest(fixture=name):
                packet = self.build(name, **kwargs)
                report = self.assert_stage_verdict(packet, stage, "PASS")
                self.assertEqual(report["overall"], "PASS", report)

    def test_6a_capped_setvis_fixture_fails_closed(self) -> None:
        visible = "SetVis a=0x0 b=0x1 c=0x0 d=0x0\n"
        klog = KLOG_6B_OK.replace(visible, "", 1) + visible * SETVIS_KLOG_CAP
        packet = self.build(
            "fail_6a_capped_setvis",
            stages={"6a": {"claimed": True}},
            token="3",
            klog=klog,
        )
        report = self.assert_stage_verdict(
            packet, "6a", "FAIL", "SetVis klog is capped at 10"
        )
        self.assertEqual(report["overall"], "FAIL")

    def test_6a_latest_false_and_full_ring_fixtures_fail_closed(self) -> None:
        false_klog = KLOG_6B_OK.replace(
            "SetVis a=0x0 b=0x1 c=0x0 d=0x0",
            "SetVis a=0x0 b=0x0 c=0x0 d=0x0",
        )
        packet = self.build(
            "fail_6a_latest_false",
            stages={"6a": {"claimed": True}},
            token="3",
            klog=false_klog,
        )
        self.assert_stage_verdict(packet, "6a", "FAIL")

        padded = KLOG_6B_OK + " " * (
            KLOG_RING_CAP_BYTES - len(KLOG_6B_OK.encode("utf-8"))
        )
        packet_ring = self.build(
            "fail_6a_full_ring",
            stages={"6a": {"claimed": True}},
            token="3",
            klog=padded,
        )
        self.assert_stage_verdict(
            packet_ring, "6a", "FAIL", "16384-byte capacity"
        )

    def test_6b_fail_trigger_fixtures(self) -> None:
        no_retire = KLOG_6B_OK.replace(
            "FlipTok a=0x0 b=0x1 c=0x7 d=0x0\n", ""
        )
        one_vblank = KLOG_6B_OK.replace(
            "HwVblank a=0x2 b=0x2000 c=0x0 d=0x0\n", ""
        ).replace("HwVblank a=0x3 b=0x3000 c=0x0 d=0x0\n", "")
        non_mono = KLOG_6B_OK.replace(
            "HwVblank a=0x2 b=0x2000", "HwVblank a=0x1 b=0x2000"
        )
        ts_dec = KLOG_6B_OK.replace(
            "HwVblank a=0x2 b=0x2000", "HwVblank a=0x2 b=0x500"
        )
        one_scan = KLOG_6B_OK.replace(
            "ScanC a=0x0 b=0x0 c=0x1f4 d=0x0", "ScanC a=0x0 b=0x0 c=0x3c d=0x0"
        )
        hang_klog = KLOG_6B_OK + "FlipVis a=0x0 b=0x0 c=0x0 d=0x0\n" * 3
        cases = [
            (
                "fail_6b_synthetic_only",
                dict(klog=KLOG_SYNTHETIC_ONLY),
                "synthetic-only",
            ),
            (
                "fail_6b_issued_never_retired",
                dict(klog=no_retire),
                "issued/retired pairing empty",
            ),
            (
                "fail_6b_window_under_10",
                dict(window_minutes=9, panel_minutes=12),
                "window_minutes 9 < 10",
            ),
            (
                "fail_6b_hw_vblank_under_2",
                dict(klog=one_vblank),
                "HwVblank records 1 < 2",
            ),
            (
                "fail_6b_hw_vblank_non_monotonic",
                dict(klog=non_mono),
                "HwVblank counter a= not strictly monotonic",
            ),
            (
                "fail_6b_ts_decreasing",
                dict(klog=ts_dec),
                "HwVblank ts b= decreasing",
            ),
            (
                "fail_6b_scanc_under_2",
                dict(klog=one_scan),
                "distinct scanlines 1 < 2",
            ),
            (
                "fail_6b_panel_under_10",
                dict(panel_minutes=9, window_minutes=12),
                "panel minutes 9 < 10",
            ),
            (
                "fail_6b_dump_missing",
                dict(dump_summary=None),
                "dump_summary.txt missing",
            ),
            (
                "fail_6b_token_mismatch",
                dict(token="3"),
                "gate_selector_token",
            ),
            (
                "fail_6b_substrate_hang",
                dict(klog=hang_klog),
                "substrate 5b verdict FAIL",
            ),
        ]
        for name, overrides, reason in cases:
            with self.subTest(fixture=name):
                kwargs = dict(
                    stages={"6b": {"claimed": True, "prior_packet_pass": True}},
                    token="4",
                    klog=KLOG_6B_OK,
                )
                kwargs.update(overrides)
                packet = self.build(name, **kwargs)
                self.assert_stage_verdict(packet, "6b", "FAIL", reason)

    def test_6c_fixtures(self) -> None:
        no_emitter = self.build(
            "inconclusive_6c_no_emitter",
            stages={"6c": {"claimed": True, "prior_packet_pass": True}},
            token="5",
            panel_minutes=2,
        )
        report = self.assert_stage_verdict(no_emitter, "6c", "INCONCLUSIVE")
        self.assertNotEqual(report["overall"], "PASS")

        emitter_klog = KLOG_6B_OK + "GammaSet a=0x0 b=0x0 c=0x0 d=0x0\n"
        apphang = self.build(
            "fail_6c_apphang",
            stages={"6c": {"claimed": True, "prior_packet_pass": True}},
            token="5",
            panel_minutes=2,
            klog=emitter_klog,
            events="Application Hang 1002 dwm.exe\n",
        )
        self.assert_stage_verdict(apphang, "6c", "FAIL", "AppHang")

        no_prior = self.build(
            "fail_6c_prior_missing",
            stages={"6c": {"claimed": True}},
            token="5",
            panel_minutes=2,
            klog=emitter_klog,
        )
        self.assert_stage_verdict(
            no_prior, "6c", "INCONCLUSIVE", "prior stage 6b not PASS"
        )

    def test_6d_fixtures(self) -> None:
        no_stop = self.build(
            "fail_6d_missing_kdstop",
            stages={"6d": {"claimed": True, "prior_packet_pass": True}},
            token="6",
            panel_minutes=2,
        )
        self.assert_stage_verdict(
            no_stop, "6d", "FAIL", "KdStopP records missing"
        )

        single_stop = self.build(
            "fail_6d_single_stop_without_approvals",
            stages={"6d": {"claimed": True, "prior_packet_pass": True}},
            token="6",
            panel_minutes=2,
            klog=KLOG_6B_OK + "KdStopP a=0x0 b=0x0 c=0x0 d=0x0\n",
        )
        _rewrite_manifest(single_stop, lambda m: m.update(approvals=[]))
        self.assert_stage_verdict(
            single_stop, "6d", "FAIL", "approvals empty or missing"
        )

        bad_panel = self.build(
            "fail_6d_panel_under_1",
            stages={"6d": {"claimed": True, "prior_packet_pass": True}},
            token="6",
            panel_minutes=0,
            klog=KLOG_6B_OK + "KdStopP a=0x0 b=0x0 c=0x0 d=0x0\n",
        )
        self.assert_stage_verdict(bad_panel, "6d", "FAIL", "panel minutes")

    def test_cross_cutting_artifact_failures(self) -> None:
        for artifact in ("klog.txt", "guest_events.txt", "panel_attestation.json"):
            with self.subTest(missing=artifact):
                packet = self.build(
                    f"fail_missing_{artifact.replace('.', '_')}",
                    stages={"6b": {"claimed": True, "prior_packet_pass": True}},
                    token="4",
                    klog=KLOG_6B_OK,
                )
                _delete_artifact(packet, artifact)
                report = validate_packet(packet)
                self.assertEqual(
                    report["stages"]["6b"]["verdict"], "FAIL", report
                )

    def test_cross_cutting_manifest_failures(self) -> None:
        mutations = [
            ("fail_manifest_sys_sha", lambda m: m.update(sys_sha256="abc")),
            ("fail_manifest_build_id", lambda m: m.update(build_id="")),
            ("fail_manifest_run_kind", lambda m: m.update(run_kind=None)),
            (
                "fail_manifest_approvals",
                lambda m: m.update(
                    approvals=[{"role": "user", "action": "enable"}]
                ),
            ),
        ]
        for name, mutate in mutations:
            with self.subTest(fixture=name):
                packet = self.build(
                    name,
                    stages={"6b": {"claimed": True, "prior_packet_pass": True}},
                    token="4",
                    klog=KLOG_6B_OK,
                )
                _rewrite_manifest(packet, mutate)
                report = validate_packet(packet)
                self.assertEqual(
                    report["stages"]["6b"]["verdict"], "FAIL", report
                )

    def test_unclaimed_stage_is_inconclusive_never_pass(self) -> None:
        packet = self.build(
            "unclaimed_6b",
            stages={"6b": {"claimed": False}},
            token="4",
            klog=KLOG_6B_OK,
        )
        report = validate_packet(packet)
        self.assertEqual(report["stages"]["6b"]["verdict"], "INCONCLUSIVE")
        self.assertEqual(report["overall"], "INCONCLUSIVE")

    def test_missing_manifest_is_never_pass(self) -> None:
        packet = self.build(
            "fail_manifest_missing",
            stages={"6b": {"claimed": True, "prior_packet_pass": True}},
            token="4",
            klog=KLOG_6B_OK,
        )
        _delete_artifact(packet, "manifest.json")
        report = validate_packet(packet)
        self.assertNotEqual(report["overall"], "PASS")
        self.assertTrue(report["errors"])


KERNEL = ROOT / "kernel-wddm" / "src"

COUNTER_SOURCES = {
    "SetVisN": "dxgk.rs",
    "SetVisC": "dxgk.rs",
    "SetVisD": "dxgk.rs",
    "SetVisE": "dxgk.rs",
    "SetVisI": "dxgk.rs",
    "QcsC": "dxgk.rs",
    "KdAddrGt": "dxgk.rs",
    "KdCommitR": "dxgk/kmdod/vidpn.rs",
    "KdUpdPath": "dxgk.rs",
    "CommitVP": "dxgk.rs",
    "HwVblank": "vblank_chain.rs",
    "ScanC": "dxgk.rs",
    "KdStopP": "dxgk/stop_trace.rs",
    "KdVsync": "dxgk/kmdod/vsync.rs",
    "KdVsCtl": "dxgk/kmdod/vsync.rs",
}


class KlogCounterSourceTests(unittest.TestCase):
    """Counter presence pins for GATE6_EVIDENCE_PACKET.md [A]/[V].

    The packet spec requires these counters to exist in the kernel klog
    before a packet can be assembled. This class reads the landed
    kernel-wddm sources (no kernel edits) and pins the tags/fields and
    the known no-source / shape-mismatch artifacts.
    """

    @staticmethod
    def _source(rel: str) -> str:
        if rel == "dxgk.rs":
            return read_logical_source(ROOT, "kernel-wddm/src/dxgk.rs")
        full_rel = "kernel-wddm/src/" + rel
        registry = load_registry(ROOT)
        return read_text_for(registry, ROOT, full_rel, encoding="utf-8")

    @staticmethod
    def _all_source() -> str:
        registry = load_registry(ROOT)
        parts = []
        for path in sorted(KERNEL.rglob("*.rs")):
            rel = path.relative_to(ROOT).as_posix()
            if is_r2_portion(registry, rel):
                continue
            parts.append(read_text_for(registry, ROOT, path, encoding="utf-8"))
        return "\n".join(parts)

    def test_required_klog_tags_present(self) -> None:
        for tag, rel in COUNTER_SOURCES.items():
            with self.subTest(tag=tag):
                self.assertIn(
                    f'b"{tag}"',
                    self._source(rel),
                    f"{tag} klog tag missing from {rel}",
                )

    def test_commit_vp_d_field_present(self) -> None:
        src = self._source("dxgk.rs")
        match = re.search(
            r'b"CommitVP",\s*arm_failures,\s*unwind_count,\s*'
            r"s2_refusals,\s*mode_change_failures,",
            src,
        )
        self.assertIsNotNone(
            match,
            "CommitVP must carry d=mode_change_failures (F-A7)",
        )

    def test_setvis_visible_flag_and_setvisn_count_shape(self) -> None:
        src = self._source("dxgk.rs")
        self.assertIsNotNone(
            re.search(
                r'b"SetVis",\s*u64::from\(arg\.vid_pn_source_id\),\s*'
                r"u64::from\(arg\.visible\),",
                src,
            ),
            "SetVis b=arg.visible is the per-call visible flag",
        )
        self.assertIsNotNone(
            re.search(
                r'b"SetVisN",\s*u64::from\(total\),\s*'
                r"u64::from\(SETVIS_TRUE\.load\(Ordering::Relaxed\)\),",
                src,
            ),
            "SetVisN b=SETVIS_TRUE is a cumulative count, not a boolean",
        )

    def test_setvis_logger_cap_matches_validator_limit(self) -> None:
        src = self._source("klog.rs")
        ring_cap = re.search(r"const KLOG_CAP:\s*usize\s*=\s*(\d+)", src)
        self.assertIsNotNone(ring_cap, "klog ring capacity must be present")
        self.assertEqual(int(ring_cap.group(1)), KLOG_RING_CAP_BYTES)
        noisy = re.search(
            r"const NOISY:\s*\[&\[u8\];\s*\d+\]\s*=\s*\[(.*?)\];",
            src,
            re.DOTALL,
        )
        self.assertIsNotNone(noisy, "klog NOISY tag list must be present")
        self.assertIn('b"SetVis"', noisy.group(1))
        cap = re.search(
            r"NOISY_CNT\[i\]\.fetch_add\(1,\s*"
            r"core::sync::atomic::Ordering::Relaxed\)\s*>=\s*(\d+)",
            src,
        )
        self.assertIsNotNone(cap, "klog noisy-record cap must be present")
        self.assertEqual(int(cap.group(1)), SETVIS_KLOG_CAP)

    def test_flip_tok_packet_shape_has_no_source(self) -> None:
        # The packet spec's per-token FlipTok issued/retired shape
        # (b=0/1, c=flip id) has no kernel emitter today; the kernel
        # emits cumulative FlipTokI/FlipTokR snapshots instead.
        self.assertNotIn('b"FlipTok"', self._all_source())
        vblank = self._source("vblank_chain.rs")
        self.assertIn('b"FlipTokI"', vblank)
        self.assertIn('b"FlipTokR"', vblank)

    def test_no_emitter_tags_have_no_source(self) -> None:
        # GATE6_EVIDENCE_PACKET.md 6c: CursorSet/GammaSet/ModeTok have
        # no emitter today; 6c stays INCONCLUSIVE until one lands.
        all_source = self._all_source()
        for tag in ("CursorSet", "GammaSet", "ModeTok"):
            self.assertNotIn(f'b"{tag}"', all_source)


if __name__ == "__main__":
    unittest.main()
