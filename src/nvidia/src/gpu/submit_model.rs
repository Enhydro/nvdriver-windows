//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` Ampere (`GA10x`) GPU submission,
//! per-context GPFIFO ring, fence completion/interrupt, preemption, TDR reset,
//! and WDDM node-metadata model.
//!
//! Zero WDK pointers, zero MMIO/I/O, zero heap, zero unchecked indexing.
//!
//! Reference headers (read-only clean-room provenance):
//! - `open-gpu-kernel-modules/kernel-open/nvidia-uvm/clc56f.h`
//!   (`AMPERE_CHANNEL_GPFIFO_A = 0xC56F`, `Nvc56fControl` USERD offsets lines 48-64,
//!   `NVC56F_SEMAPHORE{A,B,C,D}` lines 76-109, `NVC56F_SEM_*` lines 206-246,
//!   `NVC56F_GP_ENTRY*` lines 265-284, `NVC56F_DMA_*` lines 287-361)
//! - `open-gpu-kernel-modules/kernel-open/nvidia-uvm/clc6b5.h` & `clc0b5.h`
//!   (`NVC6B5_SET_SEMAPHORE_{A,B,PAYLOAD}` lines 39-44, `NVC6B5_LAUNCH_DMA` lines 74-90)
//! - `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/engine/fifo/ga100.c`
//!   (Ampere channel/runlist/doorbell/preempt semantics, lines 36-120, 287-328)
//! - `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/subdev/top/ga100.c`
//!   (Ampere PTOP engine types: `GR`, `CE`, `NVDEC`, `NVENC`, `NVJPG`, `OFA`, lines 72-81)
//! - Repo contracts: `kernel-wddm/src/dxgk.rs` (`DdiSubmitCommand*`, `DdiPreemptCommand`,
//!   `DdiQueryCurrentFence`, `DdiInterruptRoutine`, `DdiDpcRoutine`,
//!   `DdiResetFromTimeout`, `DdiRestartFromTimeout`, `DdiGetNodeMetadata`) and
//!   `src/nvidia/src/rmapi/mod.rs` (`fill_node_metadata`).

pub const MAX_RING_ENTRIES: usize = 256;
pub const MAX_IN_FLIGHT_FENCES: usize = 64;
pub const MAX_SUBMIT_WRITES: usize = 16;
pub const MAX_NODES: usize = 8;
pub const MAX_NOTIFY_EVENTS: usize = 16;
pub const MAX_TDR_STEPS: usize = 32;
pub const MAX_CONTEXTS_PER_SCHED: usize = 16;

/// Ampere GPFIFO channel class (`AMPERE_CHANNEL_GPFIFO_A`, `clc56f.h:43`).
pub const AMPERE_CHANNEL_GPFIFO_A: u32 = 0x0000_C56F;

// ---------------------------------------------------------------------------
// USERD control register offsets (`Nvc56fControl`, clc56f.h:48-64)
// ---------------------------------------------------------------------------
pub const USERD_SIZE_BYTES: usize = 0x200;
pub const USERD_PUT_OFFSET: u64 = 0x40;
pub const USERD_GET_OFFSET: u64 = 0x44;
pub const USERD_REFERENCE_OFFSET: u64 = 0x48;
pub const USERD_PUT_HI_OFFSET: u64 = 0x4c;
pub const USERD_TOP_LEVEL_GET_OFFSET: u64 = 0x58;
pub const USERD_TOP_LEVEL_GET_HI_OFFSET: u64 = 0x5c;
pub const USERD_GET_HI_OFFSET: u64 = 0x60;
pub const USERD_GP_GET_OFFSET: u64 = 0x88;
pub const USERD_GP_PUT_OFFSET: u64 = 0x8c;

/// Turing/Ampere BAR0 VF doorbell register (`fifo.rs:11`, `ga100.c:58`).
pub const NV_VF_DOORBELL_BAR0_OFFSET: u32 = 0x00bb_0090;
pub const NV_USERMODE_DOORBELL_OFFSET: u32 = 0x0081_0090;

// ---------------------------------------------------------------------------
// GPFIFO entry bitfields (`NVC56F_GP_ENTRY*`, clc56f.h:265-284)
// ---------------------------------------------------------------------------
pub const GP_ENTRY0_FETCH_BIT: u32 = 0; // 0:0
pub const GP_ENTRY0_GET_SHIFT: u32 = 2; // 31:2
pub const GP_ENTRY0_GET_MASK: u32 = 0x3fff_ffff;
pub const GP_ENTRY1_GET_HI_MASK: u32 = 0xff; // 7:0 (VA[39:32])
pub const GP_ENTRY1_PRIV_BIT: u32 = 8; // Maxwell legacy PRIV / bit 8
pub const GP_ENTRY1_LEVEL_BIT: u32 = 9; // 9:9 (0=MAIN, 1=SUBROUTINE)
pub const GP_ENTRY1_LENGTH_SHIFT: u32 = 10; // 30:10 (21-bit dword count)
pub const GP_ENTRY1_LENGTH_MASK: u32 = 0x1f_ffff;
pub const GP_ENTRY1_SYNC_BIT: u32 = 31; // 31:31 (0=PROCEED, 1=WAIT)
pub const GP_ENTRY_VA_LIMIT: u64 = 1u64 << 40;

// ---------------------------------------------------------------------------
// Pushbuffer method header bitfields (`NVC56F_DMA_*`, clc56f.h:287-361)
// ---------------------------------------------------------------------------
pub const DMA_METHOD_ADDR_MASK: u32 = 0x0fff; // 11:0 (byte offset >> 2)
pub const DMA_SUBCHANNEL_SHIFT: u32 = 13; // 15:13
pub const DMA_SUBCHANNEL_MASK: u32 = 0x7;
pub const DMA_COUNT_SHIFT: u32 = 16; // 28:16
pub const DMA_COUNT_MASK: u32 = 0x1fff;
pub const DMA_SEC_OP_SHIFT: u32 = 29; // 31:29
pub const DMA_SEC_OP_INCR: u32 = 1; // clc56f.h:302
pub const DMA_SEC_OP_NON_INCR: u32 = 3; // clc56f.h:304
pub const DMA_SEC_OP_IMMD: u32 = 4; // clc56f.h:305
pub const DMA_SEC_OP_ONE_INC: u32 = 5; // clc56f.h:306
pub const DMA_SEC_OP_END_PB_SEG: u32 = 7; // clc56f.h:308
pub const DMA_WORD_NOP: u32 = 0x0000_0000; // clc56f.h:331
pub const DMA_WORD_END_PB_SEG: u32 = 7u32 << DMA_SEC_OP_SHIFT; // clc56f.h:350-351

// ---------------------------------------------------------------------------
// Host & Copy-Engine Semaphore method offsets (`clc56f.h:76-109, 206-246`, `clc6b5.h:39-44`)
// ---------------------------------------------------------------------------
pub const NVC56F_SEMAPHOREA: u32 = 0x0010;
pub const NVC56F_SEMAPHOREB: u32 = 0x0014;
pub const NVC56F_SEMAPHOREC: u32 = 0x0018;
pub const NVC56F_SEMAPHORED: u32 = 0x001c;
pub const NVC56F_SEMAPHORED_OP_RELEASE: u32 = 0x2; // clc56f.h:85
pub const NVC56F_SEMAPHORED_WFI_DIS_BIT: u32 = 20; // clc56f.h:92-94 (0=EN, 1=DIS)
pub const NVC56F_SEMAPHORED_SIZE_4BYTE_BIT: u32 = 24; // clc56f.h:95-97 (0=16B, 1=4B)

pub const NVC56F_SEM_ADDR_LO: u32 = 0x005c;
pub const NVC56F_SEM_ADDR_HI: u32 = 0x0060;
pub const NVC56F_SEM_PAYLOAD_LO: u32 = 0x0064;
pub const NVC56F_SEM_PAYLOAD_HI: u32 = 0x0068;
pub const NVC56F_SEM_EXECUTE: u32 = 0x006c;
pub const NVC56F_SEM_EXECUTE_OP_RELEASE: u32 = 0x1; // clc56f.h:217
pub const NVC56F_SEM_EXECUTE_WFI_EN_BIT: u32 = 20; // clc56f.h:226-228 (1=EN)
pub const NVC56F_SEM_EXECUTE_SIZE_64BIT_BIT: u32 = 24; // clc56f.h:229-231 (0=32B, 1=64B)
pub const NVC56F_SEM_EXECUTE_TIMESTAMP_BIT: u32 = 25; // clc56f.h:232-234

