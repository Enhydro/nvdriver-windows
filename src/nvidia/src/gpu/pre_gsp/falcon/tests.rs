//! Focused behavioral tests for the Pre-GSP Falcon unit (`[A]`/`[V]` offline).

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
