#!/usr/bin/env python3
"""Static UMD ABI & export contract auditor for `umd/nvdriver-umd`.

Checks (exit 0 only when all pass):

- ``umd/nvdriver-umd/Cargo.toml``: ``lib.name == "nvdriver_umd64"``,
  ``"cdylib"`` in ``lib.crate-type``, ``warp-delegate`` feature
  declared, ``profile.release.panic`` unwind/absent (catch_unwind guards), zero external
  dependencies (same rules as `check_zero_external_deps.py`).
- ``src/lib.rs``: ``OpenAdapter10_2`` exported with ``no_mangle``
  and ``extern "system"``.
- ``src/abi.rs``: ``D3D11DdiDeviceFuncs`` declares 150 function
  pointer slots with a ``0x4B0`` size assertion;
  ``DxgiDdiBaseFunctions`` (``0x38``; real name
  ``DxgiBaseFunctions``) and ``Dxgi1_3DdiBaseFunctions`` (``0x90``;
  real name ``Dxgi13Functions``) size assertions;
  ``D3D10DdiArgOpenAdapter`` (``0x28``), ``D3D10_2DdiAdapterFuncs``
  (``0x28``), and ``D3D10DdiArgCreateDevice`` (``0x58``) size checks.
- ``src/warp_delegate.rs``: ``LOAD_LIBRARY_SEARCH_SYSTEM32``
  (``0x0000_0800``) present and the WARP delegate loads
  ``d3d10warp.dll`` (string literal or UTF-16 char-array form).
- Zero forbidden proprietary NVIDIA DLL references anywhere under
  ``umd/nvdriver-umd/src/``.

Usage:
    python3 tools/audit_umd_abi.py [--root <dir>] [--json] [--markdown]

``--markdown`` prints the Markdown audit report to stdout. Exit 0 on
pass, 1 on violations. Standard library only. Evidence: ``[A]``
static audit.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
import tomllib
from pathlib import Path
from typing import Dict, List, Optional, Tuple

sys.path.insert(0, str(Path(__file__).resolve().parent))

from check_zero_external_deps import validate_manifest_data  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parent.parent
UMD_REL = Path("umd/nvdriver-umd")

EXPECTED_DEVICE_FUNC_SLOTS = 150
# (logical name, accepted struct names, expected size_of value)
SIZE_CHECKS = [
    ("D3D11DdiDeviceFuncs", ["D3D11DdiDeviceFuncs"], 0x4B0),
    ("DxgiDdiBaseFunctions", ["DxgiDdiBaseFunctions", "DxgiBaseFunctions"], 0x38),
    ("Dxgi1_3DdiBaseFunctions", ["Dxgi1_3DdiBaseFunctions", "Dxgi13Functions"], 0x90),
    ("D3D10DdiArgOpenAdapter", ["D3D10DdiArgOpenAdapter"], 0x28),
    ("D3D10_2DdiAdapterFuncs", ["D3D10_2DdiAdapterFuncs"], 0x28),
    ("D3D10DdiArgCreateDevice", ["D3D10DdiArgCreateDevice"], 0x58),
]
FORBIDDEN_STEMS = [
    "nvwgf2umx",
    "nvwgf2um",
    "nvldumdx",
    "nvldumd",
    "nvapi64",
    "nvapi",
    "nvcuda",
    "nvml",
    "nvoglv64",
    "nvd3dum",
]


def _entry(name: str, ok: bool, detail: str, **extra: object) -> Dict[str, object]:
    entry: Dict[str, object] = {"name": name, "ok": bool(ok), "detail": detail}
    entry.update(extra)
    return entry


def _find_struct_body(text: str, struct_name: str) -> Optional[Tuple[int, str]]:
    """(1-based decl line, body text) for `pub struct <name> { ... }`."""
    match = re.search(rf"\bpub\s+struct\s+{re.escape(struct_name)}\b", text)
    if not match:
        return None
    open_idx = text.find("{", match.end())
    if open_idx == -1:
        return None
    depth = 0
    for idx in range(open_idx, len(text)):
        if text[idx] == "{":
            depth += 1
        elif text[idx] == "}":
            depth -= 1
            if depth == 0:
                line = text[: match.start()].count("\n") + 1
                return line, text[open_idx + 1 : idx]
    return None


def count_device_func_slots(text: str) -> int:
    """`pub pfn*` fields declared in D3D11DdiDeviceFuncs."""
    found = _find_struct_body(text, "D3D11DdiDeviceFuncs")
    if not found:
        return 0
    _line, body = found
    return len(re.findall(r"^\s*pub\s+pfn[A-Za-z0-9_]*\s*:", body, re.MULTILINE))


def find_size_assertion(text: str, struct_names: List[str], expected: int) -> Optional[Dict[str, object]]:
    """First `size_of::<Name>(), 0x...` assertion matching expected size."""
    for name in struct_names:
        pattern = re.compile(
            rf"size_of::\s*<\s*{re.escape(name)}\s*>\s*\(\s*\)\s*,\s*(0x[0-9a-fA-F_]+)"
        )
        for match in pattern.finditer(text):
            value = int(match.group(1).replace("_", ""), 16)
            if value == expected:
                return {
                    "struct": name,
                    "line": text[: match.start()].count("\n") + 1,
                    "size": f"0x{value:x}",
                }
    return None


def check_open_adapter_export(text: str) -> Dict[str, object]:
    """OpenAdapter10_2 with no_mangle + extern "system" in lib.rs text."""
    lines = text.splitlines()
    for idx, line in enumerate(lines):
        if re.search(r"\bfn\s+OpenAdapter10_2\s*\(", line):
            window = "\n".join(lines[max(0, idx - 3) : idx + 1])
            return {
                "found": True,
                "line": idx + 1,
                "no_mangle": "no_mangle" in window,
                "extern_system": 'extern "system"' in window,
            }
    return {"found": False, "line": None, "no_mangle": False, "extern_system": False}


def _warp_dll_load_evidence(text: str) -> Optional[str]:
    """How d3d10warp.dll is spelled in warp_delegate.rs, if at all."""
    if '"d3d10warp.dll"' in text or "'d3d10warp.dll'" in text:
        return "string literal"
    # Character literals appear as b'd' etc. in the UTF-16 name array;
    # concatenated in file order they spell the DLL name contiguously.
    tokens = re.findall(r"(?:b'([^'\\])'|'([^'\\])')", text)
    spelled = "".join(a or b for a, b in tokens)
    if "d3d10warp.dll" in spelled.lower():
        return "utf16 char array"
    return None


def find_forbidden_references(src_texts: Dict[str, str]) -> List[Dict[str, object]]:
    hits: List[Dict[str, object]] = []
    stem_patterns = [
        (stem, re.compile(rf"(?<![A-Za-z0-9_]){re.escape(stem)}(?![A-Za-z0-9_])", re.IGNORECASE))
        for stem in FORBIDDEN_STEMS
    ]
    for source_name in sorted(src_texts):
        for lineno, line in enumerate(src_texts[source_name].splitlines(), start=1):
            for stem, pattern in stem_patterns:
                if pattern.search(line):
                    hits.append(
                        {
                            "file": source_name,
                            "line": lineno,
                            "stem": stem,
                            "expression": line.strip(),
                        }
                    )
                    break
    return hits


def audit_umd_abi(root: Optional[Path] = None) -> Dict[str, object]:
    """Full UMD ABI audit for a tree (defaults to the repo root)."""
    scan_root = Path(root) if root is not None else REPO_ROOT
    umd_dir = scan_root / UMD_REL
    checks: List[Dict[str, object]] = []
    violations: List[str] = []

    def record(entry: Dict[str, object]) -> None:
        checks.append(entry)
        if not entry["ok"]:
            violations.append(f"{entry['name']}: {entry['detail']}")

    # --- Manifest -----------------------------------------------------
    manifest_path = umd_dir / "Cargo.toml"
    manifest: Dict[str, object] = {}
    manifest_error = ""
    if not manifest_path.is_file():
        manifest_error = f"missing manifest: {manifest_path}"
    else:
        try:
            with manifest_path.open("rb") as handle:
                manifest = tomllib.load(handle)
        except (OSError, tomllib.TOMLDecodeError) as exc:
            manifest_error = f"unparseable manifest: {exc}"

    if manifest_error:
        for name in (
            "manifest_lib_name_cdylib",
            "manifest_warp_delegate_feature",
            "manifest_release_panic_unwind",
            "manifest_zero_external_deps",
        ):
            record(_entry(name, False, manifest_error))
    else:
        lib = manifest.get("lib", {}) if isinstance(manifest.get("lib"), dict) else {}
        lib_name_ok = lib.get("name") == "nvdriver_umd64"
        crate_types = lib.get("crate-type", [])
        cdylib_ok = isinstance(crate_types, list) and "cdylib" in crate_types
        record(_entry(
            "manifest_lib_name_cdylib", lib_name_ok and cdylib_ok,
            f"lib.name={lib.get('name')!r} crate-type={crate_types!r}",
            lib_name=lib.get("name"), crate_type=crate_types,
        ))
        features = manifest.get("features", {})
        warp_ok = isinstance(features, dict) and "warp-delegate" in features
        record(_entry(
            "manifest_warp_delegate_feature", warp_ok,
            f"features={sorted(features) if isinstance(features, dict) else features!r}",
        ))
        profile = manifest.get("profile", {})
        release = profile.get("release", {}) if isinstance(profile, dict) else {}
        panic = release.get("panic") if isinstance(release, dict) else None
        record(_entry(
            "manifest_release_panic_unwind", panic in (None, "unwind"),
            f"profile.release.panic={panic!r}",
        ))
        dep_errors = validate_manifest_data(
            manifest, "umd/nvdriver-umd/Cargo.toml"
        )
        record(_entry(
            "manifest_zero_external_deps", not dep_errors,
            "; ".join(dep_errors) if dep_errors else "zero external dependencies",
            errors=dep_errors,
        ))

    # --- Sources --------------------------------------------------------
    src_dir = umd_dir / "src"
    src_texts: Dict[str, str] = {}
    if src_dir.is_dir():
        for path in sorted(src_dir.rglob("*.rs")):
            rel = path.relative_to(scan_root).as_posix() if path.is_relative_to(scan_root) else str(path)
            src_texts[rel] = path.read_text(encoding="utf-8-sig", errors="replace")

    lib_text = src_texts.get("umd/nvdriver-umd/src/lib.rs", "")
    export = check_open_adapter_export(lib_text)
    record(_entry(
        "export_open_adapter10_2",
        bool(export["found"] and export["no_mangle"] and export["extern_system"]),
        f"found={export['found']} line={export['line']} "
        f"no_mangle={export['no_mangle']} extern_system={export['extern_system']}",
        **export,
    ))

    abi_text = src_texts.get("umd/nvdriver-umd/src/abi.rs", "")
    slot_count = count_device_func_slots(abi_text)
    size_results = []
    for logical_name, names, expected in SIZE_CHECKS:
        found = find_size_assertion(abi_text, names, expected)
        size_results.append(
            {
                "struct": logical_name,
                "accepted_names": names,
                "expected_size": f"0x{expected:x}",
                "assertion": found,
            }
        )
    device_funcs = size_results[0]
    record(_entry(
        "abi_device_funcs_size_and_slots",
        device_funcs["assertion"] is not None
        and slot_count == EXPECTED_DEVICE_FUNC_SLOTS,
        f"slots={slot_count} (expected {EXPECTED_DEVICE_FUNC_SLOTS}) "
        f"size_assertion={device_funcs['assertion']}",
        slot_count=slot_count,
        expected_slot_count=EXPECTED_DEVICE_FUNC_SLOTS,
        size_assertion=device_funcs["assertion"],
    ))
    dxgi_results = size_results[1:3]
    record(_entry(
        "abi_dxgi_base_sizes",
        all(r["assertion"] is not None for r in dxgi_results),
        "; ".join(
            f"{r['struct']}={r['assertion']}" for r in dxgi_results
        ),
        sizes=dxgi_results,
    ))
    arg_results = size_results[3:]
    record(_entry(
        "abi_arg_sizes",
        all(r["assertion"] is not None for r in arg_results),
        "; ".join(f"{r['struct']}={r['assertion']}" for r in arg_results),
        sizes=arg_results,
    ))

    warp_text = src_texts.get("umd/nvdriver-umd/src/warp_delegate.rs", "")
    search_match = re.search(
        r"LOAD_LIBRARY_SEARCH_SYSTEM32[^=;\n]*=\s*(0x[0-9a-fA-F_]+)", warp_text
    )
    search_ok = bool(
        search_match
        and int(search_match.group(1).replace("_", ""), 16) == 0x0800
    )
    warp_load = _warp_dll_load_evidence(warp_text)
    record(_entry(
        "warp_delegate_system32_load",
        search_ok and warp_load is not None,
        f"LOAD_LIBRARY_SEARCH_SYSTEM32=0x800:{search_ok} d3d10warp_load={warp_load!r}",
        load_library_search_system32=search_ok,
        d3d10warp_load=warp_load,
    ))

    forbidden_hits = find_forbidden_references(src_texts)
    record(_entry(
        "no_forbidden_nvidia_refs", not forbidden_hits,
        (
            f"{len(forbidden_hits)} forbidden reference(s): "
            + ", ".join(
                f"{h['file']}:{h['line']} ({h['stem']})" for h in forbidden_hits[:5]
            )
            if forbidden_hits
            else "zero forbidden proprietary NVIDIA references in umd src"
        ),
        hits=forbidden_hits,
    ))

    return {
        "ok": not violations,
        "root": str(scan_root),
        "checks": checks,
        "violations": violations,
        "device_func_slots": slot_count,
    }


def render_markdown(report: Dict[str, object]) -> str:
    lines = [
        "# UMD ABI Audit",
        "",
        "Static audit by `tools/audit_umd_abi.py`. Evidence tags: `[A]` static "
        "mechanical audit; `[V]` offline test verification. Not a runtime "
        "claim about `nvdriver_umd64.dll` behavior on a live adapter.",
        "",
        f"Result: **{'PASS' if report['ok'] else 'FAIL'}**",
        "",
        "| Check | Status | Detail |",
        "|---|---|---|",
    ]
    for entry in report["checks"]:
        status = "PASS" if entry["ok"] else "FAIL"
        detail = str(entry["detail"]).replace("|", "\\|")
        lines.append(f"| `{entry['name']}` | {status} | {detail} |")
    lines.append("")
    lines.append(f"- D3D11DdiDeviceFuncs slots: {report['device_func_slots']}")
    if report["violations"]:
        lines.append("")
        lines.append("Violations:")
        lines.append("")
        for violation in report["violations"]:
            lines.append(f"- `{violation}`")
    lines.append("")
    return "\n".join(lines)


def _print_text_report(report: Dict[str, object]) -> None:
    status = "PASS" if report["ok"] else "FAIL"
    print(f"[{status}] UMD ABI audit (device func slots: {report['device_func_slots']})")
    for entry in report["checks"]:
        mark = "PASS" if entry["ok"] else "FAIL"
        print(f"  [{mark}] {entry['name']}: {entry['detail']}")


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Audit the nvdriver-umd ABI/export contract statically."
    )
    parser.add_argument("--root", default=None, help="tree to scan (default: repo root)")
    parser.add_argument("--json", action="store_true", help="print JSON report")
    parser.add_argument("--markdown", action="store_true",
                        help="print the Markdown audit report to stdout")
    args = parser.parse_args(argv)

    report = audit_umd_abi(Path(args.root) if args.root else None)
    if args.json:
        print(json.dumps(report, indent=2))
    elif args.markdown:
        print(render_markdown(report))
    else:
        _print_text_report(report)
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
