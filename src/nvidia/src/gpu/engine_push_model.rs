//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` GA10x Engine Pushbuffer /
//! Method-Stream & GPU Work-Item Builder.
//!
//! Zero WDK pointers, zero MMIO/I/O, zero heap, zero unchecked indexing.
//!
//! Clean-room open-header provenance (`~/nvdriver-ref/open-gpu-kernel-modules`):
//! - `kernel-open/nvidia-uvm/clc56f.h`:
//!   - `NVC56F_SET_OBJECT` (`0x0000`, `NVCLASS` `15:0`, `ENGINE` `20:16`, lines 68-71)
//!   - `NVC56F_MEM_OP_A..D` (`0x0028..0x0034`, TLB invalidate & MEMBAR, lines 119-193)
//!   - `NVC56F_SEM_ADDR_LO..SEM_EXECUTE` (`0x005c..0x006c`, release/WFI/64-bit/timestamp, lines 206-246)
//!   - `NVC56F_WFI` (`0x0078`, `SCOPE_CURRENT_VEID=0`, `SCOPE_ALL=1`, lines 247-251)
//!   - `NVC56F_DMA_*` pushbuffer method headers (`INCR=1`, `NON_INCR=3`, `IMMD=4`, `ONE_INC=5`, `NOP=0`, lines 287-338)
//! - `kernel-open/nvidia-uvm/clc6b5.h`:
//!   - `AMPERE_DMA_COPY_A = 0xC6B5` (line 33), `NVC6B5_NOP` (`0x0100`, line 35),
//!     `NVC6B5_SET_SEMAPHORE_*` (`0x0240..0x0248`, lines 39-44), `NVC6B5_SET_{SRC,DST}_PHYS_MODE`
//!     (`0x0260..0x0264`, lines 56-73), `NVC6B5_LAUNCH_DMA` (`0x0300`, lines 74-138),
//!     `NVC6B5_OFFSET_IN_UPPER..LINE_COUNT` (`0x0400..0x041C`, lines 139-154),
//!     `NVC6B5_SET_REMAP_*` (`0x0700..0x0708`, lines 155-206)
//! - `src/common/sdk/nvidia/inc/class/clc6c0.h`:
//!   - `AMPERE_COMPUTE_A = 0xC6C0` (line 32), `NVC6C0_SET_OBJECT` (`0x0000`, lines 34-36),
//!     `NVC6C0_NO_OPERATION` (`0x0100`, lines 38-39), `NVC6C0_WAIT_FOR_IDLE` (`0x0110`, lines 52-53),
//!     `NVC6C0_SEND_PCAS_A/B` + `NVC6C0_SEND_SIGNALING_PCAS2_B` (`0x02b4..0x02c0`, lines 357-383),
//!     `NVC6C0_SET_INLINE_QMD_ADDRESS_A/B` + `NVC6C0_LOAD_INLINE_QMD_DATA` (`0x0318..0x0320`, lines 403-410)
//! - `src/common/sdk/nvidia/inc/class/clc697.h` (and matching `clc797.h:34-53`):
//!   - `NVC697_SET_OBJECT` (`0x0000`, lines 34-36), `NVC697_NO_OPERATION` (`0x0100`, lines 38-39),
//!     `NVC697_WAIT_FOR_IDLE` (`0x0110`, lines 52-53), `NVC697_INVALIDATE_SHADER_CACHES_NO_WFI`
//!     (`0x0da4`, lines 1156-1165), `NVC697_INVALIDATE_TEXTURE_DATA_CACHE_NO_WFI` (`0x1288`, lines 2252-2256)

#[cfg(test)]
mod tests;

use super::channel_alloc_model::{
    ChannelBringupPlan, ChannelReplyState, MemRole, AMPERE_A, AMPERE_COMPUTE_A, AMPERE_DMA_COPY_A,
};
use super::chip_arch::ArchFamily;
use super::gmmu_ga10x::TlbInvalidateRequest;
use super::submit_model::{
    encode_dma_header, ContextRingModel, DmaHeader, FenceWidth, SubmitError, SubmitPlan,
    DMA_COUNT_MASK, DMA_METHOD_ADDR_MASK, DMA_SUBCHANNEL_MASK, NVC56F_SEM_ADDR_LO,
    NVC56F_SEM_EXECUTE_OP_RELEASE, NVC56F_SEM_EXECUTE_SIZE_64BIT_BIT,
    NVC56F_SEM_EXECUTE_TIMESTAMP_BIT, NVC56F_SEM_EXECUTE_WFI_EN_BIT, NV_VF_DOORBELL_BAR0_OFFSET,
};
use super::vidmm_model::{CeMethodWrite, CopyEngineDmaDesc, PagingPlan, PagingStep};

// ---------------------------------------------------------------------------
// Verified Open-Header Method Constants
// ---------------------------------------------------------------------------
pub const METHOD_SET_OBJECT: u16 = 0x0000; // NVC56F_SET_OBJECT (clc56f.h:68)
pub const METHOD_HOST_NOP: u16 = 0x0008; // NVC56F_NOP (clc56f.h:74)
pub const METHOD_HOST_MEM_OP_A: u16 = 0x0028; // NVC56F_MEM_OP_A (clc56f.h:119)
pub const METHOD_HOST_MEM_OP_C: u16 = 0x0030; // NVC56F_MEM_OP_C (clc56f.h:135)
pub const METHOD_HOST_MEM_OP_D: u16 = 0x0034; // NVC56F_MEM_OP_D (clc56f.h:181)
pub const METHOD_HOST_SEM_ADDR_LO: u16 = NVC56F_SEM_ADDR_LO as u16; // 0x005c (clc56f.h:206)
pub const METHOD_HOST_WFI: u16 = 0x0078; // NVC56F_WFI (clc56f.h:247)

