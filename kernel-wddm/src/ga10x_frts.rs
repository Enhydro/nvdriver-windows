//! Ampere (GA10x) FWSEC-FRTS-only silicon probe. Offline-tested building blocks live in `nv_win_core::gpu`
//! (`vbios_rom`, `ga10x_fwsec`, `ga10x_wpr_meta`, `ga10x_boot::run_frts`); this module only supplies memory and
//! logging. NOT run on hardware until the HANDOFF entry for the exact `.sys` hash says so.
//!
//! IRQL: PASSIVE_LEVEL (contiguous-memory allocation). Does nothing when WPR2 is already up. One klog record per
//! stage under tag `FrtsPrb`: (stage, detail, extra, 0). Stage numbers are listed next to each `record` call.

use crate::dma::DmaAllocation;
use crate::klog;
use crate::sync::SpinLock;
use nv_win_core::gpu::ga10x_boot::{run_frts, StagedUcode};
use nv_win_core::gpu::ga10x_fwsec::{
    expansion_rom_offset, find_bit_header, parse_fwsec, stage_fwsec_image, CMD_FRTS,
    FUSE_GSP_UCODE1_VERSION,
};
use nv_win_core::gpu::ga10x_gfw::{gfw_boot_complete, wpr2_up};
use nv_win_core::gpu::ga10x_wpr_meta::{frts_offset, read_hw_fb_inputs, WPR_ALIGNMENT};
use nv_win_core::gpu::vbios_rom;
use nv_win_core::gpu::MmioAccess;

/// `NV_FUSE_OPT_SECURE_GSP_DEBUG_DIS`: bit0 == 0 means debug FWSEC is accepted.
const FUSE_GSP_DEBUG_DIS: u32 = 0x0082_074c;
const FRTS_SIZE: u64 = 0x10_0000;
/// Poll budget (register reads) per wait.
const POLL_LIMIT: u32 = 2_000_000;
const ROM_LIMIT: usize = 0x10_0000;
const TAG: &[u8] = b"FrtsPrb";

/// Steps 4-6 of the probe: reads the VBIOS ROM, parses FWSEC, stages the patched image in contiguous DMA memory.
/// On failure returns the stage number (4, 5 or 6) after logging details; the ROM buffer is released either way.
///
/// # Safety
/// `m` must be the live BAR0 mapping of an Ampere adapter; PASSIVE_LEVEL only.
#[inline(never)]
/// # Safety
/// The MmioAccess backend must be the live BAR0 mapping and the FWSEC structures it stages must have been validated by the caller.
pub unsafe fn stage_fwsec<M: MmioAccess>(
    m: &mut M,
    off: u64,
    cmd_id: u32,
) -> Result<(DmaAllocation, StagedUcode), u64> {
    // 4: read the VBIOS ROM into contiguous memory.
    // SAFETY: size is a validated constant/field above and a None result is propagated or checked by the caller
    let Some(mut rom_dma) = (unsafe { DmaAllocation::alloc_coherent(ROM_LIMIT, 0xffff_ffff) })
    else {
        klog::record(TAG, 4, 1, 0, 0);
        return Err(0);
    };
    let rom_len = {
        let prom = match vbios_rom::open(m) {
            Ok(p) => p,
            Err(_) => {
                klog::record(TAG, 4, 2, 0, 0);
                return Err(0);
            }
        };
        let n = (vbios_rom::max_len(&prom) as usize).min(ROM_LIMIT) & !3;
        // SAFETY: exclusive CPU access at this staging point (GPU DMA on this buffer starts only after submission); see the as_bytes # Safety contract
        let buf = unsafe { rom_dma.as_bytes_mut() };
        let mut done = 0usize;
        while done < n {
            match vbios_rom::read_dword(m, &prom, done as u32) {
                Ok(d) => buf[done..done + 4].copy_from_slice(&d.to_le_bytes()),
                Err(_) => break,
            }
            done += 4;
        }
        vbios_rom::finish(m, &prom);
        done
    };
    klog::record(TAG, 4, 0, rom_len as u64, 0);
    // SAFETY: exclusive CPU access at this staging point (GPU DMA on this buffer starts only after submission); see the as_bytes # Safety contract
    let rom = unsafe { &rom_dma.as_bytes()[..rom_len] };

    // 5: parse FWSEC (production unless the debug fuse allows debug).
    let debug = m.read32(FUSE_GSP_DEBUG_DIS) & 1 == 0;
    let base = match expansion_rom_offset(rom, 0) {
        Ok(b) => b,
        Err(_) => {
            klog::record(TAG, 5, 1, 0, 0);
            return Err(0);
        }
    };
    let Ok(bit) = find_bit_header(rom) else {
        klog::record(TAG, 5, 2, 0, 0);
        return Err(0);
    };
    let fw = match parse_fwsec(rom, base, bit, debug) {
        Ok(f) => f,
        Err(_) => {
            klog::record(TAG, 5, 3, base as u64, bit as u64);
            return Err(0);
        }
    };
    klog::record(
        TAG,
        5,
        u64::from(debug),
        u64::from(fw.size),
        u64::from(fw.hs.ucode_id),
    );

    // 6: stage the patched image in DMA memory.
    // SAFETY: entered only after stage_fwsec validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
    let Some(mut img_dma) = (unsafe {
        DmaAllocation::alloc_coherent((fw.size as usize + 0xfff) & !0xfff, 0xffff_ffff)
    }) else {
        klog::record(TAG, 6, 1, 0, 0);
        return Err(0);
    };
    let fuse_reg = FUSE_GSP_UCODE1_VERSION + 4 * fw.hs.ucode_id.saturating_sub(1);
    let raw_fuse = m.read32(fuse_reg);
    // SAFETY: entered only after stage_fwsec validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
    if stage_fwsec_image(rom, &fw, raw_fuse, cmd_id, off, unsafe {
        img_dma.as_bytes_mut()
    })
    .is_err()
    {
        klog::record(TAG, 6, 2, u64::from(raw_fuse), 0);
        return Err(0);
    }
    klog::record(TAG, 6, 0, u64::from(raw_fuse), img_dma.phys_addr());
    let staged = StagedUcode {
        ucode: fw.hs,
        phys: img_dma.phys_addr(),
    };
    Ok((img_dma, staged))
}

