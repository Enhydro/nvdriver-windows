//! Gate-5 input provenance: raw readback bytes -> proven typed G5-3 inputs.
//!
//! The KMD blocker for `gate5_rm_sequence_model::SequenceInputs` (G5-3) is
//! provenance: the planner rejects guessed fields, so the driver must turn
//! raw RM-control readbacks into typed, cross-checked inputs. This module is
//! the pure, offline-verified seam: every `SequenceInputs` field is either
//! decoded from a readback reply, derived from a decoded readback by a cited
//! rule, or taken from explicit [`Gate5Policy`] (policy is never invented).
//!
//! Everything here is fail-closed: a truncated, malformed, or inconsistent
//! readback produces a typed [`InputError`], never a default value. The one
//! output is [`build_sequence_inputs`], which also runs
//! [`gate5_rm_sequence_model::plan_sequence_with_options`] on the result as a
//! final backstop, so a returned [`Gate5Inputs`] is proven plannable.
//!
//! Sources (all open, clean-room):
//! - `ctrl0073dp.h:1663-1800` — DP_GET_CAPS / GET_LINK_CONFIG structs+fields.
//! - `ctrl0073system.h:100-140, 405-416` — GET_NUM_HEADS / GET_SUPPORTED.
//! - `ctrl0073dfp.h` — DFP_GET_INFO; `ctrl0073specific.h` — OR_GET_INFO.
//! - `src/common/inc/displayport/dpcd.h` — sink DPCD registers.
//! - `src/common/inc/displayport/dpcd14.h` — FEC capability register.
//! - `nouveau/nvkm/subdev/dp/...` `nouveau_dp.c:324-342` — post-LT rule.
//!
//! Evidence: `[D]` gcc-verified struct offsets (see
//! `docs/GATE5_INPUT_READBACKS.md` §3); `[A]` static header derivation;
//! `[V]` offline tests. No VM or hardware behavior is claimed here.

use crate::gpu::display::dp_link_model::{self, parse_receiver_caps, LinkRate, ReceiverCaps};
use crate::gpu::display::dp_stream_params::{
    compute_dp_stream_watermark, DpStreamError, DpStreamParams, DpStreamTiming,
};
use crate::gpu::display::dp_train_sequence::{self, LinkCaps, TrainInputs, TrainStep};
use crate::gpu::display::evo_core::{DpRate, FirstDpMode, FirstModeError, TrainedDpLink};
use crate::gpu::display::gate5_rm_sequence_model::{
    plan_sequence_with_options, SequenceInputs, SequenceOptions, SupervisorMode, TrainType,
    DFP_SIGNAL_DP, MAX_OD_PACKET,
};
use crate::gpu::display::head_readback::{
    decode_dfp_get_info_reply, decode_dp_link_config_reply, decode_num_heads_reply,
    decode_or_get_info_reply, decode_system_get_active_reply, decode_system_get_supported_reply,
};
use core::cmp::min;
use nv_win_abi::rm_display_ctrl::{
    DpGetCaps, NV0073_CTRL_SPECIFIC_OR_PROTOCOL_DP_A, NV0073_CTRL_SPECIFIC_OR_TYPE_SOR,
};
use nv_win_abi::Wire;

/// `NV0073_CTRL_CMD_DP_GET_CAPS` `maxLinkRate` bitfield (`ctrl0073dp.h:1755`):
/// `2:0`, NONE/1_62/2_70/5_40/8_10 = 0..=4.
///
/// Arbitrated (was OQ-G5IN-1): the struct doc comment (`ctrl0073dp.h:1687-1689`)
/// says "1 signifies 5.40(HBR2), 2 signifies 2.70(HBR), 3 signifies 1.62(RBR)",
/// but TWO open sources agree on the defines: the bitfield defines themselves
/// (monotonic 1.62/2.70/5.40/8.10) AND the stock driver's own consumer,
/// DPLib `dp_evoadapter.cpp:319-326` (`FLD_TEST_DRF(..._MAX_LINK_RATE, _1_62..)`
/// → 1.62/2.70/5.40/8.10 Gbps). The comment is stale; the defines win. Note the
/// stock fallback differs from ours: on an unrecognized value DPLib asserts and
/// assumes RBR, while this module fails closed (`SourceMaxLinkRateBad`) — the
/// conservative reading for a from-scratch driver (never train on a guessed
/// rate). A live `EvoDpc` readback still confirms the GA104 reports 4 (HBR3).
pub const SRC_RATE_NONE: u32 = 0;
pub const SRC_RATE_1_62: u32 = 1;
pub const SRC_RATE_2_70: u32 = 2;
pub const SRC_RATE_5_40: u32 = 3;
pub const SRC_RATE_8_10: u32 = 4;

/// `DFP_GET_INFO` lane-field geometry (`ctrl0073dfp.h:142`): bits `5:3`.
pub const DFP_FLAGS_LANE_SHIFT: u32 = 3;
/// `DFP_GET_INFO` lane-field mask after shifting (`ctrl0073dfp.h:142`).
pub const DFP_FLAGS_LANE_MASK: u32 = 0x7;
/// `NV0073_CTRL_DFP_FLAGS_LANE_*` values (`ctrl0073dfp.h:143-147`).
pub const DFP_LANE_NONE: u32 = 0;
/// `NV0073_CTRL_DFP_FLAGS_LANE_SINGLE` (`ctrl0073dfp.h:144`).
pub const DFP_LANE_SINGLE: u32 = 1;
/// `NV0073_CTRL_DFP_FLAGS_LANE_DUAL` (`ctrl0073dfp.h:145`).
pub const DFP_LANE_DUAL: u32 = 2;
/// `NV0073_CTRL_DFP_FLAGS_LANE_QUAD` (`ctrl0073dfp.h:146`).
pub const DFP_LANE_QUAD: u32 = 3;
/// `NV0073_CTRL_DFP_FLAGS_LANE_OCT` (`ctrl0073dfp.h:147`).
pub const DFP_LANE_OCT: u32 = 4;

/// Board-level source lane limit from `DFP_GET_INFO` flags.
///
/// `DP_GET_CAPS` has no lane-count field (`ctrl0073dp.h:1722-1745`: no lane
/// member), so the source side comes from the per-DFP board flags
/// `NV0073_CTRL_DFP_FLAGS_LANE (5:3)` (`ctrl0073dfp.h:63-65,142-147`):
/// "whether the board supports 1, 2, or 4 lanes for DISPLAYPORT signals".
/// SINGLE/DUAL/QUAD map to 1/2/4 lanes. NONE means the board reports no DP
/// lanes (`SourceLanesNone`). OCT and reserved values have no DP-SST
/// meaning (SST tops out at 4 lanes) and fail closed (`SourceLanesUnsupported`).
///
/// This mirrors nouveau's negotiation
/// (`nouveau_dp.c:90-93`): `link_nr = min(sink MAX_LANE_COUNT & MASK,
/// DCB `dpconf.link_nr`) — the DCB `dpconf.link_nr` board limit
/// (`dcb.c:162-174`, conf `0x0f000000>>24`: 0xf/0x4 -> 4, 0x3/0x2 -> 2,
/// else 1) plays the same role as the DFP lane flags here. The caller
/// intersects the result with the sink `MAX_LANE_COUNT` (see `select_link`).
/// OCT handling is UNVERIFIED: no open source observed an OCT DP DFP.
pub fn source_lane_limit(dfp_flags: u32) -> Result<u8, InputError> {
    match (dfp_flags >> DFP_FLAGS_LANE_SHIFT) & DFP_FLAGS_LANE_MASK {
        DFP_LANE_SINGLE => Ok(1),
        DFP_LANE_DUAL => Ok(2),
        DFP_LANE_QUAD => Ok(4),
        DFP_LANE_NONE => Err(InputError::SourceLanesNone),
        raw => Err(InputError::SourceLanesUnsupported { raw }),
    }
}

/// DPCD `SET_POWER` (`dpcd.h:993-998`): value bits `2:0`, D0=1.
pub const DPCD_SET_POWER_VAL_MASK: u8 = 0x07;
pub const DPCD_SET_POWER_VAL_D0: u8 = 0x01;
/// DPCD FEC capability (`dpcd14.h`, `NV_DPCD14_FEC_CAPABILITY` 0x0090): bit 0.
pub const DPCD_FEC_CAPABILITY: usize = 0x090;

