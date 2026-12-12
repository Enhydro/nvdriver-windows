#!/usr/bin/env python3
"""Capped-parallel runner for the parity unittest suite.

Semantics: discovers exactly the same tests as
``python3 -m unittest discover -s <start-dir>`` and runs them grouped
by TestCase class (preserving intra-class order and setUpClass
semantics) across a process pool. Output contract matches unittest:
a final ``Ran N tests ...`` line on stderr and exit code 0 iff every
test passes, so existing scorecard parsing is unchanged.

Parallelism is capped conservatively (default ``min(cores//2, 4)``,
override with ``NVDRIVER_PARITY_JOBS`` or ``--jobs``; ``1`` selects
the plain serial unittest runner). This host also runs VMs, so the
cap keeps the machine responsive. Workers are niced. Tasks are
scheduled dynamically (workers pull the next class when free);
optional per-class duration hints from a prior timing JSON
(``--timing-json``) order classes slowest-first to shrink the tail.

Fail-open: any discovery/worker anomaly in the parent falls back to
the serial runner rather than reporting a fabricated pass.
"""

from __future__ import annotations

import argparse
import io
import json
import os
import sys
import time
import traceback
import unittest
from multiprocessing import Pool
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TOP_LEVEL = None  # set from --top-level / start dir in main()


