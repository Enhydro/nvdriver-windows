use super::types::{Stage, PANEL_DISPLAY_ID};
use crate::gpu::display::dp_link_model::LinkRate;
use crate::gpu::display::dp_train_sequence::LinkCaps;
use crate::gpu::display::evo_core::Generation;
use crate::gpu::display::scanout_plan::ScanoutArch;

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
