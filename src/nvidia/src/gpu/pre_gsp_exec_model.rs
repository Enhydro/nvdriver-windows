//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` Pre-GSP (`GM200` Maxwell, `GP102` Pascal,
//! `GV100` Volta, and `TU102` Turing Pre-GSP fallback) Channel, MMU, RAMFC, Runlist,
//! and Unlock-Parity Bring-Up Model.
//!
//! Zero GSP-RM RPCs, zero live MMIO/I/O, zero heap, zero unchecked indexing.
//!
//! Clean-room open-header / repo provenance:
//! - `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/subdev/mmu/vmmgf100.c` (`gf100_vmm_join_`, lines 342-363)
//! - `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/subdev/mmu/vmmgm200.c` (`gm200_vmm_join_`, lines 96-101)
//! - `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/subdev/mmu/vmmgp100.c` (`gp100_vmm_join`, lines 583-591)
//! - `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/subdev/mmu/vmmgv100.c` (`gv100_vmm_join`, lines 31-53)
//! - `open-gpu-kernel-modules/src/common/inc/swref/published/volta/gv100/dev_ram.h`
//!   (`NV_RAMIN_BASE_SHIFT`, `NV_RAMIN_ALLOC_SIZE`, `NV_RAMIN_ENABLE_ATS`, `NV_RAMIN_PASID`,
//!   `NV_RAMIN_SC_PAGE_DIR_BASE_*`, lines 27-50)
//! - `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/engine/fifo/gk104.c`
//!   (`gk104_chan_{start,stop,bind_inst,bind}`, `gk104_chan_ramfc_write`, `gk104_runl_{allow,commit}`,
//!   lines 40-119, 422-462)
//! - `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/engine/fifo/gm107.c` (`gm107_runl_insert_chan`, lines 46-50)
//! - `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/engine/fifo/gp100.c` (`gp100_runl_insert_chan`, lines 33-37)
//! - `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/engine/fifo/gv100.c`
//!   (`gv100_chan_ramfc_write`, `gv100_runl_insert_{chan,cgrp}`, lines 35-88, 182-200)
//! - `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/engine/fifo/tu102.c`
//!   (`tu102_chan_doorbell_handle`, `tu102_chan_start`, lines 35-60)
//! - Repo contracts: `chip_arch.rs`, `mmu.rs`, `fifo.rs`, `pre_gsp/mod.rs`, `ada_tensor_unlock.rs`.

#[cfg(test)]
mod tests;

use super::ada_tensor_unlock::{
    SpeedSelectLayout, ARCH_TURING, PLM_WRITE_LEVEL0_ENABLE, SS0_FULL_RATE, SS1_FULL_RATE,
};
use super::chip_arch::{ArchFamily, BootId, MmuFormat};
use crate::fifo::{
    ccsr_binding, runlist_command, userd_words, NV_USERMODE_NOTIFY_CHANNEL_PENDING, USERD_BYTES,
    USERD_GP_GET, USERD_GP_PUT,
};
use crate::mmu::{Aperture, NV_PFB_PRI_MMU_INVALIDATE, NV_PFB_PRI_MMU_INVALIDATE_PDB};

// ---------------------------------------------------------------------------
// Verified Register & Offset Constants
// ---------------------------------------------------------------------------
pub const INST_MEM_SIZE_BYTES: usize = 4096; // gv100/dev_ram.h:28
pub const INST_MEM_PDB_LO_OFFSET: u32 = 0x0200; // gf100_vmm_join_:359
pub const INST_MEM_PDB_HI_OFFSET: u32 = 0x0204;
pub const INST_MEM_VA_LIMIT_LO_OFFSET: u32 = 0x0208; // gf100_vmm_join_:360
pub const INST_MEM_VA_LIMIT_HI_OFFSET: u32 = 0x020c;
pub const INST_MEM_ATS_PASID_OFFSET: u32 = 0x021c; // gv100_vmm_join:43, dev_ram.h:29-32
pub const INST_MEM_SC_PDB_BASE_OFFSET: u32 = 0x02a0; // gv100_vmm_join:47-51, dev_ram.h:33