pub const NVC56F_MEM_OP_C_MEMBAR_TYPE_SYS_MEMBAR: u32 = 0x0; // clc56f.h:137
pub const NVC56F_MEM_OP_C_MEMBAR_TYPE_MEMBAR: u32 = 0x1; // clc56f.h:138
pub const NVC56F_MEM_OP_D_OP_MEMBAR_SHIFTED: u32 = 0x5 << 27; // clc56f.h:184
pub const NVC56F_WFI_SCOPE_CURRENT_VEID: u32 = 0x0; // clc56f.h:250
pub const NVC56F_WFI_SCOPE_ALL: u32 = 0x1; // clc56f.h:251

// Compute (`AMPERE_COMPUTE_A`, clc6c0.h)
pub const NVC6C0_NO_OPERATION: u16 = 0x0100; // clc6c0.h:38
pub const NVC6C0_WAIT_FOR_IDLE: u16 = 0x0110; // clc6c0.h:52
pub const NVC6C0_SEND_PCAS_A: u16 = 0x02b4; // clc6c0.h:357
pub const NVC6C0_SEND_PCAS_B: u16 = 0x02b8; // clc6c0.h:360
pub const NVC6C0_SEND_SIGNALING_PCAS2_B: u16 = 0x02c0; // clc6c0.h:372
pub const NVC6C0_SET_INLINE_QMD_ADDRESS_A: u16 = 0x0318; // clc6c0.h:403
pub const NVC6C0_SET_INLINE_QMD_ADDRESS_B: u16 = 0x031c; // clc6c0.h:406
pub const NVC6C0_LOAD_INLINE_QMD_DATA_BASE: u16 = 0x0320; // clc6c0.h:409
pub const MAX_INLINE_QMD_DWORDS: usize = 64;

// Graphics 3D (`AMPERE_A`, clc697.h / `clc797.h`)
pub const NVC697_NO_OPERATION: u16 = 0x0100; // clc697.h:38
pub const NVC697_WAIT_FOR_IDLE: u16 = 0x0110; // clc697.h:52
pub const NVC697_INVALIDATE_SHADER_CACHES_NO_WFI: u16 = 0x0da4; // clc697.h:1156
pub const NVC697_INVALIDATE_TEXTURE_DATA_CACHE_NO_WFI: u16 = 0x1288; // clc697.h:2252

pub const HOST_ENGINE_ID_SW: u8 = 0x1f; // NVC56F_SET_OBJECT_ENGINE_SW (clc56f.h:71)
pub const MAX_CE_METHOD_BURST: usize = 16;

// ---------------------------------------------------------------------------
// Per-Architecture Engine Class IDs (verified open class headers)
// ---------------------------------------------------------------------------
//
// Method offsets are identical across every generation below (copy:
// `SET_SEMAPHORE_{A,B,PAYLOAD} 0x240/0x244/0x248`, `LAUNCH_DMA 0x300`,
// `OFFSET_IN_UPPER 0x400`, `LINE_LENGTH_IN 0x418`; compute: `NO_OPERATION`
// `0x100`, `WAIT_FOR_IDLE` `0x110`; 3D: `SET_OBJECT` `0x0000`,
// `NO_OPERATION` `0x0100`, `WAIT_FOR_IDLE` `0x0110`,
// `INVALIDATE_SHADER_CACHES_NO_WFI` `0x0da4`). Only the class IDs differ,
// so one shared method builder set serves all generations with the class
// ID as a parameter.
pub const MAXWELL_DMA_COPY_A: u32 = 0xB0B5; // clb0b5.h:33
pub const MAXWELL_COMPUTE_A: u32 = 0xB0C0; // clb0c0.h:32
pub const MAXWELL_A: u32 = 0xB097; // clb097.h:32
pub const PASCAL_DMA_COPY_A: u32 = 0xC0B5; // clc0b5.h:33
pub const PASCAL_COMPUTE_A: u32 = 0xC0C0; // clc0c0.h:32
pub const PASCAL_A: u32 = 0xC097; // clc097.h:32
pub const VOLTA_DMA_COPY_A: u32 = 0xC3B5; // clc3b5.h:33
pub const VOLTA_COMPUTE_A: u32 = 0xC3C0; // clc3c0.h:32
pub const VOLTA_A: u32 = 0xC397; // clc397.h:32
pub const TURING_DMA_COPY_A: u32 = 0xC5B5; // clc5b5.h:33
pub const TURING_COMPUTE_A: u32 = 0xC5C0; // clc5c0.h:32
pub const TURING_A: u32 = 0xC597; // clc597.h:32
                                  // NOTE: there is no `ADA_DMA_COPY_A` in the open headers: `0xC9B5` is
                                  // `BLACKWELL_DMA_COPY_A` (clc9b5.h:27), and no Ada copy class is documented
                                  // anywhere in the inspected tree.
