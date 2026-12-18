# REFACTOR-4 split plan: UMD, CPL, and oversized test files

**Status: STEP 1 PLAN ONLY — B accepted "a plan" at `d37af48c` / tree
`25d9b899`; the `AGENTS.md` pointer was removed in `f31026a6` / tree
`aad2afe8` (orchestrator adds pointers at landing). Official compose base is
`5c49ec5b` / tree `726b60bc` (Linux + full-WDDM Windows gates accepted),
composing FIX-2, ESC-A F4/F9, IMPL-2, PS5.1 and hygiene lanes. REFACTOR-3's
accepted source-pin registry (`c799db14` + docs `01fdaf04` + coverage-tool
fix `f3af97bb`) is now rebased onto `5c49ec5b` at `wt/refactor3-s2` tip
`5f7d5ea3` / tree `b7162206`, and R4's plan commits are already rebased
onto `5f7d5ea3` (current plan tip `857549c7` before this docs-only status
correction). The registry wiring for `gate5_review` and 16 pin paths check
out, and the two coverage-tooling defects are resolved by `f3af97bb`; R4
never edits the coverage tool or baseline. **STEP 2 is NOT cleared / HOLD:**
B has not cleared STEP 2 and no production or test-file splits may begin
until B states the exact STEP 2 clearance. No code moves have been made.

- **Official compose base:** `5c49ec5b8b3f47e7f320d38bb1bd602464818dad`
  / tree `726b60bcb474ed0cd9f7046d2b1cefcfd4eb79f7`.
- **Plan inventory baseline:** measured at `28381753` and re-verified
  unchanged for all 21 scoped files at official base `5c49ec5b`.
- **R3 registry rebase tip:** `5f7d5ea394b01ebe212017e2d9af2f92206e289e`
  / tree `b716220659b6bc1a7b12f9b460b67281396a889b` on official base
  `5c49ec5b` (registry check ok 56/43).
- **Worktree / branch:** `/home/pepe/nvdriver-wt/refactor4-umd-tests` on
  `wt/refactor4-umd-tests`, already rebased onto `5f7d5ea3`; plan commits
  replayed (tip `857549c7` before this docs-only status correction).
- **Evidence:** `[A]` static inventory and structural inspection only. No
  code, tests, VM, or hardware were run for this plan. All line numbers refer
  to `28381753` and were re-verified unchanged at `5c49ec5b` (and remain
  unchanged on `5f7d5ea3`); re-measure at STEP 2 clearance.

## 1. Scope and invariants

### 1.1 Scope rule

The lane owns:

1. Every `apps/nvdriver-cpl/src/**/*.rs` file of **400 or more physical
   lines** at the base revision (`json.rs` through `gui.rs`, including test
   monoliths and one large submodule, `gui/win32/proc.rs`). Four files in
   the 400–499 line band are included because they are still single-owner
   monoliths. B confirmed that CPL files at or above 400 lines stay in
   scope.
2. `umd/nvdriver-umd/src/refexec.rs` (5,094 lines, production + 19 unit
   tests).
3. `umd/nvdriver-umd/tests/fuzz_cmdstream.rs` (1,728 lines, 15 tests).
4. `src/nvidia/tests/fuzz_models.rs` (10,015 lines, 66 tests).
5. `src/nvidia/tests/fuzz_coverage_closers.rs` (4,505 lines, 32 tests).
6. `src/nvidia/tests/gate5_review.rs` (2,743 lines, 42 tests, 4 `#[ignore]`).
7. `src/nvidia/src/gpu/vram_vaspace_model/tests.rs` (2,041 lines, 40 tests).

All other files under `apps/nvdriver-cpl/src`, `umd/`, and the test trees are
out of scope unless a split portion's import fix requires a one-line path
change; no out-of-scope file may be rewritten. `*_vectors.rs` and oracle
expectation files are never edited by hand.

### 1.2 Base inventory

| File | Lines | Tests (`#[ignore]`) | Owner |
|---|---:|---:|---|
| `umd/nvdriver-umd/src/refexec.rs` | 5,094 | 19 (0) | UMD software reference executor |
| `umd/nvdriver-umd/tests/fuzz_cmdstream.rs` | 1,728 | 15 (0) | UMD cmdstream/DXBC/shader-VM fuzz |
| `src/nvidia/tests/fuzz_models.rs` | 10,015 | 66 (0) | pure core-model fuzz |
| `src/nvidia/tests/fuzz_coverage_closers.rs` | 4,505 | 32 (0) | coverage-closer fuzz |
| `src/nvidia/tests/gate5_review.rs` | 2,743 | 42 (4) | gate-5 readiness pins |
| `src/nvidia/src/gpu/vram_vaspace_model/tests.rs` | 2,041 | 40 (0) | VRAM/VA model unit tests |
| `apps/nvdriver-cpl/src/cli/tests.rs` | 1,203 | 27 (0) | CPL CLI integration tests |
| `apps/nvdriver-cpl/src/json.rs` | 1,109 | 2 (0) | CPL JSON serializers |
| `apps/nvdriver-cpl/src/display_modes.rs` | 1,000 | 8 (0) | CPL OS mode catalog/apply |
| `apps/nvdriver-cpl/src/display.rs` | 944 | 9 (0) | CPL display/MPO/audio model |
| `apps/nvdriver-cpl/src/backend.rs` | 916 | 3 (0) | CPL backend trait/mock/Windows |
| `apps/nvdriver-cpl/src/profiles.rs` | 738 | 9 (0) | CPL profiles/INI/tuning |
| `apps/nvdriver-cpl/src/gpu_status.rs` | 692 | 4 (0) | CPL GPU status diagnostics |
| `apps/nvdriver-cpl/src/win_ccd.rs` | 610 | 2 (0) | CPL Windows CCD queries |
| `apps/nvdriver-cpl/src/driver_packages.rs` | 553 | 0 (0) | CPL driver-store dry-run plans |
| `apps/nvdriver-cpl/src/page_model/tests.rs` | 546 | 13 (0) | CPL page-model tests |
| `apps/nvdriver-cpl/src/telemetry_history.rs` | 476 | 0 (0) | CPL telemetry history/thresholds |
| `apps/nvdriver-cpl/src/gui/win32/proc.rs` | 464 | 0 (0) | CPL Win32 window procedure |
| `apps/nvdriver-cpl/src/gui/tests.rs` | 455 | 13 (0) | CPL GUI tests |
| `apps/nvdriver-cpl/src/gui/actions.rs` | 416 | 0 (0) | CPL GUI state actions |
| `apps/nvdriver-cpl/src/gui.rs` | 406 | 0 (0) | CPL GUI facade/state/workers |

Separate test companions already exist and stay at their current paths:
`driver_packages_tests.rs` (16 tests, 356 lines), `telemetry_history_tests.rs`
(10 tests, 292 lines), and `gui/export_tests.rs` (96 lines). They are below
the split threshold; if a production split needs an import adjustment there,
only the import line changes.

**Re-baseline at official base `5c49ec5b` / tree `726b60bc` (host-only check):**
all 21 scoped files in the table above have identical line counts, test
counts, and ignored counts between `28381753` and `5c49ec5b`, so the table is
valid unchanged. Composition deltas outside R4 scope that the plan records
without touching them:

- `src/nvidia/tests/fuzz_hw_queue_ddi.rs` is new (59 lines, 2 tests) and is
  registered in `tools/run_fuzz_suite.sh` in both the echo list and the
  `nv-win-core` cargo `--test fuzz_hw_queue_ddi` list (at `5c49ec5b`). R4
  leaves the script and that top-level suite untouched.
- ESC-A expanded `src/nvidia/tests/escape_security.rs` to 15 tests; IMPL-2
  added `src/nvidia/src/gpu/hw_queue_model/ddi_signal.rs` and
  `ddi_signal/tests.rs` (3 tests) plus `src/nvidia/tests/fuzz_hw_queue_ddi.rs`
  (2 tests). None are in R4's split scope.
- `umd/nvdriver-umd/Cargo.toml` gained the `license = "MIT"` line; no other
  UMD source changed.
- Baselines at `5c49ec5b`: `tools/irql_baseline.json` gaps 76 → 73 and
  `tools/capture_readiness_baseline.json` gaps 16 → 11; `tools/test_coverage_baseline.json`
  remains 5 modules and `tools/display_test_coverage_baseline.json` remains 0
  gaps. R4 treats all baselines as shrink-only and never hand-edits them.
- Base `docs/` generated artifacts were already refreshed by composition
  (e.g. `docs/TEST_COVERAGE_MATRIX.md`, `docs/DISPLAY_TEST_COVERAGE_AUDIT.md`);
  R4 does no per-lane generated-doc regen (§4.4).

### 1.3 Hard invariants

- **Pure moves / pure splits.** No logic, signature, return type, error
  ordering, panic site, test assertion, seed, vector, `#[ignore]` attribute,
  or comment/SAFETY text changes. Move code verbatim; only imports, module
  declarations, and internal visibility (`pub(super)` / `pub(crate)`) may be
  adjusted where sibling access requires it.
- **Same public API.** Every item currently reachable as
  `crate::refexec::*`, `crate::json::*`, `crate::backend::*`,
  `nvdriver_umd64::refexec::*`, etc. stays reachable at the original path via
  the original file's facade `pub use` / `pub(crate) use`.
- **Original path stays a thin facade** re-exporting the moved items (and
  keeping the module doc + `mod`/`#[cfg(test)] mod tests;` wiring). No
  catch-all `util` module; every portion has one domain owner.
- **Test names and counts identical.** Every test keeps its full Rust test
  path and function name, and every file's test count and ignored count stays
  exactly as in the inventory. Explanation of any unavoidable change is
  required; none is planned.
