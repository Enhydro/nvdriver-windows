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