pub const HOPPER_DMA_COPY_A: u32 = 0xC8B5; // clc8b5.h:27
pub const HOPPER_COMPUTE_A: u32 = 0xCBC0; // clcbc0.h:26 (ID only; offsets UNVERIFIED)
pub const HOPPER_A: u32 = 0xCB97; // clcb97.h:32
pub const ADA_COMPUTE_A: u32 = 0xC9C0; // clc9c0.h:27 (ID only; offsets UNVERIFIED)
pub const ADA_A: u32 = 0xC997; // clc997.h:32
pub const BLACKWELL_DMA_COPY_A: u32 = 0xC9B5; // clc9b5.h:27 (ID only; offsets UNVERIFIED)
pub const BLACKWELL_COMPUTE_A: u32 = 0xCDC0; // clcdc0.h:29
pub const BLACKWELL_A: u32 = 0xCD97; // clcd97.h:27 (ID only; offsets UNVERIFIED)

/// Engine class triple for one architecture generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineClasses {
    pub copy: u16,
    pub compute: u16,
    pub graphics: u16,
}

impl EngineClasses {
    pub const fn ampere() -> Self {
        Self {
            copy: AMPERE_DMA_COPY_A as u16,
            compute: AMPERE_COMPUTE_A as u16,
            graphics: AMPERE_A as u16,
        }
    }
}

/// Resolve the Copy Engine class for an architecture.
///
/// Only generations with BOTH an open-header class ID and verified-identical
/// method offsets succeed: Maxwell..Turing and Ampere (offsets verified
/// equal across `x0B5`/`xC0B5`/`xC3B5`/`xC5B5`/`xC6B5`) plus Hopper
/// (`clc8b5.h` full offsets). Ada has no open copy-class ID; Blackwell's
/// `0xC9B5` is ID-only (offsets UNVERIFIED).
pub const fn copy_class_for_arch(family: ArchFamily) -> Result<u16, PushError> {
    match family {
        ArchFamily::Maxwell1 | ArchFamily::Maxwell2 => Ok(MAXWELL_DMA_COPY_A as u16),
        ArchFamily::Pascal => Ok(PASCAL_DMA_COPY_A as u16),
        ArchFamily::Volta => Ok(VOLTA_DMA_COPY_A as u16),
        ArchFamily::Turing => Ok(TURING_DMA_COPY_A as u16),
        ArchFamily::Ampere => Ok(AMPERE_DMA_COPY_A as u16),
        ArchFamily::Hopper => Ok(HOPPER_DMA_COPY_A as u16),
        _ => Err(PushError::UnsupportedArch),
    }
}

/// Resolve the Compute class: Maxwell..Ampere plus Blackwell (`0xCDC0`,
/// offsets verified in `clcdc0.h`). Hopper (`0xCBC0`) and Ada (`0xC9C0`)
/// are ID-only stubs in the open headers and fail closed.
pub const fn compute_class_for_arch(family: ArchFamily) -> Result<u16, PushError> {
    match family {
        ArchFamily::Maxwell1 | ArchFamily::Maxwell2 => Ok(MAXWELL_COMPUTE_A as u16),
        ArchFamily::Pascal => Ok(PASCAL_COMPUTE_A as u16),
        ArchFamily::Volta => Ok(VOLTA_COMPUTE_A as u16),
        ArchFamily::Turing => Ok(TURING_COMPUTE_A as u16),
        ArchFamily::Ampere => Ok(AMPERE_COMPUTE_A as u16),
        ArchFamily::Blackwell1 | ArchFamily::Blackwell2 => Ok(BLACKWELL_COMPUTE_A as u16),
        _ => Err(PushError::UnsupportedArch),
    }
}

/// Resolve the 3D class for pinning only (no 3D execution in the repo):
/// Maxwell..Ampere plus Hopper (`0xCB97`, `clcb97.h`) and Ada (`0xC997`,
/// `clc997.h`), whose sync/invalidate offsets are verified identical.
/// Blackwell (`0xCD97`, `clcd97.h` ID-only) fails closed.
pub const fn graphics_class_for_arch(family: ArchFamily) -> Result<u16, PushError> {
    match family {
        ArchFamily::Maxwell1 | ArchFamily::Maxwell2 => Ok(MAXWELL_A as u16),
        ArchFamily::Pascal => Ok(PASCAL_A as u16),
        ArchFamily::Volta => Ok(VOLTA_A as u16),
        ArchFamily::Turing => Ok(TURING_A as u16),
        ArchFamily::Ampere => Ok(AMPERE_A as u16),
        ArchFamily::Hopper => Ok(HOPPER_A as u16),
        ArchFamily::Ada => Ok(ADA_A as u16),
        _ => Err(PushError::UnsupportedArch),
    }
}

/// Resolve the engine class triple for an architecture.
///
/// Fails closed for generations whose class IDs are not verified from open
/// headers (Ada and newer are UNVERIFIED).
pub const fn engine_classes_for_arch(family: ArchFamily) -> Result<EngineClasses, PushError> {
    match family {
        ArchFamily::Maxwell1 | ArchFamily::Maxwell2 => Ok(EngineClasses {
            copy: MAXWELL_DMA_COPY_A as u16,
            compute: MAXWELL_COMPUTE_A as u16,
            graphics: MAXWELL_A as u16,
        }),
        ArchFamily::Pascal => Ok(EngineClasses {
            copy: PASCAL_DMA_COPY_A as u16,
            compute: PASCAL_COMPUTE_A as u16,
            graphics: PASCAL_A as u16,
        }),
        ArchFamily::Volta => Ok(EngineClasses {
            copy: VOLTA_DMA_COPY_A as u16,
            compute: VOLTA_COMPUTE_A as u16,
            graphics: VOLTA_A as u16,
        }),
        ArchFamily::Turing => Ok(EngineClasses {
            copy: TURING_DMA_COPY_A as u16,
            compute: TURING_COMPUTE_A as u16,
            graphics: TURING_A as u16,
        }),
        ArchFamily::Ampere => Ok(EngineClasses::ampere()),
        _ => Err(PushError::UnsupportedArch),
    }
}

