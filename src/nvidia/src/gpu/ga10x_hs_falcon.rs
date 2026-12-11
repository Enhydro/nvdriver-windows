//! GA10x "boot from HS" falcon ucode loader (used for Booter Load/Unload on SEC2).
//!
//! Evidence `[A]`: derived from NVIDIA open-gpu-kernel-modules 620.85.02,
//! `kernel_gsp_falcon_ga102.c:104-299` (see `analysis/ampere-ga10x-gsp-boot.md` section 5b) and register
//! values from `published/ampere/ga102/{dev_falcon_v4,dev_fbif_v4,dev_falcon_second_pri}.h`.
//! Offline-tested against a fake MMIO only; NOT run on hardware.
//!
//! Scope: ctx-request disable, DMA of IMEM/DMEM, BROM/PKC setup, BOOTVEC and mailboxes (`load_hs_ucode`),
//! plus CPU start and halt wait (`start_cpu`, `wait_for_halt`; `kernel_falcon_tu102.c:236-258,332-355`).

use crate::gpu::MmioAccess;

// Falcon-relative register offsets (dev_falcon_v4.h).
pub const FALCON_MAILBOX0: u32 = 0x040;
pub const FALCON_MAILBOX1: u32 = 0x044;
pub const FALCON_BOOTVEC: u32 = 0x104;
pub const FALCON_DMATRFBASE: u32 = 0x110;
pub const FALCON_DMATRFMOFFS: u32 = 0x114;
pub const FALCON_DMATRFCMD: u32 = 0x118;
pub const FALCON_DMATRFFBOFFS: u32 = 0x11c;
pub const FALCON_DMATRFBASE1: u32 = 0x128;
pub const FALCON_CPUCTL: u32 = 0x100;
pub const FALCON_DMACTL: u32 = 0x10c;
pub const FALCON_CPUCTL_ALIAS: u32 = 0x130;
pub const CPUCTL_STARTCPU: u32 = 1 << 1;
pub const CPUCTL_HALTED: u32 = 1 << 4;
pub const CPUCTL_ALIAS_EN: u32 = 1 << 6;
// FBIF-relative (dev_fbif_v4.h).
pub const FBIF_CTL: u32 = 0x024;
pub const FBIF_CTL_ALLOW_PHYS_NO_CTX: u32 = 1 << 7;
// FBIF-relative (dev_fbif_v4.h): TRANSCFG(i) = i * 4.
pub const FBIF_TRANSCFG0: u32 = 0x000;
// RISC-V/second-pri-relative (dev_falcon_second_pri.h).
pub const FALCON2_MOD_SEL: u32 = 0x180;
pub const FALCON2_BROM_CURR_UCODE_ID: u32 = 0x198;
pub const FALCON2_BROM_ENGIDMASK: u32 = 0x19c;
pub const FALCON2_BROM_PARAADDR0: u32 = 0x210;

pub const DMATRFCMD_FULL: u32 = 1 << 0;
pub const DMATRFCMD_IDLE: u32 = 1 << 1;
const DMATRFCMD_SEC_SHIFT: u32 = 2;
const DMATRFCMD_IMEM: u32 = 1 << 4;
// WRITE (bit 5) stays 0 = read from memory into the falcon.
const DMATRFCMD_SIZE_256B: u32 = 6 << 8;
// CTXDMA (14:12) stays 0.
const DMATRFCMD_SET_DMTAG: u32 = 1 << 16;
const TRANSCFG_TARGET_MASK: u32 = 0x3;
const TRANSCFG_TARGET_COHERENT_SYSMEM: u32 = 1;
const TRANSCFG_MEM_TYPE_PHYSICAL: u32 = 1 << 2;
const MOD_SEL_ALGO_RSA3K: u32 = 1;
/// `FLCN_BLK_ALIGNMENT`: DMA granule matching `_SIZE_256B`.
pub const DMA_BLOCK: u32 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HsError {
    /// DMATRFCMD did not reach the wanted state within the poll budget.
    DmaTimeout,
    /// The falcon did not halt within the poll budget.
    HaltTimeout,
}

