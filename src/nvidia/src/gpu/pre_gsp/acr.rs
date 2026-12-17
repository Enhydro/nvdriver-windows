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
mod tests {
    use super::*;
    use crate::gpu::pre_gsp::falcon::{
        CPUCTL_HALTED, CPUCTL_STARTCPU, FALCON_BOOTVEC, FALCON_CPUCTL, FALCON_CTXACK,
        FALCON_DMACTL, FALCON_ENGINE_RESET, FALCON_INSTANCE, FALCON_IRQSCLR, FALCON_MAILBOX0,
        FALCON_MAILBOX1,
    };

    struct FakeAcr {
        host_base: u32,
        mailbox0: u32,
        writes: [(u32, u32); 16],
        n: usize,
    }

    impl FakeAcr {
        fn new(host: Option<FalconUnit>, mailbox0: u32) -> Self {
            Self {
                host_base: host.map(|h| h.base).unwrap_or(0),
                mailbox0,
                writes: [(0, 0); 16],
                n: 0,
            }
        }

        fn writes(&self) -> &[(u32, u32)] {
            &self.writes[..self.n]
        }
    }

    impl MmioAccess for FakeAcr {
        fn read32(&self, offset: u32) -> u32 {
            if offset == self.host_base + FALCON_CPUCTL {
                CPUCTL_HALTED
            } else if offset == self.host_base + FALCON_MAILBOX0 {
                self.mailbox0
            } else {
                0
            }
        }

        fn write32(&mut self, offset: u32, value: u32) {
            if let Some(slot) = self.writes.get_mut(self.n) {
                *slot = (offset, value);
                self.n += 1;
            }
        }
    }

    #[test]
    fn host_falcon_selection_covers_every_architecture() {
        let rows = [
            (ArchFamily::Maxwell1, Some(FalconUnit::PMU)),
            (ArchFamily::Maxwell2, Some(FalconUnit::PMU)),
            (ArchFamily::Pascal, Some(FalconUnit::SEC2)),
            (ArchFamily::Volta, Some(FalconUnit::SEC2)),
            (ArchFamily::Turing, None),
            (ArchFamily::Ampere, None),
            (ArchFamily::Ada, None),
            (ArchFamily::Hopper, None),
            (ArchFamily::Blackwell1, None),
            (ArchFamily::Blackwell2, None),
            (ArchFamily::Rubin, None),
        ];
        for (family, expected) in rows {
            assert_eq!(select_acr_host_falcon(family), expected, "{family:?}");
        }
    }

    #[test]
    fn bootstrap_rejects_unsupported_family_and_bad_wpr_geometry_without_writes() {
        let cfg = AcrWprConfig {
            wpr_base: 0x4000_0000,
            wpr_size: ACR_REGION_ALIGNMENT,
            instance_block_phys: 0x5000,
            hs_bootvec: 0x1000,
        };
        let mut io = FakeAcr::new(None, 0);
        assert_eq!(
            bootstrap_acr(&mut io, ArchFamily::Turing, &cfg),
            Err(NvStatus::NOT_SUPPORTED)
        );
        assert!(io.writes().is_empty());

        let host = select_acr_host_falcon(ArchFamily::Pascal);
        let bad = [
            AcrWprConfig {
                wpr_size: ACR_REGION_ALIGNMENT - 1,
                ..cfg
            },
            AcrWprConfig {
                wpr_base: cfg.wpr_base + 1,
                ..cfg
            },
            AcrWprConfig {
                wpr_size: cfg.wpr_size + 1,
                ..cfg
            },
        ];
        for c in bad {
            let mut io = FakeAcr::new(host, 0);
            assert_eq!(
                bootstrap_acr(&mut io, ArchFamily::Pascal, &c),
                Err(NvStatus::INVALID_ARGUMENT)
            );
            assert!(io.writes().is_empty());
        }
    }

    #[test]
    fn bootstrap_programs_wpr1_launches_host_and_returns_receipt() {
        let cfg = AcrWprConfig {
            wpr_base: 0x4000_0000,
            wpr_size: ACR_REGION_ALIGNMENT,
            instance_block_phys: 0x0000_1234_5000,
            hs_bootvec: 0x1_0000,
        };
        let host = FalconUnit::SEC2;
        let mut io = FakeAcr::new(Some(host), 0);
        let receipt = bootstrap_acr(&mut io, ArchFamily::Pascal, &cfg).unwrap();
        assert_eq!(receipt.host_falcon, "SEC2");
        assert_eq!(receipt.wpr_base, cfg.wpr_base);
        assert_eq!(receipt.wpr_end, cfg.wpr_base + cfg.wpr_size);
        assert_eq!(receipt.mailbox0, 0);
        assert!(receipt.ls_falcons_authorized);
        assert_eq!(
            io.writes(),
            &[
                (NV_PFB_PRI_MMU_WPR1_ADDR_LO, (cfg.wpr_base >> 12) as u32),
                (NV_PFB_PRI_MMU_WPR1_ADDR_HI, (receipt.wpr_end >> 12) as u32),
                (host.base + FALCON_ENGINE_RESET, 1),
                (host.base + FALCON_ENGINE_RESET, 0),
                (host.base + FALCON_IRQSCLR, 0xffff_ffff),
                (
                    host.base + FALCON_INSTANCE,
                    ((cfg.instance_block_phys >> 12) as u32) | (1 << 30)
                ),
                (host.base + FALCON_CTXACK, 1),
                (host.base + FALCON_MAILBOX0, 0),
                (host.base + FALCON_MAILBOX1, 0),
                (host.base + FALCON_BOOTVEC, cfg.hs_bootvec),
                (host.base + FALCON_DMACTL, 0),
                (host.base + FALCON_CPUCTL, CPUCTL_STARTCPU),
            ]
        );

        let pmu = FalconUnit::PMU;
        let mut io = FakeAcr::new(Some(pmu), 0);
        let receipt = bootstrap_acr(&mut io, ArchFamily::Maxwell2, &cfg).unwrap();
        assert_eq!(receipt.host_falcon, "PMU");
        assert_eq!(
            io.writes()[0],
            (NV_PFB_PRI_MMU_WPR1_ADDR_LO, (cfg.wpr_base >> 12) as u32)
        );
    }

    #[test]
    fn bootstrap_fails_on_nonzero_mailbox_and_saturates_wpr_end() {
        let cfg = AcrWprConfig {
            wpr_base: 0x4000_0000,
            wpr_size: ACR_REGION_ALIGNMENT,
            instance_block_phys: 0x5000,
            hs_bootvec: 0x1000,
        };
        let host = FalconUnit::PMU;
        let mut io = FakeAcr::new(Some(host), 0xdead);
        assert_eq!(
            bootstrap_acr(&mut io, ArchFamily::Maxwell1, &cfg),
            Err(NvStatus(0xffff))
        );

        let base = u64::MAX & !(ACR_REGION_ALIGNMENT - 1);
        let saturating = AcrWprConfig {
            wpr_base: base,
            wpr_size: ACR_REGION_ALIGNMENT * 2,
            ..cfg
        };
        let mut io = FakeAcr::new(Some(host), 0);
        let receipt = bootstrap_acr(&mut io, ArchFamily::Maxwell1, &saturating).unwrap();
        assert_eq!(receipt.wpr_end, u64::MAX);
        assert_eq!(
            io.writes()[0],
            (NV_PFB_PRI_MMU_WPR1_ADDR_LO, (base >> 12) as u32)
        );
        assert_eq!(
            io.writes()[1],
            (NV_PFB_PRI_MMU_WPR1_ADDR_HI, (u64::MAX >> 12) as u32)
        );
    }
}
