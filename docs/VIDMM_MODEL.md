# GA10x GMMU v2 & WDDM VidMm Paging Model

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document describes [`gmmu_ga10x.rs`](../src/nvidia/src/gpu/gmmu_ga10x.rs) (with [`gmmu_ga10x/tests.rs`](../src/nvidia/src/gpu/gmmu_ga10x/tests.rs)) and [`vidmm_model.rs`](../src/nvidia/src/gpu/vidmm_model.rs) (with [`vidmm_model/tests.rs`](../src/nvidia/src/gpu/vidmm_model/tests.rs)). Both modules are `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free, and emit zero MMIO or WDK calls; `kernel-wddm` retains all WDK pointers, locks, and hardware writes. **[A]**

## Open Reference Provenance (`file:line`)

**[A]** Every hardware bitfield, VA hierarchy constant, TLB invalidation register/method, and copy-engine method offset in this model is derived from the read-only open reference trees outside this repository:

- `open-gpu-kernel-modules/kernel-open/nvidia-uvm/hwref/turing/tu102/dev_mmu.h:534-560` — `NV_MMU_VER2_PDE`: `IS_PTE`/`IS_PDE` (`0:0`), `APERTURE` (`2:1`, `0=INVALID`, `1=VIDEO_MEMORY`, `2=SYSTEM_COHERENT_MEMORY`, `3=SYSTEM_NON_COHERENT_MEMORY`), `VOL` (`3:3`), `NO_ATS` (`5:5`), `ADDRESS_SYS` (`53:8`), `ADDRESS_VID` (`32:8`), `ADDRESS_SHIFT` (`0xc`, 4 KiB). **[A]**
- `open-gpu-kernel-modules/kernel-open/nvidia-uvm/hwref/turing/tu102/dev_mmu.h:561-600` — `NV_MMU_VER2_DUAL_PDE`: `IS_PTE` (`0:0`), `APERTURE_BIG` (`2:1`), `VOL_BIG` (`3:3`), `NO_ATS` (`5:5`), `ADDRESS_BIG_SYS` (`53:4`), `ADDRESS_BIG_VID` (`32:4`), `ADDRESS_BIG_SHIFT` (`8`, 256 B alignment), `APERTURE_SMALL` (`66:65`), `VOL_SMALL` (`67:67`), `ADDRESS_SMALL_SYS` (`117:72`), `ADDRESS_SMALL_VID` (`96:72`), `ADDRESS_SHIFT` (`0xc`), `__SIZE` (`16`). **[A]**
- `open-gpu-kernel-modules/kernel-open/nvidia-uvm/hwref/turing/tu102/dev_mmu.h:601-639` — `NV_MMU_VER2_PTE`: `VALID` (`0:0`), `APERTURE` (`2:1`, `0=VIDEO`, `1=PEER`, `2=SYS_COH`, `3=SYS_NCOH`), `VOL` (`3:3`), `ENCRYPTED` (`4:4`), `PRIVILEGE` (`5:5`), `READ_ONLY` (`6:6`), `ATOMIC_DISABLE` (`7:7`), `ADDRESS_SYS` (`53:8`), `ADDRESS_VID` (`32:8`), `ADDRESS_VID_PEER` (`35:33`), `COMPTAGLINE` (`55:36`, 20 bits), `KIND` (`63:56`), `ADDRESS_SHIFT` (`0xc`), `__SIZE` (`8`). **[A]**
- `open-gpu-kernel-modules/src/common/inc/swref/published/turing/tu102/dev_mmu.h:97-118` and `open-gpu-kernel-modules/src/common/inc/swref/published/ampere/ga100/dev_mmu.h:96-98` — `NV_MMU_PTE_KIND_*` (`PITCH=0x00`, `Z16=0x01`, `S8=0x02`, `S8Z24=0x03`, `ZF32_X24S8=0x04`, `Z24S8=0x05`, `GENERIC_MEMORY=0x06`, `INVALID=0x07`, `GENERIC_MEMORY_COMPRESSIBLE=0x08`, `GENERIC_MEMORY_COMPRESSIBLE_DISABLE_PLC=0x09`, `SMSKED_MESSAGE=0x0F`). **[A]**
- `open-gpu-kernel-modules/kernel-open/nvidia-uvm/uvm_ampere_mmu.c:24-53` and `uvm_turing_mmu.c:36-350` — Ampere 5-level MMU v2 49-bit VA hierarchy (`PDE3` `[48:47]`, `PDE2` `[46:38]`, `PDE1` `[37:29]`, `PDE0` `[28:21]` dual 16 B or 2 MiB PTE, `PTE_64K` `[20:16]` 256 B / `PTE_4K` `[20:12]` 4 KiB) plus unmapped (`VALID=0, VOL=0, PRIV=1`) and sparse (`VALID=0, VOL=1`) PTE conventions. **[A]**
- `open-gpu-kernel-modules/kernel-open/nvidia-uvm/clc46f.h:119-181` and `uvm_turing_host.c:241-401` — Host channel TLB invalidation methods `NVC46F_MEM_OP_A..D` (`0x28`, `0x2c`, `0x30`, `0x34`), `MMU_TLB_INVALIDATE` (`0x09`), `MMU_TLB_INVALIDATE_TARGETED` (`0x0a`), `log2_invalidation_size`, `PAGE_TABLE_LEVEL_*`, `PDB_APERTURE_*`, `SYSMEMBAR`, and `ACK_TYPE_GLOBALLY`. **[A]**
- `open-gpu-kernel-modules/src/common/inc/swref/published/maxwell/gm107/dev_fb.h:29-47` and `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/subdev/mmu/vmmgp100.c:564-570` — Legacy PRI BAR0 MMU invalidation registers `0x0010_0cb8`, `0x0010_0cec`, `0x0010_0cbc`. **[A]**
- `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/subdev/mmu/vmmtu102.c:26-51` — Turing/Ampere VF VREG BAR0 TLB flush registers `0x00b8_30a0`, `0x00b8_30a4`, `0x00b8_30b0`. **[A]**
- `open-gpu-kernel-modules/kernel-open/nvidia-uvm/clc6b5.h:33-206` — `AMPERE_DMA_COPY_A` (`0x0000_C6B5`) copy-engine methods (`SET_SRC_PHYS_MODE` `0x260`, `SET_DST_PHYS_MODE` `0x264`, `LAUNCH_DMA` `0x300`, `OFFSET_IN_*` `0x400..0x404`, `OFFSET_OUT_*` `0x408..0x40c`, `PITCH_IN/OUT` `0x410..0x414`, `LINE_LENGTH_IN/COUNT` `0x418..0x41c`, `SET_REMAP_CONST_A` `0x700`, `SET_REMAP_COMPONENTS` `0x708`). **[A]**

## GA10x GMMU v2 Module (`gmmu_ga10x.rs`)

**[A]** `gmmu_ga10x.rs` implements lossless encoders/decoders for `PteV2`, `SinglePdeV2`, `DualPdeV2`, and `Pde0Entry` (`Dual` or `Huge2MPte`), 49-bit `va_indices_ga10x`, a bounded `PageTableBuilder` over a caller-provided `&mut [u64]` arena (4 KiB alignment for `PDE3`/`PDE2`/`PDE1`/`PDE0`/`PTE_4K`, 256 B sub-allocated slabs for `PTE_64K`), `map_range` / `unmap_range` returning ordered `EntryWrite { offset, value }` pairs, `walk()` / `lookup()` across all 5 levels, and `TlbInvalidateRequest` generating `to_host_methods()`, `to_pri_writes()`, and `to_vf_vreg_writes()` descriptors. **[A]**

- Overlap checks cover `4K<->4K`, `4K<->64K` (dual-PDE0 sub-ranges), `64K<->64K`, `2M<->PDE0`, and `4K/64K<->2M` before any arena mutation. **[A]**
- `ArenaExhausted`, `WriteBufferTooSmall`, `Overlap`, and alignment/range errors are atomic: partial page-table edits are never committed on failure. **[A]**

## Maxwell GMMU v1 Module (`gmmu_v1_model.rs`)

**[A]** `gmmu_v1_model.rs` implements the Maxwell (`GM10x`/`GM200`) MMU-v1 dual page-table format from first principles: `V1Pte` (valid/priv/ro/enc + `ADDRESS_SYS (31:4)` / `ADDRESS_VID (28:4)` + vol/aperture/lock/kind/comptag/read-write-disable in word 1) and `V1DualPde` (big/small halves with independent apertures and `VOL_SMALL`/`VOL_BIG` in word 1) encoded/decoded per `gm107/dev_mmu.h:26-96`, with a bounded `Gm107PageTableBuilder` over a caller-provided arena (8 KiB PGD root for the 13 index bits, lazily allocated 256 KiB SPTs for 4 KiB pages and 8 KiB LPTs for 64 KiB pages, 40-bit VA split `13+15+12` per `vmmgf100.c:153-157`), `map_range` / `unmap_range` / `walk` / `lookup` with dry-run atomicity and ordered `EntryWrite` recording. **[A]**

- v1 aperture enums differ from v2 by construction (PTE word-1 `0=vid,1=peer,2=syscoh,3=sysnoncoh`, PDE `0=invalid,1=vid,2=syscoh,3=sysnoncoh`); the builder rejects oversized physical addresses (sys 28-bit, vid 25-bit PFN) fail-closed. **[A]**

## WDDM VidMm Model (`vidmm_model.rs`)

**[A]** `vidmm_model.rs` extracts WDDM segment management and `DxgkDdiBuildPagingBuffer` translation into heap-free pure state over fixed arrays (`MAX_SEGMENTS = 3`, `MAX_FREE_BLOCKS = 32`, `MAX_ALLOCATIONS = 32`, `MAX_PAGING_STEPS = 24`):

- **Segments:** `Vram`, `CpuVisibleAperture`, and `SystemMemory` with caller-supplied base PA, byte size, and page size (matching [`wddm_state.rs`](../src/nvidia/src/wddm_state.rs) and [`rmapi/mod.rs`](../src/nvidia/src/rmapi/mod.rs) segment topology without duplicating `telemetry.rs` usage accounting). **[A]**
- **Deterministic Allocator:** sorted free-extent list using first-fit placement, alignment prefix/suffix splitting, 2-way/3-way coalescing on free, and structural fragmentation counters (`total_free_bytes`, `largest_free_block_bytes`, `free_block_count`, `external_fragmentation_permille`). **[A]**
- **Eviction:** deterministic LRU selection (`(last_used_tick, offset, alloc_id)`) among `!pinned && evictable` allocations, non-mutating feasibility simulation prior to eviction, `CopyEngineDma` + `EvictAllocation` steps to `SystemMemory`, and fail-closed `OutOfMemoryPinned` when all candidates are pinned (unless `allow_system_fallback` is set). **[A]**
- **Paging Translation:** `PagingOpRequest` models WDDM `DXGK_OPERATION_*` names (`Transfer`, `Fill`, `DiscardContent`, `ReadPhysical`, `WritePhysical`, `MapApertureSegment`, `UnmapApertureSegment`, `SpecifyTarget`, `UpdatePageTable`, `FlushTlb`, `TransferVirtual`, `FillVirtual`) as plain Rust enums, translating them into deterministic `PagingPlan` sequences (`encode_plan` canonical LE encoder) and copy-engine method streams. **[A]**
- **Engine-Class Neutrality (`[A]`):** the emitted `CopyEngineDma` method offsets are verified identical across Maxwell (`clb0b5.h`), Pascal (`clc0b5.h`), Volta (`clc3b5.h`), Turing (`clc5b5.h`), and Ampere (`clc6b5.h`); engine-class binding happens downstream in `engine_push_model` (`engine_classes_for_arch`), so `PagingPlan`s transfer unchanged across those generations. **[A]**

## Verification (`[V]`)

**[V]** Offline host unit tests in [`gmmu_ga10x/tests.rs`](../src/nvidia/src/gpu/gmmu_ga10x/tests.rs), [`gmmu_v1_model/tests.rs`](../src/nvidia/src/gpu/gmmu_v1_model/tests.rs), and [`vidmm_model/tests.rs`](../src/nvidia/src/gpu/vidmm_model/tests.rs) check hand-computed PTE/PDE bit round-trips (v2 and v1, including the v1 dual-PDE `VOL_SMALL`/`VOL_BIG` packing), 5-level `walk()` for 4K/64K/2M pages and 2-level v1 `walk()` for 4K/64K pages, unmap, atomic overlap/arena exhaustion/buffer-small errors, TLB invalidation descriptors, allocator split/coalesce/fragmentation, LRU eviction order, all-pinned OOM, paging-op translation across all modeled kinds, copy-engine method emission, determinism via `encode_plan`, and bad-argument/truncation rejections. **[V]**

## UNVERIFIED Items

- Numeric WDK `DXGK_OPERATION_*` enum discriminants outside the four (`8`, `9`, `11`, `12`) already observed/recorded in [`dxgk.rs`](../kernel-wddm/src/dxgk.rs) are UNVERIFIED and intentionally excluded from `vidmm_model.rs`.
- Numeric WDK `NTSTATUS` mappings and `D3DKMDT` / `DXGK_PTE` driver-protection flag semantics beyond [`dxgk.rs`](../kernel-wddm/src/dxgk.rs) are UNVERIFIED and excluded from the pure model.
- Upper bits `56:37` of VRAM `PteV2` addresses when overloaded into `NV_MMU_VER2_PTE_COMPTAGLINE` (`55:36`, per `uvm_turing_mmu.c:300-304`) are UNVERIFIED on live GA10x hardware here; `encode_pte_v2` keeps `ADDRESS_VID` (`32:8`, `< 128 GiB`) and `COMPTAGLINE` (`55:36`) strictly separate for unambiguous round-trips.
- Bit-level behavior of `NV_VF_MMU_INVALIDATE_TRIGGER` (`0x00b8_30b0`) flags `sysmembar` (`bit 6`) and `ack_globally` (`bit 7`) on GA10x (taken from [`hw_exec.rs`](../kernel-wddm/src/hw_exec.rs) GB202 sequence vs `vmmtu102.c:32-43`) is UNVERIFIED on live GA10x hardware (`[VM]`/`[H]`).
- `AMPERE_DMA_COPY_A` (`0xC6B5`) hardware execution and WDDM `DxgkDdiBuildPagingBuffer` live KMD integration remain UNVERIFIED on VM/physical silicon until wired into `kernel-wddm`.