- **No new panic/unsafe sites.** Splits add no `unwrap`, `expect`, indexing,
  slice, `panic!`, or `unsafe`. Existing `unsafe` is unchanged and still
  carries its original safety comment.
- **Baselines shrink-only.** `tools/test_coverage_baseline.json`,
  `tools/display_test_coverage_baseline.json`, `tools/panic_sites_baseline.json`,
  and all kernel/audit baselines are untouched in split commits. No hand edits
  or per-lane regen of generated docs; Helper 1 runs the single generator-only
  regen at landing (§4.4).
- **Never push, stash, gc, or prune.** Heavy builds go through
  `TMPDIR=/home/pepe/.cache/tmp-gate flock ~/.cache/nvdriver-heavy.lock nice -n 19 env CARGO_BUILD_JOBS=4 NVDRIVER_OFFLINE_PARITY_RUNNER=1 CARGO_TARGET_DIR=<isolated> ...`.

## 2. Split mechanics: facades and test includes

### 2.1 Production modules

For a module `foo.rs`, keep `foo.rs` as the facade and create `foo/` children:

```rust
//! Original module docs stay here.
mod child_a;
mod child_b;

pub use child_a::{ExistingPublicType, existing_public_fn};
pub(crate) use child_b::{existing_crate_fn};
```

- Rust resolves `mod child_a;` from `foo.rs` to `foo/child_a.rs`; no `mod.rs`
  rename is needed.
- Inline `mod tests { ... }` moves to `foo/tests.rs` and the facade keeps
  `#[cfg(test)] mod tests;`, preserving the test module path `foo::tests::*`.
- Existing external test wiring (`#[path = "driver_packages_tests.rs"] mod
  tests;`, `#[path = "telemetry_history_tests.rs"] mod tests;`) stays as-is.
- Child modules import only what they use. Cross-portion private helpers or
  fields that are read by a sibling are widened to `pub(super)` (or
  `pub(in crate::<module>)`) **within the facade's module tree only**; no
  private item becomes part of the public API. If a struct's private fields
  are touched by a sibling impl, mark only those fields `pub(super)`.
- Where an existing inline module lives in the file (`#[cfg(windows)] mod
  win32`), it moves to `foo/win32.rs` and the facade keeps `mod win32;`, so
  the module path `foo::win32` is unchanged.

### 2.2 Test monoliths: `include!` preserves full test names

The existing repo has `#[path = "dir/part.rs"] mod part;` splits
(`display_wiring_pins`, `power_pin_mutants`), but those add `part::` to every
test's full name. This lane must preserve every test name exactly, so test
monoliths use textual inclusion in the original root module:

```rust
//! Original suite docs + imports/helpers (root remains small).
include!("fuzz_models/fuzz_core_models.rs");
include!("fuzz_models/fuzz_evo_bringup.rs");
```

- `include!` resolves relative to the including file's directory. All chunks
  live in a sibling directory with the same stem as the root file
  (`fuzz_models/`, `fuzz_cmdstream/`, etc.), so no chunk is a top-level
  `src/nvidia/tests/*.rs` or `umd/nvdriver-umd/tests/*.rs` file.
- `include!` is lexical: every chunk is compiled in the root module, so test
  names stay `<suite>::<test_fn>` (and `refexec::tests::<test_fn>`,
  `gate5_review::<test_fn>`, `vram_vaspace_model::tests::<test_fn>`). Shared
  helpers such as `XorShift`, `replay_all`, `FakeMmio`, `method_of`,
  `assert_tiles_cover` stay in one included chunk/root and remain visible to
  the other chunks because they share one module.
- Chunks are ordered so item declarations precede use where order matters;
  Rust item order does not matter for functions, but keeping the original
  order makes the move auditable byte-for-byte.
- **Rustfmt note:** `cargo fmt` follows `mod` declarations and does not parse
  `include!` bodies. Every chunk is still formatted with the repo
  `rustfmt.toml` style before commit, and verification explicitly runs
  `rustfmt --check --edition <edition> --config-path rustfmt.toml` on every
  included chunk in addition to the four workspace `cargo fmt --check` runs.
- For the CPL `gui/tests.rs`, `page_model/tests.rs`, `cli/tests.rs`, and
  `vram_vaspace_model/tests.rs` roots, the root keeps the existing imports and
  includes chunks from `tests/` under the owning module directory. Test module
  paths and function names stay exactly as before.

## 3. Portion trees

Line ranges are the base boundaries used for the mechanical move. Doc
comments, derive attributes, and closing braces attach to the item they
belong to; only imports and module headers are adjusted.

### 3.1 `umd/nvdriver-umd/src/refexec.rs` -> `refexec.rs` facade + `refexec/`

Public/crate-visible surface preserved at `nvdriver_umd64::refexec`: `ExecError`,
`ShaderMem`, `SampleQuery`, `checksum`, `execute`, `execute_scene`,
`execute_shaders`, `texture_lod`, `sample_ref`, `sample`, `fetch`.

| New file | Source lines | Owner / content |
|---|---:|---|
| `refexec.rs` (facade) | 1–5 (doc), module wiring | docs, `mod` declarations, `pub use`/`pub(crate) use`, `#[cfg(test)] mod tests;` |
| `refexec/error.rs` | 17–29 (ExecError + docs/derives) | error type |
| `refexec/state.rs` | 288–328, 498–504, 1178–1378, 1953–1957 | bind/sampler/CB/IB state structs, `Pipe` + `Default` + impl, `VARYINGS`, `PsColor` |
| `refexec/executor.rs` | 30–287 | `checksum`, `execute*`, `execute_inner` stream dispatch |
| `refexec/resources.rs` | 329–590 | slot binds, sampler create, SRV/map-upload/present flip, CB/index-buffer/shader binds |
| `refexec/draw.rs` | 591–953 | instanced/indexed/topology draws, IB reads, vertex/blob bounds, `dispatch_draw` |
| `refexec/shader.rs` | 954–1177, 1674–1762 | shader linking, VS/PS evaluation, interpolation helpers, compute dispatch |
| `refexec/surface_ops.rs` | 1379–1673, 1763–1952 | clear/encode/format conversion, resolve, mip generation, copies, vertex/index loads |
| `refexec/raster.rs` | 1958–2447 | raster/triangle/shade/edge/UV helpers |
| `refexec/blend_depth.rs` | 2448–2801 | depth encode/test, stencil, MRT, blend factors, color mask/scissor |
| `refexec/sampling.rs` | 2802–3257 | `SampleQuery`, LOD, point/bilinear/aniso sampling, address/mip/pack/unpack |

#### `refexec` unit-test split (19 tests, 0 ignored)

| New file | Source lines | Tests | Names preserved |
|---|---:|---:|---|
| `refexec/tests.rs` (root) | 3259–3263 | — | `use super::*;` + test imports, includes chunks |
| `refexec/tests/core_clear_draw.rs` | 3264–3411 | 3 | `clear_and_triangle_pair_match_probe_pixels`, `scissor_and_viewport_leave_the_other_column_clear`, `v1_decoder_rejects_v2_header_and_v2_types` (+ helpers) |
| `refexec/tests/depth_blend_texture.rs` | 3412–3776 | 7 | depth pair, blend, textured quad, indexed list/strip/line, backface cull, random triangles |
| `refexec/tests/shader_raster.rs` | 3777–4212 | 4 | `shaders_color_gradient_texture_discard_and_budget`, `matrix_lighting_and_stencil_match_golden_pixels`, `stencil_rejects_then_accepts_without_writing_past_the_buffer`, `bad_constant_buffer_records_do_not_panic` |
| `refexec/tests/perspective.rs` | 4213–4437 | 1 | `perspective_dual_texture_and_blended_stencil_depth` |
| `refexec/tests/indexed_instanced.rs` | 4438–4755 | 2 | `indexed_strip_scissor_and_blend_constant`, `instanced_quads_and_depth_bias` |
| `refexec/tests/clear_sampler.rs` | 4756–5094 | 2 | `float_clear_resolve_mips_and_dispatch`, `sampler_lod_present_and_upload` |

### 3.2 `umd/nvdriver-umd/tests/fuzz_cmdstream.rs` -> root + `fuzz_cmdstream/`

Root keeps the file header docs, imports, `XorShift`, `replay_all`,
`valid_stream` (lines 1–130) and includes six chunks. No `[[test]]` manifest
entry changes; the integration target remains `fuzz_cmdstream` with 15 tests.

| New file | Source lines | Tests |
|---|---:|---:|
| `fuzz_cmdstream/cmdstream_core.rs` | 131–322 | 5 (`fuzz_cmdstream_random_buffers`, `..._valid_stream_truncations_and_bitflips`, `..._writer_random_records`, `fuzz_refexec_random_streams_no_oob_writes`, `refexec_draw_huge_start_returns_corrupt_err`) |
| `fuzz_cmdstream/dxbc_shader_vm.rs` | 323–534 | 2 (`fuzz_dxbc_random_truncated_and_corrupt`, `fuzz_shader_vm_random_programs_bounded_budget`) |
| `fuzz_cmdstream/nvcs_bind_cb_mrt.rs` | 535–882 | 2 (`fuzz_cmdstream_p1_32_records`, `fuzz_shader_vm_cb_mrt_and_transcendentals`) |
| `fuzz_cmdstream/nvcs_varyings_slots_p1_34.rs` | 883–1280 | 2 (`fuzz_cmdstream_p1_34_records`, `fuzz_shader_vm_varyings_and_sample_slots_p1_34`) |
| `fuzz_cmdstream/nvcs_slots_p1_33.rs` | 1281–1581 | 2 (`fuzz_cmdstream_p1_33_slot_records`, `fuzz_shader_vm_varyings_and_sample_slots`) |
| `fuzz_cmdstream/clear_resolve_sampler.rs` | 1582–1728 | 2 (`fuzz_clear_resolve_mips_and_dispatch`, `fuzz_sampler_upload_and_present`) |

