//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` offline rehearsal of the
//! first real-panel modeset (gate 5): one deterministic composition of the
//! existing display models for displayId `0x800` (DP-A), an HBR3-capable
//! sink, an EDID-native 1920x1080@60 mode, an untrained link, and no active
//! head after reset.
//!
//! Pipeline, in the exact order the KMD lead mirrors against guest klog:
//! `head_readback` decode (`SYSTEM_GET_ACTIVE` / connect state / OR+DFP
//! info) -> `edid` + `mode_list` (pick 1920x1080@60) -> `rm_display_ctrl`
//! codecs + `dp_train_sequence` planner executed against an in-model
//! scripted DPCD sink -> deny-by-default `hw_gate` -> G5-2
//! `evo_method_stream::encode_1080p60` owner/Core/Window method arrays ->
//! `present_model` latch. No step performs
//! I/O; every step lands in a bounded [`Trace`] tagged read-only, mutating,
//! decision, or rollback, with the expected readback in `expected`, so the
//! trace is byte-comparable against a guest run.
//!
//! Fail-closed rules: the EVO UPDATE pair is never planned until training
//! reads back trained *and* aligned (`ExpectTrained`), the trained payload
//! covers the mode, and `hw_gate::evaluate_gate` allows the kick. Any
//! abort appends reverse-order rollback steps (EVO teardown, then AUX
//! power D3, then link-config clear) for exactly the mutating prefix that
//! ran. Evidence: `[A]` static composition only; tests `[V]` offline.

use super::dp_stream_params::{compute_dp_stream_watermark, DpStreamTiming};
use super::{
    dp_link_model::{self, LinkRate},
    dp_train_sequence::{self, FallbackTarget, LinkCaps, TrainConfig, TrainInputs, TrainStep},
    edid,
    evo_core::{self, DpRate, FirstDpMode, Generation, TrainedDpLink},
    evo_window, head_readback as hr,
    mode_list::{self, Mode},
    present_model::{FlipRequest, InterruptKind, PresentFormat, Presenter},
    scanout_plan::ScanoutArch,
    vblank_notify_model::{NotifyOp, VblankNotifyChain},
};
use super::{
    evo_channel_model::{IsoCtxDma, NotifierCtxDma},
    evo_method_stream::{
        self, DpProtocol, FirstModeset as StreamFirstModeset, NotifierSlot as StreamNotifier,
        Route, WindowOwnership,
    },
    gate5_rm_sequence_model::{
        self, DpConfigStreamParams, Gate as RmGate, SequenceInputs, SupervisorMode, TrainType,
    },
    gate5_rollback_model::{self, ForwardFailure, ForwardStep, RollbackConfig},
};
use crate::gpu::vram_vaspace_model::{
    AllocationHandle, PhysicalSegmentKind, ScanoutAlloc, ScanoutGeometry, ScanoutLayout,
};
use crate::hw_gate::{self, GateDecision, GateInputs};
use nv_win_abi::rm_display_ctrl;
use nv_win_abi::rm_display_ctrl::{DpAuxchCtrl, DpCtrl, DpGetLinkConfig};
use nv_win_abi::Wire;

/// DisplayId of the panel connector under rehearsal (DP-A).
pub const PANEL_DISPLAY_ID: u32 = 0x800;
/// Native mode the rehearsal must pick from the EDID mode list.
pub const TARGET_WIDTH: u32 = 1920;
pub const TARGET_HEIGHT: u32 = 1080;
pub const TARGET_REFRESH_HZ: u32 = 60;
/// Max trace steps (bounded; the happy path uses well under half).
pub const MAX_TRACE_STEPS: usize = 128;
/// Requested `hw_gate` slot for the first display-engine kick.
pub const GATE_SLOT: u8 = 0;
/// Ladder slot for gate 4a (AUX training only; requested before gate 5).
pub const GATE4A_SLOT: u8 = 4;

/// Pipeline stage of a trace step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    HeadReadback,
    EdidMode,
    LinkTraining,
    EvoBringup,
    HwGate,
    Present,
    Rollback,
    /// Explicit gate-ladder rows (gate 4a -> gate 5 -> hardware vsync).
    GateLadder,
}

impl Stage {
    pub const fn code(self) -> u32 {
        match self {
            Self::HeadReadback => 0,
            Self::EdidMode => 1,
            Self::LinkTraining => 2,
            Self::EvoBringup => 3,
            Self::HwGate => 4,
            Self::Present => 5,
            Self::Rollback => 6,
            Self::GateLadder => 7,
        }
    }
}

/// Read-only vs mutating vs decision vs rollback, for klog comparison.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepTag {
    ReadOnly,
    Mutating,
    Decision,
    Rollback,
}

impl StepTag {
    pub const fn code(self) -> u32 {
        match self {
            Self::ReadOnly => 0,
            Self::Mutating => 1,
            Self::Decision => 2,
            Self::Rollback => 3,
        }
    }
}

/// One ordered rehearsal action (RM control, AUX/DPCD op, EVO step, gate,
/// or present op).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraceAction {
    SystemGetActive,
    SystemGetConnectState,
    SpecificOrGetInfo,
    DfpGetInfo,
    EdidParse,
    ModePick,
    AuxReadCaps,
    AuxPowerD0,
    AuxWriteLinkConfig,
    DpCtrlSetLink,
    ClockRecovery,
    ChannelEq,
    ExpectTrainedReadback,
    TrainingFallback,
    TrainingAbort,
    EvoValidateClasses,
    EvoAllocRootCaps,
    EvoRegisterPushBuffers,
    EvoAllocChannels,
    EvoArmNotifiers,
    HwGateEvaluate,
    EvoPlanScanout,
    EvoPublishCoreInterlocked,
    EvoPublishWindowInterlocked,
    PresentQueueFlip,
    PresentVblankLatch,
    PresentSetVisible,
    RollbackEvoTeardown,
    RollbackAuxPowerD3,
    RollbackClearLinkConfig,
    Gate4aBegin,
    Gate4aTrained,
    Gate5Begin,
    HeadArm,
    HardwareVblankNotify,
    SoftwareTickIgnored,
}

impl TraceAction {
    pub const fn code(self) -> u32 {
        match self {
            Self::SystemGetActive => 0,
            Self::SystemGetConnectState => 1,
            Self::SpecificOrGetInfo => 2,
            Self::DfpGetInfo => 3,
            Self::EdidParse => 4,
            Self::ModePick => 5,
            Self::AuxReadCaps => 6,
            Self::AuxPowerD0 => 7,
            Self::AuxWriteLinkConfig => 8,
            Self::DpCtrlSetLink => 9,
            Self::ClockRecovery => 10,
            Self::ChannelEq => 11,
            Self::ExpectTrainedReadback => 12,
            Self::TrainingFallback => 13,
            Self::TrainingAbort => 14,
            Self::EvoValidateClasses => 15,
            Self::EvoAllocRootCaps => 16,
            Self::EvoRegisterPushBuffers => 17,
            Self::EvoAllocChannels => 18,
            Self::EvoArmNotifiers => 19,
            Self::HwGateEvaluate => 20,
            Self::EvoPlanScanout => 21,
            Self::EvoPublishCoreInterlocked => 22,
            Self::EvoPublishWindowInterlocked => 23,
            Self::PresentQueueFlip => 24,
            Self::PresentVblankLatch => 25,
            Self::PresentSetVisible => 26,
            Self::RollbackEvoTeardown => 27,
            Self::RollbackAuxPowerD3 => 28,
            Self::RollbackClearLinkConfig => 29,
            Self::Gate4aBegin => 30,
            Self::Gate4aTrained => 31,
            Self::Gate5Begin => 32,
            Self::HeadArm => 33,
            Self::HardwareVblankNotify => 34,
            Self::SoftwareTickIgnored => 35,
        }
    }
}

/// One trace row: `detail` is the step payload (mask, rate code, method-word
/// digest, ...), `expected` is the readback the KMD must observe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TraceStep {
    pub stage: Stage,
    pub action: TraceAction,
    pub tag: StepTag,
    pub detail: u32,
    pub expected: u32,
}

/// Bounded ordered trace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trace {
    pub steps: [Option<TraceStep>; MAX_TRACE_STEPS],
    pub len: usize,
}

impl Trace {
    pub const fn empty() -> Self {
        Self {
            steps: [None; MAX_TRACE_STEPS],
            len: 0,
        }
    }

    pub fn push(&mut self, step: TraceStep) -> bool {
        if self.len >= MAX_TRACE_STEPS {
            return false;
        }
        match self.steps.get_mut(self.len) {
            Some(slot) => {
                *slot = Some(step);
                self.len += 1;
                true
            }
            None => false,
        }
    }

    pub fn get(&self, idx: usize) -> Option<TraceStep> {
        if idx >= MAX_TRACE_STEPS {
            return None;
        }
        match self.steps.get(idx) {
            Some(s) => *s,
            None => None,
        }
    }

    pub fn contains(&self, action: TraceAction) -> bool {
        let mut i = 0;
        // Clamp to storage capacity: slots past MAX_TRACE_STEPS read as
        // None in get(), so an over-large hand-built len must not spin.
        while i < self.len.min(MAX_TRACE_STEPS) {
            match self.get(i) {
                Some(s) if s.action == action => return true,
                _ => {}
            }
            i += 1;
        }
        false
    }

    pub fn count(&self, action: TraceAction) -> usize {
        let mut n = 0usize;
        let mut i = 0;
        while i < self.len.min(MAX_TRACE_STEPS) {
            match self.get(i) {
                Some(s) if s.action == action => n += 1,
                _ => {}
            }
            i += 1;
        }
        n
    }
}

/// Stable byte encoding of a trace (5 LE words per step) for digests and
/// byte-compare against guest klog captures.
pub fn encode_trace(trace: &Trace, out: &mut [u8]) -> usize {
    let mut pos = 0usize;
    let mut i = 0;
    while i < trace.len {
        match trace.get(i) {
            Some(s) => {
                pos = push_word(out, pos, s.stage.code());
                pos = push_word(out, pos, s.action.code());
                pos = push_word(out, pos, s.tag.code());
                pos = push_word(out, pos, s.detail);
                pos = push_word(out, pos, s.expected);
            }
            None => break,
        }
        i += 1;
    }
    pos
}

fn push_word(out: &mut [u8], pos: usize, v: u32) -> usize {
    if pos.saturating_add(4) > out.len() {
        return pos;
    }
    match out.get_mut(pos..pos.saturating_add(4)) {
        Some(slot) => {
            let b = v.to_le_bytes();
            let mut i = 0;
            while i < 4 {
                if let (Some(d), Some(s)) = (slot.get_mut(i), b.get(i)) {
                    *d = *s;
                }
                i += 1;
            }
            pos + 4
        }
        None => pos,
    }
}

/// FNV-1a 64 over the encoded trace. Pure and allocation-free.
pub fn trace_digest(trace: &Trace) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut i = 0;
    // Clamp to storage capacity (see Trace::contains).
    while i < trace.len.min(MAX_TRACE_STEPS) {
        if let Some(s) = trace.get(i) {
            hash = fnv_word(hash, s.stage.code());
            hash = fnv_word(hash, s.action.code());
            hash = fnv_word(hash, s.tag.code());
            hash = fnv_word(hash, s.detail);
            hash = fnv_word(hash, s.expected);
        }
        i += 1;
    }
    hash
}

