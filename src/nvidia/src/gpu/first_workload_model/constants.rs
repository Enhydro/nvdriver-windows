// ---------------------------------------------------------------------------
// Scenario constants (fixtures shared by every run; mirrored from the
// P-GEM-5 oracle test)
// ---------------------------------------------------------------------------

pub const VRAM_BASE_PA: u64 = 0x0;

pub const SYSMEM_BASE_PA: u64 = 0x1_0000_0000;

pub const PT_ARENA_BASE_PA: u64 = 0x1_0000_0000;

pub const STAGING_PT_PA: u64 = 0x1_1000_0000;

pub const V1_PT_PA: u64 = 0x1_2000_0000;

pub const V3_PT_PA: u64 = 0x1_3000_0000;

pub const RING_VA_BASE: u64 = 0x0001_0000_0000;

pub const UPLOAD_VA: u64 = 0x0002_0000_0000;

pub const STAGE_VA: u64 = 0x0003_0000_0000;

pub const UPLOAD_SYS_OFF: u64 = 0x2000;

pub const UPLOAD_BYTES: u64 = 4096;

pub const FILL_PATTERN: u32 = 0xA55A_1234;

pub const FILL_VRAM_OFF: u64 = 0x3000;

pub const FENCE_ID: u64 = 0x1001;

pub const HW_FENCE_GPU_VA: u64 = 0x3000_0000;

pub const HW_FENCE_CPU_VA: u64 = 0x4000_0000;

pub const UPLOAD_ALLOC_ID: u64 = 7;
