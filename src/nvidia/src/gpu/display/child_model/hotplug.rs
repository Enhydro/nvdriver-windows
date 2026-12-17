//! Hotplug debounce FSM + monotonic EDID generation counter.
//!
//! Pure D6 extension of `child_model`: the existing AlwaysConnected
//! discovery plan (`plan_discovery`/`encode_plan`) is untouched and stays
//! byte-identical. The FSM makes Interruptible debounce/hotplug decisions
//! explicit without claiming any hardware debounce or IRQ programming.
//!
//! WDK public-doc page names cited (no numeric values copied; every numeric
//! WDK enum/status is UNVERIFIED and excluded from the plan encoding):
//! "Enumerating child devices of a display adapter",
//! "DXGK_CHILD_DESCRIPTOR", "DxgkDdiQueryChildStatus",
//! "DxgkDdiQueryDeviceDescriptor", "DxgkCbIndicateChildStatus",
//! "DxgkDdiDisplayDetectControl".
//!
//! Evidence: every row `[A]` static analysis only. No VM/HW execution.

/// Default debounce window in caller-defined ticks. This is an offline
/// model policy, not a measured silicon debounce value [A].
pub const HPD_DEFAULT_DEBOUNCE_TICKS: u32 = 100;

/// HPD observation class. Level samples are distinct from a short pulse
/// (IRQ_HPD-class): a short pulse requests service/refetch and must never
/// be interpreted as a disconnect. Numeric wire/IRQ codes are UNVERIFIED.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HpdSignal {
    LevelLow,
    LevelHigh,
    ShortPulse,
}

/// Debounced connector states. `Debouncing*` keep the last stable answer
/// until the candidate level persists for the full debounce window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotplugState {
    Unknown,
    Connected,
    Disconnected,
    DebouncingConnect,
    DebouncingDisconnect,
}

/// Hotplug FSM failures (NOT numeric NTSTATUS; the KMD maps them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotplugError {
    /// Debounce window must be at least one tick (zero bypasses debounce).
    ZeroDebounce,
    /// An observation timestamp went backwards; the event is not applied.
    TimeWentBackwards,
    /// The monotonic EDID generation counter is exhausted (no wrap/reset).
    GenerationExhausted,
    /// An EDID stamp belongs to an older generation and must not be served.
    StaleEdidGeneration,
    /// An EDID fetch arrived while the connector is not stably connected.
    NotConnected,
    /// Internal stable state invariant violated; fail closed without panic.
    InvalidState,
}

/// EDID extent/tag fetched under one specific connection generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EdidStamp {
    pub generation: u64,
    pub blocks: u8,
    pub tag: u64,
}

impl EdidStamp {
    /// Empty EDID stamp for `generation` (no blocks yet).
    pub const fn empty(generation: u64) -> Self {
        Self {
            generation,
            blocks: 0,
            tag: 0,
        }
    }
}

/// Result of one HPD observation. `transition` is `Some(true)` only on a
/// stable disconnect->connected edge and `Some(false)` only on a stable
/// connected->disconnected edge; debounce and short pulses report `None`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HotplugOutcome {
    pub state: HotplugState,
    pub transition: Option<bool>,
    /// A fresh EDID fetch is required for `edid_generation`.
    pub refetch_edid: bool,
    /// True when the observation was a short HPD pulse.
    pub short_pulse: bool,
    pub edid_generation: u64,
}

mod fsm;
pub use fsm::HotplugFsm;

/// Fail-closed generation gate: an EDID stamp is valid only for the exact
/// current generation, so bytes from a previous sink/connection can never
/// be served to a new one.
pub const fn validate_edid_stamp(
    current_generation: u64,
    stamp: EdidStamp,
) -> Result<EdidStamp, HotplugError> {
    if stamp.generation != current_generation {
        Err(HotplugError::StaleEdidGeneration)
    } else {
        Ok(stamp)
    }
}

#[cfg(test)]
#[path = "hotplug/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "hotplug/edid/tests.rs"]
mod edid_tests;