/// Fields of a "boot from HS" ucode descriptor (`KernelGspFlcnUcodeBootFromHs`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HsUcode {
    pub imem_pa: u32,
    pub imem_va: u32,
    pub imem_size: u32,
    pub code_offset: u32,
    pub dmem_pa: u32,
    /// `None` models `FLCN_DMEM_VA_INVALID`.
    pub dmem_va: Option<u32>,
    pub dmem_size: u32,
    pub data_offset: u32,
    pub hs_sig_dmem_addr: u32,
    pub engine_id_mask: u32,
    pub ucode_id: u32,
}

/// Builds the DMATRFCMD word for an IMEM (secure) or DMEM read.
pub const fn dma_cmd(imem: bool, set_dmtag: bool) -> u32 {
    let mut c = DMATRFCMD_SIZE_256B;
    if imem {
        c |= DMATRFCMD_IMEM | (1 << DMATRFCMD_SEC_SHIFT);
    }
    if set_dmtag {
        c |= DMATRFCMD_SET_DMTAG;
    }
    c
}

fn poll<M: MmioAccess>(m: &M, base: u32, mask: u32, want: u32, limit: u32) -> Result<(), HsError> {
    for _ in 0..limit {
        if m.read32(base + FALCON_DMATRFCMD) & mask == want {
            return Ok(());
        }
    }
    Err(HsError::DmaTimeout)
}

#[allow(clippy::too_many_arguments)]
fn dma_transfer<M: MmioAccess>(
    m: &mut M,
    base: u32,
    mut dest: u32,
    mut mem_off: u32,
    src_phys: u64,
    size: u32,
    cmd: u32,
    limit: u32,
) -> Result<(), HsError> {
    poll(m, base, DMATRFCMD_FULL, 0, limit)?;
    let src = src_phys >> 8;
    m.write32(base + FALCON_DMATRFBASE, src as u32);
    m.write32(base + FALCON_DMATRFBASE1, ((src >> 32) as u32) & 0x1ff);
    let mut done = 0;
    while done < size {
        poll(m, base, DMATRFCMD_FULL, 0, limit)?;
        m.write32(base + FALCON_DMATRFMOFFS, dest);
        m.write32(base + FALCON_DMATRFFBOFFS, mem_off);
        m.write32(base + FALCON_DMATRFCMD, cmd);
        done += DMA_BLOCK;
        dest += DMA_BLOCK;
        mem_off += DMA_BLOCK;
    }
    // GA10x has no TCM tagging: wait for idle before the next operation.
    poll(m, base, DMATRFCMD_IDLE, DMATRFCMD_IDLE, limit)
}

/// Loads `u` (located at system physical address `ucode_phys`) into the falcon at `base` and arms it
/// (BROM/PKC params, BOOTVEC, mailboxes). The caller must have reset the falcon and must start it.
#[allow(clippy::too_many_arguments)]
pub fn load_hs_ucode<M: MmioAccess>(
    m: &mut M,
    base: u32,
    fbif_base: u32,
    riscv_base: u32,
    ucode_phys: u64,
    u: &HsUcode,
    mailbox0: Option<u32>,
    mailbox1: Option<u32>,
    poll_limit: u32,
) -> Result<(), HsError> {
    // Disable context requirement: allow physical addresses without a ctx, DMA without block bind.
    let c = m.read32(fbif_base + FBIF_CTL);
    m.write32(fbif_base + FBIF_CTL, c | FBIF_CTL_ALLOW_PHYS_NO_CTX);
    m.write32(base + FALCON_DMACTL, 0);

    let t = m.read32(fbif_base + FBIF_TRANSCFG0);
    let t =
        (t & !TRANSCFG_TARGET_MASK) | TRANSCFG_TARGET_COHERENT_SYSMEM | TRANSCFG_MEM_TYPE_PHYSICAL;
    m.write32(fbif_base + FBIF_TRANSCFG0, t);

    // IMEM: source = ucode + codeOffset - imemVa; fb offset = imemVa.
    let src = ucode_phys
        .wrapping_add(u64::from(u.code_offset))
        .wrapping_sub(u64::from(u.imem_va));
    dma_transfer(
        m,
        base,
        u.imem_pa,
        u.imem_va,
        src,
        u.imem_size,
        dma_cmd(true, false),
        poll_limit,
    )?;

    // DMEM: with a valid dmemVa the source is shifted down by it and the fb offset is dmemVa.
    let (mem_off, src) = match u.dmem_va {
        Some(va) => (
            va,
            ucode_phys
                .wrapping_add(u64::from(u.data_offset))
                .wrapping_sub(u64::from(va)),
        ),
        None => (0, ucode_phys.wrapping_add(u64::from(u.data_offset))),
    };
    dma_transfer(
        m,
        base,
        u.dmem_pa,
        mem_off,
        src,
        u.dmem_size,
        dma_cmd(false, u.dmem_va.is_some()),
        poll_limit,
    )?;

    m.write32(riscv_base + FALCON2_BROM_PARAADDR0, u.hs_sig_dmem_addr);
    m.write32(riscv_base + FALCON2_BROM_ENGIDMASK, u.engine_id_mask);
    m.write32(riscv_base + FALCON2_BROM_CURR_UCODE_ID, u.ucode_id & 0xff);
    m.write32(riscv_base + FALCON2_MOD_SEL, MOD_SEL_ALGO_RSA3K);

    m.write32(base + FALCON_BOOTVEC, u.imem_va);
    if let Some(v) = mailbox0 {
        m.write32(base + FALCON_MAILBOX0, v);
    }
    if let Some(v) = mailbox1 {
        m.write32(base + FALCON_MAILBOX1, v);
    }
    Ok(())
}

