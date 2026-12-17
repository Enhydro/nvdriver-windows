//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` WDDM VidMm paging decision model.
//!
//! Models WDDM GPU memory segments (`Vram`, `CpuVisibleAperture`, `SystemMemory`),
//! allocation records, deterministic fixed-array first-fit allocation with coalescing
//! and fragmentation metrics, LRU eviction among unpinned allocations, and translation
//! of WDDM `DxgkDdiBuildPagingBuffer` operations into deterministic operation plans
//! backed by `gmmu_ga10x` page-table writes, TLB invalidation descriptors, and
//! Ampere Copy Engine (`NVC6B5`) DMA descriptors.
//!
//! Zero WDK pointers, zero MMIO, zero heap, zero unchecked indexing.
//! Every unverified numeric WDK `DXGK_OPERATION_*` discriminant is excluded by design.
//!
//! Reference headers (read-only clean-room provenance):
//! - `open-gpu-kernel-modules/kernel-open/nvidia-uvm/clc6b5.h`
//!   (`AMPERE_DMA_COPY_A = 0xC6B5`, `SET_SRC_PHYS_MODE`, `SET_DST_PHYS_MODE`,
//!   `LAUNCH_DMA`, `OFFSET_IN_*`, `OFFSET_OUT_*`, `LINE_LENGTH_IN`, `SET_REMAP_*`,
//!   lines 33-206)
//! - WDK public-doc pages (`DXGK_SEGMENTDESCRIPTOR4`, `DXGKARG_BUILDPAGINGBUFFER`,
//!   `DXGK_OPERATION_*` names only; numeric values other than `8/9/11/12` already
//!   recorded in `kernel-wddm/src/dxgk.rs` are UNVERIFIED and excluded).

use super::gmmu_ga10x::{
    encode_pte_v2, EntryWrite, GmmuError, MapAttr, PageSize, PageTableBuilder, PdeAperture,
    PteAperture, PteV2, TlbInvalidateLevel, TlbInvalidateRequest, TlbInvalidateScope,
    GA10X_VA_LIMIT, PAGE_SIZE_4K, PTE_KIND_GENERIC_MEMORY,
};

pub const MAX_SEGMENTS: usize = 3;
pub const MAX_FREE_BLOCKS: usize = 32;
pub const MAX_ALLOCATIONS: usize = 32;
pub const MAX_PAGING_STEPS: usize = 24;

/// Number of distinct documented `DXGK_BUILDPAGINGBUFFER_OPERATION`
/// counter slots (0..=25, ending at
/// `BUILD_PAGING_OPERATION_DISCARD_CONTENT2` in `wddm_args`).
pub const PAGING_OP_COUNTER_SLOTS: usize =
    (nv_win_abi::wddm_args::BUILD_PAGING_OPERATION_DISCARD_CONTENT2 as usize) + 1;

/// Map a raw `DXGK_BUILDPAGINGBUFFER_OPERATION` value to its dedicated
/// counter slot. Operations above the documented maximum return `None`
/// rather than aliasing onto another operation's counter.
pub const fn paging_op_counter_slot(operation: u32) -> Option<usize> {
    let op = operation as usize;
    if op < PAGING_OP_COUNTER_SLOTS {
        Some(op)
    } else {
        None
    }
}

/// Saturating increment for the u32 per-operation trace counters.
pub const fn saturating_op_count_inc(value: u32) -> u32 {
    value.saturating_add(1)
}

/// Ampere DMA Copy Engine class (`AMPERE_DMA_COPY_A`, `clc6b5.h:33`).
pub const AMPERE_DMA_COPY_A_CLASS: u32 = 0x0000_C6B5;
pub const NVC6B5_SET_SRC_PHYS_MODE: u32 = 0x0000_0260;
pub const NVC6B5_SET_DST_PHYS_MODE: u32 = 0x0000_0264;
pub const NVC6B5_LAUNCH_DMA: u32 = 0x0000_0300;
pub const NVC6B5_OFFSET_IN_UPPER: u32 = 0x0000_0400;
pub const NVC6B5_OFFSET_IN_LOWER: u32 = 0x0000_0404;
pub const NVC6B5_OFFSET_OUT_UPPER: u32 = 0x0000_0408;
pub const NVC6B5_OFFSET_OUT_LOWER: u32 = 0x0000_040c;
pub const NVC6B5_PITCH_IN: u32 = 0x0000_0410;
pub const NVC6B5_PITCH_OUT: u32 = 0x0000_0414;
pub const NVC6B5_LINE_LENGTH_IN: u32 = 0x0000_0418;
pub const NVC6B5_LINE_COUNT: u32 = 0x0000_041c;
pub const NVC6B5_SET_REMAP_CONST_A: u32 = 0x0000_0700;
pub const NVC6B5_SET_REMAP_COMPONENTS: u32 = 0x0000_0708;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VidMmError {
    InvalidArgument,
    Alignment,
    DuplicateSegment,
    MissingSegment,
    DuplicateAllocId,
    AllocNotFound,
    AllocationTableFull,
    FreeListFull,
    OutOfMemoryPinned,
    OutOfMemory,
    RangeOutOfBounds,
    PlanCapacityExceeded,
    BufferTooSmall,
    Gmmu(GmmuError),
}

impl From<GmmuError> for VidMmError {
    fn from(err: GmmuError) -> Self {
        Self::Gmmu(err)
    }
}

/// WDDM segment kinds modeled by VidMm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegmentKind {
    /// Local GPU VRAM segment.
    Vram,
    /// CPU-visible BAR1 / PCIe aperture segment.
    CpuVisibleAperture,
    /// Shared / implicit system-memory backing segment.
    SystemMemory,
}

impl SegmentKind {
    pub const fn index(self) -> usize {
        match self {
            Self::Vram => 0,
            Self::CpuVisibleAperture => 1,
            Self::SystemMemory => 2,
        }
    }

    pub const fn code(self) -> u8 {
        match self {
            Self::Vram => 1,
            Self::CpuVisibleAperture => 2,
            Self::SystemMemory => 3,
        }
    }

    pub const fn to_pte_aperture(self) -> PteAperture {
        match self {
            Self::Vram => PteAperture::Video,
            Self::CpuVisibleAperture | Self::SystemMemory => PteAperture::SystemCoherent,
        }
    }

    pub const fn to_ce_phys_target(self) -> CePhysTarget {
        match self {
            Self::Vram => CePhysTarget::LocalFb,
            Self::CpuVisibleAperture | Self::SystemMemory => CePhysTarget::CoherentSysmem,
        }
    }
}

/// Caller-supplied geometry for a single VidMm segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SegmentConfig {
    pub kind: SegmentKind,
    pub base_pa: u64,
    pub size_bytes: u64,
    pub page_size_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FreeBlock {
    start: u64,
    size: u64,
}

