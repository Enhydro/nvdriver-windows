# Generated Docs Refresh (P4-24)

Evidence tags: `[A]` static generator output, `[V]` offline test
verification. Every regenerated doc below was produced by its
generator script only — no hand edits to generated files.

## 2026-12-17 — Composition-landing regen at a7e045a7

Regenerated the 17 stale generated audit docs on composition tip
`a7e045a7` with each generator under the heavy lock
(`TMPDIR=/home/pepe/.cache/tmp-gate flock ~/.cache/nvdriver-heavy.lock nice -n 10`),
no `--write-baseline`, no baseline edits, all shrink-only audits
`new=0`. The other generated docs were left untouched. **[A][V]**

| Doc | Generator command |
|---|---|
| `docs/WDDM_STUB_INVENTORY.md` | `python3 tools/audit_wddm_stubs.py --markdown docs/WDDM_STUB_INVENTORY.md` |
| `docs/DISPLAY_DDI_AUDIT.md` | `python3 tools/audit_display_ddis.py --markdown docs/DISPLAY_DDI_AUDIT.md` |
| `docs/CPL_ABI_COVERAGE.md` | `python3 tools/audit_cpl_abi.py --markdown docs/CPL_ABI_COVERAGE.md` |
| `docs/KLOG_TAGS.md` | `python3 tools/audit_klog_tags.py --markdown docs/KLOG_TAGS.md` |
| `docs/MODEL_WIRING_AUDIT.md` | `python3 tools/audit_model_wiring.py --markdown docs/MODEL_WIRING_AUDIT.md` |
| `docs/KERNEL_STACK_FRAMES.md` | `python3 tools/audit_kernel_stack_frames.py --markdown docs/KERNEL_STACK_FRAMES.md` |
| `docs/BLOCKING_CALLS_AUDIT.md` | `python3 tools/audit_blocking_calls.py --markdown docs/BLOCKING_CALLS_AUDIT.md` |
| `docs/KLOG_BUDGET.md` | `python3 tools/audit_klog_budget.py --markdown docs/KLOG_BUDGET.md` |
| `docs/TEST_COVERAGE_MATRIX.md` | `python3 tools/audit_test_coverage_matrix.py --markdown docs/TEST_COVERAGE_MATRIX.md` |
| `docs/UNSAFE_SAFETY_AUDIT.md` | `python3 tools/audit_unsafe_safety.py --markdown docs/UNSAFE_SAFETY_AUDIT.md` |
| `docs/DISPLAY_TEST_COVERAGE_AUDIT.md` | `python3 tools/audit_display_test_coverage.py --markdown docs/DISPLAY_TEST_COVERAGE_AUDIT.md` |
| `docs/PCI_BUS_TOUCH_AUDIT.md` | `python3 tools/audit_pci_bus_touch.py --markdown docs/PCI_BUS_TOUCH_AUDIT.md` |
| `docs/DEBUG_BREAK_AUDIT.md` | `python3 tools/audit_debug_break_sites.py --markdown docs/DEBUG_BREAK_AUDIT.md` |
| `docs/KMD_WIRING_READINESS.md` | `python3 tools/audit_kmd_readiness.py --markdown docs/KMD_WIRING_READINESS.md` |
| `docs/IRQL_AUDIT.md` | `python3 tools/audit_irql_docs.py --markdown docs/IRQL_AUDIT.md` |
| `docs/SYNTHETIC_EVENTS_AUDIT.md` | `python3 tools/audit_synthetic_events.py --markdown docs/SYNTHETIC_EVENTS_AUDIT.md` |
| `docs/DMA_ALLOCATION_AUDIT.md` | `python3 tools/audit_dma_allocation.py --markdown docs/DMA_ALLOCATION_AUDIT.md` |

## 2026-12-16 — Display blocking baseline shrink

Shrank `tools/blocking_baseline.json` via its sanctioned generator
(`python3 tools/audit_blocking_calls.py --write-baseline`) after the
WI-0/C1 colorimetry and gamma seats became honest `NOT_SUPPORTED`
handlers: the two stale `stub_success_no_signal` baseline keys
(`dxgk_ddi_set_target_adjusted_colorimetry`,
`dxgk_ddi_set_target_gamma`) were removed by the tool (15 → 13 entries;
`handlers=119 findings=13 baselined=13 new=0 stale_baseline=0`).
Regenerated `docs/BLOCKING_CALLS_AUDIT.md` with the same tool's
`--markdown` path; no baseline entries were hand-edited. **[A][V]**

