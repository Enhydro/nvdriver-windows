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