fn fnv_word(mut hash: u64, v: u32) -> u64 {
    let b = v.to_le_bytes();
    let mut i = 0;
    while i < 4 {
        if let Some(&byte) = b.get(i) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        i += 1;
    }
    hash
}

/// Per-step fault injection (exactly one fault per run).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaultPoint {
    None,
    /// `SYSTEM_GET_ACTIVE` reply buffer arrives short.
    ReadbackShort,
    /// Connect-state mask has no bit for the panel head.
    NotConnected,
    /// EDID checksum byte is corrupted before parsing.
    EdidCorrupt,
    /// Mode search is forced to a mode the panel does not offer.
    ModeMissing,
    /// AUX writes are NACKed by the sink.
    AuxNack,
    /// AUX reads time out.
    AuxTimeout,
    /// Scanout surface address is zeroed at the EVO plan step.
    EvoPlanInvalid,
    /// `hw_gate` opt-in is stripped at the gate step.
    HwGateDeny,
    /// Present pitch is zeroed at the present step.
    PresentBadPitch,
}

/// Why a rehearsal aborted (KMD maps these to its own status surface).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AbortReason {
    ReadbackShort,
    NotConnected,
    BadOrProtocol,
    DfpNotDp,
    EdidInvalid,
    ModeNotFound,
    AuxNack,
    AuxTimeout,
    BadTrainPlan,
    TrainingExhausted,
    LinkConfigMismatch,
    NotAligned,
    InsufficientPayload,
    HwGateDenied,
    EvoPlanFailed,
    EvoInterlockFailed,
    PresentFailed,
}

/// Terminal rehearsal outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Complete,
    Aborted { stage: Stage, reason: AbortReason },
}

/// Rehearsal inputs. [`ModesetConfig::panel_default`] is the real-panel
/// fixture with the deny-by-default gate (no opt-in): a happy-path run
/// must set `opt_in_present` explicitly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModesetConfig {
    pub subdevice: u32,
    pub display_id: u32,
    pub head: u32,
    pub sor: u8,
    pub sor_protocol: u8,
    pub window: u8,
    pub generation: Generation,
    pub caps: LinkCaps,
    pub bpp: u32,
    pub opt_in_present: bool,
    pub boot_kicks: u32,
    pub prev_boot_abrupt: bool,
    pub ack_crash: bool,
    pub surface_gpu_va: u64,
    pub surface_pitch_bytes: u32,
    pub context_dma_iso: u32,
    pub context_dma_base: u64,
    pub present_id: u64,
    pub fault: FaultPoint,
}

impl ModesetConfig {
    pub const fn panel_default() -> Self {
        Self {
            subdevice: 0,
            display_id: PANEL_DISPLAY_ID,
            head: 0,
            sor: 0,
            sor_protocol: 8,
            window: 0,
            generation: Generation::Ampere,
            caps: LinkCaps {
                max_rate: LinkRate::Hbr3,
                max_lanes: 4,
                fec: false,
            },
            bpp: 24,
            opt_in_present: false,
            boot_kicks: 0,
            prev_boot_abrupt: false,
            ack_crash: false,
            surface_gpu_va: 0x1000_2000,
            surface_pitch_bytes: 7680,
            context_dma_iso: 0xbeef_0001,
            context_dma_base: 0x1000_0000,
            present_id: 1,
            fault: FaultPoint::None,
        }
    }

    /// Panel default plus the explicit operator opt-in the gate requires.
    pub const fn panel_opted_in() -> Self {
        let mut c = Self::panel_default();
        c.opt_in_present = true;
        c
    }

    pub const fn arch(self) -> ScanoutArch {
        match self.generation {
            Generation::Ampere => ScanoutArch::Ampere {
                context_dma_iso: self.context_dma_iso,
                context_dma_base: self.context_dma_base,
            },
            Generation::Blackwell => ScanoutArch::Blackwell { aperture: 0xc },
        }
    }
}

impl Default for ModesetConfig {
    fn default() -> Self {
        Self::panel_default()
    }
}

/// Scripted panel behaviour for the DPCD sink.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SinkScenario {
    /// Clock recovery and channel EQ both complete at the first config.
    Success,
    /// Clock recovery fails until the rate drops to HBR or below
    /// (CR-fail-then-lower-rate), then trains.
    CrFailThenLowerRate,
    /// Clock recovery completes; channel EQ never completes.
    EqFail,
    /// Neither CR nor EQ ever completes (sink never trains).
    NeverTrains,
    /// CR/EQ report done, but the link-config readback disagrees.
    LyingLinkConfig,
}

/// AUX-channel failure mode of the sink.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuxFailure {
    None,
    NackOnWrite,
    TimeoutOnRead,
}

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

fn put_u32_le(out: &mut [u8], off: usize, v: u32) -> bool {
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

/// Rehearsal report: outcome, trained link, picked mode, gate result,
/// present progress, rollback count, and the full trace + digest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModesetReport {
    pub outcome: Outcome,
    pub trace: Trace,
    pub trace_digest: u64,
    pub trained: Option<TrainConfig>,
    pub mode: Option<Mode>,
    pub gate_decision: GateDecision,
    pub gate_new_counter: u32,
    pub core_dwords: usize,
    pub window_dwords: usize,
    pub vblank: u32,
    pub rollback_len: usize,
    /// True only for the gate-4a training-only stop (no EVO emitted).
    pub stopped_after_training: bool,
}

impl ModesetReport {
    pub const fn complete(&self) -> bool {
        matches!(self.outcome, Outcome::Complete)
    }
}

fn step(
    trace: &mut Trace,
    stage: Stage,
    action: TraceAction,
    tag: StepTag,
    detail: u32,
    expected: u32,
) {
    let _ = trace.push(TraceStep {
        stage,
        action,
        tag,
        detail,
        expected,
    });
}

/// Reverse-order rollback for exactly the mutating prefix that ran:
/// EVO teardown first (if any EVO step ran), then AUX power D3 (if the
/// sink was powered), then link-config clear (if a config was written).
fn rollback(trace: &mut Trace, evo_ran: bool, powered: bool, configured: bool) -> usize {
    let mut n = 0usize;
    if evo_ran {
        step(
            trace,
            Stage::Rollback,
            TraceAction::RollbackEvoTeardown,
            StepTag::Rollback,
            2,
            0,
        );
        n += 1;
    }
    if powered {
        step(
            trace,
            Stage::Rollback,
            TraceAction::RollbackAuxPowerD3,
            StepTag::Rollback,
            dp_link_model::DPCD_SET_POWER as u32,
            u32::from(dp_link_model::DPCD_SET_POWER_D3),
        );
        n += 1;
    }
    if configured {
        step(
            trace,
            Stage::Rollback,
            TraceAction::RollbackClearLinkConfig,
            StepTag::Rollback,
            dp_link_model::DPCD_LINK_BW_SET as u32,
            0,
        );
        n += 1;
    }
    n
}

fn rate_code(rate: LinkRate) -> u32 {
    u32::from(rate.dpcd_code())
}

fn lane_code(lanes: u8) -> u32 {
    match lanes {
        1 => 0x1,
        2 => 0x2,
        4 => 0x4,
        _ => 0,
    }
}

/// Synthetic recorded guest replies for the head-readback stage. Built
/// with the real encoders, then decoded with the real decoders in
/// `run_modeset_with_edid`; faults mutate the buffers before decoding.
struct PanelReplies {
    active_ok: bool,
    active_display_id: u32,
    connected: bool,
    or_protocol: u32,
    dfp_flags: u32,
}

fn panel_replies(cfg: &ModesetConfig) -> PanelReplies {
    let mut buf = [0u8; 56];
    // SYSTEM_GET_ACTIVE reply: display_id field at 12 (0 = no active
    // head after reset), stale SOR index at 16.
    let req = hr::SystemGetActiveReq {
        subdevice: cfg.subdevice,
        head: cfg.head,
        flags: 0,
    };
    let _ = hr::encode_system_get_active(&req, &mut buf);
    let active_display_id = match hr::decode_system_get_active_reply(&buf) {
        Some(r) => r.display_id,
        None => 0,
    };
    // CONNECT_STATE reply: display mask at 8.
    let mask = if cfg.fault == FaultPoint::NotConnected {
        0
    } else {
        1u32 << cfg.head.min(31)
    };
    let _ = hr::encode_connect_state(
        cfg.subdevice,
        hr::CONNECT_STATE_FLAGS_CACHED_NO_DDC,
        mask,
        &mut buf,
    );
    let connected = match hr::decode_connect_state_reply(&buf) {
        Some(r) => r.display_mask & (1u32 << cfg.head.min(31)) != 0,
        None => false,
    };
    // SPECIFIC_OR_GET_INFO reply: protocol at 16 (8 = DP scope value used
    // by the scanout encoder golden).
    for slot in buf.iter_mut() {
        *slot = 0;
    }
    let or_req = hr::OrGetInfoReq {
        subdevice: cfg.subdevice,
        display_id: cfg.display_id,
    };
    let _ = hr::encode_or_get_info_req(&or_req, &mut buf);
    let _ = put_u32_le(&mut buf, 16, cfg.sor_protocol as u32);
    let or_protocol = match hr::decode_or_get_info_reply(&buf) {
        Some(r) => r.protocol,
        None => 0,
    };
    // DFP_GET_INFO reply: flags at 8 (signal DP = 3), UHBR flag at 12.
    for slot in buf.iter_mut() {
        *slot = 0;
    }
    let dfp_req = hr::DfpGetInfoReq {
        subdevice: cfg.subdevice,
        display_id: cfg.display_id,
    };
    let _ = hr::encode_dfp_get_info_req(&dfp_req, &mut buf);
    let _ = put_u32_le(&mut buf, 8, 0x3);
    let _ = put_u32_le(&mut buf, 12, 1);
    let dfp_flags = match hr::decode_dfp_get_info_reply(&buf) {
        Some(r) => r.flags,
        None => 0,
    };
    PanelReplies {
        active_ok: active_display_id == 0 || active_display_id == cfg.display_id,
        active_display_id,
        connected,
        or_protocol,
        dfp_flags,
    }
}

/// RAII-free abort helper: appends rollback rows and freezes the report.
struct Run<'a> {
    _cfg: &'a ModesetConfig,
    trace: Trace,
    trained: Option<TrainConfig>,
    mode: Option<Mode>,
    gate_decision: GateDecision,
    gate_new_counter: u32,
    core_dwords: usize,
    window_dwords: usize,
    vblank: u32,
    evo_ran: bool,
    powered: bool,
    configured: bool,
    stopped_after_training: bool,
}

impl<'a> Run<'a> {
    fn new(cfg: &'a ModesetConfig) -> Self {
        Self {
            _cfg: cfg,
            trace: Trace::empty(),
            trained: None,
            mode: None,
            gate_decision: GateDecision::Deny(hw_gate::DenyReason::NoOptIn),
            gate_new_counter: cfg.boot_kicks,
            core_dwords: 0,
            window_dwords: 0,
            vblank: 0,
            evo_ran: false,
            powered: false,
            configured: false,
            stopped_after_training: false,
        }
    }

