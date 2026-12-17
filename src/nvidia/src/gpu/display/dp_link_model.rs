//! DisplayPort link-training + HPD model (pure, heap-free, no unsafe).
//!
//! Pure decision logic for the DP link the KMD/GSP drives: DPCD register
//! decode, a link-training state machine over injected AUX results, link
//! bandwidth selection, and HPD/short-pulse handling. The KMD owns every AUX
//! transaction; this module only decides *what* to write and read next.
//! The `TrainOp` set models sink-side AUX operations only; it does not
//! configure or prove the GPU source PHY's training pattern/drive state.
//! An `ok` sink-status sample alone is not proof of end-to-end link training.
//!
//! DPCD addresses below are cited to the read-only reference tree
//! `~/nvdriver-ref/linux-nouveau` (`nvkm/engine/disp/dp.h`, `dp.c`) by
//! file and line; VESA DP section names are cited for the concepts. The
//! sink IRQ-vector (0x201) bit names and the downstream-port-count address
//! are UNVERIFIED against the checked-out tree and marked as such.
//!
//! Evidence: every row `[A]` static analysis only. No VM/HW execution.
//!
//! Adaptive-Sync DPCD range companion (spec §6.2): the available public
//! source (`open-gpu-kernel-modules` `src/common/inc/displayport/dpcd14.h`,
//! `NV_DPCD14_DPRX_FEATURE_ENUM_LIST` at 0x2214 bit 0
//! `ADAPTIVE_SYNC_SDP_SUPPORTED`) defines only a capability bit, not a
//! min/max refresh-rate field. No DPCD range layout can be pinned from
//! a public source available in this environment, so per spec §6.2 the
//! companion below is the fail-closed `None` skeleton with OQ-NEW-5
//! OPEN (do not invent offsets).

use super::mpo_model::VrrRange;

/// DPCD receiver-capability offsets (nouveau `dp.h:12-24`).
pub const DPCD_REV: usize = 0x000;
pub const DPCD_MAX_LINK_RATE: usize = 0x001;
pub const DPCD_MAX_LANE_COUNT: usize = 0x002;
pub const DPCD_MAX_LANE_COUNT_MASK: u8 = 0x1f;
pub const DPCD_ENHANCED_FRAME_CAP: u8 = 0x80; // dp.h:15
pub const DPCD_TPS3_SUPPORTED: u8 = 0x40; // dp.h:16
pub const DPCD_MAX_DOWNSPREAD_TPS4: usize = 0x003;
pub const DPCD_TPS4_SUPPORTED: u8 = 0x80; // dp.h:19
pub const DPCD_MAX_DOWNSPREAD: u8 = 0x01; // dp.h:20
/// Downstream-port-count address: UNVERIFIED (VESA DP Rx-cap section only).
pub const DPCD_DOWN_STREAM_PORT_COUNT: usize = 0x005;
pub const DPCD_AUX_RD_INTERVAL: usize = 0x00e;
pub const DPCD_AUX_RD_INTERVAL_MASK: u8 = 0x7f; // dp.h:22
/// 4 ms per AUX_RD_INTERVAL unit (nouveau `dp.c:238` multiplies by 4000 us).
pub const AUX_RD_INTERVAL_US: u32 = 4000;

/// DPCD link-configuration offsets (nouveau `dp.h:27-50`).
pub const DPCD_LINK_BW_SET: usize = 0x100; // dp.h:27
pub const DPCD_LANE_COUNT_SET: usize = 0x101; // dp.h:28
pub const DPCD_TRAINING_PATTERN_SET: usize = 0x102; // dp.h:31
pub const DPCD_TRAINING_PATTERN_MASK: u8 = 0x0f; // dp.h:32
pub const DPCD_LANE_SET_BASE: usize = 0x103; // dp.h:34, +lane index
pub const DPCD_VOLTAGE_SWING_MASK: u8 = 0x03; // dp.h:38
pub const DPCD_MAX_SWING_REACHED: u8 = 0x04; // dp.h:37
pub const DPCD_PRE_EMPHASIS_MASK: u8 = 0x18; // dp.h:36
pub const DPCD_MAX_PRE_EMPHASIS_REACHED: u8 = 0x20; // dp.h:35

