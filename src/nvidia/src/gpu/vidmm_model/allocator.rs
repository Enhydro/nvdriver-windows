use super::constants::MAX_FREE_BLOCKS;
use super::types::{FragmentationInfo, SegmentConfig, SegmentKind, VidMmError};
use crate::gpu::gmmu_ga10x::PAGE_SIZE_4K;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FreeBlock {
    pub(super) start: u64,
    pub(super) size: u64,
}

impl FreeBlock {
    const fn empty() -> Self {
        Self { start: 0, size: 0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SegmentAllocator {
    pub(super) configured: bool,
    pub(super) config: SegmentConfig,
    pub(super) blocks: [FreeBlock; MAX_FREE_BLOCKS],
    pub(super) block_count: usize,
}

impl SegmentAllocator {
    pub(super) const fn empty() -> Self {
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

    pub(super) fn init(&mut self, cfg: SegmentConfig) -> Result<(), VidMmError> {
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

    pub(super) fn first_fit_check(&self, size: u64, align: u64) -> Option<(usize, u64, usize)> {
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

    pub(super) fn alloc_first_fit(&mut self, size: u64, align: u64) -> Result<u64, VidMmError> {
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

    pub(super) fn free_coalesce(&mut self, offset: u64, size: u64) -> Result<(), VidMmError> {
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

    pub(super) fn fragmentation(&self) -> FragmentationInfo {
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

pub(super) const fn align_up(val: u64, align: u64) -> Option<u64> {
    if align == 0 || !align.is_power_of_two() {
        return None;
    }
    let mask = align - 1;
    match val.checked_add(mask) {
        Some(v) => Some(v & !mask),
        None => None,
    }
}