    fn abort(&mut self, stage: Stage, reason: AbortReason) -> ModesetReport {
        let rb = rollback(&mut self.trace, self.evo_ran, self.powered, self.configured);
        ModesetReport {
            outcome: Outcome::Aborted { stage, reason },
            trace_digest: trace_digest(&self.trace),
            trace: self.trace,
            trained: self.trained,
            mode: self.mode,
            gate_decision: self.gate_decision,
            gate_new_counter: self.gate_new_counter,
            core_dwords: self.core_dwords,
            window_dwords: self.window_dwords,
            vblank: self.vblank,
            rollback_len: rb,
            stopped_after_training: self.stopped_after_training,
        }
    }

    fn finish(mut self, outcome: Outcome) -> ModesetReport {
        let rb = if matches!(outcome, Outcome::Aborted { .. }) {
            rollback(&mut self.trace, self.evo_ran, self.powered, self.configured)
        } else {
            0
        };
        ModesetReport {
            outcome,
            trace_digest: trace_digest(&self.trace),
            trace: self.trace,
            trained: self.trained,
            mode: self.mode,
            gate_decision: self.gate_decision,
            gate_new_counter: self.gate_new_counter,
            core_dwords: self.core_dwords,
            window_dwords: self.window_dwords,
            vblank: self.vblank,
            rollback_len: rb,
            stopped_after_training: self.stopped_after_training,
        }
    }
}

fn word_at(words: &[u32], idx: usize) -> u32 {
    match words.get(idx) {
        Some(&v) => v,
        None => 0,
    }
}

fn u32_of(v: u64) -> u32 {
    u32::try_from(v).unwrap_or(u32::MAX)
}

/// Run the rehearsal against the canonical panel EDID.
pub fn run_modeset(cfg: &ModesetConfig, sink: &ScriptedSink) -> ModesetReport {
    let mut edid = [0u8; 128];
    canonical_panel_edid(&mut edid);
    run_modeset_with_edid(cfg, sink, &edid)
}

/// Run the rehearsal against a caller-supplied EDID buffer (guest capture
/// replay). Buffers shorter than 128 bytes fail the EDID stage closed.
pub fn run_modeset_with_edid(
    cfg: &ModesetConfig,
    sink: &ScriptedSink,
    edid_bytes: &[u8],
) -> ModesetReport {
    run_inner(cfg, sink, edid_bytes, false)
}

/// Training-only (gate 4a) rehearsal: identical pipeline stopped right
/// after the payload gate — channel allocation and every EVO step are
/// bypassed, so a gate-4a run cannot emit an EVO UPDATE by construction.
pub fn run_gate4a_training_only(
    cfg: &ModesetConfig,
    sink: &ScriptedSink,
    edid_bytes: &[u8],
) -> ModesetReport {
    run_inner(cfg, sink, edid_bytes, true)
}

