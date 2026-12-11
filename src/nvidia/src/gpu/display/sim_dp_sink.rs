//! Scripted DisplayPort sink + AUX transport model (pure, heap-free).
//!
//! A deterministic DPCD register file with scripted link-training
//! behaviour, driven through the `rm_display_ctrl::DpAuxchCtrl` wire
//! format: the caller encodes a request, `aux_transact` executes it against
//! the sink, and the caller decodes the 48-byte reply. Pi-2's
//! `first_modeset_model` drives this sink the same way.
//!
//! Stable API: `SimDpSink::new(profile)`,
//! `aux_transact(&mut self, req: &[u8], resp: &mut [u8]) -> Result<usize, AuxError>`,
//! and the `SinkProfile` enum below.
//!
//! Provenance (clean-room; open sources + public specs only):
//! - AUX request/reply/size semantics and reply codes: open header
//!   `ctrl0073dp.h:41-193` (same source as `rm_display_ctrl`).
//! - DPCD register numbers: VESA DP public names + nouveau `dp.h` cites
//!   already established in `dp_link_model` (`0x000/0x001` caps,
//!   `0x100`/`0x101` link config, `0x102` training pattern,
//!   `0x103-0x106` lane set, `0x202-0x205` lane/link status,
//!   `0x206/0x207` adjust request, `0x200` sink count, `0x600` power).
//! - Lane-status nibble packing (CR bit 0, EQ bit 1, lock bit 2) and
//!   lane-set byte packing (VS bits 1:0, MAX_SW bit 2, PE bits 4:3,
//!   MAX_PE bit 5) follow the public VESA DP link-training description.
//! - I2C-over-AUX packing used here (slave in `addr`, offset in
//!   `data[0]`) is a documented convention, UNVERIFIED against RM.
//! - The eDP panel power discipline mirrors `nouveau_dp.c:217-294`
//!   (probe-once, AUX alive in standby).
//!
//! Evidence: every row `[A]` static analysis only. No VM/HW execution.

use super::dp_link_model::LinkRate;
use nv_win_abi::rm_display_ctrl::DpAuxchCtrl;

/// Scripted sink behaviour. Every variant is deterministic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SinkProfile {
    /// Advertises HBR3 x4; CR/EQ complete on scripted reads. First try wins.
    CleanHbr3x4,
    /// Advertises HBR3 x4 but the link is marginal: clock recovery only
    /// completes at HBR2 or below (max-VS asserted above that).
    MarginalCable,
    /// Clock recovery never completes (max-VS asserted).
    CrStuck,
    /// Clock recovery completes; channel EQ never completes.
    EqStuck,
    /// Otherwise clean, but every Nth AUX transaction gets the injected
    /// reply instead of ACK. A period of 0 disables that injection.
    FlakyAux {
        defer_every: u32,
        nack_every: u32,
        timeout_every: u32,
    },
    /// Behaves clean until `reads` AUX reads have been served, then the
    /// link drops (status clears, link-updated flag set).
    LinkLossAfterReads(u32),
}

/// AUX transport failure (NOT an RM status; the KMD maps them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuxError {
    Defer,
    Nack,
    Timeout,
    BadRequest,
    Truncated,
}

/// DPCD link-config register addresses served here.
pub const DPCD_ADDR_LINK_BW_SET: u32 = 0x100;
pub const DPCD_ADDR_LANE_COUNT_SET: u32 = 0x101;
pub const DPCD_ADDR_TRAINING_PATTERN_SET: u32 = 0x102;
/// I2C slaves served here.
pub const I2C_ADDR_EDDC_SEGMENT: u8 = 0x30;
pub const I2C_ADDR_EDID: u8 = 0x50;

/// Canned EDID: 128-byte base + 128-byte CTA extension, checksummed in
/// `new()`. Parseable by `edid::parse_base_block` (property-tested).
pub const SIM_EDID_BLOCKS: usize = 2;
pub const SIM_EDID_LEN: usize = 256;

/// Scripted DP sink with a DPCD register file.
pub struct SimDpSink {
    profile: SinkProfile,
    // DPCD caps block (0x000-0x00E region, served fields only).
    dpcd_rev: u8,
    max_link_rate: u8,
    max_lane_count: u8,
    // Link config (0x100/0x101) and training state (0x102-0x107).
    link_bw_set: u8,
    lane_count_set: u8,
    training_pattern: u8,
    lane_vs: [u8; 4],
    lane_pe: [u8; 4],
    // Power (0x600): true = D0.
    powered: bool,
    // Status script state.
    cr_reads: u32,
    eq_reads: u32,
    cr_done: bool,
    eq_done: bool,
    link_updated: bool,
    // Counters for flaky/link-loss scripting.
    aux_reads: u32,
    aux_ops: u32,
    dropped: bool,
    // Latched trained link (None until CR+EQ pass at a config).
    trained_rate: Option<LinkRate>,
    trained_lanes: u8,
    // EDID + E-DDC segment.
    edid: [u8; SIM_EDID_LEN],
    segment: u8,
}

