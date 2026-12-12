# GPU VRAM/GART Block Allocator, BAR1 CPU-Visible Window Planner & GPU VASpace Range Allocator

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document describes [`vram_vaspace_model.rs`](../src/nvidia/src/gpu/vram_vaspace_model.rs) (with [`vram_vaspace_model/tests.rs`](../src/nvidia/src/gpu/vram_vaspace_model/tests.rs)), the pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free physical segment planner and GPU VA-space range allocator, with read-only seams into [`vidmm_model.rs`](../src/nvidia/src/gpu/vidmm_model.rs) segment configs and [`gmmu_ga10x.rs`](../src/nvidia/src/gpu/gmmu_ga10x.rs) page-table building. **[A]**

## Open Reference Provenance (`file:line`)

**[A]** Every constant and seam in `vram_vaspace_model.rs` is derived from open-source headers, `linux-nouveau`, and existing clean-room repo contracts only:

- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/class/cl00de.h:80-88` — `RUSD_BAR1_MEMORY_INFO` carries `bar1Size` and `bar1AvailSize` fields; BAR1 aperture sizing is a reported quantity. **[A]**
- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/ctrl/ctrl2080/ctrl2080fb.h:364` — `NV2080_CTRL_FB_INFO_INDEX_ALLOW_PAGE_RETIREMENT` (`0x2A`) framebuffer info index. **[A]**
- `open-gpu-kernel-modules/src/nvidia/arch/nvalloc/common/inc/gsp/gspifpub.h:77-79` — `wprCarveoutOffset` / `wprCarveoutSize` in the ACR boot parameters; `.../gsp/gsp_fw_wpr_meta.h:58` places the carveout `GSP_CARVEOUT_SIZE` bytes from the end of FB. **[A]**
- `open-gpu-kernel-modules/src/nvidia/generated/g_mem_mgr_nvoc.h:149` — `VGA_WORKSPACE_SIZE` = 128 KiB; `.../gsp/gsp_fw_wpr_meta_v1.h:84-85` reports the VGA workspace offset/size, and `.../src/kernel/gpu/fsp/arch/hopper/kern_fsp_gh100.c:1458-1461` shows the `FRTS | PMU | VGA workspace || END` layout. **[A]**
- `open-gpu-kernel-modules/src/nvidia/generated/g_disp_inst_mem_nvoc.h:129-133` — display instance-memory base/size fields (`instMemBase`, `instMemSize`) and the `instmemSetMemory` setter at `:219-225`; no fixed FB offset is encoded. **[A]**
- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/ctrl/ctrl2080/ctrl2080fb.h:90-94,256-261` — `NV2080_CTRL_FB_INFO_INDEX_HEAP_SIZE` (total RAM less internal reservations) and `NV2080_CTRL_FB_INFO_INDEX_USABLE_RAM_SIZE`; FB carve quantities are reported, not fixed addresses. **[A]**
- `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/subdev/mmu/base.c:380` — the sysmem VMM is registered under the name `"gart"`. **[A]**
- Repo contract [`gmmu_ga10x.rs`](../src/nvidia/src/gpu/gmmu_ga10x.rs) lines 27-36 — `GA10X_VA_BITS=49`, `GA10X_VA_LIMIT`, `PAGE_SIZE_4K`/`PAGE_SIZE_64K`/`PAGE_SIZE_2M`; line 682 `MapAttr::default_vram`; line 1140 `PageTableBuilder::map_range`. **[A]**
- Repo contract [`vidmm_model.rs`](../src/nvidia/src/gpu/vidmm_model.rs) — `SegmentKind::{Vram, CpuVisibleAperture, SystemMemory}` and `SegmentConfig` consumed by `VidMmModel::init`. **[A]**

## Physical Segment Planner

**[A]** `SegmentAllocator` is an address-ordered tile allocator over one physical segment: tiles always cover `[base, base+size)` contiguously in ascending order, allocation splits a free tile into prefix/allocation/suffix pieces, and freeing coalesces with free neighbors on both sides. Alignment classes are 4 KiB, 64 KiB, and 2 MiB (mirroring `gmmu_ga10x::PageSize`); allocations record pinned/evictable flags, `try_evict` refuses pinned tiles, and accounting (`free_bytes`, `largest_free_bytes`, `fragmentation_permille`, `snapshot_regions`) derives from the tile list. Fail-closed errors cover `InvalidSize`, `InvalidAlignment`, `InvalidFlags`, `NoSpace`, `TableFull`, `DoubleFree` (previously issued ID), `UnknownAllocation`, `UnknownReservation`, and `Pinned`. **[A]**

**[A]** `SegmentAllocator::reserve(base, size)` carves a fixed, non-allocatable tile out of free space; the range must be 4 KiB aligned, lie inside the segment, and overlap neither a live allocation nor another reservation. Reservations are bounded by the fixed `MAX_SEGMENT_RESERVATIONS` table and share the `MAX_SEGMENT_REGIONS` tile capacity; `alloc` skips reserved tiles, `release_reservation` restores and coalesces them, and `reservation_count` / `reserved_bytes` expose the exclusion. Every reject path (size, alignment, bounds, overflow, overlap, unknown/stale release, table capacity) is checked before mutation, so a failed call leaves the tile chain and both tables byte-identical. **[A]**

**[A]** `PhysicalMemory::new(vram_base, vram_size, bar1_size, gart_base, gart_size)` derives the visible segment as `min(bar1_size, vram_size)` at `vram_base`, the invisible segment as the remaining VRAM, and the GART segment at `gart_base`. With ReBAR sizing (`bar1_size == vram_size`) the visible segment spans the full VRAM; a 256 MiB-class BAR leaves the remainder invisible. Segment sizes are caller inputs: no artificial VRAM, BAR, or VA cap is encoded anywhere in the planner. **[A]**

**[A]** `PhysicalMemory::reserve(reason, base, size)` locates the segment that fully contains the range (visible, invisible, then GART) and reserves it; a range crossing a segment boundary is `OutOfRange`, so the caller splits it. `ReserveKind` is an audit tag only — the core never derives a base or size from it. `Wpr` and `Vga` ranges are reported by the open sources cited above, but their base/size still come from the caller; `InstVram`, `DisplayCarve`, `Gfw`, and `Other` are caller-supplied because those sources expose no fixed FB address (the `0x02000000` instance-memory offset is caller evidence, not a core constant). `PhysicalMemory::free(handle)` wraps segment free for the allocation undo path. **[A]**

**[A]** `apply_reserve_set(planner, &[(ReserveKind, base, size)])` applies a caller set atomically: at most `MAX_RESERVE_SET_ENTRIES` (4) entries, at most `MAX_RESERVE_SET_HANDLES` (8) handles, with each entry split once at the visible-segment end when the whole range is `OutOfRange` and the boundary is strictly inside. Duplicate/overlapping specs and zero/overflow/misaligned/out-of-range/live-allocation-or-reservation overlaps fail closed; every check that can be done before mutation is done first. Any remaining failure releases every taken handle in reverse and rewinds the touched segments' reservation-id counters, so the planner is byte-identical to its entry state. The returned `ReserveSet` is `Copy`, fixed-capacity, allocation-free, and caller-owned (no `Drop`); the cited set lives for the planner lifetime, while a slot's caller set is released on alloc/bind failure or undo with `release_reserve_set` (reverse order, best-effort all, first error). **[A]**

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
- Reservation addresses and sizes (`INST_VRAM` `0x02000000`, display carve, VGA/WPR/GFW placement) are caller-supplied; the open sources cited above report sizes or metadata fields, not a fixed FB layout for every board/BIOS. The core encodes no such constant. UNVERIFIED as a per-platform layout.
- The fixed `MAX_SEGMENT_RESERVATIONS=8` reservation-table bound is a model storage limit, not a hardware limit.
- The fixed `MAX_RESERVE_SET_ENTRIES=4` / `MAX_RESERVE_SET_HANDLES=8` reserve-set bounds are model storage limits; a caller needing more split entries must chunk the set.
- Allocator placement policy (address-ordered first-fit) is a model choice; stock RM/VidMm placement and eviction ordering are UNVERIFIED here.
- Live GSP-RM execution on Windows WDDM (`[VM]`/`[H]`) remains UNVERIFIED.

## Verification (`[V]`)

**[V]** Host unit tests in [`vram_vaspace_model/tests.rs`](../src/nvidia/src/gpu/vram_vaspace_model/tests.rs) cover: ReBAR full-VRAM visible spans with allocations past 256 MiB, small-BAR visible/invisible splitting with oversized-visible `NoSpace`, alignment splitting at 64 KiB and 2 MiB with tile-coverage invariants after every sequence, neighbor coalescing down to a single tile, double-free vs unknown-allocation errors, pinned eviction refusal, invalid flags/size/alignment, `TableFull` while free bytes remain, fragmentation-permille arithmetic, VA guard/alignment/overlap/bounds rejection in big-page mode, 4 KiB first-fit hole reuse, `vidmm_model` segment-config translation, an end-to-end `plan_map_into_gmmu` map plus overlap-on-remap through the real `gmmu_ga10x` builder, byte-identical deterministic handle sequences, reservation skip/release restoration, segment auto-selection per `ReserveKind`, cross-boundary refusal, the `PhysicalMemory::free` undo wrapper, every reserve/release reject path with byte-identical state, tile- and reservation-table capacity failure, stale-release refusal, and a 2,000-operation deterministic reserve/alloc/free/release property test that never hands out a reserved byte and re-checks exact accounting and the tile chain after every operation, plus atomic reserve sets: straddle split, duplicate/overlap/zero/alignment/overflow/out-of-range/live-overlap rejection before mutation, rollback at every failure point byte-identical (including reservation-id counters), 600-operation random apply/release property, and release restoration to the entry accounting. **[V]**