| Doc | Generator command | Result |
|---|---|---|
| `docs/BLOCKING_CALLS_AUDIT.md` | `python3 tools/audit_blocking_calls.py --write-baseline --markdown docs/BLOCKING_CALLS_AUDIT.md` | 13 findings baselined, 0 new, 0 stale |

## 2026-12-16 — Display test-split audit support

Split `src/nvidia/tests/display_wiring_pins.rs` into WI modules under
`src/nvidia/tests/display_wiring_pins/` and
`src/nvidia/src/gpu/display/vrr_range_model/tests.rs` into sibling
modules under `vrr_range_model/tests/` with shared fixtures (assertions
unchanged; pure moves/splits). Extended `tools/audit_test_coverage_matrix.py`
and `tools/audit_display_test_coverage.py` so `*/tests/**/*.rs` sibling
test modules are folded as test companions, not production module rows,
and scanned as display test code; regenerated the three affected docs
with their generators only. Baselines unchanged (test coverage known=2
new=0; display coverage 881/881, 0 new). **[A][V]**

| Doc | Generator command | Result |
|---|---|---|
| `docs/KERNEL_STACK_FRAMES.md` | `python3 tools/audit_kernel_stack_frames.py --markdown docs/KERNEL_STACK_FRAMES.md` | 260 → 265 files scanned, 0 findings, 0 new |
| `docs/TEST_COVERAGE_MATRIX.md` | `python3 tools/audit_test_coverage_matrix.py --markdown docs/TEST_COVERAGE_MATRIX.md` | 166 modules; `vrr_range_model` unit tests 6 → 16 (split sibling modules folded); no new gaps |
| `docs/DISPLAY_TEST_COVERAGE_AUDIT.md` | `python3 tools/audit_display_test_coverage.py --markdown docs/DISPLAY_TEST_COVERAGE_AUDIT.md` | 881/881 pub fns covered, 0 new |

## 2026-12-16 — Display Phase A (WI-0..WI-11 store slices)

Regenerated every freshness-registered generated doc with its own
`tools/*.py` generator after the display store wiring landed
(`docs/DISPLAY_WIRING.md`); no baselines were expanded and freshness is
clean (20/20 checked docs fresh). Generated diffs are line-reference,
tag-dictionary, model-wiring status (`WIRED=4 PARTIAL=31 UNWIRED=33`),
and coverage/audit table updates only. **[A][V]**

| Doc | Generator command | Result |
|---|---|---|
| `docs/MODEL_WIRING_AUDIT.md` | `python3 tools/audit_model_wiring.py --markdown docs/MODEL_WIRING_AUDIT.md` | 68 models: WIRED 4, PARTIAL 31, UNWIRED 33; touched display models reference-counted honestly |
| `docs/KLOG_TAGS.md` | `python3 tools/audit_klog_tags.py --markdown docs/KLOG_TAGS.md` | Unique tags 345 / sites 448; 0 violations (adds KdNoGam/KdNoCol/KdHpdFs/KdNoInt) |
| `docs/DISPLAY_DDI_AUDIT.md` | `python3 tools/audit_display_ddis.py --markdown docs/DISPLAY_DDI_AUDIT.md` | 35/35 wired; line/call-count shifts only |
| `docs/KERNEL_STACK_FRAMES.md`, `docs/IRQL_AUDIT.md`, `docs/UNSAFE_SAFETY_AUDIT.md`, `docs/BLOCKING_CALLS_AUDIT.md`, `docs/KLOG_BUDGET.md`, `docs/SYNTHETIC_EVENTS_AUDIT.md`, `docs/GATE_ISOLATION_AUDIT.md`, `docs/PCI_BUS_TOUCH_AUDIT.md`, `docs/DEBUG_BREAK_AUDIT.md` | each generator with `--markdown docs/<name>.md` | all PASS, zero new findings/violations vs shrink-only baselines |
| `docs/TEST_COVERAGE_MATRIX.md`, `docs/DISPLAY_TEST_COVERAGE_AUDIT.md` | `audit_test_coverage_matrix.py --markdown ...`, `audit_display_test_coverage.py --markdown ...` | 63 files / 879 pub fns covered, 0 new gaps |
| `docs/WDDM_STUB_INVENTORY.md`, `docs/CPL_ABI_COVERAGE.md`, `docs/UMD_ABI_AUDIT.md`, `docs/UNLOCK_PARITY_AUDIT.md`, `docs/ARCH_MATRIX_AUDIT.md`, `docs/KMD_WIRING_READINESS.md` | each generator as registered | PASS; line-reference updates only |

