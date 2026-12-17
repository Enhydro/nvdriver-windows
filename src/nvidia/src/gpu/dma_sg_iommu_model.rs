//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` PCIe/IOMMU/MDL scatter-gather
//! DMA translation and contiguous page coalescing model.
//!
//! Zero MMIO/I/O, zero heap, zero unchecked indexing. Physical extents are
//! validated, merged into `4 KiB`/`64 KiB`/`2 MiB` spans, and mapped through
//! [`gmmu_ga10x::PageTableBuilder`]; all GMMU entry writes are recorded as
//! plain data ([`gmmu_ga10x::EntryWrite`]).
//!
//! Clean-room open-source / repo provenance (read-only):
//! - `open-gpu-kernel-modules/kernel-open/nvidia/nv-dma.c:327-354`
//!   (`nv_load_dma_map_scatterlist`: per-`PAGE_SIZE` `sg_addr`/`sg_off`/
//!   `sg_len` walk that tolerates OS-merged scatterlist entries)
//! - `open-gpu-kernel-modules/kernel-open/nvidia/nv-pci.c:1181-1184`
//!   (default 32-bit PCI DMA mask, `dma_set_max_seg_size(U32_MAX)`)
//! - `open-gpu-kernel-modules` + `linux-nouveau` MDL vocabulary: MDL-derived
//!   scatter-gather lists are page-granular (whole 4 KiB pages)
//! - Repo contracts: `gmmu_ga10x.rs` (`PageSize::{K4,K64,M2}` per
//!   `uvm_ampere_mmu.c:30-31,52`; `GA10X_VA_BITS = 49` per
//!   `uvm_ampere_mmu.c:27-31`; sysmem PTE PA field 46 bits `(53:8)` and
//!   vidmem `PA[36:12]` per `tu102/dev_mmu.h:605-609`),
//!   `vram_vaspace_model.rs` (physical segment vocabulary),
//!   `chip_arch.rs` (`ArchFamily`), `submit_model.rs`
//!   (`GP_ENTRY_VA_LIMIT = 1 << 40`, `clc56f.h`-derived GPU VA window)
//!
//! Anything beyond the lines cited above — per-SKU IOMMU/ATS behavior,
//! per-BIOS DMA remapping caps, per-arch physical width choices outside the
//! verified sysmem/vidmem PTE fields — is explicitly UNVERIFIED; see
//! `docs/DMA_SG_IOMMU_MODEL.md`.

#[cfg(test)]
mod tests;

pub mod adapter;

pub use adapter::{
    map_adl_into_gmmu, map_mdl_pfns_into_gmmu, AdlDescriptor, AdlPages, DmaMapParams, MdlPfnArray,
};

use super::chip_arch::ArchFamily;
use super::gmmu_ga10x::{self, EntryWrite, MapAttr, PageSize, PageTableBuilder, PteAperture};

// ---------------------------------------------------------------------------
// Constants (provenance in the header docs)
// ---------------------------------------------------------------------------

/// Maximum scatter-gather extents per list (fixed capacity, no heap).
pub const MAX_SG_EXTENTS: usize = 64;
/// Maximum coalesced spans per list (one span per extent worst case, bounded).
pub const MAX_COALESCED_SPANS: usize = 64;
/// Page granularity of MDL-derived extents (`PAGE_SIZE`, `nv-dma.c:327-354`).
pub const PAGE_4K: u64 = 4096;
/// Big-page span target (`uvm_ampere_mmu.c:31,52`).
pub const SPAN_64K: u64 = 65536;
/// Huge-page span target (`uvm_ampere_mmu.c:30,52`).
pub const SPAN_2M: u64 = 2097152;
/// Default 32-bit PCI DMA mask (`nv-pci.c:1181-1182`).
pub const DEFAULT_PCI_DMA_BITS: u32 = 32;
/// Maximum DMA segment bytes (`dma_set_max_seg_size(U32_MAX)`, `nv-pci.c:1184`).
pub const MAX_SEG_BYTES: u64 = u32::MAX as u64;
/// Verified GA10x GPU VA window (`submit_model.rs::GP_ENTRY_VA_LIMIT`).
pub const GPU_VA_WINDOW: u64 = 1u64 << 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DmaError {
    InvalidArgument,
    Misaligned,
    ZeroLength,
    AddressOverflow,
    ExceedsDmaMask,
    NeedsBounceBuffer,
    TableFull,
    CapacityExceeded,
    BufferTooSmall,
    GmmuMapFailed,
    Overlap,
    UnmapMismatch,
}

