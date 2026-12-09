//! GA10x falcon reset and RISC-V core control (SEC2 and GSP).
//!
//! Evidence `[A]`: NVIDIA open-gpu-kernel-modules 620.85.02 (`kernel_gsp_tu102.c:763-785`,
//! `kernel_sec2_tu102.c:64-85`, `kernel_falcon_ga102.c`, `kernel_falcon_tu102.c:177-212`), register values
//! checked against `published/ampere/ga102/dev_{gsp,sec_pri,falcon_v4,falcon_second_pri,riscv_pri}.h`.
//! Offline fake-MMIO tests only; NOT run on hardware. Offsets are BAR0-absolute.
//!
//! Not modelled: `PFALCON.RM = chipId0` write after a falcon-mode reset, the emulation pre-reset timeout,
//! and the GPU-in-reset early return.

use crate::gpu::MmioAccess;

/// One falcon engine's register blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FalconBlock {
    /// `NV_P{GSP,SEC}` register base (PFALCON block).
    pub base: u32,
    /// Absolute `NV_P*_FALCON_ENGINE` reset register.
    pub engine: u32,
    /// Second-pri / RISC-V register base (`NV_FALCON2_*_BASE`).
    pub riscv_base: u32,
}

pub const GSP: FalconBlock = FalconBlock {
    base: 0x11_0000,
    engine: 0x11_03c0,
    riscv_base: 0x11_1000,
};
pub const SEC2: FalconBlock = FalconBlock {
    base: 0x84_0000,
    engine: 0x84_03c0,
    riscv_base: 0x84_1000,
};
/// FBIF register bases (`NV_P*_FBIF_BASE`).
pub const GSP_FBIF: u32 = 0x11_0600;
pub const SEC2_FBIF: u32 = 0x84_0600;

const HWCFG2: u32 = 0x0f4;
const HWCFG2_MEM_SCRUBBING: u32 = 1 << 12;
const HWCFG2_RESET_READY: u32 = 1 << 31;
const HWCFG2_RISCV: u32 = 1 << 10;
const RISCV_CPUCTL: u32 = 0x388;
const RISCV_CPUCTL_HALTED: u32 = 1 << 4;
const RISCV_CPUCTL_ACTIVE: u32 = 1 << 7;
const RISCV_BCR_CTRL: u32 = 0x668;
/// `NV_PFALCON_FALCON_RM`: the RM writes `chipId0` (PMC_BOOT_0) here after a reset.
const FALCON_RM: u32 = 0x084;
const BCR_VALID: u32 = 1 << 0;
const BCR_CORE_RISCV: u32 = 1 << 4;
const BCR_BRFETCH: u32 = 1 << 8;
/// `FLCN_RESET_PROPAGATION_DELAY_COUNT` (`falcon_common.h:64`).
pub const RESET_PROPAGATION_READS: u32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CtlError {
    ScrubTimeout,
    HaltTimeout,
    /// `kflcnSwitchToFalcon_GA102`: BCR never reported VALID after selecting the falcon core.
    SwitchTimeout,
}

fn engine_reset<M: MmioAccess>(m: &mut M, b: FalconBlock) {
    m.write32(b.engine, 1);
    for _ in 0..RESET_PROPAGATION_READS {
        m.read32(b.engine);
    }
    m.write32(b.engine, 0);
    for _ in 0..RESET_PROPAGATION_READS {
        m.read32(b.engine);
    }
}

/// `kflcnPreResetWait_GA102`: bounded wait for `HWCFG2.RESET_READY`; timing out is not an error.
fn pre_reset_wait<M: MmioAccess>(m: &M, b: FalconBlock, limit: u32) {
    for _ in 0..limit {
        if m.read32(b.base + HWCFG2) & HWCFG2_RESET_READY != 0 {
            return;
        }
    }
}

/// `kflcnWaitForResetToFinish_GA102`: wait for `HWCFG2.MEM_SCRUBBING` to read DONE (0).
pub fn wait_scrub_done<M: MmioAccess>(m: &M, b: FalconBlock, limit: u32) -> Result<(), CtlError> {
    for _ in 0..limit {
        if m.read32(b.base + HWCFG2) & HWCFG2_MEM_SCRUBBING == 0 {
            return Ok(());
        }
    }
    Err(CtlError::ScrubTimeout)
}

