#!/usr/bin/env python3
"""Read-only hang-evidence collector for VM runs (explorer/DWM hang).

Collects, in one pass and timestamped into an output directory
(default ``~/VMs/logs/hang-<YYYYMMDD-HHMMSS>``):

- Guest (via the existing ssh helper pattern, read-only PowerShell
  queries only): boot time, Application Hang 1002/1001 events,
  Display log, dxgkrnl provider events, Kernel-PnP events, WER
  LiveKernelEvent rows, Microsoft-Windows-Dwm-Core operational
  events, process state for explorer/dwm/csrss/winlogon
  (Responding/CPU/StartTime/thread count), ``Win32_VideoController``
  adapter list, ``driverquery`` rows for our driver, kd.log tail
  plus Kd*/Evo* tag grep, deployed package hashes, gate/kick file
  presence/content, the on-guest klog file
  (``C:\\Windows\\Temp\\nvwin_klog.txt``) copied out, hashed, and
  decoded with vm_evidence-style DDI-tag semantics (counts,
  last fields, identical-run maxima, KdVsync/ScanC/QcfC/PresHwQ
  highlights), the on-guest gate-5 write-ahead journal dump
  (``C:\\Windows\\Temp\\nvwin_g5_journal.bin``) copied out, hashed,
  decoded with ``g5_journal.summarize`` (binary hung step wins,
  G5 text fold is the fallback), and the combined bisect summary
  embedded in the report, and
  WATCHDOG dump metadata (names/sizes/times only — dumps are never
  analyzed here).
- Host (local reads only): ``journalctl -k -b`` vfio/AER/reset
  lines since boot, AER counters + IOMMU/driver state from sysfs,
  and the per-boot launch counter.

Classification: ``explorer_hung`` when an explorer process row
reports ``Responding=False``, otherwise ``not``. This tool NEVER
mutates anything: no dumps triggered, no break-ins, no service
restarts, no registry writes, no driver bind/unbind, no VM power
actions. Its only writes are the evidence files under ``--out-dir``.

Usage:
    python3 tools/vmrun/collect_hang_evidence.py [--host vm-target]
        [--out-dir <dir>] [--json] [--device BDF]...

Exit 0 when collection completes (all collectors rc=0), 1 when any
collector failed, 2 on usage/output errors. The hang classification
is a finding in the report, not a tool failure. Standard library
only; the command runner is injectable for tests.
"""

from __future__ import annotations

import argparse
import base64
import binascii
import hashlib
import json
import re
import sys
from datetime import datetime
from pathlib import Path
from typing import Callable, Dict, List, Optional, Tuple

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
sys.path.insert(0, str(Path(__file__).resolve().parent))

import g5_journal  # noqa: E402
import host_safety_report  # noqa: E402
import klog_summary  # noqa: E402
from vmrun.wait_and_collect import SubprocessRunner  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parent.parent.parent
DEFAULT_HOST = "vm-target"
DEFAULT_DEVICES = ["0000:08:00.0", "0000:08:00.1"]
DEFAULT_KDLOG_GUEST = r"C:\kd.log"
DEFAULT_KLOG_GUEST = r"C:\Windows\Temp\nvwin_klog.txt"
DEFAULT_G5_JOURNAL_GUEST = r"C:\Windows\Temp\nvwin_g5_journal.bin"
DEFAULT_GATE_FILE = r"\SystemRoot\System32\drivers\nvwin_evo_gate.txt"
DEFAULT_KICK_FILE = r"\SystemRoot\System32\drivers\nvwin_evo_kick_ok.txt"
WATCHDOG_DIR_GUEST = r"C:\Windows\LiveKernelReports\WATCHDOG"

Runner = Callable[[List[str]], Tuple[int, str, str]]


def _ssh_prefix(host: str, ssh_config: Path) -> List[str]:
    return ["ssh", "-F", str(ssh_config), host]


