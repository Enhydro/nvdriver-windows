# Scanout surface write path: BAR1 WC vs CE DMA + fence-gated flip

**Status: design + host-testable pure model only. `[A]` static analysis/design,
`[V]` offline tests. No VM (`[VM]`), no hardware (`[H]`), no measured
bandwidth, no kernel-wddm change.** This note covers roadmap §11.7 Item 5
(`docs/STAGE_B_FLIP_WIRING_PLAN.md`) and extends
[`PRESENT_BLIT_MODEL.md`](PRESENT_BLIT_MODEL.md).

## 1. Transport comparison

The sysmem (WARP/CPU) desktop reaches the S2-bound VRAM scanout surface by one
of two transports. Both remain **UNVERIFIED** on real silicon; every
throughput/latency figure below is a caller-supplied estimate from
`present_blit_model::BlitBudget`, not a measured stock number.

| | BAR1 write-combine (CPU) | Copy-Engine DMA |
|---|---|---|
| Mechanism | CPU streaming stores through the write-combining BAR1 mapping, software-strided rows | CE descriptor copy from system memory to VRAM, emitted through `engine_push_model` / `vidmm_model::CopyEngineDmaDesc` |
| Strength (estimate) | lowest latency, no engine round-trip, CPU owns dirty pixels | higher throughput; required for block-linear/tiled destinations |
| Estimate used by the model | `BlitBudget::default_1080p60().bar1_wc_write_bw_bps` (~2 GiB/s estimate) | `ce_copy_bw_bps` (~80 GiB/s class estimate) |
| Practical cap | `cpu_max_bytes` (256 KiB estimate) keeps the CPU free for the compositor | frame budget (`fits`) |
| Tiling | linear destinations only; a WC stream cannot practically emit GOB layouts | linear or block-linear (`ScanTiling::BlockLinear`) |
| Failure | copy fault -> sequence abort, old frame retained | CE fault/timeout -> fence fails, old frame retained |

`estimate_write_paths(bytes, budget)` returns both estimates and
`choose_blit_path` selects CPU WC only when the dirty bytes fit both the WC
frame budget and the CPU cap; otherwise (or when tiled/`force_ce`) it selects
CE. The defaults are **UNVERIFIED estimates**; a platform integrator must
replace them with measured values before claiming a transport decision.

## 2. CE method encoding provenance

No new encoding is introduced here. The CE descriptors are the repo's existing
`vidmm_model::CopyEngineDmaDesc`, lowered by
`to_clc6b5_methods`/`engine_push_model` to the open-source CE copy class:

- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/class/clc6b5.h` — CE copy
  method class consumed by the existing emitter. **[A]**
- `present_blit_model::BlitOp::ce_row_descs` — one descriptor per linear row,
  or one per 64-byte tile chunk for block-linear rows, with a coherent-sysmem
  source aperture (`src_phys_target = CoherentSysmem`, matching
  `NVC6B5_SET_SRC_PHYS_MODE = 1`). **[A]**
- `linux-nouveau` GOB geometry (64-byte wide rows) is the layout restated by
  `tiled_offset`; the exact stock layout match remains UNVERIFIED beyond
  bijectivity. **[A]**

No proprietary header, binary, or decompiled source is used.

## 3. Fence-gated ordering

`present_blit_model::WriteSequence` is the pure ordering contract:

1. `begin(plan)` — non-empty copy list and a real fence id.
2. one `note_copy_complete()` per copy op;
3. `flush_dirty()` — the dirty-rect flush is mandatory after all copies;
4. `submit_fence()`;
5. `note_fence_complete()` — fence retirement;
6. `program_flip()` — the only transition that permits the presenter to
   submit the new frame.

Only `FenceRetired` reports `flip_allowed()`. A flip programmed before the
fence, a fence submitted before the dirty flush, or any action after
`abort(step)` fails closed and keeps the old frame. The presenter remains
caller-gated: `ScanoutPresenter` has no auto-ack/fence knowledge, so the KMD
seat must call `program_flip()`/check `flip_allowed()` before
`submit_present`. The lifecycle test
`presenter_flip_waits_for_surface_write_fence` pins that call order: no flip is
staged before retirement, a failed sequence cannot release a flip, and the
presenter accepts only after the sequenced gate opens.

Failure at every step is explicit: `WriteStep::{Copy, DirtyFlush,
FenceSubmit, FenceRetire, FlipProgram}` can each abort the sequence; later
actions return `Failed(step)` and `flip_allowed()` stays false.

## 4. Verification (`[V]`)

- `present_blit_model/tests.rs`: `estimate_write_paths_uses_caller_estimates`,
  `write_sequence_orders_copy_flush_fence_flip`,
  `write_sequence_failure_at_every_step_keeps_flip_closed`,
  `write_sequence_dirty_flush_and_fence_are_mandatory`, plus the pre-existing
  14 blit tests and the seeded `fuzz_present_blit_oracle`.
- `scanout_presenter/tests.rs`:
  `presenter_flip_waits_for_surface_write_fence`.
- Mutants run and RED (restored after each):
  - remove the `FenceRetired` check in `program_flip` (flip before fence);
  - remove the `DirtyFlushed` check in `submit_fence` (skip dirty flush);
  - `tile_stride = gob_w_bytes * (h + 1)` (tiling stride off-by-one), killed
    by `tiling_offsets_match_gob_geometry`.
- Host gates: fmt/clippy/test workspace; generated-doc freshness via
  generators; scorecard `--skip-cargo`. No VM/GPU.

## 5. UNVERIFIED items

- BAR1 write-combining store throughput, CE scheduling weight, wall-clock
  fence/TDR timeouts, and per-platform bandwidth numbers: **UNVERIFIED**
  estimates only; measure in a disposable VM before choosing the production
  transport.
- Exact stock GOB/block-linear layout and compressed-kind tiling:
  **UNVERIFIED** beyond bijectivity.
- Real CE descriptor completion/fence semantics on the target SKU:
  **UNVERIFIED**; the model is host-side ordering only.
- Live GSP-RM/runlist/interrupt behavior: **UNVERIFIED** (`[VM]`/`[H]`).

## See also

- [`PRESENT_BLIT_MODEL.md`](PRESENT_BLIT_MODEL.md) — dirty-rect coalescing,
  tiling math, CE lowering, fence state, rollback/hang model.
- [`STAGE_B_FLIP_WIRING_PLAN.md`](STAGE_B_FLIP_WIRING_PLAN.md) §11.7 Item 5 —
  roadmap scope: CE-side design now, BAR1 seat decision after Item 7 probe
  data.