impl FreeBlock {
    const fn empty() -> Self {
        Self { start: 0, size: 0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FragmentationInfo {
    pub total_free_bytes: u64,
    pub largest_free_block_bytes: u64,
    pub free_block_count: usize,
    /// External fragmentation in permille (`0..=1000`):
    /// `((total_free - largest_free) * 1000) / total_free`, or `0` when contiguous/empty.
    pub external_fragmentation_permille: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SegmentAllocator {
    configured: bool,
    config: SegmentConfig,
    blocks: [FreeBlock; MAX_FREE_BLOCKS],
    block_count: usize,
}

impl SegmentAllocator {
    const fn empty() -> Self {
        Self {
            configured: false,
            config: SegmentConfig {
                kind: SegmentKind::Vram,
                base_pa: 0,
                size_bytes: 0,
                page_size_bytes: PAGE_SIZE_4K,
            },
            blocks: [FreeBlock::empty(); MAX_FREE_BLOCKS],
            block_count: 0,
        }
    }

    fn init(&mut self, cfg: SegmentConfig) -> Result<(), VidMmError> {
        if cfg.size_bytes == 0
            || cfg.page_size_bytes < PAGE_SIZE_4K
            || !cfg.page_size_bytes.is_power_of_two()
        {
            return Err(VidMmError::InvalidArgument);
        }
        let page_mask = cfg.page_size_bytes - 1;
        if (cfg.base_pa & page_mask) != 0 || (cfg.size_bytes & page_mask) != 0 {
            return Err(VidMmError::Alignment);
        }
        if cfg.base_pa.checked_add(cfg.size_bytes).is_none() {
            return Err(VidMmError::RangeOutOfBounds);
        }
        self.configured = true;
        self.config = cfg;
        self.blocks.fill(FreeBlock::empty());
        if let Some(first) = self.blocks.get_mut(0) {
            *first = FreeBlock {
                start: 0,
                size: cfg.size_bytes,
            };
        }
        self.block_count = 1;
        Ok(())
    }

    fn first_fit_check(&self, size: u64, align: u64) -> Option<(usize, u64, usize)> {
        let mut idx = 0usize;
        while idx < self.block_count {
            if let Some(blk) = self.blocks.get(idx) {
                let aligned = align_up(blk.start, align)?;
                let end = aligned.checked_add(size)?;
                let blk_end = blk.start.checked_add(blk.size)?;
                if end <= blk_end {
                    let has_prefix = aligned > blk.start;
                    let has_suffix = end < blk_end;
                    let extra_blocks = usize::from(has_prefix && has_suffix);
                    return Some((idx, aligned, extra_blocks));
                }
            }
            idx += 1;
        }
        None
    }

    fn shift_left_from(&mut self, start_idx: usize) {
        let mut i = start_idx;
        while i + 1 < self.block_count {
            let next = self.blocks.get(i + 1).copied();
            if let (Some(n), Some(dst)) = (next, self.blocks.get_mut(i)) {
                *dst = n;
            }
            i += 1;
        }
        self.block_count -= 1;
        if let Some(last) = self.blocks.get_mut(self.block_count) {
            *last = FreeBlock::empty();
        }
    }

    fn shift_right_from(&mut self, pos: usize) {
        let mut i = self.block_count;
        while i > pos {
            let prev = self.blocks.get(i - 1).copied();
            if let (Some(p), Some(dst)) = (prev, self.blocks.get_mut(i)) {
                *dst = p;
            }
            i -= 1;
        }
    }

    fn alloc_first_fit(&mut self, size: u64, align: u64) -> Result<u64, VidMmError> {
        let Some((idx, aligned, extra_blocks)) = self.first_fit_check(size, align) else {
            return Err(VidMmError::OutOfMemory);
        };
        if self.block_count + extra_blocks > MAX_FREE_BLOCKS {
            return Err(VidMmError::FreeListFull);
        }
        let blk = self
            .blocks
            .get(idx)
            .copied()
            .ok_or(VidMmError::OutOfMemory)?;
        let end = aligned + size;
        let blk_end = blk.start + blk.size;
        let prefix = if aligned > blk.start {
            Some(FreeBlock {
                start: blk.start,
                size: aligned - blk.start,
            })
        } else {
            None
        };
        let suffix = if end < blk_end {
            Some(FreeBlock {
                start: end,
                size: blk_end - end,
            })
        } else {
            None
        };

        match (prefix, suffix) {
            (None, None) => self.shift_left_from(idx),
            (Some(p), None) => {
                if let Some(slot) = self.blocks.get_mut(idx) {
                    *slot = p;
                }
            }
            (None, Some(s)) => {
                if let Some(slot) = self.blocks.get_mut(idx) {
                    *slot = s;
                }
            }
            (Some(p), Some(s)) => {
                self.shift_right_from(idx + 1);
                if let Some(slot) = self.blocks.get_mut(idx) {
                    *slot = p;
                }
                if let Some(slot) = self.blocks.get_mut(idx + 1) {
                    *slot = s;
                }
                self.block_count += 1;
            }
        }
        Ok(aligned)
    }

    fn free_coalesce(&mut self, offset: u64, size: u64) -> Result<(), VidMmError> {
        if size == 0 {
            return Err(VidMmError::InvalidArgument);
        }
        let end = offset
            .checked_add(size)
            .ok_or(VidMmError::RangeOutOfBounds)?;
        if end > self.config.size_bytes {
            return Err(VidMmError::RangeOutOfBounds);
        }

        // Find sorted insertion point `pos` where `blocks[pos].start > offset`.
        let mut pos = 0usize;
        while pos < self.block_count {
            let blk = self
                .blocks
                .get(pos)
                .copied()
                .ok_or(VidMmError::FreeListFull)?;
            if blk.start >= offset {
                // Reject double-free / overlap with existing free block.
                if blk.start < end {
                    return Err(VidMmError::InvalidArgument);
                }
                break;
            }
            let blk_end = blk.start + blk.size;
            if blk_end > offset {
                return Err(VidMmError::InvalidArgument);
            }
            pos += 1;
        }

        let merge_left = if pos > 0 {
            self.blocks
                .get(pos - 1)
                .is_some_and(|left| left.start + left.size == offset)
        } else {
            false
        };
        let merge_right = if pos < self.block_count {
            self.blocks.get(pos).is_some_and(|right| end == right.start)
        } else {
            false
        };

        match (merge_left, merge_right) {
            (true, true) => {
                let right_size = self
                    .blocks
                    .get(pos)
                    .map(|b| b.size)
                    .ok_or(VidMmError::FreeListFull)?;
                if let Some(left) = self.blocks.get_mut(pos - 1) {
                    left.size += size + right_size;
                }
                self.shift_left_from(pos);
            }
            (true, false) => {
                if let Some(left) = self.blocks.get_mut(pos - 1) {
                    left.size += size;
                }
            }
            (false, true) => {
                if let Some(right) = self.blocks.get_mut(pos) {
                    right.start = offset;
                    right.size += size;
                }
            }
            (false, false) => {
                if self.block_count >= MAX_FREE_BLOCKS {
                    return Err(VidMmError::FreeListFull);
                }
                self.shift_right_from(pos);
                if let Some(slot) = self.blocks.get_mut(pos) {
                    *slot = FreeBlock {
                        start: offset,
                        size,
                    };
                }
                self.block_count += 1;
            }
        }
        Ok(())
    }

    fn fragmentation(&self) -> FragmentationInfo {
        let mut total = 0u64;
        let mut largest = 0u64;
        let mut i = 0usize;
        while i < self.block_count {
            if let Some(blk) = self.blocks.get(i) {
                total = total.saturating_add(blk.size);
                if blk.size > largest {
                    largest = blk.size;
                }
            }
            i += 1;
        }
        let ext = if total == 0 || self.block_count <= 1 {
            0
        } else {
            (((total - largest) * 1000) / total) as u32
        };
        FragmentationInfo {
            total_free_bytes: total,
            largest_free_block_bytes: largest,
            free_block_count: self.block_count,
            external_fragmentation_permille: ext,
        }
    }
}

const fn align_up(val: u64, align: u64) -> Option<u64> {
    if align == 0 || !align.is_power_of_two() {
        return None;
    }
    let mask = align - 1;
    match val.checked_add(mask) {
        Some(v) => Some(v & !mask),
        None => None,
    }
}

/// Request to create & place a VidMm allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AllocRequest {
    pub alloc_id: u64,
    pub size_bytes: u64,
    pub alignment: u64,
    pub preferred_segment: SegmentKind,
    pub pinned: bool,
    pub evictable: bool,
    pub gpu_va: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AllocationRecord {
    pub in_use: bool,
    pub alloc_id: u64,
    pub size_bytes: u64,
    pub alignment: u64,
    pub preferred_segment: SegmentKind,
    pub current_segment: SegmentKind,
    pub offset: u64,
    pub pinned: bool,
    pub evictable: bool,
    pub resident: bool,
    pub last_used_tick: u64,
    pub gpu_va: u64,
}

impl AllocationRecord {
    const fn empty() -> Self {
        Self {
            in_use: false,
            alloc_id: 0,
            size_bytes: 0,
            alignment: PAGE_SIZE_4K,
            preferred_segment: SegmentKind::Vram,
            current_segment: SegmentKind::Vram,
            offset: 0,
            pinned: false,
            evictable: false,
            resident: false,
            last_used_tick: 0,
            gpu_va: 0,
        }
    }
}

// ---------------------------------------------------------------------------
// Copy Engine DMA Descriptors (NVC6B5, clc6b5.h:33-206)
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CeAddrType {
    Physical,
    Virtual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CePhysTarget {
    LocalFb,           // 0 (clc6b5.h:58)
    CoherentSysmem,    // 1 (clc6b5.h:59)
    NonCoherentSysmem, // 2 (clc6b5.h:60)
    Peermem,           // 3 (clc6b5.h:61)
}

impl CePhysTarget {
    pub const fn encode_bits(self) -> u32 {
        match self {
            Self::LocalFb => 0,
            Self::CoherentSysmem => 1,
            Self::NonCoherentSysmem => 2,
            Self::Peermem => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CeMethodWrite {
    pub method: u32,
    pub data: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopyEngineDmaDesc {
    pub class_id: u32,
    pub src_addr: u64,
    pub src_type: CeAddrType,
    pub src_phys_target: Option<CePhysTarget>,
    pub dst_addr: u64,
    pub dst_type: CeAddrType,
    pub dst_phys_target: Option<CePhysTarget>,
    pub size_bytes: u64,
    pub fill_pattern: Option<u32>,
    pub flush_sysmem: bool,
}

impl CopyEngineDmaDesc {
    /// Encodes ordered `NVC6B5` copy-engine pushbuffer methods (`clc6b5.h:56-206`).
    pub fn to_clc6b5_methods(&self, out: &mut [CeMethodWrite]) -> Result<usize, VidMmError> {
        if self.size_bytes == 0 || self.size_bytes > u64::from(u32::MAX) {
            return Err(VidMmError::InvalidArgument);
        }
        let mut n = 0usize;
        let mut push = |method: u32, data: u32| -> Result<(), VidMmError> {
            let slot = out.get_mut(n).ok_or(VidMmError::BufferTooSmall)?;
            *slot = CeMethodWrite { method, data };
            n += 1;
            Ok(())
        };

        if let Some(t) = self.src_phys_target {
            push(NVC6B5_SET_SRC_PHYS_MODE, t.encode_bits())?;
        }
        if let Some(t) = self.dst_phys_target {
            push(NVC6B5_SET_DST_PHYS_MODE, t.encode_bits())?;
        }

        if let Some(pattern) = self.fill_pattern {
            if (self.size_bytes & 3) != 0 {
                return Err(VidMmError::Alignment);
            }
            push(NVC6B5_SET_REMAP_CONST_A, pattern)?;
            // DST_X = CONST_A (4), COMPONENT_SIZE = FOUR (3, 4B), NUM_DST_COMPONENTS = ONE (0)
            let remap = 4u32 | (3u32 << 16);
            push(NVC6B5_SET_REMAP_COMPONENTS, remap)?;
            push(
                NVC6B5_OFFSET_OUT_UPPER,
                (self.dst_addr >> 32) as u32 & 0x1_ffff,
            )?;
            push(NVC6B5_OFFSET_OUT_LOWER, self.dst_addr as u32)?;
            let count_dwords = (self.size_bytes / 4) as u32;
            push(NVC6B5_LINE_LENGTH_IN, count_dwords)?;
            push(NVC6B5_LINE_COUNT, 1)?;
        } else {
            push(
                NVC6B5_OFFSET_IN_UPPER,
                (self.src_addr >> 32) as u32 & 0x1_ffff,
            )?;
            push(NVC6B5_OFFSET_IN_LOWER, self.src_addr as u32)?;
            push(
                NVC6B5_OFFSET_OUT_UPPER,
                (self.dst_addr >> 32) as u32 & 0x1_ffff,
            )?;
            push(NVC6B5_OFFSET_OUT_LOWER, self.dst_addr as u32)?;
            push(NVC6B5_PITCH_IN, self.size_bytes as u32)?;
            push(NVC6B5_PITCH_OUT, self.size_bytes as u32)?;
            push(NVC6B5_LINE_LENGTH_IN, self.size_bytes as u32)?;
            push(NVC6B5_LINE_COUNT, 1)?;
        }

        let mut launch = 2u32; // DATA_TRANSFER_TYPE = NON_PIPELINED (clc6b5.h:78)
        if self.flush_sysmem {
            launch |= 1u32 << 2; // FLUSH_ENABLE = TRUE (clc6b5.h:81)
        }
        launch |= (1u32 << 7) | (1u32 << 8); // SRC/DST MEMORY_LAYOUT = PITCH (clc6b5.h:96,99)
        if self.fill_pattern.is_some() {
            launch |= 1u32 << 10; // REMAP_ENABLE = TRUE (clc6b5.h:105)
        }
        if self.src_type == CeAddrType::Physical {
            launch |= 1u32 << 12; // SRC_TYPE = PHYSICAL (clc6b5.h:111)
        }
        if self.dst_type == CeAddrType::Physical {
            launch |= 1u32 << 13; // DST_TYPE = PHYSICAL (clc6b5.h:114)
        }
        push(NVC6B5_LAUNCH_DMA, launch)?;
        Ok(n)
    }
}

// ---------------------------------------------------------------------------
// WDDM BuildPagingBuffer Translation & Deterministic Plan Encoding
// ---------------------------------------------------------------------------
/// Plain enum of WDDM `BuildPagingBuffer` operation kinds.
/// Numeric WDK enum values outside `dxgk.rs` (`8/9/11/12`) are UNVERIFIED and excluded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PagingOpKind {
    Transfer,
    Fill,
    DiscardContent,
    ReadPhysical,
    WritePhysical,
    MapApertureSegment,
    UnmapApertureSegment,
    SpecifyTarget,
    UpdatePageTable,
    FlushTlb,
    TransferVirtual,
    FillVirtual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PagingOpRequest {
    Transfer {
        alloc_id: u64,
        src_segment: SegmentKind,
        src_offset: u64,
        dst_segment: SegmentKind,
        dst_offset: u64,
        size_bytes: u64,
    },
    Fill {
        alloc_id: u64,
        dst_segment: SegmentKind,
        dst_offset: u64,
        size_bytes: u64,
        pattern: u32,
    },
    DiscardContent {
        alloc_id: u64,
        segment: SegmentKind,
        offset: u64,
        size_bytes: u64,
    },
    ReadPhysical {
        phys_addr: u64,
        size_bytes: u64,
        aperture_dst_offset: u64,
    },
    WritePhysical {
        phys_addr: u64,
        size_bytes: u64,
        aperture_src_offset: u64,
    },
    MapApertureSegment {
        alloc_id: u64,
        aperture_offset: u64,
        phys_addr: u64,
        size_bytes: u64,
        cache_coherent: bool,
        gpu_va: u64,
    },
    UnmapApertureSegment {
        alloc_id: u64,
        aperture_offset: u64,
        size_bytes: u64,
        gpu_va: u64,
    },
    SpecifyTarget {
        target_id: u32,
        alloc_id: u64,
        segment: SegmentKind,
        offset: u64,
        size_bytes: u64,
    },
    UpdatePageTable {
        va_start: u64,
        pa_start: u64,
        size_bytes: u64,
        page_size: PageSize,
        aperture: PteAperture,
        read_only: bool,
        cache_volatile: bool,
        map: bool,
    },
    FlushTlb {
        pdb_pa: u64,
        pdb_aperture: PdeAperture,
        va_start: u64,
        size_bytes: u64,
        page_size: PageSize,
    },
    TransferVirtual {
        alloc_id: u64,
        src_va: u64,
        dst_va: u64,
        size_bytes: u64,
        flush_sysmem: bool,
    },
    FillVirtual {
        alloc_id: u64,
        dst_va: u64,
        size_bytes: u64,
        pattern: u32,
    },
}

impl PagingOpRequest {
    pub const fn kind(&self) -> PagingOpKind {
        match self {
            Self::Transfer { .. } => PagingOpKind::Transfer,
            Self::Fill { .. } => PagingOpKind::Fill,
            Self::DiscardContent { .. } => PagingOpKind::DiscardContent,
            Self::ReadPhysical { .. } => PagingOpKind::ReadPhysical,
            Self::WritePhysical { .. } => PagingOpKind::WritePhysical,
            Self::MapApertureSegment { .. } => PagingOpKind::MapApertureSegment,
            Self::UnmapApertureSegment { .. } => PagingOpKind::UnmapApertureSegment,
            Self::SpecifyTarget { .. } => PagingOpKind::SpecifyTarget,
            Self::UpdatePageTable { .. } => PagingOpKind::UpdatePageTable,
            Self::FlushTlb { .. } => PagingOpKind::FlushTlb,
            Self::TransferVirtual { .. } => PagingOpKind::TransferVirtual,
            Self::FillVirtual { .. } => PagingOpKind::FillVirtual,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PagingStep {
    None,
    PlaceAllocation {
        alloc_id: u64,
        segment: SegmentKind,
        offset: u64,
        phys_addr: u64,
        size_bytes: u64,
    },
    EvictAllocation {
        alloc_id: u64,
        from_segment: SegmentKind,
        from_offset: u64,
        to_system_offset: u64,
        size_bytes: u64,
    },
    CopyEngineDma(CopyEngineDmaDesc),
    GmmuEntryWrite(EntryWrite),
    GmmuPteTemplate {
        va_start: u64,
        page_count: u32,
        page_size: PageSize,
        pte_first_raw: u64,
    },
    TlbInvalidate(TlbInvalidateRequest),
    CpuApertureMap {
        alloc_id: u64,
        aperture_offset: u64,
        phys_addr: u64,
        size_bytes: u64,
        cache_coherent: bool,
    },
    CpuApertureUnmap {
        alloc_id: u64,
        aperture_offset: u64,
        size_bytes: u64,
    },
    DiscardAllocation {
        alloc_id: u64,
        segment: SegmentKind,
        offset: u64,
        size_bytes: u64,
    },
    PhysicalTransfer {
        is_write: bool,
        phys_addr: u64,
        aperture_offset: u64,
        size_bytes: u64,
    },
    BindTarget {
        target_id: u32,
        alloc_id: u64,
        segment: SegmentKind,
        offset: u64,
        phys_addr: u64,
        size_bytes: u64,
    },
}

/// Ordered deterministic sequence of VidMm operations.
pub struct PagingPlan {
    pub steps: [PagingStep; MAX_PAGING_STEPS],
    pub len: usize,
}

impl PagingPlan {
    pub const fn empty() -> Self {
        Self {
            steps: [PagingStep::None; MAX_PAGING_STEPS],
            len: 0,
        }
    }

    pub fn clear(&mut self) {
        self.steps.fill(PagingStep::None);
        self.len = 0;
    }

    pub fn push(&mut self, step: PagingStep) -> Result<(), VidMmError> {
        let slot = self
            .steps
            .get_mut(self.len)
            .ok_or(VidMmError::PlanCapacityExceeded)?;
        *slot = step;
        self.len += 1;
        Ok(())
    }

    pub fn as_slice(&self) -> &[PagingStep] {
        self.steps.get(..self.len).unwrap_or(&[])
    }
}

/// Canonical deterministic little-endian byte encoder for [`PagingPlan`] verification.
pub fn encode_plan(plan: &PagingPlan, out: &mut [u8]) -> Result<usize, VidMmError> {
    let mut off = 0usize;
    let write_u8 = |buf: &mut [u8], o: &mut usize, v: u8| -> Result<(), VidMmError> {
        let s = buf.get_mut(*o).ok_or(VidMmError::BufferTooSmall)?;
        *s = v;
        *o += 1;
        Ok(())
    };
    let write_u32 = |buf: &mut [u8], o: &mut usize, v: u32| -> Result<(), VidMmError> {
        let end = o.checked_add(4).ok_or(VidMmError::BufferTooSmall)?;
        let s = buf.get_mut(*o..end).ok_or(VidMmError::BufferTooSmall)?;
        s.copy_from_slice(&v.to_le_bytes());
        *o = end;
        Ok(())
    };
    let write_u64 = |buf: &mut [u8], o: &mut usize, v: u64| -> Result<(), VidMmError> {
        let end = o.checked_add(8).ok_or(VidMmError::BufferTooSmall)?;
        let s = buf.get_mut(*o..end).ok_or(VidMmError::BufferTooSmall)?;
        s.copy_from_slice(&v.to_le_bytes());
        *o = end;
        Ok(())
    };

    write_u32(out, &mut off, plan.len as u32)?;
    for step in plan.as_slice() {
        match *step {
            PagingStep::None => write_u8(out, &mut off, 0)?,
            PagingStep::PlaceAllocation {
                alloc_id,
                segment,
                offset,
                phys_addr,
                size_bytes,
            } => {
                write_u8(out, &mut off, 1)?;
                write_u64(out, &mut off, alloc_id)?;
                write_u8(out, &mut off, segment.code())?;
                write_u64(out, &mut off, offset)?;
                write_u64(out, &mut off, phys_addr)?;
                write_u64(out, &mut off, size_bytes)?;
            }
            PagingStep::EvictAllocation {
                alloc_id,
                from_segment,
                from_offset,
                to_system_offset,
                size_bytes,
            } => {
                write_u8(out, &mut off, 2)?;
                write_u64(out, &mut off, alloc_id)?;
                write_u8(out, &mut off, from_segment.code())?;
                write_u64(out, &mut off, from_offset)?;
                write_u64(out, &mut off, to_system_offset)?;
                write_u64(out, &mut off, size_bytes)?;
            }
            PagingStep::CopyEngineDma(ce) => {
                write_u8(out, &mut off, 3)?;
                write_u32(out, &mut off, ce.class_id)?;
                write_u64(out, &mut off, ce.src_addr)?;
                write_u8(out, &mut off, u8::from(ce.src_type == CeAddrType::Physical))?;
                write_u8(
                    out,
                    &mut off,
                    ce.src_phys_target.map_or(0xff, |t| t.encode_bits() as u8),
                )?;
                write_u64(out, &mut off, ce.dst_addr)?;
                write_u8(out, &mut off, u8::from(ce.dst_type == CeAddrType::Physical))?;
                write_u8(
                    out,
                    &mut off,
                    ce.dst_phys_target.map_or(0xff, |t| t.encode_bits() as u8),
                )?;
                write_u64(out, &mut off, ce.size_bytes)?;
                write_u8(out, &mut off, u8::from(ce.fill_pattern.is_some()))?;
                write_u32(out, &mut off, ce.fill_pattern.unwrap_or(0))?;
                write_u8(out, &mut off, u8::from(ce.flush_sysmem))?;
            }
            PagingStep::GmmuEntryWrite(w) => {
                write_u8(out, &mut off, 4)?;
                write_u64(out, &mut off, w.offset)?;
                write_u64(out, &mut off, w.value)?;
            }
            PagingStep::GmmuPteTemplate {
                va_start,
                page_count,
                page_size,
                pte_first_raw,
            } => {
                write_u8(out, &mut off, 5)?;
                write_u64(out, &mut off, va_start)?;
                write_u32(out, &mut off, page_count)?;
                write_u64(out, &mut off, page_size.bytes())?;
                write_u64(out, &mut off, pte_first_raw)?;
            }
            PagingStep::TlbInvalidate(req) => {
                write_u8(out, &mut off, 6)?;
                write_u64(out, &mut off, req.pdb_pa)?;
                write_u8(out, &mut off, req.pdb_aperture.encode_bits() as u8)?;
                write_u8(out, &mut off, u8::from(req.all_pdbs))?;
                match req.scope {
                    TlbInvalidateScope::AllVa => {
                        write_u8(out, &mut off, 0)?;
                        write_u64(out, &mut off, 0)?;
                        write_u64(out, &mut off, 0)?;
                    }
                    TlbInvalidateScope::TargetedVa {
                        va_start,
                        size,
                        page_size,
                    } => {
                        write_u8(out, &mut off, 1)?;
                        write_u64(out, &mut off, va_start)?;
                        write_u64(out, &mut off, size)?;
                        write_u64(out, &mut off, page_size.bytes())?;
                    }
                }
                write_u8(out, &mut off, req.level.encode_c46f() as u8)?;
                write_u8(out, &mut off, u8::from(req.gpc_enable))?;
                write_u8(out, &mut off, u8::from(req.sysmembar))?;
                write_u8(out, &mut off, u8::from(req.ack_globally))?;
            }
            PagingStep::CpuApertureMap {
                alloc_id,
                aperture_offset,
                phys_addr,
                size_bytes,
                cache_coherent,
            } => {
                write_u8(out, &mut off, 7)?;
                write_u64(out, &mut off, alloc_id)?;
                write_u64(out, &mut off, aperture_offset)?;
                write_u64(out, &mut off, phys_addr)?;
                write_u64(out, &mut off, size_bytes)?;
                write_u8(out, &mut off, u8::from(cache_coherent))?;
            }
            PagingStep::CpuApertureUnmap {
                alloc_id,
                aperture_offset,
                size_bytes,
            } => {
                write_u8(out, &mut off, 8)?;
                write_u64(out, &mut off, alloc_id)?;
                write_u64(out, &mut off, aperture_offset)?;
                write_u64(out, &mut off, size_bytes)?;
            }
            PagingStep::DiscardAllocation {
                alloc_id,
                segment,
                offset,
                size_bytes,
            } => {
                write_u8(out, &mut off, 9)?;
                write_u64(out, &mut off, alloc_id)?;
                write_u8(out, &mut off, segment.code())?;
                write_u64(out, &mut off, offset)?;
                write_u64(out, &mut off, size_bytes)?;
            }
            PagingStep::PhysicalTransfer {
                is_write,
                phys_addr,
                aperture_offset,
                size_bytes,
            } => {
                write_u8(out, &mut off, 10)?;
                write_u8(out, &mut off, u8::from(is_write))?;
                write_u64(out, &mut off, phys_addr)?;
                write_u64(out, &mut off, aperture_offset)?;
                write_u64(out, &mut off, size_bytes)?;
            }
            PagingStep::BindTarget {
                target_id,
                alloc_id,
                segment,
                offset,
                phys_addr,
                size_bytes,
            } => {
                write_u8(out, &mut off, 11)?;
                write_u32(out, &mut off, target_id)?;
                write_u64(out, &mut off, alloc_id)?;
                write_u8(out, &mut off, segment.code())?;
                write_u64(out, &mut off, offset)?;
                write_u64(out, &mut off, phys_addr)?;
                write_u64(out, &mut off, size_bytes)?;
            }
        }
    }
    Ok(off)
}

/// Core pure WDDM VidMm segment/allocation/eviction/paging model.
pub struct VidMmModel {
    segments: [SegmentAllocator; MAX_SEGMENTS],
    allocations: [AllocationRecord; MAX_ALLOCATIONS],
    tick: u64,
}

impl VidMmModel {
    pub const fn empty() -> Self {
        Self {
            segments: [SegmentAllocator::empty(); MAX_SEGMENTS],
            allocations: [AllocationRecord::empty(); MAX_ALLOCATIONS],
            tick: 0,
        }
    }

    /// Initializes all 3 segments (`Vram`, `CpuVisibleAperture`, `SystemMemory`) in-place.
    pub fn init(&mut self, configs: [SegmentConfig; MAX_SEGMENTS]) -> Result<(), VidMmError> {
        let mut seen = [false; MAX_SEGMENTS];
        for cfg in &configs {
            let idx = cfg.kind.index();
            if seen.get(idx).copied().unwrap_or(false) {
                return Err(VidMmError::DuplicateSegment);
            }
            if let Some(slot) = seen.get_mut(idx) {
                *slot = true;
            }
        }
        if !seen.iter().all(|&s| s) {
            return Err(VidMmError::MissingSegment);
        }
        for seg in &mut self.segments {
            *seg = SegmentAllocator::empty();
        }
        for cfg in configs {
            let idx = cfg.kind.index();
            if let Some(seg) = self.segments.get_mut(idx) {
                seg.init(cfg)?;
            }
        }
        self.allocations.fill(AllocationRecord::empty());
        self.tick = 0;
        Ok(())
    }

    pub fn segment_config(&self, kind: SegmentKind) -> Result<SegmentConfig, VidMmError> {
        let seg = self
            .segments
            .get(kind.index())
            .ok_or(VidMmError::MissingSegment)?;
        if !seg.configured {
            return Err(VidMmError::MissingSegment);
        }
        Ok(seg.config)
    }

    pub fn fragmentation(&self, kind: SegmentKind) -> Result<FragmentationInfo, VidMmError> {
        let seg = self
            .segments
            .get(kind.index())
            .ok_or(VidMmError::MissingSegment)?;
        if !seg.configured {
            return Err(VidMmError::MissingSegment);
        }
        Ok(seg.fragmentation())
    }

    pub fn allocation(&self, alloc_id: u64) -> Option<AllocationRecord> {
        self.allocations
            .iter()
            .find(|a| a.in_use && a.alloc_id == alloc_id)
            .copied()
    }

    /// Marks `alloc_id` as recently used, advancing the deterministic LRU clock.
    pub fn touch(&mut self, alloc_id: u64) -> Result<(), VidMmError> {
        self.tick = self.tick.wrapping_add(1);
        let t = self.tick;
        let rec = self
            .allocations
            .iter_mut()
            .find(|a| a.in_use && a.alloc_id == alloc_id)
            .ok_or(VidMmError::AllocNotFound)?;
        rec.last_used_tick = t;
        Ok(())
    }

    /// Updates pin status for an existing allocation.
    pub fn set_pinned(&mut self, alloc_id: u64, pinned: bool) -> Result<(), VidMmError> {
        let rec = self
            .allocations
            .iter_mut()
            .find(|a| a.in_use && a.alloc_id == alloc_id)
            .ok_or(VidMmError::AllocNotFound)?;
        rec.pinned = pinned;
        Ok(())
    }

    /// Chooses the deterministic LRU unpinned evictable victim in `segment`.
    pub fn pick_eviction_victim(&self, segment: SegmentKind) -> Option<u64> {
        let mut best: Option<(u64, u64, u64)> = None; // (tick, offset, alloc_id)
        for rec in &self.allocations {
            if rec.in_use && rec.current_segment == segment && !rec.pinned && rec.evictable {
                let key = (rec.last_used_tick, rec.offset, rec.alloc_id);
                let better = match best {
                    None => true,
                    Some(cur) => key < cur,
                };
                if better {
                    best = Some(key);
                }
            }
        }
        best.map(|(_, _, id)| id)
    }

    fn check_segment_range(
        &self,
        kind: SegmentKind,
        offset: u64,
        size: u64,
        require_page_align: bool,
    ) -> Result<SegmentConfig, VidMmError> {
        if size == 0 {
            return Err(VidMmError::InvalidArgument);
        }
        let cfg = self.segment_config(kind)?;
        if require_page_align {
            let mask = cfg.page_size_bytes - 1;
            if (offset & mask) != 0 || (size & mask) != 0 {
                return Err(VidMmError::Alignment);
            }
        }
        let end = offset
            .checked_add(size)
            .ok_or(VidMmError::RangeOutOfBounds)?;
        if end > cfg.size_bytes {
            return Err(VidMmError::RangeOutOfBounds);
        }
        Ok(cfg)
    }

    /// Simulates LRU evictions on `segment` without mutating state to verify that
    /// `needed_size`/`align` can fit and that `SystemMemory` can hold the victims.
    fn plan_victims_for_fit(
        &self,
        segment: SegmentKind,
        needed_size: u64,
        align: u64,
        victim_slots: &mut [usize; MAX_ALLOCATIONS],
    ) -> Result<usize, VidMmError> {
        let seg = self
            .segments
            .get(segment.index())
            .ok_or(VidMmError::MissingSegment)?;
        if !seg.configured {
            return Err(VidMmError::MissingSegment);
        }
        if seg.first_fit_check(needed_size, align).is_some() {
            return Ok(0);
        }
        if segment == SegmentKind::SystemMemory {
            return Err(VidMmError::OutOfMemory);
        }

        let sys_frag = self.fragmentation(SegmentKind::SystemMemory)?;
        let mut sys_free_rem = sys_frag.total_free_bytes;
        let mut evicted = [false; MAX_ALLOCATIONS];
        let mut victim_count = 0usize;

        loop {
            // Find next LRU unpinned evictable candidate not yet marked in `evicted`.
            let mut best: Option<(usize, u64, u64, u64)> = None;
            for (slot_idx, rec) in self.allocations.iter().enumerate() {
                if !evicted.get(slot_idx).copied().unwrap_or(true)
                    && rec.in_use
                    && rec.current_segment == segment
                    && !rec.pinned
                    && rec.evictable
                {
                    let key = (slot_idx, rec.last_used_tick, rec.offset, rec.alloc_id);
                    let better = match best {
                        None => true,
                        Some((_, t, o, id)) => {
                            (rec.last_used_tick, rec.offset, rec.alloc_id) < (t, o, id)
                        }
                    };
                    if better {
                        best = Some(key);
                    }
                }
            }

            let Some((slot_idx, _, _, _)) = best else {
                return Err(VidMmError::OutOfMemoryPinned);
            };
            let rec = self
                .allocations
                .get(slot_idx)
                .ok_or(VidMmError::OutOfMemoryPinned)?;
            if rec.size_bytes > sys_free_rem {
                return Err(VidMmError::OutOfMemory);
            }
            sys_free_rem -= rec.size_bytes;

            if let Some(flag) = evicted.get_mut(slot_idx) {
                *flag = true;
            }
            if let Some(dst) = victim_slots.get_mut(victim_count) {
                *dst = slot_idx;
            }
            victim_count += 1;

            // Check if any contiguous union of existing free blocks + evicted blocks fits.
            if self.intervals_fit_after_evictions(segment, &evicted, needed_size, align) {
                return Ok(victim_count);
            }
        }
    }

    fn intervals_fit_after_evictions(
        &self,
        segment: SegmentKind,
        evicted: &[bool; MAX_ALLOCATIONS],
        needed_size: u64,
        align: u64,
    ) -> bool {
        let Some(seg) = self.segments.get(segment.index()) else {
            return false;
        };
        // Collect all intervals (free blocks + evicted allocation spans) into a small
        // sorted stack buffer of size <= MAX_FREE_BLOCKS + MAX_ALLOCATIONS (64 * 16 = 1024 B).
        // Only candidate start offsets are scanned, keeping the buffer at most 512 B.
        // Any merged free span MUST start at either an existing free block's start or an
        // evicted allocation's offset. Check each candidate start by expanding right across
        // adjacent free/evicted spans!
        let mut cand_idx = 0usize;
        let total_cands = seg.block_count + MAX_ALLOCATIONS;
        while cand_idx < total_cands {
            let start_opt = if cand_idx < seg.block_count {
                seg.blocks.get(cand_idx).map(|b| b.start)
            } else {
                let a_idx = cand_idx - seg.block_count;
                if evicted.get(a_idx).copied().unwrap_or(false) {
                    self.allocations.get(a_idx).map(|a| a.offset)
                } else {
                    None
                }
            };
            cand_idx += 1;

            let Some(span_start) = start_opt else {
                continue;
            };
            let mut cur_end = span_start;
            loop {
                let mut extended = false;
                let mut bi = 0usize;
                while bi < seg.block_count {
                    if let Some(blk) = seg.blocks.get(bi) {
                        if blk.start <= cur_end && blk.start + blk.size > cur_end {
                            cur_end = blk.start + blk.size;
                            extended = true;
                        }
                    }
                    bi += 1;
                }
                for (ai, rec) in self.allocations.iter().enumerate() {
                    if evicted.get(ai).copied().unwrap_or(false)
                        && rec.in_use
                        && rec.current_segment == segment
                        && rec.offset <= cur_end
                        && rec.offset + rec.size_bytes > cur_end
                    {
                        cur_end = rec.offset + rec.size_bytes;
                        extended = true;
                    }
                }
                if !extended {
                    break;
                }
            }

            if let Some(aligned) = align_up(span_start, align) {
                if let Some(need_end) = aligned.checked_add(needed_size) {
                    if need_end <= cur_end {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Allocates and places `req`, evicting LRU unpinned allocations in `preferred_segment`
    /// to `SystemMemory` if needed. Writes the deterministic operation plan into `plan_out`.
    pub fn allocate(
        &mut self,
        req: AllocRequest,
        allow_system_fallback: bool,
        plan_out: &mut PagingPlan,
    ) -> Result<AllocationRecord, VidMmError> {
        plan_out.clear();
        if req.alloc_id == 0 || req.size_bytes == 0 {
            return Err(VidMmError::InvalidArgument);
        }
        if !req.alignment.is_power_of_two() {
            return Err(VidMmError::Alignment);
        }
        if self.allocation(req.alloc_id).is_some() {
            return Err(VidMmError::DuplicateAllocId);
        }
        let free_slot = self
            .allocations
            .iter()
            .position(|a| !a.in_use)
            .ok_or(VidMmError::AllocationTableFull)?;

        let pref_cfg = self.segment_config(req.preferred_segment)?;
        let align = req.alignment.max(pref_cfg.page_size_bytes);
        let aligned_size = align_up(req.size_bytes, pref_cfg.page_size_bytes)
            .ok_or(VidMmError::RangeOutOfBounds)?;

        let mut victim_slots = [0usize; MAX_ALLOCATIONS];
        let mut target_seg = req.preferred_segment;
        let victim_count = match self.plan_victims_for_fit(
            req.preferred_segment,
            aligned_size,
            align,
            &mut victim_slots,
        ) {
            Ok(n) => n,
            Err(VidMmError::OutOfMemoryPinned)
                if allow_system_fallback && req.preferred_segment != SegmentKind::SystemMemory =>
            {
                target_seg = SegmentKind::SystemMemory;
                0
            }
            Err(err) => return Err(err),
        };

        // Pre-verify step capacity before mutating state.
        let needed_steps = victim_count * 2 + 1;
        if needed_steps > MAX_PAGING_STEPS {
            return Err(VidMmError::PlanCapacityExceeded);
        }

        // Execute planned evictions (move victims to SystemMemory).
        let sys_cfg = self.segment_config(SegmentKind::SystemMemory)?;
        let mut vi = 0usize;
        while vi < victim_count {
            let slot_idx = victim_slots
                .get(vi)
                .copied()
                .ok_or(VidMmError::AllocNotFound)?;
            let victim = self
                .allocations
                .get(slot_idx)
                .copied()
                .ok_or(VidMmError::AllocNotFound)?;
            let sys_off = self
                .segments
                .get_mut(SegmentKind::SystemMemory.index())
                .ok_or(VidMmError::MissingSegment)?
                .alloc_first_fit(victim.size_bytes, sys_cfg.page_size_bytes)?;
            self.segments
                .get_mut(victim.current_segment.index())
                .ok_or(VidMmError::MissingSegment)?
                .free_coalesce(victim.offset, victim.size_bytes)?;

            let from_cfg = self.segment_config(victim.current_segment)?;
            plan_out.push(PagingStep::CopyEngineDma(CopyEngineDmaDesc {
                class_id: AMPERE_DMA_COPY_A_CLASS,
                src_addr: from_cfg.base_pa + victim.offset,
                src_type: CeAddrType::Physical,
                src_phys_target: Some(victim.current_segment.to_ce_phys_target()),
                dst_addr: sys_cfg.base_pa + sys_off,
                dst_type: CeAddrType::Physical,
                dst_phys_target: Some(CePhysTarget::CoherentSysmem),
                size_bytes: victim.size_bytes,
                fill_pattern: None,
                flush_sysmem: true,
            }))?;
            plan_out.push(PagingStep::EvictAllocation {
                alloc_id: victim.alloc_id,
                from_segment: victim.current_segment,
                from_offset: victim.offset,
                to_system_offset: sys_off,
                size_bytes: victim.size_bytes,
            })?;

            if let Some(slot) = self.allocations.get_mut(slot_idx) {
                slot.current_segment = SegmentKind::SystemMemory;
                slot.offset = sys_off;
                slot.resident = false;
            }
            vi += 1;
        }

        let tgt_cfg = self.segment_config(target_seg)?;
        let tgt_align = req.alignment.max(tgt_cfg.page_size_bytes);
        let tgt_size = align_up(req.size_bytes, tgt_cfg.page_size_bytes)
            .ok_or(VidMmError::RangeOutOfBounds)?;
        let off = self
            .segments
            .get_mut(target_seg.index())
            .ok_or(VidMmError::MissingSegment)?
            .alloc_first_fit(tgt_size, tgt_align)?;

        self.tick = self.tick.wrapping_add(1);
        let rec = AllocationRecord {
            in_use: true,
            alloc_id: req.alloc_id,
            size_bytes: tgt_size,
            alignment: tgt_align,
            preferred_segment: req.preferred_segment,
            current_segment: target_seg,
            offset: off,
            pinned: req.pinned,
            evictable: req.evictable,
            resident: target_seg != SegmentKind::SystemMemory
                || req.preferred_segment == SegmentKind::SystemMemory,
            last_used_tick: self.tick,
            gpu_va: req.gpu_va,
        };
        if let Some(slot) = self.allocations.get_mut(free_slot) {
            *slot = rec;
        }
        plan_out.push(PagingStep::PlaceAllocation {
            alloc_id: rec.alloc_id,
            segment: rec.current_segment,
            offset: rec.offset,
            phys_addr: tgt_cfg.base_pa + rec.offset,
            size_bytes: rec.size_bytes,
        })?;
        Ok(rec)
    }

    /// Frees an allocation, coalescing its segment free block.
    pub fn free(&mut self, alloc_id: u64) -> Result<(), VidMmError> {
        let idx = self
            .allocations
            .iter()
            .position(|a| a.in_use && a.alloc_id == alloc_id)
            .ok_or(VidMmError::AllocNotFound)?;
        let rec = self
            .allocations
            .get(idx)
            .copied()
            .ok_or(VidMmError::AllocNotFound)?;
        self.segments
            .get_mut(rec.current_segment.index())
            .ok_or(VidMmError::MissingSegment)?
            .free_coalesce(rec.offset, rec.size_bytes)?;
        if let Some(slot) = self.allocations.get_mut(idx) {
            *slot = AllocationRecord::empty();
        }
        Ok(())
    }

    /// Translates one WDDM `DxgkDdiBuildPagingBuffer` operation into a deterministic
    /// [`PagingPlan`] using `gmmu_ga10x` page-table writes, TLB invalidations, and
    /// `NVC6B5` copy-engine DMA descriptors.
    pub fn translate_paging_op(
        &self,
        req: &PagingOpRequest,
        mut pt_builder: Option<&mut PageTableBuilder<'_>>,
        plan_out: &mut PagingPlan,
    ) -> Result<(), VidMmError> {
        plan_out.clear();
        match *req {
            PagingOpRequest::Transfer {
                alloc_id: _,
                src_segment,
                src_offset,
                dst_segment,
                dst_offset,
                size_bytes,
            } => {
                let src_cfg =
                    self.check_segment_range(src_segment, src_offset, size_bytes, false)?;
                let dst_cfg =
                    self.check_segment_range(dst_segment, dst_offset, size_bytes, false)?;
                plan_out.push(PagingStep::CopyEngineDma(CopyEngineDmaDesc {
                    class_id: AMPERE_DMA_COPY_A_CLASS,
                    src_addr: src_cfg.base_pa + src_offset,
                    src_type: CeAddrType::Physical,
                    src_phys_target: Some(src_segment.to_ce_phys_target()),
                    dst_addr: dst_cfg.base_pa + dst_offset,
                    dst_type: CeAddrType::Physical,
                    dst_phys_target: Some(dst_segment.to_ce_phys_target()),
                    size_bytes,
                    fill_pattern: None,
                    flush_sysmem: dst_segment != SegmentKind::Vram,
                }))?;
            }
            PagingOpRequest::Fill {
                alloc_id: _,
                dst_segment,
                dst_offset,
                size_bytes,
                pattern,
            } => {
                if (size_bytes & 3) != 0 {
                    return Err(VidMmError::Alignment);
                }
                let dst_cfg =
                    self.check_segment_range(dst_segment, dst_offset, size_bytes, false)?;
                plan_out.push(PagingStep::CopyEngineDma(CopyEngineDmaDesc {
                    class_id: AMPERE_DMA_COPY_A_CLASS,
                    src_addr: 0,
                    src_type: CeAddrType::Physical,
                    src_phys_target: None,
                    dst_addr: dst_cfg.base_pa + dst_offset,
                    dst_type: CeAddrType::Physical,
                    dst_phys_target: Some(dst_segment.to_ce_phys_target()),
                    size_bytes,
                    fill_pattern: Some(pattern),
                    flush_sysmem: dst_segment != SegmentKind::Vram,
                }))?;
            }
            PagingOpRequest::DiscardContent {
                alloc_id,
                segment,
                offset,
                size_bytes,
            } => {
                let _ = self.check_segment_range(segment, offset, size_bytes, true)?;
                plan_out.push(PagingStep::DiscardAllocation {
                    alloc_id,
                    segment,
                    offset,
                    size_bytes,
                })?;
            }
            PagingOpRequest::ReadPhysical {
                phys_addr,
                size_bytes,
                aperture_dst_offset,
            } => {
                if phys_addr.checked_add(size_bytes).is_none() {
                    return Err(VidMmError::RangeOutOfBounds);
                }
                let ap_cfg = self.check_segment_range(
                    SegmentKind::CpuVisibleAperture,
                    aperture_dst_offset,
                    size_bytes,
                    false,
                )?;
                plan_out.push(PagingStep::PhysicalTransfer {
                    is_write: false,
                    phys_addr,
                    aperture_offset: aperture_dst_offset,
                    size_bytes,
                })?;
                plan_out.push(PagingStep::CopyEngineDma(CopyEngineDmaDesc {
                    class_id: AMPERE_DMA_COPY_A_CLASS,
                    src_addr: phys_addr,
                    src_type: CeAddrType::Physical,
                    src_phys_target: Some(CePhysTarget::LocalFb),
                    dst_addr: ap_cfg.base_pa + aperture_dst_offset,
                    dst_type: CeAddrType::Physical,
                    dst_phys_target: Some(CePhysTarget::CoherentSysmem),
                    size_bytes,
                    fill_pattern: None,
                    flush_sysmem: true,
                }))?;
            }
            PagingOpRequest::WritePhysical {
                phys_addr,
                size_bytes,
                aperture_src_offset,
            } => {
                if phys_addr.checked_add(size_bytes).is_none() {
                    return Err(VidMmError::RangeOutOfBounds);
                }
                let ap_cfg = self.check_segment_range(
                    SegmentKind::CpuVisibleAperture,
                    aperture_src_offset,
                    size_bytes,
                    false,
                )?;
                plan_out.push(PagingStep::PhysicalTransfer {
                    is_write: true,
                    phys_addr,
                    aperture_offset: aperture_src_offset,
                    size_bytes,
                })?;
                plan_out.push(PagingStep::CopyEngineDma(CopyEngineDmaDesc {
                    class_id: AMPERE_DMA_COPY_A_CLASS,
                    src_addr: ap_cfg.base_pa + aperture_src_offset,
                    src_type: CeAddrType::Physical,
                    src_phys_target: Some(CePhysTarget::CoherentSysmem),
                    dst_addr: phys_addr,
                    dst_type: CeAddrType::Physical,
                    dst_phys_target: Some(CePhysTarget::LocalFb),
                    size_bytes,
                    fill_pattern: None,
                    flush_sysmem: false,
                }))?;
            }
            PagingOpRequest::MapApertureSegment {
                alloc_id,
                aperture_offset,
                phys_addr,
                size_bytes,
                cache_coherent,
                gpu_va,
            } => {
                let ap_cfg = self.check_segment_range(
                    SegmentKind::CpuVisibleAperture,
                    aperture_offset,
                    size_bytes,
                    true,
                )?;
                if (phys_addr & (ap_cfg.page_size_bytes - 1)) != 0 {
                    return Err(VidMmError::Alignment);
                }
                plan_out.push(PagingStep::CpuApertureMap {
                    alloc_id,
                    aperture_offset,
                    phys_addr,
                    size_bytes,
                    cache_coherent,
                })?;
                let pte_ap = if cache_coherent {
                    PteAperture::SystemCoherent
                } else {
                    PteAperture::SystemNonCoherent
                };
                if gpu_va != 0 {
                    self.emit_pte_mapping(
                        pt_builder.as_deref_mut(),
                        gpu_va,
                        ap_cfg.base_pa + aperture_offset,
                        size_bytes,
                        PageSize::K4,
                        pte_ap,
                        false,
                        cache_coherent,
                        true,
                        plan_out,
                    )?;
                }
            }
            PagingOpRequest::UnmapApertureSegment {
                alloc_id,
                aperture_offset,
                size_bytes,
                gpu_va,
            } => {
                let _ = self.check_segment_range(
                    SegmentKind::CpuVisibleAperture,
                    aperture_offset,
                    size_bytes,
                    true,
                )?;
                plan_out.push(PagingStep::CpuApertureUnmap {
                    alloc_id,
                    aperture_offset,
                    size_bytes,
                })?;
                if gpu_va != 0 {
                    self.emit_pte_mapping(
                        pt_builder.as_deref_mut(),
                        gpu_va,
                        0,
                        size_bytes,
                        PageSize::K4,
                        PteAperture::SystemCoherent,
                        false,
                        true,
                        false,
                        plan_out,
                    )?;
                }
            }
            PagingOpRequest::SpecifyTarget {
                target_id,
                alloc_id,
                segment,
                offset,
                size_bytes,
            } => {
                let cfg = self.check_segment_range(segment, offset, size_bytes, true)?;
                plan_out.push(PagingStep::BindTarget {
                    target_id,
                    alloc_id,
                    segment,
                    offset,
                    phys_addr: cfg.base_pa + offset,
                    size_bytes,
                })?;
            }
            PagingOpRequest::UpdatePageTable {
                va_start,
                pa_start,
                size_bytes,
                page_size,
                aperture,
                read_only,
                cache_volatile,
                map,
            } => {
                self.emit_pte_mapping(
                    pt_builder,
                    va_start,
                    pa_start,
                    size_bytes,
                    page_size,
                    aperture,
                    read_only,
                    cache_volatile,
                    map,
                    plan_out,
                )?;
            }
            PagingOpRequest::FlushTlb {
                pdb_pa,
                pdb_aperture,
                va_start,
                size_bytes,
                page_size,
            } => {
                let scope = if size_bytes == 0 {
                    TlbInvalidateScope::AllVa
                } else {
                    TlbInvalidateScope::TargetedVa {
                        va_start,
                        size: size_bytes,
                        page_size,
                    }
                };
                let tlb_req = TlbInvalidateRequest {
                    pdb_pa,
                    pdb_aperture,
                    all_pdbs: pdb_pa == 0,
                    scope,
                    level: TlbInvalidateLevel::All,
                    gpc_enable: true,
                    sysmembar: true,
                    ack_globally: true,
                };
                let _ = tlb_req.to_host_methods()?;
                plan_out.push(PagingStep::TlbInvalidate(tlb_req))?;
            }
            PagingOpRequest::TransferVirtual {
                alloc_id: _,
                src_va,
                dst_va,
                size_bytes,
                flush_sysmem,
            } => {
                if size_bytes == 0 {
                    return Err(VidMmError::InvalidArgument);
                }
                if src_va
                    .checked_add(size_bytes)
                    .is_none_or(|e| e > GA10X_VA_LIMIT)
                    || dst_va
                        .checked_add(size_bytes)
                        .is_none_or(|e| e > GA10X_VA_LIMIT)
                {
                    return Err(VidMmError::RangeOutOfBounds);
                }
                plan_out.push(PagingStep::CopyEngineDma(CopyEngineDmaDesc {
                    class_id: AMPERE_DMA_COPY_A_CLASS,
                    src_addr: src_va,
                    src_type: CeAddrType::Virtual,
                    src_phys_target: None,
                    dst_addr: dst_va,
                    dst_type: CeAddrType::Virtual,
                    dst_phys_target: None,
                    size_bytes,
                    fill_pattern: None,
                    flush_sysmem,
                }))?;
            }
            PagingOpRequest::FillVirtual {
                alloc_id: _,
                dst_va,
                size_bytes,
                pattern,
            } => {
                if size_bytes == 0 {
                    return Err(VidMmError::InvalidArgument);
                }
                if (size_bytes & 3) != 0 {
                    return Err(VidMmError::Alignment);
                }
                if dst_va
                    .checked_add(size_bytes)
                    .is_none_or(|e| e > GA10X_VA_LIMIT)
                {
                    return Err(VidMmError::RangeOutOfBounds);
                }
                plan_out.push(PagingStep::CopyEngineDma(CopyEngineDmaDesc {
                    class_id: AMPERE_DMA_COPY_A_CLASS,
                    src_addr: 0,
                    src_type: CeAddrType::Virtual,
                    src_phys_target: None,
                    dst_addr: dst_va,
                    dst_type: CeAddrType::Virtual,
                    dst_phys_target: None,
                    size_bytes,
                    fill_pattern: Some(pattern),
                    flush_sysmem: false,
                }))?;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_pte_mapping(
        &self,
        pt_builder: Option<&mut PageTableBuilder<'_>>,
        va_start: u64,
        pa_start: u64,
        size_bytes: u64,
        page_size: PageSize,
        aperture: PteAperture,
        read_only: bool,
        cache_volatile: bool,
        map: bool,
        plan_out: &mut PagingPlan,
    ) -> Result<(), VidMmError> {
        if size_bytes == 0 {
            return Err(VidMmError::InvalidArgument);
        }
        let mask = page_size.align_mask();
        if (va_start & mask) != 0 || (size_bytes & mask) != 0 || (map && (pa_start & mask) != 0) {
            return Err(VidMmError::Alignment);
        }
        let va_end = va_start
            .checked_add(size_bytes)
            .ok_or(VidMmError::RangeOutOfBounds)?;
        if va_end > GA10X_VA_LIMIT {
            return Err(VidMmError::RangeOutOfBounds);
        }

        if let Some(builder) = pt_builder {
            let mut writes = [EntryWrite {
                offset: 0,
                value: 0,
            }; MAX_PAGING_STEPS];
            let written = if map {
                builder.map_range(
                    va_start,
                    pa_start,
                    size_bytes,
                    MapAttr {
                        aperture,
                        page_size,
                        cache_volatile,
                        encrypted: false,
                        privileged: false,
                        read_only,
                        atomic_disable: true,
                        comptagline: 0,
                        kind: PTE_KIND_GENERIC_MEMORY,
                    },
                    &mut writes,
                )?
            } else {
                builder.unmap_range(va_start, size_bytes, page_size, &mut writes)?
            };
            let mut i = 0usize;
            while i < written {
                if let Some(&w) = writes.get(i) {
                    plan_out.push(PagingStep::GmmuEntryWrite(w))?;
                }
                i += 1;
            }
            plan_out.push(PagingStep::TlbInvalidate(TlbInvalidateRequest {
                pdb_pa: builder.root_pdb_pa(),
                pdb_aperture: builder.table_aperture(),
                all_pdbs: false,
                scope: TlbInvalidateScope::TargetedVa {
                    va_start,
                    size: size_bytes,
                    page_size,
                },
                level: TlbInvalidateLevel::PteOnly,
                gpc_enable: true,
                sysmembar: true,
                ack_globally: true,
            }))?;
        } else {
            let pages = size_bytes / page_size.bytes();
            let page_count = u32::try_from(pages).map_err(|_| VidMmError::RangeOutOfBounds)?;
            let pte_raw = if map {
                encode_pte_v2(
                    PteV2 {
                        valid: true,
                        aperture,
                        cache_volatile,
                        encrypted: false,
                        privileged: false,
                        read_only,
                        atomic_disable: true,
                        address: pa_start,
                        comptagline: 0,
                        kind: PTE_KIND_GENERIC_MEMORY,
                    },
                    page_size,
                )?
            } else {
                0
            };
            plan_out.push(PagingStep::GmmuPteTemplate {
                va_start,
                page_count,
                page_size,
                pte_first_raw: pte_raw,
            })?;
            plan_out.push(PagingStep::TlbInvalidate(TlbInvalidateRequest {
                pdb_pa: 0,
                pdb_aperture: PdeAperture::Invalid,
                all_pdbs: true,
                scope: TlbInvalidateScope::TargetedVa {
                    va_start,
                    size: size_bytes,
                    page_size,
                },
                level: TlbInvalidateLevel::PteOnly,
                gpc_enable: true,
                sysmembar: true,
                ack_globally: true,
            }))?;
        }
        Ok(())
    }
}

impl Default for VidMmModel {
    fn default() -> Self {
        Self::empty()
    }
}

#[cfg(test)]
mod tests;
