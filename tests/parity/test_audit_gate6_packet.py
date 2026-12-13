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
        return (KERNEL / rel).read_text(encoding="utf-8")

    @staticmethod
    def _all_source() -> str:
        return "\n".join(
            path.read_text(encoding="utf-8", errors="replace")
            for path in sorted(KERNEL.rglob("*.rs"))
        )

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