def guest_collectors(
    host: str,
    ssh_config: Path,
    kdlog_guest_path: str = DEFAULT_KDLOG_GUEST,
    klog_guest_path: str = DEFAULT_KLOG_GUEST,
    g5_journal_guest_path: str = DEFAULT_G5_JOURNAL_GUEST,
    gate_file: str = DEFAULT_GATE_FILE,
    kick_file: str = DEFAULT_KICK_FILE,
) -> List[Tuple[str, List[str]]]:
    """(collector name, argv) pairs for read-only guest queries."""
    prefix = _ssh_prefix(host, ssh_config)

    def ps(command: str) -> List[str]:
        return prefix + [command]

    def events(log_expr: str) -> List[str]:
        return ps(
            "try { Get-WinEvent " + log_expr + " -ErrorAction Stop | "
            "Select-Object TimeCreated,Id,ProviderName,Message | "
            "Format-List | Out-String -Width 4096 } "
            "catch { \"no events: $($_.Exception.Message)\" }"
        )

    return [
        (
            "boot_time",
            ps("(Get-CimInstance Win32_OperatingSystem).LastBootUpTime.ToString('o')"),
        ),
        (
            "events_application_hang",
            events("-FilterHashtable @{LogName='Application'; Id=@(1001,1002)} -MaxEvents 30"),
        ),
        (
            "events_display",
            events("-LogName Display -MaxEvents 20"),
        ),
        (
            "events_dxgkrnl",
            events("-FilterHashtable @{LogName='System'; ProviderName='Microsoft-Windows-DxgKrnl'} -MaxEvents 20"),
        ),
        (
            "events_kernel_pnp",
            events("-FilterHashtable @{LogName='System'; ProviderName='Microsoft-Windows-Kernel-PnP'} -MaxEvents 20"),
        ),
        (
            "events_wer_livekernel",
            ps(
                "try { Get-WinEvent -FilterHashtable @{LogName='Application'; "
                "ProviderName='Windows Error Reporting'; Id=1001} -MaxEvents 30 "
                "-ErrorAction Stop | Where-Object { $_.Message -match 'LiveKernelEvent' } | "
                "Select-Object TimeCreated,Id,ProviderName,Message | Format-List | "
                "Out-String -Width 4096 } catch { \"no events: $($_.Exception.Message)\" }"
            ),
        ),
        (
            "events_dwm_core",
            events("-LogName 'Microsoft-Windows-Dwm-Core/Operational' -MaxEvents 20"),
        ),
        (
            "processes",
            ps(
                "Get-Process explorer,dwm,csrss,winlogon -ErrorAction SilentlyContinue | "
                "Select-Object ProcessName,Id,Responding,CPU,StartTime,"
                "@{Name='Threads';Expression={$_.Threads.Count}} | "
                "Format-Table -AutoSize | Out-String -Width 300"
            ),
        ),
        (
            "video_controllers",
            ps(
                "Get-CimInstance Win32_VideoController | "
                "Select-Object Name,DriverVersion,Status,PNPDeviceID,AdapterRAM | "
                "Format-List | Out-String -Width 300"
            ),
        ),
        (
            "driverquery_ours",
            ps(
                "driverquery /v /fo csv | Select-String -Pattern 'nvdriver' | "
                "Out-String -Width 4096"
            ),
        ),
        (
            "kdlog_tail",
            ps(
                f"if (Test-Path '{kdlog_guest_path}') {{ "
                f"Get-Content '{kdlog_guest_path}' -Tail 200 | Out-String -Width 300 }} "
                f"else {{ 'kdlog absent: {kdlog_guest_path}' }}"
            ),
        ),
        (
            "kdlog_tags",
            ps(
                f"if (Test-Path '{kdlog_guest_path}') {{ "
                f"Select-String -Path '{kdlog_guest_path}' "
                f"-Pattern 'Kd[A-Z][A-Za-z0-9]*|Evo[A-Z][A-Za-z0-9]*' | "
                f"Select-Object -Last 100 | "
                f"ForEach-Object {{ \"$($_.LineNumber):$($_.Line)\" }} | Out-String -Width 300 }} "
                f"else {{ 'kdlog absent: {kdlog_guest_path}' }}"
            ),
        ),
        (
            "package_hashes",
            ps(
                "Get-FileHash C:\\pkgtest\\package\\nvdriver_wddm.sys,"
                "C:\\pkgtest\\package\\nvdriver_wddm.inf -ErrorAction SilentlyContinue | "
                "Format-List Path,Hash | Out-String -Width 300"
            ),
        ),
        (
            "gate_kick_files",
            ps(
                f"foreach ($f in @('{gate_file}','{kick_file}')) {{ "
                f"if (Test-Path $f) {{ \"$f exists: \" + "
                f"(Get-Content $f -Raw -ErrorAction SilentlyContinue) }} "
                f"else {{ \"$f exists: False\" }} }}"
            ),
        ),
        (
            "guest_klog_copy",
            ps(
                f"if (Test-Path '{klog_guest_path}') {{ "
                f"[Convert]::ToBase64String([System.IO.File]::ReadAllBytes('{klog_guest_path}')) }} "
                f"else {{ 'klog absent: {klog_guest_path}' }}"
            ),
        ),
        (
            "guest_klog_hash",
            ps(
                f"if (Test-Path '{klog_guest_path}') {{ "
                f"(Get-FileHash '{klog_guest_path}').Hash }} "
                f"else {{ 'klog absent: {klog_guest_path}' }}"
            ),
        ),
        (
            "guest_g5_journal_copy",
            ps(
                f"if (Test-Path '{g5_journal_guest_path}') {{ "
                f"[Convert]::ToBase64String([System.IO.File]::ReadAllBytes('{g5_journal_guest_path}')) }} "
                f"else {{ 'journal absent: {g5_journal_guest_path}' }}"
            ),
        ),
        (
            "guest_g5_journal_hash",
            ps(
                f"if (Test-Path '{g5_journal_guest_path}') {{ "
                f"(Get-FileHash '{g5_journal_guest_path}').Hash }} "
                f"else {{ 'journal absent: {g5_journal_guest_path}' }}"
            ),
        ),
        (
            "watchdog_dumps",
            ps(
                f"Get-ChildItem '{WATCHDOG_DIR_GUEST}\\*.dmp' "
                "-ErrorAction SilentlyContinue | "
                "Sort-Object LastWriteTime -Descending | "
                "ForEach-Object { \"$($_.Name)|$($_.Length)|"
                "$($_.LastWriteTime.ToString('o'))\" }"
            ),
        ),
    ]


