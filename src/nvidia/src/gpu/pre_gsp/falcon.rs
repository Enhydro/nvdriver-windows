//! Pre-GSP Falcon engine register primitives (SEC2, PMU, FECS, GPCCS).
//! Aligned with `nvdriver/src/nvidia/src/gpu/{falcon_boot.rs,acr_load.rs}`.
#![forbid(unsafe_code)]

use crate::gpu::MmioAccess;
use nv_win_abi::NvStatus;

pub const SEC2_BASE: u32 = 0x0008_7000;
pub const PMU_BASE: u32 = 0x0010_a000;
pub const FECS_BASE: u32 = 0x0040_9000;
pub const GPCCS_BASE: u32 = 0x0041_a000;

pub const FALCON_IRQSCLR: u32 = 0x0004;
pub const FALCON_IRQSTAT: u32 = 0x0008;
pub const FALCON_MAILBOX0: u32 = 0x0040;
pub const FALCON_MAILBOX1: u32 = 0x0044;
pub const FALCON_INSTANCE: u32 = 0x0054;
pub const FALCON_CTXACK: u32 = 0x0058;
pub const FALCON_CPUCTL: u32 = 0x0100;
pub const FALCON_BOOTVEC: u32 = 0x0104;
pub const FALCON_HWCFG: u32 = 0x0108;
pub const FALCON_DMACTL: u32 = 0x010c;
pub const FALCON_ENGINE_RESET: u32 = 0x03c0;

pub const CPUCTL_STARTCPU: u32 = 1 << 1;
pub const CPUCTL_HALTED: u32 = 1 << 4;

/// A single Pre-GSP Falcon microcontroller aperture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FalconUnit {
    pub name: &'static str,
    pub base: u32,
}

impl FalconUnit {
    pub const SEC2: Self = Self {
        name: "SEC2",
        base: SEC2_BASE,
    };
    pub const PMU: Self = Self {
        name: "PMU",
        base: PMU_BASE,
    };
    pub const FECS: Self = Self {
        name: "FECS",
        base: FECS_BASE,
    };
    pub const GPCCS: Self = Self {
        name: "GPCCS",
        base: GPCCS_BASE,
    };

    /// Resets the Falcon engine and clears pending interrupts (`IRQSCLR = 0xffff_ffff`).
    pub fn reset(self, mmio: &mut impl MmioAccess) -> Result<(), NvStatus> {
        mmio.write32(self.base + FALCON_ENGINE_RESET, 1);
        mmio.write32(self.base + FALCON_ENGINE_RESET, 0);
        mmio.write32(self.base + FALCON_IRQSCLR, 0xffff_ffff);
        Ok(())
    }

    /// Binds a 4 KiB-aligned instance block (`phys_addr >> 12`) to the Falcon's DMA engine.
    pub fn bind_instance(self, mmio: &mut impl MmioAccess, inst_phys: u64) -> Result<(), NvStatus> {
        let inst_val = ((inst_phys >> 12) as u32) | (1 << 30);
        mmio.write32(self.base + FALCON_INSTANCE, inst_val);
        mmio.write32(self.base + FALCON_CTXACK, 1);
        Ok(())
    }

