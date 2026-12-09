//! GA10x GSP-RM bootstrap, stage one (up to "RISC-V started"): FWSEC-FRTS, RISC-V reset, LibOS args, Booter Load.
//!
//! Evidence `[A]`: sequence from `kgspBootstrap_TU102` (`kernel_gsp_tu102.c:349-410`, normal boot, no scrubber) and
//! `kgspExecuteBooterLoad_TU102` (`kernel_gsp_booter_tu102.c:81-122`), composed from the tested helpers in
//! `ga10x_{falcon_ctl,hs_falcon,gfw}`. Offline scripted-fake tests only; NOT run on hardware.
//!
//! Stage two (status queue init, `GSP_INIT` RPC, system info) reuses the existing GSP transport and is not here.
//! The caller must already have staged the FWSEC/Booter images in system memory (with the FRTS command patched into
//! FWSEC DMEM and the signature copied), populated and DMA-mapped the WPR metadata and LibOS init arguments, and
//! computed the physical addresses below.

use crate::gpu::ga10x_falcon_ctl::{
    self as ctl, CtlError, FalconBlock, GSP, GSP_FBIF, SEC2, SEC2_FBIF,
};
use crate::gpu::ga10x_gfw::{self as gfw, GfwError};
use crate::gpu::ga10x_hs_falcon::{self as hs, HsError, HsUcode};
use crate::gpu::MmioAccess;

const FALCON_MAILBOX0: u32 = 0x040;
const FALCON_MAILBOX1: u32 = 0x044;
const FALCON_OS: u32 = 0x080;
/// `INTERRUPT_PROCESSOR_SUSPENDED_VALUE` in GSP MAILBOX0 (`kernel_gsp_tu102.c:199-214`).
const MAILBOX0_SUSPENDED: u32 = 0x8000_0000;