def parse_explorer_state(processes_text: str) -> Dict[str, object]:
    """Explorer Responding state from the Format-Table process output."""
    for line in processes_text.splitlines():
        parts = line.split()
        if parts and parts[0].lower() == "explorer":
            responding = parts[2] if len(parts) > 2 else None
            return {
                "found": True,
                "responding": responding,
                "hung": responding == "False",
                "line": line.strip(),
            }
    return {"found": False, "responding": None, "hung": False, "line": None}


def parse_video_controllers(text: str) -> Dict[str, object]:
    """Adapter blocks from `Win32_VideoController | Format-List` output."""
    adapters: List[Dict[str, Optional[str]]] = []
    current: Dict[str, Optional[str]] = {}
    for line in text.splitlines():
        match = re.match(r"\s*([A-Za-z]+)\s*:\s*(.*)$", line)
        if match and match.group(1) in ("Name", "DriverVersion", "Status", "PNPDeviceID", "AdapterRAM"):
            current[match.group(1)] = match.group(2).strip() or None
            if match.group(1) == "AdapterRAM":
                adapters.append(current)
                current = {}
    if current:
        adapters.append(current)
    ours = [a for a in adapters if a.get("PNPDeviceID") and "VEN_10DE" in a["PNPDeviceID"].upper()]
    # Win32_VideoController exposes no primary-adapter flag; report the
    # OK-status adapters as primary candidates, never guess beyond that.
    primary_candidates = [
        a.get("Name") for a in adapters if (a.get("Status") or "").upper() == "OK"
    ]
    return {
        "count": len(adapters),
        "adapters": adapters,
        "ours_present": bool(ours),
        "first_adapter": adapters[0].get("Name") if adapters else None,
        "primary_candidates": primary_candidates,
        "primary": None,
    }


