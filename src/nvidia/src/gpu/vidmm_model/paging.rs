use super::constants::MAX_PAGING_STEPS;
use super::types::{CeAddrType, CopyEngineDmaDesc, SegmentKind, VidMmError};
use crate::gpu::gmmu_ga10x::{
    EntryWrite, PageSize, PdeAperture, PteAperture, TlbInvalidateRequest, TlbInvalidateScope,
};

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