## 2026-12-16 — DMA allocation audit (DMA wiring Step 1)

Registered `docs/DMA_ALLOCATION_AUDIT.md` (new in DMA wiring Step 1):
generated by `tools/audit_dma_allocation.py`, freezing the KMD's raw-Mm
DMA and `DmaAllocation::alloc_*` inventory against the shrink-only
`tools/dma_allocation_baseline.json` (scorecard check #38, WARN-only
while the baseline is absent). Fresh at registration — regeneration
byte-identical. **[A][V]**

| Doc | Generator command | Before → After (key numbers) | Changed |
|---|---|---|---|
| `docs/DMA_ALLOCATION_AUDIT.md` | `python3 tools/audit_dma_allocation.py --markdown docs/DMA_ALLOCATION_AUDIT.md` | New in DMA wiring Step 1 (26 files, 90 sites: 13 raw-Mm declarations/imports/uses + 77 `DmaAllocation::alloc_*` call sites, all baselined, 0 new); registered in the freshness gate in Step 1 | Fresh at registration — regeneration byte-identical |

## 2026-12-16 — Pure MDL/ADL -> SG adapter (DMA wiring Step 3)

Regenerated the test-coverage matrix after adding the pure adapter
submodule (`adapter.rs` + `adapter/engine.rs`), its 5 unit tests, and
the `fuzz_dma_adapter.rs` differential test. The new submodule rows are
fuzz/diff-covered and the shrink-only baseline remains at 2 modules
(`no_fuzz_diff` unchanged). **[A][V]**

| Doc | Generator command | Before → After (key numbers) | Changed |
|---|---|---|---|
| `docs/TEST_COVERAGE_MATRIX.md` | `python3 tools/audit_test_coverage_matrix.py --markdown docs/TEST_COVERAGE_MATRIX.md` | `dma_sg_iommu_model` unit tests 9 → 14; modules 144 → 146 (new `adapter`/`engine` rows, integration + fuzz/diff yes); `no_fuzz_diff` 2 → 2 | Yes — new submodule rows + test count |
| `docs/KERNEL_STACK_FRAMES.md` | `python3 tools/audit_kernel_stack_frames.py --markdown docs/KERNEL_STACK_FRAMES.md` | Files scanned 225 → 227 (new `adapter.rs`/`engine.rs` core files); 0 findings, 0 new | Yes — scanned-file count only |
## 2026-12-16 — ReBAR BAR_SIZE bit-13 fail-closed (OPEN Q1)

Regenerated the registered test-coverage matrix after adding the
OPEN-Q1 fail-closed path and regressions to `gpu::rebar_model` (control
bit 13 set ⇒ `Unknown(RebarError::BarSizeBit13Set)`; bit 13 clear
unchanged). Generated by the script only. **[A]**

| Doc | Generator command | Result | Changed |
|---|---|---|---|
| `docs/TEST_COVERAGE_MATRIX.md` | `python3 tools/audit_test_coverage_matrix.py --markdown docs/TEST_COVERAGE_MATRIX.md` | 145 modules; `rebar_model` row unit tests 19 -> 23 (4 new bit-13 regressions); no-fuzz baseline unchanged (2), new gaps 0 | Yes — `rebar_model` unit count only |

## 2026-12-16 — MCDM compute-only caps model

Regenerated the registered test-coverage matrix after adding the pure
unwired `fill_driver_caps_compute_only()` caps writer and the remaining
offset pin tests in `src/nvidia/src/rmapi/mod.rs`. Generated by the
script only. **[A]**