impl SimDpSink {
    pub fn new(profile: SinkProfile) -> Self {
        let mut s = Self {
            profile,
            dpcd_rev: 0x12,
            max_link_rate: 0x1e,
            max_lane_count: 0x04,
            link_bw_set: 0x06,
            lane_count_set: 0x01,
            training_pattern: 0,
            lane_vs: [0; 4],
            lane_pe: [0; 4],
            powered: true,
            cr_reads: 0,
            eq_reads: 0,
            cr_done: false,
            eq_done: false,
            link_updated: false,
            aux_reads: 0,
            aux_ops: 0,
            dropped: false,
            trained_rate: None,
            trained_lanes: 0,
            edid: [0u8; SIM_EDID_LEN],
            segment: 0,
        };
        s.build_edid();
        s
    }

    /// Latched trained link, if any.
    pub fn trained_link(&self) -> Option<(LinkRate, u8)> {
        self.trained_rate.map(|r| (r, self.trained_lanes))
    }

    /// AUX reads served so far (drives link-loss scripting + tests).
    pub fn aux_read_count(&self) -> u32 {
        self.aux_reads
    }

    fn build_edid(&mut self) {
        // Base block: header magic, manuf/product, version 1.4, digital.
        const MAGIC: [u8; 8] = [0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00];
        let mut i = 0;
        while i < 8 {
            match (self.edid.get_mut(i), MAGIC.get(i)) {
                (Some(slot), Some(&m)) => *slot = m,
                _ => break,
            }
            i += 1;
        }
        let put = |s: &mut Self, off: usize, v: u8| {
            if let Some(slot) = s.edid.get_mut(off) {
                *slot = v;
            }
        };
        put(self, 8, 0x04);
        put(self, 9, 0x43);
        put(self, 10, 0x01);
        put(self, 11, 0x00);
        put(self, 16, 1);
        put(self, 17, 30);
        put(self, 18, 1);
        put(self, 19, 4);
        put(self, 20, 0xa5);
        put(self, 35, 0x21);
        put(self, 126, 1);
        // CTA extension tag block.
        put(self, 128, 0x02);
        put(self, 129, 3);
        put(self, 130, 4);
        // Checksum both blocks.
        let mut b = 0;
        while b < SIM_EDID_BLOCKS {
            let mut sum: u32 = 0;
            let mut k = 0;
            while k < 127 {
                if let Some(&v) = self.edid.get(b * 128 + k) {
                    sum = sum.wrapping_add(v as u32);
                }
                k += 1;
            }
            let fix = (256 - (sum & 0xff)) as u8;
            if let Some(slot) = self.edid.get_mut(b * 128 + 127) {
                *slot = fix;
            }
            b += 1;
        }
    }

    fn rate_of(&self) -> Option<LinkRate> {
        match self.link_bw_set {
            0x06 => Some(LinkRate::Rbr),
            0x0a => Some(LinkRate::Hbr),
            0x14 => Some(LinkRate::Hbr2),
            0x1e => Some(LinkRate::Hbr3),
            _ => None,
        }
    }

    fn active_lanes(&self) -> u8 {
        match self.lane_count_set {
            1 => 1,
            2 => 2,
            4 => 4,
            _ => 0,
        }
    }

    /// Scripted CR progress on a lane-status read.
    fn poll_cr(&mut self) {
        if self.dropped || !self.powered {
            self.cr_done = false;
            return;
        }
        self.cr_reads = self.cr_reads.saturating_add(1);
        let rate_ok = match self.profile {
            SinkProfile::MarginalCable => self.rate_of() != Some(LinkRate::Hbr3),
            _ => true,
        };
        let vs_ok = self.lane_vs.iter().all(|&v| v >= 1);
        let stuck = matches!(self.profile, SinkProfile::CrStuck);
        self.cr_done = !stuck && rate_ok && vs_ok && self.cr_reads >= 2;
    }