// ---------------------------------------------------------------------------
// DMA mask: OS-negotiated addressability window
// ---------------------------------------------------------------------------

/// OS-negotiated DMA addressability mask (`1..=64` significant bits).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DmaMask {
    bits: u32,
}

impl DmaMask {
    pub const fn from_bits(bits: u32) -> Result<Self, DmaError> {
        if bits == 0 || bits > 64 {
            return Err(DmaError::InvalidArgument);
        }
        Ok(Self { bits })
    }

    /// Default 32-bit PCI mask (`nv-pci.c:1181-1182`).
    pub const fn default_pci() -> Self {
        Self {
            bits: DEFAULT_PCI_DMA_BITS,
        }
    }

    pub const fn bits(self) -> u32 {
        self.bits
    }

    /// Inclusive highest addressable byte.
    pub const fn max_addr(self) -> u64 {
        if self.bits >= 64 {
            u64::MAX
        } else {
            (1u64 << self.bits) - 1
        }
    }

    /// Returns `true` iff the whole `[base, base + len)` range is addressable.
    pub const fn covers(self, base: u64, len: u64) -> bool {
        match base.checked_add(len) {
            // An empty range (`end == 0` only when base == len == 0) covers nothing
            // addressable; reject it instead of underflowing `end - 1`.
            Some(0) => false,
            Some(end) => end - 1 <= self.max_addr(),
            None => false,
        }
    }
}

/// Maximum GPU-physical address bits for `(arch, sysmem aperture)`.
///
/// Verified only for the GA10x PTE field widths carried by `gmmu_ga10x.rs`
/// (sysmem 46 bits `(53:8)`, vidmem `PA[36:12]` per `tu102/dev_mmu.h`);
/// every other family is a conservative UNVERIFIED modeling assumption.
pub const fn max_phys_bits_for_arch_aperture(family: ArchFamily, sysmem: bool) -> u32 {
    match (family, sysmem) {
        (ArchFamily::Ampere | ArchFamily::Ada, true) => 46,
        (ArchFamily::Ampere | ArchFamily::Ada, false) => 37,
        _ => 40,
    }
}

/// Inclusive highest GPU-physical byte for `(arch, aperture)`.
pub const fn max_phys_addr_for_arch_aperture(family: ArchFamily, sysmem: bool) -> u64 {
    let bits = max_phys_bits_for_arch_aperture(family, sysmem);
    (1u64 << bits) - 1
}

// ---------------------------------------------------------------------------
// Scatter-gather list over fixed storage
// ---------------------------------------------------------------------------

/// One physically contiguous, 4 KiB-aligned extent (MDL-page granular).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SgExtent {
    pub phys_base: u64,
    pub len: u64,
}

impl SgExtent {
    pub const fn new(phys_base: u64, len: u64) -> Result<Self, DmaError> {
        if len == 0 {
            return Err(DmaError::ZeroLength);
        }
        if (phys_base & (PAGE_4K - 1)) != 0 || (len & (PAGE_4K - 1)) != 0 {
            return Err(DmaError::Misaligned);
        }
        match phys_base.checked_add(len) {
            Some(_) => Ok(Self { phys_base, len }),
            None => Err(DmaError::AddressOverflow),
        }
    }

