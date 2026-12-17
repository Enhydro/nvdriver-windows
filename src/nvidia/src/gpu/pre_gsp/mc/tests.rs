//! Focused behavioral tests for the Pre-GSP MC engine (`[A]`/`[V]` offline).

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
