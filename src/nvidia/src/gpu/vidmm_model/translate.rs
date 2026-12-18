use super::constants::{AMPERE_DMA_COPY_A_CLASS, MAX_PAGING_STEPS};
use super::model::VidMmModel;
use super::paging::{PagingOpRequest, PagingPlan, PagingStep};
use super::types::{CeAddrType, CePhysTarget, CopyEngineDmaDesc, SegmentKind, VidMmError};
use crate::gpu::gmmu_ga10x::{
    encode_pte_v2, EntryWrite, MapAttr, PageSize, PageTableBuilder, PdeAperture, PteAperture,
    PteV2, TlbInvalidateLevel, TlbInvalidateRequest, TlbInvalidateScope, GA10X_VA_LIMIT,
    PTE_KIND_GENERIC_MEMORY,
};

impl VidMmModel {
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
