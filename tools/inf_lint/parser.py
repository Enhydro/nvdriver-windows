"""Small dependency-free parser and value helpers for Windows INF files."""

from __future__ import annotations

from dataclasses import dataclass, field
from typing import Dict, List, Optional, Tuple


@dataclass
class InfEntry:
    section: str
    key: Optional[str]
    value: str
    raw: str
    lineno: int


@dataclass
class ParsedInf:
    sections: Dict[str, List[InfEntry]] = field(default_factory=dict)
    section_names: Dict[str, str] = field(default_factory=dict)
    section_lines: Dict[str, List[int]] = field(default_factory=dict)
    malformed_headers: List[Tuple[int, str]] = field(default_factory=list)
    stray_lines: List[Tuple[int, str]] = field(default_factory=list)

    def entries(self, section: str) -> List[InfEntry]:
        return self.sections.get(section.lower(), [])

    def find(self, section: str, key: str) -> List[InfEntry]:
        return [
            e
            for e in self.entries(section)
            if e.key is not None and e.key.strip().lower() == key.lower()
        ]


def strip_comment(line: str) -> str:
    """Truncate an INF line at the first ';' outside quoted strings."""
    in_quotes = False
    i = 0
    while i < len(line):
        ch = line[i]
        if ch == '"':
            if in_quotes and i + 1 < len(line) and line[i + 1] == '"':
                i += 2
                continue
            in_quotes = not in_quotes
        elif ch == ";" and not in_quotes:
            return line[:i]
        i += 1
    return line


def split_fields(value: str) -> List[str]:
    """Split a comma-separated INF value, respecting quoted strings."""
    parts: List[str] = []
    current: List[str] = []
    in_quotes = False
    i = 0
    while i < len(value):
        ch = value[i]
        if ch == '"':
            if in_quotes and i + 1 < len(value) and value[i + 1] == '"':
                current.append('""')
                i += 2
                continue
            in_quotes = not in_quotes
            current.append(ch)
        elif ch == "," and not in_quotes:
            parts.append("".join(current).strip())
            current = []
        else:
            current.append(ch)
        i += 1
    parts.append("".join(current).strip())
    return parts


def unquote(value: str) -> str:
    text = value.strip()
    if len(text) >= 2 and text[0] == '"' and text[-1] == '"':
        return text[1:-1].replace('""', '"')
    return text


def basename(filename: str) -> str:
    return filename.replace("/", "\\").split("\\")[-1].strip().strip('"').strip()


def norm_subdir(subdir: Optional[str]) -> str:
    text = (subdir or "").strip()
    text = unquote(text)
    text = text.replace("/", "\\")
    while "\\\\" in text:
        text = text.replace("\\\\", "\\")
    return text.strip("\\").lower()


def extract_tokens(text: str) -> List[str]:
    """Return %strkey% token names in *text*, skipping %% and %digits%."""
    tokens: List[str] = []
    i = 0
    while i < len(text):
        if text[i] != "%":
            i += 1
            continue
        if i + 1 < len(text) and text[i + 1] == "%":
            i += 2
            continue
        end = text.find("%", i + 1)
        if end < 0:
            break
        token = text[i + 1 : end].strip()
        if token and not token.isdigit():
            tokens.append(token)
        i = end + 1
    return tokens


def parse_num(text: str) -> int:
    cleaned = text.strip()
    if cleaned.lower().startswith("0x"):
        return int(cleaned, 16)
    if cleaned.isdigit():
        return int(cleaned, 10)
    raise ValueError(cleaned)


def parse_inf(text: str) -> ParsedInf:
    parsed = ParsedInf()
    current: Optional[str] = None
    for lineno, raw_line in enumerate(text.splitlines(), start=1):
        line = strip_comment(raw_line).strip()
        if not line:
            continue
        if line.startswith("["):
            close = line.find("]")
            if close < 0 or line[close + 1 :].strip():
                parsed.malformed_headers.append((lineno, raw_line.strip()))
                continue
            name = line[1:close].strip()
            if not name:
                parsed.malformed_headers.append((lineno, raw_line.strip()))
                continue
            current = name.lower()
            parsed.section_names.setdefault(current, name)
            parsed.sections.setdefault(current, [])
            parsed.section_lines.setdefault(current, []).append(lineno)
            continue
        if current is None:
            parsed.stray_lines.append((lineno, raw_line.strip()))
            continue
        if "=" in line:
            key, value = line.split("=", 1)
            entry = InfEntry(current, key.strip(), value.strip(), line, lineno)
        else:
            entry = InfEntry(current, None, line, line, lineno)
        parsed.sections[current].append(entry)
    return parsed
