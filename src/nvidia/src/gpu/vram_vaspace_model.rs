//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` GPU physical memory
//! segment planner (VRAM-visible BAR1 aperture, VRAM-invisible
//! remainder, system-memory GART) and GPU VA-space range allocator,
//! with seams into `vidmm_model` segment configs and the
//! `gmmu_ga10x` page-table builder.
//!
//! Zero WDK pointers, zero MMIO/I/O, zero heap, zero unchecked indexing.
//! Zero artificial VRAM/BAR/VA caps: segment sizes come from the
//! caller (e.g. a ReBAR `bar1_size == vram_size` makes the visible
//! segment span the full VRAM).
//!
//! Clean-room provenance (open sources only):
//! - `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/class/cl00de.h:80-88`
//!   (`RUSD_BAR1_MEMORY_INFO`: `bar1Size`, `bar1AvailSize` — BAR1 aperture
//!   sizing is a reported/aperture quantity, not a fixed cap)
//! - `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/ctrl/ctrl2080/ctrl2080fb.h:364`
//!   (`NV2080_CTRL_FB_INFO_INDEX_ALLOW_PAGE_RETIREMENT`)
//! - `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/subdev/mmu/base.c:380`
//!   (sysmem/GART VMM named `"gart"`)
//! - Repo contracts: `vidmm_model.rs` (`SegmentKind` Vram /
//!   CpuVisibleAperture / SystemMemory and `SegmentConfig`),
//!   `gmmu_ga10x.rs` (`PAGE_SIZE_4K/64K/2M`, `PageSize`, `MapAttr`,
//!   `PageTableBuilder::map_range`, `GA10X_VA_LIMIT` at 49 VA bits)

#[cfg(test)]
mod tests;

use super::gmmu_ga10x::{
    EntryWrite, GmmuError, MapAttr, PageSize, PageTableBuilder, GA10X_VA_LIMIT, PAGE_SIZE_4K,
};
use super::vidmm_model::{SegmentConfig as VidMmSegmentConfig, SegmentKind as VidMmSegmentKind};

pub const MAX_SEGMENT_REGIONS: usize = 32;
pub const MAX_VA_RANGES: usize = 32;
/// Default low VA guard end (model default; callers may configure).
pub const DEFAULT_VA_GUARD_END: u64 = 1 << 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllocError {
    InvalidSize,
    InvalidAlignment,
    InvalidFlags,
    NoSpace,
    TableFull,
    DoubleFree,
    UnknownAllocation,
    Pinned,
    UnsupportedSegment,
    UnsupportedLayout,
    GuardViolation,
    Overlap,
    OutOfRange,
    Overflow,
    Gmmu(GmmuError),
}

impl From<GmmuError> for AllocError {
    fn from(err: GmmuError) -> Self {
        Self::Gmmu(err)
    }
}

const fn align_up(value: u64, align: u64) -> Result<u64, AllocError> {
    let mask = align - 1;
    match value.checked_add(mask) {
        Some(sum) => Ok(sum & !mask),
        None => Err(AllocError::Overflow),
    }
}

// ---------------------------------------------------------------------------
// Physical segments
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhysicalSegmentKind {
    /// BAR1 CPU-visible VRAM aperture window.
    VramVisible,
    /// VRAM not mapped into the BAR1 aperture.
    VramInvisible,
    /// System-memory GART aperture.
    SysmemGart,
}

impl PhysicalSegmentKind {
    pub const ALL: [PhysicalSegmentKind; 3] = [
        PhysicalSegmentKind::VramVisible,
        PhysicalSegmentKind::VramInvisible,
        PhysicalSegmentKind::SysmemGart,
    ];

    /// Seam into `vidmm_model::SegmentKind`.
    pub const fn to_vidmm_kind(self) -> VidMmSegmentKind {
        match self {
            Self::VramVisible => VidMmSegmentKind::CpuVisibleAperture,
            Self::VramInvisible => VidMmSegmentKind::Vram,
            Self::SysmemGart => VidMmSegmentKind::SystemMemory,
        }
    }
}

/// Alignment classes, mirroring `gmmu_ga10x::PageSize` granularities.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllocAlign {
    Page4k,
    Big64k,
    Huge2m,
}

impl AllocAlign {
    pub const fn bytes(self) -> u64 {
        match self {
            Self::Page4k => PageSize::K4.bytes(),
            Self::Big64k => PageSize::K64.bytes(),
            Self::Huge2m => PageSize::M2.bytes(),
        }
    }