### 3.3 `src/nvidia/tests/fuzz_models.rs` -> root + `fuzz_models/`

Root keeps only the original suite docs (lines 1–10) and `include!` calls.
All shared imports/PRNG live in the first chunk and remain file-module items
for the later chunks. 66 tests, 0 ignored, test target name `fuzz_models`
unchanged.

Chunk names carry the `fuzz_` prefix as a defensive naming convention, but
B confirmed this does **not** replace R3's required coverage-tool fix
(§4.2/§4.5): correctness must not depend on the chunk filename stem.

| New file | Source lines | Tests |
|---|---:|---:|
| `fuzz_models/fuzz_core_models.rs` | 11–870 | 9 (`hw_gate_truth_table_exhaustive`, vidpn, child discovery, hotplug/EDID, gamma/CSC, presenter, vidmm, gmmu builder, dp-link training) |
| `fuzz_models/fuzz_evo_bringup.rs` | 871–1308 | 3 (evo_bringup happy/fault/stalled) |
| `fuzz_models/fuzz_channel_power_engine_telemetry.rs` | 1309–1946 | 4 (channel_alloc, power_lifecycle, engine_push, telemetry decoders) |
| `fuzz_models/fuzz_display_audio_sim.rs` | 1947–2636 | 4 (MPO, HDMI audio, `encode_eld_zero_channels_returns_err`, SimGpu hostile) |
| `fuzz_models/fuzz_pre_gsp_video.rs` | 2637–3030 | 2 (pre_gsp_exec, video_engine) |
| `fuzz_models/fuzz_mst_nvml_hw_queue.rs` | 3031–3889 | 4 (MST sideband, MST VCPI/routing, NVML policy, hw_queue; includes `ChooseIndexExt` helper) |
| `fuzz_models/fuzz_vram_bar_cursor.rs` | 3890–4775 | 3 (vram_vaspace, bar_engine_init, color_cursor) |
| `fuzz_models/fuzz_first_workload_irq.rs` | 4776–5303 | 7 (first_workload helpers + 5 tests, irq_demux classify/head timing) |
| `fuzz_models/fuzz_dma_sg_iommu.rs` | 5304–5565 | 2 (dma_sg_iommu hostile, zero/zero mask probe) |
| `fuzz_models/fuzz_panel_edp_psr.rs` | 5566–6005 | 1 (panel_edp_psr) |
| `fuzz_models/fuzz_fence_fifo_hardware_gsp.rs` | 6006–6585 | 5 (fence_tracker, fifo encoders, hardware admission, gsp_pointer_controls, gmmu_v3) |
| `fuzz_models/fuzz_modeset_vblank_evo_aux.rs` | 6586–7337 | 4 (first_modeset, vblank_notify, evo_channel, aux_train) |
| `fuzz_models/fuzz_nop_kick_sink_eval.rs` | 7338–7537 | 2 (nop_kick handoff, sink_eval) |
| `fuzz_models/fuzz_scanout_plan_ctxdma.rs` | 7538–8038 | 2 (scanout_plan, evo_ctxdma RAMHT carve/lifecycle) |
| `fuzz_models/fuzz_evo_differential_dp_sink.rs` | 8039–8410 | 3 (evo_ctxdma encoders, scanout_iso_join, sim_dp_sink_aux) |
| `fuzz_models/fuzz_hw_gate_hardening.rs` | 8411–8733 | 3 (hw_gate hardcoded deny, evo_gate token/action, gate5 budget/handle) |
| `fuzz_models/fuzz_gate5_gate6_differential.rs` | 8734–9275 | 3 (journal decode, dp_stream watermark, intr_table_probe) |
| `fuzz_models/fuzz_present_blit.rs` | 9276–9571 | 1 (present_blit oracle) |
| `fuzz_models/fuzz_gate6_tdr_pcie_thermal.rs` | 9572–10015 | 4 (gate6 multi-surface, TDR clamp, PCIe ASPM/AER, thermal report) |

### 3.4 `src/nvidia/tests/fuzz_coverage_closers.rs` -> root + `fuzz_coverage_closers/`

Root keeps lines 1–7 docs + includes `common.rs` and six chunks. `common.rs`
holds lines 8–117 (imports, `XorShift`, `FakeMmio`). 32 tests, 0 ignored.

Chunk names carry the `fuzz_` prefix defensively; as in §3.3 this is not a
substitute for R3's required coverage-tool fix.

| New file | Source lines | Tests |
|---|---:|---:|
| `fuzz_coverage_closers/common.rs` | 8–117 | — (shared helpers; no module-name-only fuzz coverage lives here) |
| `fuzz_coverage_closers/fuzz_dp_gmmu_umd.rs` | 118–707 | 4 (dp_train_sequence, gmmu_v1 codec/builder, umd_submit_valid) |
| `fuzz_coverage_closers/fuzz_display_controllers_misc.rs` | 708–1393 | 8 (HDCP, VRR gsync, fan cooler, Ada tensor unlock, evo_window, gsp_split_turing, nvlink, ofa_nvjpg) |
| `fuzz_coverage_closers/fuzz_watchdog_sync_gsp.rs` | 1394–1948 | 5 (rc_watchdog, rtd3_pm, sync_timeline, video_falcon, gsp_live) |
| `fuzz_coverage_closers/fuzz_ga10x_boot.rs` | 1949–2734 | 5 (gfw, falcon_ctl, hs_falcon, boot, wpr_meta) |
| `fuzz_coverage_closers/fuzz_pre_gsp_wddm_state.rs` | 2735–3204 | 3 (pre_gsp falcon/mc, acr/pmu, wddm_state) |
| `fuzz_coverage_closers/fuzz_modeset_fence_vblank.rs` | 3205–3908 | 3 (first_modeset_model, fence_tracker differential, vblank_notify shadow) |
| `fuzz_coverage_closers/fuzz_scanout_gate5.rs` | 3909–4505 | 4 (scanout_backing, scanout_iso_join, intr_table_probe replies, vblank_proven_ts) |

### 3.5 `src/nvidia/tests/gate5_review.rs` -> root + `gate5_review/`

Root keeps docs (lines 1–13), declares the shared pin helper module exactly
as required by the accepted registry:

```rust
#[path = "support/source_pins.rs"]
mod source_pins;
```

and includes `gate5_review/support.rs` (lines 15–160: imports,
`method_of`/`count_of`/`methods`/`value_of`/`rehearsal_words`/`timing_1080p60`/
`ampere_core`/`source_fn_body`/`trace_actions`, plus the converted pin
accessors below). `gate5_review/support.rs` is **not** the shared helper
module; the shared `src/nvidia/tests/support/source_pins.rs` stays untouched.
42 tests, 4 `#[ignore]`, all names and ignore reasons preserved.

**Source-pin conversion (registry `c799db14` / tree `f437903f`):** the 14
top-level `include_str!` constants at base lines 35–50 are replaced by
accessor functions (or local `let` bindings where only one test uses them)
that call `source_pins::source("<repo/relative/path>")`; call sites use the
accessor and every needle/assertion stays byte-for-byte unchanged. The two
inline `include_str!` calls at base lines 2729
(`src/nvidia/src/gpu/display/scanout_register_model/mod.rs`) and 2739
(`kernel-wddm/src/gsp_session/ampere_s2_dispatch.rs`) inside
`stageb_s2_handle_resolution_pinned`, both in `stageb_w1_s3.rs`, likewise
become `source_pins::source(...)` calls. All 16 seeded paths are verified in
§4.5.

| New file | Source lines | Tests |
|---|---:|---:|
| `gate5_review/support.rs` | 15–160 | — (shared imports/helpers + 14 `source_pins::source` accessors; no raw `include_str!`) |
| `gate5_review/guards_and_gate_hardening.rs` | 161–705 | 21 (6 guards + D1/D2/D9/X6/Z1/K5/frame-critical/D3–D8 seats; 4 ignored at 551/633/665/685 preserved verbatim) |
| `gate5_review/modeset_seats.rs` | 706–1236 | 6 (`seat_now_ns_clamps_nonzero`, `seat_flush_publishes_after_clear`, `stageb_c1_arm_seat_pinned`, `modechange_flush_seat_pinned`, `stageb_c2_submit_seat_pinned`, `stageb_readiness_lifecycle_pinned`) |
| `gate5_review/kernel_seats_cp.rs` | 1237–1687 | 8 (TDR seats, S1b sampler, PIK2 feed, vblank binding needles, gate9 allowlist, kernel CP adoption/wired, CP symbols) |
| `gate5_review/scratch_rearm_s2.rs` | 1688–2529 | 4 (includes `normalized_code` helper; scratch no-alias, rearm site, C3 symbols, S2 skeleton) |
| `gate5_review/stageb_w1_s3.rs` | 2530–2743 | 3 (W1 seat, S3 identity map/S5, S2 handle resolution) |

### 3.6 `src/nvidia/src/gpu/vram_vaspace_model/tests.rs` -> root + `tests/`

`vram_vaspace_model.rs` keeps `#[cfg(test)] mod tests;`. The root
`vram_vaspace_model/tests.rs` keeps `use super::*;`/imports and includes four
chunks under `vram_vaspace_model/tests/` (so the coverage auditor's
`<name>/tests/**/*.rs` companion folding sees them automatically). 40 tests,
0 ignored; test path stays `vram_vaspace_model::tests::*`.