fn run_inner(
    cfg: &ModesetConfig,
    sink: &ScriptedSink,
    edid_bytes: &[u8],
    stop_after_training: bool,
) -> ModesetReport {
    let mut run = Run::new(cfg);
    let fault = cfg.fault;
    let read_fails = sink.read_fails() || fault == FaultPoint::AuxTimeout;
    let write_fails =
        sink.write_fails() || fault == FaultPoint::AuxTimeout || fault == FaultPoint::AuxNack;

    // ---- Stage 1: head readback decode (all read-only) ----------------
    if fault == FaultPoint::ReadbackShort {
        step(
            &mut run.trace,
            Stage::HeadReadback,
            TraceAction::SystemGetActive,
            StepTag::ReadOnly,
            cfg.head,
            hr::SYSTEM_GET_ACTIVE_SIZE as u32,
        );
        return run.abort(Stage::HeadReadback, AbortReason::ReadbackShort);
    }
    let replies = panel_replies(cfg);
    step(
        &mut run.trace,
        Stage::HeadReadback,
        TraceAction::SystemGetActive,
        StepTag::ReadOnly,
        cfg.head,
        replies.active_display_id,
    );
    if !replies.active_ok {
        return run.abort(Stage::HeadReadback, AbortReason::ReadbackShort);
    }
    step(
        &mut run.trace,
        Stage::HeadReadback,
        TraceAction::SystemGetConnectState,
        StepTag::ReadOnly,
        1u32 << cfg.head.min(31),
        1u32 << cfg.head.min(31),
    );
    if !replies.connected {
        return run.abort(Stage::HeadReadback, AbortReason::NotConnected);
    }
    step(
        &mut run.trace,
        Stage::HeadReadback,
        TraceAction::SpecificOrGetInfo,
        StepTag::ReadOnly,
        replies.or_protocol,
        8,
    );
    if replies.or_protocol != 8 {
        return run.abort(Stage::HeadReadback, AbortReason::BadOrProtocol);
    }
    step(
        &mut run.trace,
        Stage::HeadReadback,
        TraceAction::DfpGetInfo,
        StepTag::ReadOnly,
        replies.dfp_flags,
        0x3,
    );
    if replies.dfp_flags & 0x3 != 0x3 {
        return run.abort(Stage::HeadReadback, AbortReason::DfpNotDp);
    }

    // ---- Stage 2: EDID parse + exact mode pick ------------------------
    let mut owned = [0u8; 128];
    for (dst, src) in owned.iter_mut().zip(edid_bytes.iter()) {
        *dst = *src;
    }
    if fault == FaultPoint::EdidCorrupt {
        if let Some(b) = owned.get_mut(127) {
            *b ^= 0x01;
        }
    }
    let base = match edid::parse_base_block(&owned) {
        Ok(b) => {
            step(
                &mut run.trace,
                Stage::EdidMode,
                TraceAction::EdidParse,
                StepTag::ReadOnly,
                u32::from(match owned.first() {
                    Some(&b) => b,
                    None => 0,
                }),
                0,
            );
            b
        }
        Err(_) => {
            step(
                &mut run.trace,
                Stage::EdidMode,
                TraceAction::EdidParse,
                StepTag::ReadOnly,
                0,
                0,
            );
            return run.abort(Stage::EdidMode, AbortReason::EdidInvalid);
        }
    };
    let list = mode_list::build_from_edid(&base, None);
    let (want_w, want_h) = if fault == FaultPoint::ModeMissing {
        (1280u32, 720u32)
    } else {
        (TARGET_WIDTH, TARGET_HEIGHT)
    };
    let mut picked: Option<Mode> = None;
    let mut i = 0;
    while i < list.len {
        if let Some(m) = list.get(i) {
            if m.width == want_w
                && m.height == want_h
                && m.refresh_hz == TARGET_REFRESH_HZ
                && !m.interlaced
            {
                picked = Some(m);
                break;
            }
        }
        i += 1;
    }
    let mode = match picked {
        Some(m) => {
            step(
                &mut run.trace,
                Stage::EdidMode,
                TraceAction::ModePick,
                StepTag::Decision,
                m.pixel_clock_khz,
                TARGET_REFRESH_HZ,
            );
            m
        }
        None => {
            step(
                &mut run.trace,
                Stage::EdidMode,
                TraceAction::ModePick,
                StepTag::Decision,
                0,
                TARGET_REFRESH_HZ,
            );
            return run.abort(Stage::EdidMode, AbortReason::ModeNotFound);
        }
    };
    run.mode = Some(mode);
    if mode.pixel_clock_khz == 0 {
        return run.abort(Stage::EdidMode, AbortReason::ModeNotFound);
    }

    // ---- Stage 3: training planner executed against the sink ----------
    let inputs = TrainInputs {
        subdevice: cfg.subdevice,
        display_id: cfg.display_id,
        pixel_clock_khz: mode.pixel_clock_khz,
        bpp: cfg.bpp,
        caps: cfg.caps,
    };
    let plan = match dp_train_sequence::dp_train_sequence(&inputs) {
        Ok(p) => p,
        Err(_) => return run.abort(Stage::LinkTraining, AbortReason::BadTrainPlan),
    };
    if dp_train_sequence::validate_plan(&plan).is_err() {
        return run.abort(Stage::LinkTraining, AbortReason::BadTrainPlan);
    }
    let mut current: Option<TrainConfig> = None;
    let mut pc = 0usize;
    let mut guard = 0usize;
    let mut aborted: Option<AbortReason> = None;
    while pc < plan.len && guard < 256 {
        guard += 1;
        let step_opt = match plan.steps.get(pc) {
            Some(s) => *s,
            None => None,
        };
        let train_step = match step_opt {
            Some(s) => s,
            None => {
                aborted = Some(AbortReason::BadTrainPlan);
                break;
            }
        };
        match train_step {
            TrainStep::AuxReadCaps => {
                let mut dpcd = [0u8; 16];
                let built = sink.caps_dpcd(&mut dpcd);
                let parsed = dp_link_model::parse_receiver_caps(&dpcd);
                match (built, parsed) {
                    (true, Ok(rx)) => {
                        step(
                            &mut run.trace,
                            Stage::LinkTraining,
                            TraceAction::AuxReadCaps,
                            StepTag::ReadOnly,
                            rate_code(rx.max_rate),
                            rate_code(cfg.caps.max_rate),
                        );
                        if read_fails {
                            aborted = Some(AbortReason::AuxTimeout);
                            break;
                        }
                    }
                    _ => {
                        step(
                            &mut run.trace,
                            Stage::LinkTraining,
                            TraceAction::AuxReadCaps,
                            StepTag::ReadOnly,
                            0,
                            rate_code(cfg.caps.max_rate),
                        );
                        aborted = Some(AbortReason::AuxTimeout);
                        break;
                    }
                }
                pc += 1;
            }
            TrainStep::AuxPowerD0 => {
                // Exercise the AUXCH codec for the power write.
                let ctrl = DpAuxchCtrl {
                    subdevice: cfg.subdevice,
                    display_id: cfg.display_id,
                    addr_only: false,
                    cmd: rm_display_ctrl::NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX
                        | rm_display_ctrl::NV0073_CTRL_DP_AUXCH_CMD_REQ_WRITE,
                    addr: dp_link_model::DPCD_SET_POWER as u32,
                    data: [
                        dp_link_model::DPCD_SET_POWER_D0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                    size: 1,
                    reply: rm_display_ctrl::NV0073_CTRL_DP_AUXCH_REPLY_ACK,
                    retry_ms: 0,
                };
                let mut wire = [0u8; DpAuxchCtrl::SIZE];
                let codec_ok = ctrl.encode(&mut wire).is_ok()
                    && DpAuxchCtrl::decode(&wire).map(|d| d.addr) == Ok(ctrl.addr);
                step(
                    &mut run.trace,
                    Stage::LinkTraining,
                    TraceAction::AuxPowerD0,
                    StepTag::Mutating,
                    dp_link_model::DPCD_SET_POWER as u32,
                    u32::from(dp_link_model::DPCD_SET_POWER_D0),
                );
                if !codec_ok {
                    aborted = Some(AbortReason::BadTrainPlan);
                    break;
                }
                if write_fails {
                    aborted = Some(if read_fails {
                        AbortReason::AuxTimeout
                    } else {
                        AbortReason::AuxNack
                    });
                    break;
                }
                run.powered = true;
                pc += 1;
            }
            TrainStep::AuxWriteLinkConfig { rate, lanes } => {
                step(
                    &mut run.trace,
                    Stage::LinkTraining,
                    TraceAction::AuxWriteLinkConfig,
                    StepTag::Mutating,
                    (rate_code(rate) << 8) | u32::from(lanes),
                    (rate_code(rate) << 8) | u32::from(lanes),
                );
                if write_fails {
                    aborted = Some(if read_fails {
                        AbortReason::AuxTimeout
                    } else {
                        AbortReason::AuxNack
                    });
                    break;
                }
                run.configured = true;
                current = Some(TrainConfig {
                    rate,
                    lanes,
                    fec: cfg.caps.fec,
                });
                pc += 1;
            }
            TrainStep::DpCtrlSetLink { rate, lanes, fec } => {
                let cmd = dp_train_sequence::dp_ctrl_set_cmd(fec);
                let data = dp_train_sequence::dp_ctrl_set_data(rate, lanes);
                let ctrl = DpCtrl {
                    subdevice: cfg.subdevice,
                    display_id: cfg.display_id,
                    cmd,
                    data,
                    err: 0,
                    retry_ms: 0,
                    eight_lane_dpcd_base: 0,
                };
                let mut wire = [0u8; DpCtrl::SIZE];
                let codec_ok = ctrl.encode(&mut wire).is_ok()
                    && DpCtrl::decode(&wire).map(|d| (d.cmd, d.data)) == Ok((cmd, data));
                step(
                    &mut run.trace,
                    Stage::LinkTraining,
                    TraceAction::DpCtrlSetLink,
                    StepTag::Mutating,
                    cmd,
                    data,
                );
                if !codec_ok {
                    aborted = Some(AbortReason::BadTrainPlan);
                    break;
                }
                current = Some(TrainConfig { rate, lanes, fec });
                pc += 1;
            }
            TrainStep::ClockRecovery { .. } => {
                let rate = match current {
                    Some(c) => c.rate,
                    None => LinkRate::Rbr,
                };
                let done = sink.cr_done(rate);
                step(
                    &mut run.trace,
                    Stage::LinkTraining,
                    TraceAction::ClockRecovery,
                    StepTag::Mutating,
                    rate_code(rate),
                    u32::from(done),
                );
                if done {
                    pc += 1;
                } else {
                    match dp_train_sequence::next_fallback_from(&plan, pc) {
                        FallbackTarget::Step(idx) => {
                            step(
                                &mut run.trace,
                                Stage::LinkTraining,
                                TraceAction::TrainingFallback,
                                StepTag::Decision,
                                idx as u32,
                                rate_code(rate),
                            );
                            pc = idx;
                        }
                        FallbackTarget::Abort => {
                            step(
                                &mut run.trace,
                                Stage::LinkTraining,
                                TraceAction::TrainingAbort,
                                StepTag::Decision,
                                rate_code(rate),
                                0,
                            );
                            aborted = Some(AbortReason::TrainingExhausted);
                            break;
                        }
                    }
                }
            }
            TrainStep::ChannelEq { .. } => {
                let rate = match current {
                    Some(c) => c.rate,
                    None => LinkRate::Rbr,
                };
                let done = sink.eq_done(rate);
                step(
                    &mut run.trace,
                    Stage::LinkTraining,
                    TraceAction::ChannelEq,
                    StepTag::Mutating,
                    rate_code(rate),
                    u32::from(done),
                );
                if done {
                    pc += 1;
                } else {
                    match dp_train_sequence::next_fallback_from(&plan, pc) {
                        FallbackTarget::Step(idx) => {
                            step(
                                &mut run.trace,
                                Stage::LinkTraining,
                                TraceAction::TrainingFallback,
                                StepTag::Decision,
                                idx as u32,
                                rate_code(rate),
                            );
                            pc = idx;
                        }
                        FallbackTarget::Abort => {
                            step(
                                &mut run.trace,
                                Stage::LinkTraining,
                                TraceAction::TrainingAbort,
                                StepTag::Decision,
                                rate_code(rate),
                                0,
                            );
                            aborted = Some(AbortReason::TrainingExhausted);
                            break;
                        }
                    }
                }
            }
            TrainStep::ExpectTrained { rate, lanes, fec } => {
                let want = TrainConfig { rate, lanes, fec };
                let got = sink.link_config_readback(want);
                let readback = DpGetLinkConfig {
                    subdevice: cfg.subdevice,
                    display_id: cfg.display_id,
                    lane_count: lane_code(got.lanes),
                    link_bw: rate_code(got.rate),
                    dp2_link_bw: 0,
                    fec_enabled: got.fec,
                };
                let mut wire = [0u8; DpGetLinkConfig::SIZE];
                let codec_ok = readback.encode(&mut wire).is_ok()
                    && DpGetLinkConfig::decode(&wire).map(|d| (d.lane_count, d.link_bw))
                        == Ok((lane_code(got.lanes), rate_code(got.rate)));
                let mut dpcd = [0u8; 0x205];
                let built = sink.lane_status_dpcd(rate, lanes, &mut dpcd);
                let aligned = built
                    && matches!(dp_link_model::parse_lane_status(&dpcd, lanes), Ok(v)
                        if v.cr_done_mask & lane_mask(lanes) == lane_mask(lanes)
                            && v.eq_done_mask & lane_mask(lanes) == lane_mask(lanes)
                            && v.symbol_lock_mask & lane_mask(lanes) == lane_mask(lanes)
                            && v.interlane_align);
                step(
                    &mut run.trace,
                    Stage::LinkTraining,
                    TraceAction::ExpectTrainedReadback,
                    StepTag::ReadOnly,
                    (lane_code(got.lanes) << 8) | rate_code(got.rate),
                    (lane_code(want.lanes) << 8) | rate_code(want.rate),
                );
                if !codec_ok {
                    aborted = Some(AbortReason::BadTrainPlan);
                    break;
                }
                if got != want {
                    match dp_train_sequence::next_fallback_from(&plan, pc) {
                        FallbackTarget::Step(idx) => {
                            step(
                                &mut run.trace,
                                Stage::LinkTraining,
                                TraceAction::TrainingFallback,
                                StepTag::Decision,
                                idx as u32,
                                rate_code(rate),
                            );
                            pc = idx;
                            continue;
                        }
                        FallbackTarget::Abort => {
                            step(
                                &mut run.trace,
                                Stage::LinkTraining,
                                TraceAction::TrainingAbort,
                                StepTag::Decision,
                                rate_code(rate),
                                0,
                            );
                            aborted = Some(AbortReason::LinkConfigMismatch);
                            break;
                        }
                    }
                }
                if !aligned {
                    match dp_train_sequence::next_fallback_from(&plan, pc) {
                        FallbackTarget::Step(idx) => {
                            step(
                                &mut run.trace,
                                Stage::LinkTraining,
                                TraceAction::TrainingFallback,
                                StepTag::Decision,
                                idx as u32,
                                rate_code(rate),
                            );
                            pc = idx;
                            continue;
                        }
                        FallbackTarget::Abort => {
                            step(
                                &mut run.trace,
                                Stage::LinkTraining,
                                TraceAction::TrainingAbort,
                                StepTag::Decision,
                                rate_code(rate),
                                0,
                            );
                            aborted = Some(AbortReason::NotAligned);
                            break;
                        }
                    }
                }
                // Planner is a branch chart: ExpectTrained success is
                // terminal (the following Fallback marker only labels
                // the CR/EQ failure edge, it is not executed linearly).
                run.trained = Some(want);
                current = Some(want);
                pc = plan.len;
            }
            TrainStep::Fallback { rate, lanes } => {
                step(
                    &mut run.trace,
                    Stage::LinkTraining,
                    TraceAction::TrainingFallback,
                    StepTag::Decision,
                    (rate_code(rate) << 8) | u32::from(lanes),
                    0,
                );
                pc += 1;
            }
            TrainStep::Abort => {
                step(
                    &mut run.trace,
                    Stage::LinkTraining,
                    TraceAction::TrainingAbort,
                    StepTag::Decision,
                    0,
                    0,
                );
                aborted = Some(AbortReason::TrainingExhausted);
                break;
            }
            TrainStep::Done => {
                run.trained = current;
                pc = plan.len;
            }
        }
    }
    if let Some(reason) = aborted {
        return run.abort(Stage::LinkTraining, reason);
    }
    let trained = match run.trained {
        Some(t) => t,
        None => return run.abort(Stage::LinkTraining, AbortReason::TrainingExhausted),
    };
    // Payload gate: a fallback config that trains but cannot carry the
    // mode must never reach UPDATE.
    let required = dp_link_model::required_mbps(mode.pixel_clock_khz, cfg.bpp);
    let available =
        dp_train_sequence::effective_available(trained.rate, trained.lanes, trained.fec);
    if available < required {
        step(
            &mut run.trace,
            Stage::LinkTraining,
            TraceAction::TrainingAbort,
            StepTag::Decision,
            u32_of(available),
            u32_of(required),
        );
        return run.abort(Stage::LinkTraining, AbortReason::InsufficientPayload);
    }
    if stop_after_training {
        // Gate 4a ends here: trained + payload-fit proven, display state
        // beyond AUX link training untouched (no allocs, no EVO).
        run.stopped_after_training = true;
        return run.finish(Outcome::Complete);
    }

    // ---- Stage 4a: EVO allocation prefix (no UPDATE submitted) --------
    run.evo_ran = true;
    step(
        &mut run.trace,
        Stage::EvoBringup,
        TraceAction::EvoValidateClasses,
        StepTag::Decision,
        4,
        4,
    );
    step(
        &mut run.trace,
        Stage::EvoBringup,
        TraceAction::EvoAllocRootCaps,
        StepTag::Mutating,
        0x5070_0709,
        0,
    );
    step(
        &mut run.trace,
        Stage::EvoBringup,
        TraceAction::EvoRegisterPushBuffers,
        StepTag::Mutating,
        2,
        2,
    );
    step(
        &mut run.trace,
        Stage::EvoBringup,
        TraceAction::EvoAllocChannels,
        StepTag::Mutating,
        2,
        2,
    );
    step(
        &mut run.trace,
        Stage::EvoBringup,
        TraceAction::EvoArmNotifiers,
        StepTag::Decision,
        u32::from(cfg.window),
        0,
    );

    // ---- Stage 4b: hw_gate (deny by default) before any UPDATE --------
    let opt_in = cfg.opt_in_present && fault != FaultPoint::HwGateDeny;
    let gate = hw_gate::evaluate_gate(&GateInputs {
        opt_in_present: opt_in,
        boot_kicks: cfg.boot_kicks,
        prev_boot_abrupt: cfg.prev_boot_abrupt,
        ack_crash: cfg.ack_crash,
        requested_gate: GATE_SLOT,
    });
    run.gate_decision = gate.decision;
    run.gate_new_counter = gate.new_counter;
    let allowed = matches!(gate.decision, GateDecision::Allow);
    step(
        &mut run.trace,
        Stage::HwGate,
        TraceAction::HwGateEvaluate,
        StepTag::Decision,
        u32::from(allowed),
        1,
    );
    if !allowed {
        return run.abort(Stage::HwGate, AbortReason::HwGateDenied);
    }

    // ---- Stage 4c: scanout plan + interlocked publish -----------------
    let timing = match FirstDpMode::from_edid(
        &owned,
        TrainedDpLink {
            rate: DpRate::Hbr2,
            lanes: 4,
        },
    ) {
        Ok(fm) => fm.timing,
        Err(_) => {
            step(
                &mut run.trace,
                Stage::EvoBringup,
                TraceAction::EvoPlanScanout,
                StepTag::Decision,
                0,
                1,
            );
            return run.abort(Stage::EvoBringup, AbortReason::EvoPlanFailed);
        }
    };
    let surface_address = if fault == FaultPoint::EvoPlanInvalid {
        0
    } else {
        cfg.surface_gpu_va
    };
    let mut owner_words = [0u32; evo_method_stream::OWNER_DWORDS];
    let mut core_words = [0u32; evo_method_stream::CORE_DWORDS];
    let mut window_words = [0u32; evo_method_stream::WINDOW_DWORDS];
    match encode_rehearsal_method_stream(
        cfg,
        trained,
        &owned,
        surface_address,
        &mut owner_words,
        &mut core_words,
        &mut window_words,
    ) {
        Ok(_) => {
            run.core_dwords = evo_method_stream::CORE_DWORDS;
            run.window_dwords = evo_method_stream::WINDOW_DWORDS;
            step(
                &mut run.trace,
                Stage::EvoBringup,
                TraceAction::EvoPlanScanout,
                StepTag::Mutating,
                method_dwords_digest(&core_words),
                method_dwords_digest(&window_words),
            );
        }
        Err(_) => {
            step(
                &mut run.trace,
                Stage::EvoBringup,
                TraceAction::EvoPlanScanout,
                StepTag::Decision,
                0,
                1,
            );
            return run.abort(Stage::EvoBringup, AbortReason::EvoPlanFailed);
        }
    }
    let core_masks = evo_core::window_interlock(cfg.generation, cfg.window);
    let window_masks =
        evo_window::interlock(cfg.generation == Generation::Blackwell, Some(cfg.window));
    let (core_mask, window_mask) = match (core_masks, window_masks) {
        (Some(c), Some(w)) => (word_at(&c, 0), word_at(&w, 0)),
        _ => {
            return run.abort(Stage::EvoBringup, AbortReason::EvoInterlockFailed);
        }
    };
    step(
        &mut run.trace,
        Stage::EvoBringup,
        TraceAction::EvoPublishCoreInterlocked,
        StepTag::Mutating,
        core_mask,
        word_at(&core_masks.unwrap_or_default(), 2),
    );
    step(
        &mut run.trace,
        Stage::EvoBringup,
        TraceAction::EvoPublishWindowInterlocked,
        StepTag::Mutating,
        window_mask,
        u32::from(cfg.window),
    );

    // ---- Stage 5: present latch (blink rules via present_model) -------
    let mut presenter = Presenter::new(
        cfg.display_id,
        u32::from(timing.total_width),
        u32::from(timing.total_height),
        u32::from(timing.active_height),
    );
    presenter.retime(
        u32::from(timing.total_width),
        u32::from(timing.total_height),
        u32::from(timing.active_height),
    );
    let pitch = if fault == FaultPoint::PresentBadPitch {
        0
    } else {
        cfg.surface_pitch_bytes
    };
    let queued = presenter.request_flip(
        0,
        FlipRequest {
            present_id: cfg.present_id,
            address: cfg.surface_gpu_va,
            segment: 0,
            pitch_bytes: pitch,
            format: PresentFormat::X8R8G8B8,
        },
        1,
    );
    step(
        &mut run.trace,
        Stage::Present,
        TraceAction::PresentQueueFlip,
        StepTag::Decision,
        pitch,
        cfg.surface_pitch_bytes,
    );
    if queued.is_err() {
        return run.abort(Stage::Present, AbortReason::PresentFailed);
    }
    presenter.control_interrupt(InterruptKind::CrtcVsync, true);
    match presenter.on_vblank(0) {
        Ok(plan) => {
            run.vblank = presenter.vblank;
            step(
                &mut run.trace,
                Stage::Present,
                TraceAction::PresentVblankLatch,
                StepTag::Mutating,
                plan.len as u32,
                4,
            );
        }
        Err(_) => return run.abort(Stage::Present, AbortReason::PresentFailed),
    }
    if presenter.set_visibility(0, true).is_err() {
        return run.abort(Stage::Present, AbortReason::PresentFailed);
    }
    step(
        &mut run.trace,
        Stage::Present,
        TraceAction::PresentSetVisible,
        StepTag::Mutating,
        u32_of(cfg.surface_gpu_va),
        1,
    );
    run.finish(Outcome::Complete)
}

/// Build the legacy rehearsal's first-modeset batches with the canonical G5-2
/// C67D/C67E encoder. The descriptors are deterministic rehearsal fixtures;
/// they are not RM allocations and must not be used by the WDDM path.
pub fn encode_rehearsal_method_stream(
    cfg: &ModesetConfig,
    trained: TrainConfig,
    edid: &[u8],
    surface_address: u64,
    owner: &mut [u32],
    core: &mut [u32],
    window: &mut [u32],
) -> Result<usize, evo_method_stream::BuildError> {
    if cfg.generation != Generation::Ampere || cfg.bpp != 24 {
        return Err(evo_method_stream::BuildError::InvalidRoute);
    }
    let rate = match trained.rate {
        LinkRate::Rbr => DpRate::Rbr,
        LinkRate::Hbr2 => DpRate::Hbr2,
        LinkRate::Hbr3 => DpRate::Hbr3,
        LinkRate::Hbr => return Err(evo_method_stream::BuildError::InvalidRoute),
    };
    let protocol = match cfg.sor_protocol {
        8 => evo_method_stream::DpProtocol::A,
        9 => evo_method_stream::DpProtocol::B,
        _ => return Err(evo_method_stream::BuildError::InvalidRoute),
    };
    let head = u8::try_from(cfg.head).map_err(|_| evo_method_stream::BuildError::InvalidRoute)?;
    let surface_dma = IsoCtxDma::whole_vram(cfg.context_dma_iso, 0x1_0000_0000)
        .ok_or(evo_method_stream::BuildError::InvalidSurface)?;
    let offset = surface_address
        .checked_sub(cfg.context_dma_base)
        .ok_or(evo_method_stream::BuildError::InvalidSurface)?;
    let surface = super::present_model::program_iso_params(
        cfg.context_dma_iso,
        offset,
        cfg.surface_pitch_bytes,
        TARGET_WIDTH as u16,
        PresentFormat::X8R8G8B8,
    )
    .map_err(|_| evo_method_stream::BuildError::InvalidSurface)?;
    let core_dma = NotifierCtxDma::for_slot(0x1001, 0x20_0000, 0)
        .ok_or(evo_method_stream::BuildError::InvalidNotifier)?;
    let window_dma = NotifierCtxDma::for_slot(0x1002, 0x20_1000, 0)
        .ok_or(evo_method_stream::BuildError::InvalidNotifier)?;
    let request = StreamFirstModeset {
        route: Route {
            display_id: cfg.display_id,
            head,
            sor: cfg.sor,
            window: cfg.window,
            protocol,
            window_ownership: WindowOwnership::Unassigned,
        },
        trained_link: TrainedDpLink {
            rate,
            lanes: trained.lanes,
        },
        surface,
        surface_dma,
        core_notifier: StreamNotifier {
            dma: core_dma,
            record_index: 0,
        },
        window_notifier: StreamNotifier {
            dma: window_dma,
            record_index: 0,
        },
    };
    evo_method_stream::encode_1080p60(&request, edid, owner, core, window)
}

/// FNV-1a over little-endian method dwords. The legacy trace records these
/// hashes so its digest detects method payload changes as well as step changes.
fn method_dwords_digest(words: &[u32]) -> u32 {
    words
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .fold(0x811c_9dc5u32, |hash, byte| {
            (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
        })
}

const fn lane_mask(lanes: u8) -> u8 {
    match lanes {
        4 => 0x0f,
        2 => 0x03,
        _ => 0x01,
    }
}

/// Deny-by-default proof for one gate slot: with no opt-in supplied,
/// `hw_gate::evaluate_gate` denies every requested gate and kick count
/// (the KMD opt-in flag is the only way out, and it is absent here).
pub const fn gate_default_denies(requested_gate: u8, boot_kicks: u32) -> bool {
    let result = hw_gate::evaluate_gate(&GateInputs {
        opt_in_present: false,
        boot_kicks,
        prev_boot_abrupt: false,
        ack_crash: false,
        requested_gate,
    });
    matches!(result.decision, GateDecision::Deny(_))
}

/// Terminal gate-ladder outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LadderOutcome {
    Complete,
    Gate4aFailed { reason: AbortReason },
    Gate5Failed { stage: Stage, reason: AbortReason },
}

/// Explicit gate-ladder report: gate 4a (AUX training only) then gate 5
/// (full EVO modeset), plus the hardware-vsync source proof. `trace`
/// holds only ladder rows; each gate's own report carries its trace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GateLadderReport {
    pub outcome: LadderOutcome,
    pub trace: Trace,
    pub gate4a_default_deny: bool,
    pub gate5_default_deny: bool,
    pub gate4a: ModesetReport,
    pub gate5: Option<ModesetReport>,
    pub trained: Option<TrainConfig>,
    /// True when the gate-4a trace contains no EVO action at all
    /// (display state untouched by a training-only run).
    pub gate4a_display_untouched: bool,
    /// NotifyInterrupt ops emitted before any head was armed (must be 0:
    /// the hardware chain is the only CRTC_VSYNC source after gate 5).
    pub vsync_before_head_ops: usize,
    /// NotifyInterrupt ops from the first hardware vblank after arming.
    pub vsync_after_head_ops: usize,
}