    pub const fn end_excl(self) -> u64 {
        self.phys_base + self.len
    }
}

/// Fixed-capacity scatter-gather list (`MAX_SG_EXTENTS` extents).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScatterGatherList {
    extents: [SgExtent; MAX_SG_EXTENTS],
    len: usize,
}

impl ScatterGatherList {
    pub const fn empty() -> Self {
        Self {
            extents: [SgExtent {
                phys_base: 0,
                len: PAGE_4K,
            }; MAX_SG_EXTENTS],
            len: 0,
        }
    }

    pub const fn len(self) -> usize {
        self.len
    }

    pub const fn is_empty(self) -> bool {
        self.len == 0
    }

    pub fn as_slice(&self) -> &[SgExtent] {
        self.extents.get(..self.len).unwrap_or(&[])
    }

    /// Validates alignment/length/overflow, DMA-mappability, and capacity.
    ///
    /// - `phys_base + len` overflow or non-page granularity: hard errors.
    /// - Address above the GPU-physical limit: [`DmaError::ExceedsDmaMask`].
    /// - Address above the OS `mask` but within the GPU limit:
    ///   [`DmaError::NeedsBounceBuffer`] (remappable via IOMMU/bounce).
    pub fn push(
        &mut self,
        phys_base: u64,
        len: u64,
        family: ArchFamily,
        sysmem: bool,
        mask: DmaMask,
    ) -> Result<(), DmaError> {
        if len > MAX_SEG_BYTES {
            return Err(DmaError::InvalidArgument);
        }
        let extent = SgExtent::new(phys_base, len)?;
        if extent.end_excl() - 1 > max_phys_addr_for_arch_aperture(family, sysmem) {
            return Err(DmaError::ExceedsDmaMask);
        }
        if !mask.covers(phys_base, len) {
            return Err(DmaError::NeedsBounceBuffer);
        }
        let slot = self.extents.get_mut(self.len).ok_or(DmaError::TableFull)?;
        *slot = extent;
        self.len += 1;
        Ok(())
    }

    /// Checked total byte count.
    pub fn total_bytes(&self) -> Result<u64, DmaError> {
        let mut total = 0u64;
        for e in self.as_slice().iter() {
            total = total.checked_add(e.len).ok_or(DmaError::AddressOverflow)?;
        }
        Ok(total)
    }
}

impl Default for ScatterGatherList {
    fn default() -> Self {
        Self::empty()
    }
}

// ---------------------------------------------------------------------------
// Deterministic coalescing into big/huge page spans
// ---------------------------------------------------------------------------

/// One physically contiguous span sized for a single GMMU page size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CoalescedSpan {
    pub phys_base: u64,
    pub len: u64,
    pub page_size: PageSize,
}

impl CoalescedSpan {
    pub const fn new(phys_base: u64, len: u64, page_size: PageSize) -> Self {
        Self {
            phys_base,
            len,
            page_size,
        }
    }
}

/// Merge physically adjacent 4 KiB pages into `64 KiB`/`2 MiB` aligned spans.
///
/// Deterministic greedy split: `4 KiB` head until `64 KiB` alignment, `64 KiB`
/// spans until `2 MiB` alignment, `2 MiB` spans, remaining `64 KiB` spans,
/// `4 KiB` tail. Exact coverage — never over-allocates. Fails closed with
/// [`DmaError::CapacityExceeded`] when `out` (caller storage) is exhausted;
/// every loop iteration emits a span, so runtime is bounded by `out.len()`.
pub fn coalesce_sg_runs(
    sg: &ScatterGatherList,
    out: &mut [CoalescedSpan],
) -> Result<usize, DmaError> {
    let mut emitted = 0usize;
    let mut run_base: Option<u64> = None;
    let mut run_len: u64 = 0;

    for extent in sg.as_slice().iter() {
        match run_base {
            Some(base) if base + run_len == extent.phys_base => {
                run_len = run_len
                    .checked_add(extent.len)
                    .ok_or(DmaError::AddressOverflow)?;
            }
            _ => {
                if let Some(base) = run_base {
                    emitted = split_run(base, run_len, out, emitted)?;
                }
                run_base = Some(extent.phys_base);
                run_len = extent.len;
            }
        }
    }
    if let Some(base) = run_base {
        emitted = split_run(base, run_len, out, emitted)?;
    }
    Ok(emitted)
}