| New file | Source lines | Tests |
|---|---:|---:|
| `vram_vaspace_model/tests.rs` (root) | 1–3 imports + includes | — |
| `vram_vaspace_model/tests/segment_allocator.rs` | 5–420 | 12 (includes `assert_tiles_cover`; ReBAR/small-BAR/alignment/free/VA/first-fit/VidMm seam tests) |
| `vram_vaspace_model/tests/scanout_surface.rs` | 421–814 | 7 (pitch/geometry/layout/placement/bind/validate/ISO offset/teardown tests) |
| `vram_vaspace_model/tests/reservations.rs` | 815–1419 | 5 (includes `TestRng`/`tiles_of`/allocator-state helpers; fixed reservations) |
| `vram_vaspace_model/tests/reserve_sets.rs` | 1420–2041 | 16 (atomic caller reserve sets, rollback/poison/release tests) |

### 3.7 CPL production files

Every original path remains a thin facade. Where an inline `mod tests` or
`mod win32` existed, it moves to the sibling directory and the facade keeps
`#[cfg(test)] mod tests;` / `#[cfg(windows)] mod win32;` so module paths do
not change. Public item names are enumerated from the base facades and
re-exported by the facade.

#### `apps/nvdriver-cpl/src/json.rs` (2 tests)

| New file | Source lines | Owner / content |
|---|---:|---|
| `json.rs` (facade) | 1–5 docs + mods/re-exports | module docs, `pub use` of all existing pub serializers, `#[cfg(test)] mod tests;` |
| `json/encode.rs` | 8–35, 568–578, 769–784, 1065–1091 | JSON scalar/string/map/optional encoding primitives (`quote`, `command_result`, `strings`, `optional_byte_array`, `number`, `bool_opt`, `settings`, `apps`) |
| `json/vm_evidence.rs` | 36–279 | `vm_evidence` serializer |
| `json/system.rs` | 280–428, 1033–1064 | driver health/packages/plans, HUD, frame stats, adapters, telemetry/history, unlocks, tuning |
| `json/display.rs` | 429–489, 579–801 | topology, display apply, HLK preflight, scanout/status/MPO/audio serializers |
| `json/profiles.rs` | 490–567, 982–1032 | profile picker/set/effective/apps, profile diff JSON |
| `json/diagnostics.rs` | 802–968, 969–981 | GPU status, offline model diagnostics, display models, taskmgr, diagnostic bundle (+ object helpers) |
| `json/tests.rs` | 1092–1109 | 2 inline tests moved verbatim |

#### `apps/nvdriver-cpl/src/display_modes.rs` (8 tests)

| New file | Source lines | Owner |
|---|---:|---|
| `display_modes.rs` (facade) | 1–5 docs + mods/re-exports | docs, public re-exports (`DisplayModeRecord`, confirm const, `DisplayModeApplyBackend`, `DisplayModeApplySession`, monitor/adapter/catalog/query-slot types, `WM_DISPLAY_MODE_COMPLETE`, `query_windows_catalog`, Windows `WindowsModeApplyBackend`) |
| `display_modes/apply.rs` | 1–128 | `DisplayModeRecord`, confirm const, apply trait/session |
| `display_modes/catalog.rs` | 129–350 | monitor/adapter/catalog records, query state/slot, catalog impl, cfg wrappers |
| `display_modes/win32.rs` | 351–732 | inline `win32` module (same `display_modes::win32` path) |
| `display_modes/tests.rs` | 733–1000 | 8 tests + `FakeApply` fixture |

#### `apps/nvdriver-cpl/src/display.rs` (9 tests)

| New file | Source lines | Owner |
|---|---:|---|
| `display.rs` (facade) | docs + mods/re-exports | public re-exports for MPO/audio/mode/topology/apply APIs |
| `display/mpo.rs` | 1–217 | `MpoDiagnostic`, `validate_mpo_plan`, SDR colorimetry helper |
| `display/audio.rs` | 218–419 | `DisplayAudioSummary`, format/summary functions |
| `display/mode.rs` | 420–590 | `PixelFormat`, `DisplayMode`, `DisplaySource`, `DisplayTopology`, `DisplayModePlan`, `CcdApplier`, `DisplayApplyGuard`, `MockCcdApplier`, plan impl |
| `display/topology.rs` | 591–759 | `parse_mode_plan`, `DisplayValidationError`, topology/mode validation, sample/format/error helpers |
| `display/tests.rs` | 760–944 | 9 tests + EDID fixture |

#### `apps/nvdriver-cpl/src/backend.rs` (3 tests)

| New file | Source lines | Owner |
|---|---:|---|
| `backend.rs` (facade) | 1–14 docs/imports + mods/re-exports | public types/trait/`MockBackend`/`WinBackend` and `pub(crate) format_cuda_uva_range`; `#[cfg(windows)] mod win32;`; `#[cfg(test)] mod tests;` |
| `backend/types.rs` | 15–134 | adapter/telemetry/tuning/error structs, `CudaUvaRange`, `PciLocation`, `format_cuda_uva_range`, `BackendError`, `GpuControlBackend` |
| `backend/mock.rs` | 135–348 | `MockBackend` default + trait impl + test helper impl |
| `backend/win.rs` | 349–810 | `WinBackend` struct/ctor/ioctl/query_escape, `Drop`, Windows `GpuControlBackend` impl (query_escape escape invocations stay source-visible) |
| `backend/win32.rs` | 811–865 | cfg(windows) optional/c_string helpers + inline `win32` FFI module (same `backend::win32` path) |
| `backend/tests.rs` | 866–916 | 3 mock-backend tests |

#### `apps/nvdriver-cpl/src/profiles.rs` (9 tests)

| New file | Source lines | Owner |
|---|---:|---|
| `profiles.rs` (facade) | 1–7 docs + mods/re-exports | schema/types/error/rollback/tests wiring |
| `profiles/schema.rs` | 8–206, 345–353 | setting schema/defaults, validation, presets, `ProfileSet`/origin/resolved types, `normalize_application_key`, `ProfileError` |
| `profiles/ini.rs` | 207–344, 355–497 | `ProfileSet` impl (load/save/set/get/diff/import/export), INI parser/escape/write/validate helpers |
| `profiles/tuning.rs` | 498–587 | `validate_tuning`, `TuningRollback` |
| `profiles/tests.rs` | 588–738 | 9 tests |

#### `apps/nvdriver-cpl/src/gpu_status.rs` (4 tests)

| New file | Source lines | Owner |
|---|---:|---|
| `gpu_status.rs` (facade) | 1–8 docs + mods/re-exports | public diagnostics/status re-exports + tests wiring |
| `gpu_status/diagnostics.rs` | 1–178 | offline/display model diagnostics + defaults |
| `gpu_status/status.rs` | 179–518 | task-manager/lifecycle/throttle diagnostics, `GpuStatusView` + impl, snapshot/display helpers |
| `gpu_status/tests.rs` | 519–692 | 4 tests |

#### `apps/nvdriver-cpl/src/win_ccd.rs` (2 tests)

| New file | Source lines | Owner |
|---|---:|---|
| `win_ccd.rs` (facade) | 1–6 docs + mods/re-exports | snapshot/path/applier/query re-exports + `#[cfg(windows)] mod win32;` + tests wiring |
| `win_ccd/snapshots.rs` | 7–259 | snapshot records, decode/topology/group/query functions, `WinCcdApplier`, `wide_to_string` |
| `win_ccd/win32.rs` | 260–559 | inline `win32` FFI/query module (same `win_ccd::win32` path) |
| `win_ccd/tests.rs` | 560–610 | 2 tests |

#### `apps/nvdriver-cpl/src/driver_packages.rs` (0 tests; 16 in existing sibling file)

| New file | Source lines | Owner |
|---|---:|---|
| `driver_packages.rs` (facade) | 1–24 docs + mods/re-exports | docs, public re-exports, unchanged `#[cfg(test)] #[path = "driver_packages_tests.rs"] mod tests;` |
| `driver_packages/inventory.rs` | 25–98 | `DriverPackageRecord`, summary, `PackageDiff`, diff, rollback availability |
| `driver_packages/plans.rs` | 99–412 | `DryRunPlan` + impl, validation helpers, install/rollback/delete/disable plans, health gate reasons/apply, `DriverPackageSource` impls, mock inventory |
| `driver_packages/parse.rs` | 413–550 | `PendingPackage`, version/date split, `parse_pnputil_enum_drivers` |

`driver_packages_tests.rs` stays untouched.

#### `apps/nvdriver-cpl/src/telemetry_history.rs` (0 tests; 10 in existing sibling file)

| New file | Source lines | Owner |
|---|---:|---|
| `telemetry_history.rs` (facade) | 1–17 docs/consts + mods/re-exports | docs, `HISTORY_CAPACITY`, public re-exports, unchanged `#[cfg(test)] #[path = "telemetry_history_tests.rs"] mod tests;` |
| `telemetry_history/model.rs` | 18–413 | `TelemetryField`, records/stats/history types and impls, render/JSON, optional-u32 helper |
| `telemetry_history/threshold.rs` | 414–473 | `ThresholdState`, `ThresholdRule`, `evaluate` |

`telemetry_history_tests.rs` stays untouched.

#### `apps/nvdriver-cpl/src/gui/win32/proc.rs`

| New file | Source lines | Owner |
|---|---:|---|
| `gui/win32/proc.rs` (facade) | 1–12 docs + mods/re-export | `mod window; mod commands; mod events; mod paint;` + `pub(super) use window::window_proc;` |
| `gui/win32/proc/window.rs` | 13–92 | `read_dlg_text`, `window_proc` dispatch |
| `gui/win32/proc/commands.rs` | 93–282 | command handlers for top-level, profiles, display, edit fields |
| `gui/win32/proc/events.rs` | 283–409 | timer, left-button-down, key-down, mouse-wheel handlers |
| `gui/win32/proc/paint.rs` | 410–464 | paint and destroy handlers |