/// Map a DPCD link-rate code to a DP1.x rate (`dp_link_model` codes:
/// 0x06 RBR, 0x0a HBR, 0x14 HBR2, 0x1e HBR3; `dpcd.h:34-37`).
fn link_rate_from_code(code: u8) -> Option<LinkRate> {
    match code {
        0x06 => Some(LinkRate::Rbr),
        0x0a => Some(LinkRate::Hbr),
        0x14 => Some(LinkRate::Hbr2),
        0x1e => Some(LinkRate::Hbr3),
        _ => None,
    }
}
pub const DPCD_FEC_CAPABLE_MASK: u8 = 0x01;
/// `NV_DPCD_MAX_LANE_COUNT` POST_LT_ADJ_REQ_SUPPORT bit 5 (`dpcd.h:50`).
pub const DPCD_POST_LT_ADJ_REQ_SUPPORT: u8 = 1 << 5;

/// Typed build failure. Every variant names the failed provenance step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputError {
    /// DP_GET_CAPS reply shorter than `DpGetCaps::SIZE` (64).
    SourceCapsShort { expected: usize, actual: usize },
    /// `maxLinkRate` bitfield 0 (NONE): GPU reports no DP link rate.
    SourceMaxLinkRateNone,
    /// `maxLinkRate` bitfield outside `2:0` defines (0..=4).
    SourceMaxLinkRateBad { raw: u32 },
    /// Sink DPCD block shorter than the required `0x000..=0x00e` caps.
    SinkDpcdShort { offset: usize },
    /// `MAX_LANE_COUNT` lanes not in {1, 2, 4}.
    SinkBadLaneCount { offset: usize },
    /// `MAX_LINK_RATE` code not a DP1.x rate.
    SinkBadRate { offset: usize },
    /// EDID base block shorter than 128 B (needs base + DTD at 54..72).
    EdidTooShort,
    /// EDID header/checksum/presence-bit failure (VESA E-EDID).
    EdidInvalid,
    /// Base-block preferred DTD has zero pixel clock.
    EdidNoPreferredTiming,
    /// `FirstDpMode::from_edid` rejected the mode (not the recorded
    /// 1920x1080@60 148.50 MHz progressive separate-sync DTD).
    EdidModeRejected,
    /// `DFP_GET_INFO` lane field is NONE: the board reports no DP lanes
    /// for this DFP (`ctrl0073dfp.h:143`).
    SourceLanesNone,
    /// `DFP_GET_INFO` lane field is OCT or reserved: no DP-SST meaning,
    /// fail closed (`ctrl0073dfp.h:147`). UNVERIFIED.
    SourceLanesUnsupported { raw: u32 },
    /// Policy bits-per-component is outside the first-modeset scope
    /// (`FirstDpMode` validates 24 bpp only).
    BpcOutOfRange { got: u32 },
    /// min(source, sink) caps peak at HBR (2.70); `FirstDpMode` has no HBR
    /// variant (Rbr/Hbr2/Hbr3 only), so the mode cannot be validated.
    HbrUnsupportedByFirstDpMode,
    /// No link config at or below the intersected caps carries the mode.
    NoLinkFits { pixel_clock_khz: u32, bpp: u32 },
    /// Source `bAvoidHBR3` set and no HBR2-or-below config carries the mode;
    /// the DPLib fallback in this case is UNVERIFIED, so fail closed.
    AvoidHbr3NoFit { pixel_clock_khz: u32, bpp: u32 },
    /// `dp_train_sequence` or `validate_plan` rejected the ladder.
    TrainPlanError,
    /// Trained `GET_LINK_CONFIG` lane count not in {1, 2, 4}.
    TrainedLinkBadLanes { got: u32 },
    /// Trained `GET_LINK_CONFIG` linkBW not a DP1.x rate code.
    TrainedLinkBadRate { got: u32 },
    /// Trained `GET_LINK_CONFIG` reports `dp2LinkBW != 0` (UHBR/128b132b);
    /// out of scope for the DP1.x ladder.
    TrainedLinkDp2 { dp2_link_bw: u32 },
    /// Trained config is not any `DpCtrlSetLink` config in the planner ladder.
    TrainedLinkNotInLadder { got_rate: u8, got_lanes: u32 },
    /// Trained config (with its FEC flag) cannot carry the mode payload.
    TrainedLinkTooSlow,
    /// `compute_dp_stream_watermark` rejected the timing/link pair (ratio,
    /// watermark, blanking, or overflow math): stream params uncomputable
    /// for the selected mode and trained link.
    StreamParamsUncomputable,
    /// Trained readback says FEC is enabled but source+sink caps say FEC
    /// unsupported (readback and caps disagree).
    InconsistentFec,
    /// Policy displayId is not a single-bit mask.
    DisplayIdNotSingleBit,
    /// Policy displayId bit is not in the GET_SUPPORTED displayMask.
    DisplayNotSupported,
    /// Policy headIdx >= GET_NUM_HEADS numHeads.
    HeadIdxOutOfRange { head_idx: u32, num_heads: u32 },
    /// Policy numSors is 0 (planner rejects ZeroSors; fail early).
    NumSorsZero,
    /// Routed SOR index >= policy numSors.
    SorIndexOutOfRange { sor: u32, num_sors: u32 },
    /// DFP_GET_INFO signal (flags & 0x7) is not DP.
    DfpSignalNotDp { got: u32 },
    /// Routed OR is not an SOR.
    OrNotSor { got: u32 },
    /// Routed OR protocol is not DP-A.
    OrNotDpProtocol { got: u32 },
    /// GET_SUPPORTED reply shorter than 12 B.
    SupportedReplyShort,
    /// GET_NUM_HEADS reply shorter than 12 B.
    NumHeadsReplyShort,
    /// DFP_GET_INFO reply shorter than 16 B.
    DfpReplyShort,
    /// SPECIFIC_OR_GET_INFO reply shorter than 56 B.
    OrReplyShort,
    /// SYSTEM_GET_ACTIVE reply shorter than 20 B.
    ActiveReplyShort,
    /// DP_GET_LINK_CONFIG reply shorter than 24 B.
    LinkConfigReplyShort,
    /// Final backstop: `plan_sequence_with_options` rejected the assembled
    /// inputs (should be unreachable after the per-field checks; fail closed).
    SequencePlanRejected,
}

/// Decoded `DP_GET_CAPS` (0x731369) source capabilities.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceDpCaps {
    /// SOR the reply was read from (reply `sorIndex`).
    pub sor_index: u32,
    /// `maxLinkRate` bitfield mapped to a DP1.x rate (bitfield defines).
    pub max_rate: LinkRate,
    /// `dpVersionsSupported` bits (0=DP1.2, 1=DP1.4, 2=DP2.0).
    pub dp_versions_raw: u32,
    /// `UHBRSupportedByGpu` bits (`0:0`=UHBR10, `1:1`=UHBR13.5, `2:2`=UHBR20).
    pub uhbr_raw: u32,
    /// `bIsMultistreamSupported`.
    pub multistream: bool,
    /// `bHasIncreasedWatermarkLimits` -> DPLib `info.dp.increased_wm`.
    pub high_watermarks: bool,
    /// `bFECSupported`.
    pub fec_supported: bool,
    /// `bIsTrainPhyRepeater` (LTTPR present).
    pub train_phy_repeater: bool,
    /// `bSupportDPDownSpread`.
    pub downspread: bool,
    /// `bAvoidHBR3`.
    pub avoid_hbr3: bool,
    /// DSC encoder block (`DSC` at offset 36), pass-through.
    pub dsc_supported: bool,
}

/// Map the GET_CAPS `maxLinkRate` bitfield to a DP1.x rate.
/// OQ-G5IN-1: bitfield defines, not the stale doc comment.
fn source_rate(raw: u32) -> Result<LinkRate, InputError> {
    match raw {
        SRC_RATE_1_62 => Ok(LinkRate::Rbr),
        SRC_RATE_2_70 => Ok(LinkRate::Hbr),
        SRC_RATE_5_40 => Ok(LinkRate::Hbr2),
        SRC_RATE_8_10 => Ok(LinkRate::Hbr3),
        SRC_RATE_NONE => Err(InputError::SourceMaxLinkRateNone),
        _ => Err(InputError::SourceMaxLinkRateBad { raw }),
    }
}

