//! Pre-GSP Graphics (`GR`) FECS/GPCCS LS start and context size discovery
//! (aligned with `nvdriver/src/nvidia/src/gpu/gr_fecs_start.rs`).
#![forbid(unsafe_code)]

use super::falcon::FalconUnit;
use crate::gpu::MmioAccess;
use nv_win_abi::NvStatus;

pub const FECS_CTXSW_CONTROL: u32 = 0x0040_9044;
pub const FECS_METHOD_DATA: u32 = 0x0040_9500;
pub const FECS_METHOD_PUSH: u32 = 0x0040_9504;
pub const FECS_MAILBOX0: u32 = 0x0040_9800;
pub const FECS_MAILBOX6: u32 = 0x0040_9818;
pub const FECS_HOST_INTERRUPT_ENABLE: u32 = 0x0040_9c24;
pub const FECS_HOST_INTERRUPT_VALUE: u32 = 0x000e_0002;
pub const LTC_COUNT_REG: u32 = 0x0012_006c;

pub const METHOD_WATCHDOG: u32 = 0x21;
pub const WATCHDOG_DATA: u32 = 0x3fff_ffff;
/// FECS context-buffer size query methods: `[main, zcull, pm, preempt]`.
pub const SIZE_METHODS: [u32; 4] = [0x10, 0x16, 0x25, 0x1a];

/// Discovered Graphics (`GR`) context sizes & LTC topology from FECS/GPCCS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GrContextInfo {
    pub main_ctx_bytes: u32,
    pub zcull_ctx_bytes: u32,
    pub pm_ctx_bytes: u32,
    pub preempt_ctx_bytes: u32,
    pub ltc_count: u32,
    pub fecs_ready: bool,
}

