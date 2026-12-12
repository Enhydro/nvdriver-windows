"""Regression tests for tools/run_parity_tests.py class-fixture handling.

The parallel runner groups tests by TestCase class and runs each class
in a worker. unittest only invokes setUpClass/tearDownClass through
TestSuite, never through per-test __call__ — a runner that invokes
tests individually silently skips class fixtures (GLM seat pins:
6 errors parallel vs green serial, 2026-12-12). These tests drive the
real runner subprocess over a fixture suite with class-level state and
assert serial/parallel equivalence, tearDownClass execution, failure
visibility, and the jobs-cap fallback.
"""

import importlib.util
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RUNNER = ROOT / "tools" / "run_parity_tests.py"

FIXTURE = '''
import os
import unittest


class ClassStateTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.shared = {"n": 0}
        cls.token = object()

    @classmethod
    def tearDownClass(cls):
        marker = os.environ.get("PARITY_FIXTURE_MARKER")
        if marker:
            with open(marker, "w", encoding="utf-8") as fh:
                fh.write("torn-down")

    def test_a_uses_class_state(self):
        self.assertIsNotNone(self.token)
        self.assertEqual(self.shared["n"], 0)

    def test_b_mutates_class_state(self):
        type(self).shared["n"] += 1

    def test_c_sees_mutation(self):
        self.assertEqual(self.shared["n"], 1)


class PlainTests(unittest.TestCase):
    def test_ok(self):
        self.assertTrue(True)
'''

FAILING_FIXTURE = '''
import unittest


class FailingTests(unittest.TestCase):
    def test_boom(self):
        self.assertEqual(1, 2)
'''


def _write_fixture(root: Path, source: str, module: str = "test_fixture_mod.py") -> Path:
    tests_dir = root / "tests"
    tests_dir.mkdir(parents=True)
    (tests_dir / module).write_text(source, encoding="utf-8")
    return tests_dir


def _run_runner(start_dir: Path, jobs: str = "2", extra_env=None) -> subprocess.CompletedProcess:
    env = {k: v for k, v in os.environ.items() if k != "NVDRIVER_PARITY_RUN_CASCADE"}
    if extra_env:
        env.update(extra_env)
    return subprocess.run(
        [
            sys.executable,
            str(RUNNER),
            "--start-dir",
            str(start_dir),
            "--top-level",
            str(start_dir),
            "--jobs",
            jobs,
        ],
        cwd=str(ROOT),
        capture_output=True,
        text=True,
        check=False,
        timeout=300,
        env=env,
    )


class ParallelRunnerClassFixtureTests(unittest.TestCase):
    def test_setUpClass_runs_in_parallel(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tests_dir = _write_fixture(Path(td), FIXTURE)
            marker = Path(td) / "marker.txt"
            proc = _run_runner(
                tests_dir, extra_env={"PARITY_FIXTURE_MARKER": str(marker)}
            )
            self.assertEqual(proc.returncode, 0, proc.stderr[-2000:])
            self.assertIn("Ran 4 tests", proc.stderr)
            self.assertTrue(marker.exists(), "tearDownClass did not run")

    def test_serial_equivalence(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tests_dir = _write_fixture(Path(td), FIXTURE)
            marker = Path(td) / "marker.txt"
            env = {k: v for k, v in os.environ.items() if k != "NVDRIVER_PARITY_RUN_CASCADE"}
            env["PARITY_FIXTURE_MARKER"] = str(marker)
            serial = subprocess.run(
                [
                    sys.executable,
                    "-m",
                    "unittest",
                    "discover",
                    "-s",
                    str(tests_dir),
                    "-t",
                    str(tests_dir),
                ],
                cwd=str(ROOT),
                capture_output=True,
                text=True,
                check=False,
                timeout=300,
                env=env,
            )
            self.assertEqual(serial.returncode, 0, serial.stderr[-2000:])
            self.assertTrue(marker.exists(), "serial tearDownClass did not run")

    def test_failure_visible_through_parallel_runner(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            tests_dir = _write_fixture(Path(td), FAILING_FIXTURE)
            proc = _run_runner(tests_dir)
            self.assertEqual(proc.returncode, 1, proc.stderr[-2000:])
            self.assertIn("FAIL:", proc.stderr)
            self.assertIn("test_boom", proc.stderr)


class DefaultJobsCapTests(unittest.TestCase):
    def _load_runner(self):
        spec = importlib.util.spec_from_file_location("run_parity_tests", RUNNER)
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        return mod

    def test_invalid_env_falls_back_to_cap(self) -> None:
        mod = self._load_runner()
        old = os.environ.get("NVDRIVER_PARITY_JOBS")
        try:
            os.environ["NVDRIVER_PARITY_JOBS"] = "abc"
            self.assertEqual(mod.default_jobs(), max(1, min((os.cpu_count() or 2) // 2, 4)))
            os.environ["NVDRIVER_PARITY_JOBS"] = "2"
            self.assertEqual(mod.default_jobs(), 2)
        finally:
            if old is None:
                os.environ.pop("NVDRIVER_PARITY_JOBS", None)
            else:
                os.environ["NVDRIVER_PARITY_JOBS"] = old


if __name__ == "__main__":
    unittest.main()
