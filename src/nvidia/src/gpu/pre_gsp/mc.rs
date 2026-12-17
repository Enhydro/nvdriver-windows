//! Pre-GSP Master Control (`OBJMC`) engine reset and interrupt snapshot
//! (aligned with `nvdriver/src/nvidia/src/gpu/mc_reset.rs`).
#![forbid(unsafe_code)]

use crate::gpu::MmioAccess;
use nv_win_abi::NvStatus;

pub const NV_PMC_INTR_EN_0: u32 = 0x0000_0140;
pub const NV_PMC_ENABLE: u32 = 0x0000_0200;
pub const NV_PBUS_FLUSH_RECOVERY: u32 = 0x0000_15f8;
/// PCI command register in the BAR0 configuration window (`NV_PCFG + 4`).
pub const NV_PCFG_PCI_COMMAND: u32 = 0x0008_8004;
pub const PCI_COMMAND_BUS_MASTER: u32 = 0x0000_0004;

/// Core `NV_PMC_ENABLE` bits toggled during Pre-GSP engine bring-up.
pub const PMC_ENABLE_CE: u32 = 1 << 5; // 0x20
pub const PMC_ENABLE_PFIFO: u32 = 1 << 8; // 0x100
pub const PMC_ENABLE_PGRAPH: u32 = 1 << 12; // 0x1000
pub const PMC_ENABLE_PDISP: u32 = 1 << 30; // 0x4000_0000
pub const PMC_ENABLE_CORE_MASK: u32 =
    PMC_ENABLE_CE | PMC_ENABLE_PFIFO | PMC_ENABLE_PGRAPH | PMC_ENABLE_PDISP;

/// Snapshot produced by `reset_and_enable_engines`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct McResetReceipt {
    pub saved_pci_cmd: u32,
    pub intr_en_snapshot: u32,
    pub pmc_enable_after: u32,
}

/// Executes the `OBJMC` reset sequence:
/// 1. Snapshot and temporarily mask PCI Bus Master in `NV_PCFG_PCI_COMMAND` (`0x88004`).
/// 2. Snapshot `NV_PMC_INTR_EN_0` (`0x140`).
/// 3. Clear and re-assert requested `NV_PMC_ENABLE` (`0x200`) engine bits.
/// 4. Restore `NV_PCFG_PCI_COMMAND` and return the verified readback receipt.
pub fn reset_and_enable_engines(
    mmio: &mut impl MmioAccess,
    engine_mask: u32,
) -> Result<McResetReceipt, NvStatus> {
    let saved_pci_cmd = mmio.read32(NV_PCFG_PCI_COMMAND);
    if saved_pci_cmd == u32::MAX {
        return Err(NvStatus(0x40));
    }

    // Quiesce bus mastering during PMC reset pulse.
    mmio.write32(NV_PCFG_PCI_COMMAND, saved_pci_cmd & !PCI_COMMAND_BUS_MASTER);

    let intr_en_snapshot = mmio.read32(NV_PMC_INTR_EN_0);
    let cur_enable = mmio.read32(NV_PMC_ENABLE);

    // Assert reset (clear bits) then release reset (set bits).
    mmio.write32(NV_PMC_ENABLE, cur_enable & !engine_mask);
    let next_enable = cur_enable | engine_mask;
    mmio.write32(NV_PMC_ENABLE, next_enable);

    // Restore PCI command register.
    mmio.write32(NV_PCFG_PCI_COMMAND, saved_pci_cmd | PCI_COMMAND_BUS_MASTER);

    let pmc_enable_after = mmio.read32(NV_PMC_ENABLE);
    Ok(McResetReceipt {
        saved_pci_cmd,
        intr_en_snapshot,
        pmc_enable_after,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeMc {
        pci_cmd: u32,
        intr: u32,
        pmc: u32,
        writes: [(u32, u32); 6],
        n: usize,
    }

    impl FakeMc {
        fn new(pci_cmd: u32, intr: u32, pmc: u32) -> Self {
            Self {
                pci_cmd,
                intr,
                pmc,
                writes: [(0, 0); 6],
                n: 0,
            }
        }

        fn writes(&self) -> &[(u32, u32)] {
            &self.writes[..self.n]
        }
    }

    impl MmioAccess for FakeMc {
        fn read32(&self, offset: u32) -> u32 {
            match offset {
                NV_PCFG_PCI_COMMAND => self.pci_cmd,
                NV_PMC_INTR_EN_0 => self.intr,
                NV_PMC_ENABLE => self.pmc,
                _ => 0,
            }
        }

        fn write32(&mut self, offset: u32, value: u32) {
            match offset {
                NV_PCFG_PCI_COMMAND => self.pci_cmd = value,
                NV_PMC_ENABLE => self.pmc = value,
                _ => {}
            }
            if let Some(slot) = self.writes.get_mut(self.n) {
                *slot = (offset, value);
                self.n += 1;
            }
        }
    }

    #[test]
    fn reset_programs_pulse_restores_pci_command_and_returns_readback_receipt() {
        let initial_pci = 0x0010_0007;
        let initial_intr = 0x0000_0003;
        let initial_pmc = PMC_ENABLE_CE;
        let mut io = FakeMc::new(initial_pci, initial_intr, initial_pmc);
        let receipt = reset_and_enable_engines(&mut io, PMC_ENABLE_CORE_MASK).unwrap();
        assert_eq!(receipt.saved_pci_cmd, initial_pci);
        assert_eq!(receipt.intr_en_snapshot, initial_intr);
        assert_eq!(receipt.pmc_enable_after, initial_pmc | PMC_ENABLE_CORE_MASK);
        assert_eq!(
            io.writes(),
            &[
                (NV_PCFG_PCI_COMMAND, initial_pci & !PCI_COMMAND_BUS_MASTER),
                (NV_PMC_ENABLE, initial_pmc & !PMC_ENABLE_CORE_MASK),
                (NV_PMC_ENABLE, initial_pmc | PMC_ENABLE_CORE_MASK),
                (NV_PCFG_PCI_COMMAND, initial_pci | PCI_COMMAND_BUS_MASTER),
            ]
        );
        assert_eq!(io.pmc, initial_pmc | PMC_ENABLE_CORE_MASK);
        assert_eq!(io.intr, initial_intr);
    }

    #[test]
    fn reset_fails_closed_on_pci_bus_drop_without_writes() {
        let mut io = FakeMc::new(u32::MAX, 0x55aa, 0x1234);
        assert_eq!(
            reset_and_enable_engines(&mut io, PMC_ENABLE_CORE_MASK),
            Err(NvStatus(0x40))
        );
        assert!(io.writes().is_empty());
    }
}