def default_jobs() -> int:
    raw = os.environ.get("NVDRIVER_PARITY_JOBS", "").strip()
    if raw:
        try:
            value = int(raw)
            if value >= 1:
                return value
        except ValueError:
            pass
    return max(1, min((os.cpu_count() or 2) // 2, 4))


class _CollectResult(unittest.TextTestResult):
    def __init__(self, stream):
        super().__init__(stream, descriptions=False, verbosity=0)
        self.records = []

    def _format(self, err):
        return "".join(traceback.format_exception(*err)).rstrip()

    def addSuccess(self, test):
        super().addSuccess(test)
        self.records.append((test.id(), "ok", ""))

    def addFailure(self, test, err):
        super().addFailure(test, err)
        self.records.append((test.id(), "fail", self._format(err)))

    def addError(self, test, err):
        super().addError(test, err)
        self.records.append((test.id(), "error", self._format(err)))

    def addSkip(self, test, reason):
        super().addSkip(test, reason)
        self.records.append((test.id(), "skip", str(reason)))

    def addExpectedFailure(self, test, err):
        super().addExpectedFailure(test, err)
        self.records.append((test.id(), "xfail", ""))

    def addUnexpectedSuccess(self, test):
        super().addUnexpectedSuccess(test)
        self.records.append((test.id(), "fail", "unexpected success"))


def _load_test(test_id: str) -> unittest.TestCase:
    """Resolve a dotted id by trying progressively shorter module prefixes."""
    parts = test_id.split(".")
    for split in range(len(parts) - 1, 0, -1):
        try:
            module = __import__(".".join(parts[:split]), fromlist=["*"])
        except ImportError:
            continue
        obj = module
        for part in parts[split:-1]:
            try:
                obj = getattr(obj, part)
            except AttributeError:
                break
            if isinstance(obj, type) and issubclass(obj, unittest.TestCase):
                return obj(parts[-1])
        else:
            if isinstance(obj, type) and issubclass(obj, unittest.TestCase):
                return obj(parts[-1])
            if isinstance(obj, unittest.TestCase):
                return obj
    raise ImportError(f"cannot resolve test id: {test_id}")


def _worker_init(top_level: str) -> None:
    if top_level and top_level not in sys.path:
        sys.path.insert(0, top_level)
    try:
        os.nice(10)
    except (OSError, AttributeError):
        pass


def _run_class(task):
    (module_name, qualname), test_ids = task
    # Run the class as a real TestSuite: unittest invokes class fixtures
    # (setUpClass/tearDownClass) only through TestSuite, never through
    # per-test __call__. Invoking tests individually skipped setUpClass
    # entirely (GLM seat pins: 6 errors parallel vs green serial).
    try:
        obj = __import__(module_name, fromlist=["*"])
        for part in qualname.split("."):
            obj = getattr(obj, part)
        suite = unittest.TestLoader().loadTestsFromTestCase(obj)
    except Exception as exc:  # resolution failure counts as error
        return [
            (test_id, "error", f"load failed: {exc!r}", 0.0) for test_id in test_ids
        ]
    result = _CollectResult(io.StringIO())
    suite.run(result)
    records = [(tid, outcome, err, 0.0) for tid, outcome, err in result.records]
    seen = {tid for tid, _outcome, _err in result.records}
    for test_id in test_ids:
        if test_id not in seen:
            records.append((test_id, "error", "test produced no outcome", 0.0))
    return records


def _flatten(suite, out):
    for item in suite:
        if isinstance(item, unittest.TestSuite):
            _flatten(item, out)
        else:
            out.append(item)


def _class_tasks(suite):
    tests = []
    _flatten(suite, tests)
    grouped = {}
    order = []
    for test in tests:
        key = (type(test).__module__, type(test).__qualname__)
        if key not in grouped:
            grouped[key] = []
            order.append(key)
        grouped[key].append(test.id())
    return [(key, grouped[key]) for key in order]


def _duration_hints(timing_json: str) -> dict:
    """Map test-method suffix -> seconds from a prior timing JSON."""
    hints = {}
    try:
        data = json.loads(Path(timing_json).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return hints
    for entry in data.get("durations", []):
        # Entry names look like: "test_x (mod.Class.test_x)".
        name = str(entry.get("test", ""))
        suffix = name.split("(", 1)[-1].rstrip(")").strip()
        if suffix:
            hints[suffix] = float(entry.get("dur", 0.0))
    return hints


def _serial(start_dir: str) -> int:
    suite = unittest.TestLoader().discover(start_dir)
    result = unittest.TextTestRunner(verbosity=1).run(suite)
    return 0 if result.wasSuccessful() else 1


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--start-dir", default="tests/parity")
    parser.add_argument("--top-level", default=None)
    parser.add_argument("--jobs", type=int, default=None)
    parser.add_argument("--timing-json", default=None)
    parser.add_argument("--out-json", default=None,
                        help="write {test_id: outcome} JSON for equivalence checks")
    args = parser.parse_args(argv)

    jobs = args.jobs if args.jobs and args.jobs >= 1 else default_jobs()
    if jobs <= 1:
        return _serial(args.start_dir)

    top_level = args.top_level or args.start_dir
    top_abs = str((ROOT / top_level).resolve()) if not os.path.isabs(top_level) else top_level
    if top_abs not in sys.path:
        sys.path.insert(0, top_abs)
    suite = unittest.TestLoader().discover(args.start_dir, top_level_dir=top_level)
    tasks = _class_tasks(suite)
    total = sum(len(ids) for _key, ids in tasks)
    if total == 0:
        print("Ran 0 tests in 0.000s", file=sys.stderr)
        print("OK", file=sys.stderr)
        return 0

    if args.timing_json:
        hints = _duration_hints(args.timing_json)

        def class_seconds(task):
            return sum(hints.get(tid, 0.0) for tid in task[1])

        tasks.sort(key=class_seconds, reverse=True)

    started = time.perf_counter()
    records = []
    try:
        with Pool(jobs, initializer=_worker_init, initargs=(top_abs,)) as pool:
            for batch in pool.imap_unordered(_run_class, tasks, chunksize=1):
                records.extend(batch)
    except Exception:
        # Fail open to the serial runner: never fabricate a pass.
        traceback.print_exc()
        return _serial(args.start_dir)
    wall = time.perf_counter() - started

    outcomes = {}
    for tid, outcome, err, _dur in records:
        outcomes[tid] = (outcome, err)
    if args.out_json:
        payload = {tid: outcome for tid, (outcome, _err) in sorted(outcomes.items())}
        payload["__wall_s__"] = round(wall, 3)
        Path(args.out_json).write_text(json.dumps(payload, indent=1), encoding="utf-8")
    failures = sorted(t for t, (o, _e) in outcomes.items() if o == "fail")
    errors = sorted(t for t, (o, _e) in outcomes.items() if o == "error")
    skipped = sorted(t for t, (o, _e) in outcomes.items() if o == "skip")

    for tid in failures + errors:
        outcome, err = outcomes[tid]
        label = "FAIL" if outcome == "fail" else "ERROR"
        print(f"\n{label}: {tid}", file=sys.stderr)
        print(err, file=sys.stderr)

    print(f"\nRan {total} tests in {wall:.3f}s", file=sys.stderr)
    ok = not failures and not errors and len(outcomes) == total
    if ok:
        suffix = f" (skipped={len(skipped)})" if skipped else ""
        print(f"OK{suffix}", file=sys.stderr)
    else:
        parts = []
        if failures:
            parts.append(f"failures={len(failures)}")
        if errors:
            parts.append(f"errors={len(errors)}")
        if skipped:
            parts.append(f"skipped={len(skipped)}")
        if len(outcomes) != total:
            parts.append(f"missing={total - len(outcomes)}")
        print(f"FAILED ({', '.join(parts)})", file=sys.stderr)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