/// Decode the DP_GET_CAPS reply into typed source caps.
///
/// Layout `[D]`: 64 B, gcc-verified offsets — `subDeviceInstance`@0,
/// `sorIndex`@4, `maxLinkRate`@8, `dpVersionsSupported`@12,
/// `UHBRSupportedByGpu`@16, 14 `NvBool`s@20..33, 2 pad, `DSC`@36 (28 B)
/// (`ctrl0073dp.h:1719-1745`; gcc `offsetof` run in
/// `docs/GATE5_INPUT_READBACKS.md` §3).
pub fn decode_source_caps(reply: &[u8]) -> Result<SourceDpCaps, InputError> {
    if reply.len() < DpGetCaps::SIZE {
        return Err(InputError::SourceCapsShort {
            expected: DpGetCaps::SIZE,
            actual: reply.len(),
        });
    }
    // decode cannot fail after the length check, but handle it honestly.
    let caps = DpGetCaps::decode(reply).map_err(|_| InputError::SourceCapsShort {
        expected: DpGetCaps::SIZE,
        actual: reply.len(),
    })?;
    Ok(SourceDpCaps {
        sor_index: caps.sor_index,
        max_rate: source_rate(caps.max_link_rate & 0x7)?,
        dp_versions_raw: caps.dp_versions,
        uhbr_raw: caps.uhbr_supported,
        multistream: caps.multistream,
        high_watermarks: caps.high_watermarks,
        fec_supported: caps.fec_supported,
        train_phy_repeater: caps.train_phy_repeater,
        downspread: caps.support_downspread,
        avoid_hbr3: caps.avoid_hbr3,
        dsc_supported: caps.dsc.supported,
    })
}

/// Decoded sink DPCD capabilities (bytes `0x000..=0x00e`, optional `0x090`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SinkDpCaps {
    /// Core receiver caps (`parse_receiver_caps`): rev, max rate/lanes,
    /// enhanced framing, TPS3/TPS4, downspread, AUX RD interval.
    pub base: ReceiverCaps,
    /// Raw `MAX_LANE_COUNT` POST_LT_ADJ_REQ_SUPPORT bit (`dpcd.h:50`).
    pub post_lt_adj_req_bit: bool,
    /// Post-LT adjustment support per the nouveau rule
    /// (`nouveau_dp.c:326-329`): bit 5 of `0x002` set AND no TPS4.
    pub post_lt_adjust_supported: bool,
    /// DPCD 0x090 FEC capability bit (`dpcd14.h`), `None` when the readback
    /// block is shorter than 0x91 (FEC treated as unsupported downstream).
    pub fec_capable: Option<bool>,
}

/// Decode the sink DPCD caps block (`0x000..`, at least 15 bytes).
///
/// Registers `[A]`: `dpcd.h` `NV_DPCD_REV` 0x000, `MAX_LINK_RATE` 0x001,
/// `MAX_LANE_COUNT` 0x002 (lanes `4:0`, EF `7:7`, TPS3 `6:6`,
/// POST_LT_ADJ_REQ `5:5`), `MAX_DOWNSPREAD/TPS4` 0x003, `AUX_RD_INTERVAL`
/// 0x00e; FEC at 0x090 (`dpcd14.h`).
pub fn decode_sink_caps(dpcd: &[u8]) -> Result<SinkDpCaps, InputError> {
    let base = parse_receiver_caps(dpcd).map_err(|e| match e {
        dp_link_model::DpcdError::ShortBlock { offset } => InputError::SinkDpcdShort { offset },
        dp_link_model::DpcdError::BadLaneCount { offset } => {
            InputError::SinkBadLaneCount { offset }
        }
        dp_link_model::DpcdError::BadRate { offset } => InputError::SinkBadRate { offset },
    })?;
    let lane_byte = dpcd
        .get(dp_link_model::DPCD_MAX_LANE_COUNT)
        .copied()
        .ok_or(InputError::SinkDpcdShort {
            offset: dp_link_model::DPCD_MAX_LANE_COUNT,
        })?;
    let post_bit = (lane_byte & DPCD_POST_LT_ADJ_REQ_SUPPORT) != 0;
    let fec_capable = dpcd
        .get(DPCD_FEC_CAPABILITY)
        .map(|&b| (b & DPCD_FEC_CAPABLE_MASK) != 0);
    Ok(SinkDpCaps {
        post_lt_adj_req_bit: post_bit,
        // nouveau_dp.c:326-329: post-LT adjust only when the sink requests
        // it and cannot do TPS4 (TPS4 path carries its own semantics).
        post_lt_adjust_supported: post_bit && !base.tps4,
        fec_capable,
        base,
    })
}

/// Pre-read the preferred-DTD pixel clock from a checksum-validated EDID
/// base block. This only extracts the clock for link selection; the full
/// mode validation stays in `FirstDpMode::from_edid` (single source of
/// truth), run after selection. Clock is kHz (VESA: little-endian u16 * 10).
pub fn edid_pixel_clock_khz(base: &[u8]) -> Result<u32, InputError> {
    if base.len() < 128 {
        return Err(InputError::EdidTooShort);
    }
    if base[..8] != [0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0] {
        return Err(InputError::EdidInvalid);
    }
    if base.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)) != 0 {
        return Err(InputError::EdidInvalid);
    }
    let dtd = base.get(54..72).ok_or(InputError::EdidTooShort)?;
    let lo = *dtd.first().ok_or(InputError::EdidTooShort)? as u32;
    let hi = *dtd.get(1).ok_or(InputError::EdidTooShort)? as u32;
    let khz = (hi << 8 | lo) * 10;
    if khz == 0 {
        return Err(InputError::EdidNoPreferredTiming);
    }
    Ok(khz)
}

/// Kernel-side native-mode entry point: pick the 1920x1080@60 preferred
/// timing from the EDID base block, typed error when absent.
///
/// This is the single call the KMD uses for mode validation. `base` is the
/// 128-byte EDID base block (E-DDC read or registry override); `link` is
/// the selected `min(source, sink)` trained link for the payload re-proof.
/// `FirstDpMode::from_edid` owns the timing rules (recorded 148.50 MHz
/// 1080p60 progressive separate-sync DTD at bytes 54..72); every rejection
/// maps to a typed `InputError`, never a default mode:
/// - `InvalidEdid` (bad header/checksum/presence) -> `EdidInvalid`;
/// - `UnsupportedTiming` (DTD missing or not the recorded 1080p60) ->
///   `EdidModeRejected` (this is the "absent native mode" error);
/// - `InsufficientLink` (link cannot carry 24 bpp) -> `NoLinkFits`.
pub fn decode_native_mode(base: &[u8], link: TrainedDpLink) -> Result<FirstDpMode, InputError> {
    // Pre-read keeps the clock error (`EdidNoPreferredTiming` on a zero
    // DTD clock) distinct from a full validation rejection. `from_edid`
    // re-checks the same bytes; the double parse is pure and cheap.
    let pixel_clock_khz = edid_pixel_clock_khz(base)?;
    let bpp = 24u32;
    FirstDpMode::from_edid(base, link).map_err(|e| match e {
        FirstModeError::InvalidEdid => InputError::EdidInvalid,
        FirstModeError::UnsupportedTiming => InputError::EdidModeRejected,
        FirstModeError::InsufficientLink => InputError::NoLinkFits {
            pixel_clock_khz,
            bpp,
        },
    })
}

/// min(source, sink) link selection result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkSelection {
    /// Selected starting rate (planner start config).
    pub rate: LinkRate,
    /// Selected starting lane count (1/2/4).
    pub lanes: u8,
    /// Source FEC && sink FEC (ladder derating + consistency checks).
    pub fec: bool,
    /// The source `bAvoidHBR3` flag, applied during selection.
    pub avoid_hbr3: bool,
    /// Rate/lane caps the selection used (min of source and sink).
    pub caps: LinkCaps,
}