| Doc | Generator command | Result | Changed |
|---|---|---|---|
| `docs/TEST_COVERAGE_MATRIX.md` | `python3 tools/audit_test_coverage_matrix.py --markdown docs/TEST_COVERAGE_MATRIX.md` | 145 modules; `rmapi` row unit tests 19 -> 23 (4 new caps tests); no-fuzz baseline unchanged (2), new gaps 0 | Yes — `rmapi` unit count only |
| `docs/DISPLAY_DDI_AUDIT.md` | `python3 tools/audit_display_ddis.py --markdown docs/DISPLAY_DDI_AUDIT.md` | 35/35 slots wired unchanged; mechanical `rmapi/mod.rs` line refs shifted by the new caps code; `VSync`/`SupportPerEngineTdr`/`WDDMVersion` occurrence counts follow the new comments/tests | Yes — rmapi line refs and occurrence counts |
| `docs/CPL_ABI_COVERAGE.md` | `python3 tools/audit_cpl_abi.py --markdown docs/CPL_ABI_COVERAGE.md` | 41 IDs, counts unchanged; two `rmapi/mod.rs` line refs shifted | Yes — line refs only |

## 2026-12-16 — Resizable BAR step-1 decoder

Regenerated the registered generated docs after adding the pure
`rebar_model` decoder (`src/nvidia/src/gpu/rebar_model.rs`, decoder
only, no caller), its sibling unit tests
(`src/nvidia/src/gpu/rebar_model/tests.rs`), and `fuzz_rebar_model`
suite. Every doc below was produced by its generator script only; no
hand edits to generated files. **[A]**

| Doc | Generator command | Result | Changed |
|---|---|---|---|
| `docs/MODEL_WIRING_AUDIT.md` | `python3 tools/audit_model_wiring.py --markdown docs/MODEL_WIRING_AUDIT.md` | 62 models (was 61): WIRED 3, PARTIAL 25, UNWIRED 34; new `rebar_model` UNWIRED row (surface 17, 0 call sites) | Yes — totals + new model section |
| `docs/TEST_COVERAGE_MATRIX.md` | `python3 tools/audit_test_coverage_matrix.py --markdown docs/TEST_COVERAGE_MATRIX.md` | 145 modules (was 144); new `rebar_model` row 19 unit, integration/fuzz yes; no-fuzz baseline unchanged (2), new gaps 0 | Yes — summary counts + new row |
| `docs/KERNEL_STACK_FRAMES.md` | `python3 tools/audit_kernel_stack_frames.py --markdown docs/KERNEL_STACK_FRAMES.md` | 227 files scanned (was 225), 0 findings, baseline unchanged | Yes — file count only |

## 2026-12-12 — G5-2 publisher/ack model

Regenerated the registered stack-frame, test-coverage, and display-test
coverage reports after adding the pure `evo_publish_ack` model and its
contract test. All three audits report zero new findings; freshness is
clean (20/20 registered docs). **[A][V]**

| Doc | Generator command | Result | Changed |
|---|---|---|---|
| `docs/KERNEL_STACK_FRAMES.md` | `python3 tools/audit_kernel_stack_frames.py --markdown docs/KERNEL_STACK_FRAMES.md` | 210 files, 0 findings, 0 new | Yes — line references only |
| `docs/TEST_COVERAGE_MATRIX.md` | `python3 tools/audit_test_coverage_matrix.py --markdown docs/TEST_COVERAGE_MATRIX.md` | Coverage matrix regenerated; no new coverage gaps | Yes — new display model/test row |
| `docs/DISPLAY_TEST_COVERAGE_AUDIT.md` | `python3 tools/audit_display_test_coverage.py --markdown docs/DISPLAY_TEST_COVERAGE_AUDIT.md` | 763/763 public functions covered on the CP-only base, 0 new | Yes — display test inventory |

Erratum (Helper-1, batch gate): `docs/GATE_LEDGER.md` moved from the
freshness-checked registry to `UNCHECKABLE_DOCS` as a volatile
snapshot — it audits HANDOFF.md evidence tags, which are edited
continuously, so every handoff commit stale-dated it (same precedent
as `HANDOFF_STRUCTURE_AUDIT.md`). Regenerate on demand with
`python3 tools/audit_gate_ledger.py --markdown docs/GATE_LEDGER.md`;
scorecard check #37 still validates the tree vs
`tools/gate_ledger_baseline.json` independently. **[A][V]**