fn trace_has_evo(trace: &Trace) -> bool {
    let evo_actions = [
        TraceAction::EvoValidateClasses,
        TraceAction::EvoAllocRootCaps,
        TraceAction::EvoRegisterPushBuffers,
        TraceAction::EvoAllocChannels,
        TraceAction::EvoArmNotifiers,
        TraceAction::EvoPlanScanout,
        TraceAction::EvoPublishCoreInterlocked,
        TraceAction::EvoPublishWindowInterlocked,
    ];
    let mut found = false;
    let mut i = 0;
    while i < evo_actions.len() {
        if let Some(a) = evo_actions.get(i) {
            if trace.contains(*a) {
                found = true;
            }
        }
        i += 1;
    }
    found
}

/// Run the explicit ladder: deny-by-default gate proofs, gate 4a
/// training-only (fails closed, display untouched, zero EVO), then —
/// only when training read back trained+aligned with payload fit —
/// gate 5, then the hardware-vblank notify chain proof (software ticks
/// ignored, no notify before the head is armed).
pub fn run_gate_ladder(cfg: &ModesetConfig, sink: &ScriptedSink) -> GateLadderReport {
    let mut edid = [0u8; 128];
    canonical_panel_edid(&mut edid);
    run_gate_ladder_with_edid(cfg, sink, &edid)
}

