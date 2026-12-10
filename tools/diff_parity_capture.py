#!/usr/bin/env python3
"""Stock-vs-nvdriver parity capture differ.

Compares a stock NVIDIA Windows capture directory (produced by
``tools/capture_stock_baseline.ps1`` inside a disposable VM) against
an ``nvdriver-windows`` capture directory (same script) and emits a
structured scorecard.

Checks:

- ``baseline_meta.json``: present and parseable on both sides, GPU
  counts match, every nvdriver PnP ``Status`` is ``OK``, PCI device
  IDs (from ``InstanceId``) match, and GPU names match (the
  ``(nvdriver-windows)`` INF suffix normalized away).
- ``nvidia_smi_summary.csv``: present with non-empty rows on both
  sides, row counts match, zero ``ERR!`` cells in nvdriver rows,
  no ``[N/A]`` regressions in numeric fields that stock reports
  numerically, and temperature/power/VRAM fields numeric whenever
  present.
- ``vulkaninfo_summary.txt``: present in the nvdriver capture and
  its physical device(s) match stock (device name and/or
  vendor:device IDs).
- ``cpl_report.json`` / ``display_topology.json``: compared for
  exact parsed-JSON equality only when present in *both* captures;
  otherwise skipped (never a failure).

Usage:
    python3 tools/diff_parity_capture.py <stock_dir> <nvdriver_dir>
        [--json] [--markdown <path>]

Exit codes: 0 parity pass, 1 regression, 2 missing input directory.
Standard library only.
"""

from __future__ import annotations

import argparse
import csv
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional, Tuple

NUMERIC_SMI_FIELDS = ("memory.total", "temperature.gpu", "power.draw")
ERROR_CELL = "ERR!"
NA_CELL = "[N/A]"

PCI_DEVICE_RE = re.compile(r"DEV_([0-9A-Fa-f]{4})", re.IGNORECASE)
NUMERIC_PREFIX_RE = re.compile(r"[-+]?\d+(?:\.\d+)?")
VULKAN_NAME_RE = re.compile(r"deviceName\s*=\s*(.+?)\s*$")
VULKAN_VENDOR_RE = re.compile(r"vendorID\s*=\s*(0x[0-9a-fA-F]+)")
VULKAN_DEVICE_RE = re.compile(r"deviceID\s*=\s*(0x[0-9a-fA-F]+)")


def _entry(name: str, ok: bool, detail: str, status: Optional[str] = None,
           skipped: bool = False, **extra: object) -> Dict[str, object]:
    if status is None:
        status = "skipped" if skipped else ("pass" if ok else "fail")
    entry: Dict[str, object] = {
        "name": name,
        "ok": True if skipped else bool(ok),
        "status": status,
        "skipped": bool(skipped),
        "detail": detail,
    }
    entry.update(extra)
    return entry


def _skipped(name: str, detail: str) -> Dict[str, object]:
    return _entry(name, True, detail, skipped=True)


# ---------------------------------------------------------------------------
# baseline_meta.json
# ---------------------------------------------------------------------------

def _gpu_list(meta: object) -> List[Dict[str, object]]:
    """Normalize the `gpus` field (list, single object, or missing)."""
    if not isinstance(meta, dict):
        return []
    gpus = meta.get("gpus", [])
    if isinstance(gpus, dict):
        return [gpus]
    if isinstance(gpus, list):
        return [g for g in gpus if isinstance(g, dict)]
    return []


def _field(gpu: Dict[str, object], *names: str) -> str:
    for name in names:
        if name in gpu and gpu[name] is not None:
            return str(gpu[name])
    lower = {str(k).lower(): v for k, v in gpu.items()}
    for name in names:
        value = lower.get(name.lower())
        if value is not None:
            return str(value)
    return ""


def extract_pci_device_ids(gpus: List[Dict[str, object]]) -> List[str]:
    """Sorted unique DEV_xxxx IDs parsed from PnP InstanceId values."""
    found = set()
    for gpu in gpus:
        instance = _field(gpu, "InstanceId", "instance_id", "instanceId")
        for match in PCI_DEVICE_RE.finditer(instance):
            found.add("DEV_" + match.group(1).upper())
    return sorted(found)


