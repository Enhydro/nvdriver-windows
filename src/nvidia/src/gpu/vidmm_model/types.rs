use super::constants::{
    NVC6B5_LAUNCH_DMA, NVC6B5_LINE_COUNT, NVC6B5_LINE_LENGTH_IN, NVC6B5_OFFSET_IN_LOWER,
    NVC6B5_OFFSET_IN_UPPER, NVC6B5_OFFSET_OUT_LOWER, NVC6B5_OFFSET_OUT_UPPER, NVC6B5_PITCH_IN,
    NVC6B5_PITCH_OUT, NVC6B5_SET_DST_PHYS_MODE, NVC6B5_SET_REMAP_COMPONENTS,
    NVC6B5_SET_REMAP_CONST_A, NVC6B5_SET_SRC_PHYS_MODE,
};
use crate::gpu::gmmu_ga10x::{GmmuError, PteAperture, PAGE_SIZE_4K};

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
pub struct FragmentationInfo {
    pub total_free_bytes: u64,
    pub largest_free_block_bytes: u64,
    pub free_block_count: usize,
    /// External fragmentation in permille (`0..=1000`):
    /// `((total_free - largest_free) * 1000) / total_free`, or `0` when contiguous/empty.
    pub external_fragmentation_permille: u32,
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
    pub(super) const fn empty() -> Self {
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