fn push_span(
    out: &mut [CoalescedSpan],
    emitted: usize,
    span: CoalescedSpan,
) -> Result<usize, DmaError> {
    let slot = out.get_mut(emitted).ok_or(DmaError::CapacityExceeded)?;
    *slot = span;
    Ok(emitted + 1)
}

/// Split one physically contiguous `[base, base + len)` run (both 4 KiB
/// aligned) into minimal page-size spans with exact coverage.
fn split_run(
    mut base: u64,
    mut len: u64,
    out: &mut [CoalescedSpan],
    mut emitted: usize,
) -> Result<usize, DmaError> {
    // 4 KiB head until 64 KiB alignment (at most 15 pages).
    while len > 0 && (base & (SPAN_64K - 1)) != 0 {
        emitted = push_span(
            out,
            emitted,
            CoalescedSpan::new(base, PAGE_4K, PageSize::K4),
        )?;
        base += PAGE_4K;
        len -= PAGE_4K;
    }
    // 64 KiB spans until 2 MiB alignment (at most 31 spans).
    while len >= SPAN_64K && (base & (SPAN_2M - 1)) != 0 {
        emitted = push_span(
            out,
            emitted,
            CoalescedSpan::new(base, SPAN_64K, PageSize::K64),
        )?;
        base += SPAN_64K;
        len -= SPAN_64K;
    }
    // 2 MiB spans.
    while len >= SPAN_2M {
        emitted = push_span(
            out,
            emitted,
            CoalescedSpan::new(base, SPAN_2M, PageSize::M2),
        )?;
        base += SPAN_2M;
        len -= SPAN_2M;
    }
    // Remaining 64 KiB spans, then the 4 KiB tail.
    while len >= SPAN_64K {
        emitted = push_span(
            out,
            emitted,
            CoalescedSpan::new(base, SPAN_64K, PageSize::K64),
        )?;
        base += SPAN_64K;
        len -= SPAN_64K;
    }
    while len > 0 {
        emitted = push_span(
            out,
            emitted,
            CoalescedSpan::new(base, PAGE_4K, PageSize::K4),
        )?;
        base += PAGE_4K;
        len -= PAGE_4K;
    }
    Ok(emitted)
}

// ---------------------------------------------------------------------------
// GMMU seam: sysmem attributes, map, reverse lookup, unmap
// ---------------------------------------------------------------------------

/// Sysmem mapping attributes for one page size.
///
/// (`gmmu_ga10x.rs` ships only `MapAttr::default_vram`; coherent sysmem maps
/// to `SystemCoherent`, device-local-uncached sysmem to `SystemNonCoherent`.)
pub const fn sysmem_attr(page_size: PageSize, coherent: bool) -> MapAttr {
    MapAttr {
        aperture: if coherent {
            PteAperture::SystemCoherent
        } else {
            PteAperture::SystemNonCoherent
        },
        page_size,
        cache_volatile: false,
        encrypted: false,
        privileged: false,
        read_only: false,
        atomic_disable: true,
        comptagline: 0,
        kind: gmmu_ga10x::PTE_KIND_GENERIC_MEMORY,
    }
}

/// Summary of a [`map_sg_into_gmmu`] call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MappedSg {
    pub va_base: u64,
    pub total_bytes: u64,
    pub span_count: usize,
    pub write_count: usize,
}