/// Starts the falcon CPU, using the alias register when `ALIAS_EN` is set.
pub fn start_cpu<M: MmioAccess>(m: &mut M, base: u32) {
    if m.read32(base + FALCON_CPUCTL) & CPUCTL_ALIAS_EN != 0 {
        m.write32(base + FALCON_CPUCTL_ALIAS, CPUCTL_STARTCPU);
    } else {
        m.write32(base + FALCON_CPUCTL, CPUCTL_STARTCPU);
    }
}

/// Polls `CPUCTL.HALTED` at most `limit` times (callers convert wall-clock timeouts to a budget).
pub fn wait_for_halt<M: MmioAccess>(m: &M, base: u32, limit: u32) -> Result<(), HsError> {
    for _ in 0..limit {
        if m.read32(base + FALCON_CPUCTL) & CPUCTL_HALTED != 0 {
            return Ok(());
        }
    }
    Err(HsError::HaltTimeout)
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;
    use std::vec::Vec;

    struct Fake {
        writes: Vec<(u32, u32)>,
        transcfg: u32,
        stuck_full: bool,
        cpuctl: u32,
    }
    impl MmioAccess for Fake {
        fn read32(&self, off: u32) -> u32 {
            if off == 0x1000 + FBIF_TRANSCFG0 {
                return self.transcfg;
            }
            if off == 0x2000 + FALCON_CPUCTL {
                return self.cpuctl;
            }
            if off == 0x2000 + FALCON_DMATRFCMD {
                return if self.stuck_full {
                    DMATRFCMD_FULL
                } else {
                    DMATRFCMD_IDLE
                };
            }
            0
        }
        fn write32(&mut self, off: u32, v: u32) {
            self.writes.push((off, v));
        }
    }

    fn ucode() -> HsUcode {
        HsUcode {
            imem_pa: 0,
            imem_va: 0x100,
            imem_size: 512,
            code_offset: 0x300,
            dmem_pa: 0,
            dmem_va: None,
            dmem_size: 256,
            data_offset: 0x800,
            hs_sig_dmem_addr: 0x40,
            engine_id_mask: 0x4,
            ucode_id: 3,
        }
    }

    fn run(u: &HsUcode, stuck: bool) -> (Result<(), HsError>, Vec<(u32, u32)>) {
        let mut f = Fake {
            writes: Vec::new(),
            transcfg: 0xffff_fff0,
            stuck_full: stuck,
            cpuctl: 0,
        };
        let r = load_hs_ucode(
            &mut f,
            0x2000,
            0x1000,
            0x3000,
            0x1_2345_6700,
            u,
            Some(1),
            Some(2),
            4,
        );
        (r, f.writes)
    }

    #[test]
    fn cmd_words() {
        assert_eq!(dma_cmd(true, false), 0x0000_0614);
        assert_eq!(dma_cmd(false, false), 0x0000_0600);
        assert_eq!(dma_cmd(false, true), 0x0001_0600);
    }

    #[test]
    fn transcfg_is_coherent_sysmem_physical() {
        let (r, w) = run(&ucode(), false);
        assert_eq!(r, Ok(()));
        assert!(w.contains(&(0x1000, 0xffff_fff0 & !3 | 1 | 4)));
    }

    #[test]
    fn imem_dma_uses_code_offset_minus_va_and_two_blocks() {
        let (_, w) = run(&ucode(), false);
        let src = 0x1_2345_6700u64 + 0x300 - 0x100;
        assert!(w.contains(&(0x2000 + FALCON_DMATRFBASE, (src >> 8) as u32)));
        assert!(w.contains(&(0x2000 + FALCON_DMATRFBASE1, ((src >> 40) as u32) & 0x1ff)));
        let cmds = w
            .iter()
            .filter(|x| x.0 == 0x2000 + FALCON_DMATRFCMD && x.1 == 0x614)
            .count();
        assert_eq!(cmds, 2); // 512 bytes / 256
        assert!(w.contains(&(0x2000 + FALCON_DMATRFFBOFFS, 0x200))); // second block: imemVa + 256
    }

    #[test]
    fn dmem_without_va_has_no_dmtag() {
        let (_, w) = run(&ucode(), false);
        assert_eq!(
            w.iter()
                .filter(|x| x.0 == 0x2000 + FALCON_DMATRFCMD && x.1 == 0x600)
                .count(),
            1
        );
    }

    #[test]
    fn dmem_with_va_sets_dmtag_and_shifts_source() {
        let mut u = ucode();
        u.dmem_va = Some(0x40);
        let (_, w) = run(&u, false);
        let src = 0x1_2345_6700u64 + 0x800 - 0x40;
        assert!(w.contains(&(0x2000 + FALCON_DMATRFBASE, (src >> 8) as u32)));
        assert!(w.contains(&(0x2000 + FALCON_DMATRFCMD, 0x1_0600)));
        assert!(w.contains(&(0x2000 + FALCON_DMATRFFBOFFS, 0x40)));
    }

    #[test]
    fn brom_bootvec_mailboxes_programmed_last() {
        let (_, w) = run(&ucode(), false);
        let tail = &w[w.len() - 7..];
        assert_eq!(
            tail,
            &[
                (0x3000 + FALCON2_BROM_PARAADDR0, 0x40),
                (0x3000 + FALCON2_BROM_ENGIDMASK, 0x4),
                (0x3000 + FALCON2_BROM_CURR_UCODE_ID, 3),
                (0x3000 + FALCON2_MOD_SEL, 1),
                (0x2000 + FALCON_BOOTVEC, 0x100),
                (0x2000 + FALCON_MAILBOX0, 1),
                (0x2000 + FALCON_MAILBOX1, 2),
            ]
        );
    }

    #[test]
    fn ctx_requirement_disabled_first() {
        let (_, w) = run(&ucode(), false);
        assert_eq!(w[0], (0x1000 + FBIF_CTL, FBIF_CTL_ALLOW_PHYS_NO_CTX));
        assert_eq!(w[1], (0x2000 + FALCON_DMACTL, 0));
    }

    fn fake(cpuctl: u32) -> Fake {
        Fake {
            writes: Vec::new(),
            transcfg: 0,
            stuck_full: false,
            cpuctl,
        }
    }

    #[test]
    fn start_cpu_uses_alias_when_enabled() {
        let mut f = fake(CPUCTL_ALIAS_EN);
        start_cpu(&mut f, 0x2000);
        assert_eq!(f.writes, [(0x2000 + FALCON_CPUCTL_ALIAS, CPUCTL_STARTCPU)]);
        let mut f = fake(0);
        start_cpu(&mut f, 0x2000);
        assert_eq!(f.writes, [(0x2000 + FALCON_CPUCTL, CPUCTL_STARTCPU)]);
    }

    #[test]
    fn halt_wait_succeeds_or_times_out() {
        assert_eq!(wait_for_halt(&fake(CPUCTL_HALTED), 0x2000, 3), Ok(()));
        assert_eq!(
            wait_for_halt(&fake(0), 0x2000, 3),
            Err(HsError::HaltTimeout)
        );
    }

    #[test]
    fn full_queue_times_out() {
        let (r, _) = run(&ucode(), true);
        assert_eq!(r, Err(HsError::DmaTimeout));
    }
}