#### `apps/nvdriver-cpl/src/gui/actions.rs`

Inherent `impl GuiState` methods can live in child modules of `gui`; method
resolution and `pub` visibility are unchanged. `selected_adapter` stays
private inside the rendering portion or becomes `pub(super)` only if split.

| New file | Source lines | Owner |
|---|---:|---|
| `gui/actions.rs` (facade) | 1–15 docs + mods | doc + `mod profile; mod display; mod files; mod render;` |
| `gui/actions/profile.rs` | 18–140, 286–297 | profile setting/scope/app cycling, global/app profile setters |
| `gui/actions/display.rs` | 141–253 | OS display mode/resolution/refresh cycling, apply/confirm/revert/poll |
| `gui/actions/files.rs` | 254–285 | diagnostics export, profile save/reload |
| `gui/actions/render.rs` | 298–415 | `selected_adapter`, `page_model`, `render_page` |

#### `apps/nvdriver-cpl/src/gui.rs`

Existing submodules (`accessibility.rs`, `actions.rs`, `export.rs`,
`state.rs`, `win32.rs`) stay in place; `actions.rs` gets the sub-split above.
`GuiState`/`PageView`/refresh data move into existing `gui/state.rs`; private
fields read by sibling portions get `pub(super)` only (most fields are
already `pub`). Public paths `crate::gui::{NavPage, GuiState, PageView,
GuiWorkerSlot, run_native, AccessibleControl, run_diagnostic_export_job}`
are preserved by facade re-exports.

| New file | Source lines | Owner |
|---|---:|---|
| `gui.rs` (facade) | 1–7 docs + mods/re-exports | docs, `mod nav/state/worker/view/platform/actions/export/accessibility`, test wiring, public re-exports |
| `gui/nav.rs` | 8–58 | `NavPage` + impl |
| `gui/state.rs` | existing 180 lines + moved 59–212 | `GuiState`, `PageView`, `GuiRefreshData` definitions plus existing refresh path |
| `gui/worker.rs` | 213–303 | `GuiWorkerResult`, `GuiWorkerState`, `GuiWorkerSlot` + impls (`begin/complete/take/pending/expire_after` internal `pub(super)` as needed) |
| `gui/view.rs` | 304–384 | `klog_excerpt`, OS mode/profile helpers, mode-index sync, monotonic seconds (`pub(super)` for sibling callers) |
| `gui/platform.rs` | 385–393 | cfg(windows)/non-Windows `run_native` wrappers |

#### CPL test monoliths: `cli/tests.rs`, `page_model/tests.rs`, `gui/tests.rs`

Each root keeps its top-level imports (and doc comments) and uses `include!`
for chunks under a sibling `tests/` directory, preserving the existing test
module path (`cli::tests::*`, `page_model::tests::*`, `gui::tests::*`) and all
13/27/13 test names.

- `apps/nvdriver-cpl/src/cli/tests.rs` (27 tests, imports lines 1–2) includes
  chunks under `cli/tests/`:
  - `core_and_vm_evidence.rs` — lines 4–179: `help_and_read_commands_work_with_mock`, 3 vm-evidence tests, `telemetry_history_cli_keeps_source_labels_and_gaps` (5 tests)
  - `driver_and_diagnostics.rs` — lines 180–310, 892–1024: driver list/plans, diagnostic bundle, driver-health CLI (3 tests)
  - `frame_hud_hlk_profiles.rs` — lines 311–560: frame stats, HUD, profile picker, HLK preflight (4 tests)
  - `profiles_flags_and_modes.rs` — lines 561–698, 805–891, 1075–1203: flag failure, tuning check, profile-file flag, JSON flag, profile reset/export/import/diff, effective profile overrides, display apply guard, offline model commands, display models/taskmgr, display status (11 tests)
  - `display_and_status.rs` — lines 699–804, 1025–1074: display check, MPO/audio/power lifecycle, typed JSON domain fields, scanout status fallback, status/adapter argument validation (4 tests)
- `apps/nvdriver-cpl/src/page_model/tests.rs` (13 tests, imports 1–8,
  fixtures 10–104) includes under `page_model/tests/`:
  - `fixtures.rs` — lines 10–104: shared adapter/telemetry/topology fixtures
  - `page_invariants.rs` — lines 105–261: every-page explicit backing,
    system info rows, telemetry unavailable, GPU status fallback (4 tests)
  - `page_content.rs` — lines 262–415: display page, scanout page, tuning
    errors, task manager constants, about page, mock banner, shared-core
    snapshot honesty, accessible text on every row (7 tests)
  - `golden_accessibility.rs` — lines 416–546: accessible strings golden
    fixtures (2 tests)
  (Counts: 4+7+2 = 13; line split at the test boundary 416 keeps helpers with
  their tests; fixture file is included before page chunks.)
- `apps/nvdriver-cpl/src/gui/tests.rs` (13 tests, imports/fixture 1–51)
  includes under `gui/tests/`:
  - `pages_and_worker.rs` — lines 52–266: navigation rendering, live-query
    failures, task-manager/about unknowns, worker timeout, display/GPU status
    sources, display-page OS modes, system-info escape queries (7 tests)
  - `actions_and_accessibility.rs` — lines 267–455: profile actions/scope,
    scanout/adapter refresh, editor actions, per-app diagnostics, accessible
    control labels (6 tests)

## 4. Registration, parity, coverage, and baseline compatibility

### 4.1 Fuzz runner registration

- `tools/run_fuzz_suite.sh` is **not edited**. The `--test` targets stay
  `fuzz_models`, `fuzz_coverage_closers`, and `fuzz_cmdstream`; all three
  facade/root files keep their exact filenames and test binary stems. The
  base composition already added the non-R4 `fuzz_hw_queue_ddi` registration
  in both lists; R4 leaves it untouched.
- `tests/parity/test_run_fuzz_suite_script.py` globs only top-level
  `*.rs` files under `src/nvidia/tests`, `src/common/abi/tests`, and
  `umd/nvdriver-umd/tests`. New chunk files live in subdirectories
  (`fuzz_models/*.rs`, `fuzz_coverage_closers/*.rs`, `fuzz_cmdstream/*.rs`),
  so no new unregistered top-level suite appears and the `--test fuzz_*`
  parity pins remain satisfied (including the base-registered
  `fuzz_hw_queue_ddi`). `--test fuzz_cmdstream` remains in the script's UMD
  command line.
- Runner output and release test execution stay the same 3 R4 targets; the
  reported test names remain the 66 + 32 + 15 names because of `include!`.

### 4.2 Test-coverage matrix and `test_coverage_baseline.json`

- `src/nvidia/src/gpu/vram_vaspace_model/tests.rs` stays the declared
  `mod tests;` companion of `vram_vaspace_model.rs`. The base auditor folds
  `<name>/tests/**/*.rs` sibling test modules into the owning module row
  (`companion_extra`), so `unit_tests` stays 40 and `vectors` stays true.
  **Tooling defect #1 (B confirmed, resolved by accepted R3 fix
  `f3af97bb`):** the accepted registry pre-registers row
  `src/nvidia/src/gpu/vram_vaspace_model/tests.rs`. The original tool skipped
  registered portions before sibling `tests/**/*.rs` folding and read
  companion `tests.rs` raw, which would count 0 instead of 40 unit tests.
  Accepted fix `f3af97bb` expands registered companion `tests.rs` through
  `registry.paths_for()`, so registering the four planned
  `vram_vaspace_model/tests/*.rs` chunks keeps `unit_tests=40` and no module
  row/gap change. R4 does not edit the tool or baseline.
- `src/nvidia/tests/fuzz_models/` and
  `src/nvidia/tests/fuzz_coverage_closers/` chunks are still under the
  crate's `tests/` tree; the auditor's per-crate test corpus scans them
  recursively. **Tooling defect #2 (B confirmed, resolved by accepted R3 fix
  `f3af97bb`):** `_is_fuzz_suite(path)` originally checked only the chunk
  stem; accepted fix `f3af97bb` classifies registered test portions by their
  facade's `fuzz`/`_diff` flag independent of chunk stem (including
  `common.rs`). R4 keeps the `fuzz_` chunk names as a harmless convention
  but the tool no longer depends on them; no R4 tool or baseline edits.
- `tests/parity/test_audit_test_coverage_matrix.py` pins the fixture path
  `src/nvidia/tests/fuzz_models.rs`; that path remains a valid file (the
  thin root), so the parity test stays green. The real-repo parity tests
  (`test_committed_baseline_has_no_new_gaps` and
  `test_committed_baseline_equals_gap_set`) must pass without baseline edits.
- `docs/TEST_COVERAGE_MATRIX.md` is generated from presence booleans and
  module rows; it is expected to be unchanged provided the two mismatches
  above are resolved. `docs/DISPLAY_TEST_COVERAGE_AUDIT.md` is checked by its
  generator as well.

### 4.3 CPL ABI audit and other source scanners

- `tools/audit_cpl_abi.py` scans `apps/nvdriver-cpl/src` recursively
  (`rglob("*.rs")`), so `backend.rs`'s escape invocations moving to
  `backend/win.rs` remain counted; `cpl_invokes`, `fully_covered`, and gap
  classifications are unchanged. `tests/parity/test_audit_cpl_abi.py` keeps
  passing. Generated `docs/CPL_ABI_COVERAGE.md` line references will shift;
  R4 reports the expected diff for Helper 1's single landing regen and never
  edits generated docs itself (§4.4).
