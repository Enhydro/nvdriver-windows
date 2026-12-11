//! GA10x `GspFwWprMetaV1` encoder and WPR layout computation.
//!
//! Evidence `[A]`: NVIDIA open-gpu-kernel-modules 620.85.02. Struct: `gsp_fw_wpr_meta_v1.h` (field order verified;
//! 256 bytes asserted at `kernel_gsp_tu102.c:575`). Layout: `kgspPopulateWprMeta_TU102` (`kernel_gsp_tu102.c:558-755`).
//! Heap formula: `_kgspCalculateFwHeapSize` (`kernel_gsp.c:8648`) and `gsp_fw_heap.h` constants (per a read-only
//! subagent report; numeric constants not independently re-verified except where noted in tests).
//! Offline tests only; NOT run on hardware.
//!
//! Inputs not yet verified from sources are explicit parameters: PMU reserved non-WPR size, PRAMIN size, MMU lock
//! range, and the scrubber heap clamp (not modelled).

use crate::gpu::MmioAccess;

pub const WPR_META_SIZE: usize = 256;
pub const MAGIC: u64 = 0xdc3a_ae21_371a_60b3;
pub const REVISION: u64 = 1;
pub const VERIFIED: u64 = 0xa0a0_a0a0_a0a0_a0a0;
pub const FLAG_CLOCK_BOOST: u8 = 1 << 0;
/// `WPR_ALIGNMENT` = `RM_PAGE_SIZE_128K`.
pub const WPR_ALIGNMENT: u64 = 0x2_0000;
const MIB: u64 = 1 << 20;
const VBIOS_WORKSPACE_SIZE: u64 = 0x2_0000;