/// Runs FWSEC-FRTS once. Never retries; leaves WPR2 up on success (cleared only by a VM/GPU reset).
///
/// # Safety
/// `m` must be the live BAR0 mapping of an Ampere adapter; PASSIVE_LEVEL only.
#[inline(never)]
/// # Safety
/// The MmioAccess backend must be the live BAR0 mapping; probing only reads registers.
pub unsafe fn probe_frts<M: MmioAccess>(m: &mut M) {
    if SpinLock::at_or_above_dpc() {
        return;
    }
    // 1: WPR2 state before anything else; already up means FRTS was done (stock GFW or an earlier probe).
    if wpr2_up(m) {
        klog::record(TAG, 1, 1, 0, 0);
        return;
    }
    klog::record(TAG, 1, 0, 0, 0);

    // 2: GFW boot must be complete (GSP falcon halted, PLM lowered, progress 0xff).
    if let Err(e) = gfw_boot_complete(m, POLL_LIMIT) {
        klog::record(TAG, 2, e_code(&e), 0, 0);
        return;
    }
    klog::record(TAG, 2, 0, 0, 0);

    // 3: FRTS offset from the hardware layout inputs.
    let inputs = match read_hw_fb_inputs(m, false) {
        Ok(i) => i,
        Err(_) => {
            klog::record(TAG, 3, 1, 0, 0);
            return;
        }
    };
    // Raw layout inputs (diagnostic): usable FB MiB, display fuse, VGA workspace reg, MMU lock lo/hi.
    klog::record_u64x2(
        b"FrtsRaw1",
        u64::from(m.read32(0x0011_83a4)) << 32 | u64::from(m.read32(0x0082_0c04)),
        u64::from(m.read32(0x0062_5f04)) << 32 | u64::from(m.read32(0x001f_a7c8)),
    );
    klog::record_u64x2(
        b"FrtsRaw2",
        u64::from(m.read32(0x001f_a82c)),
        u64::from(m.read32(0x001f_a830)),
    );
    let off = match frts_offset(&inputs, 0, FRTS_SIZE) {
        Ok(o) if o % WPR_ALIGNMENT == 0 => o,
        _ => {
            klog::record(TAG, 3, 2, inputs.fb_size, 0);
            return;
        }
    };
    klog::record_u64x2(b"FrtsOff", off, inputs.fb_size);

    // SAFETY: per stage_fwsec's # Safety contract; the ROM window and FRTS offset were validated by the caller above
    let (_img_dma, staged) = match unsafe { stage_fwsec(m, off, CMD_FRTS) } {
        Ok(v) => v,
        Err(_) => return,
    };

    // 7: run FWSEC-FRTS and check WPR2 / FRTS error code.
    match run_frts(m, &staged, off, POLL_LIMIT) {
        Ok(()) => klog::record(TAG, 7, 0, off, 0),
        Err(e) => {
            klog::record(TAG, 7, 1, boot_err_code(&e), 0);
            // GSP falcon DMA state (diagnostic): CMD, BASE1:BASE, MOFFS:FBOFFS, FBIF_CTL:TRANSCFG0, DMACTL:CPUCTL.
            let g = 0x0011_0000u32;
            let f = 0x0011_0600u32;
            let rd = |o: u32| u64::from(m.read32(o));
            klog::record_u64x2(
                b"FrtsDmaA",
                rd(g + 0x118),
                rd(g + 0x128) << 32 | rd(g + 0x110),
            );
            klog::record_u64x2(
                b"FrtsDmaB",
                rd(g + 0x114) << 32 | rd(g + 0x11c),
                rd(f + 0x24) << 32 | rd(f),
            );
            klog::record_u64x2(
                b"FrtsDmaC",
                rd(g + 0x10c) << 32 | rd(g + 0x100),
                rd(g + 0x040),
            );
        }
    }
    // img_dma / rom_dma are released on drop.
}

pub(crate) fn e_code(e: &nv_win_core::gpu::ga10x_gfw::GfwError) -> u64 {
    use nv_win_core::gpu::ga10x_gfw::GfwError as G;
    match *e {
        G::HaltTimeout => 1,
        G::PlmNotLowered => 2,
        G::NotComplete(p) => 0x100 | u64::from(p),
        G::FrtsErrCode(c) => 0x1000 | u64::from(c),
        _ => 0xffff,
    }
}

pub(crate) fn boot_err_code(e: &nv_win_core::gpu::ga10x_boot::BootError) -> u64 {
    use nv_win_core::gpu::ga10x_boot::BootError as B;
    match *e {
        B::Reset(_) => 1,
        B::Hs(h) => match h {
            nv_win_core::gpu::ga10x_hs_falcon::HsError::HaltTimeout => 0x102,
            nv_win_core::gpu::ga10x_hs_falcon::HsError::DmaTimeout => 0x202,
        },
        B::Frts(g) => 0x10000 | e_code(&g),
        B::MissingFwsec => 4,
        B::BooterFailed(c) => 0x20000 | u64::from(c),
        B::GspNotStarted => 6,
    }
}