/// DPCD link/sink-status offsets (nouveau `dp.h:53-77`).
pub const DPCD_LANE_STATUS_BASE: usize = 0x202; // dp.h:53 (LS02)
pub const DPCD_LANE_ALIGN_STATUS: usize = 0x204; // dp.h:67 (LS04)
pub const DPCD_LINK_STATUS_UPDATED: u8 = 0x80; // dp.h:68
pub const DPCD_INTERLANE_ALIGN_DONE: u8 = 0x01; // dp.h:70
pub const DPCD_ADJUST_REQUEST_BASE: usize = 0x206; // dp.h:71 (LS06)
pub const DPCD_CR_DONE_BIT_EVEN: u8 = 0x01; // dp.h:58 lane0
pub const DPCD_EQ_DONE_BIT_EVEN: u8 = 0x02; // dp.h:57 lane0
pub const DPCD_SYMBOL_LOCKED_BIT_EVEN: u8 = 0x04; // dp.h:56 lane0

/// DPCD sink power control (nouveau `dp.h:83-86`).
pub const DPCD_SET_POWER: usize = 0x600; // dp.h:83
pub const DPCD_SET_POWER_MASK: u8 = 0x03; // dp.h:84
pub const DPCD_SET_POWER_D0: u8 = 0x01; // dp.h:85
pub const DPCD_SET_POWER_D3: u8 = 0x03; // dp.h:86

/// Sink IRQ vector. Address/bit positions per open headers: `dpcd.h:625-646`
/// (`DEVICE_SERVICE_IRQ_VECTOR` 0x201, AUTO_TEST 1:1, CP 2:2, MCCS 3:3) and
/// `nvtiming.h:5122-5131` (same layout). [A]
pub const DPCD_SINK_COUNT: usize = 0x200;
pub const DPCD_IRQ_VECTOR: usize = 0x201;
pub const DPCD_IRQ_AUTOMATED_TEST: u8 = 0x02;
pub const DPCD_IRQ_CP_IRQ: u8 = 0x04;

/// DP1.x link rates (DPCD codes from the VESA DP link-rate section).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LinkRate {
    Rbr,
    Hbr,
    Hbr2,
    Hbr3,
}

impl LinkRate {
    pub const fn raw_mbps_per_lane(self) -> u32 {
        match self {
            Self::Rbr => 1620,
            Self::Hbr => 2700,
            Self::Hbr2 => 5400,
            Self::Hbr3 => 8100,
        }
    }

    pub const fn dpcd_code(self) -> u8 {
        match self {
            Self::Rbr => 0x06,
            Self::Hbr => 0x0a,
            Self::Hbr2 => 0x14,
            Self::Hbr3 => 0x1e,
        }
    }

    pub const fn next_lower(self) -> Option<Self> {
        match self {
            Self::Rbr => None,
            Self::Hbr => Some(Self::Rbr),
            Self::Hbr2 => Some(Self::Hbr),
            Self::Hbr3 => Some(Self::Hbr2),
        }
    }

    pub const fn max() -> Self {
        Self::Hbr3
    }
}

/// Receiver capabilities (DPCD 0x000..0x00E).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReceiverCaps {
    pub dpcd_rev: u8,
    pub max_rate: LinkRate,
    pub max_lanes: u8,
    pub enhanced_framing: bool,
    pub tps3: bool,
    pub tps4: bool,
    pub downspread: bool,
    pub aux_interval_us: u32,
}

/// DPCD decode failure (offset = offending DPCD address).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DpcdError {
    ShortBlock { offset: usize },
    BadLaneCount { offset: usize },
    BadRate { offset: usize },
}