def normalize_gpu_name(name: str) -> str:
    text = name.lower().replace("(nvdriver-windows)", " ")
    text = re.sub(r"[^a-z0-9 ]+", " ", text)
    return re.sub(r"\s+", " ", text).strip()


def load_baseline_meta(capture_dir: Path) -> Tuple[Optional[Dict[str, object]], str]:
    path = capture_dir / "baseline_meta.json"
    if not path.is_file():
        return None, f"missing baseline_meta.json in {capture_dir}"
    try:
        data = json.loads(path.read_text(encoding="utf-8-sig", errors="replace"))
    except (json.JSONDecodeError, ValueError) as exc:
        return None, f"unparseable baseline_meta.json in {capture_dir}: {exc}"
    if not isinstance(data, dict):
        return None, f"baseline_meta.json in {capture_dir} is not a JSON object"
    return data, ""


# ---------------------------------------------------------------------------
# nvidia_smi_summary.csv
# ---------------------------------------------------------------------------

def parse_numeric_field(value: str) -> Optional[float]:
    """Leading numeric value of an nvidia-smi cell, or None (N/A/ERR/empty)."""
    text = (value or "").strip().strip('"')
    match = NUMERIC_PREFIX_RE.match(text)
    if not match:
        return None
    try:
        return float(match.group(0))
    except ValueError:
        return None


def _is_na_or_error(value: str) -> bool:
    text = (value or "").strip().strip('"')
    return text == "" or text == NA_CELL or text == ERROR_CELL


def parse_nvidia_smi_csv(path: Path) -> Tuple[List[str], List[List[str]], str]:
    """Return (normalized header, data rows, error detail)."""
    if not path.is_file():
        return [], [], f"missing {path.name}"
    try:
        text = path.read_text(encoding="utf-8-sig", errors="replace")
    except OSError as exc:
        return [], [], f"cannot read {path.name}: {exc}"
    rows = [row for row in csv.reader(text.splitlines()) if any(c.strip() for c in row)]
    if not rows:
        return [], [], f"{path.name} is empty"
    header = [c.strip().strip('"').lower() for c in rows[0]]
    return header, rows[1:], ""


def _cell(row: List[str], header: List[str], column: str) -> str:
    if column not in header:
        return ""
    idx = header.index(column)
    return row[idx].strip() if idx < len(row) else ""


# ---------------------------------------------------------------------------
# vulkaninfo_summary.txt
# ---------------------------------------------------------------------------

def parse_vulkan_devices(text: str) -> Dict[str, List[str]]:
    """Physical-device names and vendor:device ID pairs from --summary."""
    names: List[str] = []
    vendor_ids: List[str] = []
    pending_vendor: Optional[str] = None
    for line in text.splitlines():
        name_match = VULKAN_NAME_RE.search(line)
        if name_match:
            names.append(name_match.group(1).strip())
            continue
        vendor_match = VULKAN_VENDOR_RE.search(line)
        if vendor_match:
            pending_vendor = vendor_match.group(1).lower()
            continue
        device_match = VULKAN_DEVICE_RE.search(line)
        if device_match and pending_vendor is not None:
            vendor_ids.append(f"{pending_vendor}:{device_match.group(1).lower()}")
            pending_vendor = None
    return {"names": names, "vendor_device_ids": vendor_ids}


# ---------------------------------------------------------------------------
# Optional JSON captures
# ---------------------------------------------------------------------------

def _load_json_file(path: Path) -> Tuple[object, str]:
    try:
        return json.loads(path.read_text(encoding="utf-8-sig", errors="replace")), ""
    except (json.JSONDecodeError, ValueError) as exc:
        return None, str(exc)
    except OSError as exc:
        return None, str(exc)


