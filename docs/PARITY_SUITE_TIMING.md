# Parity suite timing snapshot (loaded host)

**Evidence class: `[V]` measured test-run durations, `[A]` static cost
analysis.** One full run of `tests/parity` on one Linux host under
concurrent load. Nothing here was executed on a VM or on hardware.

This is a dated measurement, not a budget. Re-run the commands below before
using the numbers for a decision, because host load moves them by 2-3x.

## 1. What was run

```sh
NVDRIVER_OFFLINE_PARITY_RUNNER=1 nice -n 10 python3 -m unittest discover -s tests/parity
```

Per-test durations were collected with a `unittest.TestResult` subclass that
records `startTest`/`stopTest` (suite semantics and `setUpClass` preserved; no
test was skipped or reordered). Host state: four other
`run_offline_parity_checks.py` instances from concurrent lanes were alive, so
these are loaded-host numbers.

## 2. Totals

| Metric | Value |
|---|---|
| Tests | 634 |
| Wall clock | **1139.1 s** |
| Failures | 1 (§4) |
| Errors | 0 |
| Skipped | 1 (runner-guarded nested runner) |
| Slowest 10 share | 969.4 s (85%) |
| Slowest 3 share | 697.0 s (61%) |

## 3. Slowest tests

| # | Seconds | Test |
|---:|---:|---|
| 1 | 344.1 | `test_generate_parity_dashboard.RealRepoCliTests.test_cli_write_creates_and_updates_temp_file` (two full dashboard runs) |
| 2 | 177.3 | `test_generate_parity_dashboard.RealRepoCliTests.test_cli_json_real_repo_overall_ok` |
| 3 | 175.6 | `test_generate_parity_dashboard.RealRepoCliTests.test_cli_markdown_real_repo` |
| 4 | 73.9 | `test_audit_generated_docs_fresh.RealRepoTests.test_real_repo_all_checkable_docs_fresh` |
| 5 | 55.7 | `test_audit_generated_docs_fresh.RealRepoTests.test_cli_json_real_repo` |
| 6 | 52.6 | `test_audit_docs_index.RealRepoTests.test_real_repo_shape_and_generators` |
| 7 | 39.9 | `test_audit_test_coverage_matrix.RealRepoTests.test_internal_consistency` |
| 8 | 27.1 | `test_audit_test_coverage_matrix.RealRepoTests.test_committed_baseline_has_no_new_gaps` |
| 9 | 12.0 | `test_audit_model_wiring.RealRepoSanityTests.test_real_repo_deterministic` |
| 10 | 11.4 | `test_audit_kernel_stack_frames.RealRepoTests.test_real_repo_no_new_findings_vs_baseline` |
| 11 | 10.9 | `test_audit_kmd_readiness.RealRepoSanityTests.test_real_repo_deterministic` |
| 12 | 10.8 | `test_audit_display_test_coverage.RealRepoTests.test_real_repo_all_uncovered_baselined` |
| 13 | 6.9 | `test_audit_unlock_parity.RealRepoAndCliTests.test_cli_markdown_stdout` |
| 14 | 6.0 | `test_audit_panic_sites.AuditPanicSitesTests.test_real_repo_consistency` |
| 15 | 6.0 | `test_audit_unlock_parity.RealRepoAndCliTests.test_cli_json_real_repo` |

## 4. The one failure, and why it is structural

`test_cli_write_creates_and_updates_temp_file` writes the dashboard twice and
asserts the second file equals the first byte for byte. It failed with

```text
es=122 checked=635 broken=0   (second run)
es=121 checked=634 broken=0   (first run)
```

A document was added to the tree between the two runs (this lane added
`docs/EVIDENCE_TAG_SWEEP.md` mid-run), so the dashboard's own doc/link counts
changed. `[A]` The assertion is therefore not hermetic: any lane that adds a
doc while the suite runs makes it flap. The three dashboard tests re-run the
whole 14-auditor cascade against the live worktree, which is also what makes
them the three most expensive cases.

Not fixed here: making it hermetic means pinning the source tree or deriving
both files from one report, and both options change what the case asserts.
The owner decision is the cascade gating in §5.

## 5. Levers, largest first

1. **Gate the dashboard cascade** (in flight, G6-6): the three
   `test_generate_parity_dashboard` real-repo cases are 697 s of 1139 s. An
   env-gated opt-in (set explicitly by the scorecard path) removes them from
   the default discover without weakening the scorecard.
2. **Batch the git log in `tools/audit_docs_index.py`** `[A]`: it runs one
   `git log -1 --format=%cs` per doc, about 120 subprocess calls, which is the
   bulk of the 52.6 s case. One `git log --name-only` pass would produce the
   same data. Tool change, so left to its owner.
3. **Cache whole-tree reports inside a test module** (done here): the two
   `test_audit_test_coverage_matrix` real-repo cases scanned the same tree
   twice; they now share one report (module went from ~67 s to 23.4 s). The
   same pattern was applied to `test_audit_clean_room_sources` (12 tests,
   14.0 s). Determinism tests deliberately keep their two fresh scans.
4. **Raise the runner cap when the host is loaded**: the runner already reads
   `NVDRIVER_PARITY_TIMEOUT_S` (default 300 s). With the cascade gated and the
   caches above, the default discover on this host projects to roughly 350 s of
   the 1139 s measured, so the cap and the split have to be decided together.

## 6. Re-run

```sh
python3 - <<'PY'   # per-test timing, suite semantics preserved
import unittest, time
class R(unittest.TextTestResult):
    def __init__(self, *a, **k):
        super().__init__(*a, **k); self.t = []; self.s = 0.0
    def startTest(self, test):
        self.s = time.perf_counter(); super().startTest(test)
    def stopTest(self, test):
        self.t.append((time.perf_counter() - self.s, str(test))); super().stopTest(test)
suite = unittest.TestLoader().discover("tests/parity")
res = unittest.TextTestRunner(stream=open("/dev/null", "w"), resultclass=R).run(suite)
for dur, name in sorted(res.t, reverse=True)[:15]:
    print(f"{dur:8.1f}s {name}")
PY
```