    /// Scripted EQ progress on a lane-status read.
    fn poll_eq(&mut self) {
        if self.dropped || !self.powered {
            self.eq_done = false;
            return;
        }
        self.eq_reads = self.eq_reads.saturating_add(1);
        let tps_ok = self.training_pattern == 2 || self.training_pattern == 3;
        let vs_ok = self.lane_vs.iter().all(|&v| v >= 1);
        let stuck = matches!(self.profile, SinkProfile::EqStuck);
        self.eq_done = !stuck && self.cr_done && tps_ok && vs_ok && self.eq_reads >= 2;
        if self.eq_done {
            if let Some(r) = self.rate_of() {
                self.trained_rate = Some(r);
                self.trained_lanes = self.active_lanes();
            }
        }
    }

    fn max_vs(&self) -> bool {
        // Sink asserts max-VS once the source has pushed swing to the top
        // without completing CR (or immediately for stuck profiles).
        match self.profile {
            SinkProfile::CrStuck => self.cr_reads >= 3,
            SinkProfile::MarginalCable => {
                self.rate_of() == Some(LinkRate::Hbr3) && self.cr_reads >= 2
            }
            _ => self.lane_vs.iter().all(|&v| v >= 3) && !self.cr_done,
        }
    }

    fn status_nibble(&self, lane: usize) -> u8 {
        let on = match lane {
            0..=3 => lane < self.active_lanes() as usize,
            _ => false,
        };
        if !on || !self.powered || self.dropped {
            return 0;
        }
        let mut n = 0u8;
        if self.cr_done {
            n |= 0x01;
        }
        if self.eq_done {
            n |= 0x02 | 0x04;
        }
        n
    }

    fn adjust_nibble(&self, lane: usize) -> u8 {
        let vs = match self.lane_vs.get(lane) {
            Some(&v) => v & 0x03,
            None => 0,
        };
        let pe = match self.lane_pe.get(lane) {
            Some(&v) => v & 0x03,
            None => 0,
        };
        let mut n = vs | (pe << 2);
        if self.max_vs() {
            n |= 0x04;
        }
        // PE max flag mirrors VS max for the scripted profiles.
        if self.lane_pe.iter().all(|&v| v >= 3) {
            n |= 0x20;
        }
        let _ = pe;
        n
    }

    fn maybe_inject(&mut self) -> Option<AuxError> {
        match self.profile {
            SinkProfile::FlakyAux {
                defer_every,
                nack_every,
                timeout_every,
            } => {
                let n = self.aux_ops;
                if timeout_every != 0 && n % timeout_every == timeout_every - 1 {
                    return Some(AuxError::Timeout);
                }
                if nack_every != 0 && n % nack_every == nack_every - 1 {
                    return Some(AuxError::Nack);
                }
                if defer_every != 0 && n % defer_every == defer_every - 1 {
                    return Some(AuxError::Defer);
                }
                None
            }
            _ => None,
        }
    }

    fn maybe_drop_link(&mut self) {
        if let SinkProfile::LinkLossAfterReads(n) = self.profile {
            if !self.dropped && self.aux_reads >= n {
                self.dropped = true;
                self.cr_done = false;
                self.eq_done = false;
                self.trained_rate = None;
                self.trained_lanes = 0;
                self.link_updated = true;
            }
        }
    }

    fn read_dpcd(&mut self, addr: u32) -> u8 {
        match addr {
            0x000 => self.dpcd_rev,
            0x001 => self.max_link_rate,
            0x002 => self.max_lane_count,
            0x003 => 0x01,
            0x00e => 0x01,
            0x100 => self.link_bw_set,
            0x101 => self.lane_count_set,
            0x102 => self.training_pattern,
            a @ 0x103..=0x106 => {
                let lane = (a - 0x103) as usize;
                let vs = self.lane_vs.get(lane).copied().unwrap_or(0) & 0x03;
                let pe = self.lane_pe.get(lane).copied().unwrap_or(0) & 0x03;
                let mut b = vs | (pe << 2);
                if vs >= 3 {
                    b |= 0x04;
                }
                if pe >= 3 {
                    b |= 0x20;
                }
                b
            }
            0x200 => 0x01,
            0x201 => 0x00,
            0x202 => {
                self.poll_cr();
                self.poll_eq();
                let lo = self.status_nibble(0);
                let hi = self.status_nibble(1);
                (hi << 4) | lo
            }
            0x203 => {
                let lo = self.status_nibble(2);
                let hi = self.status_nibble(3);
                (hi << 4) | lo
            }
            0x204 => {
                let mut b = 0u8;
                if self.eq_done {
                    b |= 0x01;
                }
                if self.link_updated {
                    b |= 0x80;
                }
                b
            }
            0x205 => {
                if self.dropped || !self.powered {
                    0x00
                } else {
                    0x01
                }
            }
            0x206 => {
                let lo = self.adjust_nibble(0);
                let hi = self.adjust_nibble(1);
                (hi << 4) | lo
            }
            0x207 => {
                let lo = self.adjust_nibble(2);
                let hi = self.adjust_nibble(3);
                (hi << 4) | lo
            }
            0x600 if self.powered => 0x01,
            0x600 => 0x00,
            _ => 0x00,
        }
    }