/// `kflcnResetIntoRiscv_GA102`: pre-wait, engine reset, scrub wait, select the RISC-V core in BCR.
pub fn reset_into_riscv<M: MmioAccess>(
    m: &mut M,
    b: FalconBlock,
    limit: u32,
) -> Result<(), CtlError> {
    pre_reset_wait(m, b, limit);
    engine_reset(m, b);
    wait_scrub_done(m, b, limit)?;
    m.write32(
        b.riscv_base + RISCV_BCR_CTRL,
        BCR_CORE_RISCV | BCR_VALID | BCR_BRFETCH,
    );
    Ok(())
}

/// `kflcnSwitchToFalcon_GA102`: if the RISC-V core is present and selected, select the falcon core and wait for
/// BCR `VALID`. Releases the priv lockdown a RISC-V-selected core imposes on falcon registers (they read
/// `0xbadf5620` until this is done; found by VM run #7).
pub fn switch_to_falcon<M: MmioAccess>(
    m: &mut M,
    b: FalconBlock,
    limit: u32,
) -> Result<(), CtlError> {
    if !riscv_enabled(m, b) {
        return Ok(());
    }
    let bcr = m.read32(b.riscv_base + RISCV_BCR_CTRL);
    if bcr & BCR_CORE_RISCV == 0 {
        return Ok(());
    }
    m.write32(b.riscv_base + RISCV_BCR_CTRL, 0); // CORE_SELECT_FALCON
    for _ in 0..limit {
        if m.read32(b.riscv_base + RISCV_BCR_CTRL) & BCR_VALID != 0 {
            return Ok(());
        }
    }
    Err(CtlError::SwitchTimeout)
}

/// `kflcnReset_TU102` on GA10x: pre-wait, engine reset, scrub wait, switch to the falcon core, then write
/// `PMC_BOOT_0` to `FALCON_RM`.
pub fn reset<M: MmioAccess>(m: &mut M, b: FalconBlock, limit: u32) -> Result<(), CtlError> {
    pre_reset_wait(m, b, limit);
    engine_reset(m, b);
    wait_scrub_done(m, b, limit)?;
    switch_to_falcon(m, b, limit)?;
    let boot0 = m.read32(0);
    m.write32(b.base + FALCON_RM, boot0);
    Ok(())
}

/// `kflcnIsRiscvCpuEnabled_TU102`: `HWCFG2.RISCV`.
pub fn riscv_enabled<M: MmioAccess>(m: &M, b: FalconBlock) -> bool {
    m.read32(b.base + HWCFG2) & HWCFG2_RISCV != 0
}

/// `kflcnIsRiscvActive_GA102`: `RISCV_CPUCTL.ACTIVE_STAT`.
pub fn riscv_active<M: MmioAccess>(m: &M, b: FalconBlock) -> bool {
    m.read32(b.riscv_base + RISCV_CPUCTL) & RISCV_CPUCTL_ACTIVE != 0
}

