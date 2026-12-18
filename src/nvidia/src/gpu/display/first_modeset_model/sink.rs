use super::config::{AuxFailure, SinkScenario};
use super::trace::push_word;
use crate::gpu::display::dp_link_model;
use crate::gpu::display::dp_link_model::LinkRate;
use crate::gpu::display::dp_train_sequence::TrainConfig;
use crate::gpu::display::edid;

/// In-model scripted DPCD sink. Pure functions of (scenario, config):
/// capability bytes feed `dp_link_model::parse_receiver_caps`, lane
/// status bytes feed `parse_lane_status`, and the link-config readback
/// feeds the `rm_display_ctrl` codec, so the rehearsal exercises the
/// real decoders against the sink instead of trusting booleans.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScriptedSink {
    pub scenario: SinkScenario,
    pub aux_failure: AuxFailure,
    pub max_rate: LinkRate,
    pub max_lanes: u8,
}

impl ScriptedSink {
    pub const fn new(scenario: SinkScenario) -> Self {
        Self {
            scenario,
            aux_failure: AuxFailure::None,
            max_rate: LinkRate::Hbr3,
            max_lanes: 4,
        }
    }

    pub const fn success() -> Self {
        Self::new(SinkScenario::Success)
    }

    pub const fn cr_fail_then_lower_rate() -> Self {
        Self::new(SinkScenario::CrFailThenLowerRate)
    }

    pub const fn eq_fail() -> Self {
        Self::new(SinkScenario::EqFail)
    }

    pub const fn never_trains() -> Self {
        Self::new(SinkScenario::NeverTrains)
    }

    pub const fn lying_link_config() -> Self {
        Self::new(SinkScenario::LyingLinkConfig)
    }

    pub const fn aux_nack() -> Self {
        let mut s = Self::new(SinkScenario::Success);
        s.aux_failure = AuxFailure::NackOnWrite;
        s
    }

    pub const fn aux_timeout() -> Self {
        let mut s = Self::new(SinkScenario::Success);
        s.aux_failure = AuxFailure::TimeoutOnRead;
        s
    }

    /// AUX read outcome at the caps read (timeout sinks never answer).
    pub const fn read_fails(self) -> bool {
        matches!(self.aux_failure, AuxFailure::TimeoutOnRead)
    }

    /// AUX write outcome (NACK sinks reject every write; timeout sinks
    /// also never complete a write).
    pub const fn write_fails(self) -> bool {
        matches!(
            self.aux_failure,
            AuxFailure::NackOnWrite | AuxFailure::TimeoutOnRead
        )
    }

    pub const fn cr_done(self, rate: LinkRate) -> bool {
        match self.scenario {
            SinkScenario::Success | SinkScenario::EqFail | SinkScenario::LyingLinkConfig => true,
            SinkScenario::CrFailThenLowerRate => {
                matches!(rate, LinkRate::Rbr | LinkRate::Hbr)
            }
            SinkScenario::NeverTrains => false,
        }
    }

    pub const fn eq_done(self, rate: LinkRate) -> bool {
        match self.scenario {
            SinkScenario::Success | SinkScenario::LyingLinkConfig => true,
            SinkScenario::CrFailThenLowerRate => {
                matches!(rate, LinkRate::Rbr | LinkRate::Hbr)
            }
            SinkScenario::EqFail | SinkScenario::NeverTrains => false,
        }
    }

    /// Trained-and-aligned iff CR and EQ both completed at this rate.
    pub const fn trained_aligned(self, rate: LinkRate) -> bool {
        self.cr_done(rate) && self.eq_done(rate)
    }

    /// Link-config readback the sink reports after training `cfg`.
    pub const fn link_config_readback(self, cfg: TrainConfig) -> TrainConfig {
        match self.scenario {
            SinkScenario::LyingLinkConfig => TrainConfig {
                rate: match cfg.rate {
                    LinkRate::Hbr3 | LinkRate::Hbr2 => LinkRate::Hbr,
                    LinkRate::Hbr => LinkRate::Hbr2,
                    LinkRate::Rbr => LinkRate::Hbr,
                },
                lanes: cfg.lanes,
                fec: cfg.fec,
            },
            _ => cfg,
        }
    }

    /// Minimal DPCD cap block (through `0x00E`) for `parse_receiver_caps`.
    pub fn caps_dpcd(&self, out: &mut [u8]) -> bool {
        if out.len() < 0x00f {
            return false;
        }
        for slot in out.iter_mut() {
            *slot = 0;
        }
        put_byte(out, dp_link_model::DPCD_REV, 0x14);
        put_byte(
            out,
            dp_link_model::DPCD_MAX_LINK_RATE,
            self.max_rate.dpcd_code(),
        );
        put_byte(
            out,
            dp_link_model::DPCD_MAX_LANE_COUNT,
            (self.max_lanes & 0x1f) | 0x80,
        );
        put_byte(out, dp_link_model::DPCD_AUX_RD_INTERVAL, 1);
        true
    }