def _diff_top_level_keys(stock: object, mine: object) -> List[str]:
    if isinstance(stock, dict) and isinstance(mine, dict):
        keys = set(stock) | set(mine)
        return sorted(k for k in keys if stock.get(k) != mine.get(k))
    return ["<root>"] if stock != mine else []


# ---------------------------------------------------------------------------
# Comparison
# ---------------------------------------------------------------------------

def compare_captures(stock_dir, nvdriver_dir) -> Dict[str, object]:
    """Compare two capture directories and return the scorecard dict."""
    stock = Path(stock_dir)
    mine = Path(nvdriver_dir)
    checks: List[Dict[str, object]] = []

    stock_meta, stock_err = load_baseline_meta(stock)
    mine_meta, mine_err = load_baseline_meta(mine)
    meta_errors = [e for e in (stock_err, mine_err) if e]
    checks.append(_entry(
        "baseline_meta_present", not meta_errors,
        "; ".join(meta_errors) if meta_errors else "baseline_meta.json present and parseable in both captures",
    ))
    stock_gpus = _gpu_list(stock_meta) if stock_meta else []
    mine_gpus = _gpu_list(mine_meta) if mine_meta else []

    count_ok = (
        not meta_errors
        and len(stock_gpus) == len(mine_gpus)
        and len(stock_gpus) >= 1
    )
    checks.append(_entry(
        "gpu_count_match", count_ok,
        f"stock_gpu_count={len(stock_gpus)} nvdriver_gpu_count={len(mine_gpus)}",
        stock_gpu_count=len(stock_gpus), nvdriver_gpu_count=len(mine_gpus),
    ))

    bad_status = [
        _field(g, "FriendlyName", "friendlyName", "Name") or f"gpu[{i}]"
        for i, g in enumerate(mine_gpus)
        if _field(g, "Status", "status").strip().upper() != "OK"
    ]
    checks.append(_entry(
        "pnp_status_ok", not meta_errors and not bad_status,
        (
            f"{len(bad_status)} nvdriver GPU(s) without Status=OK: {', '.join(bad_status)}"
            if bad_status
            else "all nvdriver GPUs report Status=OK"
        ),
        non_ok_gpus=bad_status,
    ))

    stock_ids = extract_pci_device_ids(stock_gpus)
    mine_ids = extract_pci_device_ids(mine_gpus)
    pci_ok = not meta_errors and stock_ids == mine_ids and bool(stock_ids)
    checks.append(_entry(
        "pci_device_match", pci_ok,
        f"stock_pci_devices={stock_ids} nvdriver_pci_devices={mine_ids}",
        stock_pci_devices=stock_ids, nvdriver_pci_devices=mine_ids,
    ))

    stock_names = sorted({normalize_gpu_name(_field(g, "FriendlyName", "friendlyName", "Name")) for g in stock_gpus} - {""})
    mine_names = sorted({normalize_gpu_name(_field(g, "FriendlyName", "friendlyName", "Name")) for g in mine_gpus} - {""})
    name_ok = not meta_errors and bool(stock_names) and stock_names == mine_names
    checks.append(_entry(
        "gpu_name_match", name_ok,
        f"stock_names={stock_names} nvdriver_names={mine_names}",
        stock_names=stock_names, nvdriver_names=mine_names,
    ))

    # --- nvidia-smi CSV -------------------------------------------------
    s_header, s_rows, s_err = parse_nvidia_smi_csv(stock / "nvidia_smi_summary.csv")
    m_header, m_rows, m_err = parse_nvidia_smi_csv(mine / "nvidia_smi_summary.csv")
    smi_errors = [e for e in (s_err, m_err) if e]
    rows_ok = (
        not smi_errors
        and len(m_rows) >= 1
        and len(s_rows) == len(m_rows)
    )
    checks.append(_entry(
        "nvidia_smi_rows", rows_ok,
        (
            "; ".join(smi_errors)
            if smi_errors
            else f"stock_rows={len(s_rows)} nvdriver_rows={len(m_rows)}"
        ),
        stock_rows=len(s_rows), nvdriver_rows=len(m_rows),
    ))

    err_cells = sum(
        1 for row in m_rows for cell in row if cell.strip().strip('"') == ERROR_CELL
    )
    na_regressions: List[str] = []
    for idx, (s_row, m_row) in enumerate(zip(s_rows, m_rows)):
        for column in NUMERIC_SMI_FIELDS:
            s_val = _cell(s_row, s_header, column)
            m_val = _cell(m_row, m_header, column)
            if parse_numeric_field(s_val) is not None and _is_na_or_error(m_val):
                na_regressions.append(f"row{idx}:{column} stock='{s_val}' nvdriver='{m_val}'")
    checks.append(_entry(
        "nvidia_smi_no_err_na_regressions",
        err_cells == 0 and not na_regressions,
        (
            f"ERR! cells={err_cells} [N/A] regressions={na_regressions}"
            if err_cells or na_regressions
            else "zero ERR! cells and zero [N/A] regressions in nvdriver rows"
        ),
        err_cell_count=err_cells, na_regressions=na_regressions,
    ))

    bad_numeric: List[str] = []
    for idx, row in enumerate(m_rows):
        for column in NUMERIC_SMI_FIELDS:
            if column not in m_header:
                continue
            value = _cell(row, m_header, column)
            if value and not _is_na_or_error(value) and parse_numeric_field(value) is None:
                bad_numeric.append(f"row{idx}:{column}='{value}'")
    checks.append(_entry(
        "nvidia_smi_numeric_fields", not bad_numeric,
        (
            f"non-numeric present values: {bad_numeric}"
            if bad_numeric
            else "temperature/power/VRAM numeric wherever present"
        ),
        bad_numeric_fields=bad_numeric,
    ))

    # --- Vulkan ----------------------------------------------------------
    s_vk = stock / "vulkaninfo_summary.txt"
    m_vk = mine / "vulkaninfo_summary.txt"
    s_text = s_vk.read_text(encoding="utf-8-sig", errors="replace") if s_vk.is_file() else ""
    m_text = m_vk.read_text(encoding="utf-8-sig", errors="replace") if m_vk.is_file() else ""
    s_devs = parse_vulkan_devices(s_text)
    m_devs = parse_vulkan_devices(m_text)
    vk_ok = (
        m_vk.is_file()
        and bool(m_text.strip())
        and bool(m_devs["names"] or m_devs["vendor_device_ids"])
        and bool(s_devs["names"] or s_devs["vendor_device_ids"])
        and (
            sorted(map(normalize_gpu_name, s_devs["names"])) == sorted(map(normalize_gpu_name, m_devs["names"]))
            or sorted(s_devs["vendor_device_ids"] or ["<none>"]) == sorted(m_devs["vendor_device_ids"] or ["<none>"])
        )
    )
    checks.append(_entry(
        "vulkan_present_and_device_match", vk_ok,
        f"stock_devices={s_devs['names'] or s_devs['vendor_device_ids']} "
        f"nvdriver_devices={m_devs['names'] or m_devs['vendor_device_ids']}",
        stock_devices=s_devs, nvdriver_devices=m_devs,
    ))

    # --- Optional JSON captures ------------------------------------------
    for filename, check_name in (
        ("cpl_report.json", "cpl_report_match"),
        ("display_topology.json", "display_topology_match"),
    ):
        s_path, m_path = stock / filename, mine / filename
        if not (s_path.is_file() and m_path.is_file()):
            present_in = []
            if s_path.is_file():
                present_in.append("stock")
            if m_path.is_file():
                present_in.append("nvdriver")
            checks.append(_skipped(
                check_name,
                f"{filename} not present in both captures (present in: {present_in or 'none'}); skipped",
            ))
            continue
        s_data, s_json_err = _load_json_file(s_path)
        m_data, m_json_err = _load_json_file(m_path)
        json_errors = [e for e in (s_json_err, m_json_err) if e]
        if json_errors:
            checks.append(_entry(check_name, False, f"unparseable {filename}: {'; '.join(json_errors)}"))
            continue
        differing = _diff_top_level_keys(s_data, m_data)
        checks.append(_entry(
            check_name, not differing,
            f"{filename} identical in both captures" if not differing
            else f"{filename} differs at top-level keys: {differing}",
            differing_keys=differing,
        ))

    failed = sum(1 for c in checks if not c.get("skipped") and not c.get("ok"))
    passed = sum(1 for c in checks if not c.get("skipped") and c.get("ok"))
    skipped_count = sum(1 for c in checks if c.get("skipped"))
    return {
        "ok": failed == 0,
        "stock_dir": str(stock),
        "nvdriver_dir": str(mine),
        "checks": checks,
        "summary": {
            "total": len(checks),
            "passed": passed,
            "failed": failed,
            "skipped": skipped_count,
        },
    }