pub const INST_PDB_VOLATILE_BIT: u64 = 1 << 2; // gf100_vmm_join_:349
pub const INST_PDB_REPLAY_TEX_BIT: u64 = 1 << 4; // gp100_vmm_join:587
pub const INST_PDB_REPLAY_GCC_BIT: u64 = 1 << 5; // gp100_vmm_join:588
pub const INST_PDB_MMU_VER2_BIT: u64 = 1 << 10; // gp100_vmm_join:585
pub const INST_PDB_BIG_PAGE_64K_BIT: u64 = 1 << 11; // gm200_vmm_join_:99, gp100_vmm_join:585
pub const INST_ATS_ENABLE_BIT: u32 = 1 << 31; // dev_ram.h:29

// PFIFO & CCSR MMIO offsets (`gk104.c:40-79, 419-461`)
pub const NV_PFIFO_RUNLIST_BASE: u32 = 0x002270; // gk104.c:459
pub const NV_PFIFO_RUNLIST_SUBMIT: u32 = 0x002274; // gk104.c:460
pub const NV_PFIFO_ENG_RUNLIST_ALLOW: u32 = 0x002630; // gk104.c:425
pub const NV_PFIFO_RUNLIST_PREEMPT: u32 = 0x002638; // gv100.c:178
pub const NV_CCSR_CHANNEL_BASE: u32 = 0x0080_0000; // gk104.c:60,68 (stride 8 per chid)
pub const NV_CCSR_CHANNEL_CTRL_BASE: u32 = 0x0080_0004; // gk104.c:44,52,77
pub const NV_CCSR_CHANNEL_ENABLE_SET: u32 = 0x0000_0400; // gk104.c:52
pub const NV_CCSR_CHANNEL_RUNLIST_MASK: u32 = 0x000f_0000; // gk104.c:77

