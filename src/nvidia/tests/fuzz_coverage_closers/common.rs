use nv_win_abi::umd_submit::{UmdAllocHandle, UmdCapsBlob, UmdPatchEntry, UmdSubmitDesc};
use nv_win_abi::{NvStatus, Wire};
use nv_win_core::gpu::chip_arch::ArchFamily;
use nv_win_core::gpu::display::dp_link_model::{available_mbps, LinkRate};
use nv_win_core::gpu::gmmu_ga10x::EntryWrite;
use nv_win_core::gpu::MmioAccess;

/// Tiny deterministic xorshift64 PRNG (fixed seeds; no external crates).
struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn byte(&mut self) -> u8 {
        (self.next_u64() >> 32) as u8
    }
    fn buffer(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.byte()).collect()
    }
    fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound.max(1) as u64) as usize
    }
    fn u32v(&mut self) -> u32 {
        self.next_u64() as u32
    }
    fn boolean(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
    fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len())]
    }
}

/// Sparse fake MMIO: `forced` reads win (poll registers that must not
/// latch a written command), then last write, then `regs`, then default.
#[derive(Default)]
struct FakeMmio {
    regs: Vec<(u32, u32)>,
    forced: Vec<(u32, u32)>,
    writes: Vec<(u32, u32)>,
    default: u32,
}

impl FakeMmio {
    fn new() -> Self {
        Self::default()
    }
    fn with_reg(mut self, off: u32, val: u32) -> Self {
        self.regs.push((off, val));
        self
    }
    fn with_forced(mut self, off: u32, val: u32) -> Self {
        self.forced.push((off, val));
        self
    }
    fn set_reg(&mut self, off: u32, val: u32) {
        self.regs.push((off, val));
    }
    fn wrote(&self, off: u32) -> Option<u32> {
        self.writes
            .iter()
            .rev()
            .find(|(o, _)| *o == off)
            .map(|(_, v)| *v)
    }
}

impl MmioAccess for FakeMmio {
    fn read32(&self, offset: u32) -> u32 {
        if let Some((_, v)) = self.forced.iter().rev().find(|(o, _)| *o == offset) {
            return *v;
        }
        if let Some((_, v)) = self.writes.iter().rev().find(|(o, _)| *o == offset) {
            return *v;
        }
        if let Some((_, v)) = self.regs.iter().rev().find(|(o, _)| *o == offset) {
            return *v;
        }
        self.default
    }
    fn write32(&mut self, offset: u32, value: u32) {
        self.writes.push((offset, value));
    }
}

const RATES: [LinkRate; 4] = [LinkRate::Rbr, LinkRate::Hbr, LinkRate::Hbr2, LinkRate::Hbr3];
const FAMILIES: [ArchFamily; 11] = [
    ArchFamily::Maxwell1,
    ArchFamily::Maxwell2,
    ArchFamily::Pascal,
    ArchFamily::Volta,
    ArchFamily::Turing,
    ArchFamily::Ampere,
    ArchFamily::Hopper,
    ArchFamily::Ada,
    ArchFamily::Blackwell1,
    ArchFamily::Blackwell2,
    ArchFamily::Rubin,
];
