#!/usr/bin/env python3
"""Unlock parity auditor for the clean-room GPU core.

Enforces, over ``src/nvidia/src/`` (plus the anti-pattern scan over
``kernel-wddm/src/``):

- Required unlock constants: ``SYSTEM_FEATURES_UNLOCKED_MASK``,
  ``NVENC_SESSIONS_UNLIMITED``, ``P2P_CAPS_UNLOCKED_MASK`` present in
  executable Rust code.
- Required modules present: ``ada_tensor_unlock``, ``pre_gsp``
  (file or directory module), ``ga10x_gsp``, ``gsp_split_turing``,
  ``fsp``.
- Required unlock unit tests present:
  ``nvenc_allows_unlimited_concurrent_sessions_beyond_geforce_cap``,
  ``ada_tensor_unlock_writes_when_plm_open_and_respects_lock``,
  ``wave6_rm_controls_for_gb202_and_gv100_preserve_unlocks``.
- Zero reintroduced artificial-lock anti-pattern identifiers
  (``bIsGeForce``, ``bIsQuadro``, ``bIsTesla``,
  ``grid_license_throttle``, ``nvenc_consumer_cap``,
  ``cpuid_hypervisor_block``) in executable Rust code under
  ``src/nvidia/src/`` and ``kernel-wddm/src/``. Line/doc/block
  comments and string literals are stripped first, so documentation
  mentioning stock restriction names never false-positives.

Usage:
    python3 tools/audit_unlock_parity.py [--root <dir>] [--json] [--markdown]

``--markdown`` prints the Markdown audit report to stdout. Exit 0 on
pass, 1 on violations. Standard library only. Evidence: ``[A]``
static audit.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional

REPO_ROOT = Path(__file__).resolve().parent.parent
NVIDIA_SRC = Path("src/nvidia/src")
KERNEL_SRC = Path("kernel-wddm/src")

sys.path.insert(0, str(Path(__file__).resolve().parent))
from refactor2_logical_sources import is_r2_portion, read_text_for  # noqa: E402
from source_pin_registry import load_registry  # noqa: E402

REQUIRED_CONSTANTS = [
    "SYSTEM_FEATURES_UNLOCKED_MASK",
    "NVENC_SESSIONS_UNLIMITED",
    "P2P_CAPS_UNLOCKED_MASK",
]
REQUIRED_MODULES = [
    "ada_tensor_unlock",
    "pre_gsp",
    "ga10x_gsp",
    "gsp_split_turing",
    "fsp",
]
REQUIRED_TESTS = [
    "nvenc_allows_unlimited_concurrent_sessions_beyond_geforce_cap",
    "ada_tensor_unlock_writes_when_plm_open_and_respects_lock",
    "wave6_rm_controls_for_gb202_and_gv100_preserve_unlocks",
]
ANTI_PATTERNS = [
    "bIsGeForce",
    "bIsQuadro",
    "bIsTesla",
    "grid_license_throttle",
    "nvenc_consumer_cap",
    "cpuid_hypervisor_block",
]
CHAR_LITERAL_RE = re.compile(r"'(?:\\.|[^'\\])'")


def strip_comments_and_strings(text: str) -> str:
    """Blank Rust comments and string/char literals, preserving newlines.

    Handles `//` line comments, nested `/* */` block comments,
    `"..."` strings with escapes, raw strings `r#"..."#`, and
    char literals `b'x'` / `'x'` (lifetimes like `'a` are untouched
    because they never form a closed char literal).
    """
    out = list(text)
    i = 0
    n = len(text)

    def blank(start: int, end: int) -> None:
        for j in range(start, min(end, n)):
            if out[j] != "\n":
                out[j] = " "

    while i < n:
        if text.startswith("//", i):
            end = text.find("\n", i)
            end = n if end == -1 else end
            blank(i, end)
            i = end
            continue
        if text.startswith("/*", i):
            depth = 1
            j = i + 2
            while j < n and depth:
                if text.startswith("/*", j):
                    depth += 1
                    j += 2
                elif text.startswith("*/", j):
                    depth -= 1
                    j += 2
                else:
                    j += 1
            blank(i, j)
            i = j
            continue
        if text[i] == "r" and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")):
            j = i + 1
            hashes = 0
            while j < n and text[j] == "#":
                hashes += 1
                j += 1
            if j < n and text[j] == '"':
                terminator = '"' + "#" * hashes
                end = text.find(terminator, j + 1)
                end = n if end == -1 else end + len(terminator)
                blank(i, end)
                i = end
                continue
        if text[i] == '"':
            j = i + 1
            while j < n:
                if text[j] == "\\":
                    j += 2
                    continue
                if text[j] == '"':
                    j += 1
                    break
                j += 1
            blank(i, j)
            i = j
            continue
        if text[i] == "'":
            match = CHAR_LITERAL_RE.match(text, i)
            if match:
                blank(i, match.end())
                i = match.end()
                continue
        i += 1
    return "".join(out)


def _read_tree(root: Path, subdir: Path) -> Dict[str, str]:
    base = Path(root) / subdir
    texts: Dict[str, str] = {}
    if base.is_dir():
        registry = load_registry(root)
        for path in sorted(base.rglob("*.rs")):
            rel = path.relative_to(Path(root)).as_posix()
            if is_r2_portion(registry, rel):
                continue
            texts[rel] = read_text_for(
                registry, root, path,
                encoding="utf-8-sig", errors="replace",
            )
    return texts


def _stripped(texts: Dict[str, str]) -> Dict[str, str]:
    return {name: strip_comments_and_strings(text) for name, text in texts.items()}


def _find_token_locations(code_texts: Dict[str, str], token: str) -> List[str]:
    pattern = re.compile(rf"\b{re.escape(token)}\b")
    locations: List[str] = []
    for name in sorted(code_texts):
        for lineno, line in enumerate(code_texts[name].splitlines(), start=1):
            if pattern.search(line):
                locations.append(f"{name}:{lineno}")
    return locations


def _module_present(root: Path, module: str) -> Optional[str]:
    candidates = [
        Path(NVIDIA_SRC) / "gpu" / f"{module}.rs",
        Path(NVIDIA_SRC) / "gpu" / module / "mod.rs",
        Path(NVIDIA_SRC) / f"{module}.rs",
        Path(NVIDIA_SRC) / module / "mod.rs",
    ]
    for rel in candidates:
        if (Path(root) / rel).is_file():
            return rel.as_posix()
    # Fall back to a `mod <name>;` declaration in gpu.rs / lib.rs.
    for rel in (Path(NVIDIA_SRC) / "gpu.rs", Path(NVIDIA_SRC) / "lib.rs"):
        path = Path(root) / rel
        if path.is_file():
            text = strip_comments_and_strings(
                path.read_text(encoding="utf-8-sig", errors="replace")
            )
            if re.search(rf"\bmod\s+{re.escape(module)}\s*;", text):
                return f"{rel.as_posix()} (mod declaration)"
    return None


def audit_unlock_parity(root: Optional[Path] = None) -> Dict[str, object]:
    """Full unlock-parity audit for a tree."""
    scan_root = Path(root) if root is not None else REPO_ROOT
    nvidia_texts = _read_tree(scan_root, NVIDIA_SRC)
    kernel_texts = _read_tree(scan_root, KERNEL_SRC)
    nvidia_code = _stripped(nvidia_texts)
    kernel_code = _stripped(kernel_texts)

    checks: List[Dict[str, object]] = []
    violations: List[str] = []

    def record(name: str, ok: bool, detail: str, **extra: object) -> None:
        entry: Dict[str, object] = {"name": name, "ok": bool(ok), "detail": detail}
        entry.update(extra)
        checks.append(entry)
        if not ok:
            violations.append(f"{name}: {detail}")

    found_constants = {
        name: _find_token_locations(nvidia_code, name) for name in REQUIRED_CONSTANTS
    }
    missing_constants = [n for n, locs in found_constants.items() if not locs]
    record(
        "required_unlock_constants", not missing_constants,
        (
            f"missing: {missing_constants}" if missing_constants
            else "SYSTEM_FEATURES_UNLOCKED_MASK, NVENC_SESSIONS_UNLIMITED, "
                 "P2P_CAPS_UNLOCKED_MASK all present in executable code"
        ),
        found=found_constants,
    )

    found_modules = {m: _module_present(scan_root, m) for m in REQUIRED_MODULES}
    missing_modules = [m for m, loc in found_modules.items() if loc is None]
    record(
        "required_unlock_modules", not missing_modules,
        (
            f"missing modules: {missing_modules}" if missing_modules
            else "ada_tensor_unlock, pre_gsp, ga10x_gsp, gsp_split_turing, fsp all present"
        ),
        found=found_modules,
    )

    found_tests = {t: _find_token_locations(nvidia_code, t) for t in REQUIRED_TESTS}
    missing_tests = [t for t, locs in found_tests.items() if not locs]
    record(
        "required_unlock_tests", not missing_tests,
        (
            f"missing tests: {missing_tests}" if missing_tests
            else "all 3 required unlock unit tests present"
        ),
        found=found_tests,
    )

    hits: List[Dict[str, object]] = []
    combined = {**kernel_code, **nvidia_code}
    for token in ANTI_PATTERNS:
        for location in _find_token_locations(combined, token):
            hits.append({"token": token, "location": location})
    record(
        "no_lock_antipatterns", not hits,
        (
            f"{len(hits)} anti-pattern hit(s): "
            + ", ".join(f"{h['token']}@{h['location']}" for h in hits[:8])
            if hits
            else "zero artificial-lock anti-patterns in executable Rust code"
        ),
        hits=hits,
    )

    return {
        "ok": not violations,
        "root": str(scan_root),
        "checks": checks,
        "violations": violations,
        "found": {
            "constants": found_constants,
            "modules": found_modules,
            "tests": found_tests,
        },
    }


def render_markdown(report: Dict[str, object]) -> str:
    lines = [
        "# Unlock Parity Audit",
        "",
        "Static audit by `tools/audit_unlock_parity.py`. Evidence tags: `[A]` "
        "static mechanical audit; `[V]` offline test verification. Not a "
        "runtime claim about unlocked behavior on live silicon.",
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
    if report["violations"]:
        lines.append("Violations:")
        lines.append("")
        for violation in report["violations"]:
            lines.append(f"- `{violation}`")
        lines.append("")
    return "\n".join(lines)


def _print_text_report(report: Dict[str, object]) -> None:
    status = "PASS" if report["ok"] else "FAIL"
    print(f"[{status}] unlock parity audit")
    for entry in report["checks"]:
        mark = "PASS" if entry["ok"] else "FAIL"
        print(f"  [{mark}] {entry['name']}: {entry['detail']}")


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Audit required unlock constants/modules/tests and zero lock anti-patterns."
    )
    parser.add_argument("--root", default=None, help="tree to scan (default: repo root)")
    parser.add_argument("--json", action="store_true", help="print JSON report")
    parser.add_argument("--markdown", action="store_true",
                        help="print the Markdown audit report to stdout")
    args = parser.parse_args(argv)

    report = audit_unlock_parity(Path(args.root) if args.root else None)
    if args.json:
        print(json.dumps(report, indent=2))
    elif args.markdown:
        print(render_markdown(report))
    else:
        _print_text_report(report)
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
