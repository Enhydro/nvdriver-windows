#!/usr/bin/env python3
"""Provenance and PowerShell host-safety validator.

Validates, stdlib-only:

- ``abi/hardware/provenance.json`` and ``abi/wddm/provenance.json``
  parse as JSON, carry ``schema_version == 1``, expose their
  expected required keys (``reference_drivers`` / ``kmd`` /
  ``umd_cuda``), contain only valid 64-hex SHA-256 strings wherever
  a ``sha256`` key appears, and agree on the 621.47
  ``nvlddmkm.sys`` SHA-256 across both files.
- Host safety: none of ``tools/package_driver.ps1``,
  ``tools/build_cpl.ps1``, ``tools/build_sys.ps1``,
  ``tools/replay_parity_suite.ps1``, or ``tools/validate_all.ps1``
  invoke forbidden host-mutating commands (``bcdedit``,
  ``Restart-Computer``, ``Stop-Computer``, ``shutdown``,
  ``pnputil /add-driver``, ``pnputil /delete-driver``) outside
  comments and string literals.
- Wiring: ``tools/package_driver.ps1`` exposes ``-IncludeCpl`` and
  ``tools/replay_parity_suite.ps1`` references
  ``diff_parity_capture.py``.

Usage:
    python3 tools/check_provenance_and_scripts.py [--json]

Exit 0 iff every check passes, 1 otherwise. No network, no git.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional, Tuple

REPO_ROOT = Path(__file__).resolve().parent.parent
HARDWARE_PROVENANCE = Path("abi/hardware/provenance.json")
WDDM_PROVENANCE = Path("abi/wddm/provenance.json")

SCANNED_SCRIPTS = [
    "tools/package_driver.ps1",
    "tools/build_cpl.ps1",
    "tools/build_sys.ps1",
    "tools/replay_parity_suite.ps1",
    "tools/validate_all.ps1",
]

SHA256_RE = re.compile(r"^[0-9a-fA-F]{64}$")
FORBIDDEN_PATTERNS = {
    "bcdedit": re.compile(r"\bbcdedit\b", re.IGNORECASE),
    "Restart-Computer": re.compile(r"\bRestart-Computer\b", re.IGNORECASE),
    "Stop-Computer": re.compile(r"\bStop-Computer\b", re.IGNORECASE),
    "shutdown": re.compile(r"\bshutdown\b", re.IGNORECASE),
    "pnputil /add-driver": re.compile(r"\bpnputil(?:\.exe)?\s+/add-driver\b", re.IGNORECASE),
    "pnputil /delete-driver": re.compile(r"\bpnputil(?:\.exe)?\s+/delete-driver\b", re.IGNORECASE),
}
INCLUDE_CPL_RE = re.compile(r"\$IncludeCpl\b")


# ---------------------------------------------------------------------------
# Provenance validation
# ---------------------------------------------------------------------------

def collect_sha256_values(node: object, path: str = "$") -> List[Tuple[str, object]]:
    """Every (json-path, value) found under a `sha256` key."""
    found: List[Tuple[str, object]] = []
    if isinstance(node, dict):
        for key, value in node.items():
            child = f"{path}.{key}"
            if key == "sha256":
                found.append((child, value))
            found.extend(collect_sha256_values(value, child))
    elif isinstance(node, list):
        for idx, item in enumerate(node):
            found.extend(collect_sha256_values(item, f"{path}[{idx}]"))
    return found


def extract_hardware_62147_sha256(data: object) -> Optional[str]:
    """621.47 nvlddmkm.sys SHA-256 from the hardware provenance shape."""
    if not isinstance(data, dict):
        return None
    drivers = data.get("reference_drivers")
    if not isinstance(drivers, list):
        return None
    for driver in drivers:
        if not isinstance(driver, dict) or driver.get("version") != "621.47":
            continue
        artifacts = driver.get("artifacts")
        if isinstance(artifacts, dict):
            artifact = artifacts.get("nvlddmkm.sys")
            if isinstance(artifact, dict) and isinstance(artifact.get("sha256"), str):
                return artifact["sha256"]
    return None


def extract_wddm_62147_sha256(data: object) -> Optional[str]:
    """621.47 SHA-256 from the WDDM provenance shape (`kmd`)."""
    if not isinstance(data, dict):
        return None
    kmd = data.get("kmd")
    if not isinstance(kmd, dict) or kmd.get("version") != "621.47":
        return None
    value = kmd.get("sha256")
    return value if isinstance(value, str) else None


def validate_provenance_data(data: object, kind: str) -> List[str]:
    """Structural errors for one parsed provenance document."""
    errors: List[str] = []
    if not isinstance(data, dict):
        return [f"{kind} provenance is not a JSON object"]
    if data.get("schema_version") != 1:
        errors.append(f"{kind} provenance schema_version != 1 (got {data.get('schema_version')!r})")
    if kind == "hardware":
        drivers = data.get("reference_drivers")
        if not isinstance(drivers, list) or not drivers:
            errors.append("hardware provenance missing non-empty 'reference_drivers' list")
    elif kind == "wddm":
        for key in ("kmd", "umd_cuda"):
            if not isinstance(data.get(key), dict):
                errors.append(f"wddm provenance missing '{key}' object")
    else:
        errors.append(f"unknown provenance kind: {kind!r}")
    for json_path, value in collect_sha256_values(data):
        if not isinstance(value, str) or not SHA256_RE.match(value):
            errors.append(f"invalid SHA-256 at {json_path}: {value!r} (expected 64 hex chars)")
    return errors


def validate_provenance_pair(hardware_data: object, wddm_data: object) -> List[str]:
    """All provenance errors for a hardware+WDDM pair, incl. consistency."""
    errors = validate_provenance_data(hardware_data, "hardware")
    errors.extend(validate_provenance_data(wddm_data, "wddm"))
    hw_sha = extract_hardware_62147_sha256(hardware_data)
    wddm_sha = extract_wddm_62147_sha256(wddm_data)
    if hw_sha is None:
        errors.append("hardware provenance has no 621.47 nvlddmkm.sys sha256")
    if wddm_sha is None:
        errors.append("wddm provenance has no 621.47 kmd sha256")
    if hw_sha is not None and wddm_sha is not None and hw_sha.lower() != wddm_sha.lower():
        errors.append(
            f"621.47 SHA-256 mismatch: hardware={hw_sha} wddm={wddm_sha}"
        )
    return errors


def load_json_file(path: Path) -> Tuple[object, str]:
    if not path.is_file():
        return None, f"missing file: {path}"
    try:
        return json.loads(path.read_text(encoding="utf-8-sig", errors="replace")), ""
    except (json.JSONDecodeError, ValueError) as exc:
        return None, f"unparseable JSON in {path}: {exc}"


# ---------------------------------------------------------------------------
# PowerShell host-safety scan
# ---------------------------------------------------------------------------

def strip_powershell_comments_and_strings(text: str) -> str:
    """Blank out `#` line comments, `<# #>` block comments, and string
    literals, preserving newlines (and therefore line numbers)."""
    out = list(text)
    i = 0
    n = len(text)

    def blank(start: int, end: int) -> None:
        for j in range(start, min(end, n)):
            if out[j] != "\n":
                out[j] = " "

    while i < n:
        if text.startswith("<#", i):
            end = text.find("#>", i + 2)
            end = n if end == -1 else end + 2
            blank(i, end)
            i = end
            continue
        if text.startswith("@\"", i) or text.startswith("@'", i):
            quote = text[i + 1]
            terminator = quote + "@"
            end = text.find("\n" + terminator, i + 2)
            end = n if end == -1 else end + 1 + len(terminator)
            blank(i, end)
            i = end
            continue
        ch = text[i]
        if ch == "#":
            end = text.find("\n", i)
            end = n if end == -1 else end
            blank(i, end)
            i = end
            continue
        if ch in ("\"", "'"):
            j = i + 1
            while j < n:
                if ch == '"' and text[j] == "`":
                    j += 2
                    continue
                if ch == "'" and text[j] == "'":
                    j += 2
                    continue
                if text[j] == ch:
                    j += 1
                    break
                j += 1
            blank(i, j)
            i = j
            continue
        i += 1
    return "".join(out)


def scan_powershell_safety(text: str, source_name: str = "<script>") -> List[str]:
    """Forbidden host-mutating command hits in executable code lines."""
    code = strip_powershell_comments_and_strings(text)
    errors: List[str] = []
    for lineno, line in enumerate(code.splitlines(), start=1):
        for label, pattern in FORBIDDEN_PATTERNS.items():
            if pattern.search(line):
                errors.append(
                    f"{source_name}:{lineno}: forbidden host-mutating command "
                    f"'{label}' in executable code"
                )
    return errors


# ---------------------------------------------------------------------------
# Whole-repo validation
# ---------------------------------------------------------------------------

def _entry(name: str, ok: bool, detail: str, **extra: object) -> Dict[str, object]:
    entry: Dict[str, object] = {"name": name, "ok": bool(ok), "detail": detail}
    entry.update(extra)
    return entry


def validate_repo(root: Optional[Path] = None) -> Dict[str, object]:
    repo = Path(root) if root is not None else REPO_ROOT
    checks: List[Dict[str, object]] = []
    errors: List[str] = []

    hw_path = repo / HARDWARE_PROVENANCE
    wddm_path = repo / WDDM_PROVENANCE
    hw_data, hw_err = load_json_file(hw_path)
    wddm_data, wddm_err = load_json_file(wddm_path)

    for name, kind, data, err in (
        ("provenance_hardware", "hardware", hw_data, hw_err),
        ("provenance_wddm", "wddm", wddm_data, wddm_err),
    ):
        file_errors = [err] if err else validate_provenance_data(data, kind)
        checks.append(_entry(
            name, not file_errors,
            "; ".join(file_errors) if file_errors else f"{kind} provenance valid (schema_version=1, required keys, SHA-256 format)",
            errors=file_errors,
        ))
        errors.extend(f"{name}: {e}" for e in file_errors)

    if not hw_err and not wddm_err:
        pair_errors = validate_provenance_pair(hw_data, wddm_data)
        # Structural errors already reported per-file above; the pair
        # check contributes the 621.47 extraction/consistency errors.
        consistency = [
            e for e in pair_errors
            if "621.47" in e
        ]
    else:
        consistency = ["621.47 SHA-256 consistency not checkable (unparseable provenance)"]
    checks.append(_entry(
        "provenance_62147_sha256_consistency", not consistency,
        "; ".join(consistency) if consistency else "621.47 SHA-256 consistent across both provenance files",
        errors=consistency,
        sha256_62147=extract_hardware_62147_sha256(hw_data) if not hw_err else None,
    ))
    errors.extend(f"provenance_62147_sha256_consistency: {e}" for e in consistency)

    script_errors: Dict[str, List[str]] = {}
    script_texts: Dict[str, str] = {}
    for rel in SCANNED_SCRIPTS:
        path = repo / rel
        if not path.is_file():
            script_errors[rel] = [f"missing script: {rel}"]
            script_texts[rel] = ""
            continue
        text = path.read_text(encoding="utf-8-sig", errors="replace")
        script_texts[rel] = text
        script_errors[rel] = scan_powershell_safety(text, source_name=rel)
    all_script_errors = [e for rel in SCANNED_SCRIPTS for e in script_errors[rel]]
    checks.append(_entry(
        "powershell_host_safety", not all_script_errors,
        (
            f"{len(all_script_errors)} forbidden invocation(s): {all_script_errors[:5]}"
            if all_script_errors
            else "no forbidden host-mutating commands in executable code of scanned scripts"
        ),
        errors=all_script_errors,
        per_script=script_errors,
    ))
    errors.extend(f"powershell_host_safety: {e}" for e in all_script_errors)

    include_cpl_ok = bool(INCLUDE_CPL_RE.search(script_texts.get("tools/package_driver.ps1", "")))
    checks.append(_entry(
        "package_driver_include_cpl", include_cpl_ok,
        "tools/package_driver.ps1 exposes -IncludeCpl" if include_cpl_ok
        else "tools/package_driver.ps1 does not reference $IncludeCpl",
    ))
    if not include_cpl_ok:
        errors.append("package_driver_include_cpl: tools/package_driver.ps1 does not reference $IncludeCpl")

    replay_ok = "diff_parity_capture.py" in script_texts.get("tools/replay_parity_suite.ps1", "")
    checks.append(_entry(
        "replay_suite_diff_reference", replay_ok,
        "tools/replay_parity_suite.ps1 references diff_parity_capture.py" if replay_ok
        else "tools/replay_parity_suite.ps1 does not reference diff_parity_capture.py",
    ))
    if not replay_ok:
        errors.append("replay_suite_diff_reference: tools/replay_parity_suite.ps1 does not reference diff_parity_capture.py")

    return {"ok": not errors, "checks": checks, "errors": errors}


def _print_text_report(report: Dict[str, object]) -> None:
    print("Provenance and script safety")
    for entry in report["checks"]:
        status = "PASS" if entry["ok"] else "FAIL"
        print(f"[{status}] {entry['name']}: {entry['detail']}")
    verdict = "PASSED" if report["ok"] else "FAILED"
    print(f"Provenance/script validation {verdict} ({len(report['errors'])} error(s))")


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Validate ABI provenance JSONs and PowerShell host safety."
    )
    parser.add_argument("--json", action="store_true", help="print JSON report")
    parser.add_argument("--root", default=None, help="repo root override")
    args = parser.parse_args(argv)

    report = validate_repo(Path(args.root) if args.root else None)
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        _print_text_report(report)
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
