//! Focused behavioral tests for the Pre-GSP GR engine (`[A]`/`[V]` offline).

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