/// Gate ladder against a caller-supplied EDID buffer.
pub fn run_gate_ladder_with_edid(
    cfg: &ModesetConfig,
    sink: &ScriptedSink,
    edid_bytes: &[u8],
) -> GateLadderReport {
    let mut trace = Trace::empty();
    let gate4a_default_deny = gate_default_denies(GATE4A_SLOT, cfg.boot_kicks);
    let gate5_default_deny = gate_default_denies(GATE_SLOT, cfg.boot_kicks);
    step(
        &mut trace,
        Stage::GateLadder,
        TraceAction::HwGateEvaluate,
        StepTag::Decision,
        u32::from(GATE4A_SLOT),
        u32::from(gate4a_default_deny),
    );
    step(
        &mut trace,
        Stage::GateLadder,
        TraceAction::HwGateEvaluate,
        StepTag::Decision,
        u32::from(GATE_SLOT),
        u32::from(gate5_default_deny),
    );
    step(
        &mut trace,
        Stage::GateLadder,
        TraceAction::Gate4aBegin,
        StepTag::Decision,
        u32::from(GATE4A_SLOT),
        0,
    );

    // Hardware-vsync chain, unarmed: a software tick is frozen and a
    // hardware vblank fails closed — zero notifies before the head runs.
    let head8 = u8::try_from(cfg.head).unwrap_or(0);
    let mut chain = VblankNotifyChain::new(cfg.display_id, 2200, 1125, 1080);
    let frozen = chain.software_tick();
    step(
        &mut trace,
        Stage::GateLadder,
        TraceAction::SoftwareTickIgnored,
        StepTag::ReadOnly,
        frozen.0,
        0,
    );
    let vsync_before_head_ops = match chain.hardware_vblank(head8) {
        Ok(plan) => count_notify_ops(&plan),
        Err(_) => 0,
    };

    let gate4a = run_inner(cfg, sink, edid_bytes, true);
    let untouched = !trace_has_evo(&gate4a.trace);
    let trained_ok = gate4a.complete() && gate4a.stopped_after_training && gate4a.trained.is_some();
    if !trained_ok {
        let reason = match gate4a.outcome {
            Outcome::Aborted { reason, .. } => reason,
            Outcome::Complete => AbortReason::TrainingExhausted,
        };
        return GateLadderReport {
            outcome: LadderOutcome::Gate4aFailed { reason },
            trace,
            gate4a_default_deny,
            gate5_default_deny,
            gate4a,
            gate5: None,
            trained: None,
            gate4a_display_untouched: untouched,
            vsync_before_head_ops,
            vsync_after_head_ops: 0,
        };
    }
    let trained = gate4a.trained;
    step(
        &mut trace,
        Stage::GateLadder,
        TraceAction::Gate4aTrained,
        StepTag::Decision,
        match trained {
            Some(c) => (rate_code(c.rate) << 8) | u32::from(c.lanes),
            None => 0,
        },
        1,
    );
    step(
        &mut trace,
        Stage::GateLadder,
        TraceAction::Gate5Begin,
        StepTag::Decision,
        u32::from(GATE_SLOT),
        0,
    );
    let gate5 = run_inner(cfg, sink, edid_bytes, false);

    // Only a completed gate 5 arms the head; the rehearsal then
    // observes the head AWAKE (running) so the first real hardware
    // vblank is the sole CRTC_VSYNC source.
    let mut vsync_after_head_ops = 0usize;
    if gate5.complete()
        && chain.arm_head(head8).is_ok()
        && chain.set_head_running(head8, true).is_ok()
    {
        step(
            &mut trace,
            Stage::GateLadder,
            TraceAction::HeadArm,
            StepTag::Mutating,
            u32::from(head8),
            1,
        );
        chain.control_interrupt(InterruptKind::CrtcVsync, true);
        let queued = chain
            .queue_flip(FlipRequest {
                present_id: cfg.present_id,
                address: cfg.surface_gpu_va,
                segment: 0,
                pitch_bytes: cfg.surface_pitch_bytes,
                format: PresentFormat::X8R8G8B8,
            })
            .is_ok();
        if queued {
            if let Ok(plan) = chain.hardware_vblank(head8) {
                vsync_after_head_ops = count_notify_ops(&plan);
                step(
                    &mut trace,
                    Stage::GateLadder,
                    TraceAction::HardwareVblankNotify,
                    StepTag::Mutating,
                    vsync_after_head_ops as u32,
                    1,
                );
            }
        }
    }

    let outcome = if gate5.complete() {
        LadderOutcome::Complete
    } else {
        match gate5.outcome {
            Outcome::Aborted { stage, reason } => LadderOutcome::Gate5Failed { stage, reason },
            Outcome::Complete => LadderOutcome::Gate5Failed {
                stage: Stage::GateLadder,
                reason: AbortReason::TrainingExhausted,
            },
        }
    };
    GateLadderReport {
        outcome,
        trace,
        gate4a_default_deny,
        gate5_default_deny,
        gate4a,
        gate5: Some(gate5),
        trained,
        gate4a_display_untouched: untouched,
        vsync_before_head_ops,
        vsync_after_head_ops,
    }
}

fn count_notify_ops(plan: &super::vblank_notify_model::NotifyPlan) -> usize {
    let mut n = 0usize;
    let mut i = 0;
    while i < plan.len {
        if let Some(Some(NotifyOp::NotifyInterrupt { .. })) = plan.ops.get(i) {
            n += 1;
        }
        i += 1;
    }
    n
}

/// E2E stage that failed (failure-injection points for the full ladder).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum E2eStage {
    Aux,
    RmTrain,
    MethodEncode,
    ScanoutBind,
    HwVblank,
    FlipLatch,
    /// hw_gate denied before any mutating stage (G5-6b step 0).
    HwGateDeny,
}

/// Terminal full-ladder outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum E2eOutcome {
    Complete,
    Failed { stage: E2eStage },
}

/// Full-ladder e2e report on the REAL G5 builders: AUX probe -> RM
/// source-side training sequence (G5-3) -> EVO method stream (G5-2) ->
/// scanout bind/session (G5-5) -> hardware vblank flip (G5-4), with
/// G5-6 rollback on any failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FullLadderReport {
    pub outcome: E2eOutcome,
    pub aux_probe_ok: bool,
    pub rm_plan_len: usize,
    pub rm_train_step_idx: Option<usize>,
    pub trained: Option<TrainConfig>,
    pub owner_dwords: usize,
    pub core_dwords: usize,
    pub window_dwords: usize,
    pub updates_finished: Option<bool>,
    pub notify_ops: usize,
    pub flip_completed: bool,
    /// DP_CONFIG_STREAM computed words (0 until the stream stage runs).
    pub stream_watermark: u32,
    pub stream_hblank_sym: u32,
    pub stream_vblank_sym: u32,
    /// G5-6 forward-step prefix completed at return (gate bit first).
    pub completed_mask: u16,
    pub rollback: Option<gate5_rollback_model::RollbackReport>,
    /// hw_gate is deny again after the run (never opened, or G5-6
    /// rollback ran ReturnGateDeny).
    pub gate_deny_after: bool,
}

fn prefix_with(mask: u16, step: ForwardStep) -> u16 {
    mask | step.bit()
}

struct E2ePartial {
    aux_ok: bool,
    rm_plan_len: usize,
    rm_idx: Option<usize>,
    trained: Option<TrainConfig>,
    owner: usize,
    core: usize,
    window: usize,
    finished: Option<bool>,
}

fn e2e_fail(
    stage: E2eStage,
    failed_step: ForwardStep,
    prefix: u16,
    partial: E2ePartial,
) -> FullLadderReport {
    let E2ePartial {
        aux_ok,
        rm_plan_len,
        rm_idx,
        trained,
        owner,
        core,
        window,
        finished,
    } = partial;
    let rollback = gate5_rollback_model::simulate_rollback(
        prefix,
        Some(ForwardFailure::FailedAt(failed_step)),
        &RollbackConfig::clean(),
    );
    let gate_deny_after = if prefix & ForwardStep::HwGateAllow.bit() != 0 {
        rollback.gate_returns_deny
    } else {
        true // gate was never opened this run: still deny-by-default
    };
    FullLadderReport {
        outcome: E2eOutcome::Failed { stage },
        aux_probe_ok: aux_ok,
        rm_plan_len,
        rm_train_step_idx: rm_idx,
        trained,
        owner_dwords: owner,
        core_dwords: core,
        window_dwords: window,
        updates_finished: finished,
        notify_ops: 0,
        flip_completed: false,
        stream_watermark: 0,
        stream_hblank_sym: 0,
        stream_vblank_sym: 0,
        completed_mask: prefix,
        rollback: Some(rollback),
        gate_deny_after,
    }
}

fn arch_for_bind(generation: Generation) -> crate::gpu::vram_vaspace_model::ScanoutArch {
    match generation {
        Generation::Ampere => crate::gpu::vram_vaspace_model::ScanoutArch::Ampere,
        Generation::Blackwell => crate::gpu::vram_vaspace_model::ScanoutArch::Blackwell,
    }
}

/// Full ladder e2e on the merged G5 builders. `fail_at` injects one
/// deterministic failure; natural sink/config failures surface at the
/// same stages. Gate 4a here is AUX-only and deny-only: AUX sink writes
/// cannot train the source transmitter — true training is the RM
/// `DpCtrlTrain` step inside gate 5 (G5-3), gated at `RmGate::Gate5`.
pub fn run_full_ladder_e2e(
    cfg: &ModesetConfig,
    sink: &ScriptedSink,
    fail_at: Option<E2eStage>,
) -> FullLadderReport {
    let mut edid = [0u8; 128];
    canonical_panel_edid(&mut edid);
    run_full_ladder_e2e_with_edid(cfg, sink, &edid, fail_at)
}

/// Full ladder e2e against a caller-supplied EDID buffer.
pub fn run_full_ladder_e2e_with_edid(
    cfg: &ModesetConfig,
    sink: &ScriptedSink,
    edid_bytes: &[u8],
    fail_at: Option<E2eStage>,
) -> FullLadderReport {
    run_e2e_inner(cfg, sink, edid_bytes, fail_at, false)
}

/// Gate-5a-only variant (G5-3c `GateTier::Gate5aRm`): RM-only link
/// bring-up that stops after `VerifyLinkConfig` — no EVO allocation,
/// kick, or UPDATE is reached (asserted by zero dword fields).
pub fn run_gate5a_only(
    cfg: &ModesetConfig,
    sink: &ScriptedSink,
    fail_at: Option<E2eStage>,
) -> FullLadderReport {
    let mut edid = [0u8; 128];
    canonical_panel_edid(&mut edid);
    run_e2e_inner(cfg, sink, &edid, fail_at, true)
}

