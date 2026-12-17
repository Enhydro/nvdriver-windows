//! Per-connector HPD debounce FSM implementation for `child_model::hotplug`.
//!
//! Pure `[A]` model; no hardware debounce or IRQ programming is claimed.

use super::super::{ConnectorInput, HpdAwareness};
use super::{
    validate_edid_stamp, EdidStamp, HotplugError, HotplugOutcome, HotplugState, HpdSignal,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PendingLevel {
    Connect { since: u32 },
    Disconnect { since: u32 },
}

/// Per-connector HPD debounce FSM with a monotonic EDID generation
/// counter. `AlwaysConnected` starts connected and ignores HPD level/pulse
/// signals so the legacy always-connected answer stays unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HotplugFsm {
    awareness: HpdAwareness,
    debounce_ticks: u32,
    /// Stable state: only Unknown, Connected, or Disconnected.
    stable: HotplugState,
    pending: Option<PendingLevel>,
    last_tick: Option<u32>,
    pub(super) edid_generation: u64,
    refetch_required: bool,
}

impl HotplugFsm {
    /// Construct a connector FSM. Zero debounce is refused fail-closed.
    pub const fn new(awareness: HpdAwareness, debounce_ticks: u32) -> Result<Self, HotplugError> {
        if debounce_ticks == 0 {
            return Err(HotplugError::ZeroDebounce);
        }
        let stable = match awareness {
            HpdAwareness::AlwaysConnected => HotplugState::Connected,
            HpdAwareness::Interruptible => HotplugState::Unknown,
        };
        Ok(Self {
            awareness,
            debounce_ticks,
            stable,
            pending: None,
            last_tick: None,
            edid_generation: 0,
            refetch_required: false,
        })
    }

    pub const fn awareness(&self) -> HpdAwareness {
        self.awareness
    }

    /// Debouncing state if a candidate transition is pending, else stable.
    pub const fn state(&self) -> HotplugState {
        match self.pending {
            Some(PendingLevel::Connect { .. }) => HotplugState::DebouncingConnect,
            Some(PendingLevel::Disconnect { .. }) => HotplugState::DebouncingDisconnect,
            None => self.stable,
        }
    }

    /// Last debounced stable answer (never a Debouncing* state).
    pub const fn stable_state(&self) -> HotplugState {
        self.stable
    }

    pub const fn edid_generation(&self) -> u64 {
        self.edid_generation
    }

    pub const fn refetch_required(&self) -> bool {
        self.refetch_required
    }

    fn outcome(
        &self,
        transition: Option<bool>,
        refetch_edid: bool,
        short_pulse: bool,
    ) -> HotplugOutcome {
        HotplugOutcome {
            state: self.state(),
            transition,
            refetch_edid,
            short_pulse,
            edid_generation: self.edid_generation,
        }
    }

    fn check_tick(&self, now: u32) -> Result<(), HotplugError> {
        match self.last_tick {
            Some(last) if now < last => Err(HotplugError::TimeWentBackwards),
            _ => Ok(()),
        }
    }

    fn bump_generation(&mut self) -> Result<u64, HotplugError> {
        match self.edid_generation.checked_add(1) {
            Some(next) => {
                self.edid_generation = next;
                Ok(next)
            }
            None => Err(HotplugError::GenerationExhausted),
        }
    }

    /// Apply one HPD observation at monotonic caller tick `now`.
    /// Non-monotonic timestamps and generation overflow fail closed with no
    /// state mutation.
    pub fn observe(&mut self, signal: HpdSignal, now: u32) -> Result<HotplugOutcome, HotplugError> {
        self.check_tick(now)?;
        if matches!(self.awareness, HpdAwareness::AlwaysConnected) {
            return Ok(self.observe_always_connected(signal, now));
        }
        match signal {
            HpdSignal::ShortPulse => self.observe_short_pulse(now),
            HpdSignal::LevelHigh => self.observe_level_high(now),
            HpdSignal::LevelLow => self.observe_level_low(now),
        }
    }

    fn observe_always_connected(&mut self, signal: HpdSignal, now: u32) -> HotplugOutcome {
        self.last_tick = Some(now);
        HotplugOutcome {
            state: HotplugState::Connected,
            transition: None,
            refetch_edid: false,
            short_pulse: matches!(signal, HpdSignal::ShortPulse),
            edid_generation: self.edid_generation,
        }
    }

    fn observe_short_pulse(&mut self, now: u32) -> Result<HotplugOutcome, HotplugError> {
        if matches!(self.stable, HotplugState::Connected) {
            self.bump_generation()?;
            self.refetch_required = true;
        }
        self.last_tick = Some(now);
        let refetch = self.refetch_required;
        Ok(self.outcome(None, refetch, true))
    }