def render_markdown(scorecard: Dict[str, object]) -> str:
    lines = [
        "# Parity Capture Diff Scorecard",
        "",
        f"- Stock capture: `{scorecard['stock_dir']}`",
        f"- nvdriver capture: `{scorecard['nvdriver_dir']}`",
        f"- Result: **{'PASS' if scorecard['ok'] else 'FAIL'}**",
        "",
        "| Check | Status | Detail |",
        "|---|---|---|",
    ]
    for entry in scorecard["checks"]:
        status = entry["status"].upper()
        detail = str(entry["detail"]).replace("|", "\\|")
        lines.append(f"| `{entry['name']}` | {status} | {detail} |")
    lines.append("")
    summary = scorecard["summary"]
    lines.append(
        f"Summary: passed={summary['passed']} failed={summary['failed']} "
        f"skipped={summary['skipped']} total={summary['total']}"
    )
    lines.append("")
    return "\n".join(lines)


def _print_text_report(scorecard: Dict[str, object]) -> None:
    print(f"Stock capture: {scorecard['stock_dir']}")
    print(f"nvdriver capture: {scorecard['nvdriver_dir']}")
    for entry in scorecard["checks"]:
        print(f"[{entry['status'].upper()}] {entry['name']}: {entry['detail']}")
    summary = scorecard["summary"]
    verdict = "PASSED" if scorecard["ok"] else "FAILED"
    print(
        f"Parity diff {verdict} "
        f"(passed={summary['passed']} failed={summary['failed']} skipped={summary['skipped']})"
    )


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Diff a stock NVIDIA capture dir against an nvdriver capture dir."
    )
    parser.add_argument("stock_dir", help="stock baseline capture directory")
    parser.add_argument("nvdriver_dir", help="nvdriver-windows capture directory")
    parser.add_argument("--json", action="store_true", help="print JSON scorecard")
    parser.add_argument("--markdown", metavar="PATH", default=None,
                        help="write markdown scorecard")
    args = parser.parse_args(argv)

    stock, mine = Path(args.stock_dir), Path(args.nvdriver_dir)
    missing = [str(p) for p in (stock, mine) if not p.is_dir()]
    if missing:
        scorecard = {
            "ok": False,
            "stock_dir": str(stock),
            "nvdriver_dir": str(mine),
            "checks": [_entry("input_dirs_exist", False,
                              f"missing input directorie(s): {missing}")],
            "summary": {"total": 1, "passed": 0, "failed": 1, "skipped": 0},
        }
        if args.markdown:
            out = Path(args.markdown)
            out.parent.mkdir(parents=True, exist_ok=True)
            out.write_text(render_markdown(scorecard), encoding="utf-8")
        if args.json:
            print(json.dumps(scorecard, indent=2))
        else:
            _print_text_report(scorecard)
        return 2

    scorecard = compare_captures(stock, mine)
    if args.markdown:
        out = Path(args.markdown)
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_text(render_markdown(scorecard), encoding="utf-8")
    if args.json:
        print(json.dumps(scorecard, indent=2))
    else:
        _print_text_report(scorecard)
    return 0 if scorecard["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