fn dpcd_byte(dpcd: &[u8], addr: usize) -> Result<u8, DpcdError> {
    match dpcd.get(addr) {
        Some(&b) => Ok(b),
        None => Err(DpcdError::ShortBlock { offset: addr }),
    }
}

fn rate_from_code(code: u8) -> Result<LinkRate, DpcdError> {
    match code {
        0x06 => Ok(LinkRate::Rbr),
        0x0a => Ok(LinkRate::Hbr),
        0x14 => Ok(LinkRate::Hbr2),
        0x1e => Ok(LinkRate::Hbr3),
        _ => Err(DpcdError::BadRate {
            offset: DPCD_MAX_LINK_RATE,
        }),
    }
}

/// Decode receiver caps. Needs bytes through `DPCD_AUX_RD_INTERVAL`.
pub fn parse_receiver_caps(dpcd: &[u8]) -> Result<ReceiverCaps, DpcdError> {
    let rev = dpcd_byte(dpcd, DPCD_REV)?;
    let max_rate = rate_from_code(dpcd_byte(dpcd, DPCD_MAX_LINK_RATE)?)?;
    let lc = dpcd_byte(dpcd, DPCD_MAX_LANE_COUNT)?;
    let lanes = lc & DPCD_MAX_LANE_COUNT_MASK;
    if lanes != 1 && lanes != 2 && lanes != 4 {
        return Err(DpcdError::BadLaneCount {
            offset: DPCD_MAX_LANE_COUNT,
        });
    }
    let misc = dpcd_byte(dpcd, DPCD_MAX_DOWNSPREAD_TPS4)?;
    let interval = dpcd_byte(dpcd, DPCD_AUX_RD_INTERVAL)? & DPCD_AUX_RD_INTERVAL_MASK;
    Ok(ReceiverCaps {
        dpcd_rev: rev,
        max_rate,
        max_lanes: lanes,
        enhanced_framing: (lc & DPCD_ENHANCED_FRAME_CAP) != 0,
        tps3: (lc & DPCD_TPS3_SUPPORTED) != 0,
        tps4: (misc & DPCD_TPS4_SUPPORTED) != 0,
        downspread: (misc & DPCD_MAX_DOWNSPREAD) != 0,
        aux_interval_us: (interval as u32) * AUX_RD_INTERVAL_US,
    })
}

/// Fail-closed DP Adaptive-Sync range extractor (spec §6.2 skeleton).
///
/// Returns `None` for every input: the available public DPCD headers
/// expose only the `DPRX_FEATURE_ENUM_LIST.ADAPTIVE_SYNC_SDP_SUPPORTED`
/// capability bit at DPCD 0x2214 bit 0, not a refresh-rate range, so no
/// offsets are invented. Open question OQ-NEW-5 remains OPEN until a
/// public VESA DP Adaptive-Sync DPCD range layout is pinned.
pub fn dp_adaptive_sync_range(dpcd_bytes: &[u8]) -> Option<VrrRange> {
    let _ = dpcd_bytes;
    None
}

/// Per-lane training view for the active lane count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LaneStatusView {
    pub cr_done_mask: u8,
    pub eq_done_mask: u8,
    pub symbol_lock_mask: u8,
    pub interlane_align: bool,
    pub link_status_updated: bool,
}