/// An HS ucode already staged in system memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StagedUcode {
    pub ucode: HsUcode,
    /// System physical address of the staged image (IMEM then DMEM).
    pub phys: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BootPlan {
    /// FWSEC ucode (FRTS command patched in). Required when `frts_size > 0`.
    pub fwsec: Option<StagedUcode>,
    pub frts_offset: u64,
    pub frts_size: u64,
    pub booter_load: StagedUcode,
    /// System physical address of the WPR metadata (Booter Load argument).
    pub wpr_meta_phys: u64,
    /// System physical address of the LibOS init arguments (GSP mailboxes).
    pub libos_args_phys: u64,
    /// `RM_RISCV_UCODE_DESC.appVersion`, written to GSP `FALCON_OS`.
    pub riscv_app_version: u32,
    /// Poll budget per wait (iterations).
    pub poll_limit: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootError {
    Reset(CtlError),
    Hs(HsError),
    Frts(GfwError),
    /// FRTS requested but no FWSEC image supplied.
    MissingFwsec,
    /// Booter finished with a non-zero MAILBOX0 error code.
    BooterFailed(u32),
    /// RISC-V neither active nor suspended after Booter (`NV_ERR_NOT_READY`).
    GspNotStarted,
}

impl From<CtlError> for BootError {
    fn from(e: CtlError) -> Self {
        BootError::Reset(e)
    }
}
impl From<HsError> for BootError {
    fn from(e: HsError) -> Self {
        BootError::Hs(e)
    }
}

fn fbif_of(b: FalconBlock) -> u32 {
    if b == GSP {
        GSP_FBIF
    } else {
        SEC2_FBIF
    }
}

/// Runs an HS ucode on `block`: load, arm, start, wait for halt.
fn run_hs<M: MmioAccess>(
    m: &mut M,
    block: FalconBlock,
    s: &StagedUcode,
    mb0: Option<u32>,
    mb1: Option<u32>,
    limit: u32,
) -> Result<(), BootError> {
    hs::load_hs_ucode(
        m,
        block.base,
        fbif_of(block),
        block.riscv_base,
        s.phys,
        &s.ucode,
        mb0,
        mb1,
        limit,
    )?;
    hs::start_cpu(m, block.base);
    hs::wait_for_halt(m, block.base, limit)?;
    Ok(())
}

/// FWSEC-FRTS only: reset the GSP falcon, run the (already patched) FWSEC image, then check the FRTS result
/// (WPR2 up, FRTS error code 0, PLM lowered, GFW boot complete). Usable on its own as a first silicon probe.
pub fn run_frts<M: MmioAccess>(
    m: &mut M,
    fwsec: &StagedUcode,
    frts_offset: u64,
    limit: u32,
) -> Result<(), BootError> {
    ctl::reset(m, GSP, limit)?;
    run_hs(m, GSP, fwsec, None, None, limit)?;
    gfw::check_frts_result(m, frts_offset).map_err(BootError::Frts)
}

/// FWSEC-SB (nouveau `nvkm_gsp_fwsec_sb`): reset the GSP falcon, run the SB-patched FWSEC image, then require the
/// FWSEC error code (`0x1400 + 0x15*4 = 0x1454`, low 16 bits) to be zero.
pub fn run_fwsec_sb<M: MmioAccess>(
    m: &mut M,
    fwsec: &StagedUcode,
    limit: u32,
) -> Result<(), BootError> {
    ctl::reset(m, GSP, limit)?;
    run_hs(m, GSP, fwsec, Some(0), None, limit)?;
    let err = m.read32(0x0000_1454) & 0xffff;
    if err != 0 {
        return Err(BootError::BooterFailed(err));
    }
    Ok(())
}

/// Booter Unload on SEC2 (`tu102_gsp_booter_unload`): skipped when WPR2 is already down; mailboxes carry `0xff`;
/// WPR2 must be down afterwards.
pub fn booter_unload<M: MmioAccess>(
    m: &mut M,
    booter: &StagedUcode,
    limit: u32,
) -> Result<(), BootError> {
    const WPR2_HI: u32 = 0x001f_a828;
    if m.read32(WPR2_HI) == 0 {
        return Ok(());
    }
    ctl::reset(m, SEC2, limit)?;
    run_hs(m, SEC2, booter, Some(0xff), Some(0xff), limit)?;
    if m.read32(WPR2_HI) != 0 {
        return Err(BootError::BooterFailed(0xffff_fff0));
    }
    Ok(())
}

/// Normal-boot stage one. Returns `Ok(())` once the GSP RISC-V core is active (or suspended waiting for the host).
pub fn bootstrap<M: MmioAccess>(m: &mut M, p: &BootPlan) -> Result<(), BootError> {
    let limit = p.poll_limit;

    // FWSEC-FRTS on the GSP falcon (`kgspBootstrap_TU102:373-378`).
    if p.frts_size > 0 {
        let fwsec = p.fwsec.as_ref().ok_or(BootError::MissingFwsec)?;
        run_frts(m, fwsec, p.frts_offset, limit)?;
    }

    // Reset the GSP falcon into RISC-V mode and hand over the LibOS arguments (`:380-383`).
    ctl::reset_into_riscv(m, GSP, limit)?;
    m.write32(GSP.base + FALCON_MAILBOX0, p.libos_args_phys as u32);
    m.write32(GSP.base + FALCON_MAILBOX1, (p.libos_args_phys >> 32) as u32);

    // Booter Load on SEC2: reset first, WPR-meta address in the mailboxes (`kgspExecuteBooterLoad_TU102`).
    ctl::reset(m, SEC2, limit)?;
    run_hs(
        m,
        SEC2,
        &p.booter_load,
        Some(p.wpr_meta_phys as u32),
        Some((p.wpr_meta_phys >> 32) as u32),
        limit,
    )?;
    let err = m.read32(SEC2.base + FALCON_MAILBOX0);
    if err != 0 {
        return Err(BootError::BooterFailed(err));
    }

    // Program FALCON_OS and confirm the CPU started (`:395-410`).
    m.write32(GSP.base + FALCON_OS, p.riscv_app_version);
    let suspended = m.read32(GSP.base + FALCON_MAILBOX0) & MAILBOX0_SUSPENDED != 0;
    if ctl::riscv_active(m, GSP) || suspended {
        Ok(())
    } else {
        Err(BootError::GspNotStarted)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use core::cell::RefCell;
    use std::vec::Vec;

    struct Dev {
        log: RefCell<Vec<(u32, u32)>>,
        booter_result: u32,
        riscv_active: bool,
        frts_err: u32,
        gsp_mb0: u32,
    }
    impl Dev {
        fn ok() -> Self {
            Dev {
                log: RefCell::new(Vec::new()),
                booter_result: 0,
                riscv_active: true,
                frts_err: 0,
                gsp_mb0: 0,
            }
        }
        fn wrote(&self, off: u32) -> Vec<u32> {
            self.log
                .borrow()
                .iter()
                .filter(|e| e.0 == off)
                .map(|e| e.1)
                .collect()
        }
        fn first_write_idx(&self, off: u32) -> usize {
            self.log.borrow().iter().position(|e| e.0 == off).unwrap()
        }
    }
    impl MmioAccess for Dev {
        fn read32(&self, off: u32) -> u32 {
            for b in [GSP, SEC2] {
                if off == b.base + 0x118 {
                    return 2; // DMATRFCMD: idle, not full
                }
                if off == b.base + 0x100 {
                    return 1 << 4; // CPUCTL: halted
                }
            }
            if off == SEC2.base + FALCON_MAILBOX0 {
                return self.booter_result;
            }
            if off == GSP.base + FALCON_MAILBOX0 {
                return self.gsp_mb0;
            }
            if off == GSP.riscv_base + 0x388 {
                return if self.riscv_active { 1 << 7 } else { 0 };
            }
            match off {
                gfw::VBIOS_SCRATCH_0E => self.frts_err << 16,
                gfw::WPR2_ADDR_HI => 0x2000 << 4,
                gfw::WPR2_ADDR_LO => 0x1234 << 4,
                _ => 0,
            }
        }
        fn write32(&mut self, off: u32, v: u32) {
            self.log.borrow_mut().push((off, v));
        }
    }

    fn staged(id: u32, phys: u64) -> StagedUcode {
        StagedUcode {
            ucode: HsUcode {
                imem_size: 256,
                dmem_size: 256,
                data_offset: 256,
                imem_va: 0x100,
                ucode_id: id,
                ..Default::default()
            },
            phys,
        }
    }

    fn plan() -> BootPlan {
        BootPlan {
            fwsec: Some(staged(1, 0x10_0000)),
            frts_offset: 0x1234 << 12,
            frts_size: 0x10_0000,
            booter_load: staged(2, 0x20_0000),
            wpr_meta_phys: 0x0000_0001_8000_0000,
            libos_args_phys: 0x0000_0002_0000_1000,
            riscv_app_version: 0x77,
            poll_limit: 4,
        }
    }

    #[test]
    fn happy_path_orders_fwsec_riscv_booter() {
        let mut d = Dev::ok();
        assert_eq!(bootstrap(&mut d, &plan()), Ok(()));
        // FWSEC (ucode id 1) is armed before the GSP RISC-V BCR, which precedes Booter (id 2).
        let fwsec = d.first_write_idx(GSP.riscv_base + 0x198);
        let bcr = d.first_write_idx(GSP.riscv_base + 0x668);
        let booter = d.first_write_idx(SEC2.riscv_base + 0x198);
        assert!(fwsec < bcr && bcr < booter);
        assert_eq!(d.wrote(GSP.riscv_base + 0x198), [1]);
        assert_eq!(d.wrote(SEC2.riscv_base + 0x198), [2]);
        // LibOS args in GSP mailboxes (written once; HS FWSEC writes none), Booter gets the WPR-meta address.
        assert_eq!(d.wrote(GSP.base + FALCON_MAILBOX0), [0x0000_1000]);
        assert_eq!(d.wrote(GSP.base + FALCON_MAILBOX1), [2]);
        assert_eq!(d.wrote(SEC2.base + FALCON_MAILBOX0), [0x8000_0000]);
        assert_eq!(d.wrote(SEC2.base + FALCON_MAILBOX1), [1]);
        assert_eq!(d.wrote(GSP.base + FALCON_OS), [0x77]);
    }

    #[test]
    fn frts_skipped_when_size_zero() {
        let mut d = Dev::ok();
        let mut p = plan();
        p.frts_size = 0;
        p.fwsec = None;
        assert_eq!(bootstrap(&mut d, &p), Ok(()));
        assert!(d.wrote(GSP.riscv_base + 0x198).is_empty());
    }

    #[test]
    fn failures_are_reported() {
        let mut p = plan();
        p.fwsec = None;
        assert_eq!(bootstrap(&mut Dev::ok(), &p), Err(BootError::MissingFwsec));

        let mut d = Dev::ok();
        d.frts_err = 5;
        assert_eq!(
            bootstrap(&mut d, &plan()),
            Err(BootError::Frts(GfwError::FrtsErrCode(5)))
        );
        assert!(d.wrote(SEC2.riscv_base + 0x198).is_empty()); // Booter never ran

        let mut d = Dev::ok();
        d.booter_result = 0x1f;
        assert_eq!(
            bootstrap(&mut d, &plan()),
            Err(BootError::BooterFailed(0x1f))
        );

        let mut d = Dev::ok();
        d.riscv_active = false;
        assert_eq!(bootstrap(&mut d, &plan()), Err(BootError::GspNotStarted));
        d.gsp_mb0 = MAILBOX0_SUSPENDED;
        assert_eq!(bootstrap(&mut d, &plan()), Ok(()));
    }
}
