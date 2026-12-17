#!/usr/bin/env python3
"""Offline screen-capture readiness audit for nvdriver-windows (stdlib only).

Doc-free, read-only static audit for Desktop Duplication and
Windows.Graphics.Capture readiness. It writes no Markdown and makes no
driver/UMD change. Runtime duplication/WGC proof remains `[VM]` work
after Tier 1; this tool only pins the offline gates that must hold
before any capture surface could be exposed or claimed.

Checks:

- ``hdcp_opm_claim`` / ``analog_copy_protection_claim``: HDCP/OPM or
  analog-copy-protection capability claims outside test code
  (``docs/CONTENT_PROTECTION_SPEC.md`` must-not-claim rules). Any new
  claim site beyond the shrink-only baseline fails.
- ``capture_injection``: proprietary capture SDK identifiers
  (NvFBC/ShadowPlay/GameStream/NVENC SDK entry points), public capture
  API identifiers in driver code, or process/DLL injection APIs. This
  project exposes no capture surface and plans no injection; the
  baseline must stay empty.
- ``escape_f1_*`` / ``escape_f4_*``: inventory of the still-unfixed
  Escape F1 raw-pointer/wrapping-add sites and F4 unchecked allocation
  page-rounding sites (``docs/ESCAPE_SECURITY_REVIEW.md``). The
  baseline is shrink-only: a new site fails; fixed sites become stale
  baseline entries. The F1/F2/F3/F4/F5/F6/F7 contract test names must
  stay present.
- Synthetic software-vblank allowance growth: the display-only DDI
  software vsync allowance count and the synthetic-events baseline
  size are capped in ``limits``; exceeding either fails. Any new
  synthetic-event violation also fails.
- Readiness gate: Desktop Duplication / WGC are reported ready only
  when every Escape F1-F7 gate is closed, protection claims are gone,
  and no new violations/allowance growth exist.

Implementation lives in the sibling ``tools/capture_readiness`` package
(constants, source helpers, scans, report assembly). Usage:

    python3 tools/audit_capture_readiness.py [--root <dir>] [--json]
        [--baseline <path>] [--write-baseline] [--strict]

Exit 0 when there are no new violations (or always when the baseline
file is absent, for WARN-only runner registration); ``--strict``
exits 1 on any new violation, missing regression test, allowance
growth, or absent baseline.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path
from typing import List, Optional

sys.path.insert(0, str(Path(__file__).resolve().parent))

from capture_readiness.constants import DEFAULT_BASELINE  # noqa: E402
from capture_readiness.report import (  # noqa: E402
    REPO_ROOT,
    audit_capture_readiness,
    write_baseline,
)

__all__ = [
    "DEFAULT_BASELINE",
    "audit_capture_readiness",
    "main",
    "write_baseline",
]


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=REPO_ROOT)
    parser.add_argument("--json", action="store_true", help="print the JSON report")
    parser.add_argument("--baseline", type=Path, help="baseline JSON path override")
    parser.add_argument(
        "--write-baseline",
        action="store_true",
        help="rewrite gaps from the current tree (shrink-only by review)",
    )
    parser.add_argument(
        "--strict",
        action="store_true",
        help=(
            "exit 1 on any new violation, regression-test miss, allowance "
            "growth, or absent baseline"
        ),
    )
    return parser


def _print_text_report(report: dict) -> None:
    totals = report["totals"]
    verdict = "PASS" if report["ok"] else "FAIL"
    print(
        f"[{verdict}] capture readiness: sites={totals['sites']} "
        f"violations={totals['violations']} baselined={totals['baselined']} "
        f"new={totals['new_violations']} stale_baseline={totals['baseline_stale']} "
        f"baseline_present={report['baseline_present']} "
        f"capture_ready={report['capture_ready']}"
    )
    for violation in report["new_violations"]:
        print(
            f"  [NEW] {violation['file']}::{violation['fn']} "
            f"[{violation['kind']}] {violation['detail']}: {violation['text']}"
        )
    if report["reasons"]:
        print("  readiness reasons: " + ", ".join(report["reasons"]))


def main(argv: Optional[List[str]] = None) -> int:
    args = _build_parser().parse_args(argv)
    report = audit_capture_readiness(args.root, args.baseline)
    if args.write_baseline:
        target = args.baseline or (args.root.resolve() / DEFAULT_BASELINE)
        count = write_baseline(report, target)
        report = audit_capture_readiness(args.root, args.baseline)
        print(f"wrote baseline {target} ({count} gaps)")
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        _print_text_report(report)
    if args.strict and (not report["ok"] or not report["baseline_present"]):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
