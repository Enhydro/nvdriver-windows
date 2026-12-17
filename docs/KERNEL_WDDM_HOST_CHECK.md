# kernel-wddm Host Type-Check Gate

`kernel-wddm` cannot link on this (non-Windows) host, but both
feature sets fully type-check with Cargo:

```bash
cd kernel-wddm && cargo check --no-default-features   # full WDDM
cd kernel-wddm && cargo check                          # display-only (default)
```

Both end only with `error: unwinding panics are not supported
without std` — expected for a `#![no_std]`, `panic = "abort"`
crate off-target. `tools/check_kernel_wddm_host.py` automates
exactly that distinction so host-side type checking is a gate,
not folklore:

```bash
python3 tools/check_kernel_wddm_host.py            # both feature sets, 300 s each
python3 tools/check_kernel_wddm_host.py --json     # structured report
python3 tools/check_kernel_wddm_host.py --skip-run # no compile (CI smoke)
```

Pass rule per feature set: the **only** compiler errors may be
the known unwinding message (zero errors also passes). Any other
error fails with a `file:line` list parsed from Cargo's JSON
messages; warning counts are reported per feature set. Cargo is
forced offline (`CARGO_NET_OFFLINE=true`) and the existing
target directory is reused. Exit codes: `0` pass (or `--skip-run`),
`1` check failure / timeout / missing cargo, `2` missing
`kernel-wddm` tree.

## Scorecard integration

Registered as parity check **#25** (`kernel_wddm_host`) in
`tools/run_offline_parity_checks.py`. It is **WARN-only** when
total compile time exceeds 240 s or cargo is missing/times out at
the runner level, so a slow or toolchain-less host never hangs
or fails the aggregate scorecard on this gate; a fast, real
compile error still fails it. Per-feature timeouts are bounded
(300 s each in the tool, 900 s for the runner invocation).

Maintainer note: keep the known-message string in sync with
`KNOWN_UNWINDING_MESSAGE` in the tool —
`unwinding panics are not supported without std`.

Other scorecard gates follow the same registration/entry convention;
the offline Windows INF lint is check **#38** (`inf_lint`), wired
fail-closed with zero errors and documented in
[docs/INF_PACKAGING_REVIEW.md](INF_PACKAGING_REVIEW.md).