pub const MAX_PRE_GSP_STEPS: usize = 48;
pub const MAX_PRE_GSP_WRITE_LIST: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreGspError {
    UnsupportedArchitecture,
    BootIdMismatch,
    Alignment,
    AddressOutOfRange,
    UnsupportedAperture,
    InvalidChannelId,
    InvalidRunlistId,
    InvalidGpfifoSize,
    InvalidPasid,
    PlanCapacityExceeded,
    BufferTooSmall,
    ArtificialLockViolation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreGspRegWrite {
    pub offset: u32,
    pub value: u32,
}

impl PreGspRegWrite {
    pub const fn empty() -> Self {
        Self {
            offset: 0,
            value: 0,
        }
    }
}

const fn aperture_code(aperture: Aperture) -> Result<u32, PreGspError> {
    match aperture {
        Aperture::Video => Ok(0),
        Aperture::SystemCoherent => Ok(2),
        Aperture::SystemNonCoherent => Ok(3),
        Aperture::Peer(_) => Err(PreGspError::UnsupportedAperture),
    }
}

// ---------------------------------------------------------------------------
// (1) Instance Block (`INST_MEM`) PDB Encoders (`MMU v1` vs `v2`)
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InstMemPdbConfig {
    pub mmu_format: MmuFormat,
    pub subcontext_capable: bool, // true on Volta GV100 / Turing TU102
    pub pdb_pa: u64,
    pub pdb_aperture: Aperture,
    pub va_limit: u64,
    pub big_page_64k: bool,
    pub fault_replay_tex: bool,
    pub fault_replay_gcc: bool,
    pub enable_ats: bool,
    pub pasid: u32,
}

/// Validates and encodes `INST_MEM` (`4096` B) page-directory binding register writes
/// (`0x200..0x20c` plus `0x21c`, `0x2a0..0x2a4` on Volta/Turing).
pub fn encode_inst_pdb_writes(
    cfg: &InstMemPdbConfig,
    out: &mut [PreGspRegWrite],
) -> Result<usize, PreGspError> {
    if cfg.mmu_format == MmuFormat::Ver3 {
        return Err(PreGspError::UnsupportedArchitecture);
    }
    if (cfg.pdb_pa & 4095) != 0 || cfg.pdb_pa >= (1u64 << 40) {
        return Err(PreGspError::AddressOutOfRange);
    }
    if cfg.va_limit == 0 || cfg.va_limit > (1u64 << 49) {
        return Err(PreGspError::InvalidGpfifoSize);
    }
    if cfg.mmu_format == MmuFormat::Ver1 && cfg.va_limit > (1u64 << 40) {
        return Err(PreGspError::AddressOutOfRange);
    }
    if cfg.pasid > 0x000f_ffff {
        return Err(PreGspError::InvalidPasid);
    }

    let target = u64::from(aperture_code(cfg.pdb_aperture)?);
    let mut base = cfg.pdb_pa | target;
    if cfg.pdb_aperture == Aperture::SystemCoherent {
        base |= INST_PDB_VOLATILE_BIT;
    }
    if cfg.mmu_format == MmuFormat::Ver2 {
        base |= INST_PDB_MMU_VER2_BIT;
        if cfg.fault_replay_tex {
            base |= INST_PDB_REPLAY_TEX_BIT;
        }
        if cfg.fault_replay_gcc {
            base |= INST_PDB_REPLAY_GCC_BIT;
        }
    }
    if cfg.big_page_64k {
        base |= INST_PDB_BIG_PAGE_64K_BIT;
    }

    let limit_m1 = cfg.va_limit - 1;
    let mut count = 0usize;
    let mut push = |offset: u32, value: u32| -> Result<(), PreGspError> {
        let slot = out.get_mut(count).ok_or(PreGspError::BufferTooSmall)?;
        *slot = PreGspRegWrite { offset, value };
        count += 1;
        Ok(())
    };

    push(INST_MEM_PDB_LO_OFFSET, base as u32)?;
    push(INST_MEM_PDB_HI_OFFSET, (base >> 32) as u32)?;
    push(INST_MEM_VA_LIMIT_LO_OFFSET, limit_m1 as u32)?;
    push(INST_MEM_VA_LIMIT_HI_OFFSET, (limit_m1 >> 32) as u32)?;

    if cfg.subcontext_capable {
        let ats_val = (cfg.pasid & 0x000f_ffff)
            | if cfg.enable_ats {
                INST_ATS_ENABLE_BIT
            } else {
                0
            };
        push(INST_MEM_ATS_PASID_OFFSET, ats_val)?;
        // Subcontext 0 mirrors main PDB (`gv100_vmm_join:47-48`)
        push(INST_MEM_SC_PDB_BASE_OFFSET, base as u32)?;
        push(INST_MEM_SC_PDB_BASE_OFFSET + 4, (base >> 32) as u32)?;
    }

    Ok(count)
}

// ---------------------------------------------------------------------------
// (2) RAMFC GPFIFO Init & Runlist / CCSR Descriptors
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreGspProfile {
    Maxwell, // GM10x / GM20x: MMU v1, gk104 RAMFC, gm107 8B runlist, BAR1 USERD
    Pascal,  // GP10x: MMU v2, gk104 RAMFC, gp100 8B runlist, BAR1 USERD
    Volta,   // GV100: MMU v2 + subctx, gv100 RAMFC, gv100 16B runlist, USERMODE(chid)
    Turing,  // TU10x fallback: MMU v2 + subctx, gv100 RAMFC, gv100 16B runlist, USERMODE(runl|chid)
}

impl PreGspProfile {
    pub const fn from_arch_family(family: ArchFamily) -> Result<Self, PreGspError> {
        match family {
            ArchFamily::Maxwell1 | ArchFamily::Maxwell2 => Ok(Self::Maxwell),
            ArchFamily::Pascal => Ok(Self::Pascal),
            ArchFamily::Volta => Ok(Self::Volta),
            ArchFamily::Turing => Ok(Self::Turing),
            _ => Err(PreGspError::UnsupportedArchitecture),
        }
    }

    pub const fn mmu_format(self) -> MmuFormat {
        match self {
            Self::Maxwell => MmuFormat::Ver1,
            Self::Pascal | Self::Volta | Self::Turing => MmuFormat::Ver2,
        }
    }

    pub const fn subcontext_capable(self) -> bool {
        matches!(self, Self::Volta | Self::Turing)
    }

    pub const fn uses_usermode_doorbell(self) -> bool {
        matches!(self, Self::Volta | Self::Turing)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RamfcConfig {
    pub profile: PreGspProfile,
    pub chid: u16,
    pub userd_pa: u64,
    pub userd_aperture: Aperture,
    pub gpfifo_gpu_va: u64,
    pub gpfifo_bytes: u64,
    pub devm: u32,
    pub privileged: bool,
}

/// Encodes clean-room RAMFC initialization writes inside `INST_MEM` (`gk104.c:82-104`, `gv100.c:41-61`).
pub fn encode_ramfc_init_writes(
    cfg: &RamfcConfig,
    out: &mut [PreGspRegWrite],
) -> Result<usize, PreGspError> {
    if cfg.chid >= 4096 {
        return Err(PreGspError::InvalidChannelId);
    }
    userd_words(cfg.userd_pa, cfg.userd_aperture).map_err(|_| PreGspError::AddressOutOfRange)?;
    if (cfg.gpfifo_gpu_va & 7) != 0 || cfg.gpfifo_gpu_va >= (1u64 << 40) {
        return Err(PreGspError::AddressOutOfRange);
    }
    if cfg.gpfifo_bytes < 16 || !cfg.gpfifo_bytes.is_power_of_two() {
        return Err(PreGspError::InvalidGpfifoSize);
    }
    let gp_entries = cfg.gpfifo_bytes / 8;
    let limit2 = gp_entries.trailing_zeros();
    if limit2 == 0 || limit2 > 0x1f {
        return Err(PreGspError::InvalidGpfifoSize);
    }
    if cfg.devm > 0xfff {
        return Err(PreGspError::InvalidChannelId);
    }

    let mut n = 0usize;
    let mut push = |offset: u32, value: u32| -> Result<(), PreGspError> {
        let slot = out.get_mut(n).ok_or(PreGspError::BufferTooSmall)?;
        *slot = PreGspRegWrite { offset, value };
        n += 1;
        Ok(())
    };

    push(0x008, cfg.userd_pa as u32)?;
    push(0x00c, (cfg.userd_pa >> 32) as u32)?;
    push(0x010, 0x0000_face)?;

    let w030 = match cfg.profile {
        PreGspProfile::Maxwell | PreGspProfile::Pascal => 0xffff_f902,
        PreGspProfile::Volta | PreGspProfile::Turing => 0x7fff_f902,
    };
    push(0x030, w030)?;

    push(0x048, cfg.gpfifo_gpu_va as u32)?;
    push(0x04c, ((cfg.gpfifo_gpu_va >> 32) as u32) | (limit2 << 16))?;
    push(0x084, 0x2040_0000)?;
    push(0x094, 0x3000_0000 | cfg.devm)?;

    match cfg.profile {
        PreGspProfile::Maxwell | PreGspProfile::Pascal => {
            push(0x09c, 0x0000_0100)?;
            push(0x0ac, 0x0000_001f)?;
            push(0x0b8, 0xf800_0000)?;
            push(0x0e4, if cfg.privileged { 0x20 } else { 0 })?;
            push(0x0e8, u32::from(cfg.chid))?;
            push(0x0f8, 0x1000_3080)?;
            push(0x0fc, 0x1000_0010)?;
        }
        PreGspProfile::Volta | PreGspProfile::Turing => {
            push(0x0e4, if cfg.privileged { 0x20 } else { 0 })?;
            push(0x0e8, u32::from(cfg.chid))?;
            push(0x0f4, 0x0000_1000 | if cfg.privileged { 0x100 } else { 0 })?;
            push(0x0f8, 0x1000_3080)?;
        }
    }

    Ok(n)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodedRunlistEntry {
    Words2([u32; 2]), // GM107 / GP100 (`8` B)
    Words4([u32; 4]), // GV100 / TU102 (`16` B)
}

impl EncodedRunlistEntry {
    pub fn dword_len(self) -> usize {
        match self {
            Self::Words2(_) => 2,
            Self::Words4(_) => 4,
        }
    }

    pub fn word(&self, idx: usize) -> Option<u32> {
        match self {
            Self::Words2(w) => w.get(idx).copied(),
            Self::Words4(w) => w.get(idx).copied(),
        }
    }
}

/// Encodes one channel runlist entry (`gm107.c:46-50`, `gp100.c:33-37`, `gv100.c:182-191`).
pub fn encode_runlist_entry(
    profile: PreGspProfile,
    chid: u16,
    runqueue: u8,
    inst_pa: u64,
    userd_pa: u64,
) -> Result<EncodedRunlistEntry, PreGspError> {
    if chid >= 4096 || runqueue > 1 {
        return Err(PreGspError::InvalidChannelId);
    }
    if (inst_pa & 4095) != 0 || inst_pa >= (1u64 << 40) {
        return Err(PreGspError::AddressOutOfRange);
    }
    if (userd_pa & 511) != 0 || userd_pa >= (1u64 << 40) {
        return Err(PreGspError::AddressOutOfRange);
    }
    match profile {
        PreGspProfile::Maxwell => Ok(EncodedRunlistEntry::Words2([
            u32::from(chid),
            (inst_pa >> 12) as u32,
        ])),
        PreGspProfile::Pascal => Ok(EncodedRunlistEntry::Words2([
            u32::from(chid) | (u32::from(runqueue) << 14),
            (inst_pa >> 12) as u32,
        ])),
        PreGspProfile::Volta | PreGspProfile::Turing => Ok(EncodedRunlistEntry::Words4([
            (userd_pa as u32) | (u32::from(runqueue) << 1),
            (userd_pa >> 32) as u32,
            (inst_pa as u32) | u32::from(chid),
            (inst_pa >> 32) as u32,
        ])),
    }
}

// ---------------------------------------------------------------------------
// (3) Unlock-Parity Invariants Across Maxwell..Turing (`PARITY_AND_UNLOCKS.md`)
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreGspUnlockParity {
    pub allow_p2p: bool,
    pub allow_rebar1: bool,
    pub allow_unlimited_nvenc: bool,
    pub allow_vgpu_guest: bool,
    pub no_brand_throttling: bool,
    pub turing_tensor_fp32_unlock: bool,
}

impl PreGspUnlockParity {
    pub const fn full_parity(profile: PreGspProfile) -> Self {
        Self {
            allow_p2p: true,
            allow_rebar1: true,
            allow_unlimited_nvenc: true,
            allow_vgpu_guest: true,
            no_brand_throttling: true,
            turing_tensor_fp32_unlock: matches!(profile, PreGspProfile::Turing),
        }
    }

    pub const fn verify_no_locks(self) -> Result<(), PreGspError> {
        if self.allow_p2p
            && self.allow_rebar1
            && self.allow_unlimited_nvenc
            && self.allow_vgpu_guest
            && self.no_brand_throttling
        {
            Ok(())
        } else {
            Err(PreGspError::ArtificialLockViolation)
        }
    }
}

// ---------------------------------------------------------------------------
// (4) Ordered Zero-I/O Pre-GSP Bring-Up Plan (`PreGspStep`)
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreGspBringupConfig {
    pub family: ArchFamily,
    pub boot0: u32,
    pub boot42: u32,
    pub chid: u16,
    pub runlist_id: u8,
    pub runqueue: u8,
    pub inst_pa: u64,
    pub inst_aperture: Aperture,
    pub pdb_pa: u64,
    pub pdb_aperture: Aperture,
    pub va_limit: u64,
    pub big_page_64k: bool,
    pub userd_pa: u64,
    pub userd_aperture: Aperture,
    pub gpfifo_gpu_va: u64,
    pub gpfifo_bytes: u64,
    pub runlist_pa: u64,
    pub runlist_aperture: Aperture,
    pub privileged: bool,
    pub enable_turing_tensor_unlock: bool,
}

/// Compact 16-byte ordered bringup plan step (zero I/O, stack-friendly <= 1024 B).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreGspStep {
    None,
    VerifyIdentityAndUnlocks {
        boot42_arch: u32,
        mmu_format_num: u8,
        turing_tensor_unlock: bool,
    },
    RunPreGspEngineBoot {
        is_fallback: bool,
    },
    UnlockTuringTensorReg {
        offset: u32,
        value: u32,
    },
    WriteInstMemWord {
        offset: u32,
        value: u32,
    },
    WriteRamfcWord {
        offset: u32,
        value: u32,
    },
    ZeroUserdWord {
        offset: u32,
        value: u32,
    },
    MmioMaskWrite {
        reg_offset: u32,
        mask: u32,
        value: u32,
    },
    MmioWrite32 {
        reg_offset: u32,
        value: u32,
    },
    WriteRunlistDword {
        word_index: u32,
        value: u32,
    },
    ArmDoorbell {
        is_usermode: bool,
        offset: u32,
        token: u32,
    },
}

pub struct PreGspBringupPlan {
    pub profile: PreGspProfile,
    pub unlocks: PreGspUnlockParity,
    pub steps: [PreGspStep; MAX_PRE_GSP_STEPS],
    pub len: usize,
}

impl PreGspBringupPlan {
    pub const fn empty() -> Self {
        Self {
            profile: PreGspProfile::Maxwell,
            unlocks: PreGspUnlockParity::full_parity(PreGspProfile::Maxwell),
            steps: [PreGspStep::None; MAX_PRE_GSP_STEPS],
            len: 0,
        }
    }

    pub fn reset(&mut self) {
        self.steps.fill(PreGspStep::None);
        self.len = 0;
    }

    pub fn as_slice(&self) -> &[PreGspStep] {
        let n = self.len.min(MAX_PRE_GSP_STEPS);
        self.steps.get(..n).unwrap_or(&[])
    }

    fn push(&mut self, step: PreGspStep) -> Result<(), PreGspError> {
        let slot = self
            .steps
            .get_mut(self.len)
            .ok_or(PreGspError::PlanCapacityExceeded)?;
        *slot = step;
        self.len += 1;
        Ok(())
    }

    /// Generates an ordered Pre-GSP / Turing-fallback bring-up plan in-place without any I/O.
    pub fn build(&mut self, cfg: &PreGspBringupConfig) -> Result<(), PreGspError> {
        self.reset();

        let profile = PreGspProfile::from_arch_family(cfg.family)?;
        if cfg.boot42 != 0 {
            let decoded = BootId::decode(cfg.boot0, cfg.boot42);
            if decoded.arch_family() != Some(cfg.family) {
                return Err(PreGspError::BootIdMismatch);
            }
        }
        let unlocks = PreGspUnlockParity::full_parity(profile);
        unlocks.verify_no_locks()?;

        let ccsr = ccsr_binding(cfg.inst_pa, cfg.inst_aperture)
            .map_err(|_| PreGspError::AddressOutOfRange)?;
        let [runl_base_w, runl_submit_w] =
            runlist_command(cfg.runlist_pa, cfg.runlist_aperture, cfg.runlist_id, 1)
                .map_err(|_| PreGspError::InvalidRunlistId)?;

        self.profile = profile;
        self.unlocks = unlocks;

        let mmu_num = match profile.mmu_format() {
            MmuFormat::Ver1 => 1,
            MmuFormat::Ver2 => 2,
            MmuFormat::Ver3 => 3,
        };
        let turing_unlock = profile == PreGspProfile::Turing && cfg.enable_turing_tensor_unlock;

        // 1. Verify chip identity & unlock policy
        self.push(PreGspStep::VerifyIdentityAndUnlocks {
            boot42_arch: BootId::decode(cfg.boot0, cfg.boot42).boot42_arch(),
            mmu_format_num: mmu_num,
            turing_tensor_unlock: turing_unlock,
        })?;

        // 2. Native Pre-GSP boot (`pre_gsp::boot_pre_gsp_gpu` sequence; fallback flag on Turing)
        self.push(PreGspStep::RunPreGspEngineBoot {
            is_fallback: profile == PreGspProfile::Turing,
        })?;

        // 3. Turing SM Speed-Select FP32 Tensor full-rate unlock parity (`ada_tensor_unlock.rs`)
        if turing_unlock {
            if let Some(layout) = SpeedSelectLayout::for_arch(ARCH_TURING) {
                self.push(PreGspStep::UnlockTuringTensorReg {
                    offset: layout.plm,
                    value: PLM_WRITE_LEVEL0_ENABLE,
                })?;
                self.push(PreGspStep::UnlockTuringTensorReg {
                    offset: layout.ss0,
                    value: SS0_FULL_RATE,
                })?;
                self.push(PreGspStep::UnlockTuringTensorReg {
                    offset: layout.ss1,
                    value: SS1_FULL_RATE,
                })?;
            }
        }

        // 4. Instance Block PDB (`MMU v1` Maxwell vs `MMU v2 + subcontext` Pascal/Volta/Turing)
        let mut inst_writes = [PreGspRegWrite::empty(); MAX_PRE_GSP_WRITE_LIST];
        let pdb_cfg = InstMemPdbConfig {
            mmu_format: profile.mmu_format(),
            subcontext_capable: profile.subcontext_capable(),
            pdb_pa: cfg.pdb_pa,
            pdb_aperture: cfg.pdb_aperture,
            va_limit: cfg.va_limit,
            big_page_64k: cfg.big_page_64k,
            fault_replay_tex: false,
            fault_replay_gcc: false,
            enable_ats: false,
            pasid: 0,
        };
        let inst_n = encode_inst_pdb_writes(&pdb_cfg, &mut inst_writes)?;
        for w in inst_writes.get(..inst_n).unwrap_or(&[]) {
            self.push(PreGspStep::WriteInstMemWord {
                offset: w.offset,
                value: w.value,
            })?;
        }

        // 5. Invalidate MMU PDB (`NV_PFB_PRI_MMU_INVALIDATE*`) before channel start
        let pdb_inv = ((cfg.pdb_pa >> 12) as u32) & 0x0fff_ffff;
        self.push(PreGspStep::MmioWrite32 {
            reg_offset: NV_PFB_PRI_MMU_INVALIDATE_PDB,
            value: pdb_inv,
        })?;
        self.push(PreGspStep::MmioWrite32 {
            reg_offset: NV_PFB_PRI_MMU_INVALIDATE,
            value: 0x8000_0003,
        })?;

        // 6. RAMFC GPFIFO / USERD initialization words
        let mut ramfc_writes = [PreGspRegWrite::empty(); MAX_PRE_GSP_WRITE_LIST];
        let ramfc_cfg = RamfcConfig {
            profile,
            chid: cfg.chid,
            userd_pa: cfg.userd_pa,
            userd_aperture: cfg.userd_aperture,
            gpfifo_gpu_va: cfg.gpfifo_gpu_va,
            gpfifo_bytes: cfg.gpfifo_bytes,
            devm: 0xfff,
            privileged: cfg.privileged,
        };
        let ramfc_n = encode_ramfc_init_writes(&ramfc_cfg, &mut ramfc_writes)?;
        for w in ramfc_writes.get(..ramfc_n).unwrap_or(&[]) {
            self.push(PreGspStep::WriteRamfcWord {
                offset: w.offset,
                value: w.value,
            })?;
        }

        // 7. Zero USERD GP_GET (`0x88`) & GP_PUT (`0x8c`) in USERD (`USERD_BYTES = 512`)
        let _ = USERD_BYTES;
        self.push(PreGspStep::ZeroUserdWord {
            offset: USERD_GP_GET as u32,
            value: 0,
        })?;
        self.push(PreGspStep::ZeroUserdWord {
            offset: USERD_GP_PUT as u32,
            value: 0,
        })?;

        // 8. Bind channel runlist & INST_MEM in CCSR, then enable channel (`gk104.c:48-79`)
        let ch_stride = u32::from(cfg.chid) * 8;
        self.push(PreGspStep::MmioMaskWrite {
            reg_offset: NV_CCSR_CHANNEL_CTRL_BASE + ch_stride,
            mask: NV_CCSR_CHANNEL_RUNLIST_MASK,
            value: u32::from(cfg.runlist_id) << 16,
        })?;
        self.push(PreGspStep::MmioWrite32 {
            reg_offset: NV_CCSR_CHANNEL_BASE + ch_stride,
            value: ccsr,
        })?;
        self.push(PreGspStep::MmioMaskWrite {
            reg_offset: NV_CCSR_CHANNEL_CTRL_BASE + ch_stride,
            mask: NV_CCSR_CHANNEL_ENABLE_SET,
            value: NV_CCSR_CHANNEL_ENABLE_SET,
        })?;

        // 9. Build runlist entry words & submit to `NV_PFIFO_RUNLIST_{BASE,SUBMIT}`
        let r_entry =
            encode_runlist_entry(profile, cfg.chid, cfg.runqueue, cfg.inst_pa, cfg.userd_pa)?;
        for i in 0..r_entry.dword_len() {
            let val = r_entry.word(i).ok_or(PreGspError::BufferTooSmall)?;
            self.push(PreGspStep::WriteRunlistDword {
                word_index: i as u32,
                value: val,
            })?;
        }

        self.push(PreGspStep::MmioMaskWrite {
            reg_offset: NV_PFIFO_ENG_RUNLIST_ALLOW,
            mask: 1u32 << cfg.runlist_id,
            value: 0,
        })?;
        self.push(PreGspStep::MmioWrite32 {
            reg_offset: NV_PFIFO_RUNLIST_BASE,
            value: runl_base_w,
        })?;
        self.push(PreGspStep::MmioWrite32 {
            reg_offset: NV_PFIFO_RUNLIST_SUBMIT,
            value: runl_submit_w,
        })?;

        // 10. Arm doorbell / work-submit descriptor (USERD GP_PUT vs Volta/Turing USERMODE)
        let doorbell_step = match profile {
            PreGspProfile::Maxwell | PreGspProfile::Pascal => PreGspStep::ArmDoorbell {
                is_usermode: false,
                offset: USERD_GP_PUT as u32,
                token: 0,
            },
            PreGspProfile::Volta => PreGspStep::ArmDoorbell {
                is_usermode: true,
                offset: NV_USERMODE_NOTIFY_CHANNEL_PENDING,
                token: u32::from(cfg.chid),
            },
            PreGspProfile::Turing => PreGspStep::ArmDoorbell {
                is_usermode: true,
                offset: NV_USERMODE_NOTIFY_CHANNEL_PENDING,
                token: (u32::from(cfg.runlist_id) << 16) | u32::from(cfg.chid),
            },
        };
        self.push(doorbell_step)?;

        Ok(())
    }
}