## 2026-12-11 — Gate ledger packet hook (H2-4)

Regenerated `docs/GATE_LEDGER.md` after adding the
`gate6_claim_without_packet` check (H2-4): baseline unchanged at 7
registration debts (zero gate-6 done-claims in the scanned docs
today). **[A][V]**

| Doc | Generator command | Before → After (key numbers) | Changed |
|---|---|---|---|
| `docs/GATE_LEDGER.md` | `python3 tools/audit_gate_ledger.py --markdown docs/GATE_LEDGER.md` | 34 sites / 7 violations baselined → 34 sites / 7 violations baselined (new check dormant until a packet-backed claim exists) | Yes — check description only |

## 2026-12-11 — Gate parity/acceptance ledger (H2-3)

Registered `docs/GATE_LEDGER.md` (new in H2-3, Orch-Helper-2): generated
by `tools/audit_gate_ledger.py` (gate-claim docs vs HANDOFF evidence
tags; baseline `tools/gate_ledger_baseline.json`, shrink-only, 7
existing debts baselined at registration). Fresh at registration —
regeneration byte-identical after the baseline write. **[A][V]**

| Doc | Generator command | Before → After (key numbers) | Changed |
|---|---|---|---|
| `docs/GATE_LEDGER.md` | `python3 tools/audit_gate_ledger.py --markdown docs/GATE_LEDGER.md` | New in H2-3 (34 sites, 7 violations all baselined: `pass_without_vm_h_evidence` §0a177/§0a179, `h_claim_on_vm_run` ×2 docs, `on_hardware_without_h` ×3 docs); registered in the freshness gate in H2-3 | Fresh at registration — regeneration byte-identical |

## 2026-12-11 — Gate-selector isolation and pushbuffer aperture

Regenerated `KLOG_TAGS.md`, `MODEL_WIRING_AUDIT.md`, `KLOG_BUDGET.md`,
and `GATE_ISOLATION_AUDIT.md` after the deny-only G5 selector and gate
isolation checks changed. Freshness is clean (17 registered docs, no
stale docs); strict gate isolation reports zero new violations. The
generated diffs are source/tag and line-reference updates. **[A][V]**

## 2026-12-11 — GetScanLine observability and no-fake-vblank candidate

Regenerated the registered audit docs after adding the throttled `ScanC`
GetScanLine counter and `QcfC` QueryCurrentFence counter. The freshness
audit reports all 15 registered docs fresh; the strict klog-budget audit
reports `new=0`; unsafe, IRQL, and blocking audits also report no new
baseline entries. The generated diffs are line-reference and tag updates;
no baselines were expanded. **[A][V]**

**No new red/failing items and no regressions:** all eight regenerated
audits still report PASS, and a per-handler comparison of
`WDDM_STUB_INVENTORY.md` before/after shows **zero classification
changes** (none of the 56 `implemented` DDIs became a stub). Deltas
are line-reference shifts from concurrent `kernel-wddm` edits, the
klog tag churn noted below, and docs-link growth from new docs.