pub const NVC6B5_SET_SEMAPHORE_A: u32 = 0x0240;
pub const NVC6B5_SET_SEMAPHORE_B: u32 = 0x0244;
pub const NVC6B5_SET_SEMAPHORE_PAYLOAD: u32 = 0x0248;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmitError {
    InvalidArgument,
    Alignment,
    AddressOutOfRange,
    LengthOverflow,
    InvalidOpcode,
    RingFull,
    PushbufferFull,
    FenceNotMonotonic,
    PreemptBusy,
    NoPreemptPending,
    UnknownNode,
    ContextNotFound,
    ContextTableFull,
    DuplicateContext,
    BufferTooSmall,
    PlanCapacityExceeded,
}

// ---------------------------------------------------------------------------
// (1) GPFIFO Entry, USERD, Pushbuffer Header & Semaphore Codecs
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpLevel {
    Main,
    Subroutine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpControlOpcode {
    Nop,
    Illegal,
    GpCrc,
    PbCrc,
}

impl GpControlOpcode {
    pub const fn code(self) -> u8 {
        match self {
            Self::Nop => 0,
            Self::Illegal => 1,
            Self::GpCrc => 2,
            Self::PbCrc => 3,
        }
    }

    pub const fn from_code(v: u8) -> Result<Self, SubmitError> {
        match v {
            0 => Ok(Self::Nop),
            1 => Ok(Self::Illegal),
            2 => Ok(Self::GpCrc),
            3 => Ok(Self::PbCrc),
            _ => Err(SubmitError::InvalidOpcode),
        }
    }
}

/// Decoded 8-byte GPFIFO entry (`NVC56F_GP_ENTRY`, `clc56f.h:266-284`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpEntryDesc {
    Fetch {
        address: u64,
        dword_count: u32,
        fetch_conditional: bool,
        sync_wait: bool,
        level: GpLevel,
        priv_bit: bool,
    },
    Control {
        opcode: GpControlOpcode,
        operand: u32,
        sync_wait: bool,
        level: GpLevel,
        priv_bit: bool,
    },
}

pub fn encode_gp_entry(desc: GpEntryDesc) -> Result<u64, SubmitError> {
    match desc {
        GpEntryDesc::Fetch {
            address,
            dword_count,
            fetch_conditional,
            sync_wait,
            level,
            priv_bit,
        } => {
            if (address & 3) != 0 {
                return Err(SubmitError::Alignment);
            }
            if dword_count == 0 || dword_count > GP_ENTRY1_LENGTH_MASK {
                return Err(SubmitError::LengthOverflow);
            }
            let byte_len = u64::from(dword_count) * 4;
            let end = address
                .checked_add(byte_len - 1)
                .ok_or(SubmitError::AddressOutOfRange)?;
            if end >= GP_ENTRY_VA_LIMIT {
                return Err(SubmitError::AddressOutOfRange);
            }
            let w0 = (((address >> GP_ENTRY0_GET_SHIFT) as u32) & GP_ENTRY0_GET_MASK)
                << GP_ENTRY0_GET_SHIFT
                | u32::from(fetch_conditional);
            let w1 = (((address >> 32) as u32) & GP_ENTRY1_GET_HI_MASK)
                | (u32::from(priv_bit) << GP_ENTRY1_PRIV_BIT)
                | (u32::from(level == GpLevel::Subroutine) << GP_ENTRY1_LEVEL_BIT)
                | (dword_count << GP_ENTRY1_LENGTH_SHIFT)
                | (u32::from(sync_wait) << GP_ENTRY1_SYNC_BIT);
            Ok(u64::from(w0) | (u64::from(w1) << 32))
        }
        GpEntryDesc::Control {
            opcode,
            operand,
            sync_wait,
            level,
            priv_bit,
        } => {
            let w0 = operand;
            let w1 = u32::from(opcode.code())
                | (u32::from(priv_bit) << GP_ENTRY1_PRIV_BIT)
                | (u32::from(level == GpLevel::Subroutine) << GP_ENTRY1_LEVEL_BIT)
                | (u32::from(sync_wait) << GP_ENTRY1_SYNC_BIT);
            Ok(u64::from(w0) | (u64::from(w1) << 32))
        }
    }
}

pub fn decode_gp_entry(raw: u64) -> Result<GpEntryDesc, SubmitError> {
    let w0 = raw as u32;
    let w1 = (raw >> 32) as u32;
    let dword_count = (w1 >> GP_ENTRY1_LENGTH_SHIFT) & GP_ENTRY1_LENGTH_MASK;
    let sync_wait = (w1 & (1u32 << GP_ENTRY1_SYNC_BIT)) != 0;
    let level = if (w1 & (1u32 << GP_ENTRY1_LEVEL_BIT)) != 0 {
        GpLevel::Subroutine
    } else {
        GpLevel::Main
    };
    let priv_bit = (w1 & (1u32 << GP_ENTRY1_PRIV_BIT)) != 0;

    if dword_count == 0 {
        let op = GpControlOpcode::from_code((w1 & GP_ENTRY1_GET_HI_MASK) as u8)?;
        return Ok(GpEntryDesc::Control {
            opcode: op,
            operand: w0,
            sync_wait,
            level,
            priv_bit,
        });
    }

    let addr_lo = u64::from(w0 & !3u32);
    let addr_hi = u64::from(w1 & GP_ENTRY1_GET_HI_MASK) << 32;
    let address = addr_lo | addr_hi;
    let fetch_conditional = (w0 & (1u32 << GP_ENTRY0_FETCH_BIT)) != 0;
    Ok(GpEntryDesc::Fetch {
        address,
        dword_count,
        fetch_conditional,
        sync_wait,
        level,
        priv_bit,
    })
}

/// USERD GP_GET / GP_PUT circular ring state (`clc56f.h:61-62`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserdGpState {
    pub gp_get: u32,
    pub gp_put: u32,
    pub ring_entries: u32,
}

impl UserdGpState {
    pub fn new(gp_get: u32, gp_put: u32, ring_entries: u32) -> Result<Self, SubmitError> {
        if ring_entries < 2 || !ring_entries.is_power_of_two() {
            return Err(SubmitError::InvalidArgument);
        }
        if gp_get >= ring_entries || gp_put >= ring_entries {
            return Err(SubmitError::InvalidArgument);
        }
        Ok(Self {
            gp_get,
            gp_put,
            ring_entries,
        })
    }

    pub const fn pending_entries(self) -> u32 {
        self.gp_put.wrapping_sub(self.gp_get) & (self.ring_entries - 1)
    }

    pub const fn free_slots(self) -> u32 {
        // Reserve 1 slot so GP_PUT == GP_GET uniquely identifies an empty ring.
        (self.ring_entries - 1) - self.pending_entries()
    }

    pub const fn is_empty(self) -> bool {
        self.gp_put == self.gp_get
    }
}

/// Pushbuffer method header encoding (`NVC56F_DMA_*`, `clc56f.h:287-361`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DmaHeader {
    Incr {
        method_offset: u32,
        subchannel: u8,
        count: u16,
    },
    NonIncr {
        method_offset: u32,
        subchannel: u8,
        count: u16,
    },
    OneInc {
        method_offset: u32,
        subchannel: u8,
        count: u16,
    },
    Immd {
        method_offset: u32,
        subchannel: u8,
        data: u16,
    },
    Nop,
    EndPbSegment,
}

