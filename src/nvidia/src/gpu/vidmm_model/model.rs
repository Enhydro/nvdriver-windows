use super::allocator::{align_up, SegmentAllocator};
use super::constants::{AMPERE_DMA_COPY_A_CLASS, MAX_ALLOCATIONS, MAX_PAGING_STEPS, MAX_SEGMENTS};
use super::paging::{PagingPlan, PagingStep};
use super::types::{
    AllocRequest, AllocationRecord, CeAddrType, CePhysTarget, CopyEngineDmaDesc, FragmentationInfo,
    SegmentConfig, SegmentKind, VidMmError,
};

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

    pub(super) fn check_segment_range(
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
}