/// Starts LS FECS + GPCCS, arms the FECS watchdog (`method 0x21`), enables host interrupts
/// (`0x409c24 = 0xe0002`), and queries FECS context buffer sizes (`0x10`, `0x16`, `0x25`, `0x1a`).
pub fn start_gr_fecs_and_discover_context(
    mmio: &mut impl MmioAccess,
) -> Result<GrContextInfo, NvStatus> {
    // Clear bit 31 of FECS_CTXSW_CONTROL before starting FECS/GPCCS.
    let ctl = mmio.read32(FECS_CTXSW_CONTROL);
    mmio.write32(FECS_CTXSW_CONTROL, ctl & 0x7fff_ffff);

    let _ = FalconUnit::FECS.start(mmio, 0, false, 1)?;
    let _ = FalconUnit::GPCCS.start(mmio, 0, false, 1)?;

    // Wait for FECS mailbox 0 == 1 (initial boot handshake).
    if mmio.read32(FECS_MAILBOX0) == 0 {
        return Err(NvStatus::TIMEOUT);
    }
    let mb6 = mmio.read32(FECS_MAILBOX6);
    if matches!(mb6, 0x16..=0x18) {
        return Err(NvStatus::NOT_SUPPORTED);
    }

    // Arm FECS watchdog and host interrupt mask.
    mmio.write32(FECS_MAILBOX0, 0);
    mmio.write32(FECS_METHOD_DATA, WATCHDOG_DATA);
    mmio.write32(FECS_METHOD_PUSH, METHOD_WATCHDOG);
    mmio.write32(FECS_HOST_INTERRUPT_ENABLE, FECS_HOST_INTERRUPT_VALUE);

    // Query main / zcull / pm / preempt context sizes.
    let mut sizes = [0u32; 4];
    for (slot, &method) in sizes.iter_mut().zip(SIZE_METHODS.iter()) {
        mmio.write32(FECS_MAILBOX0, 0);
        mmio.write32(FECS_METHOD_DATA, 0);
        mmio.write32(FECS_METHOD_PUSH, method);
        let sz = mmio.read32(FECS_MAILBOX0);
        if sz == 0 {
            return Err(NvStatus::TIMEOUT);
        }
        *slot = sz;
    }

    let ltc_count = (mmio.read32(LTC_COUNT_REG) & 0x1f).max(1);
    Ok(GrContextInfo {
        main_ctx_bytes: sizes[0],
        zcull_ctx_bytes: sizes[1],
        pm_ctx_bytes: sizes[2],
        preempt_ctx_bytes: sizes[3],
        ltc_count,
        fecs_ready: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeGr {
        mailbox0: u32,
        mailbox6: u32,
        ctxsw: u32,
        ltc: u32,
        zero_method: Option<u32>,
        writes: [(u32, u32); 32],
        n: usize,
    }

    impl FakeGr {
        fn new(ltc: u32) -> Self {
            Self {
                mailbox0: 1,
                mailbox6: 0,
                ctxsw: 0,
                ltc,
                zero_method: None,
                writes: [(0, 0); 32],
                n: 0,
            }
        }

        fn writes(&self) -> &[(u32, u32)] {
            &self.writes[..self.n]
        }
    }

    impl MmioAccess for FakeGr {
        fn read32(&self, offset: u32) -> u32 {
            match offset {
                FECS_CTXSW_CONTROL => self.ctxsw,
                FECS_MAILBOX0 => self.mailbox0,
                FECS_MAILBOX6 => self.mailbox6,
                LTC_COUNT_REG => self.ltc,
                _ => 0,
            }
        }

        fn write32(&mut self, offset: u32, value: u32) {
            if let Some(slot) = self.writes.get_mut(self.n) {
                *slot = (offset, value);
                self.n += 1;
            }
            match offset {
                FECS_CTXSW_CONTROL => self.ctxsw = value,
                FECS_MAILBOX0 => self.mailbox0 = value,
                FECS_METHOD_PUSH => {
                    self.mailbox0 = if self.zero_method == Some(value) {
                        0
                    } else {
                        match value {
                            0x10 => 0x0018_0000,
                            0x16 => 0x0001_0000,
                            0x25 => 0x0004_0000,
                            0x1a => 0x0008_0000,
                            _ => 1,
                        }
                    };
                }
                _ => {}
            }
        }
    }

    #[test]
    fn start_clears_ctxsw_bit31_and_discovers_context_sizes_and_ltc() {
        let mut io = FakeGr::new(0x20 | 7);
        io.ctxsw = 0x8000_0001;
        let info = start_gr_fecs_and_discover_context(&mut io).unwrap();
        assert_eq!(info.main_ctx_bytes, 0x0018_0000);
        assert_eq!(info.zcull_ctx_bytes, 0x0001_0000);
        assert_eq!(info.pm_ctx_bytes, 0x0004_0000);
        assert_eq!(info.preempt_ctx_bytes, 0x0008_0000);
        assert_eq!(info.ltc_count, 7);
        assert!(info.fecs_ready);

        assert_eq!(io.writes()[0], (FECS_CTXSW_CONTROL, 0x1));
        assert!(io
            .writes()
            .iter()
            .any(|w| *w == (FECS_METHOD_DATA, WATCHDOG_DATA)));
        assert!(io
            .writes()
            .iter()
            .any(|w| *w == (FECS_METHOD_PUSH, METHOD_WATCHDOG)));
        assert!(io
            .writes()
            .iter()
            .any(|w| *w == (FECS_HOST_INTERRUPT_ENABLE, FECS_HOST_INTERRUPT_VALUE)));
    }

    #[test]
    fn ltc_count_masks_to_five_bits_and_floors_at_one() {
        let mut io = FakeGr::new(0);
        assert_eq!(
            start_gr_fecs_and_discover_context(&mut io)
                .unwrap()
                .ltc_count,
            1
        );
        let mut io = FakeGr::new(0xffff_ffe0);
        assert_eq!(
            start_gr_fecs_and_discover_context(&mut io)
                .unwrap()
                .ltc_count,
            1
        );
        let mut io = FakeGr::new(0xffff_ffff);
        assert_eq!(
            start_gr_fecs_and_discover_context(&mut io)
                .unwrap()
                .ltc_count,
            31
        );
    }

    #[test]
    fn start_fails_on_missing_fecs_handshake_or_unsupported_mailbox6() {
        let mut no_handshake = FakeGr::new(1);
        no_handshake.mailbox0 = 0;
        assert_eq!(
            start_gr_fecs_and_discover_context(&mut no_handshake),
            Err(NvStatus::TIMEOUT)
        );

        for mb6 in [0x16u32, 0x17, 0x18] {
            let mut io = FakeGr::new(1);
            io.mailbox6 = mb6;
            assert_eq!(
                start_gr_fecs_and_discover_context(&mut io),
                Err(NvStatus::NOT_SUPPORTED),
                "mailbox6={mb6:#x}"
            );
        }
        for mb6 in [0x15u32, 0x19] {
            let mut io = FakeGr::new(1);
            io.mailbox6 = mb6;
            assert!(start_gr_fecs_and_discover_context(&mut io).is_ok());
        }
    }

    #[test]
    fn zero_context_size_response_fails_closed() {
        let mut io = FakeGr::new(1);
        io.zero_method = Some(0x16);
        assert_eq!(
            start_gr_fecs_and_discover_context(&mut io),
            Err(NvStatus::TIMEOUT)
        );
        assert!(io.writes().iter().any(|w| *w == (FECS_METHOD_PUSH, 0x16)));
    }
}
