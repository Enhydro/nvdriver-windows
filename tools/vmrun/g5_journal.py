#!/usr/bin/env python3
"""Host-side mirror of the gate-5 write-ahead journal decoder.

Offline only: decodes copied-out artifacts (a klog ring dump with
``G5Rb``/``G5Jnl``/``G5Fail`` text records and/or the binary
``nvwin_g5_journal.bin`` dump) so a gate-5 hang bisects from the
captured files alone, without building the Rust tools. This mirrors
``src/nvidia/src/gpu/display/gate5_journal.rs`` (16-byte entry
layout, journal step-id space v2: forward 0..13, undo 16..31) and
``vm_evidence.rs:update_gate5`` (text fold) exactly; golden vectors
in ``tests/parity/test_vmrun_g5_journal.py`` are shared with the
Rust unit tests.

Usage:
    python3 tools/vmrun/g5_journal.py --klog nvwin_klog.txt \
        --journal nvwin_g5_journal.bin [--json]

Exit 0 when analysis completes; 2 on unreadable input.
Standard library only.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path
from typing import Dict, List, Optional

JOURNAL_CAP = 64
ENTRY_BYTES = 16
OFF_SEQ = 0
OFF_STEP_ID = 4
OFF_STATUS = 6
OFF_RESERVED = 7
OFF_ELAPSED_MS = 8
OFF_DETAIL = 12

STATUS_NAMES = [
    "Intent", "Ok", "Failed", "SkippedBudget", "SkippedDependency",
    "Held", "SealedClean", "SealedLeaked", "SealedHeld",
]
STATUS_CODES = {name: code for code, name in enumerate(STATUS_NAMES)}
G5_TEXT_TAGS = ("G5Rb", "G5Jnl", "G5Fail")


def step_id_valid(step_id: int) -> bool:
    return step_id <= 13 or 16 <= step_id <= 31


def encode_entry(seq: int, step_id: int, status: str, elapsed_ms: int,
                 detail: int) -> bytes:
    """Encode one 16-byte entry (mirror of `encode_entry`)."""
    out = bytearray(ENTRY_BYTES)
    out[OFF_SEQ:OFF_SEQ + 4] = (seq & 0xFFFFFFFF).to_bytes(4, "little")
    out[OFF_STEP_ID:OFF_STEP_ID + 2] = (step_id & 0xFFFF).to_bytes(2, "little")
    out[OFF_STATUS] = STATUS_CODES[status]
    out[OFF_RESERVED] = 0
    out[OFF_ELAPSED_MS:OFF_ELAPSED_MS + 4] = (
        elapsed_ms & 0xFFFFFFFF).to_bytes(4, "little")
    out[OFF_DETAIL:OFF_DETAIL + 4] = (detail & 0xFFFFFFFF).to_bytes(4, "little")
    return bytes(out)


def decode_entry(chunk: bytes) -> Optional[Dict[str, object]]:
    """Decode one entry; None when malformed (reserved/status/step)."""
    if len(chunk) < ENTRY_BYTES:
        return None
    if chunk[OFF_RESERVED] != 0:
        return None
    code = chunk[OFF_STATUS]
    if code >= len(STATUS_NAMES):
        return None
    step_id = int.from_bytes(chunk[OFF_STEP_ID:OFF_STEP_ID + 2], "little")
    if not step_id_valid(step_id):
        return None
    return {
        "seq": int.from_bytes(chunk[OFF_SEQ:OFF_SEQ + 4], "little"),
        "step_id": step_id,
        "status": STATUS_NAMES[code],
        "status_code": code,
        "elapsed_ms": int.from_bytes(
            chunk[OFF_ELAPSED_MS:OFF_ELAPSED_MS + 4], "little"),
        "detail": int.from_bytes(chunk[OFF_DETAIL:OFF_DETAIL + 4], "little"),
    }


def _last_unclosed(entries: List[Dict[str, object]]) -> Optional[Dict[str, object]]:
    for i in range(len(entries) - 1, -1, -1):
        entry = entries[i]
        if entry["status"] != "Intent":
            continue
        closed = any(
            later["step_id"] == entry["step_id"]
            and later["status"] != "Intent"
            for later in entries[i + 1:]
        )
        if not closed:
            return entry
    return None


def decode_journal(data: bytes) -> Dict[str, object]:
    """Decode an encoded journal dump (mirror of `decode_journal`).

    Malformed entries and entries after a seal count as malformed
    and are dropped; a trailing partial entry counts once in
    ``truncated_bytes``; seq discontinuities count in ``seq_gaps``
    without dropping entries.
    """
    entries: List[Dict[str, object]] = []
    valid = 0
    malformed = 0
    gaps = 0
    sealed: Optional[str] = None
    prev_seq: Optional[int] = None
    for off in range(0, len(data) - ENTRY_BYTES + 1, ENTRY_BYTES):
        entry = decode_entry(data[off:off + ENTRY_BYTES])
        if entry is None:
            malformed += 1
            continue
        if sealed is not None:
            malformed += 1
            continue
        if prev_seq is not None and entry["seq"] != (prev_seq + 1) & 0xFFFFFFFF:
            gaps += 1
        prev_seq = int(entry["seq"])  # type: ignore[arg-type]
        valid += 1
        if str(entry["status"]).startswith("Sealed"):
            sealed = str(entry["status"])
        if len(entries) < JOURNAL_CAP:
            entries.append(entry)
    unclosed = _last_unclosed(entries)
    return {
        "entries": entries,
        "entries_len": len(entries),
        "valid_entries": valid,
        "malformed_entries": malformed,
        "truncated_bytes": len(data) % ENTRY_BYTES,
        "seq_gaps": gaps,
        "sealed": sealed,
        "last_entry": entries[-1] if entries else None,
        "last_unclosed": unclosed,
        "hung_step_id": unclosed["step_id"] if unclosed else None,
    }


def _parse_rust_u64(token: bytes) -> Optional[int]:
    """vm_evidence::parse_hex mirror: 0x hex else decimal, checked u64."""
    digits = token
    if token[:2] in (b"0x", b"0X"):
        digits = token[2:]
        if not digits:
            return None
        value = 0
        for byte in digits:
            if 48 <= byte <= 57:
                digit = byte - 48
            elif 97 <= byte <= 102:
                digit = byte - 97 + 10
            elif 65 <= byte <= 70:
                digit = byte - 65 + 10
            else:
                return None
            value = value * 16 + digit
            if value > 0xFFFFFFFFFFFFFFFF:
                return None
        return value
    if not token:
        return None
    value = 0
    for byte in token:
        if not 48 <= byte <= 57:
            return None
        value = value * 10 + (byte - 48)
        if value > 0xFFFFFFFFFFFFFFFF:
            return None
    return value


def _field_u32(token: bytes) -> Optional[int]:
    value = _parse_rust_u64(token)
    if value is None or value > 0xFFFFFFFF:
        return None
    return value


def parse_g5_text(text: str) -> Dict[str, object]:
    """Fold G5 text records (mirror of `vm_evidence::update_gate5`).

    Packing: ``a = step_id | status_code << 16``, ``b = elapsed_ms``.
    An intent (status 0) opens ``unclosed_step_id``; the matching
    step's outcome closes it.
    """
    out: Dict[str, object] = {
        "records": 0,
        "failures": 0,
        "last_step_id": None,
        "last_status": None,
        "last_elapsed_ms": None,
        "sealed_status": None,
        "unclosed_step_id": None,
    }
    for raw_line in text.split("\n"):
        line = raw_line[:-1] if raw_line.endswith("\r") else raw_line
        parts = [p for p in line.replace("\t", " ").split(" ") if p]
        if not parts:
            continue
        tag = parts[0]
        if tag not in G5_TEXT_TAGS:
            continue
        if len(tag) > 16 or not tag.encode().isalnum():
            continue
        fields: Dict[str, Optional[int]] = {}
        for part in parts[1:]:
            if "=" not in part:
                continue
            key, value = part.split("=", 1)
            if key in ("a", "b", "c", "d"):
                fields[key] = _field_u32(value.encode())
        out["records"] = int(out["records"]) + 1  # type: ignore[arg-type]
        if tag == "G5Fail":
            out["failures"] = int(out["failures"]) + 1  # type: ignore[arg-type]
        a = fields.get("a")
        if a is None:
            continue
        step_id = a & 0xFFFF
        status = (a >> 16) & 0xFFFF
        out["last_step_id"] = step_id
        out["last_status"] = status
        out["last_elapsed_ms"] = fields.get("b")
        if status == 0:
            out["unclosed_step_id"] = step_id
        else:
            if out["unclosed_step_id"] == step_id:
                out["unclosed_step_id"] = None
            if 6 <= status <= 8:
                out["sealed_status"] = STATUS_NAMES[status]
    return out


def summarize(klog_text: str,
              journal_bytes: Optional[bytes] = None) -> Dict[str, object]:
    """Combined bisect summary: binary dump wins, text is fallback."""
    text_summary = parse_g5_text(klog_text)
    binary: Optional[Dict[str, object]] = None
    if journal_bytes is not None:
        decoded = decode_journal(journal_bytes)
        binary = {
            "valid_entries": decoded["valid_entries"],
            "malformed_entries": decoded["malformed_entries"],
            "truncated_bytes": decoded["truncated_bytes"],
            "seq_gaps": decoded["seq_gaps"],
            "sealed": decoded["sealed"],
            "hung_step_id": decoded["hung_step_id"],
            "last_entry": decoded["last_entry"],
        }
    hung: Optional[int] = None
    source: Optional[str] = None
    sealed_status: Optional[str] = text_summary["sealed_status"]  # type: ignore[assignment]
    if binary is not None:
        hung = binary["hung_step_id"]  # type: ignore[assignment]
        if hung is not None:
            source = "binary"
        if binary["sealed"] is not None:
            sealed_status = str(binary["sealed"])
    if hung is None and text_summary["unclosed_step_id"] is not None:
        hung = int(text_summary["unclosed_step_id"])  # type: ignore[arg-type]
        source = "text"
    return {
        "text": text_summary,
        "binary": binary,
        "hung_step_id": hung,
        "hung_source": source,
        "sealed_status": sealed_status,
    }


def _read_text(path_str: str) -> str:
    return Path(path_str).read_text(encoding="utf-8-sig", errors="replace")


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Offline gate-5 journal bisect (text ring + binary dump).")
    parser.add_argument("--klog", default=None,
                        help="klog dump path (default: stdin)")
    parser.add_argument("--journal", default=None,
                        help="nvwin_g5_journal.bin dump path")
    parser.add_argument("--json", action="store_true",
                        help="print JSON summary")
    args = parser.parse_args(argv)
    try:
        if args.klog:
            klog_text = _read_text(args.klog)
        else:
            klog_text = sys.stdin.buffer.read().decode(
                "utf-8", errors="replace")
        journal_bytes = (Path(args.journal).read_bytes()
                         if args.journal else None)
    except OSError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2
    summary = summarize(klog_text, journal_bytes)
    if args.json:
        print(json.dumps(summary, indent=2))
    else:
        text_s = summary["text"]  # type: ignore[assignment]
        print(f"G5 text records: {text_s['records']} "
              f"(failures {text_s['failures']})")
        print(f"Hung step: {summary['hung_step_id']} "
              f"(source: {summary['hung_source']})")
        print(f"Sealed status: {summary['sealed_status']}")
        print(f"Binary journal present: {summary['binary'] is not None}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
