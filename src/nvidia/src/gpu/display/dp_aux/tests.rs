//! Focused behavioral tests for the DP AUX MMIO model (`[A]`/`[V]` offline).

use super::*;
use core::cell::Cell;

struct FakeAux {
    writes: [(u32, u32); 8],
    n_writes: usize,
    read_ctrl: u32,
    read_stat: u32,
    data_in: [u32; 4],
    ctrl_reads: Cell<u32>,
}

impl FakeAux {
    fn new() -> Self {
        Self {
            writes: [(0, 0); 8],
            n_writes: 0,
            read_ctrl: 0,
            read_stat: 0,
            data_in: [0; 4],
            ctrl_reads: Cell::new(0),
        }
    }

    fn writes(&self) -> &[(u32, u32)] {
        &self.writes[..self.n_writes]
    }
}

impl MmioAccess for FakeAux {
    fn read32(&self, offset: u32) -> u32 {
        if offset < NV_PMGR_DP_AUX_BASE {
            return 0;
        }
        let rel = offset - NV_PMGR_DP_AUX_BASE;
        let port = rel / NV_PMGR_DP_AUX_STRIDE;
        if port >= 4 {
            return 0;
        }
        let local = rel % NV_PMGR_DP_AUX_STRIDE;
        match local {
            DP_AUX_CTRL => {
                self.ctrl_reads.set(self.ctrl_reads.get() + 1);
                self.read_ctrl
            }
            DP_AUX_STAT => self.read_stat,
            0x10..=0x1f => {
                let idx = ((local - DP_AUX_DATA_IN_0) / 4) as usize;
                self.data_in.get(idx).copied().unwrap_or(0)
            }
            _ => 0,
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
fn dpcd_caps_parse_masks_lane_count_and_enhanced_framing() {
    let caps = DpcdCaps::parse(&[0x14, 0x1e, 0x84, 0x01]);
    assert_eq!(caps.dpcd_rev, 0x14);
    assert_eq!(caps.max_link_rate_270mhz, 0x1e);
    assert_eq!(caps.max_lane_count, 4);
    assert!(caps.enhanced_framing);

    let caps = DpcdCaps::parse(&[0x11, 0x0a, 0x02, 0x00]);
    assert_eq!(caps.dpcd_rev, 0x11);
    assert_eq!(caps.max_link_rate_270mhz, 0x0a);
    assert_eq!(caps.max_lane_count, 2);
    assert!(!caps.enhanced_framing);
}

#[test]
fn invalid_inputs_fail_closed_without_mmio_writes() {
    let mut io = FakeAux::new();
    let mut out = [0u8; 16];
    assert_eq!(
        dp_aux_read(&mut io, 4, 0, &mut out),
        Err(NvStatus::INVALID_ARGUMENT)
    );
    assert_eq!(
        dp_aux_read(&mut io, 0, 1 << 20, &mut out[..1]),
        Err(NvStatus::INVALID_ARGUMENT)
    );
    assert_eq!(
        dp_aux_read(&mut io, 0, 0, &mut out[..0]),
        Err(NvStatus::INVALID_ARGUMENT)
    );
    assert_eq!(
        dp_aux_write(&mut io, 4, 0, &[1]),
        Err(NvStatus::INVALID_ARGUMENT)
    );
    assert_eq!(
        dp_aux_write(&mut io, 0, 0, &[]),
        Err(NvStatus::INVALID_ARGUMENT)
    );
    assert_eq!(
        dp_aux_write(&mut io, 0, 1 << 20, &[1]),
        Err(NvStatus::INVALID_ARGUMENT)
    );
    assert!(io.writes().is_empty());
}

#[test]
fn read_builds_aux_rd_transaction_and_unpacks_le_data() {
    let mut io = FakeAux::new();
    io.data_in = [0x4433_2211, 0x8877_6655, 0xccbb_aa99, 0xf0e1_d2c3];
    let mut out = [0u8; 13];
    assert_eq!(dp_aux_read(&mut io, 2, 0x1234, &mut out), Ok(13));
    let base = NV_PMGR_DP_AUX_BASE + 2 * NV_PMGR_DP_AUX_STRIDE;
    assert_eq!(
        io.writes(),
        &[
            (base + DP_AUX_ADDR, 0x1234),
            (
                base + DP_AUX_CTRL,
                DP_AUX_CTRL_TRANSACTREQ | DP_AUX_CTRL_CMD_AUXRD | (12 << 16)
            ),
        ]
    );
    let expected: [u8; 13] = [
        0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xc3,
    ];
    assert_eq!(out, expected);
}

#[test]
fn write_packs_le_dwords_then_address_and_transact() {
    let mut io = FakeAux::new();
    let data = [0xab, 0xcd, 0xef, 0x12, 0x34, 0x56];
    assert_eq!(dp_aux_write(&mut io, 1, 0xbad, &data), Ok(6));
    let base = NV_PMGR_DP_AUX_BASE + NV_PMGR_DP_AUX_STRIDE;
    assert_eq!(
        io.writes(),
        &[
            (base + DP_AUX_DATA_OUT_0, 0x12ef_cdab),
            (base + DP_AUX_DATA_OUT_0 + 4, 0x0000_5634),
            (base + DP_AUX_ADDR, 0xbad),
            (
                base + DP_AUX_CTRL,
                DP_AUX_CTRL_TRANSACTREQ | DP_AUX_CTRL_CMD_AUXWR | (5 << 16)
            ),
        ]
    );
}

#[test]
fn wait_complete_reports_bus_drop_nack_timeout_and_poll_cap() {
    let mut out = [0u8; 4];

    let mut bus_drop = FakeAux::new();
    bus_drop.read_ctrl = u32::MAX;
    assert_eq!(
        dp_aux_read(&mut bus_drop, 0, 0, &mut out),
        Err(NvStatus::INSUFFICIENT_RESOURCES)
    );

    let mut timed_out = FakeAux::new();
    timed_out.read_stat = DP_AUX_STAT_TIMEOUT;
    assert_eq!(
        dp_aux_read(&mut timed_out, 0, 0, &mut out),
        Err(NvStatus::TIMEOUT)
    );

    let mut nacked = FakeAux::new();
    nacked.read_stat = 1;
    assert_eq!(
        dp_aux_read(&mut nacked, 0, 0, &mut out),
        Err(NvStatus::INVALID_DATA)
    );

    let mut stuck = FakeAux::new();
    stuck.read_ctrl = DP_AUX_CTRL_TRANSACTREQ;
    assert_eq!(
        dp_aux_read(&mut stuck, 0, 0, &mut out),
        Err(NvStatus::TIMEOUT)
    );
    assert_eq!(stuck.ctrl_reads.get(), 256);
}

#[test]
fn is_link_trained_checks_align_bit_lane_count_and_lane_nibbles() {
    assert!(!is_link_trained(4, 0x77, 0x77, 0x00));
    assert!(!is_link_trained(4, 0x77, 0x77, 0xfe));

    assert!(is_link_trained(1, 0x07, 0x00, 0x01));
    assert!(!is_link_trained(1, 0x06, 0x00, 0x01));
    assert!(is_link_trained(2, 0x77, 0x00, 0x01));
    assert!(!is_link_trained(2, 0x07, 0x00, 0x01));
    assert!(is_link_trained(4, 0x77, 0x77, 0x01));
    assert!(!is_link_trained(4, 0x77, 0x67, 0x01));
    assert!(!is_link_trained(4, 0x76, 0x77, 0x01));

    for lanes in [0u8, 3, 5, 8, 0xff] {
        assert!(!is_link_trained(lanes, 0x77, 0x77, 0x01));
    }
}
