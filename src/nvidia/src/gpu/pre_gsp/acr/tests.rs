//! Focused behavioral tests for the Pre-GSP ACR bootstrap (`[A]`/`[V]` offline).

use super::*;
use crate::gpu::pre_gsp::falcon::{
    CPUCTL_HALTED, CPUCTL_STARTCPU, FALCON_BOOTVEC, FALCON_CPUCTL, FALCON_CTXACK, FALCON_DMACTL,
    FALCON_ENGINE_RESET, FALCON_INSTANCE, FALCON_IRQSCLR, FALCON_MAILBOX0, FALCON_MAILBOX1,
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

fn valid_acr_cfg() -> AcrWprConfig {
    AcrWprConfig {
        wpr_base: 0x4000_0000,
        wpr_size: ACR_REGION_ALIGNMENT,
        instance_block_phys: 0x5000,
        hs_bootvec: 0x1000,
    }
}

fn pascal_acr_cfg() -> AcrWprConfig {
    AcrWprConfig {
        wpr_base: 0x4000_0000,
        wpr_size: ACR_REGION_ALIGNMENT,
        instance_block_phys: 0x0000_1234_5000,
        hs_bootvec: 0x1_0000,
    }
}

#[test]
fn bootstrap_rejects_unsupported_family_without_writes() {
    let cfg = valid_acr_cfg();
    let mut io = FakeAcr::new(None, 0);
    assert_eq!(
        bootstrap_acr(&mut io, ArchFamily::Turing, &cfg),
        Err(NvStatus::NOT_SUPPORTED)
    );
    assert!(io.writes().is_empty());
}

#[test]
fn bootstrap_rejects_bad_wpr_geometry_without_writes() {
    let cfg = valid_acr_cfg();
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
fn bootstrap_programs_wpr1_and_launches_sec2_host() {
    let cfg = pascal_acr_cfg();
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
}

#[test]
fn bootstrap_launches_pmu_host_for_maxwell2() {
    let cfg = pascal_acr_cfg();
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

    // Largest ACR-aligned address below `u64::MAX`.
    let base = !(ACR_REGION_ALIGNMENT - 1);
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
