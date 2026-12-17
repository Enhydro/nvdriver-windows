//! Pre-GSP Graphics (`GR`) FECS/GPCCS LS start and context size discovery
//! (aligned with `nvdriver/src/nvidia/src/gpu/gr_fecs_start.rs`).
#![forbid(unsafe_code)]

use super::falcon::FalconUnit;
use crate::gpu::MmioAccess;
use nv_win_abi::NvStatus;

pub const FECS_CTXSW_CONTROL: u32 = 0x0040_9044;
pub const FECS_METHOD_DATA: u32 = 0x0040_9500;
pub const FECS_METHOD_PUSH: u32 = 0x0040_9504;
pub const FECS_MAILBOX0: u32 = 0x0040_9800;
pub const FECS_MAILBOX6: u32 = 0x0040_9818;
pub const FECS_HOST_INTERRUPT_ENABLE: u32 = 0x0040_9c24;
pub const FECS_HOST_INTERRUPT_VALUE: u32 = 0x000e_0002;
pub const LTC_COUNT_REG: u32 = 0x0012_006c;

pub const METHOD_WATCHDOG: u32 = 0x21;
pub const WATCHDOG_DATA: u32 = 0x3fff_ffff;
/// FECS context-buffer size query methods: `[main, zcull, pm, preempt]`.
pub const SIZE_METHODS: [u32; 4] = [0x10, 0x16, 0x25, 0x1a];

/// Discovered Graphics (`GR`) context sizes & LTC topology from FECS/GPCCS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GrContextInfo {
    pub main_ctx_bytes: u32,
    pub zcull_ctx_bytes: u32,
    pub pm_ctx_bytes: u32,
    pub preempt_ctx_bytes: u32,
    pub ltc_count: u32,
    pub fecs_ready: bool,
}

/// Starts LS FECS + GPCCS, arms the FECS watchdog (`method 0x21`), enables host interrupts
/// (`0x409c24 = 0xe0002`), and queries FECS context buffer sizes (`0x10`, `0x16`, `0x25`, `0x1a`).
pub fn start_gr_fecs_and_discover_context(
    mmio: &mut impl MmioAccess,
) -> Result<GrContextInfo, NvStatus> {
    // Clear bit 31 of FECS_CTXSW_CONTROL before starting FECS/GPCCS.
    let ctl = mmio.read32(FECS_CTXSW_CONTROL);
    mmio.write32(FECS_CTXSW_CONTROL, ctl & 0x7fff_ffff);

    let _ = FalconUnit::FECS.start(mmio, 0, false, 1)?;
    let _ = FalconUnit::GPCCS.start(mmio, 0, false, 1)?;

    // Wait for FECS mailbox 0 == 1 (initial boot handshake).
    if mmio.read32(FECS_MAILBOX0) == 0 {
        return Err(NvStatus::TIMEOUT);
    }
    let mb6 = mmio.read32(FECS_MAILBOX6);
    if matches!(mb6, 0x16..=0x18) {
        return Err(NvStatus::NOT_SUPPORTED);
    }

    // Arm FECS watchdog and host interrupt mask.
    mmio.write32(FECS_MAILBOX0, 0);
    mmio.write32(FECS_METHOD_DATA, WATCHDOG_DATA);
    mmio.write32(FECS_METHOD_PUSH, METHOD_WATCHDOG);
    mmio.write32(FECS_HOST_INTERRUPT_ENABLE, FECS_HOST_INTERRUPT_VALUE);

    // Query main / zcull / pm / preempt context sizes.
    let mut sizes = [0u32; 4];
    for (slot, &method) in sizes.iter_mut().zip(SIZE_METHODS.iter()) {
        mmio.write32(FECS_MAILBOX0, 0);
        mmio.write32(FECS_METHOD_DATA, 0);
        mmio.write32(FECS_METHOD_PUSH, method);
        let sz = mmio.read32(FECS_MAILBOX0);
        if sz == 0 {
            return Err(NvStatus::TIMEOUT);
        }
        *slot = sz;
    }

    let ltc_count = (mmio.read32(LTC_COUNT_REG) & 0x1f).max(1);
    Ok(GrContextInfo {
        main_ctx_bytes: sizes[0],
        zcull_ctx_bytes: sizes[1],
        pm_ctx_bytes: sizes[2],
        preempt_ctx_bytes: sizes[3],
        ltc_count,
        fecs_ready: true,
    })
}

#[cfg(test)]
#[path = "gr/tests.rs"]
mod tests;