    /// Programs `BOOTVEC` and starts CPU execution (`CPUCTL = STARTCPU`), then polls for halt or
    /// returns immediately if `wait_halt == false`.
    pub fn start(
        self,
        mmio: &mut impl MmioAccess,
        bootvec: u32,
        wait_halt: bool,
        max_polls: u32,
    ) -> Result<u32, NvStatus> {
        mmio.write32(self.base + FALCON_BOOTVEC, bootvec);
        mmio.write32(self.base + FALCON_DMACTL, 0);
        mmio.write32(self.base + FALCON_CPUCTL, CPUCTL_STARTCPU);
        if !wait_halt {
            return Ok(mmio.read32(self.base + FALCON_MAILBOX0));
        }
        for _ in 0..max_polls.max(1) {
            let ctl = mmio.read32(self.base + FALCON_CPUCTL);
            if (ctl & CPUCTL_HALTED) != 0 {
                return Ok(mmio.read32(self.base + FALCON_MAILBOX0));
            }
        }
        Err(NvStatus::TIMEOUT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;

    struct FakeFalcon {
        base: u32,
        mailbox0: u32,
        cpu_ctl: u32,
        cpu_reads: Cell<u32>,
        writes: [(u32, u32); 8],
        n_writes: usize,
    }

    impl FakeFalcon {
        fn new(base: u32, mailbox0: u32, cpu_ctl: u32) -> Self {
            Self {
                base,
                mailbox0,
                cpu_ctl,
                cpu_reads: Cell::new(0),
                writes: [(0, 0); 8],
                n_writes: 0,
            }
        }

        fn writes(&self) -> &[(u32, u32)] {
            &self.writes[..self.n_writes]
        }
    }

    impl MmioAccess for FakeFalcon {
        fn read32(&self, offset: u32) -> u32 {
            if offset == self.base + FALCON_CPUCTL {
                self.cpu_reads.set(self.cpu_reads.get() + 1);
                self.cpu_ctl
            } else if offset == self.base + FALCON_MAILBOX0 {
                self.mailbox0
            } else {
                0
            }
        }

        fn write32(&mut self, offset: u32, value: u32) {
            if let Some(slot) = self.writes.get_mut(self.n_writes) {
                *slot = (offset, value);
                self.n_writes += 1;
            }
        }
    }

    #[test]
    fn reset_writes_reset_pulse_then_clears_interrupts() {
        for unit in [
            FalconUnit::SEC2,
            FalconUnit::PMU,
            FalconUnit::FECS,
            FalconUnit::GPCCS,
        ] {
            let mut io = FakeFalcon::new(unit.base, 0, 0);
            assert_eq!(unit.reset(&mut io), Ok(()));
            assert_eq!(
                io.writes(),
                &[
                    (unit.base + FALCON_ENGINE_RESET, 1),
                    (unit.base + FALCON_ENGINE_RESET, 0),
                    (unit.base + FALCON_IRQSCLR, 0xffff_ffff),
                ]
            );
        }
    }

    #[test]
    fn bind_instance_shifts_phys_and_sets_context_ack() {
        let unit = FalconUnit::GPCCS;
        let mut io = FakeFalcon::new(unit.base, 0, 0);
        let phys = 0x0000_0001_2345_6789u64;
        assert_eq!(unit.bind_instance(&mut io, phys), Ok(()));
        assert_eq!(
            io.writes(),
            &[
                (
                    unit.base + FALCON_INSTANCE,
                    ((phys >> 12) as u32) | (1 << 30)
                ),
                (unit.base + FALCON_CTXACK, 1),
            ]
        );

        let mut io = FakeFalcon::new(unit.base, 0, 0);
        assert_eq!(unit.bind_instance(&mut io, 0x0), Ok(()));
        assert_eq!(io.writes()[0], (unit.base + FALCON_INSTANCE, 1 << 30));

        let unit_high = FalconUnit {
            name: "X",
            base: 0xffff_f000,
        };
        let mut io_high = FakeFalcon::new(unit_high.base, 0, 0);
        assert_eq!(
            unit_high.bind_instance(&mut io_high, 0xffff_ffff_ffff_f000),
            Ok(())
        );
        assert_eq!(
            io_high.writes()[0],
            (unit_high.base + FALCON_INSTANCE, 0xffff_ffffu32 | (1 << 30))
        );
    }

    #[test]
    fn start_without_halt_wait_programs_and_returns_mailbox_immediately() {
        let unit = FalconUnit::PMU;
        let mut io = FakeFalcon::new(unit.base, 0x1234_5678, 0);
        assert_eq!(unit.start(&mut io, 0x400, false, 1), Ok(0x1234_5678));
        assert_eq!(
            io.writes(),
            &[
                (unit.base + FALCON_BOOTVEC, 0x400),
                (unit.base + FALCON_DMACTL, 0),
                (unit.base + FALCON_CPUCTL, CPUCTL_STARTCPU),
            ]
        );
        assert_eq!(io.cpu_reads.get(), 0);
    }

    #[test]
    fn start_with_halt_wait_polls_bounded_and_returns_mailbox_on_halt() {
        let unit = FalconUnit::SEC2;
        let mut io = FakeFalcon::new(unit.base, 0x55aa, CPUCTL_HALTED);
        assert_eq!(unit.start(&mut io, 0, true, 16), Ok(0x55aa));
        assert_eq!(io.cpu_reads.get(), 1);

        let mut stuck = FakeFalcon::new(unit.base, 0x55aa, 0);
        assert_eq!(unit.start(&mut stuck, 0, true, 5), Err(NvStatus::TIMEOUT));
        assert_eq!(stuck.cpu_reads.get(), 5);

        let mut zero_polls = FakeFalcon::new(unit.base, 0x55aa, 0);
        assert_eq!(
            unit.start(&mut zero_polls, 0, true, 0),
            Err(NvStatus::TIMEOUT)
        );
        assert_eq!(zero_polls.cpu_reads.get(), 1);
    }
}
