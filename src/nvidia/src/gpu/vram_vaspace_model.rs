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
/// Fixed-capacity table of caller-declared physical reservations per
/// segment. Reservation tiles share `MAX_SEGMENT_REGIONS` with
/// allocations; this table bounds how many reservations exist at once.
pub const MAX_SEGMENT_RESERVATIONS: usize = 8;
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
    UnknownReservation,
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

/// A tile is allocatable only when neither an allocation nor a fixed
/// reservation owns it.
const fn is_free(region: Region) -> bool {
    region.alloc.is_none() && region.reserved.is_none()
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

/// Caller-declared class of a fixed physical reservation. The core never
/// turns these tags into bases or sizes: [`PhysicalMemory::reserve`] always
/// takes explicit caller values, so no platform constant is guessed here.
/// The citations identify where the corresponding range is reported or
/// sized in open sources; "caller-supplied" means the open source has no
/// fixed FB range to encode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReserveKind {
    /// GSP-RM WPR2 carveout. Open sources report `wprCarveoutOffset` /
    /// `wprCarveoutSize` in the ACR boot parameters
    /// (`open-gpu-kernel-modules/src/nvidia/arch/nvalloc/common/inc/gsp/gspifpub.h:77-79`)
    /// and place the carveout `GSP_CARVEOUT_SIZE` bytes from the end of FB
    /// (`.../gsp/gsp_fw_wpr_meta.h:58`). Caller-supplied; no constant in core.
    Wpr,
    /// Legacy VGA workspace at the end of FB: `VGA_WORKSPACE_SIZE` is
    /// 128 KiB
    /// (`open-gpu-kernel-modules/src/nvidia/generated/g_mem_mgr_nvoc.h:149`),
    /// reported as `vgaWorkspaceOffset`/`vgaWorkspaceSize`
    /// (`.../gsp/gsp_fw_wpr_meta_v1.h:84-85`) and laid out as
    /// `FRTS | PMU | VGA workspace || END`
    /// (`.../src/kernel/gpu/fsp/arch/hopper/kern_fsp_gh100.c:1458-1461`).
    /// Caller-supplied; no constant in core.
    Vga,
    /// GFW boot region. Open sources expose boot progress/status
    /// (`.../src/kernel/gpu/arch/turing/kern_gpu_tu102.c:394-453`) but no
    /// fixed FB range, so base/size are caller-supplied.
    Gfw,
    /// Display instance-memory VRAM carve. Open sources expose the
    /// allocation base/size
    /// (`.../generated/g_disp_inst_mem_nvoc.h:129-133`) and its setter
    /// (`:219-225`), not a fixed FB offset; the `0x02000000` address used
    /// by the caller is evidence, not a core constant. Caller-supplied.
    InstVram,
    /// Display-engine carve. FB usable/heap quantities are reported
    /// (`NV2080_CTRL_FB_INFO_INDEX_HEAP_SIZE`,
    /// `.../common/sdk/nvidia/inc/ctrl/ctrl2080/ctrl2080fb.h:90-94`;
    /// `NV2080_CTRL_FB_INFO_INDEX_USABLE_RAM_SIZE`, `:256-261`), but no
    /// fixed carve address is. Caller-supplied.
    DisplayCarve,
    /// Any other platform-reported reserved range. Caller-supplied.
    Other,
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

/// Caller-owned identity of one fixed reservation created by
/// [`PhysicalMemory::reserve`]. The id is monotonic within its segment and
/// is never reused, so a stale handle fails `release_reservation` instead
/// of freeing a newer range. `reason` is the caller's audit tag; the
/// allocator itself only tracks the id/range exclusion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReservationHandle {
    pub id: u32,
    pub kind: PhysicalSegmentKind,
    pub reason: ReserveKind,
    pub base: u64,
    pub size: u64,
}

/// Segment-local reservation record used by [`SegmentAllocator`] and
/// carried inside a [`ReservationHandle`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SegmentReservation {
    pub id: u32,
    pub base: u64,
    pub size: u64,
}