/// Decode lane status for `lanes` (1/2/4). Needs bytes through 0x204.
pub fn parse_lane_status(dpcd: &[u8], lanes: u8) -> Result<LaneStatusView, DpcdError> {
    if lanes != 1 && lanes != 2 && lanes != 4 {
        return Err(DpcdError::BadLaneCount { offset: 0 });
    }
    let ls02 = dpcd_byte(dpcd, DPCD_LANE_STATUS_BASE)?;
    let ls03 = dpcd_byte(dpcd, DPCD_LANE_STATUS_BASE + 1)?;
    let ls04 = dpcd_byte(dpcd, DPCD_LANE_ALIGN_STATUS)?;
    let mut cr: u8 = 0;
    let mut eq: u8 = 0;
    let mut sym: u8 = 0;
    let mut lane: u8 = 0;
    while lane < lanes {
        let (b, shift) = if lane < 2 {
            (ls02, lane * 4)
        } else {
            (ls03, (lane - 2) * 4)
        };
        // Bit layout per lane nibble (dp.h:56-65): CR bit0, EQ bit1, LOCK bit2.
        if (b >> shift) & 0x01 != 0 {
            cr |= 1 << lane;
        }
        if (b >> shift) & 0x02 != 0 {
            eq |= 1 << lane;
        }
        if (b >> shift) & 0x04 != 0 {
            sym |= 1 << lane;
        }
        lane += 1;
    }
    Ok(LaneStatusView {
        cr_done_mask: cr,
        eq_done_mask: eq,
        symbol_lock_mask: sym,
        interlane_align: (ls04 & DPCD_INTERLANE_ALIGN_DONE) != 0,
        link_status_updated: (ls04 & DPCD_LINK_STATUS_UPDATED) != 0,
    })
}

fn full_mask(lanes: u8) -> u8 {
    if lanes >= 4 {
        0x0f
    } else if lanes == 2 {
        0x03
    } else {
        0x01
    }
}

/// Sink adjust request per lane: (voltage_swing, pre_emphasis).
/// Reachability flags share the byte (dp.h:35-38).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LaneAdjust {
    pub vs: u8,
    pub pe: u8,
    pub max_vs: bool,
    pub max_pe: bool,
}

pub fn parse_adjust(dpcd: &[u8], lane: u8) -> Result<LaneAdjust, DpcdError> {
    if lane >= 4 {
        return Err(DpcdError::BadLaneCount { offset: 0 });
    }
    let reg = match DPCD_ADJUST_REQUEST_BASE.checked_add((lane / 2) as usize) {
        Some(r) => r,
        None => {
            return Err(DpcdError::ShortBlock {
                offset: lane as usize,
            })
        }
    };
    let b = dpcd_byte(dpcd, reg)?;
    let shift = (lane % 2) * 4;
    let nib = (b >> shift) & 0x0f;
    Ok(LaneAdjust {
        vs: nib & DPCD_VOLTAGE_SWING_MASK,
        pe: (nib & DPCD_PRE_EMPHASIS_MASK) >> 3,
        max_vs: (nib & DPCD_MAX_SWING_REACHED) != 0,
        max_pe: (nib & DPCD_MAX_PRE_EMPHASIS_REACHED) != 0,
    })
}

/// Link configuration under training.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrainConfig {
    pub rate: LinkRate,
    pub lanes: u8,
}

/// Injected AUX-read result for one training step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusSample {
    pub status: LaneStatusView,
    pub adjust: [LaneAdjust; 4],
}

impl StatusSample {
    /// All lanes done + aligned. Masks cover 4 lanes; `run_training` selects
    /// the relevant bits with `full_mask(config.lanes)`.
    pub const fn all_done() -> Self {
        Self {
            status: LaneStatusView {
                cr_done_mask: 0x0f,
                eq_done_mask: 0x0f,
                symbol_lock_mask: 0x0f,
                interlane_align: true,
                link_status_updated: false,
            },
            adjust: [LaneAdjust {
                vs: 0,
                pe: 0,
                max_vs: false,
                max_pe: false,
            }; 4],
        }
    }

    /// CR in progress at voltage swing `vs` (not maxed).
    pub const fn cr_progress(vs: u8) -> Self {
        Self {
            status: LaneStatusView {
                cr_done_mask: 0x00,
                eq_done_mask: 0x00,
                symbol_lock_mask: 0x00,
                interlane_align: false,
                link_status_updated: false,
            },
            adjust: [LaneAdjust {
                vs,
                pe: 0,
                max_vs: false,
                max_pe: false,
            }; 4],
        }
    }