    fn write_dpcd(&mut self, addr: u32, value: u8) {
        match addr {
            0x100 => {
                self.link_bw_set = value;
                self.trained_rate = None;
                self.trained_lanes = 0;
            }
            0x101 => {
                self.lane_count_set = value & 0x1f;
                self.trained_rate = None;
                self.trained_lanes = 0;
            }
            0x102 => {
                // Re-entering TPS1 restarts clock recovery; advancing to
                // TPS2/3 keeps latched CR and restarts only EQ (real links
                // do not lose CR lock on pattern advance); TPS0 idles the
                // link and drops any trained state.
                self.training_pattern = value & 0x03;
                if self.training_pattern == 0 {
                    self.cr_reads = 0;
                    self.eq_reads = 0;
                    self.cr_done = false;
                    self.eq_done = false;
                    self.trained_rate = None;
                    self.trained_lanes = 0;
                } else if self.training_pattern == 1 {
                    self.cr_reads = 0;
                    self.eq_reads = 0;
                    self.cr_done = false;
                    self.eq_done = false;
                    self.link_updated = false;
                } else {
                    self.eq_reads = 0;
                    self.eq_done = false;
                }
            }
            a @ 0x103..=0x106 => {
                let lane = (a - 0x103) as usize;
                let vs = value & 0x03;
                let pe = (value >> 2) & 0x03;
                if let Some(slot) = self.lane_vs.get_mut(lane) {
                    *slot = vs;
                }
                if let Some(slot) = self.lane_pe.get_mut(lane) {
                    *slot = pe;
                }
            }
            0x600 => {
                self.powered = value == 0x01;
                if !self.powered {
                    self.cr_done = false;
                    self.eq_done = false;
                    self.trained_rate = None;
                    self.trained_lanes = 0;
                }
            }
            _ => {}
        }
    }

    fn read_edid(&self, segment: u8, offset: u8) -> u8 {
        let addr = segment as usize * 256 + offset as usize;
        self.edid.get(addr).copied().unwrap_or(0)
    }

    /// Execute one AUX transaction described by an encoded `DpAuxchCtrl`
    /// request (`req`, 48 bytes) and write the encoded reply into `resp`.
    /// Returns the reply bytes written. I2C framing convention (slave in
    /// `addr`, offset in `data[0]`): UNVERIFIED vs exact RM packing —
    /// consistent within this model and its KMD callers.
    pub fn aux_transact(&mut self, req: &[u8], resp: &mut [u8]) -> Result<usize, AuxError> {
        use nv_win_abi::Wire;
        if req.len() < DpAuxchCtrl::SIZE {
            return Err(AuxError::BadRequest);
        }
        if resp.len() < DpAuxchCtrl::SIZE {
            return Err(AuxError::Truncated);
        }
        let mut rq = match DpAuxchCtrl::decode(&req[..DpAuxchCtrl::SIZE]) {
            Ok(r) => r,
            Err(_) => return Err(AuxError::BadRequest),
        };
        self.aux_ops = self.aux_ops.saturating_add(1);
        if let Some(e) = self.maybe_inject() {
            return Err(e);
        }
        let type_aux = (rq.cmd & 0x08) != 0;
        if type_aux {
            self.aux_aux(&mut rq)?;
        } else {
            self.aux_i2c(&mut rq)?;
        }
        match rq.encode(&mut resp[..DpAuxchCtrl::SIZE]) {
            Ok(()) => Ok(DpAuxchCtrl::SIZE),
            Err(_) => Err(AuxError::Truncated),
        }
    }