- `tools/audit_panic_sites.py` scans `apps/nvdriver-cpl/src` (and the
  ABI/kernel roots) with file+kind+normalized-text keys. Pure moves preserve
  the zero-site baseline; the split commits must run
  `python3 tools/audit_panic_sites.py --baseline tools/panic_sites_baseline.json`
  and introduce no new `unwrap`/`expect`/index/slice/panic/todo.
- `tools/audit_clean_room_sources.py`'s orphan-module gate only inspects
  top-level files directly under `src/nvidia/src/gpu/` and
  `src/nvidia/src/gpu/display/`; new directories
  `src/nvidia/src/gpu/vram_vaspace_model/tests/` and test-tree chunks are not
  scanned as orphans. The UMD/CPL split files are declared from their facades.
- Kernel-only baselines (`irql_baseline`, `stack_frame_baseline`,
  `unsafe_safety_baseline`, `klog_budget_baseline`, `synthetic_events_baseline`,
  `gate_isolation_baseline`, `pci_bus_touch_baseline`, `debug_break_baseline`)
  are not touched by this lane; their audits must stay at new=0 after
  composition. `tools/unsafe_safety_baseline.json` is kernel-`unsafe` only;
  `refexec`/CPL have no `unsafe` additions.

### 4.4 Generated docs: no per-lane regen (Helper 1 does one at landing)

Per A's STEP-2 instruction, R4 runs **no generated-doc regen commit** and its
split commits do not edit any generated doc or baseline JSON. Helper 1 runs
the single generator-only regeneration at landing. R4 reports the expected
generated-doc impact to A/Helper 1 after verification: `docs/CPL_ABI_COVERAGE.md`
line references shift because `backend.rs`/`backend/win.rs` move, and test
coverage/wiring tables may shift only if line-ref or file-list output
changes; counts must remain identical. Audit tools are run for their
non-generated verdicts, but generated-docs freshness may show line-reference
staleness on the branch until landing; it is recorded for Helper 1 and not
fixed locally.

### 4.5 Shared source-pin registry (accepted `c799db14` / tree `f437903f`)

Authority: `docs/SOURCE_PIN_REGISTRY.md`, `tools/source_pin_registry.tsv`,
`tools/source_pin_registry.py`, and `src/nvidia/tests/support/source_pins.rs`
from REFACTOR-3's accepted commit `c799db14` / tree `f437903f`. REFACTOR-4
must not invent a separate scheme. REFACTOR-3's rebased registry is now on
`wt/refactor3-s2` tip `5f7d5ea3` / tree `b7162206` (base `5c49ec5b`; registry
`c799db14` + docs `01fdaf04` + fix `f3af97bb`, check ok 56/43). R4 has
rebased `wt/refactor4-umd-tests` onto `5f7d5ea3`.

**Pre-registered R4 rows (third column empty at registry commit; R4 fills it
per split commit in deterministic logical/include order):**

| Logical / facade path (pre-registered) | Planned repo-relative portions to append in order |
|---|---|
| `umd/nvdriver-umd/src/refexec.rs` | production children under `umd/nvdriver-umd/src/`: `refexec/error.rs`, `refexec/state.rs`, `refexec/executor.rs`, `refexec/resources.rs`, `refexec/draw.rs`, `refexec/shader.rs`, `refexec/surface_ops.rs`, `refexec/raster.rs`, `refexec/blend_depth.rs`, `refexec/sampling.rs` (tests stay under `refexec/tests*`, not production portions) |
| `umd/nvdriver-umd/tests/fuzz_cmdstream.rs` | `umd/nvdriver-umd/tests/fuzz_cmdstream/cmdstream_core.rs`, `.../dxbc_shader_vm.rs`, `.../nvcs_bind_cb_mrt.rs`, `.../nvcs_varyings_slots_p1_34.rs`, `.../nvcs_slots_p1_33.rs`, `.../clear_resolve_sampler.rs` |
| `src/nvidia/tests/fuzz_models.rs` | `src/nvidia/tests/fuzz_models/` + `fuzz_core_models.rs`, `fuzz_evo_bringup.rs`, `fuzz_channel_power_engine_telemetry.rs`, `fuzz_display_audio_sim.rs`, `fuzz_pre_gsp_video.rs`, `fuzz_mst_nvml_hw_queue.rs`, `fuzz_vram_bar_cursor.rs`, `fuzz_first_workload_irq.rs`, `fuzz_dma_sg_iommu.rs`, `fuzz_panel_edp_psr.rs`, `fuzz_fence_fifo_hardware_gsp.rs`, `fuzz_modeset_vblank_evo_aux.rs`, `fuzz_nop_kick_sink_eval.rs`, `fuzz_scanout_plan_ctxdma.rs`, `fuzz_evo_differential_dp_sink.rs`, `fuzz_hw_gate_hardening.rs`, `fuzz_gate5_gate6_differential.rs`, `fuzz_present_blit.rs`, `fuzz_gate6_tdr_pcie_thermal.rs` (all 19 prefixed from `src/nvidia/tests/fuzz_models/`) |
| `src/nvidia/tests/fuzz_coverage_closers.rs` | `src/nvidia/tests/fuzz_coverage_closers/common.rs`, `.../fuzz_dp_gmmu_umd.rs`, `.../fuzz_display_controllers_misc.rs`, `.../fuzz_watchdog_sync_gsp.rs`, `.../fuzz_ga10x_boot.rs`, `.../fuzz_pre_gsp_wddm_state.rs`, `.../fuzz_modeset_fence_vblank.rs`, `.../fuzz_scanout_gate5.rs` |
| `src/nvidia/tests/gate5_review.rs` | `src/nvidia/tests/gate5_review/support.rs`, `.../guards_and_gate_hardening.rs`, `.../modeset_seats.rs`, `.../kernel_seats_cp.rs`, `.../scratch_rearm_s2.rs`, `.../stageb_w1_s3.rs` |
| `src/nvidia/src/gpu/vram_vaspace_model/tests.rs` | `src/nvidia/src/gpu/vram_vaspace_model/tests/segment_allocator.rs`, `scanout_surface.rs`, `reservations.rs`, `reserve_sets.rs` (allowed after accepted R3 companion-folding fix `f3af97bb`; keeps `unit_tests=40`) |

Rules for every split commit:
- Add only the paths created by that commit, in facade+portion order, then
  run `python3 tools/source_pin_registry.py --check --json` (must report
  `ok: true`, `errors: []`, no missing/overlap). Never list a facade as its
  own portion; never add a path owned by another logical row; never edit a
  pin needle/assertion/test name to satisfy `--check`.
- The registry validator scans `src/nvidia/tests/**/*.rs` for both
  `include_str!` and `source_pins::source` calls. `gate5_review` chunks use
  only `source_pins::source(...)`; fuzz/gate5 chunk files are in subdirs and
  top-level `tools/run_fuzz_suite.sh` script pins are unaffected.
- Both coverage-tooling defects from §4.2 are resolved in the accepted R3
  host-only fix `f3af97bb`: companion `tests.rs` expands via
  `registry.paths_for()`, and registered test portions inherit the facade
  fuzz/differential classification independent of chunk stem. R4 does not
  edit the coverage tool or baseline; the compose base must include
  `f3af97bb` before STEP 2.

**`gate5_review.rs` wiring and pre-seeded pin paths (16/16 present):**
The root declares `#[path = "support/source_pins.rs"] mod source_pins;` and
replaces every literal `include_str!` with `source_pins::source(...)` (14
top-level pin accessors in `gate5_review/support.rs` plus the 2 inline pins
at base lines 2729 and 2739 in `gate5_review/stageb_w1_s3.rs`). Verified
against `c799db14:tools/source_pin_registry.tsv`: all 16 logical paths used
by `gate5_review.rs` are already registered — no missing entry and no path
mismatch:

`kernel-wddm/src/gsp_session/ampere.rs`,
`kernel-wddm/src/dxgk/kmdod/present_gate.rs`,
`src/nvidia/src/optin_state.rs`, `kernel-wddm/src/vblank_chain.rs`,
`kernel-wddm/src/dxgk.rs`, `kernel-wddm/src/permit_io.rs`,
`kernel-wddm/src/gsp_session.rs`,
`kernel-wddm/src/gsp_session/ampere_s2_steps.rs`,
`kernel-wddm/src/gsp_session/ampere_s2_teardown.rs`,
`kernel-wddm/src/dxgk/notifier_bind.rs`,
`kernel-wddm/src/flip_program.rs`,
`src/nvidia/src/gpu/display/flip_chain_model.rs`,
`src/nvidia/src/gpu/display/scanout_presenter.rs`,
`src/nvidia/src/gpu/display/present_model.rs`,
`src/nvidia/src/gpu/display/scanout_register_model/mod.rs`,
`kernel-wddm/src/gsp_session/ampere_s2_dispatch.rs`.

Every symbol/const call site in the moved chunks uses the accessor, while
all needles, assertions, seeds, `#[ignore]` attributes, and 42 test names
stay unchanged. REFACTOR-3 does not edit `gate5_review.rs`; R4 owns this
wiring.

**Registry audit integration:** the accepted registry also makes
`audit_test_coverage_matrix.py`, `audit_model_wiring.py`,
`audit_cpl_abi.py`, and `audit_display_ddis.py` read logical source
(facade+portions) for registered production splits. `refexec` and CPL are
not under `src/nvidia/src`/`tests` scan roots for those tools; the only
core-src split in this lane is the `vram_vaspace_model` test companion
covered by the mismatch above. Per §4.4 there is no per-lane generated-doc
regen; Helper 1 runs the single generator-only regeneration at landing.

## 5. Mechanical STEP 2 commit sequence (HOLD — not cleared)

