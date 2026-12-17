//! Pure Gen-1 MDL PFN array / Gen-2 `DXGK_ADL` -> scatter-gather adapter
//! (DMA wiring spec step 3).
//!
//! The adapter accepts caller-provided page frame numbers and byte windows
//! without touching OS pointers, MDLs, IOMMU registers, or MMIO. Validation
//! and mapping are delegated to [`engine`]; public entry points return the
//! recorded GMMU writes through `out_writes`.

use super::{DmaError, DmaMask, EntryWrite, MappedSg, PageTableBuilder, PAGE_4K};
use crate::gpu::chip_arch::ArchFamily;

mod engine;

/// Shared parameters for the MDL/ADL -> GMMU mapping adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DmaMapParams {
    /// Architecture whose sysmem/vidmem GPU-physical aperture limit applies.
    pub family: ArchFamily,
    /// Select the sysmem aperture (true) or local vidmem aperture (false).
    pub sysmem: bool,
    /// OS-negotiated DMA addressability mask.
    pub mask: DmaMask,
    /// Select coherent (`SystemCoherent`) vs non-coherent sysmem PTEs.
    pub coherent: bool,
}

/// Pure view of a Gen-1 callback-provided MDL PFN array.
///
/// `pfns` holds page frame numbers starting at page zero of the described
/// buffer; `byte_offset` and `byte_count` mirror the MDL byte window. The
/// page-granular model accepts only a zero first-page offset and a 4 KiB
/// multiple length (`DmaError::Misaligned` otherwise).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MdlPfnArray<'a> {
    /// 4 KiB page frame numbers describing the buffer.
    pub pfns: &'a [u64],
    /// First-page byte offset; must be zero for page-granular mapping.
    pub byte_offset: u64,
    /// Described byte length; nonzero and a multiple of 4 KiB.
    pub byte_count: u64,
}

/// Pure view of the Gen-2 `DXGK_ADL` pages union: either the base page
/// number (`DXGK_ADL_FLAGS::Contiguous` set) or the non-contiguous page
/// number array.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdlPages<'a> {
    /// Contiguous page run starting at `base_page_number`.
    Contiguous {
        /// Base page frame number of the contiguous run.
        base_page_number: u64,
    },
    /// Non-contiguous page frame number array (`Pages` pointer form).
    NonContiguous {
        /// Exactly `AdlDescriptor::page_count` page frame numbers.
        pages: &'a [u64],
    },
}

/// Pure view of a Gen-2 `DXGK_ADL` descriptor (`PageCount`, contiguous
/// flag, and `BasePageNumber`/`Pages` union word from the public WDDM ABI).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdlDescriptor<'a> {
    /// `DXGK_ADL::PageCount` (must be nonzero).
    pub page_count: u32,
    /// `Contiguous`/`BasePageNumber`/`Pages` union interpretation.
    pub pages: AdlPages<'a>,
}

fn mdl_page_count(mdl: MdlPfnArray<'_>) -> Result<u64, DmaError> {
    if mdl.byte_count == 0 {
        return Err(DmaError::ZeroLength);
    }
    if mdl.byte_offset != 0 || (mdl.byte_count & (PAGE_4K - 1)) != 0 {
        return Err(DmaError::Misaligned);
    }
    let pages = mdl.byte_count / PAGE_4K;
    if pages > mdl.pfns.len() as u64 {
        return Err(DmaError::BufferTooSmall);
    }
    Ok(pages)
}

fn adl_page_count(adl: AdlDescriptor<'_>) -> Result<u64, DmaError> {
    if adl.page_count == 0 {
        return Err(DmaError::ZeroLength);
    }
    let pages = u64::from(adl.page_count);
    if let AdlPages::NonContiguous { pages: array } = adl.pages {
        let available = array.len() as u64;
        if available < pages {
            return Err(DmaError::BufferTooSmall);
        }
        if available > pages {
            return Err(DmaError::InvalidArgument);
        }
    }
    Ok(pages)
}

fn pfn_to_phys(pfn: u64) -> Result<u64, DmaError> {
    pfn.checked_mul(PAGE_4K).ok_or(DmaError::AddressOverflow)
}

/// Adapt a Gen-1 callback MDL PFN array into the SG model, chunking
/// page-granular extents in `<= MAX_SG_EXTENTS` batches, coalescing them
/// into 4 KiB/64 KiB/2 MiB spans, and mapping them at `[va_base, ...)`.
/// All GMMU writes are returned via `out_writes`; no MMIO is touched.
pub fn map_mdl_pfns_into_gmmu(
    mdl: MdlPfnArray<'_>,
    params: DmaMapParams,
    builder: &mut PageTableBuilder<'_>,
    va_base: u64,
    out_writes: &mut [EntryWrite],
) -> Result<MappedSg, DmaError> {
    let page_count = mdl_page_count(mdl)?;
    let mut phys_of = |index: u64| -> Result<u64, DmaError> {
        let pfn = *mdl
            .pfns
            .get(index as usize)
            .ok_or(DmaError::BufferTooSmall)?;
        pfn_to_phys(pfn)
    };
    engine::map_pages_into_gmmu(
        page_count,
        params,
        &mut phys_of,
        builder,
        va_base,
        out_writes,
    )
}

/// Adapt a Gen-2 `DXGK_ADL` descriptor (contiguous base page number or
/// non-contiguous page array) through the same SG/coalesce/map pipeline
/// as [`map_mdl_pfns_into_gmmu`].
pub fn map_adl_into_gmmu(
    adl: AdlDescriptor<'_>,
    params: DmaMapParams,
    builder: &mut PageTableBuilder<'_>,
    va_base: u64,
    out_writes: &mut [EntryWrite],
) -> Result<MappedSg, DmaError> {
    let page_count = adl_page_count(adl)?;
    let pages = adl.pages;
    let mut phys_of = move |index: u64| -> Result<u64, DmaError> {
        let pfn = match pages {
            AdlPages::Contiguous { base_page_number } => base_page_number
                .checked_add(index)
                .ok_or(DmaError::AddressOverflow)?,
            AdlPages::NonContiguous { pages: array } => {
                *array.get(index as usize).ok_or(DmaError::BufferTooSmall)?
            }
        };
        pfn_to_phys(pfn)
    };
    engine::map_pages_into_gmmu(
        page_count,
        params,
        &mut phys_of,
        builder,
        va_base,
        out_writes,
    )
}