def parse_watchdog_dumps(text: str) -> List[Dict[str, object]]:
    """`name|size|iso-time` lines from the WATCHDOG metadata collector."""
    dumps: List[Dict[str, object]] = []
    for line in text.splitlines():
        parts = line.strip().split("|")
        if len(parts) != 3 or not parts[0].lower().endswith(".dmp"):
            continue
        try:
            size = int(parts[1])
        except ValueError:
            continue
        dumps.append({"name": parts[0], "size": size, "last_write": parts[2]})
    return dumps


# Mirrors `is_ddi_tag` in src/nvidia/src/gpu/vm_evidence.rs (the Rust
# decoder), plus the current DDI-adjacent tags ScanC/QcfC/PresHwQ/KdVsync
# that the collector decodes for hang triage.
VM_EVIDENCE_DDI_TAGS = {
    "DdiCrDev", "DdiCrAlloc", "DdiOpenAl", "DdiRender", "DdiSubmit",
    "DdiPres0", "PresFl", "DdiCrProc", "DdiCrCtx", "DdiEscape",
    "DdiPower", "DdiQDEG", "DdiQEng", "KdDescAl", "SetVis", "SetVisN",
    "FlipVis", "SetSrcMpo", "CommitVP", "SetTimng", "IsSupVPn",
    "EnumCofn", "RecVidPn", "RecMonM", "QDevDesc", "ChildStat",
    "ChildRel", "CtrlInt", "CtrlInt2", "CtrlInt3", "Preempt",
    "UpdMonLI", "QryConnC", "GetScanL", "UpdActVP", "DdiPresent",
    "ScanC", "QcfC", "PresHwQ", "KdVsync",
}
_FIELD_INDEX = {"a": 0, "b": 1, "c": 2, "d": 3}


def decode_klog_evidence(text: str) -> Dict[str, object]:
    """vm_evidence-style decode of a klog dump (subset, documented).

    For DDI-classified tags: count, last a-d fields, and max run of
    consecutive identical (tag, fields) records — mirroring
    `update_ddi` in vm_evidence.rs. Also: KdVsync event records,
    control-interrupt enable calls (CtrlInt with b!=0, CtrlInt2/3
    with b==0), and the latest SetVisN visibility counters.
    """
    ddi_tags: Dict[str, Dict[str, object]] = {}
    vsync_events = 0
    enable_calls = 0
    latest_visibility: Optional[Dict[str, Optional[int]]] = None

    for line in text.splitlines():
        parsed = klog_summary.parse_klog_line(line)
        if not parsed:
            continue
        tag = str(parsed["tag"])
        values: List[Optional[int]] = [None, None, None, None]
        for letter, hexval in re.findall(r"\b([abcd])=0x([0-9a-fA-F]+)", line):
            values[_FIELD_INDEX[letter]] = int(hexval, 16)
        if tag == "KdVsync":
            vsync_events += 1
        if tag == "CtrlInt" and values[1]:
            enable_calls += 1
        elif tag in ("CtrlInt2", "CtrlInt3") and values[1] == 0:
            enable_calls += 1
        if tag == "SetVisN":
            latest_visibility = {"total": values[0], "true": values[1]}
        if tag not in VM_EVIDENCE_DDI_TAGS:
            continue
        entry = ddi_tags.setdefault(
            tag, {"count": 0, "last_fields": values, "max_identical_run": 0}
        )
        if entry["last_fields"] == values and int(entry["count"]) > 0:  # type: ignore[arg-type]
            entry["max_identical_run"] = int(entry["max_identical_run"]) + 1
        else:
            entry["max_identical_run"] = max(int(entry["max_identical_run"]), 1)
        entry["count"] = int(entry["count"]) + 1
        entry["last_fields"] = values

    return {
        "ddi_tags": ddi_tags,
        "vsync_event_records": vsync_events,
        "control_interrupt_enable_calls": enable_calls,
        "latest_visibility": latest_visibility,
        "setvis_family_counts": {
            tag: info["count"]
            for tag, info in sorted(ddi_tags.items())
            if tag.startswith("SetVis")
        },
        "highlight_tags": {
            tag: ddi_tags[tag]["count"]
            for tag in ("ScanC", "QcfC", "PresHwQ", "KdVsync")
            if tag in ddi_tags
        },
    }