// ---------------------------------------------------------------------------
// Error Type
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PushError {
    BufferTooSmall,
    BadAlignment,
    BadSubchannel,
    BadMethodOffset,
    EmptyMethodBurst,
    CountOverflow,
    ImmediateOverflow,
    InvalidArgument,
    AddressOutOfRange,
    UnsupportedArch,
    SubmitFailed(SubmitError),
}

// ---------------------------------------------------------------------------
// (1) Type-Safe Method-Stream Writer
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WfiScope {
    CurrentVeid,
    All,
}

impl WfiScope {
    pub const fn raw_bit(self) -> u32 {
        match self {
            Self::CurrentVeid => NVC56F_WFI_SCOPE_CURRENT_VEID,
            Self::All => NVC56F_WFI_SCOPE_ALL,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FenceReleaseParams {
    pub sem_gpu_va: u64,
    pub payload: u64,
    pub width: FenceWidth,
    pub wfi: bool,
    pub timestamp: bool,
}

pub struct MethodStreamWriter<'a> {
    buf: &'a mut [u32],
    pos: usize,
}

impl<'a> MethodStreamWriter<'a> {
    pub fn new(buf: &'a mut [u32]) -> Self {
        Self { buf, pos: 0 }
    }

    pub fn words_written(&self) -> usize {
        self.pos
    }

    pub fn remaining_words(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    pub fn as_written(&self) -> &[u32] {
        self.buf.get(..self.pos).unwrap_or(&[])
    }

    fn push_word(&mut self, word: u32) -> Result<(), PushError> {
        let slot = self
            .buf
            .get_mut(self.pos)
            .ok_or(PushError::BufferTooSmall)?;
        *slot = word;
        self.pos += 1;
        Ok(())
    }

    fn validate_header(subchannel: u8, method_offset: u16, count: usize) -> Result<(), PushError> {
        if u32::from(subchannel) > DMA_SUBCHANNEL_MASK {
            return Err(PushError::BadSubchannel);
        }
        if (method_offset & 3) != 0 {
            return Err(PushError::BadAlignment);
        }
        if u32::from(method_offset >> 2) > DMA_METHOD_ADDR_MASK {
            return Err(PushError::BadMethodOffset);
        }
        if count == 0 {
            return Err(PushError::EmptyMethodBurst);
        }
        if count > (DMA_COUNT_MASK as usize) {
            return Err(PushError::CountOverflow);
        }
        Ok(())
    }

    fn emit_burst(&mut self, header: DmaHeader, values: &[u32]) -> Result<usize, PushError> {
        let needed = 1usize
            .checked_add(values.len())
            .ok_or(PushError::CountOverflow)?;
        if self.remaining_words() < needed {
            return Err(PushError::BufferTooSmall);
        }
        let hdr_word = encode_dma_header(header).map_err(PushError::SubmitFailed)?;
        self.push_word(hdr_word)?;
        for &v in values {
            self.push_word(v)?;
        }
        Ok(needed)
    }

    /// Emits `NVC56F_DMA_NOP` (`0x0000_0000`, `clc56f.h:331`).
    pub fn emit_nop(&mut self) -> Result<usize, PushError> {
        self.push_word(0)?;
        Ok(1)
    }

    /// Emits an increasing method burst (`SEC_OP=1`, `clc56f.h:310-315`).
    pub fn emit_incr(
        &mut self,
        subchannel: u8,
        method_offset: u16,
        values: &[u32],
    ) -> Result<usize, PushError> {
        Self::validate_header(subchannel, method_offset, values.len())?;
        self.emit_burst(
            DmaHeader::Incr {
                method_offset: u32::from(method_offset),
                subchannel,
                count: values.len() as u16,
            },
            values,
        )
    }

    /// Emits a non-increasing method burst (`SEC_OP=3`, `clc56f.h:317-322`).
    pub fn emit_non_incr(
        &mut self,
        subchannel: u8,
        method_offset: u16,
        values: &[u32],
    ) -> Result<usize, PushError> {
        Self::validate_header(subchannel, method_offset, values.len())?;
        self.emit_burst(
            DmaHeader::NonIncr {
                method_offset: u32::from(method_offset),
                subchannel,
                count: values.len() as u16,
            },
            values,
        )
    }

    /// Emits an increment-once method burst (`SEC_OP=5`, `clc56f.h:324-329`).
    pub fn emit_one_inc(
        &mut self,
        subchannel: u8,
        method_offset: u16,
        values: &[u32],
    ) -> Result<usize, PushError> {
        Self::validate_header(subchannel, method_offset, values.len())?;
        self.emit_burst(
            DmaHeader::OneInc {
                method_offset: u32::from(method_offset),
                subchannel,
                count: values.len() as u16,
            },
            values,
        )
    }

    /// Emits a 13-bit inline immediate method (`SEC_OP=4`, `clc56f.h:333-337`).
    pub fn emit_immd(
        &mut self,
        subchannel: u8,
        method_offset: u16,
        data13: u16,
    ) -> Result<usize, PushError> {
        Self::validate_header(subchannel, method_offset, 1)?;
        if u32::from(data13) > DMA_COUNT_MASK {
            return Err(PushError::ImmediateOverflow);
        }
        let word = encode_dma_header(DmaHeader::Immd {
            method_offset: u32::from(method_offset),
            subchannel,
            data: data13,
        })
        .map_err(PushError::SubmitFailed)?;
        self.push_word(word)?;
        Ok(1)
    }

    /// Binds an engine class ID (+ optional engine ID) onto `subchannel` via
    /// `NVC56F_SET_OBJECT` (`0x0000`, `clc56f.h:68-71`).
    pub fn emit_set_object(
        &mut self,
        subchannel: u8,
        class_id: u16,
        engine_id: u8,
    ) -> Result<usize, PushError> {
        if engine_id > HOST_ENGINE_ID_SW {
            return Err(PushError::InvalidArgument);
        }
        let val = u32::from(class_id) | (u32::from(engine_id) << 16);
        self.emit_incr(subchannel, METHOD_SET_OBJECT, &[val])
    }

    /// Emits `NVC56F_WFI` (`0x0078`, `clc56f.h:247-251`) using immediate encoding.
    pub fn emit_wfi(&mut self, subchannel: u8, scope: WfiScope) -> Result<usize, PushError> {
        self.emit_immd(subchannel, METHOD_HOST_WFI, scope.raw_bit() as u16)
    }

    /// Emits `NVC56F_MEM_OP_C` (`MEMBAR`) + `NVC56F_MEM_OP_D` (`OPERATION_MEMBAR`, `clc56f.h:136-138,184`).
    pub fn emit_membar(&mut self, subchannel: u8, sysmembar: bool) -> Result<usize, PushError> {
        let membar_type = if sysmembar {
            NVC56F_MEM_OP_C_MEMBAR_TYPE_SYS_MEMBAR
        } else {
            NVC56F_MEM_OP_C_MEMBAR_TYPE_MEMBAR
        };
        let mut n = self.emit_incr(subchannel, METHOD_HOST_MEM_OP_C, &[membar_type])?;
        n += self.emit_incr(
            subchannel,
            METHOD_HOST_MEM_OP_D,
            &[NVC56F_MEM_OP_D_OP_MEMBAR_SHIFTED],
        )?;
        Ok(n)
    }

    /// Emits `NVC56F_MEM_OP_A..D` TLB invalidate sequence (`clc56f.h:119-187`)
    /// derived from `gmmu_ga10x::TlbInvalidateRequest`.
    pub fn emit_tlb_invalidate(
        &mut self,
        subchannel: u8,
        req: &TlbInvalidateRequest,
    ) -> Result<usize, PushError> {
        let plan = req
            .to_host_methods()
            .map_err(|_| PushError::InvalidArgument)?;
        let vals = [
            plan.methods[0].value,
            plan.methods[1].value,
            plan.methods[2].value,
            plan.methods[3].value,
        ];
        self.emit_incr(subchannel, METHOD_HOST_MEM_OP_A, &vals)
    }

    /// Emits 32-bit or 64-bit host semaphore release (`SEM_ADDR_LO..SEM_EXECUTE`,
    /// `0x005c..0x006c`, `clc56f.h:206-234`).
    pub fn emit_host_semaphore_release(
        &mut self,
        subchannel: u8,
        params: &FenceReleaseParams,
    ) -> Result<usize, PushError> {
        if (params.sem_gpu_va & 3) != 0 {
            return Err(PushError::BadAlignment);
        }
        if params.sem_gpu_va >= (1u64 << 40) {
            return Err(PushError::AddressOutOfRange);
        }
        let addr_lo = params.sem_gpu_va as u32;
        let addr_hi = ((params.sem_gpu_va >> 32) as u32) & 0xff;
        let payload_lo = params.payload as u32;
        let payload_hi = match params.width {
            FenceWidth::Bits32 => 0,
            FenceWidth::Bits64 => (params.payload >> 32) as u32,
        };
        let mut exec = NVC56F_SEM_EXECUTE_OP_RELEASE;
        if params.wfi {
            exec |= 1u32 << NVC56F_SEM_EXECUTE_WFI_EN_BIT;
        }
        if params.width == FenceWidth::Bits64 {
            exec |= 1u32 << NVC56F_SEM_EXECUTE_SIZE_64BIT_BIT;
        }
        if params.timestamp {
            exec |= 1u32 << NVC56F_SEM_EXECUTE_TIMESTAMP_BIT;
        }
        self.emit_incr(
            subchannel,
            METHOD_HOST_SEM_ADDR_LO,
            &[addr_lo, addr_hi, payload_lo, payload_hi, exec],
        )
    }
}

// ---------------------------------------------------------------------------
// (2) AMPERE_DMA_COPY_A (0xC6B5) Copy/Fill & PagingPlan Pushbuffer Emitter
// ---------------------------------------------------------------------------
/// Emits contiguous-method `INCR` bursts for `vidmm_model::CopyEngineDmaDesc` (`0xC6B5`).
pub fn emit_ce_dma_desc(
    w: &mut MethodStreamWriter<'_>,
    ce_subchannel: u8,
    desc: &CopyEngineDmaDesc,
) -> Result<usize, PushError> {
    let mut raw = [CeMethodWrite { method: 0, data: 0 }; MAX_CE_METHOD_BURST];
    let count = desc
        .to_clc6b5_methods(&mut raw)
        .map_err(|_| PushError::InvalidArgument)?;
    let slice = raw.get(..count).ok_or(PushError::InvalidArgument)?;
    emit_coalesced_ce_methods(w, ce_subchannel, slice)
}

fn emit_coalesced_ce_methods(
    w: &mut MethodStreamWriter<'_>,
    subchannel: u8,
    methods: &[CeMethodWrite],
) -> Result<usize, PushError> {
    let mut total_words = 0usize;
    let mut idx = 0usize;
    let mut data_scratch = [0u32; MAX_CE_METHOD_BURST];

    while idx < methods.len() {
        let first = methods.get(idx).ok_or(PushError::InvalidArgument)?;
        let start_method = u16::try_from(first.method).map_err(|_| PushError::BadMethodOffset)?;
        let slot0 = data_scratch.get_mut(0).ok_or(PushError::CountOverflow)?;
        *slot0 = first.data;
        let mut run = 1usize;

        while idx + run < methods.len() && run < MAX_CE_METHOD_BURST {
            let prev = methods
                .get(idx + run - 1)
                .ok_or(PushError::InvalidArgument)?;
            let cur = methods.get(idx + run).ok_or(PushError::InvalidArgument)?;
            if cur.method == prev.method.saturating_add(4) {
                let dslot = data_scratch.get_mut(run).ok_or(PushError::CountOverflow)?;
                *dslot = cur.data;
                run += 1;
            } else {
                break;
            }
        }

        let vals = data_scratch.get(..run).ok_or(PushError::CountOverflow)?;
        total_words += w.emit_incr(subchannel, start_method, vals)?;
        idx += run;
    }

    Ok(total_words)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PagingPushStats {
    pub words_written: usize,
    pub ce_launches: usize,
    pub tlb_invalidates: usize,
    pub emitted_fence: bool,
}

/// Translates a `vidmm_model::PagingPlan` (all `CopyEngineDma` Transfer/Fill ops
/// plus any `TlbInvalidate` ops) into a single `0xC6B5` + host pushbuffer stream,
/// optionally prefixed with `SET_OBJECT(AMPERE_DMA_COPY_A)` and closed with a host fence release.
pub fn emit_paging_plan_pushbuffer(
    w: &mut MethodStreamWriter<'_>,
    ce_subchannel: u8,
    host_subchannel: u8,
    bind_ce_object: bool,
    plan: &PagingPlan,
    tail_fence: Option<&FenceReleaseParams>,
) -> Result<PagingPushStats, PushError> {
    emit_paging_plan_pushbuffer_arch(
        w,
        ce_subchannel,
        host_subchannel,
        bind_ce_object,
        AMPERE_DMA_COPY_A as u16,
        plan,
        tail_fence,
    )
}

/// Arch-parameterized `emit_paging_plan_pushbuffer`: identical method offsets
/// (verified equal across `x0B5`/`xC0B5`/`xC3B5`/`xC5B5`/`xC6B5`), with the
/// caller-supplied Copy Engine class bound on `SET_OBJECT`.
pub fn emit_paging_plan_pushbuffer_arch(
    w: &mut MethodStreamWriter<'_>,
    ce_subchannel: u8,
    host_subchannel: u8,
    bind_ce_object: bool,
    copy_class: u16,
    plan: &PagingPlan,
    tail_fence: Option<&FenceReleaseParams>,
) -> Result<PagingPushStats, PushError> {
    let start_words = w.words_written();
    let mut ce_launches = 0usize;
    let mut tlb_invalidates = 0usize;

    if bind_ce_object {
        w.emit_set_object(ce_subchannel, copy_class, 0)?;
    }

    for step in plan.as_slice() {
        match step {
            PagingStep::CopyEngineDma(desc) => {
                emit_ce_dma_desc(w, ce_subchannel, desc)?;
                ce_launches += 1;
            }
            PagingStep::TlbInvalidate(req) => {
                w.emit_tlb_invalidate(host_subchannel, req)?;
                tlb_invalidates += 1;
            }
            _ => {}
        }
    }

    let emitted_fence = if let Some(fence) = tail_fence {
        w.emit_host_semaphore_release(host_subchannel, fence)?;
        true
    } else {
        false
    };

    Ok(PagingPushStats {
        words_written: w.words_written().saturating_sub(start_words),
        ce_launches,
        tlb_invalidates,
        emitted_fence,
    })
}

// ---------------------------------------------------------------------------
// (3) Minimal Verified AMPERE_COMPUTE_A (0xC6C0) & AMPERE_A (0xC697) Builders
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PcasAction {
    Nop = 0x0,
    Invalidate = 0x1,
    Schedule = 0x2,
    InvalidateCopySchedule = 0x3,
    IncrementPut = 0x6,
    DecrementDependence = 0x7,
    Prefetch = 0x8,
    PrefetchSchedule = 0x9,
}

#[derive(Clone, Copy, Debug)]
pub struct ComputePcasDispatchDesc<'a> {
    pub bind_object: bool,
    pub qmd_gpu_va: u64,
    /// Optional opaque inline QMD payload dwords (`<= 64`, `clc6c0.h:409`).
    /// QMD internal field encoding is UNVERIFIED and caller-supplied.
    pub inline_qmd_words: Option<&'a [u32]>,
    pub pcas_from: u32,
    pub pcas_delta: u8,
    pub action: PcasAction,
    pub wait_for_idle: bool,
}

/// Emits minimal verified `AMPERE_COMPUTE_A` (`0xC6C0`) `NO_OPERATION` + `WAIT_FOR_IDLE`
/// + optional trailing host semaphore release.
pub fn emit_compute_nop_sync(
    w: &mut MethodStreamWriter<'_>,
    compute_subchannel: u8,
    host_subchannel: u8,
    bind_object: bool,
    tail_fence: Option<&FenceReleaseParams>,
) -> Result<usize, PushError> {
    emit_compute_nop_sync_arch(
        w,
        compute_subchannel,
        host_subchannel,
        bind_object,
        AMPERE_COMPUTE_A as u16,
        tail_fence,
    )
}

/// Arch-parameterized `emit_compute_nop_sync` (`NO_OPERATION`/`WAIT_FOR_IDLE`
/// offsets verified equal across `x0C0`/`xC3C0`/`xC5C0`/`xC6C0`).
pub fn emit_compute_nop_sync_arch(
    w: &mut MethodStreamWriter<'_>,
    compute_subchannel: u8,
    host_subchannel: u8,
    bind_object: bool,
    compute_class: u16,
    tail_fence: Option<&FenceReleaseParams>,
) -> Result<usize, PushError> {
    let start = w.words_written();
    if bind_object {
        w.emit_set_object(compute_subchannel, compute_class, 0)?;
    }
    w.emit_immd(compute_subchannel, NVC6C0_NO_OPERATION, 0)?;
    w.emit_immd(compute_subchannel, NVC6C0_WAIT_FOR_IDLE, 0)?;
    if let Some(fence) = tail_fence {
        w.emit_host_semaphore_release(host_subchannel, fence)?;
    }
    Ok(w.words_written().saturating_sub(start))
}

/// Emits `AMPERE_COMPUTE_A` (`0xC6C0`) PCAS / inline-QMD dispatch stream (`clc6c0.h:357-410`)
/// + optional `WAIT_FOR_IDLE` and host fence release. QMD payload words are treated as opaque.
pub fn emit_compute_pcas_dispatch(
    w: &mut MethodStreamWriter<'_>,
    compute_subchannel: u8,
    host_subchannel: u8,
    desc: &ComputePcasDispatchDesc<'_>,
    tail_fence: Option<&FenceReleaseParams>,
) -> Result<usize, PushError> {
    emit_compute_pcas_dispatch_arch(
        w,
        compute_subchannel,
        host_subchannel,
        AMPERE_COMPUTE_A as u16,
        desc,
        tail_fence,
    )
}

/// Arch-parameterized `emit_compute_pcas_dispatch` (PCAS/QMD offsets verified
/// equal across `xC0`/`xC3C0`/`xC5C0`/`xC6C0`; inline QMD payload stays opaque).
pub fn emit_compute_pcas_dispatch_arch(
    w: &mut MethodStreamWriter<'_>,
    compute_subchannel: u8,
    host_subchannel: u8,
    compute_class: u16,
    desc: &ComputePcasDispatchDesc<'_>,
    tail_fence: Option<&FenceReleaseParams>,
) -> Result<usize, PushError> {
    if (desc.qmd_gpu_va & 0xff) != 0 {
        return Err(PushError::BadAlignment);
    }
    if desc.pcas_from > 0x00ff_ffff {
        return Err(PushError::InvalidArgument);
    }
    let qmd_shifted8 = desc.qmd_gpu_va >> 8;
    if qmd_shifted8 > u64::from(u32::MAX) && desc.inline_qmd_words.is_none() {
        // SEND_PCAS_A holds a 32-bit shifted8 value (`clc6c0.h:358`)
        return Err(PushError::AddressOutOfRange);
    }

    let start = w.words_written();
    if desc.bind_object {
        w.emit_set_object(compute_subchannel, compute_class, 0)?;
    }

    if let Some(qmd_words) = desc.inline_qmd_words {
        if qmd_words.is_empty() || qmd_words.len() > MAX_INLINE_QMD_DWORDS {
            return Err(PushError::CountOverflow);
        }
        let upper = (qmd_shifted8 >> 32) as u32;
        let lower = qmd_shifted8 as u32;
        w.emit_incr(
            compute_subchannel,
            NVC6C0_SET_INLINE_QMD_ADDRESS_A,
            &[upper, lower],
        )?;
        w.emit_incr(
            compute_subchannel,
            NVC6C0_LOAD_INLINE_QMD_DATA_BASE,
            qmd_words,
        )?;
    }

    if qmd_shifted8 <= u64::from(u32::MAX) {
        let pcas_a = qmd_shifted8 as u32;
        let pcas_b = (desc.pcas_from & 0x00ff_ffff) | (u32::from(desc.pcas_delta) << 24);
        w.emit_incr(compute_subchannel, NVC6C0_SEND_PCAS_A, &[pcas_a, pcas_b])?;
        w.emit_immd(
            compute_subchannel,
            NVC6C0_SEND_SIGNALING_PCAS2_B,
            desc.action as u16,
        )?;
    }

    if desc.wait_for_idle {
        w.emit_immd(compute_subchannel, NVC6C0_WAIT_FOR_IDLE, 0)?;
    }
    if let Some(fence) = tail_fence {
        w.emit_host_semaphore_release(host_subchannel, fence)?;
    }
    Ok(w.words_written().saturating_sub(start))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphicsSyncDesc {
    pub bind_object: bool,
    pub invalidate_shader_instruction: bool,
    pub invalidate_shader_global_data: bool,
    pub invalidate_shader_constant: bool,
    pub invalidate_texture_data: bool,
    pub wait_for_idle: bool,
}

impl GraphicsSyncDesc {
    pub const fn minimal_nop_wfi(bind_object: bool) -> Self {
        Self {
            bind_object,
            invalidate_shader_instruction: false,
            invalidate_shader_global_data: false,
            invalidate_shader_constant: false,
            invalidate_texture_data: false,
            wait_for_idle: true,
        }
    }
}

/// Emits minimal verified `AMPERE_A` (`0xC697`, matching `clc797.h`) 3D sync/cache-invalidate
/// + `NO_OPERATION` + `WAIT_FOR_IDLE` stream with optional trailing host semaphore release.
pub fn emit_graphics_sync(
    w: &mut MethodStreamWriter<'_>,
    gr_subchannel: u8,
    host_subchannel: u8,
    desc: &GraphicsSyncDesc,
    tail_fence: Option<&FenceReleaseParams>,
) -> Result<usize, PushError> {
    emit_graphics_sync_arch(
        w,
        gr_subchannel,
        host_subchannel,
        AMPERE_A as u16,
        desc,
        tail_fence,
    )
}

/// Arch-parameterized `emit_graphics_sync` (sync/invalidate offsets verified
/// equal across `x097`/`x397`/`x597`/`x697`: `0x0000`/`0x0100`/`0x0110`/
/// `0x0da4`/`0x1288`).
pub fn emit_graphics_sync_arch(
    w: &mut MethodStreamWriter<'_>,
    gr_subchannel: u8,
    host_subchannel: u8,
    graphics_class: u16,
    desc: &GraphicsSyncDesc,
    tail_fence: Option<&FenceReleaseParams>,
) -> Result<usize, PushError> {
    let start = w.words_written();
    if desc.bind_object {
        w.emit_set_object(gr_subchannel, graphics_class, 0)?;
    }

    let mut shader_inv = 0u32;
    if desc.invalidate_shader_instruction {
        shader_inv |= 1u32 << 0; // clc697.h:1159
    }
    if desc.invalidate_shader_global_data {
        shader_inv |= 1u32 << 4; // clc697.h:1162
    }
    if desc.invalidate_shader_constant {
        shader_inv |= 1u32 << 12; // clc697.h:1165
    }
    if shader_inv != 0 {
        w.emit_incr(
            gr_subchannel,
            NVC697_INVALIDATE_SHADER_CACHES_NO_WFI,
            &[shader_inv],
        )?;
    }

    if desc.invalidate_texture_data {
        w.emit_immd(
            gr_subchannel,
            NVC697_INVALIDATE_TEXTURE_DATA_CACHE_NO_WFI,
            0,
        )?;
    }

    w.emit_immd(gr_subchannel, NVC697_NO_OPERATION, 0)?;
    if desc.wait_for_idle {
        w.emit_immd(gr_subchannel, NVC697_WAIT_FOR_IDLE, 0)?;
    }
    if let Some(fence) = tail_fence {
        w.emit_host_semaphore_release(host_subchannel, fence)?;
    }
    Ok(w.words_written().saturating_sub(start))
}

// ---------------------------------------------------------------------------
// (4) Integration Seam: Work-Item -> submit_model::ContextRingModel
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkItemSubmitSummary {
    pub chid: u16,
    pub runlist_id: u16,
    pub work_submit_token: u32,
    pub dma_gpu_va: u64,
    pub dma_bytes: u32,
    pub fence_id: u64,
    pub doorbell_offset: u32,
}

/// Binds an emitted pushbuffer slice inside `ChannelBringupPlan`'s pushbuffer arena
/// into `submit_model::ContextRingModel::submit_dma`, emitting the exact `SubmitPlan`
/// (`PushbufferWord`s + `GpEntry` + `UserdGpPut` + `Doorbell`).
pub fn submit_work_item_to_ring(
    bringup: &ChannelBringupPlan,
    replies: &ChannelReplyState,
    ring: &mut ContextRingModel,
    pb_arena_offset_dwords: u32,
    emitted_dwords: u32,
    fence_id: u64,
    submit_plan_out: &mut SubmitPlan,
) -> Result<WorkItemSubmitSummary, PushError> {
    if emitted_dwords == 0 {
        return Err(PushError::EmptyMethodBurst);
    }
    let pb_spec = bringup
        .find_mem(MemRole::PushbufferArena)
        .ok_or(PushError::InvalidArgument)?;
    let chid = replies.cid.ok_or(PushError::InvalidArgument)?;
    let runlist_id = replies.hw_runlist_id.ok_or(PushError::InvalidArgument)?;
    let work_submit_token = replies
        .work_submit_token
        .ok_or(PushError::InvalidArgument)?;

    let arena_dwords = pb_spec.size_bytes / 4;
    let end_dword = u64::from(pb_arena_offset_dwords)
        .checked_add(u64::from(emitted_dwords))
        .ok_or(PushError::AddressOutOfRange)?;
    if end_dword > arena_dwords {
        return Err(PushError::BufferTooSmall);
    }

    let dma_gpu_va = pb_spec
        .gpu_va
        .checked_add(u64::from(pb_arena_offset_dwords) * 4)
        .ok_or(PushError::AddressOutOfRange)?;
    let dma_bytes = emitted_dwords
        .checked_mul(4)
        .ok_or(PushError::CountOverflow)?;

    ring.submit_dma(dma_gpu_va, dma_bytes, fence_id, submit_plan_out)
        .map_err(PushError::SubmitFailed)?;

    Ok(WorkItemSubmitSummary {
        chid,
        runlist_id,
        work_submit_token,
        dma_gpu_va,
        dma_bytes,
        fence_id,
        doorbell_offset: NV_VF_DOORBELL_BAR0_OFFSET,
    })
}