/// One caller reserve-set entry: `(reason, base, size)`. The tuple
/// matches the kernel's fixed caller-reserve array; `reason` is the
/// audit tag only and never derives a range.
pub type ReserveSpec = (ReserveKind, u64, u64);

/// Maximum entries per [`apply_reserve_set`] call (the kernel's caller
/// array and the cited set both fit).
pub const MAX_RESERVE_SET_ENTRIES: usize = 4;
/// Maximum handles per [`ReserveSet`]: each entry may split once at the
/// visible/invisible boundary.
pub const MAX_RESERVE_SET_HANDLES: usize = 8;

/// Fixed-capacity set returned by [`apply_reserve_set`]. It owns no
/// storage and has no `Drop`: the caller releases it exactly once with
/// [`release_reserve_set`] (cited set at planner lifetime; caller set
/// at its owner's release point — per-request sets on failure/undo,
/// session-held sets at planner drop).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReserveSet {
    handles: [Option<ReservationHandle>; MAX_RESERVE_SET_HANDLES],
    count: usize,
}

impl ReserveSet {
    pub const fn empty() -> Self {
        Self {
            handles: [None; MAX_RESERVE_SET_HANDLES],
            count: 0,
        }
    }

    pub const fn count(&self) -> usize {
        self.count
    }

    pub const fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn get(&self, idx: usize) -> Option<ReservationHandle> {
        if idx < self.count {
            self.handles.get(idx).copied().flatten()
        } else {
            None
        }
    }

    pub fn iter(&self) -> ReserveSetIter<'_> {
        ReserveSetIter { set: self, idx: 0 }
    }
}

impl Default for ReserveSet {
    fn default() -> Self {
        Self::empty()
    }
}

/// Iterator over the live handles of a [`ReserveSet`].
#[derive(Clone, Copy, Debug)]
pub struct ReserveSetIter<'a> {
    set: &'a ReserveSet,
    idx: usize,
}

impl Iterator for ReserveSetIter<'_> {
    type Item = ReservationHandle;

    fn next(&mut self) -> Option<Self::Item> {
        let handle = self.set.get(self.idx)?;
        self.idx += 1;
        Some(handle)
    }
}

/// Atomic reserve-set failures. Every variant is fail-closed; a failed
/// [`apply_reserve_set`] restores the planner to its entry state except
/// [`ReserveSetError::RollbackFailed`], where a live reservation may
/// remain and ids stay advanced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReserveSetError {
    /// More than [`MAX_RESERVE_SET_ENTRIES`] entries.
    TooManyEntries,
    /// The worst-case split count exceeds [`MAX_RESERVE_SET_HANDLES`].
    TooManyHandles,
    /// Two entries repeat the same `(base, size)`.
    Duplicate,
    /// Two entries overlap without being identical.
    Overlap,
    /// Underlying reservation failure (zero/overflow/misaligned/
    /// out-of-range/overlap with a live allocation or reservation).
    Alloc(AllocError),
    /// A rollback or nested compensating release failed. The planner is
    /// not claimed byte-identical: an unreleased live reservation may be
    /// stranded with no returned handle, ids stay advanced, and it
    /// consumes capacity until planner drop.
    RollbackFailed,
}