def count_kd_tags(text: str) -> Dict[str, int]:
    counts: Dict[str, int] = {}
    for tag in re.findall(r"\b(?:Kd|Evo)[A-Za-z][A-Za-z0-9]*\b", text):
        counts[tag] = counts.get(tag, 0) + 1
    return dict(sorted(counts.items(), key=lambda kv: (-kv[1], kv[0])))


def collect_hang_evidence(
    *,
    runner: Runner,
    sysfs_root: Path,
    host: str = DEFAULT_HOST,
    ssh_config: Optional[Path] = None,
    out_dir: Path,
    devices: Optional[List[str]] = None,
    kdlog_guest_path: str = DEFAULT_KDLOG_GUEST,
    klog_guest_path: str = DEFAULT_KLOG_GUEST,
    g5_journal_guest_path: str = DEFAULT_G5_JOURNAL_GUEST,
    gate_file: str = DEFAULT_GATE_FILE,
    kick_file: str = DEFAULT_KICK_FILE,
    counter_file: Optional[Path] = None,
    now_fn=None,
) -> Dict[str, object]:
    """Run every read-only collector and write the evidence bundle."""
    config = Path(ssh_config) if ssh_config else Path.home() / "VMs" / "ssh" / "config"
    device_list = list(devices or DEFAULT_DEVICES)
    moment = (now_fn or datetime.now)()
    out_dir = Path(out_dir)
    raw_dir = out_dir / "raw"
    raw_dir.mkdir(parents=True, exist_ok=True)

    collectors: List[Dict[str, object]] = []
    raw_texts: Dict[str, str] = {}

    captured_klog_bytes: Optional[bytes] = None
    captured_g5_journal_bytes: Optional[bytes] = None

    def run_collector(name: str, argv: List[str]) -> None:
        nonlocal captured_klog_bytes, captured_g5_journal_bytes
        rc, stdout, stderr = runner(argv)
        raw_path = raw_dir / f"{name}.txt"
        if name == "guest_g5_journal_copy" and not stdout.strip().startswith("journal absent:"):
            try:
                decoded = base64.b64decode("".join(stdout.split()), validate=True)
            except (binascii.Error, ValueError):
                decoded = None
            if decoded is not None:
                captured_g5_journal_bytes = decoded
                (raw_dir / "guest_g5_journal_copy.bin").write_bytes(decoded)
                stdout = (
                    f"g5 journal captured: {len(decoded)} bytes "
                    "(binary sidecar guest_g5_journal_copy.bin)\n"
                )
            else:
                stdout = "g5 journal present but base64 decode failed\n"
        if name == "guest_klog_copy" and not stdout.strip().startswith("klog absent:"):
            try:
                decoded = base64.b64decode("".join(stdout.split()), validate=True)
            except (binascii.Error, ValueError):
                decoded = None
            if decoded is not None:
                captured_klog_bytes = decoded
                stdout = decoded.decode("utf-8", errors="replace")
        raw_path.write_text(stdout, encoding="utf-8")
        if stderr.strip():
            (raw_dir / f"{name}.err.txt").write_text(stderr, encoding="utf-8")
        raw_texts[name] = stdout
        collectors.append(
            {"name": name, "ok": rc == 0, "rc": rc, "path": str(raw_path)}
        )

    for name, argv in guest_collectors(
        host, config, kdlog_guest_path, klog_guest_path, g5_journal_guest_path,
        gate_file, kick_file
    ):
        run_collector(name, argv)

    # Host journal (local read-only command through the same runner).
    journal_name = "host_journal_vfio_aer"
    rc, journal_out, journal_err = runner(
        ["journalctl", "-k", "-b", "--no-pager"]
    )
    vfio_lines = [
        line for line in journal_out.splitlines()
        if re.search(r"vfio|aer|reset", line, re.IGNORECASE)
    ]
    (raw_dir / f"{journal_name}.txt").write_text(
        "\n".join(vfio_lines) + ("\n" if vfio_lines else ""), encoding="utf-8"
    )
    if journal_err.strip():
        (raw_dir / f"{journal_name}.err.txt").write_text(journal_err, encoding="utf-8")
    collectors.append(
        {"name": journal_name, "ok": rc == 0, "rc": rc,
         "path": str(raw_dir / f"{journal_name}.txt")}
    )

    # Host sysfs state (local reads, no commands).
    boot_id = host_safety_report.read_boot_id(Path(sysfs_root))
    counter_path = Path(counter_file) if counter_file else host_safety_report.DEFAULT_COUNTER_FILE
    counter = host_safety_report.load_counter(counter_path, boot_id)
    aer_summary: Dict[str, object] = {}
    for device in device_list:
        state = host_safety_report.read_device_state(Path(sysfs_root), device)
        if state.get("present"):
            aer_summary[device] = {
                "driver": state.get("driver"),
                "iommu_group": state.get("iommu_group"),
                "link_speed": state.get("link_speed"),
                "link_width": state.get("link_width"),
                "aer_totals": {
                    kind: state["aer"][kind]["total"]
                    for kind in ("correctable", "nonfatal", "fatal")
                },
            }
        else:
            aer_summary[device] = {"present": False}

    explorer = parse_explorer_state(raw_texts.get("processes", ""))
    hung = bool(explorer["hung"])

    captured_sha = (
        hashlib.sha256(captured_klog_bytes).hexdigest()
        if captured_klog_bytes is not None
        else None
    )
    guest_klog_sha = raw_texts.get("guest_klog_hash", "").strip().lower() or None
    if guest_klog_sha is not None and not re.fullmatch(r"[0-9a-f]{64}", guest_klog_sha):
        guest_klog_sha = None

    g5_journal_sha = (
        hashlib.sha256(captured_g5_journal_bytes).hexdigest()
        if captured_g5_journal_bytes is not None
        else None
    )
    guest_g5_journal_sha = (
        raw_texts.get("guest_g5_journal_hash", "").strip().lower() or None
    )
    if guest_g5_journal_sha is not None and not re.fullmatch(
        r"[0-9a-f]{64}", guest_g5_journal_sha
    ):
        guest_g5_journal_sha = None
    g5_summary = g5_journal.summarize(
        raw_texts.get("guest_klog_copy", ""), captured_g5_journal_bytes
    )

    summary = {
        "ok": all(bool(c["ok"]) for c in collectors),
        "classification": "explorer_hung" if hung else "not",
        "explorer_hung": hung,
        "collected_at": moment.isoformat(),
        "host": host,
        "out_dir": str(out_dir),
        "collectors": collectors,
        "guest": {
            "boot_time": raw_texts.get("boot_time", "").strip() or None,
            "explorer": explorer,
            "video_controllers": parse_video_controllers(
                raw_texts.get("video_controllers", "")
            ),
            "driverquery_ours_present": "nvdriver" in raw_texts.get("driverquery_ours", "").lower(),
            "kdlog_tags": count_kd_tags(
                raw_texts.get("kdlog_tail", "") + "\n" + raw_texts.get("kdlog_tags", "")
            ),
            "gate_kick": raw_texts.get("gate_kick_files", "").strip(),
            "klog_decode": decode_klog_evidence(
                raw_texts.get("guest_klog_copy", "")
            ),
            "watchdog_dumps": parse_watchdog_dumps(raw_texts.get("watchdog_dumps", "")),
            "klog_capture": {
                "guest_path": klog_guest_path,
                "present": captured_klog_bytes is not None,
                "bytes_captured": len(captured_klog_bytes) if captured_klog_bytes is not None else 0,
                "sha256_captured": captured_sha,
                "sha256_guest": guest_klog_sha,
                "hash_match": (
                    captured_sha is not None
                    and guest_klog_sha is not None
                    and captured_sha == guest_klog_sha
                ),
                "raw_copy_path": str(raw_dir / "guest_klog_copy.txt"),
            },
            "g5_journal": {
                "summary": g5_summary,
                "capture": {
                    "guest_path": g5_journal_guest_path,
                    "present": captured_g5_journal_bytes is not None,
                    "bytes_captured": (
                        len(captured_g5_journal_bytes)
                        if captured_g5_journal_bytes is not None
                        else 0
                    ),
                    "sha256_captured": g5_journal_sha,
                    "sha256_guest": guest_g5_journal_sha,
                    "hash_match": (
                        g5_journal_sha is not None
                        and guest_g5_journal_sha is not None
                        and g5_journal_sha == guest_g5_journal_sha
                    ),
                    "raw_copy_path": str(raw_dir / "guest_g5_journal_copy.bin"),
                },
            },
        },
        "host": {
            "journal_vfio_aer_lines": len(vfio_lines),
            "aer": aer_summary,
            "launch_counter": {
                "boot_id": counter.get("boot_id"),
                "launches": counter.get("launches"),
            },
        },
    }
    (out_dir / "summary.json").write_text(
        json.dumps(summary, indent=2) + "\n", encoding="utf-8"
    )
    return summary


