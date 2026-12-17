//! Pre-GSP Access Controlled Regions (`OBJACR`) WPR1 setup & HS Falcon bootstrap
//! (aligned with `nvdriver/src/nvidia/src/gpu/acr_load.rs`).
#![forbid(unsafe_code)]

use super::falcon::{FalconUnit, FALCON_MAILBOX0, FALCON_MAILBOX1};
use crate::gpu::chip_arch::ArchFamily;
use crate::gpu::MmioAccess;
use nv_win_abi::NvStatus;

/// WPR region alignment (`128 KiB`, `OBJACR+120`).
pub const ACR_REGION_ALIGNMENT: u64 = 0x2_0000;
/// Falcon VA aperture (`class 0x90f1`, `_nv028420rm`).
pub const FALCON_VA_START: u64 = 0x1000;
pub const FALCON_VA_LIMIT: u64 = 0x2000_0fff;
/// `NV_PFB_PRI_MMU_WPR1_ADDR_LO` / `HI` (Volta/Pascal WPR1 lock registers).
pub const NV_PFB_PRI_MMU_WPR1_ADDR_LO: u32 = 0x001f_a820;
pub const NV_PFB_PRI_MMU_WPR1_ADDR_HI: u32 = 0x001f_a824;

/// Configuration for a Pre-GSP WPR1 ACR region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcrWprConfig {
    pub wpr_base: u64,
    pub wpr_size: u64,
    pub instance_block_phys: u64,
    pub hs_bootvec: u32,
}

/// Verified result of Pre-GSP ACR bootstrap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcrBootstrapReceipt {
    pub host_falcon: &'static str,
    pub wpr_base: u64,
    pub wpr_end: u64,
    pub mailbox0: u32,
    pub ls_falcons_authorized: bool,
}

/// Selects the HS ACR host Falcon for each Pre-GSP architecture:
/// - Maxwell (`GM10x`/`GM20x`): `PMU`
/// - Pascal (`GP10x`) & Volta (`GV100`): `SEC2`
pub const fn select_acr_host_falcon(family: ArchFamily) -> Option<FalconUnit> {
    match family {
        ArchFamily::Maxwell1 | ArchFamily::Maxwell2 => Some(FalconUnit::PMU),
        ArchFamily::Pascal | ArchFamily::Volta => Some(FalconUnit::SEC2),
        _ => None,
    }
}

/// Executes Pre-GSP WPR1 programming and HS ACR Falcon launch to authorize LS falcons
/// (`PMU`, `FECS`, `GPCCS`).
pub fn bootstrap_acr(
    mmio: &mut impl MmioAccess,
    family: ArchFamily,
    cfg: &AcrWprConfig,
) -> Result<AcrBootstrapReceipt, NvStatus> {
    let host = select_acr_host_falcon(family).ok_or(NvStatus::NOT_SUPPORTED)?;
    if cfg.wpr_size < ACR_REGION_ALIGNMENT
        || (cfg.wpr_base & (ACR_REGION_ALIGNMENT - 1)) != 0
        || (cfg.wpr_size & (ACR_REGION_ALIGNMENT - 1)) != 0
    {
        return Err(NvStatus::INVALID_ARGUMENT);
    }

    let wpr_end = cfg.wpr_base.saturating_add(cfg.wpr_size);
    mmio.write32(NV_PFB_PRI_MMU_WPR1_ADDR_LO, (cfg.wpr_base >> 12) as u32);
    mmio.write32(NV_PFB_PRI_MMU_WPR1_ADDR_HI, (wpr_end >> 12) as u32);

    host.reset(mmio)?;
    host.bind_instance(mmio, cfg.instance_block_phys)?;
    mmio.write32(host.base + FALCON_MAILBOX0, 0);
    mmio.write32(host.base + FALCON_MAILBOX1, 0);

    let mb0 = host.start(mmio, cfg.hs_bootvec, true, 16)?;
    if mb0 != 0 {
        return Err(NvStatus(0xffff));
    }

    Ok(AcrBootstrapReceipt {
        host_falcon: host.name,
        wpr_base: cfg.wpr_base,
        wpr_end,
        mailbox0: mb0,
        ls_falcons_authorized: true,
    })
}

#[cfg(test)]
#[path = "acr/tests.rs"]
mod tests;
