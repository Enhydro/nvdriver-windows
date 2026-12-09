//! GA10x WPR2 / GFW-boot / FWSEC-FRTS result checks (register level).
//!
//! Evidence `[A]`: `kgspIsWpr2Up_TU102` (`kernel_gsp_tu102.c:1047-1057`), `gpuWaitForGfwBootComplete_TU102`
//! (`kern_gpu_tu102.c:~407-491`), FRTS success checks (`kern_vbios_tu102.c:997-1034`). Register values verified against
//! `published/{turing/tu102,ampere/ga102}/dev_{fb,gc6_island,gc6_island_addendum,bus}.h`.
//! Offline fake-MMIO tests only; NOT run on hardware. Offsets are BAR0-absolute.

use crate::gpu::ga10x_falcon_ctl::GSP;
use crate::gpu::ga10x_hs_falcon::{wait_for_halt, HsError};
use crate::gpu::MmioAccess;

pub const WPR2_ADDR_LO: u32 = 0x001f_a824;
pub const WPR2_ADDR_HI: u32 = 0x001f_a828;
/// `NV_PGC6_AON_SECURE_SCRATCH_GROUP_05_PRIV_LEVEL_MASK` (READ_PROTECTION_LEVEL0 = bit 0).
pub const GC6_PLM: u32 = 0x0011_8128;
/// `NV_PGC6_AON_SECURE_SCRATCH_GROUP_05(0)` = GFW_BOOT (PROGRESS = bits 7:0).
pub const GFW_BOOT: u32 = 0x0011_8234;
pub const GFW_BOOT_COMPLETED: u32 = 0xff;
/// `NV_PBUS_VBIOS_SCRATCH(0x0e)`; FRTS_ERR_CODE = bits 31:16.
pub const VBIOS_SCRATCH_0E: u32 = 0x0000_1438;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GfwError {
    /// GSP falcon (running FWSEC) did not halt in time.
    HaltTimeout,
    /// FWSEC did not lower the privilege-level mask.
    PlmNotLowered,
    /// GFW boot progress is not 0xFF.
    NotComplete(u32),
    FrtsErrCode(u32),
    Wpr2NotUp,
    /// `WPR2_ADDR_LO.VAL` did not equal `frtsOffset >> 12`.
    Wpr2LoMismatch {
        lo_val: u32,
    },
}

/// `NV_PFB_PRI_MMU_WPR2_ADDR_{LO,HI}_VAL` = bits 31:4 (the address >> 12).
const fn val(reg: u32) -> u32 {
    (reg >> 4) & 0x0fff_ffff
}

/// `kgspIsWpr2Up`: `WPR2_ADDR_HI.VAL != 0`.
pub fn wpr2_up<M: MmioAccess>(m: &M) -> bool {
    val(m.read32(WPR2_ADDR_HI)) != 0
}

/// `gpuWaitForGfwBootComplete`: GSP falcon halted, PLM lowered, GFW progress completed.
pub fn gfw_boot_complete<M: MmioAccess>(m: &M, halt_limit: u32) -> Result<(), GfwError> {
    wait_for_halt(m, GSP.base, halt_limit).map_err(|e| match e {
        HsError::HaltTimeout | HsError::DmaTimeout => GfwError::HaltTimeout,
    })?;
    if m.read32(GC6_PLM) & 1 == 0 {
        return Err(GfwError::PlmNotLowered);
    }
    let progress = m.read32(GFW_BOOT) & 0xff;
    if progress != GFW_BOOT_COMPLETED {
        return Err(GfwError::NotComplete(progress));
    }
    Ok(())
}

/// Success checks after FWSEC-FRTS: error code NONE, WPR2 up, WPR2 start equals the FRTS offset.
pub fn check_frts_result<M: MmioAccess>(m: &M, frts_offset: u64) -> Result<(), GfwError> {
    let err = m.read32(VBIOS_SCRATCH_0E) >> 16;
    if err != 0 {
        return Err(GfwError::FrtsErrCode(err));
    }
    if !wpr2_up(m) {
        return Err(GfwError::Wpr2NotUp);
    }
    let lo = val(m.read32(WPR2_ADDR_LO));
    if u64::from(lo) != frts_offset >> 12 {
        return Err(GfwError::Wpr2LoMismatch { lo_val: lo });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Regs {
        cpuctl: u32,
        plm: u32,
        gfw: u32,
        scratch: u32,
        lo: u32,
        hi: u32,
    }
    impl Regs {
        fn good() -> Self {
            Regs {
                cpuctl: 1 << 4,
                plm: 1,
                gfw: 0xff,
                scratch: 0,
                lo: 0x1234 << 4,
                hi: 0x2000 << 4,
            }
        }
    }
    impl MmioAccess for Regs {
        fn read32(&self, off: u32) -> u32 {
            match off {
                o if o == GSP.base + 0x100 => self.cpuctl,
                GC6_PLM => self.plm,
                GFW_BOOT => self.gfw,
                VBIOS_SCRATCH_0E => self.scratch,
                WPR2_ADDR_LO => self.lo,
                WPR2_ADDR_HI => self.hi,
                _ => 0,
            }
        }
        fn write32(&mut self, _: u32, _: u32) {}
    }

    #[test]
    fn wpr2_up_tracks_hi_val() {
        let mut r = Regs::good();
        assert!(wpr2_up(&r));
        r.hi = 0xf; // low nibble is not part of VAL
        assert!(!wpr2_up(&r));
    }

    #[test]
    fn gfw_boot_conditions() {
        assert_eq!(gfw_boot_complete(&Regs::good(), 2), Ok(()));
        let mut r = Regs::good();
        r.cpuctl = 0;
        assert_eq!(gfw_boot_complete(&r, 2), Err(GfwError::HaltTimeout));
        let mut r = Regs::good();
        r.plm = 0;
        assert_eq!(gfw_boot_complete(&r, 2), Err(GfwError::PlmNotLowered));
        let mut r = Regs::good();
        r.gfw = 0xa5;
        assert_eq!(gfw_boot_complete(&r, 2), Err(GfwError::NotComplete(0xa5)));
    }

    #[test]
    fn frts_result_checks() {
        let frts = 0x1234u64 << 12;
        assert_eq!(check_frts_result(&Regs::good(), frts), Ok(()));
        let mut r = Regs::good();
        r.scratch = 0x0003_0000;
        assert_eq!(check_frts_result(&r, frts), Err(GfwError::FrtsErrCode(3)));
        let mut r = Regs::good();
        r.hi = 0;
        assert_eq!(check_frts_result(&r, frts), Err(GfwError::Wpr2NotUp));
        assert_eq!(
            check_frts_result(&Regs::good(), frts + 0x1000),
            Err(GfwError::Wpr2LoMismatch { lo_val: 0x1234 })
        );
    }
}