    /// CR failing with swing already at max (forces fallback).
    pub const fn cr_max_vs() -> Self {
        let mut s = Self::cr_progress(3);
        s.adjust = [LaneAdjust {
            vs: 3,
            pe: 0,
            max_vs: true,
            max_pe: false,
        }; 4];
        s
    }

    /// CR done, EQ in progress (not aligned yet).
    pub const fn eq_progress() -> Self {
        let mut s = Self::all_done();
        s.status.eq_done_mask = 0x00;
        s.status.symbol_lock_mask = 0x00;
        s.status.interlane_align = false;
        s
    }
}

/// Ordered operations the KMD/GSP performs for training.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrainOp {
    WritePattern { pattern: u8 },
    WriteLaneSet { lane: u8, vs: u8, pe: u8 },
    WaitUs { micros: u32 },
    ReadStatus,
    Fallback { rate: LinkRate, lanes: u8 },
}

pub const MAX_TRAIN_OPS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrainLog {
    pub ops: [Option<TrainOp>; MAX_TRAIN_OPS],
    pub len: usize,
}

impl TrainLog {
    pub const fn empty() -> Self {
        Self {
            ops: [None; MAX_TRAIN_OPS],
            len: 0,
        }
    }

    pub fn push(&mut self, op: TrainOp) -> bool {
        if self.len >= MAX_TRAIN_OPS {
            return false;
        }
        match self.ops.get_mut(self.len) {
            Some(slot) => {
                *slot = Some(op);
                self.len += 1;
                true
            }
            None => false,
        }
    }
}

/// Training outcome after consuming the injected samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrainOutcome {
    Done { config: TrainConfig },
    Fallback { config: TrainConfig },
    LinkFailed,
    Incomplete,
}

const MAX_SAME_VS: u8 = 5;
const MAX_EQ_LOOPS: u8 = 5;

/// CR failure policy: lower the rate at the same lanes; at the lowest rate,
/// restart at the max rate with fewer lanes (4 -> 2 -> 1).
fn fallback_after_cr(config: &TrainConfig, max_rate: LinkRate) -> Option<TrainConfig> {
    if let Some(r) = config.rate.next_lower() {
        return Some(TrainConfig {
            rate: r,
            lanes: config.lanes,
        });
    }
    let lanes = match config.lanes {
        4 => 2,
        2 => 1,
        _ => return None,
    };
    Some(TrainConfig {
        rate: max_rate,
        lanes,
    })
}

/// EQ failure policy: reduce lanes at the same rate; at 1 lane, lower the
/// rate instead.
fn fallback_after_eq(config: &TrainConfig) -> Option<TrainConfig> {
    if config.lanes > 1 {
        let lanes = if config.lanes >= 4 { 2 } else { 1 };
        return Some(TrainConfig {
            rate: config.rate,
            lanes,
        });
    }
    if let Some(r) = config.rate.next_lower() {
        return Some(TrainConfig { rate: r, lanes: 1 });
    }
    None
}