fn run_e2e_inner(
    cfg: &ModesetConfig,
    sink: &ScriptedSink,
    edid_bytes: &[u8],
    fail_at: Option<E2eStage>,
    stop_after_verify: bool,
) -> FullLadderReport {
    // ---- Step 0 (G5-6b order): hw_gate BEFORE any mutating stage.
    // No opt-in (or injected deny) completes zero mutating steps.
    let gate = hw_gate::evaluate_gate(&GateInputs {
        opt_in_present: cfg.opt_in_present
            && cfg.fault != FaultPoint::HwGateDeny
            && fail_at != Some(E2eStage::HwGateDeny),
        boot_kicks: cfg.boot_kicks,
        prev_boot_abrupt: cfg.prev_boot_abrupt,
        ack_crash: cfg.ack_crash,
        requested_gate: GATE_SLOT,
    });
    if !matches!(gate.decision, GateDecision::Allow) {
        return e2e_fail(
            E2eStage::HwGateDeny,
            ForwardStep::HwGateAllow,
            0,
            E2ePartial {
                aux_ok: false,
                rm_plan_len: 0,
                rm_idx: None,
                trained: None,
                owner: 0,
                core: 0,
                window: 0,
                finished: None,
            },
        );
    }
    let mut prefix: u16 = ForwardStep::HwGateAllow.bit();

    // Invalid head fails closed (never silently retargets to head 0).
    let head8 = match u8::try_from(cfg.head) {
        Ok(h) if h < super::vblank_notify_model::MAX_VBLANK_HEADS => h,
        _ => {
            return e2e_fail(
                E2eStage::HwVblank,
                ForwardStep::ArmHead,
                prefix,
                E2ePartial {
                    aux_ok: false,
                    rm_plan_len: 0,
                    rm_idx: None,
                    trained: None,
                    owner: 0,
                    core: 0,
                    window: 0,
                    finished: None,
                },
            );
        }
    };

    // ---- Stage Aux (gate 4a, deny-only): sink-side probe only. AUX
    // completion sets NO RM forward bits (the probe is not AssignSor,
    // sink-power RM, or DP training — those are gate-5 RM steps).
    let read_fails = sink.read_fails() || cfg.fault == FaultPoint::AuxTimeout;
    let write_fails = sink.write_fails()
        || cfg.fault == FaultPoint::AuxTimeout
        || cfg.fault == FaultPoint::AuxNack;
    if read_fails || write_fails || fail_at == Some(E2eStage::Aux) {
        return e2e_fail(
            E2eStage::Aux,
            ForwardStep::SinkPowerD0,
            prefix,
            E2ePartial {
                aux_ok: false,
                rm_plan_len: 0,
                rm_idx: None,
                trained: None,
                owner: 0,
                core: 0,
                window: 0,
                finished: None,
            },
        );
    }

    // Trained config: first planner-ladder config (in plan order) the
    // sink trains at with payload fit. AUX alone never produces this —
    // the RM DpCtrlTrain step below is what trains the transmitter.
    let trained = {
        let inputs = TrainInputs {
            subdevice: cfg.subdevice,
            display_id: cfg.display_id,
            pixel_clock_khz: 148_500,
            bpp: cfg.bpp,
            caps: cfg.caps,
        };
        let mut found: Option<TrainConfig> = None;
        if let Ok(plan) = dp_train_sequence::dp_train_sequence(&inputs) {
            let mut i = 0;
            while i < plan.len {
                if let Some(Some(TrainStep::DpCtrlSetLink { rate, lanes, fec })) = plan.steps.get(i)
                {
                    let cand = TrainConfig {
                        rate: *rate,
                        lanes: *lanes,
                        fec: *fec,
                    };
                    if sink.cr_done(cand.rate)
                        && sink.eq_done(cand.rate)
                        && sink.link_config_readback(cand) == cand
                        && dp_train_sequence::effective_available(cand.rate, cand.lanes, cand.fec)
                            >= dp_link_model::required_mbps(148_500, cfg.bpp)
                    {
                        found = Some(cand);
                        break;
                    }
                }
                i += 1;
            }
        }
        found
    };
    let trained = match trained {
        Some(c) => c,
        None => {
            return e2e_fail(
                E2eStage::RmTrain,
                ForwardStep::DpCtrlTrain,
                prefix,
                E2ePartial {
                    aux_ok: true,
                    rm_plan_len: 0,
                    rm_idx: None,
                    trained: None,
                    owner: 0,
                    core: 0,
                    window: 0,
                    finished: None,
                },
            );
        }
    };

    // ---- Stage RmTrain (gate 5, G5-3c): source-side RM sequence on
    // the GSP-RM options path (no serializer MAIN_LINK_CTRL bracket).
    let seq_inputs = SequenceInputs {
        display_id: cfg.display_id,
        supported_mask: cfg.display_id,
        dfp_signal: gate5_rm_sequence_model::DFP_SIGNAL_DP,
        num_heads: 4,
        num_sors: 4,
        lane_count: u32::from(trained.lanes),
        link_bw: rate_code(trained.rate),
        head_idx: u32::from(head8),
        head_active: false,
        sor_number: 0,
        gcp_packet: [0; gate5_rm_sequence_model::MAX_OD_PACKET],
        avi_packet: [0; gate5_rm_sequence_model::MAX_OD_PACKET],
        supervisor: SupervisorMode::FullRmInternal,
        // Honest values for this sink: the AUX probe already powered the
        // sink D0, FEC follows the caps intersection, post-LT adjust is
        // UNVERIFIED for this sink (false), first training is Normal.
        sink_power_on_before_lt: false,
        fec_requested: cfg.caps.fec,
        post_lt_adjust_supported: false,
        train_type: TrainType::Normal,
    };
    let rm_plan = match gate5_rm_sequence_model::plan_sequence_with_options(
        &seq_inputs,
        &gate5_rm_sequence_model::SequenceOptions::GSP_RM,
    ) {
        Ok(p) => p,
        Err(_) => {
            return e2e_fail(
                E2eStage::RmTrain,
                ForwardStep::DpCtrlTrain,
                prefix,
                E2ePartial {
                    aux_ok: true,
                    rm_plan_len: 0,
                    rm_idx: None,
                    trained: Some(trained),
                    owner: 0,
                    core: 0,
                    window: 0,
                    finished: None,
                },
            );
        }
    };
    // RM allocations + SOR assignment complete before training.
    prefix = prefix_with(prefix, ForwardStep::AllocRootCaps);
    prefix = prefix_with(prefix, ForwardStep::AssignSor);
    let rm_idx = rm_plan.index_of(gate5_rm_sequence_model::StepKind::DpCtrlTrain);
    let train_at_gate5 = match rm_idx {
        Some(i) => match rm_plan.steps.get(i) {
            Some(s) => {
                s.min_gate() == RmGate::Gate5
                    && !gate5_rm_sequence_model::can_issue_at(s.kind, RmGate::Gate4a)
            }
            None => false,
        },
        None => false,
    };
    let rm_trained = train_at_gate5
        && sink.cr_done(trained.rate)
        && sink.eq_done(trained.rate)
        && sink.link_config_readback(trained) == trained
        && gate5_rm_sequence_model::dp_ctrl_err_clean(0);
    if !rm_trained || fail_at == Some(E2eStage::RmTrain) {
        return e2e_fail(
            E2eStage::RmTrain,
            ForwardStep::DpCtrlTrain,
            prefix,
            E2ePartial {
                aux_ok: true,
                rm_plan_len: rm_plan.len,
                rm_idx,
                trained: Some(trained),
                owner: 0,
                core: 0,
                window: 0,
                finished: None,
            },
        );
    }
    prefix = prefix_with(prefix, ForwardStep::DpCtrlTrain);
    prefix = prefix_with(prefix, ForwardStep::ConfigStream);

    // Route glue (Y5) resolved from the ASSIGN_SOR readback fixture so
    // DP_CONFIG_STREAM carries the assigned SOR/link (never cfg.sor
    // directly). sor_links are the OR-link fixture (all DP-A).
    let mut assign_rb = [0u8; gate5_rm_sequence_model::DfpAssignSorParams::SIZE];
    let sor_slot = 40usize.saturating_add(usize::from(cfg.sor).saturating_mul(8));
    let _ = put_u32_le(&mut assign_rb, sor_slot, cfg.display_id);
    let _ = put_u32_le(
        &mut assign_rb,
        sor_slot.saturating_add(4),
        gate5_rm_sequence_model::SOR_TYPE_SINGLE,
    );
    let (route_sor, route_protocol) = match gate5_rm_sequence_model::route_sor_and_protocol(
        &assign_rb,
        cfg.display_id,
        &[1, 1, 1, 1],
    ) {
        Ok(v) => v,
        Err(_) => {
            return e2e_fail(
                E2eStage::RmTrain,
                ForwardStep::ConfigStream,
                prefix,
                E2ePartial {
                    aux_ok: true,
                    rm_plan_len: rm_plan.len,
                    rm_idx,
                    trained: Some(trained),
                    owner: 0,
                    core: 0,
                    window: 0,
                    finished: None,
                },
            );
        }
    };

    // G5-3e: compute SST stream params (nouveau watermark math) and
    // apply them to the DP_CONFIG_STREAM params; encoded words at
    // offsets 24 (hBlankSym) / 28 (vBlankSym) / 76 (waterMark) must
    // match the computed values end-to-end.
    let stream_timing = DpStreamTiming {
        pixel_clock_hz: 148_500_000,
        surface_width: TARGET_WIDTH,
        raster_width: 2200,
        bits_per_component: 8,
        enhanced_framing: true,
        increased_watermark: false,
    };
    let link_hz_per_lane = u64::from(trained.rate.raw_mbps_per_lane()).saturating_mul(100_000); // nouveau minRate: raw Mb/s * 1e5 = symbols/s
    let stream_words = match compute_dp_stream_watermark(
        &stream_timing,
        link_hz_per_lane,
        u32::from(trained.lanes),
    ) {
        Ok(sp) => {
            let mut params = DpConfigStreamParams::sst_default(
                u32::from(head8),
                u32::from(route_sor),
                route_protocol == DpProtocol::B,
            );
            params.apply_stream_params(&sp);
            let mut buf = [0u8; DpConfigStreamParams::SIZE];
            params.encode(&mut buf);
            let h_ok = u32_at_le(&buf, 24) == sp.h_blank_sym;
            let v_ok = u32_at_le(&buf, 28) == sp.v_blank_sym;
            let w_ok = u32_at_le(&buf, 76) == sp.watermark;
            if !(h_ok && v_ok && w_ok) {
                return e2e_fail(
                    E2eStage::RmTrain,
                    ForwardStep::ConfigStream,
                    prefix,
                    E2ePartial {
                        aux_ok: true,
                        rm_plan_len: rm_plan.len,
                        rm_idx,
                        trained: Some(trained),
                        owner: 0,
                        core: 0,
                        window: 0,
                        finished: None,
                    },
                );
            }
            (sp.watermark, sp.h_blank_sym, sp.v_blank_sym)
        }
        Err(_) => {
            return e2e_fail(
                E2eStage::RmTrain,
                ForwardStep::ConfigStream,
                prefix,
                E2ePartial {
                    aux_ok: true,
                    rm_plan_len: rm_plan.len,
                    rm_idx,
                    trained: Some(trained),
                    owner: 0,
                    core: 0,
                    window: 0,
                    finished: None,
                },
            );
        }
    };

    if stop_after_verify {
        // Gate-5a-only stop: RM link verified, zero EVO emitted.
        return FullLadderReport {
            outcome: E2eOutcome::Complete,
            aux_probe_ok: true,
            rm_plan_len: rm_plan.len,
            rm_train_step_idx: rm_idx,
            trained: Some(trained),
            owner_dwords: 0,
            core_dwords: 0,
            window_dwords: 0,
            updates_finished: None,
            notify_ops: 0,
            flip_completed: false,
            stream_watermark: stream_words.0,
            stream_hblank_sym: stream_words.1,
            stream_vblank_sym: stream_words.2,
            completed_mask: prefix,
            rollback: None,
            gate_deny_after: false,
        };
    }

    // ---- Stage ScanoutBind (G5-5): geometry + placement + session.
    let geometry = ScanoutGeometry {
        width: TARGET_WIDTH,
        height: TARGET_HEIGHT,
        bytes_per_pixel: 4,
        pitch_bytes: cfg.surface_pitch_bytes,
        layout: ScanoutLayout::Pitch,
    };
    let handle = AllocationHandle {
        id: 1,
        kind: PhysicalSegmentKind::VramVisible,
        base: cfg.surface_gpu_va,
        size: u64::from(cfg.surface_pitch_bytes) * u64::from(TARGET_HEIGHT),
        pinned: true,
        evictable: false,
    };
    let bind_ok = ScanoutAlloc::bind(arch_for_bind(cfg.generation), &handle, geometry).is_ok();
    let mut session = super::present_model::ScanoutSession::new(cfg.display_id, 2200, 1125, 1080);
    let session_ok = bind_ok
        && session.commit(0).is_ok()
        && session.note_resident(0, true).is_ok()
        && session.set_address(0, 0, cfg.surface_gpu_va).is_ok();
    if !session_ok || fail_at == Some(E2eStage::ScanoutBind) {
        return e2e_fail(
            E2eStage::ScanoutBind,
            ForwardStep::AllocIsoResources,
            prefix,
            E2ePartial {
                aux_ok: true,
                rm_plan_len: rm_plan.len,
                rm_idx,
                trained: Some(trained),
                owner: 0,
                core: 0,
                window: 0,
                finished: None,
            },
        );
    }
    prefix = prefix_with(prefix, ForwardStep::AllocIsoResources);
    prefix = prefix_with(prefix, ForwardStep::RegisterPushBuffers);
    prefix = prefix_with(prefix, ForwardStep::AllocChannels);

    // ---- Stage MethodEncode (G5-2): real EVO method streams, routed
    // by the ASSIGN_SOR glue resolved above (route_sor/route_protocol).
    let stream_rate = match trained.rate {
        LinkRate::Rbr => Some(DpRate::Rbr),
        LinkRate::Hbr2 => Some(DpRate::Hbr2),
        LinkRate::Hbr3 => Some(DpRate::Hbr3),
        LinkRate::Hbr => None,
    };
    let mut owner_words = [0u32; evo_method_stream::OWNER_DWORDS];
    let mut core_words = [0u32; evo_method_stream::CORE_DWORDS];
    let mut window_words = [0u32; evo_method_stream::WINDOW_DWORDS];
    // G5-1/G5-2 unified descriptors: ISO program resolved from the
    // surface offset/pitch/format contract, whole-VRAM ISO ctx-dma from
    // the channel model, notifier slots bound via NotifierCtxDma.
    let surface_dma = IsoCtxDma::whole_vram(cfg.context_dma_iso, 0x1_0000_0000);
    let iso_program = super::present_model::program_iso_params(
        cfg.context_dma_iso,
        cfg.surface_gpu_va.saturating_sub(cfg.context_dma_base),
        cfg.surface_pitch_bytes,
        1920,
        PresentFormat::X8R8G8B8,
    );
    let core_notifier_dma = NotifierCtxDma::for_slot(0x1001, 0x20_0000, 0);
    let window_notifier_dma = NotifierCtxDma::for_slot(0x1002, 0x20_1000, 0);
    let encoded = match (
        stream_rate,
        surface_dma,
        iso_program,
        core_notifier_dma,
        window_notifier_dma,
    ) {
        (Some(rate), Some(surface_dma), Ok(iso_program), Some(core_dma), Some(window_dma)) => {
            let stream_cfg = StreamFirstModeset {
                route: Route {
                    display_id: cfg.display_id,
                    head: head8,
                    sor: route_sor,
                    window: cfg.window,
                    protocol: route_protocol,
                    window_ownership: WindowOwnership::Unassigned,
                },
                trained_link: TrainedDpLink {
                    rate,
                    lanes: trained.lanes,
                },
                surface: iso_program,
                surface_dma,
                core_notifier: StreamNotifier {
                    dma: core_dma,
                    record_index: 0,
                },
                window_notifier: StreamNotifier {
                    dma: window_dma,
                    record_index: 0,
                },
            };
            evo_method_stream::encode_1080p60(
                &stream_cfg,
                edid_bytes,
                &mut owner_words,
                &mut core_words,
                &mut window_words,
            )
        }
        _ => Err(evo_method_stream::BuildError::InvalidRoute),
    };
    let owner_len = match encoded {
        Ok(n) => n,
        Err(_) => {
            return e2e_fail(
                E2eStage::MethodEncode,
                ForwardStep::ArmNotifiers,
                prefix,
                E2ePartial {
                    aux_ok: true,
                    rm_plan_len: rm_plan.len,
                    rm_idx,
                    trained: Some(trained),
                    owner: 0,
                    core: 0,
                    window: 0,
                    finished: None,
                },
            );
        }
    };
    if fail_at == Some(E2eStage::MethodEncode) {
        return e2e_fail(
            E2eStage::MethodEncode,
            ForwardStep::ArmNotifiers,
            prefix,
            E2ePartial {
                aux_ok: true,
                rm_plan_len: rm_plan.len,
                rm_idx,
                trained: Some(trained),
                owner: owner_len,
                core: evo_method_stream::CORE_DWORDS,
                window: evo_method_stream::WINDOW_DWORDS,
                finished: None,
            },
        );
    }
    prefix = prefix_with(prefix, ForwardStep::ArmNotifiers);
    prefix = prefix_with(prefix, ForwardStep::PublishCore);
    prefix = prefix_with(prefix, ForwardStep::PublishWindow);

    // Notifier memory (real snapshot words, not method words): arm both
    // slots, then the simulated hardware writes FINISHED records after
    // the UPDATE publish. updates_finished over NOTIFIER memory must be
    // proven before the head is armed (Y4).
    let mut core_mem = [0u32; 4];
    let mut window_mem = [0u32; 4];
    let _ = super::evo_notifier::arm_notifier(&mut core_mem);
    let _ = super::evo_notifier::arm_notifier(&mut window_mem);
    if fail_at != Some(E2eStage::HwVblank) {
        finish_notifier(&mut core_mem);
        finish_notifier(&mut window_mem);
    }
    let finished = evo_method_stream::updates_finished(&core_mem, &window_mem).ok();
    if finished != Some(true) || fail_at == Some(E2eStage::HwVblank) {
        return e2e_fail(
            E2eStage::HwVblank,
            ForwardStep::ArmHead,
            prefix,
            E2ePartial {
                aux_ok: true,
                rm_plan_len: rm_plan.len,
                rm_idx,
                trained: Some(trained),
                owner: owner_len,
                core: evo_method_stream::CORE_DWORDS,
                window: evo_method_stream::WINDOW_DWORDS,
                finished,
            },
        );
    }

    // ---- Stage HwVblank+FlipLatch (G5-4): armed head is the only source.
    let mut chain = VblankNotifyChain::new(cfg.display_id, 2200, 1125, 1080);
    // Arm, then mark running from the latched CORE head state (the ISR
    // observes AWAKE only after the EVO UPDATE above actually publishes).
    let armed = finished == Some(true)
        && chain.arm_head(head8).is_ok()
        && chain.set_head_running(head8, true).is_ok();
    if armed {
        prefix = prefix_with(prefix, ForwardStep::ArmHead);
    }
    chain.control_interrupt(InterruptKind::CrtcVsync, true);
    let queued = chain
        .queue_flip(FlipRequest {
            present_id: cfg.present_id,
            address: cfg.surface_gpu_va,
            segment: 0,
            pitch_bytes: cfg.surface_pitch_bytes,
            format: PresentFormat::X8R8G8B8,
        })
        .is_ok();
    // G5-4 fast path: ISR-latched address must match before any counter
    // advances. FlipLatch injection corrupts the latch address.
    let hw_addr = if fail_at == Some(E2eStage::FlipLatch) {
        cfg.surface_gpu_va ^ 0x1000
    } else {
        cfg.surface_gpu_va
    };
    let plan = if armed && queued {
        chain.hardware_vblank_proven(
            head8,
            hw_addr,
            super::evo_notifier::NotifierClass::C67dCore,
            &core_mem,
        )
    } else {
        Err(super::vblank_notify_model::ChainError::NoVblankSource)
    };
    let (notify_ops, flip_done) = match &plan {
        Ok(pl) => {
            let mut done = false;
            let mut i = 0;
            while i < pl.len {
                if let Some(Some(NotifyOp::CompleteFlip { .. })) = pl.ops.get(i) {
                    done = true;
                }
                i += 1;
            }
            (count_notify_ops(pl), done)
        }
        Err(_) => (0, false),
    };
    if !flip_done {
        return e2e_fail(
            E2eStage::FlipLatch,
            ForwardStep::SetVisible,
            prefix,
            E2ePartial {
                aux_ok: true,
                rm_plan_len: rm_plan.len,
                rm_idx,
                trained: Some(trained),
                owner: owner_len,
                core: evo_method_stream::CORE_DWORDS,
                window: evo_method_stream::WINDOW_DWORDS,
                finished,
            },
        );
    }
    // Latch mismatch probe: the hw-latched address must equal programmed.
    let latch_ok = chain.report_hw_latch(cfg.surface_gpu_va).is_ok();
    let visible_ok = latch_ok && session.set_visibility(0, true).is_ok();
    if !visible_ok {
        return e2e_fail(
            E2eStage::FlipLatch,
            ForwardStep::SetVisible,
            prefix,
            E2ePartial {
                aux_ok: true,
                rm_plan_len: rm_plan.len,
                rm_idx,
                trained: Some(trained),
                owner: owner_len,
                core: evo_method_stream::CORE_DWORDS,
                window: evo_method_stream::WINDOW_DWORDS,
                finished,
            },
        );
    }
    // SetVisible completes the forward prefix; nothing follows it.
    prefix = prefix_with(prefix, ForwardStep::SetVisible);

    FullLadderReport {
        outcome: E2eOutcome::Complete,
        aux_probe_ok: true,
        rm_plan_len: rm_plan.len,
        rm_train_step_idx: rm_idx,
        trained: Some(trained),
        owner_dwords: owner_len,
        core_dwords: evo_method_stream::CORE_DWORDS,
        window_dwords: evo_method_stream::WINDOW_DWORDS,
        updates_finished: finished,
        notify_ops,
        flip_completed: true,
        stream_watermark: stream_words.0,
        stream_hblank_sym: stream_words.1,
        stream_vblank_sym: stream_words.2,
        completed_mask: prefix,
        rollback: None,
        gate_deny_after: false,
    }
}

fn u32_at_le(bytes: &[u8], off: usize) -> u32 {
    match bytes.get(off..off.saturating_add(4)) {
        Some(s) => match <[u8; 4]>::try_from(s) {
            Ok(a) => u32::from_le_bytes(a),
            Err(_) => 0,
        },
        None => 0,
    }
}

/// Simulated hardware notifier completion record (status FINISHED=2 in
/// bits 31:30, field+immediate bits 8/9, present count 1) — the words
/// the engine writes into notifier memory after an UPDATE publishes.
fn finish_notifier(mem: &mut [u32; 4]) {
    if let Some(w) = mem.first_chunk_mut::<4>() {
        w[0] = 0x8000_0301;
        w[1] = 1;
        w[2] = 0x1000;
        w[3] = 0;
    }
}

#[cfg(test)]
#[path = "first_modeset_model/tests.rs"]
mod tests;
