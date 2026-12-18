#!/usr/bin/env python3
"""Logical-source views for Python readers of the five REFACTOR-2 files.

While the REFACTOR-2 portion columns are empty, ``read_logical_source`` is
byte-identical to the facade file. Once portions are added, readers fold each
logical source back into its facade label instead of scanning portion files as
independent modules.
"""

from __future__ import annotations

import sys
from pathlib import Path
from typing import Union

_TOOLS_DIR = Path(__file__).resolve().parent
if str(_TOOLS_DIR) not in sys.path:
    sys.path.insert(0, str(_TOOLS_DIR))

from source_pin_registry import SourcePinRegistry, load_registry  # noqa: E402

R2_LOGICAL_SOURCES = frozenset(
    {
        "kernel-wddm/src/admin.rs",
        "kernel-wddm/src/vblank_chain.rs",
        "kernel-wddm/src/hw_exec.rs",
        "kernel-wddm/src/gsp_session.rs",
        "kernel-wddm/src/gsp_session/ampere.rs",
    }
)


def is_r2_logical(rel: str) -> bool:
    return rel.replace("\\", "/") in R2_LOGICAL_SOURCES


def is_r2_portion(registry: SourcePinRegistry, rel: str) -> bool:
    if not registry.is_portion(rel):
        return False
    return registry.logical_for_path(rel) in R2_LOGICAL_SOURCES


def read_text_for(
    registry: SourcePinRegistry,
    root: Path,
    path_or_rel: Union[Path, str],
    *,
    encoding: str = "utf-8",
    errors: str = "replace",
    all_registered: bool = False,
) -> str:
    """Read a file, resolving the five R2 logical sources through the registry.

    ``all_registered`` also folds any other registered split source (used by
    readers whose baselines are keyed by logical facade paths).
    """
    base = Path(root)
    if isinstance(path_or_rel, Path):
        path = path_or_rel
        try:
            rel = path.relative_to(base).as_posix()
        except ValueError:
            rel = None
    else:
        rel = str(path_or_rel).replace("\\", "/")
        path = base / rel
    if (
        rel is not None
        and registry.entry_for(rel) is not None
        and (all_registered or rel in R2_LOGICAL_SOURCES)
    ):
        return registry.read_logical_source(base, rel)
    return path.read_text(encoding=encoding, errors=errors)


def read_logical_or_raw(
    root: Path,
    rel: str,
    *,
    encoding: str = "utf-8",
    errors: str = "replace",
) -> str:
    base = Path(root)
    registry = load_registry(base)
    return read_text_for(
        registry, base, rel, encoding=encoding, errors=errors
    )
