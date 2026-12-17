# Offline Testing (`nvdriver-windows`)

Host-only tests that require no physical GPU, no Administrator privileges, and no loaded kernel driver. Per [AGENTS.md](../AGENTS.md), every algorithm and WDDM state machine must be verified offline before loading `nvdriver_wddm.sys` in a Windows VM or on physical hardware.

---

## Planned Offline Test Layers (Phase 1–2)

1. **Shared `#![no_std]` Rust GPU Core Unit Tests (`cargo test --workspace`)**
   - Architecture detection (`PMC_BOOT_42` -> family/MMU format), MMU V1/V2/V3 page-table builders, FIFO/runlist/channel encoding, RM control table dispatch, and Fake GSP page-ring transport models (shared with [`nvdriver/nvdriver`](https://github.com/nvdriver/nvdriver)).
2. **WDDM Miniport Adapter Mocks (Host-Side)**
   - Mock implementations of WDK / `dxgkrnl.sys` callback surfaces (`DxgkCb*` MMIO, DMA, interrupt queuing, VidPn topology negotiation, VidMm allocation lifecycle) so `nvdriver_wddm` state machines, error unwinding, and TDR reset logic can be unit-tested on any Linux or Windows host.
3. **PE/COFF `.sys` Binary Hygiene Gate**
   - Automated post-build static check on `nvdriver_wddm.sys` enforcing:
     - Zero unwind tables / `panic = "abort"`
     - Per-function stack frames `<= 1,024` bytes
     - Zero unintended SIMD/x87 instructions in kernel paths
     - No unexpected CRT or pageable-only imports in non-pageable sections
4. **Oracle Vectors (`*_vectors.rs`)**
   - Recorded outputs from stock driver disassembly/emulation oracles. Any disagreement between Rust output and an oracle vector fails the test and indicates a parity bug to investigate via REA.
   - **`[A]` Drift-guard pattern for future goldens:** name the generator
     and regeneration command in the file header, add a checked-in
     drift test using the `check_vectors_fresh` pattern in
     [`src/nvidia/tests/fuzz_gate5_journal.rs`](../src/nvidia/tests/fuzz_gate5_journal.rs)
     (committed bytes must equal generator output exactly), and justify
     any vector change with an REA note citing the open-source
     derivation. Never hand-edit vectors to make a test pass; shared
     Rust/Python mirrors fail in either direction.

---

## Running Offline Checks

Once the Cargo workspace lands in Phase 1:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

### Fast gate vs full gate (binding lane rule, 2026-12-11)

**[A]** Lanes do **not** run the full parity scorecard per ticket
under load — it takes 15–20 min when several lanes share the
host, and the landing helpers run one full gate per batch.
Use the fast gate on your lane; run the scorecard only as
follows:

| Gate | Command | When |
|---|---|---|
| Fast (lane, required) | `cargo fmt --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test --workspace` (grep output for stack overflow); audits relevant to touched files; docs freshness/links if docs touched | every ticket, before reporting |
| Skip-cargo scorecard | `NVDRIVER_PARITY_TIMEOUT_S=1800 python3 tools/run_offline_parity_checks.py --skip-cargo` | lane changed `tools/` or `tests/parity/` and a scorecard-shaped check is needed (landing gate still runs the full one) |
| Full gate (landing) | `python3 tools/run_offline_parity_checks.py` (or `tools/validate_all.ps1` on the Windows builder) | landing helpers, per batch |

**[A]** `tools/check_fast_gate.sh [--skip-cargo] [--base REF]`
automates the lane fast gate: fmt, clippy, and workspace tests, then
only audits for files touched vs `--base` (docs links/metadata/freshness;
coverage-matrix baseline + freshness for core Rust changes; display
test coverage for display changes; clean-room sources for code/tool
changes). `--skip-cargo` skips only the cargo steps and runs the touched
audits, mirroring the scorecard skip-cargo variant; tests are in
`tests/parity/test_check_fast_gate.py`. `[V]`

**[A]** Timing context (loaded-host measurements, DS-W2 J4):
full discover was 634 tests / 1139.1 s before the G6-6 cascade
split (dashboard cascade trio alone 697 s); default discover
after the split measured 640 tests / ~286 s with cascades
skipped. Seconds budgets flap under concurrent lanes — that is
why cascades are env-gated (`NVDRIVER_PARITY_RUN_CASCADE=1`,
set by the scorecard path) instead of thresholded. Report what
you did **not** run alongside every SHA.