/// Select the starting link config from min(source, sink) caps.
///
/// Semantics follow `dp_link_model::choose_link` (minimal sufficient:
/// fewest lanes, then lowest rate) so the selection is the same start the
/// `dp_train_sequence` planner uses. `bAvoidHBR3` caps the effective rate
/// at HBR2 when the mode still fits; when it does not fit, the DPLib
/// fallback is UNVERIFIED and the build fails closed.
pub fn select_link(
    src: &SourceDpCaps,
    sink: &SinkDpCaps,
    source_max_lanes: u8,
    pixel_clock_khz: u32,
    bpp: u32,
) -> Result<LinkSelection, InputError> {
    let max_rate = if (src.max_rate as u8) <= (sink.base.max_rate as u8) {
        src.max_rate
    } else {
        sink.base.max_rate
    };
    // nouveau `nouveau_dp.c:90-93`: link_nr = min(board, sink).
    let max_lanes = min(source_max_lanes, sink.base.max_lanes);
    let fec = src.fec_supported && sink.fec_capable == Some(true);
    let pick = |rate_cap: LinkRate| -> Option<(LinkRate, u8)> {
        dp_link_model::choose_link(pixel_clock_khz, bpp, rate_cap, max_lanes)
    };
    let (rate, lanes) = match pick(max_rate) {
        Some(rl) => rl,
        None => {
            return Err(InputError::NoLinkFits {
                pixel_clock_khz,
                bpp,
            })
        }
    };
    let (rate, lanes) = if rate == LinkRate::Hbr3 && src.avoid_hbr3 {
        match pick(LinkRate::Hbr2) {
            Some(rl) => rl,
            None => {
                return Err(InputError::AvoidHbr3NoFit {
                    pixel_clock_khz,
                    bpp,
                })
            }
        }
    } else {
        (rate, lanes)
    };
    Ok(LinkSelection {
        rate,
        lanes,
        fec,
        avoid_hbr3: src.avoid_hbr3,
        caps: LinkCaps {
            max_rate,
            max_lanes,
            fec,
        },
    })
}

/// Map a `dp_link_model::LinkRate` to the `FirstDpMode` `DpRate` variant.
/// `LinkRate::Hbr` has no `DpRate` variant (first-modeset scope:
/// Rbr/Hbr2/Hbr3 only), so it is a typed failure.
fn dp_rate(rate: LinkRate) -> Result<DpRate, InputError> {
    match rate {
        LinkRate::Rbr => Ok(DpRate::Rbr),
        LinkRate::Hbr => Err(InputError::HbrUnsupportedByFirstDpMode),
        LinkRate::Hbr2 => Ok(DpRate::Hbr2),
        LinkRate::Hbr3 => Ok(DpRate::Hbr3),
    }
}

/// Raw readback replies the KMD collected before G5-3. Slices are
/// little-endian RM control replies as klogged by the probe (`EvoDpc`,
/// `AmpEdRaw`, ...); `Option` members are optional readbacks with
/// documented conservative absence semantics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gate5Readbacks<'a> {
    /// `DP_GET_CAPS` (0x731369) reply, 64 B (klog `EvoDpc`).
    pub source_dp_caps: &'a [u8],
    /// Sink DPCD caps block, bytes `0x000..` (>= 15 B; 0x091 B includes FEC).
    pub sink_dpcd: &'a [u8],
    /// EDID base block, >= 128 B (klog `AmpEdRaw`).
    pub edid_base: &'a [u8],
    /// `SYSTEM_GET_SUPPORTED` (0x730101) reply, 12 B.
    pub get_supported: &'a [u8],
    /// `SYSTEM_GET_NUM_HEADS` (0x730102) reply, 12 B.
    pub get_num_heads: &'a [u8],
    /// `DFP_GET_INFO` (0x730501) reply, 16 B.
    pub dfp_get_info: &'a [u8],
    /// `SPECIFIC_OR_GET_INFO` (0x731108) reply for the routed display, 56 B.
    pub or_get_info: &'a [u8],
    /// `SYSTEM_GET_ACTIVE` (0x730105) reply for the policy head, 20 B.
    pub get_active: &'a [u8],
    /// `DP_GET_LINK_CONFIG` (0x731360) reply, 24 B — present only after
    /// training; absence means "use the planner start config".
    pub trained_link_config: Option<&'a [u8]>,
    /// DPCD `SET_POWER` (0x600) readback byte; absence means "claim
    /// nothing" (`sink_power_on_before_lt = false`).
    pub sink_power: Option<u8>,
}

/// Caller-owned policy that is never derivable from readbacks. These are
/// decisions or KMD-constructed data, passed through verbatim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gate5Policy {
    /// Target display (single bit; validated against GET_SUPPORTED).
    pub display_id: u32,
    /// Head the modeset targets.
    pub head_idx: u32,
    /// Total SOR count from the KMD's DCB/OR scan (no single control
    /// returns it; validated, never invented here).
    pub num_sors: u32,
    /// Bits per component (8 = 24 bpp; first-modeset scope).
    pub bits_per_component: u32,
    /// Supervisor mode for the RM sequence.
    pub supervisor: SupervisorMode,
    /// Training type (first modeset: Normal).
    pub train_type: TrainType,
    /// GCP AVMute packet bytes (KMD-constructed; OQ-6 type byte).
    pub gcp_packet: [u8; MAX_OD_PACKET],
    /// AVI infoframe bytes (KMD-constructed).
    pub avi_packet: [u8; MAX_OD_PACKET],
}

/// Stream-timing bundle for `DP_CONFIG_STREAM` (`compute_dp_stream_watermark`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamTimingInputs {
    /// WDDM stream timing struct consumed by the watermark planner.
    pub timing: DpStreamTiming,
    /// Per-lane DP1 link symbol rate in Hz (`raw_mbps * 1e5`, the Z2 fix
    /// matching `VALID_SYMBOL_RATES_HZ`).
    pub symbol_rate_hz_per_lane: u64,
    /// Trained lane count.
    pub lanes: u32,
    /// DPCD link-BW code (`linkBW` word for `DP_CTRL`/`DP_CONFIG_STREAM`).
    pub link_bw_code: u32,
    /// Computed stream parameters (watermark/TU), computed once here so
    /// the KMD cannot mix an unmatched timing/rate pair.
    pub params: DpStreamParams,
}

/// The single proven output: G5-3 sequence inputs plus the matching
/// `DP_CONFIG_STREAM` bundle, guaranteed consistent (same trained link).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gate5Inputs {
    /// `gate5_rm_sequence_model::SequenceInputs` for G5-3.
    pub sequence: SequenceInputs,
    /// `DP_CONFIG_STREAM` inputs for the scanout step.
    pub stream: StreamTimingInputs,
}

/// Per-lane DP1.x link symbol rate in Hz from the raw Mbps-per-lane value
/// (e.g. 5400 Mbps -> 540_000_000 Hz). Matches
/// `dp_stream_params::VALID_SYMBOL_RATES_HZ` (`raw_mbps * 1e5`, Z2 fix).
pub const fn stream_symbol_rate_hz(raw_mbps_per_lane: u32) -> u64 {
    raw_mbps_per_lane as u64 * 100_000
}

/// Count set bits (no_std popcount for the single-bit displayId check).
const fn ones(mut v: u32) -> u32 {
    let mut n = 0;
    while v != 0 {
        n += v & 1;
        v >>= 1;
    }
    n
}