    fn aux_aux(&mut self, rq: &mut DpAuxchCtrl) -> Result<(), AuxError> {
        use nv_win_abi::rm_display_ctrl::{
            NV0073_CTRL_DP_AUXCH_CMD_REQ_READ, NV0073_CTRL_DP_AUXCH_REPLY_ACK,
            NV0073_CTRL_DP_AUXCH_REPLY_INVALID_ARGUMENT,
        };
        let is_read = (rq.cmd & 0x03) == NV0073_CTRL_DP_AUXCH_CMD_REQ_READ;
        let addr = rq.addr & 0x1_fffff;
        let want = rq.size.saturating_add(1) as usize;
        if want > 16 {
            rq.reply = NV0073_CTRL_DP_AUXCH_REPLY_INVALID_ARGUMENT;
            rq.size = 0;
            return Ok(());
        }
        if is_read {
            let mut i = 0;
            while i < want {
                let v = self.read_dpcd(addr.saturating_add(i as u32));
                if i == 0 {
                    self.aux_reads = self.aux_reads.saturating_add(1);
                }
                match rq.data.get_mut(i) {
                    Some(slot) => *slot = v,
                    None => {
                        rq.reply = NV0073_CTRL_DP_AUXCH_REPLY_INVALID_ARGUMENT;
                        rq.size = i as u32;
                        return Ok(());
                    }
                }
                i += 1;
            }
            self.maybe_drop_link();
            rq.size = want as u32;
            rq.reply = NV0073_CTRL_DP_AUXCH_REPLY_ACK;
        } else {
            let mut i = 0;
            while i < want {
                match rq.data.get(i) {
                    Some(&v) => self.write_dpcd(addr.saturating_add(i as u32), v),
                    None => {
                        rq.reply = NV0073_CTRL_DP_AUXCH_REPLY_INVALID_ARGUMENT;
                        rq.size = i as u32;
                        return Ok(());
                    }
                }
                i += 1;
            }
            rq.size = want as u32;
            rq.reply = NV0073_CTRL_DP_AUXCH_REPLY_ACK;
        }
        Ok(())
    }

    fn aux_i2c(&mut self, rq: &mut DpAuxchCtrl) -> Result<(), AuxError> {
        use nv_win_abi::rm_display_ctrl::{
            NV0073_CTRL_DP_AUXCH_CMD_REQ_READ, NV0073_CTRL_DP_AUXCH_REPLY_ACK,
            NV0073_CTRL_DP_AUXCH_REPLY_I2C_NACK, NV0073_CTRL_DP_AUXCH_REPLY_INVALID_ARGUMENT,
        };
        let slave = (rq.addr & 0xff) as u8;
        let is_read = (rq.cmd & 0x03) == NV0073_CTRL_DP_AUXCH_CMD_REQ_READ;
        let want = rq.size.saturating_add(1) as usize;
        if want > 16 {
            rq.reply = NV0073_CTRL_DP_AUXCH_REPLY_INVALID_ARGUMENT;
            rq.size = 0;
            return Ok(());
        }
        if slave == I2C_ADDR_EDDC_SEGMENT {
            if is_read {
                rq.reply = NV0073_CTRL_DP_AUXCH_REPLY_I2C_NACK;
                rq.size = 0;
                return Ok(());
            }
            match rq.data.first() {
                Some(&seg) => self.segment = seg,
                None => {
                    rq.reply = NV0073_CTRL_DP_AUXCH_REPLY_I2C_NACK;
                    rq.size = 0;
                    return Ok(());
                }
            }
            rq.size = 1;
            rq.reply = NV0073_CTRL_DP_AUXCH_REPLY_ACK;
            return Ok(());
        }
        if slave != I2C_ADDR_EDID {
            rq.reply = NV0073_CTRL_DP_AUXCH_REPLY_I2C_NACK;
            rq.size = 0;
            return Ok(());
        }
        if !is_read {
            rq.reply = NV0073_CTRL_DP_AUXCH_REPLY_I2C_NACK;
            rq.size = 0;
            return Ok(());
        }
        let offset = rq.data.first().copied().unwrap_or(0);
        let mut i = 0;
        while i < want {
            let v = self.read_edid(self.segment, offset.saturating_add(i as u8));
            if i == 0 {
                self.aux_reads = self.aux_reads.saturating_add(1);
            }
            // I2C read payload overwrites data[0..len] (UNVERIFIED
            // packing; the KMD knows the offset it requested).
            match rq.data.get_mut(i) {
                Some(slot) => *slot = v,
                None => {
                    rq.reply = NV0073_CTRL_DP_AUXCH_REPLY_I2C_NACK;
                    rq.size = i as u32;
                    return Ok(());
                }
            }
            i += 1;
        }
        self.maybe_drop_link();
        rq.size = want as u32;
        rq.reply = NV0073_CTRL_DP_AUXCH_REPLY_ACK;
        Ok(())
    }
}
