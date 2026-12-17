#!/usr/bin/env python3
"""Thin entry point for the offline Windows INF lint package.

The implementation lives in ``tools/inf_lint/`` (``parser``, ``config``,
``rules_*`` and ``report``). Rule citations and the ``[A]`` evidence
limit are documented in ``tools/inf_lint/__init__.py``.

Usage:
    python3 tools/check_inf_lint.py [INF_PATH] [--json]

Exit 0 when every check passes, 1 on lint failure, 2 on unreadable INF.
"""

from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from inf_lint import (  # noqa: E402
    CHECK_DESCRIPTIONS,
    CHECK_ORDER,
    RULE_CITATIONS,
    main,
    parse_inf,
    validate_inf,
    validate_text,
)

__all__ = [
    "CHECK_DESCRIPTIONS",
    "CHECK_ORDER",
    "RULE_CITATIONS",
    "main",
    "parse_inf",
    "validate_inf",
    "validate_text",
]

if __name__ == "__main__":
    raise SystemExit(main())
