#!/usr/bin/env python3
"""Preflight readiness gate for stock-vs-nvdriver parity captures.

Read-only, stdlib-only check that runs *before* a capture pair is diffed
by ``tools/diff_parity_capture.py``. It reuses the differ's parsing and
match rules (regexes, constants, metadata/CSV loaders, GPU-name
normalisation) rather than forking them; see docs/FIRST_VM_RUN_PROPOSAL.md
and docs/VM_RUN_PROTOCOL.md for the runbook citation.

Checks (FAIL blocks readiness; WARN is recorded but still ready):

- ``baseline_meta_present``: ``baseline_meta.json`` present, parseable,
  and carrying ``timestamp`` + ``os_build`` (stock and nvdriver sides).
- ``pnp_display_ready``: ``pnp_display.json`` present, at least one
  Display-class device, and its ``InstanceId`` carries ``DEV_XXXX``
  (stock and nvdriver sides).
- ``nvidia_smi_ready``: stock ``nvidia_smi_summary.csv`` present with at
  least one data row and a header superset of
  ``diff_parity_capture.NUMERIC_SMI_FIELDS``.
- ``vulkan_summary``: ``vulkaninfo_summary.txt`` present or explicitly
  absent (``--allow-missing-vulkan`` or meta ``vulkan_present: false``);
  absent without an explicit flag is only a WARN because the nvdriver
  side may legitimately lack Vulkan until its ICD lands.
- ``capture_provenance``: driver version string, GPU name, collector and
  date/metadata timestamp present; WARN if absent.
- ``golden_pairing``: stock and nvdriver GPU counts and PCI IDs match
  (and normalised GPU names match), using the differ's
  ``(nvdriver-windows)`` suffix normalisation; FAIL on mismatch.

Usage:
    python3 tools/check_capture_readiness.py <stock_dir> [<nvdriver_dir>]
        [--json] [--allow-missing-vulkan]

Exit codes: 0 ready (warnings allowed), 1 not-ready (blockers listed),
2 usage error or missing input directory. Standard library only.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path
from typing import Dict, List, Optional, Tuple

TOOLS_DIR = Path(__file__).resolve().parent
if str(TOOLS_DIR) not in sys.path:
    sys.path.insert(0, str(TOOLS_DIR))

import diff_parity_capture as differ  # noqa: E402


def _entry(
    name: str,
    status: str,
    detail: str,
    **extra: object,
) -> Dict[str, object]:
    entry: Dict[str, object] = {
        "name": name,
        "status": status,
        "ok": status != "fail",
        "detail": detail,
    }
    entry.update(extra)
    return entry


def _load_meta(capture_dir: Path) -> Tuple[Optional[Dict[str, object]], str]:
    meta, error = differ.load_baseline_meta(capture_dir)
    if error or meta is None:
        return None, error or "baseline_meta.json unavailable"
    missing = [
        field for field in ("timestamp", "os_build")
        if not str(meta.get(field, "")).strip()
    ]
    if missing:
        return meta, f"baseline_meta.json missing field(s): {', '.join(missing)}"
    return meta, ""


def _check_baseline_meta(dirs: List[Tuple[str, Path]]) -> Tuple[Dict[str, object], Dict[str, Dict[str, object]]]:
    errors: List[str] = []
    metas: Dict[str, Dict[str, object]] = {}
    for side, capture_dir in dirs:
        meta, error = _load_meta(capture_dir)
        if meta is not None:
            metas[side] = meta
        if error:
            errors.append(f"{side}: {error}")
    if errors:
        return _entry("baseline_meta_present", "fail", "; ".join(errors)), metas
    return _entry(
        "baseline_meta_present",
        "pass",
        "baseline_meta.json present, parseable, and timestamp+os_build present",
    ), metas


def _load_pnp_display(capture_dir: Path) -> Tuple[List[Dict[str, object]], str]:
    path = capture_dir / "pnp_display.json"
    if not path.is_file():
        return [], "missing pnp_display.json"
    try:
        data = json.loads(path.read_text(encoding="utf-8-sig", errors="replace"))
    except (json.JSONDecodeError, ValueError) as exc:
        return [], f"unparseable pnp_display.json: {exc}"
    if isinstance(data, dict):
        entries = [data]
    elif isinstance(data, list):
        entries = [item for item in data if isinstance(item, dict)]
    else:
        return [], "pnp_display.json is not an object or array"
    if not entries:
        return [], "pnp_display.json has no device entries"
    return entries, ""


def _is_display_device(entry: Dict[str, object]) -> bool:
    # capture_stock_baseline.ps1 selects -Class Display and omits the Class
    # property; when a capture does include Class, require it to be Display.
    cls = str(differ._field(entry, "Class", "class")).strip().lower()
    return cls in ("", "display")


def _check_pnp_display(dirs: List[Tuple[str, Path]]) -> Dict[str, object]:
    errors: List[str] = []
    for side, capture_dir in dirs:
        entries, error = _load_pnp_display(capture_dir)
        if error:
            errors.append(f"{side}: {error}")
            continue
        display_entries = [e for e in entries if _is_display_device(e)]
        if not display_entries:
            errors.append(f"{side}: no Display-class device in pnp_display.json")
            continue
        pci_ids = differ.extract_pci_device_ids(display_entries)
        if not pci_ids:
            errors.append(
                f"{side}: pnp_display.json InstanceId carries no DEV_XXXX PCI id"
            )
    if errors:
        return _entry("pnp_display_ready", "fail", "; ".join(errors))
    return _entry(
        "pnp_display_ready",
        "pass",
        "pnp_display.json present with Display-class device and PCI DEV_XXXX id",
    )


def _check_nvidia_smi(stock_dir: Path) -> Dict[str, object]:
    path = stock_dir / "nvidia_smi_summary.csv"
    header, rows, error = differ.parse_nvidia_smi_csv(path)
    if error:
        return _entry("nvidia_smi_ready", "fail", f"stock: {error}")
    missing = [field for field in differ.NUMERIC_SMI_FIELDS if field not in header]
    if missing:
        return _entry(
            "nvidia_smi_ready",
            "fail",
            f"stock nvidia_smi_summary.csv missing required header field(s): {', '.join(missing)}",
        )
    if not rows:
        return _entry(
            "nvidia_smi_ready",
            "fail",
            "stock nvidia_smi_summary.csv has no data rows",
        )
    return _entry(
        "nvidia_smi_ready",
        "pass",
        f"stock nvidia_smi_summary.csv has {len(rows)} row(s) and required numeric fields",
    )


def _explicit_vulkan_absent(
    allow_missing_vulkan: bool, meta: Optional[Dict[str, object]]
) -> bool:
    if allow_missing_vulkan:
        return True
    if not meta:
        return False
    return meta.get("vulkan_present") is False or meta.get("vulkan_absent") is True


def _check_vulkan(
    dirs: List[Tuple[str, Path]],
    metas: Dict[str, Dict[str, object]],
    allow_missing_vulkan: bool,
) -> Dict[str, object]:
    missing: List[str] = []
    explicit: List[str] = []
    for side, capture_dir in dirs:
        path = capture_dir / "vulkaninfo_summary.txt"
        if path.is_file():
            continue
        if _explicit_vulkan_absent(allow_missing_vulkan, metas.get(side)):
            explicit.append(side)
        else:
            missing.append(side)
    if missing:
        return _entry(
            "vulkan_summary",
            "warn",
            f"vulkaninfo_summary.txt absent on {', '.join(missing)} without an "
            "explicit absence flag (use --allow-missing-vulkan or set "
            "vulkan_present=false in baseline_meta.json)",
        )
    suffix = f"; explicitly absent on {', '.join(explicit)}" if explicit else ""
    return _entry(
        "vulkan_summary",
        "pass",
        f"vulkaninfo_summary.txt present or explicitly absent{suffix}",
    )


def _provenance_missing(side: str, meta: Optional[Dict[str, object]]) -> List[str]:
    if not meta:
        return [f"{side}: baseline_meta.json unavailable"]
    missing: List[str] = []
    gpus = differ._gpu_list(meta)
    names = [
        differ.normalize_gpu_name(differ._field(g, "FriendlyName", "friendlyName", "Name"))
        for g in gpus
    ]
    gpu_name_present = any(name for name in names)
    driver_version = str(meta.get("driver_version", "")).strip()
    if not driver_version:
        for gpu in gpus:
            driver_version = differ._field(gpu, "DriverVersion", "driver_version")
            if driver_version.strip():
                break
    if not driver_version.strip():
        missing.append("driver_version")
    if not gpu_name_present:
        missing.append("GPU name")
    if not str(meta.get("collector", "")).strip():
        missing.append("collector")
    if not str(meta.get("timestamp", "")).strip():
        missing.append("date/timestamp")
    return [f"{side}: missing {item}" for item in missing]


def _check_provenance(
    dirs: List[Tuple[str, Path]],
    metas: Dict[str, Dict[str, object]],
) -> Dict[str, object]:
    missing: List[str] = []
    for side, _capture_dir in dirs:
        missing.extend(_provenance_missing(side, metas.get(side)))
    if missing:
        return _entry(
            "capture_provenance",
            "warn",
            "capture provenance incomplete: " + "; ".join(missing),
        )
    return _entry(
        "capture_provenance",
        "pass",
        "capture provenance present: driver_version, GPU name, collector, timestamp",
    )


def _check_golden_pairing(
    stock_meta: Optional[Dict[str, object]],
    mine_meta: Optional[Dict[str, object]],
) -> Dict[str, object]:
    if stock_meta is None or mine_meta is None:
        return _entry(
            "golden_pairing",
            "fail",
            "cannot pair captures: baseline_meta.json missing/unparseable",
        )
    stock_gpus = differ._gpu_list(stock_meta)
    mine_gpus = differ._gpu_list(mine_meta)
    problems: List[str] = []
    if len(stock_gpus) != len(mine_gpus) or len(stock_gpus) < 1:
        problems.append(
            f"GPU count mismatch (stock={len(stock_gpus)} nvdriver={len(mine_gpus)})"
        )
    stock_ids = differ.extract_pci_device_ids(stock_gpus)
    mine_ids = differ.extract_pci_device_ids(mine_gpus)
    if stock_ids != mine_ids:
        problems.append(
            f"PCI IDs mismatch (stock={stock_ids} nvdriver={mine_ids})"
        )
    stock_names = sorted(
        {
            differ.normalize_gpu_name(
                differ._field(g, "FriendlyName", "friendlyName", "Name")
            )
            for g in stock_gpus
        }
        - {""}
    )
    mine_names = sorted(
        {
            differ.normalize_gpu_name(
                differ._field(g, "FriendlyName", "friendlyName", "Name")
            )
            for g in mine_gpus
        }
        - {""}
    )
    if stock_names != mine_names:
        problems.append(
            f"GPU names mismatch after suffix normalisation "
            f"(stock={stock_names} nvdriver={mine_names})"
        )
    if problems:
        return _entry("golden_pairing", "fail", "; ".join(problems))
    return _entry(
        "golden_pairing",
        "pass",
        f"stock/nvdriver pair matches: gpus={len(stock_gpus)} pci_ids={stock_ids}",
    )


def check_readiness(
    stock_dir: Path,
    nvdriver_dir: Optional[Path] = None,
    allow_missing_vulkan: bool = False,
) -> Dict[str, object]:
    """Build the readiness report for one stock capture or a pair."""
    stock = Path(stock_dir)
    mine = Path(nvdriver_dir) if nvdriver_dir is not None else None
    dirs: List[Tuple[str, Path]] = [("stock", stock)]
    if mine is not None:
        dirs.append(("nvdriver", mine))

    checks: List[Dict[str, object]] = []
    meta_check, metas = _check_baseline_meta(dirs)
    checks.append(meta_check)
    checks.append(_check_pnp_display(dirs))
    checks.append(_check_nvidia_smi(stock))
    checks.append(_check_vulkan(dirs, metas, allow_missing_vulkan))
    checks.append(_check_provenance(dirs, metas))
    if mine is not None:
        checks.append(
            _check_golden_pairing(metas.get("stock"), metas.get("nvdriver"))
        )
    else:
        checks.append(
            _entry(
                "golden_pairing",
                "skipped",
                "no nvdriver capture directory supplied; pairing not checked",
            )
        )

    blockers = [c for c in checks if c["status"] == "fail"]
    warnings = [c for c in checks if c["status"] == "warn"]
    passed = sum(1 for c in checks if c["status"] == "pass")
    skipped = sum(1 for c in checks if c["status"] == "skipped")
    return {
        "ok": not blockers,
        "ready": not blockers,
        "stock_dir": str(stock),
        "nvdriver_dir": str(mine) if mine is not None else None,
        "checks": checks,
        "blockers": blockers,
        "warnings": warnings,
        "summary": {
            "total": len(checks),
            "passed": passed,
            "failed": len(blockers),
            "warnings": len(warnings),
            "skipped": skipped,
        },
    }


def _print_text(report: Dict[str, object]) -> None:
    print(f"Stock capture: {report['stock_dir']}")
    print(f"nvdriver capture: {report['nvdriver_dir'] or '(not supplied)'}")
    for entry in report["checks"]:
        print(f"[{str(entry['status']).upper()}] {entry['name']}: {entry['detail']}")
    blockers = report["blockers"]
    if blockers:
        print("Blockers:")
        for entry in blockers:
            print(f"  - {entry['name']}: {entry['detail']}")
    verdict = "READY" if report["ok"] else "NOT READY"
    print(
        f"Capture readiness {verdict} "
        f"(passed={report['summary']['passed']} failed={report['summary']['failed']} "
        f"warnings={report['summary']['warnings']} skipped={report['summary']['skipped']})"
    )


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Preflight readiness gate for parity capture directories."
    )
    parser.add_argument("stock_dir", help="stock baseline capture directory")
    parser.add_argument(
        "nvdriver_dir",
        nargs="?",
        default=None,
        help="optional nvdriver capture directory for golden pairing",
    )
    parser.add_argument("--json", action="store_true", help="print JSON report")
    parser.add_argument(
        "--allow-missing-vulkan",
        action="store_true",
        help="explicitly accept an absent vulkaninfo_summary.txt",
    )
    args = parser.parse_args(argv)

    stock = Path(args.stock_dir)
    mine = Path(args.nvdriver_dir) if args.nvdriver_dir is not None else None
    missing = [str(p) for p in (stock, mine) if p is not None and not p.is_dir()]
    if missing:
        report = {
            "ok": False,
            "ready": False,
            "stock_dir": str(stock),
            "nvdriver_dir": str(mine) if mine is not None else None,
            "checks": [
                _entry(
                    "input_dirs_exist",
                    "fail",
                    f"missing input directorie(s): {missing}",
                )
            ],
            "blockers": [
                {
                    "name": "input_dirs_exist",
                    "detail": f"missing input directorie(s): {missing}",
                }
            ],
            "warnings": [],
            "summary": {
                "total": 1,
                "passed": 0,
                "failed": 1,
                "warnings": 0,
                "skipped": 0,
            },
        }
        if args.json:
            print(json.dumps(report, indent=2))
        else:
            _print_text(report)
        return 2

    report = check_readiness(
        stock, mine, allow_missing_vulkan=args.allow_missing_vulkan
    )
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        _print_text(report)
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
