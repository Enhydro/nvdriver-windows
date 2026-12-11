# GPU VRAM/GART Block Allocator, BAR1 CPU-Visible Window Planner & GPU VASpace Range Allocator

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document describes [`vram_vaspace_model.rs`](../src/nvidia/src/gpu/vram_vaspace_model.rs) (with [`vram_vaspace_model/tests.rs`](../src/nvidia/src/gpu/vram_vaspace_model/tests.rs)), the pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free physical segment planner and GPU VA-space range allocator, with read-only seams into [`vidmm_model.rs`](../src/nvidia/src/gpu/vidmm_model.rs) segment configs and [`gmmu_ga10x.rs`](../src/nvidia/src/gpu/gmmu_ga10x.rs) page-table building. **[A]**

## Open Reference Provenance (`file:line`)

**[A]** Every constant and seam in `vram_vaspace_model.rs` is derived from open-source headers, `linux-nouveau`, and existing clean-room repo contracts only:

- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/class/cl00de.h:80-88` — `RUSD_BAR1_MEMORY_INFO` carries `bar1Size` and `bar1AvailSize` fields; BAR1 aperture sizing is a reported quantity. **[A]**
- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/ctrl/ctrl2080/ctrl2080fb.h:364` — `NV2080_CTRL_FB_INFO_INDEX_ALLOW_PAGE_RETIREMENT` (`0x2A`) framebuffer info index. **[A]**
- `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/subdev/mmu/base.c:380` — the sysmem VMM is registered under the name `"gart"`. **[A]**
- Repo contract [`gmmu_ga10x.rs`](../src/nvidia/src/gpu/gmmu_ga10x.rs) lines 27-36 — `GA10X_VA_BITS=49`, `GA10X_VA_LIMIT`, `PAGE_SIZE_4K`/`PAGE_SIZE_64K`/`PAGE_SIZE_2M`; line 682 `MapAttr::default_vram`; line 1140 `PageTableBuilder::map_range`. **[A]**
- Repo contract [`vidmm_model.rs`](../src/nvidia/src/gpu/vidmm_model.rs) — `SegmentKind::{Vram, CpuVisibleAperture, SystemMemory}` and `SegmentConfig` consumed by `VidMmModel::init`. **[A]**

## Physical Segment Planner

**[A]** `SegmentAllocator` is an address-ordered tile allocator over one physical segment: tiles always cover `[base, base+size)` contiguously in ascending order, allocation splits a free tile into prefix/allocation/suffix pieces, and freeing coalesces with free neighbors on both sides. Alignment classes are 4 KiB, 64 KiB, and 2 MiB (mirroring `gmmu_ga10x::PageSize`); allocations record pinned/evictable flags, `try_evict` refuses pinned tiles, and accounting (`free_bytes`, `largest_free_bytes`, `fragmentation_permille`, `snapshot_regions`) derives from the tile list. Fail-closed errors cover `InvalidSize`, `InvalidAlignment`, `InvalidFlags`, `NoSpace`, `TableFull`, `DoubleFree` (previously issued ID), `UnknownAllocation`, and `Pinned`. **[A]**

**[A]** `PhysicalMemory::new(vram_base, vram_size, bar1_size, gart_base, gart_size)` derives the visible segment as `min(bar1_size, vram_size)` at `vram_base`, the invisible segment as the remaining VRAM, and the GART segment at `gart_base`. With ReBAR sizing (`bar1_size == vram_size`) the visible segment spans the full VRAM; a 256 MiB-class BAR leaves the remainder invisible. Segment sizes are caller inputs: no artificial VRAM, BAR, or VA cap is encoded anywhere in the planner. **[A]**

## GPU VA-Space Allocator and GMMU/VidMm Seams

**[A]** `VaAllocator` keeps sorted VA ranges above a reserved low guard range `[0, guard_end)` (default `DEFAULT_VA_GUARD_END` = 1 GiB, caller-configurable). Small mode rounds allocations to 4 KiB, big mode to 64 KiB; both reject guard violations, out-of-range ends past `va_size`, alignment mismatches in `alloc_at`, and interval overlaps, and free by monotonic ID with the same double-free semantics as the physical allocator. **[A]**

**[A]** Seams reuse existing public APIs read-only: `PhysicalMemory::vidmm_config` translates each segment into a `vidmm_model::SegmentConfig` (Visible → `CpuVisibleAperture`, Invisible → `Vram`, GART → `SystemMemory`), and `VaAllocator::plan_map_into_gmmu` drives `gmmu_ga10x::PageTableBuilder::map_range` with `MapAttr::default_vram` at the allocation's page size, mapping builder errors into `AllocError::Gmmu`. **[A]**

## See also

- [`SCANOUT_SURFACE_MODEL.md`](SCANOUT_SURFACE_MODEL.md) — scanout geometry, placement rule, and bound-allocation seam on top of this planner. **[A]**

## UNVERIFIED Items

- The default 1 GiB VA guard end (`DEFAULT_VA_GUARD_END`) is a model default; the exact reserved low-PDE range per architecture is UNVERIFIED in the sources read. UNVERIFIED.
- The 256 MiB small-BAR figure is a caller-supplied geometry example, not a hardware constant read from the open headers; BAR1 window placement per platform/BIOS is UNVERIFIED. UNVERIFIED.
- GART aperture base/size selection (which sysmem window, alignment beyond 4 KiB) is caller policy; no GART sizing constants are established in the sources read. UNVERIFIED.
- Tile-table capacities (`MAX_SEGMENT_REGIONS=32`, `MAX_VA_RANGES=32`) are model storage bounds; `TableFull` results from them are model limits, not hardware limits. UNVERIFIED as hardware statements.
- Allocator placement policy (address-ordered first-fit) is a model choice; stock RM/VidMm placement and eviction ordering are UNVERIFIED here.
- Live GSP-RM execution on Windows WDDM (`[VM]`/`[H]`) remains UNVERIFIED.

## Verification (`[V]`)

**[V]** Host unit tests in [`vram_vaspace_model/tests.rs`](../src/nvidia/src/gpu/vram_vaspace_model/tests.rs) cover: ReBAR full-VRAM visible spans with allocations past 256 MiB, small-BAR visible/invisible splitting with oversized-visible `NoSpace`, alignment splitting at 64 KiB and 2 MiB with tile-coverage invariants after every sequence, neighbor coalescing down to a single tile, double-free vs unknown-allocation errors, pinned eviction refusal, invalid flags/size/alignment, `TableFull` while free bytes remain, fragmentation-permille arithmetic, VA guard/alignment/overlap/bounds rejection in big-page mode, 4 KiB first-fit hole reuse, `vidmm_model` segment-config translation, an end-to-end `plan_map_into_gmmu` map plus overlap-on-remap through the real `gmmu_ga10x` builder, and byte-identical deterministic handle sequences. **[V]**
