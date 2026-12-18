#!/usr/bin/env python3
"""Pure-model-to-KMD wiring coverage auditor (stdlib only, read-only).

The OS-agnostic hardware core (``src/nvidia``, crate ``nv_win_core``)
holds the pure decision models (VidPn, present/flip, DP link training,
VidMm/GMMU, submission, channel allocation, EDID, ...). This auditor
checks, for each model module, whether the Windows WDDM miniport
(``kernel-wddm/src/``) actually consumes it, so unwired models stay
visible instead of silently drifting from the kernel surface.

Model discovery:

- a fixed named list (``NAMED_MODELS``) of the audited pure models;
- plus auto-discovery of every ``*_model.rs`` file under
  ``src/nvidia/src/`` (excluding ``tests.rs`` companions).

A model's module path is derived from its file path relative to
``src/nvidia/src/`` (e.g. ``gpu/display/vidpn_model.rs`` ->
``gpu::display::vidpn_model``; a ``mod.rs`` contributes its parent
directory name).

Reference detection in ``kernel-wddm/src/**/*.rs`` (outside
``#[cfg(test)]`` code, ``//``/``/* */`` comments and string literals):

- path references: the module name as a ``::`` path component
  (``nv_win_core::gpu::display::vidpn_model::decide``,
  ``display::vidpn_model::decide``, ``vidpn_model::decide``);
- imported symbols: ``use ...::<model>::Item;``,
  ``use ...::<model>::{ItemA, ItemB};`` and ``use ...::<model> as x;``
  (or ``self as x``) — later word-boundary uses of the item/alias count
  as references to that symbol;
- glob imports (``use ...::<model>::*;``) count as a reference whose
  surface cannot be attributed to specific symbols.

Classification per model:

- ``UNWIRED`` — zero references in ``kernel-wddm/src/``;
- ``PARTIAL`` — referenced, but only imported (never called), or the
  referenced symbols cover less than half of the model's public
  surface (``pub fn/struct/enum/const/type/trait`` items in its
  canonical file), or every call site sits behind a non-test
  ``#[cfg(...)]`` gate;
- ``WIRED`` — at least one non-test call/reference site outside a
  ``#[cfg(...)]`` gate covering at least half of the public surface.

Limitations (by design): usage through a parent-module glob import or
a re-export chain in ``src/nvidia`` is not resolved; symbol coverage
counts only the canonical model file, not submodule files such as
``evo_bringup/wire.rs``.

Usage:
    python3 tools/audit_model_wiring.py [--root <dir>] [--json]
        [--markdown <path>] [--strict]

``--json`` prints ``{ok, root, totals, missing_named, models: [...]}``
with each model carrying ``name``, ``path`` (module path), ``file``,
``status``, ``surface``, ``referenced_symbols``, ``coverage``,
``call_sites`` and ``sites`` (``{file, line, kind, symbol, gated,
text}``; ``file`` is repo-relative, e.g.
``kernel-wddm/src/dxgk.rs``). ``--markdown <path>`` also writes the
Markdown report (repo-relative or absolute path) that backs
``docs/MODEL_WIRING_AUDIT.md``. Output is deterministic. Exit 0
always, except ``--strict`` exits 1 when any model is not ``WIRED``.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path
from typing import Dict, List, Optional, Set, Tuple

sys.path.insert(0, str(Path(__file__).resolve().parent))

from source_pin_registry import load_registry  # noqa: E402
from refactor2_logical_sources import is_r2_portion, read_text_for  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parent.parent

CORE_SRC = Path("src/nvidia/src")
KMD_SRC = Path("kernel-wddm/src")

NAMED_MODELS = (
    "vidpn_model",
    "present_model",
    "dp_link_model",
    "child_model",
    "vidmm_model",
    "gmmu_ga10x",
    "submit_model",
    "channel_alloc_model",
    "telemetry",
    "hw_gate",
    "head_readback",
    "evo_bringup",
    "scanout_plan",
    "evo_core",
    "evo_window",
    "evo_ring",
    "evo_notifier",
    "edid",
    "mode_list",
    "fence_tracker",
    "sync_timeline",
    "rtd3_pm",
)

RAW_STRING_RE = re.compile(r'(?:br|r)(#+)"')
CHAR_LITERAL_RE = re.compile(r"'(?:\\.|[^'\\\n])'")
PUB_ITEM_RE = re.compile(
    r"^\s*pub(?:\s*\([^)]*\))?\s+"
    r"(?:unsafe\s+|const\s+|async\s+|extern\s+\"[^\"]*\"\s+)*"
    r"(fn|struct|enum|const|type|trait|static)\s+([A-Za-z_][A-Za-z0-9_]*)",
)
USE_RE = re.compile(
    r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?use\s+(.+?);", re.MULTILINE | re.DOTALL
)
CFG_ATTR_RE = re.compile(r"#\[\s*cfg\s*\(([^)]*)\)\s*\]")
MAX_TEXT_CHARS = 120
WIRE_COVERAGE = 0.5


def _blank(chars: List[str], start: int, end: int) -> None:
    for index in range(start, end):
        if chars[index] != "\n":
            chars[index] = " "


def strip_comments_and_strings(text: str) -> str:
    """Blank comments, strings, char and raw-string literals."""
    chars = list(text)
    length = len(text)
    index = 0
    while index < length:
        char = text[index]
        pair = text[index:index + 2]
        if pair == "//":
            end = text.find("\n", index)
            end = length if end < 0 else end
            _blank(chars, index, end)
            index = end
            continue
        if pair == "/*":
            depth = 1
            end = index + 2
            while end < length and depth:
                if text.startswith("/*", end):
                    depth += 1
                    end += 2
                elif text.startswith("*/", end):
                    depth -= 1
                    end += 2
                else:
                    end += 1
            _blank(chars, index, end)
            index = end
            continue
        if char == '"':
            end = index + 1
            while end < length:
                if text[end] == "\\":
                    end += 2
                    continue
                if text[end] == '"':
                    end += 1
                    break
                end += 1
            _blank(chars, index, end)
            index = end
            continue
        if char == "r" or (char == "b" and text.startswith("br", index)):
            raw = RAW_STRING_RE.match(text, index)
            if raw is not None:
                closing = '"' + raw.group(1)
                end = text.find(closing, raw.end())
                end = length if end < 0 else end + len(closing)
                _blank(chars, index, end)
                index = end
                continue
        if char == "'":
            literal = CHAR_LITERAL_RE.match(text, index)
            if literal is not None:
                _blank(chars, index, literal.end())
                index = literal.end()
                continue
        index += 1
    return "".join(chars)


def _is_test_cfg(inner: str) -> bool:
    inner = inner.strip()
    return inner == "test" or inner.startswith("test,") or ", test" in inner


def cfg_block_spans(cleaned: str) -> List[Tuple[int, int, bool]]:
    """(start, end, is_test) spans of ``#[cfg(...)]``-gated blocks.

    A span covers from the attribute to the matching closing brace of
    the first ``{...}`` block that follows it (module/function body);
    single-item gates without a block get just the attribute line.
    """
    spans: List[Tuple[int, int, bool]] = []
    for match in CFG_ATTR_RE.finditer(cleaned):
        is_test = _is_test_cfg(match.group(1))
        brace = cleaned.find("{", match.end())
        semi = cleaned.find(";", match.end())
        if brace < 0 or (0 <= semi < brace and "\n" not in cleaned[match.end():semi]):
            spans.append((match.start(), match.end(), is_test))
            continue
        depth = 0
        end = brace
        while end < len(cleaned):
            if cleaned[end] == "{":
                depth += 1
            elif cleaned[end] == "}":
                depth -= 1
                if depth == 0:
                    end += 1
                    break
            end += 1
        spans.append((match.start(), end, is_test))
    return spans


def _in_spans(position: int, spans: List[Tuple[int, int, bool]], test: bool) -> bool:
    return any(start <= position < end for start, end, flag in spans if flag == test)


def _line_number(text: str, position: int) -> int:
    return text.count("\n", 0, position) + 1


def module_path_for(rel_parts: List[str]) -> str:
    """``gpu/display/vidpn_model.rs`` parts -> ``gpu::display::vidpn_model``."""
    stem = rel_parts[-1]
    dirs = rel_parts[:-1]
    if stem == "mod":
        if dirs:
            return "::".join(dirs)
        return ""
    return "::".join(dirs + [stem])


def discover_models(core_root: Path, base: Optional[Path] = None) -> Dict[str, Dict[str, object]]:
    """Map model name -> {file, path, source_files} for models.

    Registered split portions fold into their facade's public surface rather
    than becoming duplicate/empty models.
    """
    found: Dict[str, Dict[str, object]] = {}
    if not core_root.is_dir():
        return found
    root = Path(base) if base is not None else core_root.parents[2]
    registry = load_registry(root)
    for path in sorted(core_root.rglob("*.rs")):
        if path.name == "tests.rs":
            continue
        rel_repo = path.relative_to(root).as_posix()
        if registry.is_portion(rel_repo):
            continue
        rel = path.relative_to(core_root)
        if path.name == "mod.rs":
            name = rel.parts[-2] if len(rel.parts) > 1 else ""
        else:
            name = path.stem
        if name not in NAMED_MODELS and not name.endswith("_model"):
            continue
        if not name or name in found:
            continue
        parts = list(rel.parts[:-1]) + ([name] if path.name == "mod.rs" else [path.stem])
        source_files = [root / r for r in registry.paths_for(rel_repo)]
        found[name] = {
            "file": path,
            "path": module_path_for(parts),
            "source_files": source_files,
        }
    return found


def public_surface(cleaned: str, spans: List[Tuple[int, int, bool]]) -> List[str]:
    """Sorted ``pub`` item names in a model file, outside test code."""
    names: Set[str] = set()
    offset = 0
    for line in cleaned.splitlines(keepends=True):
        match = PUB_ITEM_RE.match(line)
        if match and not _in_spans(offset, spans, True):
            names.add(match.group(2))
        offset += len(line)
    return sorted(names)


def _expand_use(body: str) -> List[str]:
    """Expand ``a::b::{c, d as e}`` into ``[a::b::c, a::b::d as e]``."""
    body = " ".join(body.split())
    brace = body.find("{")
    if brace < 0:
        return [body]
    close = body.rfind("}")
    prefix = body[:brace].rstrip(":").strip()
    expanded = []
    for item in body[brace + 1:close].split(","):
        item = item.strip()
        if item:
            expanded.append(prefix + "::" + item if prefix else item)
    return expanded


def _split_alias(full: str) -> Tuple[str, Optional[str]]:
    parts = full.rsplit(" as ", 1)
    if len(parts) == 2 and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", parts[1].strip()):
        return parts[0].strip(), parts[1].strip()
    return full.strip(), None


class _FileScan:
    """Per-KMD-file parse state: imports plus attributed sites."""

    def __init__(self, rel_file: str, raw: str, models: Set[str]) -> None:
        self.rel_file = rel_file
        self.raw_lines = raw.splitlines()
        self.cleaned = strip_comments_and_strings(raw)
        self.spans = cfg_block_spans(self.cleaned)
        self.models = models
        self.sites: Dict[str, List[Dict[str, object]]] = {name: [] for name in models}
        self.module_aliases: Dict[str, str] = {}
        self.symbol_imports: Dict[str, Tuple[str, str]] = {}
        self.use_spans: List[Tuple[int, int]] = []

    def _site(self, model: str, pos: int, kind: str, symbol: Optional[str]) -> None:
        line_no = _line_number(self.cleaned, pos)
        if line_no - 1 >= len(self.raw_lines):
            return
        site = {
            "file": self.rel_file,
            "line": line_no,
            "kind": kind,
            "symbol": symbol,
            "gated": _in_spans(pos, self.spans, False),
            "text": self.raw_lines[line_no - 1].strip()[:MAX_TEXT_CHARS],
        }
        bucket = self.sites[model]
        key = (site["file"], site["line"], site["kind"], site["symbol"])
        if not any(
            (s["file"], s["line"], s["kind"], s["symbol"]) == key for s in bucket
        ):
            bucket.append(site)

    def _in_use(self, pos: int) -> bool:
        return any(start <= pos < end for start, end in self.use_spans)

    def parse_uses(self) -> None:
        for match in USE_RE.finditer(self.cleaned):
            self.use_spans.append((match.start(), match.end()))
            if _in_spans(match.start(), self.spans, True):
                continue
            for full in _expand_use(match.group(1)):
                core, alias = _split_alias(full)
                segments = [seg.strip() for seg in core.split("::") if seg.strip()]
                if not segments:
                    continue
                if segments[-1] == "*":
                    if len(segments) > 1 and segments[-2] in self.models:
                        self._site(segments[-2], match.start(), "glob", None)
                    continue
                if segments[-1] == "self":
                    if len(segments) > 1 and segments[-2] in self.models:
                        model = segments[-2]
                        if alias:
                            self.module_aliases[alias] = model
                        self._site(model, match.start(), "import", None)
                    continue
                if segments[-1] in self.models:
                    model = segments[-1]
                    if alias:
                        self.module_aliases[alias] = model
                    self._site(model, match.start(), "import", None)
                    continue
                for index, segment in enumerate(segments[:-1]):
                    if segment in self.models:
                        symbol = segments[index + 1]
                        if alias:
                            self.symbol_imports[alias] = (segment, symbol)
                        else:
                            self.symbol_imports.setdefault(symbol, (segment, symbol))
                        self._site(segment, match.start(), "import", symbol)
                        break

    def scan_code(self) -> None:
        for model in sorted(self.models):
            pattern = re.compile(
                r"(?<![A-Za-z0-9_.])" + re.escape(model) + r"\b"
                r"(?:\s*::\s*([A-Za-z_][A-Za-z0-9_]*|\*))?"
            )
            for match in pattern.finditer(self.cleaned):
                if _in_spans(match.start(), self.spans, True) or self._in_use(match.start()):
                    continue
                symbol = match.group(1)
                if symbol == "*":
                    self._site(model, match.start(), "glob", None)
                elif symbol:
                    tail = self.cleaned[match.end():match.end() + 4].lstrip()
                    kind = "call" if tail.startswith("(") or tail.startswith("::") else "reference"
                    self._site(model, match.start(), kind, symbol)
                # A bare module word with no ``::`` tail is a field or
                # variable name (e.g. ``self.edid``), not a module use.
        for alias, model in sorted(self.module_aliases.items()):
            pattern = re.compile(
                r"(?<![A-Za-z0-9_.])" + re.escape(alias) + r"\s*::\s*([A-Za-z_][A-Za-z0-9_]*)"
            )
            for match in pattern.finditer(self.cleaned):
                if _in_spans(match.start(), self.spans, True) or self._in_use(match.start()):
                    continue
                self._site(model, match.start(), "call", match.group(1))
        for local, (model, symbol) in sorted(self.symbol_imports.items()):
            pattern = re.compile(r"(?<![A-Za-z0-9_:])" + re.escape(local) + r"\b")
            for match in pattern.finditer(self.cleaned):
                if _in_spans(match.start(), self.spans, True) or self._in_use(match.start()):
                    continue
                self._site(model, match.start(), "reference", symbol)


def classify(surface: List[str], sites: List[Dict[str, object]]) -> Tuple[str, List[str], float]:
    """Return (status, referenced_pub_symbols, coverage) for one model."""
    usage = [s for s in sites if s["kind"] in ("call", "reference", "glob")]
    referenced = sorted(
        {str(s["symbol"]) for s in usage if s["symbol"] is not None}
        & set(surface)
    )
    coverage = (len(referenced) / len(surface)) if surface else 0.0
    if not sites:
        return "UNWIRED", referenced, coverage
    ungated_usage = [s for s in usage if not s["gated"]]
    if usage and not ungated_usage:
        return "PARTIAL", referenced, coverage
    if not usage:
        return "PARTIAL", referenced, coverage
    if surface and coverage >= WIRE_COVERAGE:
        return "WIRED", referenced, coverage
    return "PARTIAL", referenced, coverage


def audit_model_wiring(root: Optional[Path] = None) -> Dict[str, object]:
    """Scan ``root`` (default: repo root) and build the wiring report."""
    base = (root or REPO_ROOT).resolve()
    core_root = base / CORE_SRC
    kmd_root = base / KMD_SRC
    discovered = discover_models(core_root, base)
    missing_named = [name for name in NAMED_MODELS if name not in discovered]
    model_names = set(discovered)
    all_sites: Dict[str, List[Dict[str, object]]] = {name: [] for name in model_names}
    if kmd_root.is_dir():
        registry = load_registry(base)
        for path in sorted(kmd_root.rglob("*.rs")):
            rel = path.relative_to(base).as_posix()
            if is_r2_portion(registry, rel):
                continue
            raw = read_text_for(registry, base, path, errors="replace")
            scan = _FileScan(rel, raw, model_names)
            scan.parse_uses()
            scan.scan_code()
            for name, sites in scan.sites.items():
                all_sites[name].extend(sites)
    models: List[Dict[str, object]] = []
    totals = {"WIRED": 0, "PARTIAL": 0, "UNWIRED": 0}
    for name in sorted(discovered):
        info = discovered[name]
        path = info["file"]
        assert isinstance(path, Path)
        source_files = info.get("source_files") or [path]
        raw_parts = [
            Path(p).read_text(encoding="utf-8", errors="replace")
            for p in source_files
        ]
        cleaned = strip_comments_and_strings("\n".join(raw_parts))
        surface = public_surface(cleaned, cfg_block_spans(cleaned))
        sites = sorted(
            all_sites[name],
            key=lambda s: (str(s["file"]), int(s["line"]), str(s["kind"]), str(s["symbol"])),
        )
        status, referenced, coverage = classify(surface, sites)
        totals[status] += 1
        models.append(
            {
                "name": name,
                "path": info["path"],
                "file": path.relative_to(base).as_posix(),
                "status": status,
                "surface": len(surface),
                "public_symbols": surface,
                "referenced_symbols": referenced,
                "coverage": round(coverage, 4),
                "call_sites": sum(1 for s in sites if s["kind"] in ("call", "reference")),
                "sites": sites,
            }
        )
    return {
        "ok": True,
        "root": str(base),
        "totals": {**totals, "models": len(models)},
        "missing_named": missing_named,
        "models": models,
    }


def render_markdown(report: Dict[str, object]) -> str:
    """Render the deterministic Markdown report for ``report``."""
    totals = report["totals"]
    assert isinstance(totals, dict)
    models = report["models"]
    assert isinstance(models, list)
    lines = [
        "<!-- generated by tools/audit_model_wiring.py -->",
        "",
        "# Pure-model-to-KMD wiring audit",
        "",
        "Generated by `tools/audit_model_wiring.py` (read-only, stdlib only).",
        "Regenerate with `python3 tools/audit_model_wiring.py --markdown docs/MODEL_WIRING_AUDIT.md`.",
        "",
        "Each pure model in `src/nvidia/src/` (crate `nv_win_core`) is classified by",
        "whether `kernel-wddm/src/` references it outside `#[cfg(test)]` code, comments",
        "and string literals: `WIRED` (called, covering at least half of its public",
        "surface), `PARTIAL` (imported only, gated, or covering less than half of the",
        "surface), `UNWIRED` (zero references).",
        "",
        f"Totals: {totals['models']} models — WIRED {totals['WIRED']}, "
        f"PARTIAL {totals['PARTIAL']}, UNWIRED {totals['UNWIRED']}.",
        "",
        "| Model | Module path | Status | Surface | Coverage | Call sites |",
        "|---|---|---|---:|---:|---:|",
    ]
    for model in models:
        lines.append(
            f"| `{model['name']}` | `{model['path']}` | {model['status']} "
            f"| {model['surface']} | {model['coverage']:.0%} | {model['call_sites']} |"
        )
    missing = report.get("missing_named") or []
    if missing:
        lines += ["", "Named models not found on disk: " + ", ".join(f"`{n}`" for n in missing) + "."]
    for model in models:
        lines += [
            "",
            f"## `{model['name']}` — {model['status']}",
            "",
            f"- Source: `{model['file']}` (`{model['path']}`)",
            f"- Public surface: {model['surface']} symbols; referenced: "
            f"{len(model['referenced_symbols'])} ({model['coverage']:.0%})",
        ]
        if model["referenced_symbols"]:
            lines.append(
                "- Referenced symbols: "
                + ", ".join(f"`{s}`" for s in model["referenced_symbols"])
            )
        lines.append(f"- KMD sites ({len(model['sites'])}):")
        if model["sites"]:
            lines.append("")
            for site in model["sites"]:
                gate = " (cfg-gated)" if site["gated"] else ""
                symbol = f" `{site['symbol']}`" if site["symbol"] else ""
                lines.append(
                    f"  - `{site['file']}:{site['line']}` [{site['kind']}]{symbol}{gate}: "
                    f"`{site['text']}`"
                )
        else:
            lines.append("  - none")
    lines.append("")
    return "\n".join(lines)


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=REPO_ROOT)
    parser.add_argument("--json", action="store_true", help="print the JSON report")
    parser.add_argument("--markdown", type=Path, help="also write the Markdown report here")
    parser.add_argument(
        "--strict",
        action="store_true",
        help="exit 1 when any model is not WIRED",
    )
    args = parser.parse_args(argv)
    report = audit_model_wiring(args.root)
    if args.markdown:
        target = args.markdown
        if not target.is_absolute():
            target = args.root.resolve() / target
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(render_markdown(report), encoding="utf-8")
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        totals = report["totals"]
        assert isinstance(totals, dict)
        print(
            f"models={totals['models']} WIRED={totals['WIRED']} "
            f"PARTIAL={totals['PARTIAL']} UNWIRED={totals['UNWIRED']}"
        )
        for model in report["models"]:
            assert isinstance(model, dict)
            print(
                f"{model['status']:<8} {model['name']:<22} "
                f"surface={model['surface']:<3} coverage={model['coverage']:.0%} "
                f"call_sites={model['call_sites']}"
            )
    if args.strict:
        totals = report["totals"]
        assert isinstance(totals, dict)
        if totals["PARTIAL"] or totals["UNWIRED"]:
            return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