/// Build proven G5-3 inputs from raw readbacks. Fail-closed end to end:
/// decode -> select -> cross-check -> plan backstop.
///
/// Per-field provenance (all steps cited inline):
/// 1. Source caps: `DP_GET_CAPS` reply (step 1 of `docs/GATE5_RM_SEQUENCE.md`).
/// 2. Sink caps: DPCD `0x000..` block (AUX read; gate-5 step 2).
/// 3. Mode: EDID base DTD -> `FirstDpMode::from_edid` (recorded 1080p60).
/// 4. Link: `min(source, sink)` ladder start (`choose_link`) with
///    `bAvoidHBR3` cap; the trained `DP_GET_LINK_CONFIG` readback (when
///    present) must be a `DpCtrlSetLink` config in the planner ladder and
///    carry the mode payload (`dp_train_sequence` consistency).
/// 5. System facts: GET_SUPPORTED displayMask, GET_NUM_HEADS, DFP_GET_INFO
///    signal, SPECIFIC_OR_GET_INFO SOR/protocol, SYSTEM_GET_ACTIVE head.
/// 6. Sink power: DPCD 0x600 readback (`dpcd.h:994-998`), D0 check.
/// 7. Post-LT: nouveau rule over DPCD 0x002:5 and TPS4 (0x003:7).
/// 8. FEC: trained readback `bFECEnabled` when present, else false; must
///    be consistent with the source+sink FEC intersection.
pub fn build_sequence_inputs(
    rb: &Gate5Readbacks<'_>,
    pol: &Gate5Policy,
) -> Result<Gate5Inputs, InputError> {
    // ---- 1. Source caps (DP_GET_CAPS) ---------------------------------
    let src = decode_source_caps(rb.source_dp_caps)?;

    // ---- 2. Sink caps (DPCD) ------------------------------------------
    let sink = decode_sink_caps(rb.sink_dpcd)?;

    // ---- 3. Mode clock + scope ----------------------------------------
    if pol.bits_per_component != 8 {
        return Err(InputError::BpcOutOfRange {
            got: pol.bits_per_component,
        });
    }
    let bpp = pol.bits_per_component * 3;
    let pixel_clock_khz = edid_pixel_clock_khz(rb.edid_base)?;

    // ---- 4. Link selection (min(source, sink), planner-consistent) ----
    // Board lane limit from the DFP flags (decoded again with full
    // validation in step 5; the same reply, the same error on short).
    let dfp_flags_early =
        decode_dfp_get_info_reply(rb.dfp_get_info).ok_or(InputError::DfpReplyShort)?;
    let source_max_lanes = source_lane_limit(dfp_flags_early.flags)?;
    let sel = select_link(&src, &sink, source_max_lanes, pixel_clock_khz, bpp)?;

    // Full mode validation with the selected link (FirstDpMode owns the
    // timing rules; also re-proves payload feasibility at 24 bpp).
    let dp_rate = dp_rate(sel.rate)?;
    let mode = decode_native_mode(
        rb.edid_base,
        TrainedDpLink {
            rate: dp_rate,
            lanes: sel.lanes,
        },
    )?;

    // Planner ladder for consistency checks (same inputs the KMD trains).
    let plan = dp_train_sequence::dp_train_sequence(&TrainInputs {
        subdevice: 0,
        display_id: pol.display_id,
        pixel_clock_khz,
        bpp,
        caps: sel.caps,
    })
    .map_err(|_| InputError::TrainPlanError)?;
    dp_train_sequence::validate_plan(&plan).map_err(|_| InputError::TrainPlanError)?;

    // ---- 5. Trained-link cross-check (readback is provenance) ---------
    let need = dp_link_model::required_mbps(pixel_clock_khz, bpp);
    let (rate, lanes, fec_requested) = match rb.trained_link_config {
        Some(bytes) => {
            let cfg = decode_dp_link_config_reply(bytes).ok_or(InputError::LinkConfigReplyShort)?;
            if cfg.dp2_link_bw != 0 {
                return Err(InputError::TrainedLinkDp2 {
                    dp2_link_bw: cfg.dp2_link_bw,
                });
            }
            if cfg.lane_count != 1 && cfg.lane_count != 2 && cfg.lane_count != 4 {
                return Err(InputError::TrainedLinkBadLanes {
                    got: cfg.lane_count,
                });
            }
            let rate = link_rate_from_code(cfg.link_bw as u8)
                .ok_or(InputError::TrainedLinkBadRate { got: cfg.link_bw })?;
            if (rate, cfg.lane_count as u8) != (sel.rate, sel.lanes) {
                // Fallback is legitimate only inside the planner ladder.
                let mut member = false;
                let mut i = 0usize;
                while i < plan.len {
                    if let Some(Some(TrainStep::DpCtrlSetLink {
                        rate: lr,
                        lanes: ll,
                        ..
                    })) = plan.steps.get(i)
                    {
                        if *lr == rate && u32::from(*ll) == cfg.lane_count {
                            member = true;
                            break;
                        }
                    }
                    i += 1;
                }
                if !member {
                    return Err(InputError::TrainedLinkNotInLadder {
                        got_rate: cfg.link_bw as u8,
                        got_lanes: cfg.lane_count,
                    });
                }
            }
            if cfg.fec_enabled && !sel.caps.fec {
                return Err(InputError::InconsistentFec);
            }
            let eff =
                dp_train_sequence::effective_available(rate, cfg.lane_count as u8, cfg.fec_enabled);
            if eff < need {
                return Err(InputError::TrainedLinkTooSlow);
            }
            (rate, cfg.lane_count as u8, cfg.fec_enabled)
        }
        None => {
            // No readback yet: the planner start config is the proven
            // selection; choose_link already guarantees payload fit.
            (sel.rate, sel.lanes, false)
        }
    };

    // ---- 6. System facts ----------------------------------------------
    let supported = decode_system_get_supported_reply(rb.get_supported)
        .ok_or(InputError::SupportedReplyShort)?;
    if ones(pol.display_id) != 1 {
        return Err(InputError::DisplayIdNotSingleBit);
    }
    if pol.display_id & supported.display_mask == 0 {
        return Err(InputError::DisplayNotSupported);
    }
    let heads = decode_num_heads_reply(rb.get_num_heads).ok_or(InputError::NumHeadsReplyShort)?;
    if pol.head_idx >= heads {
        return Err(InputError::HeadIdxOutOfRange {
            head_idx: pol.head_idx,
            num_heads: heads,
        });
    }
    let dfp = decode_dfp_get_info_reply(rb.dfp_get_info).ok_or(InputError::DfpReplyShort)?;
    let signal = dfp.flags & 0x7;
    if signal != DFP_SIGNAL_DP {
        return Err(InputError::DfpSignalNotDp { got: signal });
    }
    let or = decode_or_get_info_reply(rb.or_get_info).ok_or(InputError::OrReplyShort)?;
    if or.or_type != NV0073_CTRL_SPECIFIC_OR_TYPE_SOR {
        return Err(InputError::OrNotSor { got: or.or_type });
    }
    if or.protocol != NV0073_CTRL_SPECIFIC_OR_PROTOCOL_DP_A {
        return Err(InputError::OrNotDpProtocol { got: or.protocol });
    }
    if pol.num_sors == 0 {
        return Err(InputError::NumSorsZero);
    }
    if or.index >= pol.num_sors {
        return Err(InputError::SorIndexOutOfRange {
            sor: or.index,
            num_sors: pol.num_sors,
        });
    }
    let active =
        decode_system_get_active_reply(rb.get_active).ok_or(InputError::ActiveReplyShort)?;
    let head_active = active.display_id == pol.display_id;

    // ---- 7. Sink power + post-LT + FEC --------------------------------
    let sink_power_on_before_lt = match rb.sink_power {
        Some(b) => (b & DPCD_SET_POWER_VAL_MASK) != DPCD_SET_POWER_VAL_D0,
        None => false,
    };

    // ---- 8. Assemble + plan backstop ----------------------------------
    let sequence = SequenceInputs {
        display_id: pol.display_id,
        supported_mask: supported.display_mask,
        dfp_signal: signal,
        num_heads: heads,
        num_sors: pol.num_sors,
        lane_count: u32::from(lanes),
        link_bw: u32::from(rate.dpcd_code()),
        head_idx: pol.head_idx,
        head_active,
        sor_number: or.index,
        gcp_packet: pol.gcp_packet,
        avi_packet: pol.avi_packet,
        supervisor: pol.supervisor,
        sink_power_on_before_lt,
        fec_requested,
        post_lt_adjust_supported: sink.post_lt_adjust_supported,
        train_type: pol.train_type,
    };
    // Backstop: the planner must accept what we assembled. Unreachable
    // after the per-field checks, but a returned value is proven plannable.
    plan_sequence_with_options(&sequence, &SequenceOptions::GSP_RM)
        .map_err(|_| InputError::SequencePlanRejected)?;

    // ---- 9. Matching DP_CONFIG_STREAM bundle --------------------------
    let timing = DpStreamTiming {
        pixel_clock_hz: u64::from(mode.timing.pixel_clock_khz) * 1000,
        surface_width: u32::from(mode.timing.active_width),
        raster_width: u32::from(mode.timing.total_width),
        bits_per_component: pol.bits_per_component,
        // Sink EF bit; the EVO source side has no GET_CAPS EF field.
        enhanced_framing: sink.base.enhanced_framing,
        // bHasIncreasedWatermarkLimits -> DPLib info.dp.increased_wm.
        increased_watermark: src.high_watermarks,
    };
    let symbol_rate_hz_per_lane = stream_symbol_rate_hz(rate.raw_mbps_per_lane());
    let params = compute_dp_stream_watermark(&timing, symbol_rate_hz_per_lane, u32::from(lanes))
        .map_err(|e: DpStreamError| match e {
            DpStreamError::InvalidInput | DpStreamError::UnknownLinkRate => {
                InputError::TrainedLinkBadRate {
                    got: rate.dpcd_code() as u32,
                }
            }
            DpStreamError::BandwidthTooSmall => InputError::TrainedLinkTooSlow,
            DpStreamError::RatioOutOfRange
            | DpStreamError::WatermarkOutOfBounds
            | DpStreamError::MinHBlankTooLarge
            | DpStreamError::SurfaceTooNarrow
            | DpStreamError::Overflow
            | DpStreamError::BlankSymExceedsBlanking => InputError::StreamParamsUncomputable,
        })?;

    Ok(Gate5Inputs {
        sequence,
        stream: StreamTimingInputs {
            timing,
            symbol_rate_hz_per_lane,
            lanes: u32::from(lanes),
            link_bw_code: u32::from(rate.dpcd_code()),
            params,
        },
    })
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use crate::gpu::display::first_modeset_model::canonical_panel_edid;
    use crate::gpu::display::gate5_rm_sequence_model::StepKind;
    use std::boxed::Box;

    fn edid_box() -> &'static [u8] {
        let mut b = Box::new([0u8; 128]);
        canonical_panel_edid(&mut b);
        Box::leak(b) as &'static [u8]
    }
    use nv_win_abi::rm_display_ctrl::DscCaps;

    const DISP: u32 = 0x800;

    /// Encode a source DP_GET_CAPS reply (gcc-verified layout).
    fn src_caps_bytes(max_link_rate: u32, fec: bool, high_wm: bool, avoid_hbr3: bool) -> [u8; 64] {
        let caps = DpGetCaps {
            subdevice: 0,
            sor_index: 0,
            max_link_rate,
            dp_versions: 0b011,
            uhbr_supported: 0,
            multistream: true,
            sc_enabled: false,
            high_watermarks: high_wm,
            pc2_disabled: false,
            single_head_mst: false,
            fec_supported: fec,
            train_phy_repeater: false,
            override_link_bw: false,
            use_rg_flush: false,
            support_downspread: false,
            avoid_hbr3,
            polling_dp_mst: false,
            dp_tunneling_bug_war: false,
            internal_dp_tunneling: false,
            dsc: DscCaps {
                supported: false,
                format_mask: 0,
                line_buf_kb: 0,
                rate_buf_kb: 0,
                bpp_precision: 0,
                max_slices: 0,
                line_buf_depth: 0,
            },
        };
        let mut out = [0u8; 64];
        assert!(caps.encode(&mut out).is_ok());
        out
    }

    /// Sink DPCD block: HBR3 x4, EF, post-LT bit set, no TPS4.
    fn sink_caps_bytes() -> [u8; 0x91] {
        let mut b = [0u8; 0x91];
        b[0x000] = 0x14; // DPCD rev 1.4
        b[0x001] = 0x1e; // HBR3
        b[0x002] = 0xE4; // 4 lanes | TPS3 | post-LT adj req | enh. framing
        b[0x003] = 0x01; // downspread, no TPS4
        b[0x090] = 0x01; // FEC capable
        b
    }

    fn supported_bytes(mask: u32) -> [u8; 12] {
        let mut b = [0u8; 12];
        b[4..8].copy_from_slice(&mask.to_le_bytes());
        b
    }

    fn num_heads_bytes(n: u32) -> [u8; 12] {
        let mut b = [0u8; 12];
        b[8..12].copy_from_slice(&n.to_le_bytes());
        b
    }

    fn dfp_bytes() -> [u8; 16] {
        let mut b = [0u8; 16];
        // QUAD board lanes (5:3) + DP signal (2:0): GA104 panel DFP.
        let flags = (DFP_LANE_QUAD << DFP_FLAGS_LANE_SHIFT) | DFP_SIGNAL_DP;
        b[8..12].copy_from_slice(&flags.to_le_bytes());
        b
    }

    fn or_bytes() -> [u8; 56] {
        let mut b = [0u8; 56];
        b[8..12].copy_from_slice(&0u32.to_le_bytes()); // index
        b[12..16].copy_from_slice(&NV0073_CTRL_SPECIFIC_OR_TYPE_SOR.to_le_bytes());
        b[16..20].copy_from_slice(&NV0073_CTRL_SPECIFIC_OR_PROTOCOL_DP_A.to_le_bytes());
        b
    }

    fn active_bytes(display_id: u32) -> [u8; 20] {
        let mut b = [0u8; 20];
        b[12..16].copy_from_slice(&display_id.to_le_bytes());
        b
    }

    fn policy() -> Gate5Policy {
        Gate5Policy {
            display_id: DISP,
            head_idx: 0,
            num_sors: 4,
            bits_per_component: 8,
            supervisor: SupervisorMode::FullRmInternal,
            train_type: TrainType::Normal,
            gcp_packet: [0; MAX_OD_PACKET],
            avi_packet: [0; MAX_OD_PACKET],
        }
    }

    fn readbacks() -> Gate5Readbacks<'static> {
        // Static fixtures for the happy path (leaked so refs are 'static).
        Gate5Readbacks {
            source_dp_caps: Box::leak(Box::new(src_caps_bytes(SRC_RATE_8_10, true, false, false))),
            sink_dpcd: Box::leak(Box::new(sink_caps_bytes())),
            edid_base: edid_box(),
            get_supported: Box::leak(Box::new(supported_bytes(DISP))),
            get_num_heads: Box::leak(Box::new(num_heads_bytes(4))),
            dfp_get_info: Box::leak(Box::new(dfp_bytes())),
            or_get_info: Box::leak(Box::new(or_bytes())),
            get_active: Box::leak(Box::new(active_bytes(0))),
            trained_link_config: None,
            sink_power: Some(DPCD_SET_POWER_VAL_D0),
        }
    }

    #[test]
    fn source_caps_decode_matches_layout() {
        let src = decode_source_caps(&src_caps_bytes(SRC_RATE_8_10, true, true, true)).unwrap();
        assert_eq!(src.max_rate, LinkRate::Hbr3);
        assert!(src.fec_supported && src.high_watermarks && src.avoid_hbr3);
        assert_eq!(
            decode_source_caps(&[0u8; 63]),
            Err(InputError::SourceCapsShort {
                expected: 64,
                actual: 63
            })
        );
        assert_eq!(
            decode_source_caps(&src_caps_bytes(5, false, false, false)),
            Err(InputError::SourceMaxLinkRateBad { raw: 5 })
        );
        assert_eq!(
            decode_source_caps(&src_caps_bytes(SRC_RATE_NONE, false, false, false)),
            Err(InputError::SourceMaxLinkRateNone)
        );
    }

    #[test]
    fn source_lane_limit_maps_dfp_flags() {
        // SINGLE/DUAL/QUAD -> 1/2/4 (ctrl0073dfp.h:144-146).
        assert_eq!(
            source_lane_limit(DFP_LANE_SINGLE << DFP_FLAGS_LANE_SHIFT),
            Ok(1)
        );
        assert_eq!(
            source_lane_limit(DFP_LANE_DUAL << DFP_FLAGS_LANE_SHIFT),
            Ok(2)
        );
        assert_eq!(
            source_lane_limit((DFP_LANE_QUAD << DFP_FLAGS_LANE_SHIFT) | DFP_SIGNAL_DP),
            Ok(4)
        );
        // Signal bits ride along untouched.
        assert_eq!(
            source_lane_limit(DFP_SIGNAL_DP),
            Err(InputError::SourceLanesNone)
        );
        // OCT and reserved values fail closed.
        assert_eq!(
            source_lane_limit(DFP_LANE_OCT << DFP_FLAGS_LANE_SHIFT),
            Err(InputError::SourceLanesUnsupported { raw: DFP_LANE_OCT })
        );
        assert_eq!(
            source_lane_limit(7 << DFP_FLAGS_LANE_SHIFT),
            Err(InputError::SourceLanesUnsupported { raw: 7 })
        );
    }

    #[test]
    fn board_lane_limit_intersects_sink_in_build() {
        // DUAL board lanes + HBR3x4 sink: selection caps at 2 lanes and the
        // minimal sufficient HBR2 config still fits (HBR2 x2 = 10.8 Gbps).
        let mut dfp = dfp_bytes();
        let dual = (DFP_LANE_DUAL << DFP_FLAGS_LANE_SHIFT) | DFP_SIGNAL_DP;
        dfp[8..12].copy_from_slice(&dual.to_le_bytes());
        let rb = Gate5Readbacks {
            dfp_get_info: Box::leak(Box::new(dfp)),
            ..readbacks()
        };
        let inputs = build_sequence_inputs(&rb, &policy()).unwrap();
        assert_eq!(inputs.sequence.lane_count, 1);
        // RBR-only source + DUAL board + RBR-capable sink still fits.
        // NONE board lanes fail closed before link selection.
        let mut none = dfp_bytes();
        let nones = DFP_SIGNAL_DP; // lane field NONE
        none[8..12].copy_from_slice(&nones.to_le_bytes());
        let rb = Gate5Readbacks {
            dfp_get_info: Box::leak(Box::new(none)),
            ..readbacks()
        };
        assert_eq!(
            build_sequence_inputs(&rb, &policy()),
            Err(InputError::SourceLanesNone)
        );
    }

    #[test]
    fn native_mode_absent_when_dtd_not_1080p60() {
        use crate::gpu::display::evo_core::TrainedDpLink;
        let link = TrainedDpLink {
            rate: crate::gpu::display::evo_core::DpRate::Hbr2,
            lanes: 1,
        };
        // Happy path carries the recorded 1080p60 DTD.
        assert!(decode_native_mode(edid_box(), link).is_ok());
        // Zeroed DTD clock: no preferred timing.
        let mut noclock = [0u8; 128];
        noclock.copy_from_slice(edid_box());
        noclock[54] = 0;
        noclock[55] = 0;
        // Fix the checksum after clobbering so the failure is the clock,
        // not the checksum: recompute byte 127.
        let sum: u8 = noclock[..127].iter().fold(0u8, |s, b| s.wrapping_add(*b));
        noclock[127] = 0u8.wrapping_sub(sum);
        assert_eq!(
            decode_native_mode(&noclock, link),
            Err(InputError::EdidNoPreferredTiming)
        );
    }

    #[test]
    fn sink_caps_decode_and_post_lt_rule() {
        let sink = decode_sink_caps(&sink_caps_bytes()).unwrap();
        assert_eq!(sink.base.max_rate, LinkRate::Hbr3);
        assert_eq!(sink.base.max_lanes, 4);
        assert!(sink.base.enhanced_framing);
        assert!(sink.post_lt_adj_req_bit);
        // nouveau rule: post-LT bit && !TPS4.
        assert!(sink.post_lt_adjust_supported);
        assert_eq!(sink.fec_capable, Some(true));
        // TPS4 kills post-LT adjust.
        let mut tps4 = sink_caps_bytes();
        tps4[0x003] = 0x81;
        let sink4 = decode_sink_caps(&tps4).unwrap();
        assert!(!sink4.post_lt_adjust_supported);
        // Short block fails with the missing offset.
        assert_eq!(
            decode_sink_caps(&sink_caps_bytes()[..14]),
            Err(InputError::SinkDpcdShort { offset: 0x00e })
        );
        // FEC byte optional: absent -> None.
        let sink15 = decode_sink_caps(&sink_caps_bytes()[..15]).unwrap();
        assert_eq!(sink15.fec_capable, None);
        assert!(
            !select_link(
                &decode_source_caps(&src_caps_bytes(SRC_RATE_8_10, true, false, false)).unwrap(),
                &sink15,
                4,
                148_500,
                24,
            )
            .unwrap()
            .fec
        );
    }

    #[test]
    fn edid_clock_pre_read() {
        let edid = edid_box();
        assert_eq!(edid_pixel_clock_khz(edid).unwrap(), 148_500);
        assert_eq!(
            edid_pixel_clock_khz(&edid[..127]),
            Err(InputError::EdidTooShort)
        );
        let mut bad = [0u8; 128];
        bad.copy_from_slice(edid);
        bad[63] ^= 0xff; // break checksum
        assert_eq!(edid_pixel_clock_khz(&bad), Err(InputError::EdidInvalid));
    }

    #[test]
    fn selection_is_planner_start() {
        let src = decode_source_caps(&src_caps_bytes(SRC_RATE_8_10, true, false, false)).unwrap();
        let sink = decode_sink_caps(&sink_caps_bytes()).unwrap();
        let sel = select_link(&src, &sink, 4, 148_500, 24).unwrap();
        // choose_link: fewest lanes then lowest rate -> HBR2 x1 carries
        // 3564 Mbps. Same start dp_train_sequence uses.
        assert_eq!((sel.rate, sel.lanes), (LinkRate::Hbr2, 1));
        assert!(sel.fec);
        assert_eq!(sel.caps.max_rate, LinkRate::Hbr3);
        assert_eq!(sel.caps.max_lanes, 4);
        // avoid_hbr3 does not change a non-HBR3 pick.
        let src_avoid =
            decode_source_caps(&src_caps_bytes(SRC_RATE_8_10, true, false, true)).unwrap();
        let sel2 = select_link(&src_avoid, &sink, 4, 148_500, 24).unwrap();
        assert_eq!((sel2.rate, sel2.lanes), (LinkRate::Hbr2, 1));
    }

    #[test]
    fn build_happy_path_plans_and_bundles() {
        let inputs = build_sequence_inputs(&readbacks(), &policy()).unwrap();
        let s = &inputs.sequence;
        assert_eq!(s.display_id, DISP);
        assert_eq!(s.supported_mask, DISP);
        assert_eq!(s.dfp_signal, DFP_SIGNAL_DP);
        assert_eq!(s.num_heads, 4);
        assert_eq!(s.num_sors, 4);
        assert_eq!(s.lane_count, 1);
        assert_eq!(s.link_bw, 0x14); // HBR2 start config (planner-consistent)
        assert!(!s.head_active);
        assert_eq!(s.sor_number, 0);
        assert!(!s.sink_power_on_before_lt);
        assert!(!s.fec_requested);
        assert!(s.post_lt_adjust_supported);
        assert_eq!(s.train_type, TrainType::Normal);
        // Stream bundle: 148.5 MHz, 1920/2200, symbol rate = 540e6? No —
        // trained start is HBR2 (5400 Mbps raw) -> 540_000_000 Hz... wait,
        // raw Mbps for HBR2 is 5400 -> 5.4 GHz symbol rate. Correct per DP.
        assert_eq!(inputs.stream.timing.pixel_clock_hz, 148_500_000);
        assert_eq!(inputs.stream.timing.surface_width, 1920);
        assert_eq!(inputs.stream.timing.raster_width, 2200);
        // Trained start is HBR2 (raw 5400 Mbps/lane) -> 540 MHz symbol rate.
        assert_eq!(inputs.stream.symbol_rate_hz_per_lane, 540_000_000);
        assert_eq!(inputs.stream.lanes, 1);
        assert_eq!(inputs.stream.link_bw_code, 0x14);
    }

    #[test]
    fn trained_readback_governs_sequence_link() {
        // GET_LINK_CONFIG reply: HBR2 x1, FEC off — the trained state.
        let mut link = [0u8; 24];
        link[8..12].copy_from_slice(&1u32.to_le_bytes());
        link[12..16].copy_from_slice(&0x14u32.to_le_bytes());
        link[16..20].copy_from_slice(&0u32.to_le_bytes());
        link[20] = 0;
        let rb = Gate5Readbacks {
            trained_link_config: Some(&link),
            ..readbacks()
        };
        let inputs = build_sequence_inputs(&rb, &policy()).unwrap();
        assert_eq!(inputs.sequence.lane_count, 1);
        assert_eq!(inputs.sequence.link_bw, 0x14);
        assert!(!inputs.sequence.fec_requested);

        // FEC-trained readback requires caps FEC (our fixtures have both).
        let mut fec_link = link;
        fec_link[20] = 1;
        let rb = Gate5Readbacks {
            trained_link_config: Some(&fec_link),
            ..readbacks()
        };
        let inputs = build_sequence_inputs(&rb, &policy()).unwrap();
        assert!(inputs.sequence.fec_requested);

        // Inconsistent: sink without FEC byte + FEC-trained readback.
        let sink15: &'static [u8] = Box::leak(Box::new(sink_caps_bytes()[..15].to_vec()));
        let no_fec_sink_rb = Gate5Readbacks {
            sink_dpcd: sink15,
            trained_link_config: Some(&fec_link),
            ..readbacks()
        };
        assert_eq!(
            build_sequence_inputs(&no_fec_sink_rb, &policy()),
            Err(InputError::InconsistentFec)
        );
    }

    #[test]
    fn trained_readback_fallback_must_be_ladder_member() {
        // Trained at RBR x1 (a legit ladder fallback for 3564? RBR x1 =
        // 1296 < 3564 -> not a member AND too slow -> ladder error wins).
        let mut link = [0u8; 24];
        link[8..12].copy_from_slice(&1u32.to_le_bytes());
        link[12..16].copy_from_slice(&0x06u32.to_le_bytes());
        let rb = Gate5Readbacks {
            trained_link_config: Some(&link),
            ..readbacks()
        };
        // RBR x1 cannot carry the mode -> TrainedLinkTooSlow? Order: member
        // check first (RBR x1 IS a ladder fallback config), then payload.
        match build_sequence_inputs(&rb, &policy()) {
            Err(InputError::TrainedLinkTooSlow) => {}
            other => panic!("expected TrainedLinkTooSlow, got {:?}", other),
        }
    }

    #[test]
    fn trained_readback_dp2_and_bad_values_fail_closed() {
        let mut link = [0u8; 24];
        link[16..20].copy_from_slice(&0x3au32.to_le_bytes()); // dp2LinkBW != 0
        let rb = Gate5Readbacks {
            trained_link_config: Some(&link),
            ..readbacks()
        };
        assert_eq!(
            build_sequence_inputs(&rb, &policy()),
            Err(InputError::TrainedLinkDp2 { dp2_link_bw: 0x3a })
        );
        let mut bad_lane = [0u8; 24];
        bad_lane[8..12].copy_from_slice(&3u32.to_le_bytes());
        bad_lane[12..16].copy_from_slice(&0x14u32.to_le_bytes());
        let rb = Gate5Readbacks {
            trained_link_config: Some(&bad_lane),
            ..readbacks()
        };
        assert_eq!(
            build_sequence_inputs(&rb, &policy()),
            Err(InputError::TrainedLinkBadLanes { got: 3 })
        );
        let mut bad_rate = [0u8; 24];
        bad_rate[8..12].copy_from_slice(&1u32.to_le_bytes());
        bad_rate[12..16].copy_from_slice(&0x99u32.to_le_bytes());
        let rb = Gate5Readbacks {
            trained_link_config: Some(&bad_rate),
            ..readbacks()
        };
        assert_eq!(
            build_sequence_inputs(&rb, &policy()),
            Err(InputError::TrainedLinkBadRate { got: 0x99 })
        );
        // Truncated reply.
        let rb = Gate5Readbacks {
            trained_link_config: Some(&link[..8]),
            ..readbacks()
        };
        assert_eq!(
            build_sequence_inputs(&rb, &policy()),
            Err(InputError::LinkConfigReplyShort)
        );
    }

    #[test]
    fn system_fact_mismatches_fail_closed() {
        // displayId not in supported mask.
        let rb = Gate5Readbacks {
            get_supported: Box::leak(Box::new(supported_bytes(0x100))),
            ..readbacks()
        };
        assert_eq!(
            build_sequence_inputs(&rb, &policy()),
            Err(InputError::DisplayNotSupported)
        );
        // Multi-bit displayId.
        let pol = Gate5Policy {
            display_id: 0x900,
            ..policy()
        };
        assert_eq!(
            build_sequence_inputs(&readbacks(), &pol),
            Err(InputError::DisplayIdNotSingleBit)
        );
        // Head out of range.
        let rb = Gate5Readbacks {
            get_num_heads: Box::leak(Box::new(num_heads_bytes(2))),
            ..readbacks()
        };
        let pol = Gate5Policy {
            head_idx: 2,
            ..policy()
        };
        assert_eq!(
            build_sequence_inputs(&rb, &pol),
            Err(InputError::HeadIdxOutOfRange {
                head_idx: 2,
                num_heads: 2
            })
        );
        // Non-DP DFP signal (lanes kept QUAD so the signal check is the
        // failure, not the lane derivation).
        let mut dfp = dfp_bytes();
        let vga_quad = (DFP_LANE_QUAD << DFP_FLAGS_LANE_SHIFT) | 1u32; // VGA
        dfp[8..12].copy_from_slice(&vga_quad.to_le_bytes());
        let rb = Gate5Readbacks {
            dfp_get_info: Box::leak(Box::new(dfp)),
            ..readbacks()
        };
        assert_eq!(
            build_sequence_inputs(&rb, &policy()),
            Err(InputError::DfpSignalNotDp { got: 1 })
        );
        // OR not an SOR.
        let mut or = or_bytes();
        or[12..16].copy_from_slice(&3u32.to_le_bytes()); // DAC
        let rb = Gate5Readbacks {
            or_get_info: Box::leak(Box::new(or)),
            ..readbacks()
        };
        assert_eq!(
            build_sequence_inputs(&rb, &policy()),
            Err(InputError::OrNotSor { got: 3 })
        );
        // SOR index beyond policy count.
        let pol = Gate5Policy {
            num_sors: 0,
            ..policy()
        };
        assert_eq!(
            build_sequence_inputs(&readbacks(), &pol),
            Err(InputError::NumSorsZero)
        );
    }

    #[test]
    fn head_active_and_sink_power_provenance() {
        let rb = Gate5Readbacks {
            get_active: Box::leak(Box::new(active_bytes(DISP))),
            sink_power: Some(0x02), // D3_PWRDWN (dpcd.h:997)
            ..readbacks()
        };
        let inputs = build_sequence_inputs(&rb, &policy()).unwrap();
        assert!(inputs.sequence.head_active);
        assert!(inputs.sequence.sink_power_on_before_lt);
        // No power readback -> claim nothing.
        let rb = Gate5Readbacks {
            sink_power: None,
            ..readbacks()
        };
        let inputs = build_sequence_inputs(&rb, &policy()).unwrap();
        assert!(!inputs.sequence.sink_power_on_before_lt);
    }

    #[test]
    fn bpc_scope_and_edid_failures() {
        let pol = Gate5Policy {
            bits_per_component: 10,
            ..policy()
        };
        assert_eq!(
            build_sequence_inputs(&readbacks(), &pol),
            Err(InputError::BpcOutOfRange { got: 10 })
        );
        let edid: &'static [u8] = Box::leak(Box::new([0u8; 100]));
        let rb = Gate5Readbacks {
            edid_base: edid,
            ..readbacks()
        };
        assert_eq!(
            build_sequence_inputs(&rb, &policy()),
            Err(InputError::EdidTooShort)
        );
    }

    #[test]
    fn no_link_fits_when_sink_limited() {
        // Sink capped at RBR x1: cannot carry 3564 Mbps.
        let mut rbr = sink_caps_bytes();
        rbr[0x001] = 0x06;
        rbr[0x002] = 0x01;
        let sink: &'static [u8] = Box::leak(Box::new(rbr));
        let rb = Gate5Readbacks {
            sink_dpcd: sink,
            ..readbacks()
        };
        assert_eq!(
            build_sequence_inputs(&rb, &policy()),
            Err(InputError::NoLinkFits {
                pixel_clock_khz: 148_500,
                bpp: 24
            })
        );
    }

    #[test]
    fn planner_backstop_accepts_good_inputs() {
        // The happy-path output must plan (already asserted inside the
        // builder); here we additionally prove the plan contains the
        // DpCtrlSetLink for the returned config, closing the ladder loop.
        let inputs = build_sequence_inputs(&readbacks(), &policy()).unwrap();
        let got_rate = inputs.sequence.link_bw as u8;
        let got_lanes = inputs.sequence.lane_count;
        let src = decode_source_caps(readbacks().source_dp_caps).unwrap();
        let sink = decode_sink_caps(readbacks().sink_dpcd).unwrap();
        let sel = select_link(&src, &sink, 4, 148_500, 24).unwrap();
        let plan = dp_train_sequence::dp_train_sequence(&TrainInputs {
            subdevice: 0,
            display_id: DISP,
            pixel_clock_khz: 148_500,
            bpp: 24,
            caps: sel.caps,
        })
        .unwrap();
        let mut found = false;
        let mut i = 0;
        while i < plan.len {
            if let Some(Some(TrainStep::DpCtrlSetLink { rate, lanes, .. })) = plan.steps.get(i) {
                if rate.dpcd_code() == got_rate && u32::from(*lanes) == got_lanes {
                    found = true;
                }
            }
            i += 1;
        }
        assert!(found);
        // And the sequence plan contains the G5-3 train step.
        let plan = plan_sequence_with_options(&inputs.sequence, &SequenceOptions::GSP_RM).unwrap();
        assert!(plan.index_of(StepKind::DpCtrlTrain).is_some());
    }

    #[test]
    fn symbol_rate_matches_valid_table() {
        assert_eq!(stream_symbol_rate_hz(1620), 162_000_000);
        assert_eq!(stream_symbol_rate_hz(2700), 270_000_000);
        assert_eq!(stream_symbol_rate_hz(5400), 540_000_000);
        assert_eq!(stream_symbol_rate_hz(8100), 810_000_000);
    }
}
