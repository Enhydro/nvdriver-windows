"""Pin for tools/run_fuzz_suite.sh (checkpoint finding, 2026-12-12).

The script once shipped dangling ``--test`` continuations after
``&&`` (exit 127, suites after the break never ran) and silently
omitted whole fuzz suites added later. These tests require: valid
bash syntax, no ``&&``-then-``--test`` continuation, and every
fuzz/diff suite file under the test trees named in the script.
"""

import re
import subprocess
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "tools" / "run_fuzz_suite.sh"

FUZZ_DIRS = [
    ROOT / "src" / "nvidia" / "tests",
    ROOT / "src" / "common" / "abi" / "tests",
    ROOT / "umd" / "nvdriver-umd" / "tests",
]


def _is_fuzz_suite(path: Path) -> bool:
    stem = path.stem
    return "fuzz" in stem or stem.endswith("_diff") or "_diff_" in stem


class RunFuzzSuiteScriptTests(unittest.TestCase):
    def test_bash_syntax_valid(self) -> None:
        proc = subprocess.run(
            ["bash", "-n", str(SCRIPT)],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)

    def test_no_dangling_test_continuation(self) -> None:
        text = SCRIPT.read_text(encoding="utf-8")
        self.assertNotRegex(text, r"&&\s*\\\n\s*--test")

    def test_every_fuzz_suite_named_in_script(self) -> None:
        text = SCRIPT.read_text(encoding="utf-8")
        missing = []
        for directory in FUZZ_DIRS:
            if not directory.is_dir():
                continue
            for path in sorted(directory.glob("*.rs")):
                if _is_fuzz_suite(path) and f"--test {path.stem}" not in text:
                    missing.append(path.relative_to(ROOT).as_posix())
        self.assertEqual(missing, [], f"fuzz suites not registered in run_fuzz_suite.sh: {missing}")

    def test_script_still_invokes_cargo_release(self) -> None:
        text = SCRIPT.read_text(encoding="utf-8")
        self.assertIn("cargo test --release -p nv-win-abi", text)
        self.assertIn("-p nv-win-core", text)
        self.assertIn("--test fuzz_cmdstream", text)
        self.assertIn("set -euo pipefail", text)


    def test_no_duplicate_suite_flags(self) -> None:
        text = SCRIPT.read_text(encoding="utf-8")
        flags = re.findall(r"--test\s+([A-Za-z0-9_]+)", text)
        self.assertEqual(
            len(flags),
            len(set(flags)),
            f"duplicate --test flags in run_fuzz_suite.sh: {flags}",
        )

    def test_exit_propagation_structure(self) -> None:
        text = SCRIPT.read_text(encoding="utf-8")
        self.assertIn("timeout 600", text)
        self.assertRegex(text, r"&&\s*\\\n\s*cargo test --release --manifest-path umd/")


if __name__ == "__main__":
    unittest.main()