    fn observe_level_high(&mut self, now: u32) -> Result<HotplugOutcome, HotplugError> {
        if matches!(self.stable, HotplugState::Connected) {
            // High cancels any pending disconnect without an edge.
            self.pending = None;
            self.last_tick = Some(now);
            return Ok(self.outcome(None, false, false));
        }
        match self.pending {
            Some(PendingLevel::Connect { since }) if now - since >= self.debounce_ticks => {
                self.bump_generation()?;
                self.pending = None;
                self.stable = HotplugState::Connected;
                self.refetch_required = true;
                self.last_tick = Some(now);
                Ok(self.outcome(Some(true), true, false))
            }
            Some(PendingLevel::Connect { .. }) => {
                self.last_tick = Some(now);
                Ok(self.outcome(None, false, false))
            }
            _ => {
                self.pending = Some(PendingLevel::Connect { since: now });
                self.last_tick = Some(now);
                Ok(self.outcome(None, false, false))
            }
        }
    }

    fn observe_level_low(&mut self, now: u32) -> Result<HotplugOutcome, HotplugError> {
        if matches!(self.stable, HotplugState::Disconnected) {
            self.pending = None;
            self.last_tick = Some(now);
            return Ok(self.outcome(None, false, false));
        }
        if matches!(self.stable, HotplugState::Unknown) {
            self.settle_unknown_low(now);
            self.last_tick = Some(now);
            return Ok(self.outcome(None, false, false));
        }
        // Stable Connected: low is only a candidate disconnect.
        match self.pending {
            Some(PendingLevel::Disconnect { since }) if now - since >= self.debounce_ticks => {
                self.bump_generation()?;
                self.pending = None;
                self.stable = HotplugState::Disconnected;
                self.refetch_required = false;
                self.last_tick = Some(now);
                Ok(self.outcome(Some(false), false, false))
            }
            Some(PendingLevel::Disconnect { .. }) => {
                self.last_tick = Some(now);
                Ok(self.outcome(None, false, false))
            }
            _ => {
                self.pending = Some(PendingLevel::Disconnect { since: now });
                self.last_tick = Some(now);
                Ok(self.outcome(None, false, false))
            }
        }
    }

    fn settle_unknown_low(&mut self, now: u32) {
        match self.pending {
            Some(PendingLevel::Disconnect { since }) => {
                if now - since >= self.debounce_ticks {
                    self.pending = None;
                    self.stable = HotplugState::Disconnected;
                }
            }
            _ => self.pending = Some(PendingLevel::Disconnect { since: now }),
        }
    }

    /// Accept an EDID fetch only while stably connected and matching the
    /// current generation. Clears the refetch flag on success.
    pub fn accept_edid(&mut self, stamp: EdidStamp) -> Result<EdidStamp, HotplugError> {
        if !matches!(self.stable, HotplugState::Connected) {
            return Err(HotplugError::NotConnected);
        }
        let accepted = validate_edid_stamp(self.edid_generation, stamp)?;
        self.refetch_required = false;
        Ok(accepted)
    }

    /// Derive the `ConnectorInput` for `plan_discovery` from the *stable*
    /// debounced state plus an EDID stamp (validated against the current
    /// generation). Transient debounce never changes the reported answer.
    pub fn connector_input(
        &self,
        index: u8,
        edid: Option<EdidStamp>,
    ) -> Result<ConnectorInput, HotplugError> {
        let (polled, present) = self.stable_poll_present()?;
        let (edid_blocks, edid_tag) = self.resolve_edid(present, edid)?;
        Ok(ConnectorInput {
            index,
            polled,
            present,
            edid_blocks,
            edid_tag,
        })
    }

    fn stable_poll_present(&self) -> Result<(bool, bool), HotplugError> {
        match self.awareness {
            HpdAwareness::AlwaysConnected => Ok((true, true)),
            HpdAwareness::Interruptible => match self.stable {
                HotplugState::Connected => Ok((true, true)),
                HotplugState::Disconnected => Ok((true, false)),
                HotplugState::Unknown => Ok((false, false)),
                HotplugState::DebouncingConnect | HotplugState::DebouncingDisconnect => {
                    Err(HotplugError::InvalidState)
                }
            },
        }
    }

    fn resolve_edid(
        &self,
        present: bool,
        edid: Option<EdidStamp>,
    ) -> Result<(u8, u64), HotplugError> {
        match edid {
            Some(stamp) => {
                let accepted = validate_edid_stamp(self.edid_generation, stamp)?;
                if present {
                    Ok((accepted.blocks, accepted.tag))
                } else {
                    Ok((0, accepted.tag))
                }
            }
            None => Ok((0, 0)),
        }
    }
}