def _print_text_report(report: Dict[str, object]) -> None:
    print(
        f"classification: {report['classification']} "
        f"(collectors_ok={sum(1 for c in report['collectors'] if c['ok'])}/"
        f"{len(report['collectors'])}) -> {report['out_dir']}"
    )
    for collector in report["collectors"]:
        mark = "PASS" if collector["ok"] else "FAIL"
        print(f"  [{mark}] {collector['name']} rc={collector['rc']}")
    print(f"  guest boot: {report['guest']['boot_time']}")
    print(f"  kdlog tags: {report['guest']['kdlog_tags']}")
    print(f"  watchdog dumps: {len(report['guest']['watchdog_dumps'])}")
    print(
        "  klog capture: present={} hash_match={}".format(
            report["guest"]["klog_capture"]["present"],
            report["guest"]["klog_capture"]["hash_match"],
        )
    )
    g5 = report["guest"].get("g5_journal") or {}
    g5_summary = g5.get("summary") or {}
    g5_capture = g5.get("capture") or {}
    print(
        "  g5 journal: captured={} hung_step={} source={} sealed={}".format(
            g5_capture.get("present"),
            g5_summary.get("hung_step_id"),
            g5_summary.get("hung_source"),
            g5_summary.get("sealed_status"),
        )
    )


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Collect read-only hang evidence from a VM guest + host."
    )
    parser.add_argument("--host", default=DEFAULT_HOST, help="ssh host alias (default: vm-target)")
    parser.add_argument("--ssh-config", default=None,
                        help="ssh config path (default: ~/VMs/ssh/config)")
    parser.add_argument("--out-dir", default=None,
                        help="evidence output dir (default: ~/VMs/logs/hang-<timestamp>)")
    parser.add_argument("--device", action="append", default=None,
                        help="PCI device BDF for host AER reads (repeatable)")
    parser.add_argument("--kdlog-guest-path", default=DEFAULT_KDLOG_GUEST)
    parser.add_argument("--klog-guest-path", default=DEFAULT_KLOG_GUEST)
    parser.add_argument("--g5-journal-guest-path", default=DEFAULT_G5_JOURNAL_GUEST)
    parser.add_argument("--gate-file", default=DEFAULT_GATE_FILE)
    parser.add_argument("--kick-file", default=DEFAULT_KICK_FILE)
    parser.add_argument("--sysfs-root", default="/sys")
    parser.add_argument("--counter-file", default=None,
                        help="launch counter path (default: ~/.nvdriver-hw-launches.json)")
    parser.add_argument("--json", action="store_true", help="print summary JSON")
    args = parser.parse_args(argv)

    out_dir = (
        Path(args.out_dir)
        if args.out_dir
        else Path.home() / "VMs" / "logs" / f"hang-{datetime.now():%Y%m%d-%H%M%S}"
    )
    try:
        report = collect_hang_evidence(
            runner=SubprocessRunner(),
            sysfs_root=Path(args.sysfs_root),
            host=args.host,
            ssh_config=Path(args.ssh_config) if args.ssh_config else None,
            out_dir=out_dir,
            devices=args.device,
            kdlog_guest_path=args.kdlog_guest_path,
            klog_guest_path=args.klog_guest_path,
            g5_journal_guest_path=args.g5_journal_guest_path,
            gate_file=args.gate_file,
            kick_file=args.kick_file,
            counter_file=Path(args.counter_file) if args.counter_file else None,
        )
    except OSError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2

    if args.json:
        print(json.dumps(report, indent=2))
    else:
        _print_text_report(report)
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
