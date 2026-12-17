//! DisplayPort AUX Channel & DPCD Link Training (`OBJDPAUX`).
//!
//! Ported from `nvdriver/src/nvidia/src/gpu/dp_aux.rs` (`#![no_std]`, `#![forbid(unsafe_code)]`).

use crate::gpu::MmioAccess;
use nv_win_abi::NvStatus;

pub const NV_PMGR_DP_AUX_BASE: u32 = 0x0000_e400;
pub const NV_PMGR_DP_AUX_STRIDE: u32 = 0x80;
pub const DP_AUX_DATA_OUT_0: u32 = 0x00;
pub const DP_AUX_DATA_IN_0: u32 = 0x10;
pub const DP_AUX_ADDR: u32 = 0x20;
pub const DP_AUX_CTRL: u32 = 0x24;
pub const DP_AUX_STAT: u32 = 0x28;

pub const DP_AUX_CTRL_CMD_AUXRD: u32 = 9 << 12;
pub const DP_AUX_CTRL_CMD_AUXWR: u32 = 8 << 12;
pub const DP_AUX_CTRL_TRANSACTREQ: u32 = 1 << 31;
pub const DP_AUX_STAT_REPLY_ACK: u32 = 0x0;
pub const DP_AUX_STAT_REPLY_MASK: u32 = 0xf;
pub const DP_AUX_STAT_TIMEOUT: u32 = 1 << 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DpcdCaps {
    pub dpcd_rev: u8,
    pub max_link_rate_270mhz: u8,
    pub max_lane_count: u8,
    pub enhanced_framing: bool,
}

impl DpcdCaps {
    pub const fn parse(raw: &[u8; 4]) -> Self {
        Self {
            dpcd_rev: raw[0],
            max_link_rate_270mhz: raw[1],
            max_lane_count: raw[2] & 0x1f,
            enhanced_framing: (raw[2] & 0x80) != 0,
        }
    }
}

fn dp_aux_wait_complete(io: &impl MmioAccess, base: u32) -> Result<(), NvStatus> {
    for _ in 0..256 {
        let ctrl = io.read32(base + DP_AUX_CTRL);
        if ctrl == u32::MAX {
            return Err(NvStatus::INSUFFICIENT_RESOURCES);
        }
        if (ctrl & DP_AUX_CTRL_TRANSACTREQ) == 0 {
            let stat = io.read32(base + DP_AUX_STAT);
            if (stat & DP_AUX_STAT_TIMEOUT) != 0 {
                return Err(NvStatus::TIMEOUT);
            }
            if (stat & DP_AUX_STAT_REPLY_MASK) != DP_AUX_STAT_REPLY_ACK {
                return Err(NvStatus::INVALID_DATA);
            }
            return Ok(());
        }
    }
    Err(NvStatus::TIMEOUT)
}

pub fn dp_aux_read(
    io: &mut impl MmioAccess,
    port: u8,
    dpcd_addr: u32,
    out: &mut [u8],
) -> Result<usize, NvStatus> {
    if port >= 4 || out.is_empty() || out.len() > 16 || dpcd_addr >= (1 << 20) {
        return Err(NvStatus::INVALID_ARGUMENT);
    }
    let base = NV_PMGR_DP_AUX_BASE + u32::from(port) * NV_PMGR_DP_AUX_STRIDE;
    io.write32(base + DP_AUX_ADDR, dpcd_addr);
    let ctrl = DP_AUX_CTRL_TRANSACTREQ | DP_AUX_CTRL_CMD_AUXRD | ((out.len() as u32 - 1) << 16);
    io.write32(base + DP_AUX_CTRL, ctrl);
    dp_aux_wait_complete(io, base)?;
    for (idx, chunk) in out.chunks_mut(4).enumerate() {
        let w = io.read32(base + DP_AUX_DATA_IN_0 + (idx as u32) * 4);
        let b = w.to_le_bytes();
        for (dst, src) in chunk.iter_mut().zip(b.iter()) {
            *dst = *src;
        }
    }
    Ok(out.len())
}

pub fn dp_aux_write(
    io: &mut impl MmioAccess,
    port: u8,
    dpcd_addr: u32,
    data: &[u8],
) -> Result<usize, NvStatus> {
    if port >= 4 || data.is_empty() || data.len() > 16 || dpcd_addr >= (1 << 20) {
        return Err(NvStatus::INVALID_ARGUMENT);
    }
    let base = NV_PMGR_DP_AUX_BASE + u32::from(port) * NV_PMGR_DP_AUX_STRIDE;
    for (idx, chunk) in data.chunks(4).enumerate() {
        let mut word = [0u8; 4];
        for (dst, src) in word.iter_mut().zip(chunk.iter()) {
            *dst = *src;
        }
        io.write32(
            base + DP_AUX_DATA_OUT_0 + (idx as u32) * 4,
            u32::from_le_bytes(word),
        );
    }
    io.write32(base + DP_AUX_ADDR, dpcd_addr);
    let ctrl = DP_AUX_CTRL_TRANSACTREQ | DP_AUX_CTRL_CMD_AUXWR | ((data.len() as u32 - 1) << 16);
    io.write32(base + DP_AUX_CTRL, ctrl);
    dp_aux_wait_complete(io, base)?;
    Ok(data.len())
}

pub fn is_link_trained(lane_count: u8, lane0_1: u8, lane2_3: u8, align_status: u8) -> bool {
    if (align_status & 0x01) == 0 {
        return false;
    }
    let mask = 0x07u8;
    match lane_count {
        1 => (lane0_1 & mask) == mask,
        2 => (lane0_1 & mask) == mask && ((lane0_1 >> 4) & mask) == mask,
        4 => {
            (lane0_1 & mask) == mask
                && ((lane0_1 >> 4) & mask) == mask
                && (lane2_3 & mask) == mask
                && ((lane2_3 >> 4) & mask) == mask
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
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
}