pub const fn align_up(v: u64, a: u64) -> u64 {
    v.saturating_add(a.saturating_sub(1)) & !(a.saturating_sub(1))
}
pub const fn align_down(v: u64, a: u64) -> u64 {
    v & !(a - 1)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WprMetaV1 {
    pub sysmem_addr_of_radix3_elf: u64,
    pub size_of_radix3_elf: u64,
    pub sysmem_addr_of_bootloader: u64,
    pub size_of_bootloader: u64,
    pub bootloader_code_offset: u64,
    pub bootloader_data_offset: u64,
    pub bootloader_manifest_offset: u64,
    pub sysmem_addr_of_signature: u64,
    pub size_of_signature: u64,
    pub gsp_fw_rsvd_start: u64,
    pub non_wpr_heap_offset: u64,
    pub non_wpr_heap_size: u64,
    pub gsp_fw_wpr_start: u64,
    pub gsp_fw_heap_offset: u64,
    pub gsp_fw_heap_size: u64,
    pub gsp_fw_offset: u64,
    pub boot_bin_offset: u64,
    pub frts_offset: u64,
    pub frts_size: u64,
    pub gsp_fw_wpr_end: u64,
    pub fb_size: u64,
    pub vga_workspace_offset: u64,
    pub vga_workspace_size: u64,
    pub boot_count: u64,
    pub sysmem_addr_of_crash_report_queue: u64,
    pub size_of_crash_report_queue: u32,
    pub heap_vf_partition_count: u8,
    pub flags: u8,
    pub paging_config: u16,
    pub verified: u64,
}

impl WprMetaV1 {
    /// Serialises to the exact 256-byte little-endian wire layout.
    pub fn to_bytes(&self) -> [u8; WPR_META_SIZE] {
        let mut b = [0u8; WPR_META_SIZE];
        let q = [
            MAGIC,
            REVISION,
            self.sysmem_addr_of_radix3_elf,
            self.size_of_radix3_elf,
            self.sysmem_addr_of_bootloader,
            self.size_of_bootloader,
            self.bootloader_code_offset,
            self.bootloader_data_offset,
            self.bootloader_manifest_offset,
            self.sysmem_addr_of_signature,
            self.size_of_signature,
            self.gsp_fw_rsvd_start,
            self.non_wpr_heap_offset,
            self.non_wpr_heap_size,
            self.gsp_fw_wpr_start,
            self.gsp_fw_heap_offset,
            self.gsp_fw_heap_size,
            self.gsp_fw_offset,
            self.boot_bin_offset,
            self.frts_offset,
            self.frts_size,
            self.gsp_fw_wpr_end,
            self.fb_size,
            self.vga_workspace_offset,
            self.vga_workspace_size,
            self.boot_count,
        ];
        for (dst, v) in b.as_chunks_mut::<8>().0.iter_mut().zip(q.iter()) {
            dst.copy_from_slice(&v.to_le_bytes());
        }
        // 208..224 reserved1
        b[224..232].copy_from_slice(&self.sysmem_addr_of_crash_report_queue.to_le_bytes());
        b[232..236].copy_from_slice(&self.size_of_crash_report_queue.to_le_bytes());
        // 236..240 reserved2
        b[240] = self.heap_vf_partition_count;
        b[241] = self.flags;
        b[242..244].copy_from_slice(&self.paging_config.to_le_bytes());
        // 244..248 reserved3
        b[248..256].copy_from_slice(&self.verified.to_le_bytes());
        b
    }
}

/// Inputs to the top-down layout (`kgspPopulateWprMeta_TU102`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayoutInputs {
    pub fb_size: u64,
    /// Display VGA workspace base, if the GPU has display and one exists.
    pub vga_workspace_base: Option<u64>,
    /// `DRF_SIZE(NV_PRAMIN)` (unverified here; caller supplies).
    pub pramin_size: u64,
    /// VBIOS MMU lock low address when the lock is valid.
    pub mmu_lock_lo: Option<u64>,
    pub elf_size: u64,
    pub boot_bin_size: u64,
    pub frts_size: u64,
    pub wpr_end_margin: u64,
    /// `kgspGetNonWprHeapSize` result (pre 1 MiB alignment).
    pub non_wpr_heap_size: u64,
    /// `kgspGetFwHeapSize(pre, post)` result.
    pub wpr_heap_size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutError {
    /// A subtraction would go below zero: the inputs do not fit in the framebuffer.
    DoesNotFit,
}

fn sub(a: u64, b: u64) -> Result<u64, LayoutError> {
    a.checked_sub(b).ok_or(LayoutError::DoesNotFit)
}

/// Computes the layout fields of the metadata (sysmem addresses, offsets from firmware and flags are left zero).
pub fn compute_layout(i: &LayoutInputs) -> Result<WprMetaV1, LayoutError> {
    let mut m = WprMetaV1 {
        fb_size: i.fb_size,
        ..Default::default()
    };
    m.vga_workspace_offset = match i.vga_workspace_base {
        Some(base) if base < sub(i.fb_size, i.pramin_size)? => {
            sub(i.fb_size, VBIOS_WORKSPACE_SIZE)?
        }
        Some(base) => base,
        None => sub(i.fb_size, i.pramin_size)?,
    };
    m.vga_workspace_size = sub(i.fb_size, m.vga_workspace_offset)?;
    let vbios_reserved = match i.mmu_lock_lo {
        Some(lo) => lo.min(m.vga_workspace_offset),
        None => m.vga_workspace_offset,
    };
    m.size_of_radix3_elf = i.elf_size;
    m.gsp_fw_wpr_end = align_down(sub(vbios_reserved, i.wpr_end_margin)?, WPR_ALIGNMENT);
    m.frts_size = i.frts_size;
    m.frts_offset = sub(m.gsp_fw_wpr_end, i.frts_size)?;
    m.size_of_bootloader = i.boot_bin_size;
    m.boot_bin_offset = align_down(sub(m.frts_offset, i.boot_bin_size)?, 0x1000);
    m.gsp_fw_offset = align_down(sub(m.boot_bin_offset, i.elf_size)?, 0x1_0000);
    m.non_wpr_heap_size = align_up(i.non_wpr_heap_size, MIB);
    let meta_size = align_up(WPR_META_SIZE as u64, MIB);
    m.gsp_fw_heap_offset = align_down(sub(m.gsp_fw_offset, i.wpr_heap_size)?, MIB);
    m.gsp_fw_heap_size = align_down(sub(m.gsp_fw_offset, m.gsp_fw_heap_offset)?, MIB);
    m.gsp_fw_wpr_start = sub(m.gsp_fw_heap_offset, meta_size)?;
    m.non_wpr_heap_offset = sub(m.gsp_fw_wpr_start, m.non_wpr_heap_size)?;
    m.gsp_fw_rsvd_start = m.non_wpr_heap_offset;
    Ok(m)
}

/// `NV_USABLE_FB_SIZE_IN_MB` (`NV_PGC6_AON_SECURE_SCRATCH_GROUP_42`), VALUE 31:0 in MiB (`kmemsysReadUsableFbSize_GA102`).
pub const REG_USABLE_FB_SIZE_IN_MB: u32 = 0x0011_83a4;
/// `NV_FUSE_STATUS_OPT_DISPLAY` bit0 == 0 means display enabled (`dev_fuse.h`, `gpuFuseSupportsDisplay_GA100`).
pub const REG_FUSE_STATUS_OPT_DISPLAY: u32 = 0x0082_0c04;
/// `NV_PDISP_VGA_WORKSPACE_BASE`: STATUS bit3 valid, ADDR 31:8 (`kdispGetVgaWorkspaceBase_v04_00`, result `ADDR << 16`).
pub const REG_PDISP_VGA_WORKSPACE_BASE: u32 = 0x0062_5f04;
/// `NV_PFB_PRI_MMU_LOCK_ADDR_LO/HI` (VAL 31:4, shifted by alignment 12) and the LO register's privilege-level mask.
pub const REG_MMU_LOCK_ADDR_LO: u32 = 0x001f_a82c;
pub const REG_MMU_LOCK_ADDR_HI: u32 = 0x001f_a830;
pub const REG_MMU_LOCK_ADDR_LO_PLM: u32 = 0x001f_a7c8;
/// `DRF_SIZE(NV_PRAMIN)`: window 0x700000..0x7fffff.
pub const PRAMIN_SIZE: u64 = 0x10_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HwFbInputs {
    pub fb_size: u64,
    pub vga_workspace_base: Option<u64>,
    pub mmu_lock_lo: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HwInputError {
    /// `memmgrReadMmuLock_GA100`: read protection level 0 not enabled on the lock register.
    MmuLockNotReadable(u32),
}

/// Reads the framebuffer-layout inputs exactly as `kgspPopulateWprMeta_TU102` / `memmgrReadMmuLock_GA100` do.
pub fn read_hw_fb_inputs<M: MmioAccess>(
    m: &M,
    has_mmu_lock: bool,
) -> Result<HwFbInputs, HwInputError> {
    let fb_size = u64::from(m.read32(REG_USABLE_FB_SIZE_IN_MB)) << 20;
    let display = m.read32(REG_FUSE_STATUS_OPT_DISPLAY) & 1 == 0;
    let vga = m.read32(REG_PDISP_VGA_WORKSPACE_BASE);
    let vga_workspace_base = if display && vga & (1 << 3) != 0 {
        Some(u64::from(vga >> 8) << 16)
    } else {
        None
    };
    // `memmgrReadMmuLock` is only implemented for GA100; every other chip uses a stub that reports "invalid"
    // (`g_mem_mgr_nvoc.c:1195-1203`), so GA102-GA107 never apply an MMU-lock bound.
    if !has_mmu_lock {
        return Ok(HwFbInputs {
            fb_size,
            vga_workspace_base,
            mmu_lock_lo: None,
        });
    }
    let plm = m.read32(REG_MMU_LOCK_ADDR_LO_PLM);
    if plm & 1 == 0 {
        return Err(HwInputError::MmuLockNotReadable(plm));
    }
    let lo = u64::from(m.read32(REG_MMU_LOCK_ADDR_LO) >> 4) << 12;
    let hi = u64::from(m.read32(REG_MMU_LOCK_ADDR_HI) >> 4) << 12;
    Ok(HwFbInputs {
        fb_size,
        vga_workspace_base,
        mmu_lock_lo: (hi >= lo).then_some(lo),
    })
}

/// FRTS offset as `kgspPopulateWprMeta_TU102` derives it (end margin 0 unless overridden).
pub fn frts_offset(
    i: &HwFbInputs,
    wpr_end_margin: u64,
    frts_size: u64,
) -> Result<u64, LayoutError> {
    let m = compute_layout(&LayoutInputs {
        fb_size: i.fb_size,
        vga_workspace_base: i.vga_workspace_base,
        pramin_size: PRAMIN_SIZE,
        mmu_lock_lo: i.mmu_lock_lo,
        elf_size: 0,
        boot_bin_size: 0,
        frts_size,
        wpr_end_margin,
        non_wpr_heap_size: 0,
        wpr_heap_size: 0,
    })?;
    Ok(m.frts_offset)
}

/// GA10x baremetal heap sizing (`_kgspCalculateFwHeapSize`, `kernel_gsp.c:8648-8700`; constants per `gsp_fw_heap.h`, GA104 values
/// confirmed from the generated HAL: OS carveout 7 MiB, base 8 MiB, ucode reclaim 55 MiB). Clamped to the 37 MiB minimum only: the
/// 265 MiB maximum applies to the registry-override path, not to this calculation. `usable_fb` is the usable FB size in bytes.
pub const fn fw_heap_size(usable_fb: u64) -> u64 {
    let gb = align_up(usable_fb, 1 << 30) >> 30;
    let os_carveout = 7 * MIB;
    let base = 8 * MIB;
    let per_gb = align_up(96 * 1024 * gb, MIB);
    let client = align_up((48 << 10) * 2048, MIB);
    let reclaim = 55 * MIB;
    let total = os_carveout + base + per_gb + client + reclaim;
    let lo = 37 * MIB;
    if total < lo {
        lo
    } else {
        total
    }
}

/// R570 (Linux `570.x`) GSP heap size, as observed in the WPR meta nouveau builds on this RTX 3070 (8 GiB => 127 MiB,
/// `[O]` Linux oracle RAM dump): `OS_SIZE_LIBOS3_BAREMETAL (22 MiB) + BASE_RM_SIZE_TU10X (8 MiB) +
/// ALIGN(96 KiB * GB, 1 MiB) + ALIGN((48 KiB) * 2048, 1 MiB)`, floored at 88 MiB.
pub const fn fw_heap_size_r570(usable_fb: u64) -> u64 {
    let gb = align_up(usable_fb, 1 << 30) >> 30;
    let total =
        22 * MIB + 8 * MIB + align_up(96 * 1024 * gb, MIB) + align_up((48 << 10) * 2048, MIB);
    let min = 88 * MIB;
    if total < min {
        min
    } else {
        total
    }
}

/// `kgspGetFwHeapSize_IMPL` scrub clamp (`kernel_gsp.c:8751-8773`): without a scrubber ucode (all GA10x) the heap may not
/// exceed `prescrubbed - (anterior + posterior)` rounded down to MiB. GA10x prescrubbed top-of-FB size is 256 MiB
/// (`kgspGetPrescrubbedTopFbSize`). `anterior = align_up(meta, 1 MiB) + non-WPR heap`, `posterior = align_up(fb - gspFwOffset, 1 MiB)`.
pub const fn clamp_heap_to_prescrubbed(heap: u64, anterior: u64, posterior: u64) -> u64 {
    const PRESCRUBBED: u64 = 256 * MIB;
    let used = anterior.saturating_add(posterior);
    if used >= PRESCRUBBED {
        return 0;
    }
    let max = ((PRESCRUBBED - used) >> 20) << 20;
    if heap > max {
        max
    } else {
        heap
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn r570_heap_matches_nouveau_oracle() {
        assert_eq!(fw_heap_size_r570(8 << 30), 127 * MIB);
        assert_eq!(
            fw_heap_size_r570(24 << 30),
            22 * MIB + 8 * MIB + 3 * MIB + 96 * MIB
        );
    }

    use super::*;

    extern crate std;
    struct Regs(std::collections::BTreeMap<u32, u32>);
    impl crate::gpu::MmioAccess for Regs {
        fn read32(&self, o: u32) -> u32 {
            self.0.get(&o).copied().unwrap_or(0)
        }
        fn write32(&mut self, _o: u32, _v: u32) {}
    }

    #[test]
    fn hw_inputs_and_frts_offset() {
        let mut r = Regs(Default::default());
        r.0.insert(REG_USABLE_FB_SIZE_IN_MB, 8192); // 8 GiB
        r.0.insert(REG_MMU_LOCK_ADDR_LO_PLM, 1);
        r.0.insert(REG_MMU_LOCK_ADDR_LO, 0x2000 << 4);
        r.0.insert(REG_MMU_LOCK_ADDR_HI, 0x1000 << 4);
        // No valid VGA workspace, no MMU lock (hi < lo): reserved = fb - PRAMIN.
        let i = read_hw_fb_inputs(&r, true).unwrap();
        assert_eq!(i.fb_size, 8 << 30);
        assert_eq!(i.vga_workspace_base, None);
        assert_eq!(i.mmu_lock_lo, None); // hi < lo: lock invalid
        let f = frts_offset(&i, 0, MIB).unwrap();
        assert_eq!(f, (8 << 30) - PRAMIN_SIZE - MIB);
        // Valid VGA workspace below fb - PRAMIN moves it to end of FB - 128 KiB.
        r.0.insert(REG_FUSE_STATUS_OPT_DISPLAY, 0);
        r.0.insert(REG_PDISP_VGA_WORKSPACE_BASE, (0x1000 << 8) | (1 << 3));
        let i = read_hw_fb_inputs(&r, true).unwrap();
        assert_eq!(i.vga_workspace_base, Some(0x1000 << 16));
        assert_eq!(
            frts_offset(&i, 0, MIB).unwrap(),
            align_down((8 << 30) - 0x2_0000, WPR_ALIGNMENT) - MIB
        );
        // MMU lock valid and lower than the workspace wins.
        r.0.insert(REG_MMU_LOCK_ADDR_LO, 0x1000 << 4);
        r.0.insert(REG_MMU_LOCK_ADDR_HI, 0x2000 << 4);
        let i = read_hw_fb_inputs(&r, true).unwrap();
        assert_eq!(i.mmu_lock_lo, Some(0x1000 << 12));
        // Chips without the GA100 HAL ignore the lock registers entirely.
        assert_eq!(read_hw_fb_inputs(&r, false).unwrap().mmu_lock_lo, None);
        // PLM without read protection level 0 is an error.
        r.0.insert(REG_MMU_LOCK_ADDR_LO_PLM, 0);
        assert_eq!(
            read_hw_fb_inputs(&r, true),
            Err(HwInputError::MmuLockNotReadable(0))
        );
    }

    fn inputs() -> LayoutInputs {
        LayoutInputs {
            fb_size: 8 << 30,
            vga_workspace_base: None,
            pramin_size: 1 << 20,
            mmu_lock_lo: None,
            elf_size: 18_300_000,
            boot_bin_size: 0x2_0000,
            frts_size: MIB,
            wpr_end_margin: 0,
            non_wpr_heap_size: MIB,
            wpr_heap_size: fw_heap_size(8 << 30),
        }
    }

    #[test]
    fn wire_layout_offsets() {
        let mut m = WprMetaV1 {
            boot_count: 7,
            sysmem_addr_of_crash_report_queue: 0x11,
            ..Default::default()
        };
        m.size_of_crash_report_queue = 0x22;
        m.heap_vf_partition_count = 3;
        m.flags = FLAG_CLOCK_BOOST;
        m.paging_config = 0x1234;
        m.verified = VERIFIED;
        let b = m.to_bytes();
        assert_eq!(b.len(), 256);
        assert_eq!(u64::from_le_bytes(b[0..8].try_into().unwrap()), MAGIC);
        assert_eq!(u64::from_le_bytes(b[8..16].try_into().unwrap()), 1);
        assert_eq!(u64::from_le_bytes(b[200..208].try_into().unwrap()), 7);
        assert_eq!(u64::from_le_bytes(b[224..232].try_into().unwrap()), 0x11);
        assert_eq!(u32::from_le_bytes(b[232..236].try_into().unwrap()), 0x22);
        assert_eq!((b[240], b[241]), (3, 1));
        assert_eq!(u16::from_le_bytes(b[242..244].try_into().unwrap()), 0x1234);
        assert_eq!(
            u64::from_le_bytes(b[248..256].try_into().unwrap()),
            VERIFIED
        );
    }

    #[test]
    fn layout_is_ordered_and_aligned() {
        let m = compute_layout(&inputs()).unwrap();
        assert!(m.non_wpr_heap_offset + m.non_wpr_heap_size <= m.gsp_fw_wpr_start);
        assert!(m.gsp_fw_wpr_start < m.gsp_fw_heap_offset);
        assert!(m.gsp_fw_heap_offset + m.gsp_fw_heap_size <= m.gsp_fw_offset);
        assert!(m.gsp_fw_offset + m.size_of_radix3_elf <= m.boot_bin_offset);
        assert!(m.boot_bin_offset + m.size_of_bootloader <= m.frts_offset);
        assert_eq!(m.frts_offset + m.frts_size, m.gsp_fw_wpr_end);
        assert_eq!(m.gsp_fw_wpr_end % WPR_ALIGNMENT, 0);
        assert_eq!(m.boot_bin_offset % 0x1000, 0);
        assert_eq!(m.gsp_fw_offset % 0x1_0000, 0);
        assert_eq!(m.gsp_fw_heap_offset % MIB, 0);
        assert_eq!(m.gsp_fw_rsvd_start, m.non_wpr_heap_offset);
        assert_eq!(m.vga_workspace_offset, (8 << 30) - MIB);
    }

    #[test]
    fn vga_workspace_cases() {
        let mut i = inputs();
        i.vga_workspace_base = Some(0x1000);
        assert_eq!(
            compute_layout(&i).unwrap().vga_workspace_offset,
            (8 << 30) - VBIOS_WORKSPACE_SIZE
        );
        i.vga_workspace_base = Some((8 << 30) - 0x1000);
        assert_eq!(
            compute_layout(&i).unwrap().vga_workspace_offset,
            (8 << 30) - 0x1000
        );
    }

    #[test]
    fn mmu_lock_lowers_wpr_end() {
        let a = compute_layout(&inputs()).unwrap();
        let mut i = inputs();
        i.mmu_lock_lo = Some((8 << 30) - 64 * MIB);
        let b = compute_layout(&i).unwrap();
        assert!(b.gsp_fw_wpr_end < a.gsp_fw_wpr_end);
    }

    #[test]
    fn heap_size_8gb_is_167_mib() {
        // 7 + 8 + ALIGN_UP(96K*8,1M)=1 + 96 + 55 (arithmetic from the formula; not an oracle value).
        assert_eq!(fw_heap_size(8 << 30), 167 * MIB);
        assert_eq!(fw_heap_size(64 << 30), 172 * MIB); // 7+8+6+96+55, below the cap
                                                       // No 265 MiB cap on the calculated path: 7 + 8 + 192 + 96 + 55.
        assert_eq!(fw_heap_size(2048 << 30), 358 * MIB);
        assert_eq!(
            clamp_heap_to_prescrubbed(167 * MIB, 2 * MIB, 22 * MIB),
            167 * MIB
        );
        assert_eq!(
            clamp_heap_to_prescrubbed(167 * MIB, 2 * MIB, 100 * MIB),
            154 * MIB
        );
    }

    #[test]
    fn too_small_fb_fails() {
        let mut i = inputs();
        i.fb_size = 64 * MIB;
        assert_eq!(compute_layout(&i), Err(LayoutError::DoesNotFit));
    }
}