/// Run training over injected samples. Pure: no I/O, deterministic.
pub fn run_training(
    initial: TrainConfig,
    max_rate: LinkRate,
    samples: &[StatusSample],
    aux_wait_us: u32,
) -> (TrainOutcome, TrainLog) {
    let mut log = TrainLog::empty();
    let config = initial;
    let mut in_cr = true;
    let mut same_vs: u8 = 0;
    let mut last_vs: u8 = 0xff;
    let mut eq_loops: u8 = 0;
    log.push(TrainOp::WritePattern { pattern: 1 });
    log.push(TrainOp::ReadStatus);
    let mut i = 0;
    while i < samples.len() {
        let sample = match samples.get(i) {
            Some(&s) => s,
            None => break,
        };
        i += 1;
        let want = full_mask(config.lanes);
        if in_cr {
            if sample.status.cr_done_mask & want == want {
                in_cr = false;
                eq_loops = 0;
                log.push(TrainOp::WritePattern { pattern: 2 });
                log.push(TrainOp::ReadStatus);
                continue;
            }
            // Failing lane: use lane 0's adjust request as the link driver.
            let adj = match sample.adjust.first() {
                Some(&a) => a,
                None => break,
            };
            if adj.max_vs {
                match fallback_after_cr(&config, max_rate) {
                    Some(next) => {
                        log.push(TrainOp::Fallback {
                            rate: next.rate,
                            lanes: next.lanes,
                        });
                        return (TrainOutcome::Fallback { config: next }, log);
                    }
                    None => return (TrainOutcome::LinkFailed, log),
                }
            }
            if adj.vs == last_vs {
                same_vs = same_vs.saturating_add(1);
            } else {
                same_vs = 0;
                last_vs = adj.vs;
            }
            if same_vs >= MAX_SAME_VS {
                match fallback_after_cr(&config, max_rate) {
                    Some(next) => {
                        log.push(TrainOp::Fallback {
                            rate: next.rate,
                            lanes: next.lanes,
                        });
                        return (TrainOutcome::Fallback { config: next }, log);
                    }
                    None => return (TrainOutcome::LinkFailed, log),
                }
            }
            let mut lane: u8 = 0;
            while lane < config.lanes {
                if let Some(&a) = sample.adjust.get(lane as usize) {
                    log.push(TrainOp::WriteLaneSet {
                        lane,
                        vs: a.vs,
                        pe: a.pe,
                    });
                }
                lane += 1;
            }
            log.push(TrainOp::WaitUs {
                micros: aux_wait_us,
            });
            log.push(TrainOp::ReadStatus);
        } else {
            let eq_ok = sample.status.eq_done_mask & want == want;
            let lock_ok = sample.status.symbol_lock_mask & want == want;
            if eq_ok && lock_ok && sample.status.interlane_align {
                log.push(TrainOp::WritePattern { pattern: 0 });
                return (TrainOutcome::Done { config }, log);
            }
            eq_loops = eq_loops.saturating_add(1);
            if eq_loops >= MAX_EQ_LOOPS {
                match fallback_after_eq(&config) {
                    Some(next) => {
                        log.push(TrainOp::Fallback {
                            rate: next.rate,
                            lanes: next.lanes,
                        });
                        return (TrainOutcome::Fallback { config: next }, log);
                    }
                    None => return (TrainOutcome::LinkFailed, log),
                }
            }
            log.push(TrainOp::WaitUs {
                micros: aux_wait_us,
            });
            log.push(TrainOp::ReadStatus);
        }
    }
    (TrainOutcome::Incomplete, log)
}

/// Required link payload (Mbps) for a mode without DSC.
pub fn required_mbps(pixel_clock_khz: u32, bpp: u32) -> u64 {
    (pixel_clock_khz as u64) * (bpp as u64) / 1000
}

/// Available payload (Mbps) with 8b/10b coding (DP1.x only; UHBR 128b/132b
/// is out of scope and UNVERIFIED here).
pub fn available_mbps(rate: LinkRate, lanes: u8) -> u64 {
    (rate.raw_mbps_per_lane() as u64) * (lanes as u64) * 4 / 5
}

/// Minimal sufficient (rate, lanes): fewest lanes, then lowest rate.
/// Deterministic; `None` when nothing at or below the caps fits.
pub fn choose_link(
    pixel_clock_khz: u32,
    bpp: u32,
    max_rate: LinkRate,
    max_lanes: u8,
) -> Option<(LinkRate, u8)> {
    let need = required_mbps(pixel_clock_khz, bpp);
    let mut lanes: u8 = 1;
    while lanes <= 4 {
        if lanes == 3 {
            lanes = 4;
        }
        if lanes > max_lanes {
            break;
        }
        let mut rate = LinkRate::Rbr;
        loop {
            if rate_gt(rate, max_rate) {
                break;
            }
            if available_mbps(rate, lanes) >= need {
                return Some((rate, lanes));
            }
            if rate == LinkRate::Hbr3 {
                break;
            }
            rate = next_rate_up(rate);
            if lanes == 0 {
                break;
            }
        }
        if lanes == 4 {
            break;
        }
        lanes += 1;
    }
    None
}