    pub const fn to_page_size(self) -> PageSize {
        match self {
            Self::Page4k => PageSize::K4,
            Self::Big64k => PageSize::K64,
            Self::Huge2m => PageSize::M2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AllocationHandle {
    pub id: u32,
    pub kind: PhysicalSegmentKind,
    pub base: u64,
    pub size: u64,
    pub pinned: bool,
    pub evictable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegionInfo {
    pub base: u64,
    pub size: u64,
    pub allocated: bool,
    pub id: Option<u32>,
    pub pinned: bool,
    pub evictable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AllocMeta {
    id: u32,
    pinned: bool,
    evictable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Region {
    base: u64,
    size: u64,
    alloc: Option<AllocMeta>,
}

/// Address-ordered tile allocator over one physical segment. Tiles
/// always cover `[base, base + size)` contiguously, sorted by base;
/// allocation splits tiles, freeing coalesces with free neighbors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SegmentAllocator {
    kind: PhysicalSegmentKind,
    base: u64,
    size: u64,
    regions: [Option<Region>; MAX_SEGMENT_REGIONS],
    count: usize,
    next_id: u32,
}

impl SegmentAllocator {
    pub fn new(kind: PhysicalSegmentKind, base: u64, size: u64) -> Result<Self, AllocError> {
        if size == 0 {
            return Err(AllocError::InvalidSize);
        }
        if !base.is_multiple_of(PAGE_SIZE_4K) || !size.is_multiple_of(PAGE_SIZE_4K) {
            return Err(AllocError::InvalidAlignment);
        }
        if base.checked_add(size).is_none() {
            return Err(AllocError::Overflow);
        }
        let mut regions = [None; MAX_SEGMENT_REGIONS];
        if let Some(first) = regions.get_mut(0) {
            *first = Some(Region {
                base,
                size,
                alloc: None,
            });
        }
        Ok(Self {
            kind,
            base,
            size,
            regions,
            count: 1,
            next_id: 1,
        })
    }

    pub const fn kind(&self) -> PhysicalSegmentKind {
        self.kind
    }

    pub const fn base(&self) -> u64 {
        self.base
    }

    pub const fn size(&self) -> u64 {
        self.size
    }

    pub const fn region_count(&self) -> usize {
        self.count
    }

    fn region_at(&self, idx: usize) -> Option<Region> {
        self.regions.get(idx).copied().flatten()
    }

    fn insert_at(&mut self, idx: usize, region: Region) -> Result<(), AllocError> {
        if self.count >= MAX_SEGMENT_REGIONS {
            return Err(AllocError::TableFull);
        }
        self.regions.copy_within(idx..self.count, idx + 1);
        if let Some(slot) = self.regions.get_mut(idx) {
            *slot = Some(region);
        }
        self.count += 1;
        Ok(())
    }

    fn remove_at(&mut self, idx: usize) {
        let last = self.count - 1;
        self.regions.copy_within(idx + 1..self.count, idx);
        self.count = last;
        if let Some(slot) = self.regions.get_mut(last) {
            *slot = None;
        }
    }

    /// First-fit allocation with alignment splitting. The returned
    /// handle size is `size` rounded up to 4 KiB.
    pub fn alloc(
        &mut self,
        size: u64,
        align: AllocAlign,
        pinned: bool,
        evictable: bool,
    ) -> Result<AllocationHandle, AllocError> {
        if size == 0 {
            return Err(AllocError::InvalidSize);
        }
        if pinned && evictable {
            return Err(AllocError::InvalidFlags);
        }
        if align.bytes() > self.size {
            return Err(AllocError::InvalidAlignment);
        }
        let rounded = align_up(size, PAGE_SIZE_4K)?;
        let align_bytes = align.bytes();
        let mut idx = 0usize;
        while idx < self.count {
            let Some(region) = self.region_at(idx) else {
                idx += 1;
                continue;
            };
            if region.alloc.is_some() {
                idx += 1;
                continue;
            }
            let aligned = align_up(region.base, align_bytes)?;
            let Some(end) = aligned.checked_add(rounded) else {
                idx += 1;
                continue;
            };
            let region_end = region.base + region.size;
            if end > region_end {
                idx += 1;
                continue;
            }
            let has_prefix = aligned > region.base;
            let has_suffix = end < region_end;
            let extra = (has_prefix as usize) + (has_suffix as usize);
            if self.count + extra > MAX_SEGMENT_REGIONS {
                return Err(AllocError::TableFull);
            }
            let id = self.next_id;
            let next_id = id.checked_add(1).ok_or(AllocError::Overflow)?;
            let alloc_region = Region {
                base: aligned,
                size: rounded,
                alloc: Some(AllocMeta {
                    id,
                    pinned,
                    evictable,
                }),
            };
            let mut pieces: [Option<Region>; 3] = [None; 3];
            let mut piece_count = 0usize;
            if has_prefix {
                if let Some(slot) = pieces.get_mut(piece_count) {
                    *slot = Some(Region {
                        base: region.base,
                        size: aligned - region.base,
                        alloc: None,
                    });
                    piece_count += 1;
                }
            }
            if let Some(slot) = pieces.get_mut(piece_count) {
                *slot = Some(alloc_region);
                piece_count += 1;
            }
            if has_suffix {
                if let Some(slot) = pieces.get_mut(piece_count) {
                    *slot = Some(Region {
                        base: end,
                        size: region_end - end,
                        alloc: None,
                    });
                }
            }
            for (offset, piece) in pieces.iter().copied().flatten().enumerate() {
                if offset == 0 {
                    if let Some(slot) = self.regions.get_mut(idx) {
                        *slot = Some(piece);
                    }
                } else {
                    self.insert_at(idx + offset, piece)?;
                }
            }
            self.next_id = next_id;
            return Ok(AllocationHandle {
                id,
                kind: self.kind,
                base: aligned,
                size: rounded,
                pinned,
                evictable,
            });
        }
        Err(AllocError::NoSpace)
    }

    fn free_by_id(&mut self, id: u32, evict_only: bool) -> Result<(), AllocError> {
        let mut found = None;
        for (idx, region) in self.regions.iter().take(self.count).enumerate() {
            if let Some(Some(meta)) = region.map(|region| region.alloc) {
                if meta.id == id {
                    found = Some((idx, meta));
                    break;
                }
            }
        }
        let Some((idx, meta)) = found else {
            return Err(if id > 0 && id < self.next_id {
                AllocError::DoubleFree
            } else {
                AllocError::UnknownAllocation
            });
        };
        if evict_only && meta.pinned {
            return Err(AllocError::Pinned);
        }
        if let Some(Some(region)) = self.regions.get_mut(idx) {
            region.alloc = None;
        }
        // Coalesce with the next tile when it is free.
        if let (Some(current), Some(next)) = (self.region_at(idx), self.region_at(idx + 1)) {
            if next.alloc.is_none() {
                let merged = Region {
                    base: current.base,
                    size: current.size + next.size,
                    alloc: None,
                };
                if let Some(slot) = self.regions.get_mut(idx) {
                    *slot = Some(merged);
                }
                self.remove_at(idx + 1);
            }
        }
        // Coalesce with the previous tile when it is free.
        if idx > 0 {
            if let (Some(prev), Some(current)) = (self.region_at(idx - 1), self.region_at(idx)) {
                if prev.alloc.is_none() {
                    let merged = Region {
                        base: prev.base,
                        size: prev.size + current.size,
                        alloc: None,
                    };
                    if let Some(slot) = self.regions.get_mut(idx - 1) {
                        *slot = Some(merged);
                    }
                    self.remove_at(idx);
                }
            }
        }
        Ok(())
    }

    /// Free an allocation previously returned by [`Self::alloc`].
    pub fn free(&mut self, handle: AllocationHandle) -> Result<(), AllocError> {
        if handle.kind != self.kind {
            return Err(AllocError::UnknownAllocation);
        }
        self.free_by_id(handle.id, false)
    }

    /// Evict an allocation: identical to `free` except pinned
    /// allocations are refused with `Err(Pinned)`.
    pub fn try_evict(&mut self, handle: AllocationHandle) -> Result<(), AllocError> {
        if handle.kind != self.kind {
            return Err(AllocError::UnknownAllocation);
        }
        self.free_by_id(handle.id, true)
    }

    pub fn free_bytes(&self) -> u64 {
        self.regions
            .iter()
            .take(self.count)
            .flatten()
            .filter(|region| region.alloc.is_none())
            .fold(0u64, |total, region| total.saturating_add(region.size))
    }

    pub fn largest_free_bytes(&self) -> u64 {
        self.regions
            .iter()
            .take(self.count)
            .flatten()
            .filter(|region| region.alloc.is_none())
            .map(|region| region.size)
            .fold(0u64, u64::max)
    }

    /// External fragmentation in permille: `(free - largest) * 1000 / free`.
    pub fn fragmentation_permille(&self) -> u32 {
        let total = self.free_bytes();
        if total == 0 {
            return 0;
        }
        let largest = self.largest_free_bytes();
        match (total - largest).checked_mul(1000) {
            Some(scaled) => (scaled / total) as u32,
            None => 1000,
        }
    }

    /// Copy the address-ordered tile list into `out`; returns tiles written.
    pub fn snapshot_regions(&self, out: &mut [RegionInfo]) -> usize {
        let mut written = 0usize;
        for (info, region) in out
            .iter_mut()
            .zip(self.regions.iter().take(self.count).flatten())
        {
            *info = RegionInfo {
                base: region.base,
                size: region.size,
                allocated: region.alloc.is_some(),
                id: region.alloc.map(|meta| meta.id),
                pinned: region.alloc.is_some_and(|meta| meta.pinned),
                evictable: region.alloc.is_some_and(|meta| meta.evictable),
            };
            written += 1;
        }
        written
    }
}

// ---------------------------------------------------------------------------
// Physical memory planner (BAR1 visible window + invisible rest + GART)
// ---------------------------------------------------------------------------
/// Visible/invisible VRAM split for a BAR1 size: visible =
/// `min(bar1_size, vram_size)`, invisible = the remainder. Pure
/// arithmetic for kernel adapters that only need the geometry (no
/// allocator state), e.g. `QueryAdapterInfo` segment reporting.
pub const fn visible_invisible_sizes(vram_size: u64, bar1_size: u64) -> (u64, u64) {
    let visible = if bar1_size < vram_size {
        bar1_size
    } else {
        vram_size
    };
    (visible, vram_size - visible)
}

/// Smallest alignment class that divides `size` exactly, preferring
/// the largest: 2 MiB when `size` is a nonzero multiple of 2 MiB,
/// else 64 KiB when a multiple of 64 KiB, else 4 KiB. Pure decision
/// helper for kernel adapters (no allocator state).
pub const fn alignment_for_size(size: u64) -> AllocAlign {
    if size != 0 && size.is_multiple_of(2 * 1024 * 1024) {
        AllocAlign::Huge2m
    } else if size != 0 && size.is_multiple_of(65536) {
        AllocAlign::Big64k
    } else {
        AllocAlign::Page4k
    }
}

/// Caller-supplied physical geometry. `bar1_size` may equal
/// `vram_size` (ReBAR): the visible segment then spans the full VRAM
/// with no artificial cap. A zero BAR1 or GART size omits that segment.
pub struct PhysicalMemory {
    visible: Option<SegmentAllocator>,
    invisible: Option<SegmentAllocator>,
    gart: Option<SegmentAllocator>,
}

impl PhysicalMemory {
    pub fn new(
        vram_base: u64,
        vram_size: u64,
        bar1_size: u64,
        gart_base: u64,
        gart_size: u64,
    ) -> Result<Self, AllocError> {
        if vram_size == 0 {
            return Err(AllocError::InvalidSize);
        }
        let visible_size = bar1_size.min(vram_size);
        let invisible_size = vram_size - visible_size;
        let visible = if visible_size > 0 {
            Some(SegmentAllocator::new(
                PhysicalSegmentKind::VramVisible,
                vram_base,
                visible_size,
            )?)
        } else {
            None
        };
        let invisible_base = vram_base
            .checked_add(visible_size)
            .ok_or(AllocError::Overflow)?;
        let invisible = if invisible_size > 0 {
            Some(SegmentAllocator::new(
                PhysicalSegmentKind::VramInvisible,
                invisible_base,
                invisible_size,
            )?)
        } else {
            None
        };
        let gart = if gart_size > 0 {
            Some(SegmentAllocator::new(
                PhysicalSegmentKind::SysmemGart,
                gart_base,
                gart_size,
            )?)
        } else {
            None
        };
        Ok(Self {
            visible,
            invisible,
            gart,
        })
    }

    pub fn segment(&self, kind: PhysicalSegmentKind) -> Option<&SegmentAllocator> {
        match kind {
            PhysicalSegmentKind::VramVisible => self.visible.as_ref(),
            PhysicalSegmentKind::VramInvisible => self.invisible.as_ref(),
            PhysicalSegmentKind::SysmemGart => self.gart.as_ref(),
        }
    }

    pub fn segment_mut(&mut self, kind: PhysicalSegmentKind) -> Option<&mut SegmentAllocator> {
        match kind {
            PhysicalSegmentKind::VramVisible => self.visible.as_mut(),
            PhysicalSegmentKind::VramInvisible => self.invisible.as_mut(),
            PhysicalSegmentKind::SysmemGart => self.gart.as_mut(),
        }
    }

    pub const fn segment_size(&self, kind: PhysicalSegmentKind) -> u64 {
        match kind {
            PhysicalSegmentKind::VramVisible => match &self.visible {
                Some(segment) => segment.size(),
                None => 0,
            },
            PhysicalSegmentKind::VramInvisible => match &self.invisible {
                Some(segment) => segment.size(),
                None => 0,
            },
            PhysicalSegmentKind::SysmemGart => match &self.gart {
                Some(segment) => segment.size(),
                None => 0,
            },
        }
    }

    pub fn alloc(
        &mut self,
        kind: PhysicalSegmentKind,
        size: u64,
        align: AllocAlign,
        pinned: bool,
        evictable: bool,
    ) -> Result<AllocationHandle, AllocError> {
        match self.segment_mut(kind) {
            Some(segment) => segment.alloc(size, align, pinned, evictable),
            None => Err(AllocError::UnsupportedSegment),
        }
    }

    /// `vidmm_model` segment config for this segment (read-only seam).
    pub fn vidmm_config(
        &self,
        kind: PhysicalSegmentKind,
        page_size_bytes: u64,
    ) -> Option<VidMmSegmentConfig> {
        self.segment(kind).map(|segment| VidMmSegmentConfig {
            kind: kind.to_vidmm_kind(),
            base_pa: segment.base(),
            size_bytes: segment.size(),
            page_size_bytes,
        })
    }
}

// ---------------------------------------------------------------------------
// GPU VA-space range allocator
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VaPageMode {
    Small4k,
    Big64k,
}

impl VaPageMode {
    pub const fn page_size(self) -> PageSize {
        match self {
            Self::Small4k => PageSize::K4,
            Self::Big64k => PageSize::K64,
        }
    }

    pub const fn granularity(self) -> u64 {
        self.page_size().bytes()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VaAllocation {
    pub id: u32,
    pub va: u64,
    pub size: u64,
    pub page_size: PageSize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct VaRange {
    id: u32,
    va: u64,
    size: u64,
}

/// Sorted fixed-table VA allocator with a reserved low guard range
/// `[0, guard_end)` (reserved PDE region) that no allocation may touch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VaAllocator {
    va_size: u64,
    guard_end: u64,
    mode: VaPageMode,
    ranges: [Option<VaRange>; MAX_VA_RANGES],
    count: usize,
    next_id: u32,
}

impl VaAllocator {
    pub fn new(va_size: u64, guard_end: u64, mode: VaPageMode) -> Result<Self, AllocError> {
        if va_size == 0 || va_size > GA10X_VA_LIMIT {
            return Err(AllocError::OutOfRange);
        }
        if guard_end > va_size {
            return Err(AllocError::OutOfRange);
        }
        if !guard_end.is_multiple_of(PAGE_SIZE_4K) {
            return Err(AllocError::InvalidAlignment);
        }
        Ok(Self {
            va_size,
            guard_end,
            mode,
            ranges: [None; MAX_VA_RANGES],
            count: 0,
            next_id: 1,
        })
    }

    fn effective_align(&self, align: AllocAlign) -> u64 {
        align.bytes().max(self.mode.granularity())
    }

    fn insert_sorted(&mut self, range: VaRange) -> Result<(), AllocError> {
        if self.count >= MAX_VA_RANGES {
            return Err(AllocError::TableFull);
        }
        let mut idx = 0usize;
        while idx < self.count {
            match self.ranges.get(idx).copied().flatten() {
                Some(existing) if existing.va < range.va => idx += 1,
                _ => break,
            }
        }
        self.ranges.copy_within(idx..self.count, idx + 1);
        if let Some(slot) = self.ranges.get_mut(idx) {
            *slot = Some(range);
        }
        self.count += 1;
        Ok(())
    }

    fn overlaps(&self, va: u64, end: u64) -> bool {
        self.ranges
            .iter()
            .take(self.count)
            .flatten()
            .any(|range| va < range.va + range.size && range.va < end)
    }

    fn check_bounds(&self, va: u64, end: u64) -> Result<(), AllocError> {
        if va < self.guard_end {
            return Err(AllocError::GuardViolation);
        }
        if end > self.va_size {
            return Err(AllocError::OutOfRange);
        }
        Ok(())
    }

    /// First-fit allocation honoring the guard range and alignment.
    pub fn alloc(&mut self, size: u64, align: AllocAlign) -> Result<VaAllocation, AllocError> {
        if size == 0 {
            return Err(AllocError::InvalidSize);
        }
        let rounded = align_up(size, self.mode.granularity())?;
        let eff_align = self.effective_align(align);
        let id = self.next_id;
        let next_id = id.checked_add(1).ok_or(AllocError::Overflow)?;
        let mut cursor = self.guard_end;
        let mut placed: Option<u64> = None;
        for range in self.ranges.iter().take(self.count).flatten() {
            let aligned = align_up(cursor, eff_align)?;
            let end = aligned.checked_add(rounded).ok_or(AllocError::Overflow)?;
            if end <= range.va {
                placed = Some(aligned);
                break;
            }
            cursor = cursor.max(range.va + range.size);
        }
        let va = match placed {
            Some(va) => va,
            None => {
                let aligned = align_up(cursor, eff_align)?;
                let end = aligned.checked_add(rounded).ok_or(AllocError::Overflow)?;
                if end > self.va_size {
                    return Err(AllocError::NoSpace);
                }
                aligned
            }
        };
        let end = va.checked_add(rounded).ok_or(AllocError::Overflow)?;
        self.check_bounds(va, end)?;
        self.insert_sorted(VaRange {
            id,
            va,
            size: rounded,
        })?;
        self.next_id = next_id;
        Ok(VaAllocation {
            id,
            va,
            size: rounded,
            page_size: self.mode.page_size(),
        })
    }

    /// Allocate at an exact VA (must satisfy alignment, guard, bounds,
    /// and non-overlap with existing ranges).
    pub fn alloc_at(
        &mut self,
        va: u64,
        size: u64,
        align: AllocAlign,
    ) -> Result<VaAllocation, AllocError> {
        if size == 0 {
            return Err(AllocError::InvalidSize);
        }
        let rounded = align_up(size, self.mode.granularity())?;
        if !va.is_multiple_of(self.effective_align(align)) {
            return Err(AllocError::InvalidAlignment);
        }
        let end = va.checked_add(rounded).ok_or(AllocError::Overflow)?;
        self.check_bounds(va, end)?;
        if self.overlaps(va, end) {
            return Err(AllocError::Overlap);
        }
        let id = self.next_id;
        let next_id = id.checked_add(1).ok_or(AllocError::Overflow)?;
        self.insert_sorted(VaRange {
            id,
            va,
            size: rounded,
        })?;
        self.next_id = next_id;
        Ok(VaAllocation {
            id,
            va,
            size: rounded,
            page_size: self.mode.page_size(),
        })
    }

    pub fn free(&mut self, id: u32) -> Result<(), AllocError> {
        let mut found = None;
        for (idx, range) in self.ranges.iter().take(self.count).enumerate() {
            if let Some(range) = range {
                if range.id == id {
                    found = Some(idx);
                    break;
                }
            }
        }
        let Some(idx) = found else {
            return Err(if id > 0 && id < self.next_id {
                AllocError::DoubleFree
            } else {
                AllocError::UnknownAllocation
            });
        };
        let last = self.count - 1;
        self.ranges.copy_within(idx + 1..self.count, idx);
        self.count = last;
        if let Some(slot) = self.ranges.get_mut(last) {
            *slot = None;
        }
        Ok(())
    }

    pub fn lookup(&self, id: u32) -> Option<VaAllocation> {
        self.ranges
            .iter()
            .take(self.count)
            .flatten()
            .find(|range| range.id == id)
            .map(|range| VaAllocation {
                id: range.id,
                va: range.va,
                size: range.size,
                page_size: self.mode.page_size(),
            })
    }

    pub const fn active_count(&self) -> usize {
        self.count
    }

    /// Seam into `gmmu_ga10x::PageTableBuilder`: map a VA allocation at
    /// `phys_base` using the allocation's page size. Reuses the
    /// existing public `map_range` API read-only.
    pub fn plan_map_into_gmmu(
        &self,
        builder: &mut PageTableBuilder<'_>,
        allocation: &VaAllocation,
        phys_base: u64,
        out_writes: &mut [EntryWrite],
    ) -> Result<usize, AllocError> {
        let attr = MapAttr::default_vram(allocation.page_size);
        let written =
            builder.map_range(allocation.va, phys_base, allocation.size, attr, out_writes)?;
        Ok(written)
    }
}

// ---------------------------------------------------------------------------
// Scanout surface placement + geometry (G5-5)
// ---------------------------------------------------------------------------

/// Display pitch granularity: nvkms asserts `(pitch & 63) == 0` and programs
/// `pitch >> 6` into `SET_PLANAR_STORAGE` for pitch-linear surfaces [A]
/// (`nvkms-evo3.c:3938-3940`).
pub const SCANOUT_PITCH_ALIGN: u64 = 64;
/// Display surface-offset granularity: `NV_SURFACE_OFFSET_ALIGNMENT_SHIFT`
/// is 10, asserted by `nvCtxDmaOffsetFromBytes` before the `>> 8`
/// conversion into the `SET_OFFSET` method word [A]
/// (`nvkms-types.h:106`, `nvkms-utils.h:182-187`).
pub const SCANOUT_OFFSET_ALIGN: u64 = 1024;
/// Bytes per pixel for 32-bit XRGB scanout (four bytes by format name).
pub const SCANOUT_BPP_XRGB32: u64 = 4;
/// `SET_OFFSET` carries `offset >> 8` in one 32-bit method word, so the byte
/// offset must be below 2^40 [A] (same bound the repo `evo_window`
/// pre-Blackwell encoder enforces).
pub const SCANOUT_MAX_OFFSET: u64 = 1 << 40;

/// Scanout memory layout selected for the window surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanoutLayout {
    /// Linear pitch surface (`pitch >> 6` in `SET_PLANAR_STORAGE`).
    Pitch,
    /// Block-linear surface (pitch field carries block units instead).
    BlockLinear,
}

/// Display generation selecting the window surface-address path: Ampere
/// (GA104, C67E) uses context-DMA + `SET_OFFSET`; Blackwell (CA7E) uses
/// 64-bit `SET_SURFACE_ADDRESS` with an aperture target [A]
/// (`nvkms-evo3.c:3734-3750`, `nvkms-evo4.c:1755-1787`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanoutArch {
    Ampere,
    Blackwell,
}

/// Layout support per generation. Ampere scanout here is pitch-only,
/// matching the repo `scanout_plan` encoder (block-linear rejected for
/// non-Blackwell); whether GA104 windows can fetch block-linear at all is
/// UNVERIFIED and fails closed.
pub const fn scanout_layout_supported(arch: ScanoutArch, layout: ScanoutLayout) -> bool {
    match (arch, layout) {
        (ScanoutArch::Ampere, ScanoutLayout::Pitch) => true,
        (ScanoutArch::Ampere, ScanoutLayout::BlockLinear) => false,
        (ScanoutArch::Blackwell, _) => true,
    }
}

/// Caller-resolved scanout geometry. Pitch and offsets follow the [A]
/// granularities above; tiling beyond the layout tag is UNVERIFIED.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanoutGeometry {
    pub width: u32,
    pub height: u32,
    pub bytes_per_pixel: u32,
    pub pitch_bytes: u32,
    pub layout: ScanoutLayout,
}

/// Minimal pitch for a row: `width * bytes_per_pixel` rounded up to the
/// 64-byte display granularity. Overflow and zero inputs fail closed.
pub fn scanout_pitch_for_width(width: u32, bytes_per_pixel: u64) -> Result<u32, AllocError> {
    if width == 0 || bytes_per_pixel == 0 {
        return Err(AllocError::InvalidSize);
    }
    let row = (width as u64)
        .checked_mul(bytes_per_pixel)
        .ok_or(AllocError::Overflow)?;
    let pitch = align_up(row, SCANOUT_PITCH_ALIGN)?;
    if pitch > u32::MAX as u64 {
        return Err(AllocError::Overflow);
    }
    Ok(pitch as u32)
}

/// Framebuffer bytes for a geometry: `pitch * height`, overflow-checked.
pub fn scanout_frame_bytes(geometry: ScanoutGeometry) -> Result<u64, AllocError> {
    if geometry.width == 0 || geometry.height == 0 || geometry.pitch_bytes == 0 {
        return Err(AllocError::InvalidSize);
    }
    (geometry.pitch_bytes as u64)
        .checked_mul(geometry.height as u64)
        .ok_or(AllocError::Overflow)
}

/// Residency/placement rule for a scanout allocation: VRAM (visible or
/// invisible — the display engine is a framebuffer client either way; the
/// BAR1 aperture is a CPU window, not a display fetch requirement), pinned
/// and non-evictable for the whole scanout interval, base 1024-byte
/// aligned for the ISO offset method. GART/sysmem scanout is rejected:
/// its aperture/coherency path on WDDM is UNVERIFIED.
pub fn validate_scanout_placement(handle: &AllocationHandle) -> Result<(), AllocError> {
    match handle.kind {
        PhysicalSegmentKind::VramVisible | PhysicalSegmentKind::VramInvisible => {}
        PhysicalSegmentKind::SysmemGart => return Err(AllocError::UnsupportedSegment),
    }
    if !handle.pinned || handle.evictable {
        return Err(AllocError::InvalidFlags);
    }
    if !handle.base.is_multiple_of(SCANOUT_OFFSET_ALIGN) {
        return Err(AllocError::InvalidAlignment);
    }
    Ok(())
}

/// A bound scanout allocation: placement + geometry validated once at bind
/// time, with an explicit residency bit the DDI session consults before it
/// programs any address. The ISO context-DMA handle itself is RM/KMD-owned
/// (UNVERIFIED on GSP-RM for WDDM) and stays out of this record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanoutAlloc {
    pub id: u32,
    pub kind: PhysicalSegmentKind,
    pub base: u64,
    pub size: u64,
    pub geometry: ScanoutGeometry,
    resident: bool,
}

impl ScanoutAlloc {
    /// Binds an allocation as the scanout surface for one generation.
    /// Fails closed on unsupported layout, bad placement, misaligned or
    /// undersized pitch, and frames larger than the allocation. Starts
    /// non-resident; the KMD marks it resident after VidMm pages it in.
    pub fn bind(
        arch: ScanoutArch,
        handle: &AllocationHandle,
        geometry: ScanoutGeometry,
    ) -> Result<Self, AllocError> {
        if !scanout_layout_supported(arch, geometry.layout) {
            return Err(AllocError::UnsupportedLayout);
        }
        validate_scanout_placement(handle)?;
        if geometry.width == 0
            || geometry.height == 0
            || geometry.bytes_per_pixel == 0
            || geometry.pitch_bytes == 0
        {
            return Err(AllocError::InvalidSize);
        }
        if !(geometry.pitch_bytes as u64).is_multiple_of(SCANOUT_PITCH_ALIGN) {
            return Err(AllocError::InvalidAlignment);
        }
        let min_pitch = (geometry.width as u64)
            .checked_mul(geometry.bytes_per_pixel as u64)
            .ok_or(AllocError::Overflow)?;
        if (geometry.pitch_bytes as u64) < min_pitch {
            return Err(AllocError::InvalidSize);
        }
        let need = scanout_frame_bytes(geometry)?;
        if handle.size < need {
            return Err(AllocError::InvalidSize);
        }
        Ok(Self {
            id: handle.id,
            kind: handle.kind,
            base: handle.base,
            size: handle.size,
            geometry,
            resident: false,
        })
    }

    /// VidMm residency flip: `true` once the backing pages are paged in
    /// and pinned, `false` on eviction. Only a resident allocation may
    /// back a programmed scanout address.
    pub fn set_resident(&mut self, resident: bool) {
        self.resident = resident;
    }

    pub const fn is_resident(&self) -> bool {
        self.resident
    }

    /// Programmability: bound (placement + geometry validated at `bind`)
    /// and resident. The DDI session must observe this before it programs
    /// any scanout address for the surface.
    pub const fn is_programmable(&self) -> bool {
        self.resident
    }

    /// Byte offset of this surface relative to an ISO context-DMA base.
    /// The caller (KMD/RM) owns the context-DMA object and its base; this
    /// only checks the result still satisfies the [A] offset contract
    /// (1024-byte aligned, below 2^40).
    pub fn iso_offset_from(&self, ctxdma_base: u64) -> Result<u64, AllocError> {
        let offset = self
            .base
            .checked_sub(ctxdma_base)
            .ok_or(AllocError::OutOfRange)?;
        if !offset.is_multiple_of(SCANOUT_OFFSET_ALIGN) {
            return Err(AllocError::InvalidAlignment);
        }
        if offset >= SCANOUT_MAX_OFFSET {
            return Err(AllocError::OutOfRange);
        }
        Ok(offset)
    }
}