pub fn encode_dma_header(hdr: DmaHeader) -> Result<u32, SubmitError> {
    let encode_counted =
        |sec_op: u32, method_offset: u32, subchannel: u8, count: u16| -> Result<u32, SubmitError> {
            if (method_offset & 3) != 0 {
                return Err(SubmitError::Alignment);
            }
            let word_addr = method_offset >> 2;
            if word_addr > DMA_METHOD_ADDR_MASK || u32::from(subchannel) > DMA_SUBCHANNEL_MASK {
                return Err(SubmitError::AddressOutOfRange);
            }
            if count == 0 || u32::from(count) > DMA_COUNT_MASK {
                return Err(SubmitError::LengthOverflow);
            }
            Ok((sec_op << DMA_SEC_OP_SHIFT)
                | (u32::from(count) << DMA_COUNT_SHIFT)
                | (u32::from(subchannel) << DMA_SUBCHANNEL_SHIFT)
                | word_addr)
        };

    match hdr {
        DmaHeader::Incr {
            method_offset,
            subchannel,
            count,
        } => encode_counted(DMA_SEC_OP_INCR, method_offset, subchannel, count),
        DmaHeader::NonIncr {
            method_offset,
            subchannel,
            count,
        } => encode_counted(DMA_SEC_OP_NON_INCR, method_offset, subchannel, count),
        DmaHeader::OneInc {
            method_offset,
            subchannel,
            count,
        } => encode_counted(DMA_SEC_OP_ONE_INC, method_offset, subchannel, count),
        DmaHeader::Immd {
            method_offset,
            subchannel,
            data,
        } => {
            if (method_offset & 3) != 0 {
                return Err(SubmitError::Alignment);
            }
            let word_addr = method_offset >> 2;
            if word_addr > DMA_METHOD_ADDR_MASK || u32::from(subchannel) > DMA_SUBCHANNEL_MASK {
                return Err(SubmitError::AddressOutOfRange);
            }
            if u32::from(data) > DMA_COUNT_MASK {
                return Err(SubmitError::LengthOverflow);
            }
            Ok((DMA_SEC_OP_IMMD << DMA_SEC_OP_SHIFT)
                | (u32::from(data) << DMA_COUNT_SHIFT)
                | (u32::from(subchannel) << DMA_SUBCHANNEL_SHIFT)
                | word_addr)
        }
        DmaHeader::Nop => Ok(DMA_WORD_NOP),
        DmaHeader::EndPbSegment => Ok(DMA_WORD_END_PB_SEG),
    }
}

pub fn decode_dma_header(word: u32) -> Result<DmaHeader, SubmitError> {
    if word == DMA_WORD_NOP {
        return Ok(DmaHeader::Nop);
    }
    let sec_op = word >> DMA_SEC_OP_SHIFT;
    let method_offset = (word & DMA_METHOD_ADDR_MASK) << 2;
    let subchannel = ((word >> DMA_SUBCHANNEL_SHIFT) & DMA_SUBCHANNEL_MASK) as u8;
    let val = ((word >> DMA_COUNT_SHIFT) & DMA_COUNT_MASK) as u16;
    match sec_op {
        DMA_SEC_OP_INCR if val > 0 => Ok(DmaHeader::Incr {
            method_offset,
            subchannel,
            count: val,
        }),
        DMA_SEC_OP_NON_INCR if val > 0 => Ok(DmaHeader::NonIncr {
            method_offset,
            subchannel,
            count: val,
        }),
        DMA_SEC_OP_ONE_INC if val > 0 => Ok(DmaHeader::OneInc {
            method_offset,
            subchannel,
            count: val,
        }),
        DMA_SEC_OP_IMMD => Ok(DmaHeader::Immd {
            method_offset,
            subchannel,
            data: val,
        }),
        DMA_SEC_OP_END_PB_SEG => Ok(DmaHeader::EndPbSegment),
        _ => Err(SubmitError::InvalidOpcode),
    }
}

/// Encodes a 32-bit host channel semaphore release using `NVC56F_SEMAPHOREA..D`
/// (`0x10..0x1c`, `clc56f.h:76-97`): `[INCR header (count=4), addr_hi, addr_lo, payload, sem_d]`.
pub fn encode_host_semaphore_release_abcd(
    sem_gpu_va: u64,
    payload: u32,
    wfi: bool,
    subchannel: u8,
) -> Result<[u32; 5], SubmitError> {
    if (sem_gpu_va & 3) != 0 {
        return Err(SubmitError::Alignment);
    }
    if sem_gpu_va >= GP_ENTRY_VA_LIMIT {
        return Err(SubmitError::AddressOutOfRange);
    }
    let hdr = encode_dma_header(DmaHeader::Incr {
        method_offset: NVC56F_SEMAPHOREA,
        subchannel,
        count: 4,
    })?;
    let sem_a = ((sem_gpu_va >> 32) as u32) & 0xff;
    let sem_b = (sem_gpu_va as u32) & !3u32;
    let mut sem_d = NVC56F_SEMAPHORED_OP_RELEASE | (1u32 << NVC56F_SEMAPHORED_SIZE_4BYTE_BIT);
    if !wfi {
        sem_d |= 1u32 << NVC56F_SEMAPHORED_WFI_DIS_BIT;
    }
    Ok([hdr, sem_a, sem_b, payload, sem_d])
}

/// Encodes a 64-bit host channel semaphore release using `NVC56F_SEM_ADDR_LO..SEM_EXECUTE`
/// (`0x5c..0x6c`, `clc56f.h:206-234`): `[INCR header (count=5), addr_lo, addr_hi, pay_lo, pay_hi, exec]`.
pub fn encode_host_sem_release_64(
    sem_gpu_va: u64,
    payload: u64,
    wfi: bool,
    timestamp: bool,
    subchannel: u8,
) -> Result<[u32; 6], SubmitError> {
    if (sem_gpu_va & 3) != 0 {
        return Err(SubmitError::Alignment);
    }
    if sem_gpu_va >= GP_ENTRY_VA_LIMIT {
        return Err(SubmitError::AddressOutOfRange);
    }
    let hdr = encode_dma_header(DmaHeader::Incr {
        method_offset: NVC56F_SEM_ADDR_LO,
        subchannel,
        count: 5,
    })?;
    let addr_lo = (sem_gpu_va as u32) & !3u32;
    let addr_hi = ((sem_gpu_va >> 32) as u32) & 0xff;
    let mut exec = NVC56F_SEM_EXECUTE_OP_RELEASE | (1u32 << NVC56F_SEM_EXECUTE_SIZE_64BIT_BIT);
    if wfi {
        exec |= 1u32 << NVC56F_SEM_EXECUTE_WFI_EN_BIT;
    }
    if timestamp {
        exec |= 1u32 << NVC56F_SEM_EXECUTE_TIMESTAMP_BIT;
    }
    Ok([
        hdr,
        addr_lo,
        addr_hi,
        payload as u32,
        (payload >> 32) as u32,
        exec,
    ])
}

/// Encodes `NVC6B5_SET_SEMAPHORE_{A,B,PAYLOAD}` (`0x240..0x248`, `clc6b5.h:39-44`): 4 dwords.
pub fn encode_ce_semaphore_setup(
    sem_gpu_va: u64,
    payload: u32,
    subchannel: u8,
) -> Result<[u32; 4], SubmitError> {
    if (sem_gpu_va & 3) != 0 {
        return Err(SubmitError::Alignment);
    }
    if sem_gpu_va >= (1u64 << 49) {
        return Err(SubmitError::AddressOutOfRange);
    }
    let hdr = encode_dma_header(DmaHeader::Incr {
        method_offset: NVC6B5_SET_SEMAPHORE_A,
        subchannel,
        count: 3,
    })?;
    let sem_a = ((sem_gpu_va >> 32) as u32) & 0x1_ffff;
    let sem_b = sem_gpu_va as u32;
    Ok([hdr, sem_a, sem_b, payload])
}

// ---------------------------------------------------------------------------
// Wrap-safe 32-bit and 64-bit monotonic fence comparison
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FenceWidth {
    Bits32,
    Bits64,
}

/// Returns `true` iff `a <= b` in modular wrap-safe 32-bit order (`b - a < 2^31`).
pub const fn fence_le_u32(a: u32, b: u32) -> bool {
    b.wrapping_sub(a) < 0x8000_0000
}

/// Returns `true` iff `a < b` in modular wrap-safe 32-bit order.
pub const fn fence_lt_u32(a: u32, b: u32) -> bool {
    a != b && fence_le_u32(a, b)
}

