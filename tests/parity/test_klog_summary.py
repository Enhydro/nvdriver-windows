#!/usr/bin/env python3
"""Unit tests for the klog dump summarizer (`tools/klog_summary.py`).

Fixtures use the exact formats emitted by `kernel-wddm/src/klog.rs`:
`record` (a=/b=/c=/d= 8-hex), `record_u64x2` (x=/y= 16-hex), and
`record_str` (free printable text).
"""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))

from klog_summary import parse_klog_line, summarize_klog  # noqa: E402

TOOL = ROOT / "tools" / "klog_summary.py"

RECORD_LINE = "SetVis a=0x00000000 b=0x00000001 c=0x00000000 d=0x00000000"
U64X2_LINE = "StartBAR0 x=0x0000ffff80000000 y=0x0000000001000000"
STR_LINE = "WarpEsc shape=1 size=32 dword0=4"


class ParseLineTests(unittest.TestCase):
    def test_real_formats_parse(self):
        self.assertEqual(
            parse_klog_line(RECORD_LINE), {"tag": "SetVis", "kind": "record"}
        )
        self.assertEqual(
            parse_klog_line(U64X2_LINE),
            {"tag": "StartBAR0", "kind": "record_u64x2"},
        )
        self.assertEqual(
            parse_klog_line(STR_LINE), {"tag": "WarpEsc", "kind": "record_str"}
        )

    def test_garbled_lines_unparsed(self):
        for line in (
            "",
            "garbage",
            "=0x00000003 b=0x00000007 c=0x00000000 d=0x00000000",  # ring-wrap partial
            "9lives a=0x00000001 b=0x00000002 c=0x00000003 d=0x00000004",
            "Bad\x00Tag a=0x00000001",
        ):
            with self.subTest(line=line):
                self.assertIsNone(parse_klog_line(line), line)


class SummarizeTests(unittest.TestCase):
    def test_empty_input(self):
        report = summarize_klog("")
        self.assertEqual(report["total_lines"], 0)
        self.assertEqual(report["parsed_lines"], 0)
        self.assertEqual(report["unparsed_count"], 0)
        self.assertEqual(report["tags"], [])
        self.assertEqual(report["repeated_tags"], [])

    def test_blank_lines_skipped_not_unparsed(self):
        report = summarize_klog("\n\n" + RECORD_LINE + "\n\n")
        self.assertEqual(report["total_lines"], 1)
        self.assertEqual(report["unparsed_count"], 0)
        self.assertEqual(report["tags"][0]["first_line"], 3)

    def test_counts_first_last_sorted_desc(self):
        text = "\n".join(
            [
                RECORD_LINE,          # 1 SetVis
                U64X2_LINE,           # 2 StartBAR0
                "garbage line here",  # 3 record_str tag=garbage? no: tag shaped -> str
                RECORD_LINE,          # 4 SetVis
                STR_LINE,             # 5 WarpEsc
                RECORD_LINE,          # 6 SetVis
            ]
        )
        report = summarize_klog(text)
        tags = {t["tag"]: t for t in report["tags"]}
        self.assertEqual(tags["SetVis"]["count"], 3)
        self.assertEqual(tags["SetVis"]["first_line"], 1)
        self.assertEqual(tags["SetVis"]["last_line"], 6)
        self.assertEqual(tags["SetVis"]["kinds"], {"record": 3})
        self.assertEqual(tags["WarpEsc"]["kinds"], {"record_str": 1})
        # Sorted by count desc, then tag asc.
        self.assertEqual(report["tags"][0]["tag"], "SetVis")
        counts = [t["count"] for t in report["tags"]]
        self.assertEqual(counts, sorted(counts, reverse=True))

    def test_unknown_lines_counted_unparsed_never_crash(self):
        text = "\n".join(
            [
                RECORD_LINE,
                "=0x00000003 b=0x00000007 c=0x00000000 d=0x00000000",
                "single",
                "Bad\x00Tag rest",
                RECORD_LINE,
            ]
        )
        report = summarize_klog(text)
        self.assertEqual(report["total_lines"], 5)
        self.assertEqual(report["parsed_lines"], 2)
        self.assertEqual(report["unparsed_count"], 3)

    def test_repeat_threshold_default_and_custom(self):
        text = "\n".join([RECORD_LINE] * 20 + [STR_LINE] * 3)
        default = summarize_klog(text)
        self.assertEqual(default["repeat_threshold"], 20)
        self.assertEqual(default["repeated_tags"], ["SetVis"])

        custom = summarize_klog(text, repeat_threshold=3)
        self.assertEqual(custom["repeated_tags"], ["SetVis", "WarpEsc"])
        by_tag = {t["tag"]: t for t in custom["tags"]}
        self.assertTrue(by_tag["WarpEsc"]["repeat"])
        self.assertTrue(by_tag["SetVis"]["repeat"])

    def test_below_threshold_not_flagged(self):
        report = summarize_klog("\n".join([RECORD_LINE] * 19))
        self.assertEqual(report["repeated_tags"], [])
        self.assertFalse(report["tags"][0]["repeat"])


class CliTests(unittest.TestCase):
    def run_cli(self, *args, input_text=None):
        return subprocess.run(
            [sys.executable, str(TOOL), *args],
            cwd=str(ROOT),
            input=input_text,
            capture_output=True,
            text=True,
            check=False,
        )

    def test_cli_file_and_json(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "nvwin_klog.txt"
            path.write_text(
                "\n".join([RECORD_LINE, STR_LINE, RECORD_LINE]) + "\n",
                encoding="utf-8",
            )
            proc = self.run_cli(str(path), "--json")
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            report = json.loads(proc.stdout)
            self.assertEqual(report["parsed_lines"], 3)
            self.assertEqual(report["tags"][0]["tag"], "SetVis")
            self.assertEqual(report["tags"][0]["count"], 2)

            proc = self.run_cli(str(path))
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            self.assertIn("SetVis count=2", proc.stdout)
            self.assertIn("klog summary:", proc.stdout)

    def test_cli_stdin_and_threshold_flag(self):
        text = "\n".join([RECORD_LINE] * 3) + "\n"
        proc = self.run_cli("--repeat-threshold", "3", "--json", input_text=text)
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        report = json.loads(proc.stdout)
        self.assertEqual(report["repeated_tags"], ["SetVis"])
        self.assertEqual(report["repeat_threshold"], 3)

    def test_cli_missing_file_exit_2(self):
        proc = self.run_cli("/nonexistent/nvwin_klog.txt")
        self.assertEqual(proc.returncode, 2, proc.stdout + proc.stderr)


if __name__ == "__main__":
    unittest.main()