impl From<AllocError> for ReserveSetError {
    fn from(err: AllocError) -> Self {
        Self::Alloc(err)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegionInfo {
    pub base: u64,
    pub size: u64,
    pub allocated: bool,
    /// True when this tile is a fixed reservation (`reserved == true` and
    /// `allocated == false`); `id` then carries the reservation id.
    pub reserved: bool,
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
    /// Fixed reservation id. Mutually exclusive with `alloc`; both `None`
    /// means the tile is free.
    reserved: Option<u32>,
}

/// Address-ordered tile allocator over one physical segment. Tiles
/// always cover `[base, base + size)` contiguously, sorted by base;
/// allocation splits tiles, freeing coalesces with free neighbors.
/// Fixed reservations split free tiles too, are skipped by `alloc`, and
/// are removed only by `release_reservation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SegmentAllocator {
    kind: PhysicalSegmentKind,
    base: u64,
    size: u64,
    regions: [Option<Region>; MAX_SEGMENT_REGIONS],
    count: usize,
    next_id: u32,
    reservations: [Option<SegmentReservation>; MAX_SEGMENT_RESERVATIONS],
    reservation_count: usize,
    next_reservation_id: u32,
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
                reserved: None,
            });
        }
        Ok(Self {
            kind,
            base,
            size,
            regions,
            count: 1,
            next_id: 1,
            reservations: [None; MAX_SEGMENT_RESERVATIONS],
            reservation_count: 0,
            next_reservation_id: 1,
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
            if region.alloc.is_some() || region.reserved.is_some() {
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
                reserved: None,
            };
            let mut pieces: [Option<Region>; 3] = [None; 3];
            let mut piece_count = 0usize;
            if has_prefix {
                if let Some(slot) = pieces.get_mut(piece_count) {
                    *slot = Some(Region {
                        base: region.base,
                        size: aligned - region.base,
                        alloc: None,
                        reserved: None,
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
                        reserved: None,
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
        self.coalesce_free_at(idx);
        Ok(())
    }

    /// Merge a free tile with free neighbors on both sides. Callers must
    /// have already cleared the allocation/reservation marker at `idx`.
    fn coalesce_free_at(&mut self, idx: usize) {
        // Coalesce with the next tile when it is free.
        if let (Some(current), Some(next)) = (self.region_at(idx), self.region_at(idx + 1)) {
            if is_free(current) && is_free(next) {
                let merged = Region {
                    base: current.base,
                    size: current.size + next.size,
                    alloc: None,
                    reserved: None,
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
                if is_free(prev) && is_free(current) {
                    let merged = Region {
                        base: prev.base,
                        size: prev.size + current.size,
                        alloc: None,
                        reserved: None,
                    };
                    if let Some(slot) = self.regions.get_mut(idx - 1) {
                        *slot = Some(merged);
                    }
                    self.remove_at(idx);
                }
            }
        }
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

    /// Reserve `[base, base + size)` as a fixed, non-allocatable range
    /// (e.g. a platform FB carveout). The range must be 4 KiB aligned,
    /// lie inside this segment, and overlap neither a live allocation nor
    /// another reservation. Every failure leaves the allocator unchanged.
    /// Reservations consume `MAX_SEGMENT_REGIONS` tiles and are bounded by
    /// `MAX_SEGMENT_RESERVATIONS`.
    pub fn reserve(&mut self, base: u64, size: u64) -> Result<SegmentReservation, AllocError> {
        if size == 0 {
            return Err(AllocError::InvalidSize);
        }
        if !base.is_multiple_of(PAGE_SIZE_4K) || !size.is_multiple_of(PAGE_SIZE_4K) {
            return Err(AllocError::InvalidAlignment);
        }
        let end = base.checked_add(size).ok_or(AllocError::Overflow)?;
        let segment_end = self
            .base
            .checked_add(self.size)
            .ok_or(AllocError::Overflow)?;
        if base < self.base || end > segment_end {
            return Err(AllocError::OutOfRange);
        }
        if self.reservation_count >= MAX_SEGMENT_RESERVATIONS {
            return Err(AllocError::TableFull);
        }
        let slot = self
            .reservations
            .iter()
            .position(|entry| entry.is_none())
            .ok_or(AllocError::TableFull)?;
        let id = self.next_reservation_id;
        let next_id = id.checked_add(1).ok_or(AllocError::Overflow)?;

        let mut first = None;
        let mut last = None;
        let mut covered = 0usize;
        for idx in 0..self.count {
            let Some(region) = self.region_at(idx) else {
                continue;
            };
            let region_end = region.base + region.size;
            if region.base < end && base < region_end {
                if !is_free(region) {
                    return Err(AllocError::Overlap);
                }
                if first.is_none() {
                    first = Some(idx);
                }
                last = Some(idx);
                covered += 1;
            }
        }
        let (Some(first), Some(last)) = (first, last) else {
            return Err(AllocError::OutOfRange);
        };
        let first_region = self.region_at(first).ok_or(AllocError::OutOfRange)?;
        let last_region = self.region_at(last).ok_or(AllocError::OutOfRange)?;
        let has_prefix = base > first_region.base;
        let has_suffix = end < last_region.base + last_region.size;
        let new_count = self.count - covered + 1 + (has_prefix as usize) + (has_suffix as usize);
        if new_count > MAX_SEGMENT_REGIONS {
            return Err(AllocError::TableFull);
        }

        // Every check above passed; mutate. The capacity check guarantees
        // `insert_at` cannot fail.
        for _ in 0..covered {
            self.remove_at(first);
        }
        let mut at = first;
        if has_prefix {
            self.insert_at(
                at,
                Region {
                    base: first_region.base,
                    size: base - first_region.base,
                    alloc: None,
                    reserved: None,
                },
            )?;
            at += 1;
        }
        self.insert_at(
            at,
            Region {
                base,
                size,
                alloc: None,
                reserved: Some(id),
            },
        )?;
        at += 1;
        if has_suffix {
            self.insert_at(
                at,
                Region {
                    base: end,
                    size: last_region.base + last_region.size - end,
                    alloc: None,
                    reserved: None,
                },
            )?;
        }
        if let Some(entry) = self.reservations.get_mut(slot) {
            *entry = Some(SegmentReservation { id, base, size });
        }
        self.reservation_count += 1;
        self.next_reservation_id = next_id;
        Ok(SegmentReservation { id, base, size })
    }

    /// Release a reservation created by [`Self::reserve`]. The id, base,
    /// and size must match a live reservation; any mismatch (including a
    /// double release) is `UnknownReservation` and leaves state unchanged.
    pub fn release_reservation(
        &mut self,
        reservation: SegmentReservation,
    ) -> Result<(), AllocError> {
        let mut found = None;
        for idx in 0..self.reservation_count {
            if let Some(entry) = self.reservations.get(idx).copied().flatten() {
                if entry.id == reservation.id {
                    found = Some((idx, entry));
                    break;
                }
            }
        }
        let Some((slot, entry)) = found else {
            return Err(AllocError::UnknownReservation);
        };
        if entry.base != reservation.base || entry.size != reservation.size {
            return Err(AllocError::UnknownReservation);
        }
        let mut tile_idx = None;
        for idx in 0..self.count {
            if let Some(region) = self.region_at(idx) {
                if region.reserved == Some(entry.id) {
                    tile_idx = Some(idx);
                    break;
                }
            }
        }
        let Some(idx) = tile_idx else {
            return Err(AllocError::UnknownReservation);
        };
        if let Some(Some(region)) = self.regions.get_mut(idx) {
            region.reserved = None;
        }
        self.remove_reservation_at(slot);
        self.coalesce_free_at(idx);
        Ok(())
    }

    /// Number of live fixed reservations (0..=`MAX_SEGMENT_RESERVATIONS`).
    pub const fn reservation_count(&self) -> usize {
        self.reservation_count
    }

    /// Total bytes covered by live fixed reservations.
    pub fn reserved_bytes(&self) -> u64 {
        self.reservations
            .iter()
            .take(self.reservation_count)
            .flatten()
            .fold(0u64, |total, entry| total.saturating_add(entry.size))
    }

    fn remove_reservation_at(&mut self, idx: usize) {
        let mut cursor = idx;
        while cursor + 1 < self.reservation_count {
            let next = self.reservations.get(cursor + 1).copied().flatten();
            if let Some(slot) = self.reservations.get_mut(cursor) {
                *slot = next;
            }
            cursor += 1;
        }
        if let Some(slot) = self.reservations.get_mut(cursor) {
            *slot = None;
        }
        self.reservation_count -= 1;
    }

    pub fn free_bytes(&self) -> u64 {
        self.regions
            .iter()
            .take(self.count)
            .flatten()
            .filter(|region| is_free(**region))
            .fold(0u64, |total, region| total.saturating_add(region.size))
    }

    pub fn largest_free_bytes(&self) -> u64 {
        self.regions
            .iter()
            .take(self.count)
            .flatten()
            .filter(|region| is_free(**region))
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
                reserved: region.reserved.is_some(),
                id: region.alloc.map(|meta| meta.id).or(region.reserved),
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
#[derive(Clone, Debug, PartialEq, Eq)]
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

    /// Reserve a fixed physical range in whichever segment fully contains
    /// it (visible, invisible, then GART). A range crossing a segment
    /// boundary is `OutOfRange`; the caller splits it. `reason` is the
    /// audit tag carried back in the handle; it is never used to derive a
    /// base or size.
    pub fn reserve(
        &mut self,
        reason: ReserveKind,
        base: u64,
        size: u64,
    ) -> Result<ReservationHandle, AllocError> {
        if size == 0 {
            return Err(AllocError::InvalidSize);
        }
        let end = base.checked_add(size).ok_or(AllocError::Overflow)?;
        for kind in PhysicalSegmentKind::ALL {
            let contained = self.segment(kind).is_some_and(|segment| {
                base >= segment.base() && end <= segment.base().saturating_add(segment.size())
            });
            if contained {
                let reservation = self
                    .segment_mut(kind)
                    .ok_or(AllocError::UnsupportedSegment)?
                    .reserve(base, size)?;
                return Ok(ReservationHandle {
                    id: reservation.id,
                    kind,
                    reason,
                    base: reservation.base,
                    size: reservation.size,
                });
            }
        }
        Err(AllocError::OutOfRange)
    }

    /// Release a fixed reservation created by [`Self::reserve`].
    pub fn release_reservation(&mut self, handle: ReservationHandle) -> Result<(), AllocError> {
        let segment = self
            .segment_mut(handle.kind)
            .ok_or(AllocError::UnsupportedSegment)?;
        segment.release_reservation(SegmentReservation {
            id: handle.id,
            base: handle.base,
            size: handle.size,
        })
    }

    /// Free an allocation previously returned by [`Self::alloc`]. Thin
    /// segment wrapper for the error/undo path.
    pub fn free(&mut self, handle: AllocationHandle) -> Result<(), AllocError> {
        match self.segment_mut(handle.kind) {
            Some(segment) => segment.free(handle),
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
// Atomic caller reserve sets
// ---------------------------------------------------------------------------

fn reservation_id_snapshot(memory: &PhysicalMemory) -> [Option<u32>; 3] {
    [
        memory
            .visible
            .as_ref()
            .map(|segment| segment.next_reservation_id),
        memory
            .invisible
            .as_ref()
            .map(|segment| segment.next_reservation_id),
        memory
            .gart
            .as_ref()
            .map(|segment| segment.next_reservation_id),
    ]
}

fn restore_reservation_ids(memory: &mut PhysicalMemory, snapshot: [Option<u32>; 3]) {
    if let (Some(segment), Some(id)) = (memory.visible.as_mut(), snapshot[0]) {
        segment.next_reservation_id = id;
    }
    if let (Some(segment), Some(id)) = (memory.invisible.as_mut(), snapshot[1]) {
        segment.next_reservation_id = id;
    }
    if let (Some(segment), Some(id)) = (memory.gart.as_mut(), snapshot[2]) {
        segment.next_reservation_id = id;
    }
}

fn push_handle(
    planner: &mut PhysicalMemory,
    set: &mut ReserveSet,
    handle: ReservationHandle,
) -> Result<(), ReserveSetError> {
    if let Some(slot) = set.handles.get_mut(set.count) {
        *slot = Some(handle);
        set.count += 1;
        return Ok(());
    }
    // The worst-case precheck makes this unreachable. If it ever happens,
    // try to compensate; a failed compensation is a poisoned rollback: the
    // live reservation has no returned handle and ids must not rewind.
    if planner.release_reservation(handle).is_err() {
        return Err(ReserveSetError::RollbackFailed);
    }
    Err(ReserveSetError::TooManyHandles)
}

fn apply_reserve_entry(
    planner: &mut PhysicalMemory,
    entry: ReserveSpec,
    split_at: u64,
    set: &mut ReserveSet,
) -> Result<(), ReserveSetError> {
    let (reason, base, size) = entry;
    match planner.reserve(reason, base, size) {
        Ok(handle) => push_handle(planner, set, handle),
        Err(AllocError::OutOfRange) => {
            let end = base
                .checked_add(size)
                .ok_or(ReserveSetError::Alloc(AllocError::Overflow))?;
            if split_at <= base || split_at >= end {
                return Err(ReserveSetError::Alloc(AllocError::OutOfRange));
            }
            let first = planner
                .reserve(reason, base, split_at - base)
                .map_err(ReserveSetError::Alloc)?;
            push_handle(planner, set, first)?;
            let second = planner
                .reserve(reason, split_at, end - split_at)
                .map_err(ReserveSetError::Alloc)?;
            push_handle(planner, set, second)
        }
        Err(err) => Err(ReserveSetError::Alloc(err)),
    }
}

fn rollback_reserve_set(
    planner: &mut PhysicalMemory,
    set: &ReserveSet,
    ids: [Option<u32>; 3],
    rewind_ids: bool,
) -> Result<(), AllocError> {
    let mut failed = false;
    let mut idx = set.count;
    while idx > 0 {
        idx -= 1;
        if let Some(handle) = set.get(idx) {
            if planner.release_reservation(handle).is_err() {
                failed = true;
            }
        }
    }
    if failed {
        return Err(AllocError::UnknownReservation);
    }
    if rewind_ids {
        // A failed set is never returned to the caller, so its unused
        // reservation ids can be safely rewound: the planner is
        // byte-identical (including the monotonic id counters) to the
        // entry state.
        restore_reservation_ids(planner, ids);
    }
    Ok(())
}

/// Apply `entries` atomically to `planner`:
///
/// - at most [`MAX_RESERVE_SET_ENTRIES`] entries and
///   [`MAX_RESERVE_SET_HANDLES`] handles (each entry may split once at
///   the visible/invisible boundary);
/// - duplicate entry ranges -> [`ReserveSetError::Duplicate`], other
///   entry overlaps -> [`ReserveSetError::Overlap`], both before any
///   reservation;
/// - zero/overflow/misaligned/out-of-range/overlap with a live allocation
///   or reservation -> [`ReserveSetError::Alloc`];
/// - on a reachable failure every taken handle is released in reverse and
///   the planner's reservation id counters are rewound, leaving
///   [`PhysicalMemory`] byte-identical to entry state. If a rollback or
///   nested compensating release fails, [`ReserveSetError::RollbackFailed`]
///   is returned instead: ids stay advanced and any unreleased live
///   reservation is stranded with no returned handle, consuming capacity
///   until planner drop.
///
/// The returned [`ReserveSet`] is caller-owned (no `Drop`); release it
/// exactly once with [`release_reserve_set`]. The cited set is normally
/// applied for the planner lifetime, while a caller set is released
/// exactly once by its owner (per-request sets on failure/undo;
/// session-held sets at planner drop).
pub fn apply_reserve_set(
    planner: &mut PhysicalMemory,
    entries: &[ReserveSpec],
) -> Result<ReserveSet, ReserveSetError> {
    apply_reserve_set_with(planner, entries, apply_reserve_entry)
}

fn should_rewind_ids(err: ReserveSetError) -> bool {
    !matches!(err, ReserveSetError::RollbackFailed)
}

fn apply_reserve_set_with<F>(
    planner: &mut PhysicalMemory,
    entries: &[ReserveSpec],
    mut apply_entry: F,
) -> Result<ReserveSet, ReserveSetError>
where
    F: FnMut(&mut PhysicalMemory, ReserveSpec, u64, &mut ReserveSet) -> Result<(), ReserveSetError>,
{
    if entries.len() > MAX_RESERVE_SET_ENTRIES {
        return Err(ReserveSetError::TooManyEntries);
    }
    if entries.len().saturating_mul(2) > MAX_RESERVE_SET_HANDLES {
        return Err(ReserveSetError::TooManyHandles);
    }
    // Prevalidate every entry before any mutation: zero size, alignment,
    // overflow, then spec-vs-spec duplicate/overlap.
    for &(_, base, size) in entries {
        if size == 0 {
            return Err(ReserveSetError::Alloc(AllocError::InvalidSize));
        }
        if !base.is_multiple_of(PAGE_SIZE_4K) || !size.is_multiple_of(PAGE_SIZE_4K) {
            return Err(ReserveSetError::Alloc(AllocError::InvalidAlignment));
        }
        if base.checked_add(size).is_none() {
            return Err(ReserveSetError::Alloc(AllocError::Overflow));
        }
    }
    for (i, &(_, base, size)) in entries.iter().enumerate() {
        let end = base.saturating_add(size);
        for &(_, other_base, other_size) in entries.iter().skip(i + 1) {
            let other_end = other_base.saturating_add(other_size);
            if base == other_base && size == other_size {
                return Err(ReserveSetError::Duplicate);
            }
            if base < other_end && other_base < end {
                return Err(ReserveSetError::Overlap);
            }
        }
    }

    let ids = reservation_id_snapshot(planner);
    let split_at = planner
        .segment(PhysicalSegmentKind::VramVisible)
        .map(|segment| segment.base().saturating_add(segment.size()))
        .unwrap_or(0);
    let mut set = ReserveSet::empty();
    for &entry in entries {
        if let Err(err) = apply_entry(planner, entry, split_at, &mut set) {
            let rewind_ids = should_rewind_ids(err);
            return match rollback_reserve_set(planner, &set, ids, rewind_ids) {
                Ok(()) => Err(err),
                Err(_) => Err(ReserveSetError::RollbackFailed),
            };
        }
    }
    Ok(set)
}

/// Release every handle in `set` in reverse order. Best-effort: all
/// handles are attempted; the first error is returned. The set itself is
/// caller-owned and is not modified.
pub fn release_reserve_set(
    planner: &mut PhysicalMemory,
    set: &ReserveSet,
) -> Result<(), AllocError> {
    let mut first_err = None;
    let mut idx = set.count;
    while idx > 0 {
        idx -= 1;
        if let Some(handle) = set.get(idx) {
            if let Err(err) = planner.release_reservation(handle) {
                if first_err.is_none() {
                    first_err = Some(err);
                }
            }
        }
    }
    match first_err {
        Some(err) => Err(err),
        None => Ok(()),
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

impl ScanoutGeometry {
    /// Shared geometry contract: nonzero width/height/bytes-per-pixel/
    /// pitch, 64-byte pitch alignment, and pitch covering
    /// `width * bytes_per_pixel`; overflow fails closed. `ScanoutAlloc::bind`,
    /// the S2 registration planner, and the 4-Bpp ISO wrapper
    /// (`scanout_backing::validate_scanout_layout`) all use this. The
    /// wrapper adds its own pitch-unit and allocation-size limits; this
    /// method keeps the geometry contract independent of a pixel format.
    pub fn validate(&self) -> Result<(), AllocError> {
        if self.width == 0 || self.height == 0 || self.bytes_per_pixel == 0 || self.pitch_bytes == 0
        {
            return Err(AllocError::InvalidSize);
        }
        if !(self.pitch_bytes as u64).is_multiple_of(SCANOUT_PITCH_ALIGN) {
            return Err(AllocError::InvalidAlignment);
        }
        let min_pitch = (self.width as u64)
            .checked_mul(self.bytes_per_pixel as u64)
            .ok_or(AllocError::Overflow)?;
        if (self.pitch_bytes as u64) < min_pitch {
            return Err(AllocError::InvalidSize);
        }
        Ok(())
    }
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
        geometry.validate()?;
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
