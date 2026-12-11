#!/usr/bin/env python3
"""Host type-check gate for `kernel-wddm` on a non-Windows host.

`kernel-wddm` cannot link on this host (no Windows toolchain), but

    cd kernel-wddm && cargo check --no-default-features   (full WDDM)
    cd kernel-wddm && cargo check                          (display-only)

type-check everything and fail only with the final
``error: unwinding panics are not supported without std`` (the
crate is `#![no_std]` with `panic = "abort"`, so the unwinding
runtime cannot be provided off-target). This gate runs both
feature-set checks with bounded timeouts (300 s each, cargo
forced offline via `CARGO_NET_OFFLINE=true`, reusing the existing
target dir), parses cargo's JSON messages, and PASSes a feature
set only when its only errors are that known unwinding message.
Any other compiler error fails with a file:line list. Warning
counts are reported per feature set.

Usage:
    python3 tools/check_kernel_wddm_host.py [--root <dir>]
        [--timeout <seconds>] [--skip-run] [--json]

Exit 0 on pass (or --skip-run), 1 on check failure (including a
timed-out or missing cargo), 2 on missing kernel-wddm tree.
Standard library only. Evidence: `[A]` static/host type-check.
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import time
from pathlib import Path
from typing import Dict, List, Optional

REPO_ROOT = Path(__file__).resolve().parent.parent
KERNEL_REL = Path("kernel-wddm")
KNOWN_UNWINDING_MESSAGE = "unwinding panics are not supported without std"

FEATURE_SETS = [
    ("full-wddm", ["--no-default-features"]),
    ("display-only", []),
]


def parse_cargo_messages(stdout_text: str) -> List[Dict[str, object]]:
    """Compiler messages from `cargo check --message-format=json` output."""
    messages: List[Dict[str, object]] = []
    for line in stdout_text.splitlines():
        line = line.strip()
        if not line.startswith("{"):
            continue
        try:
            payload = json.loads(line)
        except (json.JSONDecodeError, ValueError):
            continue
        if payload.get("reason") != "compiler-message":
            continue
        message = payload.get("message") or {}
        spans = [
            {"file": s.get("file_name"), "line": s.get("line_start")}
            for s in message.get("spans", [])
            if s.get("is_primary")
        ] or [
            {"file": s.get("file_name"), "line": s.get("line_start")}
            for s in message.get("spans", [])
        ]
        messages.append(
            {
                "level": message.get("level"),
                "message": message.get("message"),
                "code": (message.get("code") or {}).get("code"),
                "spans": spans,
            }
        )
    return messages


def evaluate_feature_result(messages: List[Dict[str, object]]) -> Dict[str, object]:
    """Split messages into known-unwinding errors, other errors, warnings."""
    errors: List[Dict[str, object]] = []
    warnings: List[Dict[str, object]] = []
    known = 0
    for msg in messages:
        level = str(msg.get("level"))
        text = str(msg.get("message") or "")
        if level == "warning":
            warnings.append(msg)
        elif level == "error":
            if KNOWN_UNWINDING_MESSAGE in text:
                known += 1
            else:
                span = (msg.get("spans") or [{}])[0]
                errors.append(
                    {
                        "message": text,
                        "code": msg.get("code"),
                        "file": span.get("file"),
                        "line": span.get("line"),
                    }
                )
    return {
        "ok": not errors,
        "known_unwinding_errors": known,
        "errors": errors,
        "warnings": warnings,
        "warning_count": len(warnings),
    }


def run_feature_check(
    kernel_dir: Path,
    label: str,
    extra_args: List[str],
    timeout: int,
    env_extra: Optional[Dict[str, str]] = None,
) -> Dict[str, object]:
    """Run one `cargo check` feature set and evaluate its messages."""
    argv = ["cargo", "check", *extra_args, "--message-format=json"]
    env = dict(os.environ)
    env["CARGO_NET_OFFLINE"] = "true"
    if env_extra:
        env.update(env_extra)
    started = time.monotonic()
    try:
        proc = subprocess.run(
            argv,
            cwd=str(kernel_dir),
            capture_output=True,
            text=True,
            check=False,
            timeout=timeout,
            env=env,
        )
    except FileNotFoundError:
        return {
            "name": label,
            "args": extra_args,
            "exit_code": None,
            "elapsed_s": round(time.monotonic() - started, 3),
            "timed_out": False,
            "cargo_missing": True,
            "ok": False,
            "known_unwinding_errors": 0,
            "errors": [{"message": "cargo executable not found on PATH", "code": None, "file": None, "line": None}],
            "warning_count": 0,
            "warnings": [],
        }
    except subprocess.TimeoutExpired:
        return {
            "name": label,
            "args": extra_args,
            "exit_code": None,
            "elapsed_s": round(time.monotonic() - started, 3),
            "timed_out": True,
            "cargo_missing": False,
            "ok": False,
            "known_unwinding_errors": 0,
            "errors": [{"message": f"cargo check timed out after {timeout}s", "code": None, "file": None, "line": None}],
            "warning_count": 0,
            "warnings": [],
        }
    elapsed = round(time.monotonic() - started, 3)
    evaluated = evaluate_feature_result(parse_cargo_messages(proc.stdout))
    return {
        "name": label,
        "args": extra_args,
        "exit_code": proc.returncode,
        "elapsed_s": elapsed,
        "timed_out": False,
        "cargo_missing": False,
        **evaluated,
    }


def check_kernel_wddm_host(
    root: Optional[Path] = None,
    timeout: int = 300,
    skip_run: bool = False,
) -> Dict[str, object]:
    """Run (or skip) both feature-set checks and aggregate the report."""
    scan_root = Path(root) if root is not None else REPO_ROOT
    kernel_dir = scan_root / KERNEL_REL
    if not kernel_dir.is_dir():
        raise FileNotFoundError(f"kernel-wddm tree not found: {kernel_dir}")

    if skip_run:
        features = [
            {
                "name": label,
                "args": args,
                "exit_code": None,
                "elapsed_s": 0.0,
                "timed_out": False,
                "cargo_missing": False,
                "skipped": True,
                "ok": True,
                "known_unwinding_errors": 0,
                "errors": [],
                "warning_count": 0,
                "warnings": [],
            }
            for label, args in FEATURE_SETS
        ]
        return {
            "ok": True,
            "skipped": True,
            "cargo_missing": False,
            "timed_out": False,
            "elapsed_total_s": 0.0,
            "features": features,
        }

    features = [
        run_feature_check(kernel_dir, label, args, timeout)
        for label, args in FEATURE_SETS
    ]
    return {
        "ok": all(f["ok"] for f in features),
        "skipped": False,
        "cargo_missing": any(f["cargo_missing"] for f in features),
        "timed_out": any(f["timed_out"] for f in features),
        "elapsed_total_s": round(sum(float(f["elapsed_s"]) for f in features), 3),
        "features": features,
    }


def _print_text_report(report: Dict[str, object]) -> None:
    if report.get("skipped"):
        print("[SKIP] kernel-wddm host check skipped (--skip-run)")
        return
    status = "PASS" if report["ok"] else "FAIL"
    print(
        f"[{status}] kernel-wddm host check "
        f"(elapsed={report['elapsed_total_s']}s cargo_missing={report['cargo_missing']} "
        f"timed_out={report['timed_out']})"
    )
    for feature in report["features"]:
        mark = "PASS" if feature["ok"] else "FAIL"
        print(
            f"  [{mark}] {feature['name']}: warnings={feature['warning_count']} "
            f"known_unwinding={feature['known_unwinding_errors']} "
            f"errors={len(feature['errors'])} elapsed={feature['elapsed_s']}s"
        )
        for error in feature["errors"]:
            where = f"{error['file']}:{error['line']}" if error.get("file") else "<no span>"
            print(f"    - {where}: {error['message']}")


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Type-check kernel-wddm on the host (known-unwinding-only pass)."
    )
    parser.add_argument("--root", default=None, help="tree to scan (default: repo root)")
    parser.add_argument("--timeout", type=int, default=300,
                        help="per-feature-set cargo timeout seconds (default: 300)")
    parser.add_argument("--skip-run", action="store_true",
                        help="skip cargo execution (CI without compile time)")
    parser.add_argument("--json", action="store_true", help="print JSON report")
    args = parser.parse_args(argv)

    try:
        report = check_kernel_wddm_host(
            Path(args.root) if args.root else None,
            timeout=args.timeout,
            skip_run=args.skip_run,
        )
    except FileNotFoundError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2

    if args.json:
        print(json.dumps(report, indent=2))
    else:
        _print_text_report(report)
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