/// Map coalesced SG spans into `builder` at `[va_base, ...)`.
///
/// Requires `va_base` aligned to the largest span page size (4 KiB minimum)
/// and the whole window inside `GPU_VA_WINDOW` (`1 << 40`). Records GMMU
/// entry writes into `out_writes`; atomicity follows `map_range` (dry-run
/// first, so a later span failure leaves earlier spans unmapped and returns
/// [`DmaError::GmmuMapFailed`] or [`DmaError::Overlap`]).
pub fn map_sg_into_gmmu(
    builder: &mut PageTableBuilder<'_>,
    va_base: u64,
    spans: &[CoalescedSpan],
    coherent: bool,
    out_writes: &mut [EntryWrite],
) -> Result<MappedSg, DmaError> {
    if spans.is_empty() {
        return Err(DmaError::InvalidArgument);
    }
    let mut need_align = PAGE_4K;
    let mut total: u64 = 0;
    for span in spans.iter() {
        let span_bytes = span.page_size.bytes();
        if span.len == 0 || (span.len & (span_bytes - 1)) != 0 {
            return Err(DmaError::Misaligned);
        }
        if span.page_size.bytes() > need_align {
            need_align = span.page_size.bytes();
        }
        total = total
            .checked_add(span.len)
            .ok_or(DmaError::AddressOverflow)?;
    }
    if (va_base & (need_align - 1)) != 0 {
        return Err(DmaError::Misaligned);
    }
    let va_end = va_base
        .checked_add(total)
        .ok_or(DmaError::AddressOverflow)?;
    if va_end > GPU_VA_WINDOW {
        return Err(DmaError::ExceedsDmaMask);
    }
    let mut va = va_base;
    let mut writes = 0usize;
    for span in spans.iter() {
        let attr = sysmem_attr(span.page_size, coherent);
        let out = out_writes
            .get_mut(writes..)
            .ok_or(DmaError::BufferTooSmall)?;
        match builder.map_range(va, span.phys_base, span.len, attr, out) {
            Ok(n) => writes += n,
            Err(gmmu_ga10x::GmmuError::Overlap) => return Err(DmaError::Overlap),
            Err(_) => return Err(DmaError::GmmuMapFailed),
        }
        va += span.len;
    }
    Ok(MappedSg {
        va_base,
        total_bytes: total,
        span_count: spans.len(),
        write_count: writes,
    })
}

/// Reverse lookup: translate one mapped `va` back to its physical address.
///
/// Returns `(phys_addr, bytes_remaining_in_span)`.
pub fn lookup_sg_va(builder: &PageTableBuilder<'_>, va: u64) -> Result<(u64, u64), DmaError> {
    let mapped = builder.lookup(va).map_err(|_| DmaError::GmmuMapFailed)?;
    let page = mapped.ok_or(DmaError::UnmapMismatch)?;
    let ps_bytes = page.page_size.bytes();
    let offset = va & (ps_bytes - 1);
    let phys = page
        .pte
        .address
        .checked_add(offset)
        .ok_or(DmaError::AddressOverflow)?;
    Ok((phys, ps_bytes - offset))
}

/// Unmap spans previously mapped by [`map_sg_into_gmmu`] at `va_base`.
/// Returns the number of recorded entry writes.
pub fn unmap_sg_spans(
    builder: &mut PageTableBuilder<'_>,
    va_base: u64,
    spans: &[CoalescedSpan],
    out_writes: &mut [EntryWrite],
) -> Result<usize, DmaError> {
    if spans.is_empty() {
        return Err(DmaError::InvalidArgument);
    }
    let mut va = va_base;
    let mut writes = 0usize;
    for span in spans.iter() {
        let out = out_writes
            .get_mut(writes..)
            .ok_or(DmaError::BufferTooSmall)?;
        match builder.unmap_range(va, span.len, span.page_size, out) {
            Ok(n) => writes += n,
            Err(_) => return Err(DmaError::UnmapMismatch),
        }
        va += span.len;
    }
    Ok(writes)
}
