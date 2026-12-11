# PCIe / IOMMU / MDL Scatter-Gather DMA Translation & Page Coalescing Model

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document describes [`dma_sg_iommu_model.rs`](../src/nvidia/src/gpu/dma_sg_iommu_model.rs) (with [`dma_sg_iommu_model/tests.rs`](../src/nvidia/src/gpu/dma_sg_iommu_model/tests.rs)), the pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free model that validates MDL-derived scatter-gather extents, merges adjacent 4 KiB pages into `64 KiB`/`2 MiB` spans, and maps them through `gmmu_ga10x::PageTableBuilder`, all without touching hardware: every GMMU entry write is recorded as plain data. **[A]**

## Open Reference Provenance (`file:line`)

**[A]** Every rule, constant, and seam in `dma_sg_iommu_model.rs` is derived from read-only open-source files and existing clean-room repo modules:

- `open-gpu-kernel-modules/kernel-open/nvidia/nv-dma.c:327-354` — `nv_load_dma_map_scatterlist` walks the SG list per `PAGE_SIZE` (`sg_addr`/`sg_off`/`sg_len`), tolerating OS-merged scatterlist entries; this is the provenance for validating extents but coalescing by physical adjacency. **[A]**
- `open-gpu-kernel-modules/kernel-open/nvidia/nv-pci.c:1181-1184` — default 32-bit PCI DMA mask (`dma_mask = 0xffffffff`) and `dma_set_max_seg_size(U32_MAX)`, the provenance for `DEFAULT_PCI_DMA_BITS` and `MAX_SEG_BYTES`. **[A]**
- `open-gpu-kernel-modules` + `linux-nouveau` MDL vocabulary: MDL-derived scatter-gather lists are page-granular (whole 4 KiB pages), the provenance for requiring 4 KiB-aligned bases and page-multiple lengths. **[A]**
- Repo contracts: `gmmu_ga10x.rs` (`PageSize::{K4,K64,M2}` per `uvm_ampere_mmu.c:30-31,52`; `GA10X_VA_BITS = 49` per `uvm_ampere_mmu.c:27-31`; sysmem PTE PA field 46 bits `(53:8)` and vidmem `PA[36:12]` per `tu102/dev_mmu.h:605-609`), `vram_vaspace_model.rs` (physical segment vocabulary), `chip_arch.rs` (`ArchFamily`), `submit_model.rs` (`GP_ENTRY_VA_LIMIT = 1 << 40`, the `GPU_VA_WINDOW` provenance). **[A]**

## Model Components

- **Validation (`[A]`):** `ScatterGatherList::push` enforces page alignment and page-multiple nonzero lengths (`Misaligned`/`ZeroLength`), checked `base + len` overflow (`AddressOverflow`), the OS segment cap (`InvalidArgument`), the GPU-physical limit (`ExceedsDmaMask`, hard fail), and the OS DMA mask (`NeedsBounceBuffer` when the range is GPU-addressable but OS-unreachable, i.e. IOMMU/bounce remappable). All storage is fixed (`MAX_SG_EXTENTS = 64`, `TableFull` fail-closed). **[A]**
- **Coalescing (`[A]`):** `coalesce_sg_runs` merges physically adjacent pages across extent boundaries, then splits each run greedily — `4 KiB` head to `64 KiB` alignment, `64 KiB` spans to `2 MiB` alignment, `2 MiB` spans, remaining `64 KiB` spans, `4 KiB` tail — for exact coverage with no over-allocation. Every loop iteration emits a span, so runtime is bounded by the caller's output capacity (`CapacityExceeded` fail-closed). **[A]**
- **GMMU seam (`[A]`):** `sysmem_attr` builds coherent (`SystemCoherent`) / uncached (`SystemNonCoherent`) sysmem attributes per page size (`gmmu_ga10x.rs` ships only `default_vram`); `map_sg_into_gmmu` aligns `va_base` to the largest span, bounds the window to `GPU_VA_WINDOW`, and maps span-by-span through `map_range` (dry-run atomicity preserved: `Overlap` vs `GmmuMapFailed` surfaced distinctly); `lookup_sg_va` translates a mapped VA back to `(phys, remaining)` via `PageTableBuilder::lookup`; `unmap_sg_spans` tears the mapping down. **[A]**

## Verification (`[V]`)

**[V]** Host unit tests in [`dma_sg_iommu_model/tests.rs`](../src/nvidia/src/gpu/dma_sg_iommu_model/tests.rs) check alignment/length/overflow/capacity rejection, `ExceedsDmaMask` vs `NeedsBounceBuffer` routing, table-full fail-closed, mask edge coverage, 4K->64K/2M coalescing reduction with exact-coverage proofs, head-split and gap handling, span-capacity exhaustion, a full `PageTableBuilder` map/walk/lookup/unmap round-trip, bad-VA/overlap/unmap-mismatch rejection, and byte-identical determinism across two schedulers and two arenas. **[V]**

## UNVERIFIED Items

- Exact IOMMU hardware passthrough/ATS bit behavior and per-BIOS DMA remapping caps are UNVERIFIED; `NeedsBounceBuffer` only reports that a bounce/IREMAP decision is needed.
- Per-arch physical width choices outside the verified sysmem/vidmem PTE fields (the non-Ampere/Ada `40`-bit fallback in `max_phys_bits_for_arch_aperture`) are UNVERIFIED modeling assumptions.
- `GPU_VA_WINDOW` (`1 << 40`, `GP_ENTRY_VA_LIMIT`) bounds the legacy submission VA window, not the full 49-bit GMMU VA space; mappings above it are rejected conservatively and this policy is UNVERIFIED against stock behavior.
- Live DMA mapping, IOMMU page-table programming, and real hardware execution remain UNVERIFIED on VM/physical hardware (`[VM]`/`[H]`).