**HOLD:** no production or test-file splits may start until B states the
exact STEP 2 clearance. Preparation already complete: `wt/refactor4-umd-tests`
plan commits are rebased onto R3's rebased registry tip `5f7d5ea3` / tree
`b7162206` (base `5c49ec5b` / tree `726b60bc`), and the plan inventory is
re-baselined and verified unchanged for all 21 scoped files in §1.2.

When B clears STEP 2 (with A's go):

1. Re-verify the worktree is on the cleared base (must include registry
   `c799db14` + docs `01fdaf04` + fix `f3af97bb` rebased onto `5c49ec5b`)
   and re-run the inventory line check; update execution notes for any drift
   (no code logic edits). Confirm accepted R3 fixes `c799db14` (registry) and
   `f3af97bb` (companion/fuzz coverage classification) before touching
   `vram_vaspace_model/tests.rs` or test chunks.
2. **UMD refexec production** — facade + 10 child modules; add production
   child paths to `umd/nvdriver-umd/src/refexec.rs` row in
   `tools/source_pin_registry.tsv`; run registry `--check --json`, `refexec`
   unit tests, `fuzz_surface_scene`, `shader_vm` callers; verify public
   symbols unchanged.
3. **UMD refexec tests** — `refexec/tests.rs` + 6 chunks; register chunks per
   R3/B ruling if required; test names/count 19 unchanged.
4. **UMD fuzz_cmdstream** — root + 6 chunks; add chunk paths to row; run
   registry `--check`; target `fuzz_cmdstream` (15 tests) green.
5. **nvidia fuzz_models** — root + 19 `fuzz_*` chunks; add chunk paths to
   row; run registry `--check`; 66 tests green; runner pin and coverage
   baseline unchanged.
6. **nvidia fuzz_coverage_closers** — root + `common.rs` + 7 `fuzz_*`
   chunks; add chunk paths to row; run registry `--check`; 32 tests green.
7. **nvidia gate5_review** — root (`#[path = "support/source_pins.rs"] mod
   source_pins;`) + support + 5 chunks; add chunk paths to row; run registry
   `--check`; 42 tests / 4 ignored green (`cargo test -p nv-win-core --test
   gate5_review` and `-- --ignored`).
8. **vram_vaspace_model tests** — root + 4 chunks; 40 tests green; coverage
   audit and display coverage audit show same unit count / no new gaps;
   register the four chunks in the `vram_vaspace_model/tests.rs` row and run
   registry `--check` (accepted fix `f3af97bb` keeps `unit_tests=40`).
9. **CPL production facades** — split in owner groups:
   `json/`, `display_modes/`, `display/`, `backend/`, `profiles/`,
   `gpu_status/`, `win_ccd/`, `driver_packages/`, `telemetry_history/`,
   `gui/win32/proc/`, `gui/actions/`, `gui/`; each group builds/tests its
   module tests and keeps public paths.
10. **CPL test monoliths** — `cli/tests.rs`, `page_model/tests.rs`,
    `gui/tests.rs` chunks; counts 27/13/13 and names unchanged.
11. **Verification sweep** — all gates in section 6, name-list diff comparison,
    panic/coverage/ABI audits, runner/parity pins, and report the
    generated-doc impact to A/Helper 1. **No per-lane doc regen commit**;
    Helper 1 does ONE generator-only regen at landing (§4.4).
12. Report after each batch with commit/tree, registry `--check`, test
    name/count preservation, parity/fuzz pins, coverage new=0, panic strict 0
    on production code, fmt×2, clippy `-D warnings`, and tests.

Each commit is a small coherent mechanical slice (facade + its children +
import fixes; one file/family per batch: refexec production then tests,
fuzz_cmdstream, CPL ≥400-line files, fuzz_models, fuzz_coverage_closers,
gate5_review via source_pins, vram tests) that includes its registry portion
paths and `source_pin_registry.py --check --json`, compiles and tests green
before the next, and reports after the batch. Do not mix semantic changes,
generated docs, or baseline edits into move commits; never push, no
stash/gc/prune.

## 6. Verification gates for STEP 2

All commands use an isolated target directory under the heavy lock; no VM or
hardware is involved.

- **Format (all workspaces + include chunks):**
  - `cargo fmt --all -- --check` (root workspace)
  - `cargo fmt --manifest-path kernel-wddm/Cargo.toml --all -- --check`
  - `cargo fmt --manifest-path umd/nvdriver-umd/Cargo.toml --all -- --check`
  - `cargo fmt --manifest-path apps/nvdriver-cpl/Cargo.toml --all -- --check`
  - `rustfmt --check --edition 2024 --config-path rustfmt.toml` over every
    `include!` chunk (root/UMD workspaces use edition 2021; pass the owning
    crate's edition) — required because `cargo fmt` does not traverse
    `include!` files.
- **Build/clippy:** root `cargo clippy --workspace --all-targets -- -D warnings`;
  `cargo clippy --manifest-path umd/nvdriver-umd/Cargo.toml --all-targets -- -D warnings`;
  `cargo clippy --manifest-path apps/nvdriver-cpl/Cargo.toml --all-targets -- -D warnings`.
  Build the consuming UMD/CPL binaries/tests as well as their libraries.
- **Tests:** `cargo test --workspace`; UMD `cargo test --manifest-path
  umd/nvdriver-umd/Cargo.toml`; CPL `cargo test --manifest-path
  apps/nvdriver-cpl/Cargo.toml`; targeted
  `cargo test -p nv-win-core --test fuzz_models --test fuzz_coverage_closers --test gate5_review`
  (including `-- --ignored` for the 4 gate5 ignored tests);
  `cargo test --release --manifest-path umd/nvdriver-umd/Cargo.toml --test fuzz_cmdstream`.
- **Name/count preservation:** capture `cargo test ... -- --list` for each
  scoped target before moving and after the final move; diff exact names and
  counts (expected: 19/15/66/32/42+4 ignored/40 and CPL module test counts
  2/8/9/3/9/4/2/0+16/0+10/0/0/0+27/13/13 unchanged). Any difference is a
  blocking defect.
- **Source-pin registry (per split commit):**
  `python3 tools/source_pin_registry.py --check --json` must report
  `"ok": true` with `errors: []`, zero missing files, zero overlaps. Run it
  immediately after adding the commit's portion paths to
  `tools/source_pin_registry.tsv`; never defer registration to a later
  commit. Also run the shared registry parity tests
  (`tests/parity/test_source_pin_registry.py` / Rust
  `cargo test -p nv-win-core --test source_pin_registry`) once the new base
  includes the accepted registry.
- **Offline audits:** `python3 tools/audit_test_coverage_matrix.py --baseline
  tools/test_coverage_baseline.json` (new=0), `python3 tools/audit_display_test_coverage.py
  --baseline tools/display_test_coverage_baseline.json` (new=0),
  `python3 tools/audit_panic_sites.py --baseline tools/panic_sites_baseline.json`
  (strict 0 new on production code), `python3 tools/audit_cpl_abi.py`,
  `python3 tools/audit_docs_metadata.py --strict`,
  `python3 tools/check_docs_links.py`, runner/parity pins
  (`bash -n tools/run_fuzz_suite.sh`,
  `tests/parity/test_run_fuzz_suite_script.py`,
  `tests/parity/test_source_pin_registry.py`), parity suite
  `python3 tools/run_parity_tests.py` (or unittest discover), and the full
  offline scorecard for non-generated gates. Because R4 does no per-lane
  generated-doc regen (§4.4), generated-docs freshness may show expected
  line-reference staleness on the branch; record it and report to
  A/Helper 1 without editing generated docs. Record outcomes as `[V]`
  offline evidence only.
- **Heavy commands** are wrapped as
  `TMPDIR=/home/pepe/.cache/tmp-gate flock ~/.cache/nvdriver-heavy.lock nice -n 19 env CARGO_BUILD_JOBS=4 NVDRIVER_OFFLINE_PARITY_RUNNER=1 CARGO_TARGET_DIR=/home/pepe/nvdriver-wt/.target-refactor4-umd-tests <command>`.

## 7. Conflict map vs in-flight lanes

**Composition status at official base `5c49ec5b` / tree `726b60bc`:** the base
composes the FIX-2 frame fix (`d5f7202f`/`67d85ffe`/`dd8a3030`), ESC-A F4/F9
(`166daa3c`/`ee8e9c15`), IMPL-2 hwqueue (`ac8e238d`), PS5.1 validate fix
(`6e501f59`) and Standards hygiene/licensing/docs/verification commits. The
rows below are historical observations from `28381753` plus current rules;
those lanes are no longer pre-STEP-2 blockers. REFACTOR-3 has rebased the
accepted registry (`c799db14` + docs `01fdaf04` + fix `f3af97bb`) onto
`5c49ec5b` at `wt/refactor3-s2` tip `5f7d5ea3` / tree `b7162206` (registry
check ok 56/43), and R4's plan commits are already rebased onto `5f7d5ea3`.
**STEP 2 is NOT cleared:** B has not stated the exact STEP 2 clearance, so
no production/test splits may start (§5 is on HOLD). REFACTOR-1/2 registry
portion rules remain for their own split lanes.

| Lane | Observed branch / worktree / tip | Files it touches | Overlap with REFACTOR-4 | Rule / order |
|---|---|---|---|---|
| **FIX-2 frame fix** | LANDED in official base `5c49ec5b`; historical worktree `wt/driverentry-stack-fix` at `28381753` (+ `wt/fix2-hvci-stack`) | KMD init/display inline-frame fixes, stack audit (`audit_kernel_stack_frames.py`) | No direct scoped file overlap. Indirect: `gate5_review.rs` reads logical sources (`kernel-wddm/src/dxgk.rs`, `vblank_chain.rs`, etc.) through `source_pins::source`; composition includes its edits | No pre-compose action left. R3 registry rebase and R4 plan rebase are done; once B clears STEP 2, run registry `--check`, gate5_review + full tests; never weaken pins. |
| **ESC-A F4/F9** | LANDED in official base `5c49ec5b` (composed from tip `166daa3c`); historical worktree `/home/pepe/nvdriver-wt/esc-f4f9-composition` | `kernel-wddm/src/dxgk.rs`, `src/nvidia/src/gpu/umd_submit_valid.rs`, `wddm_state.rs`, `src/nvidia/tests/escape_security.rs` (15 tests), capture/IRQL baselines reflected in base | No direct scoped file overlap. `fuzz_coverage_closers.rs` contains `fuzz_umd_submit_valid_bytes_and_state` (calls public model); base's escape_security.rs has 15 tests | No pre-compose action left. Keep escape test changes out of our split; if a later ESC-A change touches `fuzz_models.rs`, only the `fuzz_models/fuzz_fence_fifo_hardware_gsp.rs` portion is conflicted; never hand-merge into moved chunks. |
| **IMPL-2 hwqueue honest** | LANDED in official base `5c49ec5b` (composed from `ac8e238d`); historical worktree `wt/impl2-hwq-2838` | `kernel-wddm/src/dxgk.rs`, `src/nvidia/src/gpu/hw_queue_model.rs`, `hw_queue_model/ddi_signal.rs` + 3 tests, `wddm_state.rs`, new `src/nvidia/tests/fuzz_hw_queue_ddi.rs` (2 tests), `irql_baseline.json`, existing `fuzz_hw_queue_ddi` registration in `tools/run_fuzz_suite.sh` | No direct scoped file overlap. `fuzz_models.rs` has `fuzz_hw_queue_hostile_sequences` in `fuzz_models/fuzz_mst_nvml_hw_queue.rs`; new test file `fuzz_hw_queue_ddi.rs` is a base-registered top-level fuzz suite outside this lane | No pre-compose action left. Do not absorb `fuzz_hw_queue_ddi.rs` or edit its runner registration; existing base generated docs already reflect its rows. |
| **PS5.1 validate fix** | LANDED in official base `5c49ec5b` (composed from `6e501f59`) | `tools/build_sys.ps1`, `tools/validate_all.ps1` | None in source scope; validation gate tooling | No pre-compose action left; use the composed scripts for gates. |
| **REFACTOR-1 dxgk** | `wt/refactor1-dxgk` at `28381753` (clean, plan-only thread) | `kernel-wddm/src/dxgk.rs` + handler splits; fills `kernel-wddm/src/dxgk.rs` row portions in accepted registry using REFACTOR-3's API | No direct file overlap. `gate5_review` reads logical `kernel-wddm/src/dxgk.rs` through `source_pins::source`, so when REFACTOR-1 splits `dxgk.rs` its portions must be added to that pre-registered row (in logical order) and `source_pin_registry.py --check` must pass before refactor tests move; no separate pin scheme | Plan/execute REFACTOR-1 independently; add its `dxgk.rs` portions to the registry row in the move commit (do not make REFACTOR-4 search child files). Verify `gate5_review` needles unchanged; REFACTOR-4 does not alter pins or assertions. |
| **REFACTOR-2 kmd splits** | `wt/refactor2-kmd` at `28381753` (clean) | `hw_exec.rs`, `gsp_session.rs`, `gsp_session/ampere.rs`, `admin.rs`, `vblank_chain.rs`; each is pre-registered in `tools/source_pin_registry.tsv` (plus `gsp_session/ampere_s2_*` and `permit_io.rs` pins) | No direct file overlap. `gate5_review` reads logical sources for `ampere.rs`, `vblank_chain.rs`, `gsp_session.rs`, `ampere_s2_steps.rs`, `ampere_s2_teardown.rs`, `ampere_s2_dispatch.rs`, `permit_io.rs`; REFACTOR-2 must append its portion paths to each pre-registered row | Compose REFACTOR-2 after adding its portions to the registry rows and running `--check`; re-run `gate5_review` plus `test_s2_*` parity pins. No separate scheme; no facade-text pin workaround. |
| **REFACTOR-3 core/ABI splits + registry** | `wt/refactor3-s2` rebased registry tip `5f7d5ea3` / tree `b716220659b6bc1a7b12f9b460b67281396a889b` on official base `5c49ec5b` (same accepted content as `wt/refactor3-core` `f3af97bb` / tree `df213480`; registry `c799db14` + docs `01fdaf04` + fix `f3af97bb`; registry check ok 56/43). R4 plan commits already rebased onto `5f7d5ea3`. | 9 production core/ABI files; owns `tools/source_pin_registry.tsv`, `tools/source_pin_registry.py`, `docs/SOURCE_PIN_REGISTRY.md`, `src/nvidia/tests/support/source_pins.rs`; audit tools wired to registry; R3 does not edit `gate5_review.rs` | No direct scoped file overlap; REFACTOR-4 owns `gate5_review.rs` wiring (B confirmed it and the 16 pin paths check out) and the six pre-registered R4 rows. Indirect: shared generated docs, docs pointers, and coverage classification fixed by `f3af97bb`. | R3 rebase and R4 plan rebase are complete; **HOLD STEP 2 until B states the exact STEP 2 clearance.** Then R4 wires `gate5_review.rs` via `#[path = "support/source_pins.rs"] mod source_pins;` + `source_pins::source("...")` (no separate scheme), adds R4 portion paths per split commit, runs `--check`. R4 does not edit coverage tools/baselines. R3 must not edit R4 test monoliths. No per-lane generated-doc regen; Helper 1 does one at landing. |
| **Standards code hygiene** (concurrent helper) | LANDED in official base `5c49ec5b` (composed from `c5f00943`) | Comments/private names in KMD/core display files, licensing/docs commits | No scoped test/UMD/CPL file changed; no public renames | No pre-compose action left; facade re-exports unaffected. |

General conflict rules:

1. Never resolve a conflict by editing moved test logic or generated docs by
   hand. FIX-2, ESC-A, IMPL-2, PS5.1 and Standards hygiene are composed in
   official base `5c49ec5b`; R3's registry rebase tip `5f7d5ea3` is rebased
   into this plan branch. **HOLD all production/test splits until B states
   the exact STEP 2 clearance**, then re-verify the base and execute §5.
2. Per the B/A ruling, REFACTOR-3 owns the shared `include_str` pin registry
   and API; it is accepted at `c799db14` / tree `f437903f`. REFACTOR-4 wires
   `gate5_review` and registers its own split portions via that API (no
   separate scheme), while REFACTOR-1/2 register their production portions
   in their own rows before moving pinned sources. All needles, assertions,
   and test names stay unchanged. The two coverage-tooling defects in
   §4.2/§4.5 are resolved by accepted R3 fix `f3af97bb`, which must be in the
   compose base. R4 does not edit coverage tools/baselines; the `fuzz_` chunk
   names remain a harmless convention but are not relied on for correctness.
3. Generated docs and docs pointers are conflict-prone shared surfaces; this
   lane does not edit `AGENTS.md` or any generated doc, performs no per-lane
   doc regen, and reports generated-doc impact to A/Helper 1 (one regen at
   landing).
4. No lane pushes, stashes, or rewrites shared branches; all work stays on
   `wt/refactor4-umd-tests` under `/home/pepe/nvdriver-wt/refactor4-umd-tests`;
   never stash/gc/prune; no push during R4 work.

## 8. OPEN items and risks

- **RESOLVED by accepted registry (`c799db14` / tree `f437903f`):**
  REFACTOR-4 `gate5_review` wiring is fixed to
  `#[path = "support/source_pins.rs"] mod source_pins;` +
  `source_pins::source("...")`; all 16 seeded pin paths are present. R4
  registers its new portion paths and runs `tools/source_pin_registry.py
  --check --json` per split commit.
- **RESOLVED by accepted R3 host-only fix `f3af97bb`:** (a) registered
  companion `tests.rs` expands via `registry.paths_for()`, so the four
  `vram_vaspace_model/tests/*.rs` chunk portions keep unit-test count 40;
  (b) registered test portions inherit the facade fuzz/differential
  classification independent of chunk stem. The compose base must include
  `f3af97bb`; R4 never edits the coverage tool or baseline.
- **HOLD — STEP 2 NOT CLEARED:** official base is
  `5c49ec5b8b3f47e7f320d38bb1bd602464818dad` / tree
  `726b60bcb474ed0cd9f7046d2b1cefcfd4eb79f7`; R3's rebased registry tip is
  `5f7d5ea394b01ebe212017e2d9af2f92206e289e` / tree
  `b716220659b6bc1a7b12f9b460b67281396a889b` and R4's plan commits are
  already rebased onto it. R4 has re-baselined the plan inventory against
  `5c49ec5b` (§1.2) and must make NO production/test-file splits until B
  states the exact STEP 2 clearance. The 400-line CPL scope and `include!`
  mechanism were accepted by B (CPL >=400 stays in scope).
- **Formatting caveat:** `cargo fmt --check` does not inspect `include!`
  chunks; direct `rustfmt --check` over the chunk list is mandatory at every
  commit that touches test chunks. Heavy commands use
  `TMPDIR=/home/pepe/.cache/tmp-gate flock ~/.cache/nvdriver-heavy.lock ...`.
- **No per-lane doc regen:** per A's STEP-2 instruction, R4 does not regenerate
  generated docs; Helper 1 performs the single generator-only regen at
  landing, and R4 reports expected generated-doc line-ref impact.
- **Line-range churn:** composition of pre-refactor lanes changes line
  numbers; STEP 2 re-measures boundaries before each move and records any
  drift, never assuming stale ranges.
- **No GPU/VM claim:** all work in this lane is offline host-only `[A]`/`[V]`.