    /// Lane-status block (through `0x204`) after training at `rate`.
    /// CR/EQ/lock bits and interlane-align follow the scenario.
    pub fn lane_status_dpcd(&self, rate: LinkRate, lanes: u8, out: &mut [u8]) -> bool {
        if out.len() < dp_link_model::DPCD_LANE_ALIGN_STATUS + 1 {
            return false;
        }
        for slot in out.iter_mut() {
            *slot = 0;
        }
        let cr = self.cr_done(rate);
        let eq = self.eq_done(rate);
        let mut ls02: u8 = 0;
        let mut ls03: u8 = 0;
        let mut lane: u8 = 0;
        while lane < lanes.min(4) {
            let mut nib: u8 = 0;
            if cr {
                nib |= 0x01;
            }
            if eq {
                nib |= 0x02;
            }
            if cr && eq {
                nib |= 0x04;
            }
            if lane < 2 {
                ls02 |= nib << (lane * 4);
            } else {
                ls03 |= nib << ((lane - 2) * 4);
            }
            lane += 1;
        }
        put_byte(out, dp_link_model::DPCD_LANE_STATUS_BASE, ls02);
        put_byte(out, dp_link_model::DPCD_LANE_STATUS_BASE + 1, ls03);
        if cr && eq {
            put_byte(out, dp_link_model::DPCD_LANE_ALIGN_STATUS, 0x01);
        }
        true
    }
}

fn put_byte(out: &mut [u8], off: usize, v: u8) -> bool {
    match out.get_mut(off) {
        Some(b) => {
            *b = v;
            true
        }
        None => false,
    }
}

pub(super) fn put_u32_le(out: &mut [u8], off: usize, v: u32) -> bool {
    push_word(out, off, v) == off.saturating_add(4)
}

/// Canonical panel EDID: digital DP sink, one detailed timing
/// 1920x1080@60 (148.50 MHz, 2200x1125 totals), no extensions.
/// `FirstDpMode::from_edid`-compatible (separate-sync progressive DTD,
/// zero size bytes), checksum valid.
pub fn canonical_panel_edid(out: &mut [u8; 128]) {
    for slot in out.iter_mut() {
        *slot = 0;
    }
    let magic = edid::EDID_HEADER_MAGIC;
    let mut i = 0;
    while i < 8 {
        if let (Some(m), Some(&v)) = (out.get_mut(i), magic.get(i)) {
            *m = v;
        }
        i += 1;
    }
    // Vendor "ABC" (packed PLN bits), product 1, serial 1, week 1, year 2020.
    put_u32_le(out, 8, 0x6101_0000);
    let _ = put_byte(out, 16, 1);
    let _ = put_byte(out, 17, 30);
    let _ = put_byte(out, 18, 1); // version 1
    let _ = put_byte(out, 19, 4); // revision 4
    let _ = put_byte(out, 20, 0xa5); // digital, 8-bit, DisplayPort
    let _ = put_byte(out, 21, 53);
    let _ = put_byte(out, 22, 30);
    let _ = put_byte(out, 23, 120); // gamma 2.2
    let _ = put_byte(out, 24, 0x06); // preferred timing, RGB
                                     // Unused standard timings (0x0101) at bytes 38..54.
    let mut s = 0;
    while s < 8 {
        let _ = put_byte(out, 38 + s * 2, 0x01);
        let _ = put_byte(out, 39 + s * 2, 0x01);
        s += 1;
    }
    // Detailed timing at byte 54: 1920x1080@60, 148500 kHz, 2200x1125.
    let dtd: [u8; 18] = [
        0x02, 0x3a, // pixel clock 14850 * 10 kHz
        0x80, 0x18, 0x71, // hactive 1920, hblank 280
        0x38, 0x2d, 0x40, // vactive 1080, vblank 45
        0x58, 0x2c, 0x45, 0x00, // hfront 88, hsync 44, vfront 4, vsync 5
        0x00, 0x00, 0x00, 0x00, 0x00, // size bytes zero (FirstDpMode scope)
        0x1e, // separate sync +/+, progressive
    ];
    let mut d = 0;
    while d < 18 {
        if let (Some(slot), Some(&v)) = (out.get_mut(54 + d), dtd.get(d)) {
            *slot = v;
        }
        d += 1;
    }
    let head: &[u8] = match out.get(..127) {
        Some(s) => s,
        None => &[],
    };
    let sum = head.iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    let _ = put_byte(out, 127, 0u8.wrapping_sub(sum));
}
