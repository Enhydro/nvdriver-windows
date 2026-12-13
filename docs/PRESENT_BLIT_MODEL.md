# Present Blit Model: WARP Desktop to VRAM Scanout (Gate 6)

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document describes [`present_blit_model.rs`](../src/nvidia/src/gpu/present_blit_model.rs) (with [`present_blit_model/tests.rs`](../src/nvidia/src/gpu/present_blit_model/tests.rs) and the differential oracle `fuzz_present_blit_oracle` in [`src/nvidia/tests/fuzz_models.rs`](../src/nvidia/tests/fuzz_models.rs)), the pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free model of the display-only/WARP present path (no 3D engine): a desktop rendered by WARP/CPU in system memory reaches the VRAM scanout surface either by CPU write-combining stores through the BAR1 aperture or by Copy-Engine DMA, under a fence the flip waits on. **[A]**

## Open Reference Provenance (`file:line`)

**[A]** The model derives from read-only open sources and in-repo contracts:

- `open-gpu-kernel-modules/.../clc6b5.h` (CE copy methods, consumed via the existing `engine_push_model` emitter and `vidmm_model::CopyEngineDmaDesc::to_clc6b5_methods`). **[A]**
- `open-gpu-kernel-modules/.../nvkms-evo4.c:1757-1787` + `evo_window.rs` `BlockLinear { log2_gob_height, pitch_blocks }` (block-linear surface descriptor fields only; the GOB swizzle below is restated from those fields, not a nouveau copy). **[A]**
- `linux-nouveau` GOB geometry (64-byte wide rows) as the layout the swizzle restates. **[A]**
- Repo contracts: `submit_model::fence_lt` (wrap-safe fence order), `present_model::FlipRequest` (flip payload shape; the flip/fence gate itself lives here because `FlipRequest` carries no fence), `scanout_backing` (pinned VRAM + session residency the blit lands in). **[A]**

## Model Components

- **Dirty-rect tracking + coalescing (`[A]`):** rects are clamped to the surface, empties dropped, overlapping or edge-adjacent rects merged to bounding boxes, deterministically, bounded by `MAX_DIRTY_RECTS` (fail-closed `TooManyRects`; the caller falls back to one fullscreen rect explicitly). Merging may over-cover clean gap pixels; that is sound only under the conservative-dirty-tracking contract (unmarked pixels are identical in source and scanned-out frame), which a persistent WARP back-buffer upholds. **[A]**
- **Tiling (`[A]`):** `tiled_offset` maps pixels to bytes for linear pitch and for block-linear GOB surfaces (`pitch_blocks`, `log2_gob_height` in {3..=8}; anything else fails closed). The swizzle is bijective (proven by round-trip property tests) but its exact stock-silicon match is UNVERIFIED beyond the descriptor fields. **[A]**
- **Path selection (`[A]`):** CPU write-combine when the dirty bytes fit both the WC frame budget and the CPU cap (lowest latency); otherwise Copy-Engine DMA (throughput); block-linear destinations always take the CE (a WC stream cannot practically emit tiled layouts). All bandwidth numbers and the 256 KiB CPU cap are UNVERIFIED estimates with the 1080p60 default (`~97 us` CE / `~3863 us` WC per full frame vs the 16666 us budget) — replace with measured values per platform. **[A]**
- **Plan + fence ordering (`[A]`):** `plan_blit` emits one op per coalesced rect plus a closing `FenceSignal`; CE ops lower to one descriptor per tile chunk per row (`ce_row_descs` into a caller buffer, failing closed when it is short). The flip for `fence_id` may latch only after that fence retires (`BlitFenceState::flip_allowed`); until then the compositor keeps the previous frame — so a half-copied frame can never be presented. **[A]**
- **CE phys-mode selection (`[A]`/`[V]`):** every `ce_row_descs` descriptor marks the WARP/sysmem source `src_phys_target = CoherentSysmem` so the emitted stream programs `NVC6B5_SET_SRC_PHYS_MODE = 1`; a bare `PHYSICAL` launch with no mode word defaults to LocalFb/VRAM (`0`) on both HW and `SimGpuPlatform`, which would alias a sysmem PA into VRAM (caught by the e2e test: `PhysicalOutOfBounds` on `step`). The destination keeps the VRAM default. **[A]** **[V]**
- **Failure / TDR (`[A]`):** `rollback_blit` fails the fence and keeps the old frame (nothing to unroll: copies never latch before the fence). `check_blit_hang` reports `TdrHung` when no completion is observed within the tick timeout. **[A]**

## Verification (`[V]`)

**[V]** 14 host unit tests cover coalescing (merge/clamp/determinism/overflow fallback), GOB geometry spot values, tiling bijectivity over a 512-pixel grid, 1080p60 budget arithmetic, CPU vs CE path selection (including tiled-forces-CE), exact span computation, per-row CE desc striding, tiled chunking (row crossing a tile boundary yields two descs whose bytes sum to the row), short-buffer fail-closed, wrap-safe fence monotonicity, keep-old-frame rollback, and hang detection with a grace window. The differential fuzz test (`fuzz_present_blit_oracle`, 256 seeded iterations) replays every plan through an independent per-pixel oracle: merged coverage must be a superset of the dirty set, clean pixels may only carry their own source identity, CE descs must tile each row exactly (no gaps/overlaps, in-span), byte values must match on linear paths, tiled byte offsets must cover every dirty pixel without escaping the tiled span, and identical inputs must produce identical op streams. **[V]**

## UNVERIFIED Items

- BAR1 write-combining store throughput, CE engine scheduling weight, wall-clock TDR timeouts, and per-platform bandwidth numbers are UNVERIFIED; the sim executes copies synchronously per `step()`. **[A]**
- The exact stock GOB layout match and compressed-kind tiling are UNVERIFIED beyond bijectivity. **[A]**
- The D1 aperture lesson applies to the KMD lowering: cached+snooped sysmem sources must ride `PHYS_PCI_COHERENT` (3), never `PHYS_PCI` (2) — the model marks `src_coherent` per op so the KMD programs the right aperture/PCF. **[A]**
- Live GSP-RM, runlist, interrupt, and per-SKU firmware behavior are UNVERIFIED (`[VM]`/`[H]`). **[A]**

## See also

- [`SCANOUT_WRITE_PATH.md`](SCANOUT_WRITE_PATH.md) — CE-side write-path comparison and fence-gated `WriteSequence` ordering design. **[A]**