| Doc | Generator command | Before → After (key numbers) | Changed |
|---|---|---|---|
| `docs/WDDM_STUB_INVENTORY.md` | `python3 tools/audit_wddm_stubs.py --markdown docs/WDDM_STUB_INVENTORY.md` | 90 handlers: implemented 56 → 56, trivial_noop 21 → 21, logging_or_partial 10 → 10, not_supported 3 → 3; PCI 95/95 matched → 95/95 | Yes — handler `file:line` refs only; classifications verified identical per handler |
| `docs/DISPLAY_DDI_AUDIT.md` | `python3 tools/audit_display_ddis.py --markdown docs/DISPLAY_DDI_AUDIT.md` | Slots 35 wired=35 null=0 → 35 wired=35 null=0; NotifyInterrupt sites 1@3463 → 1@3578; NotifyDpc 1@5046 → 1@5230; VSync timer 1@2412 → 1@2449; `FlipCaps` occurrences 1 → 2, `PresentationCaps` 0 → 1 (rmapi), `SupportPerEngineTdr` still 0 | Yes — line refs + caps occurrence counts |
| `docs/UMD_ABI_AUDIT.md` | `python3 tools/audit_umd_abi.py --markdown` (stdout redirected to file) | PASS 10/10 → PASS 10/10; slots 150 → 150; `OpenAdapter10_2` at `lib.rs:25` → `lib.rs:30` | Yes — 1 line (export line shift) |
| `docs/UNLOCK_PARITY_AUDIT.md` | `python3 tools/audit_unlock_parity.py --markdown` (stdout redirected to file) | PASS 4/4 → PASS 4/4 | No — byte-identical regeneration |
| `docs/ARCH_MATRIX_AUDIT.md` | `python3 tools/audit_arch_matrix.py --markdown` (stdout redirected to file) | PASS, 11/11 families, PCI 95/95 → identical | No — byte-identical regeneration |
| `docs/CPL_ABI_COVERAGE.md` | `python3 tools/audit_cpl_abi.py --markdown docs/CPL_ABI_COVERAGE.md` | 41 IDs; codecs 13 → 13; CPL invokes 13 → 13; fully covered 11 → 11; kernel-handled 41 → 41; gaps codec_missing 28 → 28, cpl_missing 28 → 28, kernel_missing 0 → 0 | Yes — CPL invoke line refs only (+6 in `backend.rs`), counts unchanged |
| `docs/KLOG_TAGS.md` | `python3 tools/audit_klog_tags.py --markdown docs/KLOG_TAGS.md` | Unique tags 311 → 310; sites 369 → 368; long (>8B) tags 69 → 67; 8B collisions 5 → 5; check violations 0 → 0 | Yes — tags `ForeignFl`/`ForeignPd` removed, `CtrlInt3` added (net −1 unique / −1 site) |
| `docs/HANDOFF_STRUCTURE_AUDIT.md` | `python3 tools/audit_handoff_structure.py --markdown` (stdout redirected to file) | New: FAIL ordering (entries=157, duplicates=0, out_of_order=3, unnumbered=3), unresolved refs 22/26, unknown tags=1, `[VM]`/`[H]` violations=67, weak claims=41 | New file |
| `docs/PARITY_STATUS.md` | `python3 tools/generate_parity_dashboard.py --write docs/PARITY_STATUS.md` | Overall PASS 10/10 → PASS 10/10; Docs Links files 26 checked 35 → files 30 checked 95, broken 0 → 0; Klog Tags unique 309 sites 367 → 310 / 368; other 8 section summaries unchanged | Yes — regenerated last, reflects all rows above |
| `docs/MODEL_WIRING_AUDIT.md` | `python3 tools/audit_model_wiring.py --markdown docs/MODEL_WIRING_AUDIT.md` | New in D6 (22 models: WIRED 0, PARTIAL 3, UNWIRED 19); refreshed at `b830832` (24 models: WIRED 0, PARTIAL 3, UNWIRED 21); registered in the freshness gate in D7 | Fresh at registration — regeneration byte-identical |
| `docs/KMD_WIRING_READINESS.md` | `python3 tools/audit_kmd_readiness.py --markdown docs/KMD_WIRING_READINESS.md` | New in D8 (40 items: READY_TO_WIRE 24, NEEDS_WDK_PROBE 11, NEEDS_HARDWARE_GATE 5; unknown 0, missing-in-dxgk 0); registered in the freshness gate in D9 | Fresh at registration — regeneration byte-identical |
| `docs/IRQL_AUDIT.md` | `python3 tools/audit_irql_docs.py --markdown docs/IRQL_AUDIT.md` | New in D13 (18 files scanned, 103 gaps all `missing_irql_doc`, 0 new vs `tools/irql_baseline.json`, 0 paged-call findings); registered in the freshness gate in D13 | Fresh at registration — regeneration byte-identical |
| `docs/KERNEL_STACK_FRAMES.md` | `python3 tools/audit_kernel_stack_frames.py --markdown docs/KERNEL_STACK_FRAMES.md` | New in D14 (0 findings at >768 B/>1024 B, empty baseline `tools/stack_frame_baseline.json`); registered in the freshness gate by the orchestrator | Fresh at registration — regeneration byte-identical |
| `docs/BLOCKING_CALLS_AUDIT.md` | `python3 tools/audit_blocking_calls.py --markdown docs/BLOCKING_CALLS_AUDIT.md` | New in D16 (static blocking-behavior audit vs `tools/blocking_baseline.json`, may only shrink); registered by the orchestrator | Fresh at registration — regeneration byte-identical |
| `docs/KLOG_BUDGET.md` | `python3 tools/audit_klog_budget.py --markdown docs/KLOG_BUDGET.md` | New in D15 (klog pressure audit vs `tools/klog_budget_baseline.json`, may only shrink); registered by the orchestrator | Fresh at registration — regeneration byte-identical |
| `docs/TEST_COVERAGE_MATRIX.md` | `python3 tools/audit_test_coverage_matrix.py --markdown docs/TEST_COVERAGE_MATRIX.md` | New in P-Muse-17 (per-module test-coverage matrix vs `tools/test_coverage_baseline.json`, may only shrink); registered by the orchestrator | Fresh at registration — regeneration byte-identical |
| `docs/UNSAFE_SAFETY_AUDIT.md` | `python3 tools/audit_unsafe_safety.py --markdown docs/UNSAFE_SAFETY_AUDIT.md` | New in P-Muse-15 (unsafe-site SAFETY coverage vs `tools/unsafe_safety_baseline.json`, may only shrink); registered in the freshness gate by the orchestrator | Fresh at registration — regeneration byte-identical |
| `docs/DISPLAY_TEST_COVERAGE_AUDIT.md` | `python3 tools/audit_display_test_coverage.py --markdown docs/DISPLAY_TEST_COVERAGE_AUDIT.md` | New in D17-ext (unit-test coverage of pure display models vs `tools/display_test_coverage_baseline.json`, shrink-only); registered in the freshness gate by the orchestrator | Fresh at registration — regeneration byte-identical |
| `docs/PCI_BUS_TOUCH_AUDIT.md` | `python3 tools/audit_pci_bus_touch.py --markdown docs/PCI_BUS_TOUCH_AUDIT.md` | New in D18 (outside-our-device PCI/bus touch audit vs `tools/pci_bus_touch_baseline.json`, shrink-only; 2 baselined SecondaryBusReset bits in pci.rs FLR priority selection); registered in the freshness gate in D18 | Fresh at registration — regeneration byte-identical |
| `docs/DEBUG_BREAK_AUDIT.md` | `python3 tools/audit_debug_break_sites.py --markdown docs/DEBUG_BREAK_AUDIT.md` | New in D20 (debug-break/halt-hazard audit vs `tools/debug_break_baseline.json`, shrink-only; 1 baselined poll-12 DbgBreakPoint in QueryAdapterInfo); registered in the freshness gate in D20 | Fresh at registration — regeneration byte-identical |
| `docs/SYNTHETIC_EVENTS_AUDIT.md` | `python3 tools/audit_synthetic_events.py --markdown docs/SYNTHETIC_EVENTS_AUDIT.md` | New in D17 (3 notify sites classified: 1 hardware-sourced DMA, 1 allowlisted display-only vsync, 1 DPC trace; 0 violations vs empty `tools/synthetic_events_baseline.json`) | Fresh at registration — regeneration byte-identical |
| `docs/GATE_ISOLATION_AUDIT.md` | `python3 tools/audit_gate_isolation.py --markdown docs/GATE_ISOLATION_AUDIT.md` | New in D17 (gate dominance holds today; no 4a candidate present yet, check arms itself when 4a lands; 0 violations vs empty `tools/gate_isolation_baseline.json`) | Fresh at registration — regeneration byte-identical |

Notes:

- The `FlipCaps`/`PresentationCaps` occurrence increases in
  `DISPLAY_DDI_AUDIT.md` are mechanical token counts in
  `src/nvidia/src/rmapi/mod.rs` (`[A]`), not a claim about reported
  caps values at runtime.
- `PARITY_STATUS.md` Klog Tags now agrees with `KLOG_TAGS.md`
  (310/368); the previous dashboard snapshot (309/367) predated the
  latest `kernel-wddm` tag churn.