/// `kflcnWaitForHaltRiscv_GA102`: poll `RISCV_CPUCTL.HALTED`.
pub fn wait_riscv_halt<M: MmioAccess>(m: &M, b: FalconBlock, limit: u32) -> Result<(), CtlError> {
    for _ in 0..limit {
        if m.read32(b.riscv_base + RISCV_CPUCTL) & RISCV_CPUCTL_HALTED != 0 {
            return Ok(());
        }
    }
    Err(CtlError::HaltTimeout)
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use core::cell::RefCell;
    use std::vec::Vec;

    #[derive(Default)]
    struct Fake {
        log: RefCell<Vec<(char, u32, u32)>>,
        hwcfg2: u32,
        cpuctl: u32,
    }
    impl MmioAccess for Fake {
        fn read32(&self, off: u32) -> u32 {
            self.log.borrow_mut().push(('r', off, 0));
            if off == SEC2.base + HWCFG2 || off == GSP.base + HWCFG2 {
                return self.hwcfg2;
            }
            if off == GSP.riscv_base + RISCV_CPUCTL {
                return self.cpuctl;
            }
            0
        }
        fn write32(&mut self, off: u32, v: u32) {
            self.log.borrow_mut().push(('w', off, v));
        }
    }

    #[test]
    fn reset_pulses_engine_with_ten_reads_each_side() {
        let mut f = Fake {
            hwcfg2: HWCFG2_RESET_READY,
            ..Default::default()
        };
        reset(&mut f, GSP, 4).unwrap();
        let log = f.log.borrow();
        let ev: Vec<_> = log.iter().filter(|e| e.1 == GSP.engine).collect();
        assert_eq!(ev.len() as u32, 2 + 2 * RESET_PROPAGATION_READS);
        assert_eq!(*ev[0], ('w', GSP.engine, 1));
        assert!(ev[1..11].iter().all(|e| e.0 == 'r'));
        assert_eq!(*ev[11], ('w', GSP.engine, 0));
        assert!(ev[12..].iter().all(|e| e.0 == 'r'));
    }

    #[test]
    fn reset_switches_a_riscv_selected_core_to_falcon_and_writes_rm() {
        struct R {
            bcr: core::cell::Cell<u32>,
            log: RefCell<Vec<(u32, u32)>>,
        }
        impl MmioAccess for R {
            fn read32(&self, off: u32) -> u32 {
                if off == GSP.base + HWCFG2 {
                    return HWCFG2_RESET_READY | HWCFG2_RISCV;
                }
                if off == GSP.riscv_base + RISCV_BCR_CTRL {
                    return self.bcr.get();
                }
                if off == 0 {
                    return 0x174a_1000;
                }
                0
            }
            fn write32(&mut self, off: u32, v: u32) {
                self.log.borrow_mut().push((off, v));
                if off == GSP.riscv_base + RISCV_BCR_CTRL {
                    self.bcr.set(BCR_VALID); // falcon selected, valid
                }
            }
        }
        let mut r = R {
            bcr: core::cell::Cell::new(BCR_CORE_RISCV | BCR_VALID),
            log: RefCell::new(Vec::new()),
        };
        reset(&mut r, GSP, 4).unwrap();
        let log = r.log.borrow();
        assert!(log.contains(&(GSP.riscv_base + RISCV_BCR_CTRL, 0)));
        assert_eq!(*log.last().unwrap(), (GSP.base + FALCON_RM, 0x174a_1000));
        // BCR write comes after the engine reset pulse.
        let bcr_i = log
            .iter()
            .position(|e| e.0 == GSP.riscv_base + RISCV_BCR_CTRL)
            .unwrap();
        let eng_i = log.iter().rposition(|e| e.0 == GSP.engine).unwrap();
        assert!(bcr_i > eng_i);
    }

    #[test]
    fn riscv_reset_programs_bcr_after_scrub() {
        let mut f = Fake {
            hwcfg2: HWCFG2_RESET_READY,
            ..Default::default()
        };
        reset_into_riscv(&mut f, SEC2, 4).unwrap();
        let log = f.log.borrow();
        assert_eq!(*log.last().unwrap(), ('w', 0x84_1000 + 0x668, 0x111));
    }

    #[test]
    fn scrub_never_done_times_out_and_skips_bcr() {
        let mut f = Fake {
            hwcfg2: HWCFG2_MEM_SCRUBBING,
            ..Default::default()
        };
        assert_eq!(
            reset_into_riscv(&mut f, GSP, 3),
            Err(CtlError::ScrubTimeout)
        );
        assert!(!f
            .log
            .borrow()
            .iter()
            .any(|e| e.1 == GSP.riscv_base + RISCV_BCR_CTRL));
    }

    #[test]
    fn riscv_status_bits() {
        let f = Fake {
            hwcfg2: HWCFG2_RISCV,
            cpuctl: RISCV_CPUCTL_ACTIVE,
            ..Default::default()
        };
        assert!(riscv_enabled(&f, GSP));
        assert!(riscv_active(&f, GSP));
        assert_eq!(wait_riscv_halt(&f, GSP, 2), Err(CtlError::HaltTimeout));
        let f = Fake {
            cpuctl: RISCV_CPUCTL_HALTED,
            ..Default::default()
        };
        assert_eq!(wait_riscv_halt(&f, GSP, 2), Ok(()));
        assert!(!riscv_active(&f, GSP));
    }
}
