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

## 7. Addendum 2026-12-11 — parity-speed branch (`wt/parity-speed`, `[V]`)

Re-measured on base `56651c5` (688 tests; host loadavg ~4–6 from
concurrent lanes during runs, 16 cores; repo on btrfs
`/dev/mapper/root`, `/tmp` is tmpfs with ~27 GiB free). Profile of
the serial baseline: wall 123.6 s, user CPU 119.4 s / sys 2.9 s
(CPU-bound, not I/O- or spawn-wait-bound); 859 subprocess spawns
totalling 67.5 s of wait, dominated by 151 `python3` tool
invocations (64.9 s); `git log` was 152 spawns / 0.8 s, `git
cat-file` 433 / 0.6 s, `cargo` 4 / 1.0 s; full discover+import of
all 688 tests costs 0.16 s once per process.

### Before / after

| Run | Wall | Tests | Result |
|---|---:|---:|---|
| Serial baseline (`56651c5`) | 123.6 s | 688 | OK (4 skipped) |
| Serial after steps A+C | 122.0 s | 688 | OK (4 skipped) |
| Parallel cap 4, run 1 | 52.2 s | 688 | OK (4 skipped) |
| Parallel cap 4, run 2 | 52.3 s | 688 | OK (4 skipped) |
| Parallel cap 4, run 3 | 51.6 s | 688 | OK (4 skipped) |
| Parallel cap 4, +4 CPU hogs | 62.6 s | 688 | OK (4 skipped) |

Steps: **A** batched git snapshot — one streaming `git log` walk
for all doc dates in `audit_docs_index` (0.73 s → 0.04 s, 0
mismatches vs per-file calls) and one `cat-file --batch-check`
for all SHA resolutions in `audit_commit_refs` (+ handoff callers;
0/241 mismatches), `--no-optional-locks` on new read-only calls.
**C** capped parallel runner `tools/run_parity_tests.py` (cap
`min(cores/2, 4)`, class-grouped tasks, dynamic scheduling with
optional slowest-first hints, niced workers, fail-open to serial
on any pool anomaly), wired into the scorecard `parity_tests`
check. **B** assessed with no safe wins left (coverage-matrix
already shares one report; remaining duplicates are distinct
CLI-vs-API and determinism paths). **D** already landed upstream
(hermetic one-report dashboard write test, G6-6). **E/F**
assessed no-ops here: `/tmp` is already tmpfs, cargo spawns are
1.0 s total (no `CARGO_TARGET_DIR` needed), content-hash caching
unnecessary at this wall time. `git commit-graph write` remains a
proposal only (shared `.git` writes contend with concurrent
lanes). Proposal only: scorecard stages (fmt/clippy/cargo/
parity/freshness) could overlap as independent subprocesses, but
are not overlapped here to keep failure attribution identical.

Remaining slowest (serial durations after A+C): freshness pair
25.5 s + 25.2 s (in-process and CLI regeneration paths — both
assertions kept), docs-index shape 17.9 s, coverage-matrix
baseline 6.9 s, display-coverage baselined 6.3 s; everything
else ≤3.2 s. Under the parallel runner these overlap.

Equivalence: test names and outcomes identical before/after
(688/688, serial and parallel vs baseline JSON). Mutation proofs
all went RED as required: stale generated doc, all-None batched
dates (serial and through the parallel runner), broken md link.
Cascade gating unchanged (fail-open opt-in already in tree);
no test, assertion, or baseline was removed or weakened.
**[V]** offline only; no VM/hardware execution. **[A]**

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