/// Returns `true` iff `a <= b` in modular wrap-safe 64-bit order (`b - a < 2^63`).
pub const fn fence_le_u64(a: u64, b: u64) -> bool {
    b.wrapping_sub(a) < (1u64 << 63)
}

/// Returns `true` iff `a < b` in modular wrap-safe 64-bit order.
pub const fn fence_lt_u64(a: u64, b: u64) -> bool {
    a != b && fence_le_u64(a, b)
}

pub const fn fence_le(width: FenceWidth, a: u64, b: u64) -> bool {
    match width {
        FenceWidth::Bits32 => fence_le_u32(a as u32, b as u32),
        FenceWidth::Bits64 => fence_le_u64(a, b),
    }
}

pub const fn fence_lt(width: FenceWidth, a: u64, b: u64) -> bool {
    match width {
        FenceWidth::Bits32 => fence_lt_u32(a as u32, b as u32),
        FenceWidth::Bits64 => fence_lt_u64(a, b),
    }
}

// ---------------------------------------------------------------------------
// (2) Deterministic Per-Context Ring Model over Caller Arena
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RingConfig {
    pub chid: u16,
    pub runlist_id: u16,
    pub node_ordinal: u16,
    pub engine_ordinal: u16,
    pub ring_entries: u32,
    pub gpfifo_gpu_va: u64,
    pub pb_arena_gpu_va: u64,
    pub pb_arena_dwords: u32,
    pub sem_gpu_va: u64,
    pub fence_width: FenceWidth,
    pub host_subchannel: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct InFlightEntry {
    valid: bool,
    fence_id: u64,
    gp_end: u32,
    pb_end_dword: u32,
}

impl InFlightEntry {
    const fn empty() -> Self {
        Self {
            valid: false,
            fence_id: 0,
            gp_end: 0,
            pb_end_dword: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RingWrite {
    None,
    PushbufferWord {
        dword_index: u32,
        byte_offset: u64,
        value: u32,
    },
    GpEntry {
        gp_index: u32,
        byte_offset: u64,
        entry: u64,
    },
    UserdGpPut {
        reg_offset: u64,
        value: u32,
    },
    Doorbell {
        reg_offset: u32,
        token: u32,
    },
}

pub struct SubmitPlan {
    pub writes: [RingWrite; MAX_SUBMIT_WRITES],
    pub len: usize,
}

impl SubmitPlan {
    pub const fn empty() -> Self {
        Self {
            writes: [RingWrite::None; MAX_SUBMIT_WRITES],
            len: 0,
        }
    }

    pub fn clear(&mut self) {
        self.writes.fill(RingWrite::None);
        self.len = 0;
    }

    pub fn push(&mut self, w: RingWrite) -> Result<(), SubmitError> {
        let slot = self
            .writes
            .get_mut(self.len)
            .ok_or(SubmitError::PlanCapacityExceeded)?;
        *slot = w;
        self.len += 1;
        Ok(())
    }

    pub fn as_slice(&self) -> &[RingWrite] {
        self.writes.get(..self.len).unwrap_or(&[])
    }
}

pub fn encode_submit_plan(plan: &SubmitPlan, out: &mut [u8]) -> Result<usize, SubmitError> {
    let mut off = 0usize;
    let w_u8 = |buf: &mut [u8], o: &mut usize, v: u8| -> Result<(), SubmitError> {
        let s = buf.get_mut(*o).ok_or(SubmitError::BufferTooSmall)?;
        *s = v;
        *o += 1;
        Ok(())
    };
    let w_u32 = |buf: &mut [u8], o: &mut usize, v: u32| -> Result<(), SubmitError> {
        let end = o.checked_add(4).ok_or(SubmitError::BufferTooSmall)?;
        let s = buf.get_mut(*o..end).ok_or(SubmitError::BufferTooSmall)?;
        s.copy_from_slice(&v.to_le_bytes());
        *o = end;
        Ok(())
    };
    let w_u64 = |buf: &mut [u8], o: &mut usize, v: u64| -> Result<(), SubmitError> {
        let end = o.checked_add(8).ok_or(SubmitError::BufferTooSmall)?;
        let s = buf.get_mut(*o..end).ok_or(SubmitError::BufferTooSmall)?;
        s.copy_from_slice(&v.to_le_bytes());
        *o = end;
        Ok(())
    };

    w_u32(out, &mut off, plan.len as u32)?;
    for w in plan.as_slice() {
        match *w {
            RingWrite::None => w_u8(out, &mut off, 0)?,
            RingWrite::PushbufferWord {
                dword_index,
                byte_offset,
                value,
            } => {
                w_u8(out, &mut off, 1)?;
                w_u32(out, &mut off, dword_index)?;
                w_u64(out, &mut off, byte_offset)?;
                w_u32(out, &mut off, value)?;
            }
            RingWrite::GpEntry {
                gp_index,
                byte_offset,
                entry,
            } => {
                w_u8(out, &mut off, 2)?;
                w_u32(out, &mut off, gp_index)?;
                w_u64(out, &mut off, byte_offset)?;
                w_u64(out, &mut off, entry)?;
            }
            RingWrite::UserdGpPut { reg_offset, value } => {
                w_u8(out, &mut off, 3)?;
                w_u64(out, &mut off, reg_offset)?;
                w_u32(out, &mut off, value)?;
            }
            RingWrite::Doorbell { reg_offset, token } => {
                w_u8(out, &mut off, 4)?;
                w_u32(out, &mut off, reg_offset)?;
                w_u32(out, &mut off, token)?;
            }
        }
    }
    Ok(off)
}

/// Deterministic per-context GPFIFO + pushbuffer-stub submission ring.
pub struct ContextRingModel {
    configured: bool,
    config: RingConfig,
    gp_get: u32,
    gp_put: u32,
    pb_get_dword: u32,
    pb_put_dword: u32,
    has_submitted: bool,
    has_completed: bool,
    last_submitted_fence: u64,
    last_completed_fence: u64,
    in_flight: [InFlightEntry; MAX_IN_FLIGHT_FENCES],
    in_flight_head: usize,
    in_flight_count: usize,
}

impl ContextRingModel {
    pub const fn empty() -> Self {
        Self {
            configured: false,
            config: RingConfig {
                chid: 0,
                runlist_id: 0,
                node_ordinal: 0,
                engine_ordinal: 0,
                ring_entries: 2,
                gpfifo_gpu_va: 0,
                pb_arena_gpu_va: 0,
                pb_arena_dwords: 0,
                sem_gpu_va: 0,
                fence_width: FenceWidth::Bits32,
                host_subchannel: 0,
            },
            gp_get: 0,
            gp_put: 0,
            pb_get_dword: 0,
            pb_put_dword: 0,
            has_submitted: false,
            has_completed: false,
            last_submitted_fence: 0,
            last_completed_fence: 0,
            in_flight: [InFlightEntry::empty(); MAX_IN_FLIGHT_FENCES],
            in_flight_head: 0,
            in_flight_count: 0,
        }
    }

    pub fn init(&mut self, cfg: RingConfig) -> Result<(), SubmitError> {
        if cfg.ring_entries < 2
            || (cfg.ring_entries as usize) > MAX_RING_ENTRIES
            || !cfg.ring_entries.is_power_of_two()
        {
            return Err(SubmitError::InvalidArgument);
        }
        if (cfg.gpfifo_gpu_va & 7) != 0
            || (cfg.pb_arena_gpu_va & 3) != 0
            || (cfg.sem_gpu_va & 3) != 0
        {
            return Err(SubmitError::Alignment);
        }
        let gpfifo_bytes = u64::from(cfg.ring_entries) * 8;
        let pb_bytes = u64::from(cfg.pb_arena_dwords) * 4;
        if cfg.pb_arena_dwords < 16 {
            return Err(SubmitError::InvalidArgument);
        }
        if cfg
            .gpfifo_gpu_va
            .checked_add(gpfifo_bytes)
            .is_none_or(|e| e > GP_ENTRY_VA_LIMIT)
            || cfg
                .pb_arena_gpu_va
                .checked_add(pb_bytes)
                .is_none_or(|e| e > GP_ENTRY_VA_LIMIT)
            || cfg.sem_gpu_va >= GP_ENTRY_VA_LIMIT
            || u32::from(cfg.host_subchannel) > DMA_SUBCHANNEL_MASK
        {
            return Err(SubmitError::AddressOutOfRange);
        }
        self.configured = true;
        self.config = cfg;
        self.reset_ring();
        Ok(())
    }

    pub fn reset_ring(&mut self) {
        self.gp_get = 0;
        self.gp_put = 0;
        self.pb_get_dword = 0;
        self.pb_put_dword = 0;
        self.has_submitted = false;
        self.has_completed = false;
        self.last_submitted_fence = 0;
        self.last_completed_fence = 0;
        self.in_flight.fill(InFlightEntry::empty());
        self.in_flight_head = 0;
        self.in_flight_count = 0;
    }

    pub fn userd_state(&self) -> Result<UserdGpState, SubmitError> {
        if !self.configured {
            return Err(SubmitError::ContextNotFound);
        }
        UserdGpState::new(self.gp_get, self.gp_put, self.config.ring_entries)
    }

    pub const fn in_flight_count(&self) -> usize {
        self.in_flight_count
    }

    pub const fn last_submitted_fence(&self) -> u64 {
        self.last_submitted_fence
    }

    pub const fn last_completed_fence(&self) -> u64 {
        self.last_completed_fence
    }

    fn pb_free_contiguous(&self, needed_dwords: u32) -> Result<(u32, u32), SubmitError> {
        let cap = self.config.pb_arena_dwords;
        if needed_dwords >= cap {
            return Err(SubmitError::PushbufferFull);
        }
        if self.pb_put_dword >= self.pb_get_dword {
            let tail = cap - self.pb_put_dword;
            if tail >= needed_dwords {
                // Keep 1 sentinel dword when pb_get == 0 so put==get means empty.
                if self.pb_get_dword == 0 && self.pb_put_dword + needed_dwords == cap {
                    return Err(SubmitError::PushbufferFull);
                }
                return Ok((self.pb_put_dword, (self.pb_put_dword + needed_dwords) % cap));
            }
            // Wrap to 0; need [0 .. needed_dwords) strictly below pb_get_dword.
            if self.pb_get_dword > needed_dwords {
                return Ok((0, needed_dwords));
            }
            Err(SubmitError::PushbufferFull)
        } else {
            // pb_put < pb_get: keep at least 1 empty dword.
            let avail = self.pb_get_dword - self.pb_put_dword - 1;
            if avail >= needed_dwords {
                Ok((self.pb_put_dword, self.pb_put_dword + needed_dwords))
            } else {
                Err(SubmitError::PushbufferFull)
            }
        }
    }

    /// Submits a DMA buffer `(dma_va, dma_bytes)` with `fence_id` and records the
    /// exact ordered writes (semaphore pushbuffer dwords, GP entries, `GP_PUT` bump,
    /// and doorbell token) into `plan_out`. Atomic on error.
    pub fn submit_dma(
        &mut self,
        dma_va: u64,
        dma_bytes: u32,
        fence_id: u64,
        plan_out: &mut SubmitPlan,
    ) -> Result<(), SubmitError> {
        plan_out.clear();
        if !self.configured {
            return Err(SubmitError::ContextNotFound);
        }
        if (dma_va & 3) != 0 || (dma_bytes & 3) != 0 {
            return Err(SubmitError::Alignment);
        }
        if self.has_submitted
            && !fence_lt(self.config.fence_width, self.last_submitted_fence, fence_id)
        {
            return Err(SubmitError::FenceNotMonotonic);
        }
        if self.in_flight_count >= MAX_IN_FLIGHT_FENCES {
            return Err(SubmitError::RingFull);
        }

        let has_dma = dma_bytes > 0;
        let needed_gp = if has_dma { 2u32 } else { 1u32 };
        let userd = self.userd_state()?;
        if userd.free_slots() < needed_gp {
            return Err(SubmitError::RingFull);
        }

        // Encode DMA GP entry first to validate address/length before touching state.
        let dma_gp = if has_dma {
            Some(encode_gp_entry(GpEntryDesc::Fetch {
                address: dma_va,
                dword_count: dma_bytes / 4,
                fetch_conditional: false,
                sync_wait: false,
                level: GpLevel::Main,
                priv_bit: false,
            })?)
        } else {
            None
        };

        // Reserve contiguous pushbuffer dwords for the fence-release semaphore stub.
        let sem_dwords: [u32; 6];
        let sem_len: usize;
        match self.config.fence_width {
            FenceWidth::Bits32 => {
                let words = encode_host_semaphore_release_abcd(
                    self.config.sem_gpu_va,
                    fence_id as u32,
                    true,
                    self.config.host_subchannel,
                )?;
                sem_dwords = [words[0], words[1], words[2], words[3], words[4], 0];
                sem_len = 5;
            }
            FenceWidth::Bits64 => {
                sem_dwords = encode_host_sem_release_64(
                    self.config.sem_gpu_va,
                    fence_id,
                    true,
                    false,
                    self.config.host_subchannel,
                )?;
                sem_len = 6;
            }
        }
        let (pb_start, pb_next) = self.pb_free_contiguous(sem_len as u32)?;
        let sem_stub_va = self.config.pb_arena_gpu_va + u64::from(pb_start) * 4;
        let sem_gp = encode_gp_entry(GpEntryDesc::Fetch {
            address: sem_stub_va,
            dword_count: sem_len as u32,
            fetch_conditional: false,
            sync_wait: true,
            level: GpLevel::Main,
            priv_bit: false,
        })?;

        // Emit pushbuffer words.
        let mut i = 0usize;
        while i < sem_len {
            let dw_idx = pb_start + i as u32;
            let val = sem_dwords.get(i).copied().unwrap_or(0);
            plan_out.push(RingWrite::PushbufferWord {
                dword_index: dw_idx,
                byte_offset: u64::from(dw_idx) * 4,
                value: val,
            })?;
            i += 1;
        }

        // Emit GPFIFO entries.
        let mask = self.config.ring_entries - 1;
        let mut cur_gp = self.gp_put;
        if let Some(entry) = dma_gp {
            plan_out.push(RingWrite::GpEntry {
                gp_index: cur_gp,
                byte_offset: u64::from(cur_gp) * 8,
                entry,
            })?;
            cur_gp = (cur_gp + 1) & mask;
        }
        plan_out.push(RingWrite::GpEntry {
            gp_index: cur_gp,
            byte_offset: u64::from(cur_gp) * 8,
            entry: sem_gp,
        })?;
        let new_gp_put = (cur_gp + 1) & mask;

        // Emit USERD GP_PUT and doorbell.
        plan_out.push(RingWrite::UserdGpPut {
            reg_offset: USERD_GP_PUT_OFFSET,
            value: new_gp_put,
        })?;
        let token =
            (u32::from(self.config.runlist_id) << 16) | u32::from(self.config.chid & 0x0fff);
        plan_out.push(RingWrite::Doorbell {
            reg_offset: NV_VF_DOORBELL_BAR0_OFFSET,
            token,
        })?;

        // Commit state mutations after plan succeeds.
        let tail_slot = (self.in_flight_head + self.in_flight_count) % MAX_IN_FLIGHT_FENCES;
        if let Some(slot) = self.in_flight.get_mut(tail_slot) {
            *slot = InFlightEntry {
                valid: true,
                fence_id,
                gp_end: new_gp_put,
                pb_end_dword: pb_next,
            };
        }
        self.in_flight_count += 1;
        self.gp_put = new_gp_put;
        self.pb_put_dword = pb_next;
        self.has_submitted = true;
        self.last_submitted_fence = fence_id;

        Ok(())
    }

    /// Monotonically retires completed entries up to `completed_fence` (wrap-safe).
    /// Returns the number of retired submissions.
    pub fn retire(&mut self, completed_fence: u64) -> usize {
        if !self.configured {
            return 0;
        }
        if self.has_completed
            && !fence_lt(
                self.config.fence_width,
                self.last_completed_fence,
                completed_fence,
            )
        {
            return 0;
        }
        let mut retired = 0usize;
        while self.in_flight_count > 0 {
            let head_entry = self
                .in_flight
                .get(self.in_flight_head)
                .copied()
                .unwrap_or_else(InFlightEntry::empty);
            if !head_entry.valid
                || !fence_le(
                    self.config.fence_width,
                    head_entry.fence_id,
                    completed_fence,
                )
            {
                break;
            }
            self.gp_get = head_entry.gp_end;
            self.pb_get_dword = head_entry.pb_end_dword;
            self.last_completed_fence = head_entry.fence_id;
            self.has_completed = true;
            if let Some(slot) = self.in_flight.get_mut(self.in_flight_head) {
                *slot = InFlightEntry::empty();
            }
            self.in_flight_head = (self.in_flight_head + 1) % MAX_IN_FLIGHT_FENCES;
            self.in_flight_count -= 1;
            retired += 1;
        }
        if !self.has_completed
            || fence_lt(
                self.config.fence_width,
                self.last_completed_fence,
                completed_fence,
            )
        {
            self.last_completed_fence = completed_fence;
            self.has_completed = true;
        }
        retired
    }
}

impl Default for ContextRingModel {
    fn default() -> Self {
        Self::empty()
    }
}

// ---------------------------------------------------------------------------
// (3) Interrupt, QueryCurrentFence, Preemption & TDR Reset Model
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FenceObservation {
    pub node_ordinal: u16,
    pub engine_ordinal: u16,
    pub observed_fence: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DmaInterruptNotify {
    None,
    /// `DXGK_INTERRUPT_DMA_COMPLETED` (`dxgk.rs:3612`).
    DmaCompleted {
        node_ordinal: u16,
        engine_ordinal: u16,
        fence_id: u64,
    },
    /// `DXGK_INTERRUPT_DMA_PREEMPTED` (`dxgk.rs:4740`).
    DmaPreempted {
        preemption_fence_id: u64,
        last_completed_fence_id: u64,
        node_ordinal: u16,
        engine_ordinal: u16,
    },
}

pub struct NotificationList {
    pub events: [DmaInterruptNotify; MAX_NOTIFY_EVENTS],
    pub len: usize,
    pub queue_dpc: bool,
}

impl NotificationList {
    pub const fn empty() -> Self {
        Self {
            events: [DmaInterruptNotify::None; MAX_NOTIFY_EVENTS],
            len: 0,
            queue_dpc: false,
        }
    }

    pub fn clear(&mut self) {
        self.events.fill(DmaInterruptNotify::None);
        self.len = 0;
        self.queue_dpc = false;
    }

    pub fn push(&mut self, ev: DmaInterruptNotify) -> Result<(), SubmitError> {
        let slot = self
            .events
            .get_mut(self.len)
            .ok_or(SubmitError::PlanCapacityExceeded)?;
        *slot = ev;
        self.len += 1;
        self.queue_dpc = true;
        Ok(())
    }

    pub fn as_slice(&self) -> &[DmaInterruptNotify] {
        self.events.get(..self.len).unwrap_or(&[])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreemptState {
    Idle,
    Requested {
        preemption_fence_id: u64,
        engine_ordinal: u16,
        requested_tick: u64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineProgressSnapshot {
    pub node_ordinal: u16,
    pub engine_ordinal: u16,
    pub chid: u16,
    pub runlist_id: u16,
    pub gp_get: u32,
    pub gp_put: u32,
    pub completed_fence: u64,
    pub submitted_fence: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HangVerdict {
    Healthy,
    Hung {
        node_ordinal: u16,
        engine_ordinal: u16,
        chid: u16,
        stalled_ticks: u64,
        stuck_gp_get: u32,
        gp_put: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TdrResetStep {
    None,
    DisableRunlistDoorbell {
        runlist_id: u16,
    },
    StopChannel {
        chid: u16,
    },
    PreemptRunlist {
        runlist_id: u16,
    },
    ResetEngine {
        node_ordinal: u16,
    },
    FailFence {
        node_ordinal: u16,
        engine_ordinal: u16,
        fence_id: u64,
    },
    SynthesizeCompletion {
        node_ordinal: u16,
        engine_ordinal: u16,
        fence_id: u64,
    },
    ReinitChannelRing {
        chid: u16,
    },
    MarkRestartReady,
}

pub struct TdrResetPlan {
    pub steps: [TdrResetStep; MAX_TDR_STEPS],
    pub len: usize,
}

impl TdrResetPlan {
    pub const fn empty() -> Self {
        Self {
            steps: [TdrResetStep::None; MAX_TDR_STEPS],
            len: 0,
        }
    }

    pub fn clear(&mut self) {
        self.steps.fill(TdrResetStep::None);
        self.len = 0;
    }

    pub fn push(&mut self, step: TdrResetStep) -> Result<(), SubmitError> {
        let slot = self
            .steps
            .get_mut(self.len)
            .ok_or(SubmitError::PlanCapacityExceeded)?;
        *slot = step;
        self.len += 1;
        Ok(())
    }

    pub fn as_slice(&self) -> &[TdrResetStep] {
        self.steps.get(..self.len).unwrap_or(&[])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NodeSchedState {
    fence_width: FenceWidth,
    has_submitted: bool,
    has_notified: bool,
    last_submitted_fence: u64,
    last_notified_fence: u64,
    preempt: PreemptState,
    // Watchdog progress state:
    armed: bool,
    last_progress_tick: u64,
    last_gp_get: u32,
    last_obs_fence: u64,
}

impl NodeSchedState {
    const fn new() -> Self {
        Self {
            fence_width: FenceWidth::Bits32,
            has_submitted: false,
            has_notified: false,
            last_submitted_fence: 0,
            last_notified_fence: 0,
            preempt: PreemptState::Idle,
            armed: false,
            last_progress_tick: 0,
            last_gp_get: 0,
            last_obs_fence: 0,
        }
    }
}

pub struct SchedulerModel {
    nodes: [NodeSchedState; MAX_NODES],
    tdr_in_progress: bool,
}

impl SchedulerModel {
    pub const fn new() -> Self {
        Self {
            nodes: [NodeSchedState::new(); MAX_NODES],
            tdr_in_progress: false,
        }
    }

    pub fn set_node_fence_width(
        &mut self,
        node_ordinal: u16,
        width: FenceWidth,
    ) -> Result<(), SubmitError> {
        let n = self
            .nodes
            .get_mut(usize::from(node_ordinal))
            .ok_or(SubmitError::UnknownNode)?;
        n.fence_width = width;
        Ok(())
    }

    pub fn note_submitted(&mut self, node_ordinal: u16, fence_id: u64) -> Result<(), SubmitError> {
        let n = self
            .nodes
            .get_mut(usize::from(node_ordinal))
            .ok_or(SubmitError::UnknownNode)?;
        if !n.has_submitted || fence_lt(n.fence_width, n.last_submitted_fence, fence_id) {
            n.last_submitted_fence = fence_id;
            n.has_submitted = true;
        }
        Ok(())
    }

    /// Pure `DdiQueryCurrentFence` model: returns monotonic, wrap-safe current fence.
    pub fn query_current_fence(
        &mut self,
        node_ordinal: u16,
        observed_fence_mem: u64,
    ) -> Result<u64, SubmitError> {
        let n = self
            .nodes
            .get_mut(usize::from(node_ordinal))
            .ok_or(SubmitError::UnknownNode)?;
        let capped = if n.has_submitted
            && fence_lt(n.fence_width, n.last_submitted_fence, observed_fence_mem)
        {
            n.last_submitted_fence
        } else {
            observed_fence_mem
        };
        if !n.has_notified || fence_lt(n.fence_width, n.last_notified_fence, capped) {
            n.last_notified_fence = capped;
            n.has_notified = true;
        }
        Ok(n.last_notified_fence)
    }

    /// Evaluates observed fence memory values and produces `DXGK_INTERRUPT_DMA_COMPLETED`
    /// notifications without duplicating stale or ahead-of-submitted fences (`dxgk.rs:5205-5211`).
    pub fn poll_dma_completions(
        &mut self,
        observations: &[FenceObservation],
        out: &mut NotificationList,
    ) -> Result<(), SubmitError> {
        out.clear();
        for obs in observations {
            let n = self
                .nodes
                .get_mut(usize::from(obs.node_ordinal))
                .ok_or(SubmitError::UnknownNode)?;
            if n.has_notified && fence_le(n.fence_width, obs.observed_fence, n.last_notified_fence)
            {
                continue;
            }
            if n.has_submitted
                && fence_lt(n.fence_width, n.last_submitted_fence, obs.observed_fence)
            {
                continue;
            }
            n.last_notified_fence = obs.observed_fence;
            n.has_notified = true;
            out.push(DmaInterruptNotify::DmaCompleted {
                node_ordinal: obs.node_ordinal,
                engine_ordinal: obs.engine_ordinal,
                fence_id: obs.observed_fence,
            })?;
        }
        Ok(())
    }

    pub fn request_preempt(
        &mut self,
        node_ordinal: u16,
        engine_ordinal: u16,
        preemption_fence_id: u64,
        now_tick: u64,
    ) -> Result<(), SubmitError> {
        let n = self
            .nodes
            .get_mut(usize::from(node_ordinal))
            .ok_or(SubmitError::UnknownNode)?;
        if !matches!(n.preempt, PreemptState::Idle) {
            return Err(SubmitError::PreemptBusy);
        }
        n.preempt = PreemptState::Requested {
            preemption_fence_id,
            engine_ordinal,
            requested_tick: now_tick,
        };
        Ok(())
    }

    pub fn complete_preempt(
        &mut self,
        node_ordinal: u16,
        out: &mut NotificationList,
    ) -> Result<(), SubmitError> {
        out.clear();
        let n = self
            .nodes
            .get_mut(usize::from(node_ordinal))
            .ok_or(SubmitError::UnknownNode)?;
        let PreemptState::Requested {
            preemption_fence_id,
            engine_ordinal,
            ..
        } = n.preempt
        else {
            return Err(SubmitError::NoPreemptPending);
        };
        n.preempt = PreemptState::Idle;
        out.push(DmaInterruptNotify::DmaPreempted {
            preemption_fence_id,
            last_completed_fence_id: n.last_notified_fence,
            node_ordinal,
            engine_ordinal,
        })
    }

    /// Evaluates injected-tick progress (`gp_get` and `completed_fence`).
    /// If work is pending and neither advances past `timeout_ticks`, reports `HangVerdict::Hung`.
    pub fn check_hang(
        &mut self,
        now_tick: u64,
        timeout_ticks: u64,
        snap: EngineProgressSnapshot,
    ) -> Result<HangVerdict, SubmitError> {
        let n = self
            .nodes
            .get_mut(usize::from(snap.node_ordinal))
            .ok_or(SubmitError::UnknownNode)?;
        let work_pending = snap.gp_get != snap.gp_put
            || fence_lt(n.fence_width, snap.completed_fence, snap.submitted_fence);
        if !work_pending || timeout_ticks == 0 {
            n.armed = false;
            n.last_progress_tick = now_tick;
            n.last_gp_get = snap.gp_get;
            n.last_obs_fence = snap.completed_fence;
            return Ok(HangVerdict::Healthy);
        }
        if !n.armed || snap.gp_get != n.last_gp_get || snap.completed_fence != n.last_obs_fence {
            n.armed = true;
            n.last_progress_tick = now_tick;
            n.last_gp_get = snap.gp_get;
            n.last_obs_fence = snap.completed_fence;
            return Ok(HangVerdict::Healthy);
        }
        let stalled = now_tick.saturating_sub(n.last_progress_tick);
        if stalled >= timeout_ticks {
            Ok(HangVerdict::Hung {
                node_ordinal: snap.node_ordinal,
                engine_ordinal: snap.engine_ordinal,
                chid: snap.chid,
                stalled_ticks: stalled,
                stuck_gp_get: snap.gp_get,
                gp_put: snap.gp_put,
            })
        } else {
            Ok(HangVerdict::Healthy)
        }
    }

    /// Builds a deterministic `DxgkDdiResetFromTimeout` recovery plan (no I/O).
    pub fn plan_tdr_reset(
        &mut self,
        snap: EngineProgressSnapshot,
        pending_fences: &[u64],
        plan_out: &mut TdrResetPlan,
    ) -> Result<(), SubmitError> {
        plan_out.clear();
        let n = self
            .nodes
            .get_mut(usize::from(snap.node_ordinal))
            .ok_or(SubmitError::UnknownNode)?;

        self.tdr_in_progress = true;
        n.armed = false;
        n.preempt = PreemptState::Idle;

        plan_out.push(TdrResetStep::DisableRunlistDoorbell {
            runlist_id: snap.runlist_id,
        })?;
        plan_out.push(TdrResetStep::StopChannel { chid: snap.chid })?;
        plan_out.push(TdrResetStep::PreemptRunlist {
            runlist_id: snap.runlist_id,
        })?;
        plan_out.push(TdrResetStep::ResetEngine {
            node_ordinal: snap.node_ordinal,
        })?;

        for &fid in pending_fences {
            plan_out.push(TdrResetStep::FailFence {
                node_ordinal: snap.node_ordinal,
                engine_ordinal: snap.engine_ordinal,
                fence_id: fid,
            })?;
        }
        if n.has_submitted && fence_lt(n.fence_width, n.last_notified_fence, n.last_submitted_fence)
        {
            let target_fence = n.last_submitted_fence;
            n.last_notified_fence = target_fence;
            n.has_notified = true;
            plan_out.push(TdrResetStep::SynthesizeCompletion {
                node_ordinal: snap.node_ordinal,
                engine_ordinal: snap.engine_ordinal,
                fence_id: target_fence,
            })?;
        }

        plan_out.push(TdrResetStep::ReinitChannelRing { chid: snap.chid })?;
        plan_out.push(TdrResetStep::MarkRestartReady)?;
        Ok(())
    }

    pub fn restart_from_timeout(&mut self) {
        self.tdr_in_progress = false;
    }

    pub const fn is_tdr_in_progress(&self) -> bool {
        self.tdr_in_progress
    }
}

impl Default for SchedulerModel {
    fn default() -> Self {
        Self::new()
    }
}

pub fn encode_tdr_plan(plan: &TdrResetPlan, out: &mut [u8]) -> Result<usize, SubmitError> {
    let mut off = 0usize;
    let w_u8 = |buf: &mut [u8], o: &mut usize, v: u8| -> Result<(), SubmitError> {
        let s = buf.get_mut(*o).ok_or(SubmitError::BufferTooSmall)?;
        *s = v;
        *o += 1;
        Ok(())
    };
    let w_u16 = |buf: &mut [u8], o: &mut usize, v: u16| -> Result<(), SubmitError> {
        let end = o.checked_add(2).ok_or(SubmitError::BufferTooSmall)?;
        let s = buf.get_mut(*o..end).ok_or(SubmitError::BufferTooSmall)?;
        s.copy_from_slice(&v.to_le_bytes());
        *o = end;
        Ok(())
    };
    let w_u32 = |buf: &mut [u8], o: &mut usize, v: u32| -> Result<(), SubmitError> {
        let end = o.checked_add(4).ok_or(SubmitError::BufferTooSmall)?;
        let s = buf.get_mut(*o..end).ok_or(SubmitError::BufferTooSmall)?;
        s.copy_from_slice(&v.to_le_bytes());
        *o = end;
        Ok(())
    };
    let w_u64 = |buf: &mut [u8], o: &mut usize, v: u64| -> Result<(), SubmitError> {
        let end = o.checked_add(8).ok_or(SubmitError::BufferTooSmall)?;
        let s = buf.get_mut(*o..end).ok_or(SubmitError::BufferTooSmall)?;
        s.copy_from_slice(&v.to_le_bytes());
        *o = end;
        Ok(())
    };

    w_u32(out, &mut off, plan.len as u32)?;
    for step in plan.as_slice() {
        match *step {
            TdrResetStep::None => w_u8(out, &mut off, 0)?,
            TdrResetStep::DisableRunlistDoorbell { runlist_id } => {
                w_u8(out, &mut off, 1)?;
                w_u16(out, &mut off, runlist_id)?;
            }
            TdrResetStep::StopChannel { chid } => {
                w_u8(out, &mut off, 2)?;
                w_u16(out, &mut off, chid)?;
            }
            TdrResetStep::PreemptRunlist { runlist_id } => {
                w_u8(out, &mut off, 3)?;
                w_u16(out, &mut off, runlist_id)?;
            }
            TdrResetStep::ResetEngine { node_ordinal } => {
                w_u8(out, &mut off, 4)?;
                w_u16(out, &mut off, node_ordinal)?;
            }
            TdrResetStep::FailFence {
                node_ordinal,
                engine_ordinal,
                fence_id,
            } => {
                w_u8(out, &mut off, 5)?;
                w_u16(out, &mut off, node_ordinal)?;
                w_u16(out, &mut off, engine_ordinal)?;
                w_u64(out, &mut off, fence_id)?;
            }
            TdrResetStep::SynthesizeCompletion {
                node_ordinal,
                engine_ordinal,
                fence_id,
            } => {
                w_u8(out, &mut off, 6)?;
                w_u16(out, &mut off, node_ordinal)?;
                w_u16(out, &mut off, engine_ordinal)?;
                w_u64(out, &mut off, fence_id)?;
            }
            TdrResetStep::ReinitChannelRing { chid } => {
                w_u8(out, &mut off, 7)?;
                w_u16(out, &mut off, chid)?;
            }
            TdrResetStep::MarkRestartReady => w_u8(out, &mut off, 8)?,
        }
    }
    Ok(off)
}

// ---------------------------------------------------------------------------
// (4) Ampere Engine -> WDDM DXGK_NODEMETADATA Mapping Table
// ---------------------------------------------------------------------------
/// Ampere PTOP hardware engines (`linux-nouveau/.../subdev/top/ga100.c:72-81`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AmpereHwEngine {
    Graphics3D,
    Compute,
    Copy(u8),
    NvDec(u8),
    NvEnc(u8),
    NvJpg(u8),
    Ofa,
}

/// WDDM `DXGK_ENGINE_TYPE` classification.
/// Numeric values are only supplied for the 5 constants already verified in
/// `src/nvidia/src/rmapi/mod.rs:1835`; all others remain UNVERIFIED.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WddmEngineType {
    ThreeD,
    VideoDecode,
    VideoEncode,
    VideoProcessing,
    Copy,
    Compute,
    Other,
}

impl WddmEngineType {
    /// Returns the numeric `DXGK_ENGINE_TYPE` when verified against repo `rmapi/mod.rs:1835`.
    pub const fn verified_wdk_code(self) -> Option<u32> {
        match self {
            Self::ThreeD => Some(1),
            Self::VideoDecode => Some(2),
            Self::VideoEncode => Some(3),
            Self::Copy => Some(5),
            Self::Compute => Some(7),
            Self::VideoProcessing | Self::Other => None, // UNVERIFIED
        }
    }
}

/// Fields corresponding to public WDK `DXGK_NODEMETADATA` (`0x4a` B) required by
/// Task Manager GPU Engine counters (`EngineType`, `FriendlyName[32]`, `GpuMmuSupported`,
/// `IoMmuSupported`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WddmNodeMetadata {
    pub node_ordinal: u16,
    pub hw_engine: AmpereHwEngine,
    pub engine_type: WddmEngineType,
    pub friendly_name: &'static str,
    pub gpu_mmu_supported: bool,
    pub io_mmu_supported: bool,
    pub dedicated_paging: bool,
}

/// Suggested Ampere (`GA102`/`GA104`) WDDM node mapping table aligned with
/// `src/nvidia/src/rmapi/mod.rs:1836-1844` plus dedicated Copy / OFA nodes.
pub const AMPERE_WDDM_NODES: [WddmNodeMetadata; 8] = [
    WddmNodeMetadata {
        node_ordinal: 0,
        hw_engine: AmpereHwEngine::Graphics3D,
        engine_type: WddmEngineType::ThreeD,
        friendly_name: "3D",
        gpu_mmu_supported: true,
        io_mmu_supported: false,
        dedicated_paging: false,
    },
    WddmNodeMetadata {
        node_ordinal: 1,
        hw_engine: AmpereHwEngine::Copy(0),
        engine_type: WddmEngineType::Copy,
        friendly_name: "Copy",
        gpu_mmu_supported: true,
        io_mmu_supported: false,
        dedicated_paging: false,
    },
    WddmNodeMetadata {
        node_ordinal: 2,
        hw_engine: AmpereHwEngine::Copy(1),
        engine_type: WddmEngineType::Copy,
        friendly_name: "Paging",
        gpu_mmu_supported: true,
        io_mmu_supported: false,
        dedicated_paging: true,
    },
    WddmNodeMetadata {
        node_ordinal: 3,
        hw_engine: AmpereHwEngine::Compute,
        engine_type: WddmEngineType::Compute,
        friendly_name: "Compute",
        gpu_mmu_supported: true,
        io_mmu_supported: false,
        dedicated_paging: false,
    },
    WddmNodeMetadata {
        node_ordinal: 4,
        hw_engine: AmpereHwEngine::NvDec(0),
        engine_type: WddmEngineType::VideoDecode,
        friendly_name: "Video Decode",
        gpu_mmu_supported: true,
        io_mmu_supported: false,
        dedicated_paging: false,
    },
    WddmNodeMetadata {
        node_ordinal: 5,
        hw_engine: AmpereHwEngine::NvEnc(0),
        engine_type: WddmEngineType::VideoEncode,
        friendly_name: "Video Encode",
        gpu_mmu_supported: true,
        io_mmu_supported: false,
        dedicated_paging: false,
    },
    WddmNodeMetadata {
        node_ordinal: 6,
        hw_engine: AmpereHwEngine::Copy(2),
        engine_type: WddmEngineType::Copy,
        friendly_name: "Copy 1",
        gpu_mmu_supported: true,
        io_mmu_supported: false,
        dedicated_paging: false,
    },
    WddmNodeMetadata {
        node_ordinal: 7,
        hw_engine: AmpereHwEngine::Ofa,
        engine_type: WddmEngineType::VideoProcessing,
        friendly_name: "Optical Flow",
        gpu_mmu_supported: true,
        io_mmu_supported: false,
        dedicated_paging: false,
    },
];

/// `DXGKARG_QUERYDEPENDENTENGINEGROUP.DependentNodeOrdinalMask`
/// derivation [D]: bitmask of every node affected by a reset of
/// `node_ordinal`, always including the reset node itself. This
/// table encodes no cross-node reset dependencies, so the honest
/// derivable mask is the self-bit only. Ordinals ≥ 64 cannot be
/// represented in a `ULONGLONG` mask and yield 0 (no such node
/// exists in `AMPERE_WDDM_NODES`).
pub const fn dependent_node_mask(node_ordinal: u32) -> u64 {
    if node_ordinal < 64 {
        1u64 << node_ordinal
    } else {
        0
    }
}

pub fn lookup_ampere_node(node_ordinal: u16) -> Option<&'static WddmNodeMetadata> {
    AMPERE_WDDM_NODES
        .iter()
        .find(|n| n.node_ordinal == node_ordinal)
}

/// Encodes a `0x4a`-byte `DXGK_NODEMETADATA` payload (`rmapi/mod.rs:1828-1858`) when
/// `engine_type.verified_wdk_code()` is `Some(_)`. Returns `Err(InvalidArgument)` for
/// unverified numeric enum codes.
pub fn encode_node_metadata_payload(
    meta: &WddmNodeMetadata,
    out: &mut [u8],
) -> Result<(), SubmitError> {
    if out.len() < 0x4a {
        return Err(SubmitError::BufferTooSmall);
    }
    let Some(eng_code) = meta.engine_type.verified_wdk_code() else {
        return Err(SubmitError::InvalidArgument);
    };
    out.fill(0);
    if let Some(dst) = out.get_mut(0..4) {
        dst.copy_from_slice(&eng_code.to_le_bytes());
    }
    for (i, &b) in meta.friendly_name.as_bytes().iter().take(31).enumerate() {
        let off = 4 + i * 2;
        if let Some(slot) = out.get_mut(off..off + 2) {
            slot[0] = b;
            slot[1] = 0;
        }
    }
    if let Some(gpu_mmu) = out.get_mut(0x48) {
        *gpu_mmu = u8::from(meta.gpu_mmu_supported);
    }
    if let Some(io_mmu) = out.get_mut(0x49) {
        *io_mmu = u8::from(meta.io_mmu_supported);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