fn rate_gt(a: LinkRate, b: LinkRate) -> bool {
    (a as u8) > (b as u8)
}

fn next_rate_up(rate: LinkRate) -> LinkRate {
    match rate {
        LinkRate::Rbr => LinkRate::Hbr,
        LinkRate::Hbr => LinkRate::Hbr2,
        LinkRate::Hbr2 => LinkRate::Hbr3,
        LinkRate::Hbr3 => LinkRate::Hbr3,
    }
}

/// HPD event from the connector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HpdEvent {
    LongPulse,
    ShortPulse { irq_vector: u8 },
}

/// What the KMD should do for the HPD event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HpdAction {
    /// Long pulse: re-read DPCD receiver caps + EDID.
    Reprobe,
    /// Short pulse with link-status-updated: retrain at the live config.
    Retrain,
    /// Automated-test request, CP-only IRQ, or idle pulse: ignore
    /// (CP re-auth lives in the HDCP path, out of scope here).
    Ignore,
}

/// HPD decision. `link_status_updated` comes from the 0x204 status read.
pub const fn handle_hpd(event: HpdEvent, link_status_updated: bool) -> HpdAction {
    match event {
        HpdEvent::LongPulse => HpdAction::Reprobe,
        HpdEvent::ShortPulse { irq_vector } => {
            // Rule (docs/DP_LINK_MODEL.md): any vector containing the
            // automated-test bit is Ignore; a CP-only vector (exactly the CP
            // bit, no other bits set) is Ignore; otherwise the link-status
            // rule applies. Test-mode sinks are left alone and CP re-auth
            // lives in the HDCP path.
            if irq_vector & DPCD_IRQ_AUTOMATED_TEST != 0 || irq_vector == DPCD_IRQ_CP_IRQ {
                HpdAction::Ignore
            } else if link_status_updated {
                HpdAction::Retrain
            } else {
                HpdAction::Ignore
            }
        }
    }
}

/// Encode a training log deterministically for byte-compare tests.
pub fn encode_log(log: &TrainLog, out: &mut [u8]) -> usize {
    let mut pos = 0usize;
    let mut i = 0;
    while i < log.len {
        let op = match log.ops.get(i) {
            Some(Some(o)) => *o,
            _ => break,
        };
        let (tag, a, b) = op_code(&op);
        pos = push_u32(out, pos, tag);
        pos = push_u32(out, pos, a);
        pos = push_u32(out, pos, b);
        i += 1;
    }
    pos
}

fn op_code(op: &TrainOp) -> (u32, u32, u32) {
    match *op {
        TrainOp::WritePattern { pattern } => (1, pattern as u32, 0),
        TrainOp::WriteLaneSet { lane, vs, pe } => {
            (2, lane as u32, ((vs as u32) << 8) | (pe as u32))
        }
        TrainOp::WaitUs { micros } => (3, micros, 0),
        TrainOp::ReadStatus => (4, 0, 0),
        TrainOp::Fallback { rate, lanes } => (5, rate as u32, lanes as u32),
    }
}

fn push_u32(out: &mut [u8], pos: usize, v: u32) -> usize {
    if pos.saturating_add(4) > out.len() {
        return pos;
    }
    match out.get_mut(pos..pos + 4) {
        Some(slot) => {
            let b = v.to_le_bytes();
            slot[0] = b[0];
            slot[1] = b[1];
            slot[2] = b[2];
            slot[3] = b[3];
            pos + 4
        }
        None => pos,
    }
}

#[cfg(test)]
#[path = "dp_link_model/tests.rs"]
mod tests;
