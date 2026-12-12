#![forbid(unsafe_code)]

//! Pure G5-5 CP-3 publication/ack contract for the future EVO publisher.
//!
//! This state machine models ordering only. It performs no ring writes,
//! PUT/GET MMIO, waiting, or notifier DMA access. The caller supplies the
//! sampled GET counts and coherent notifier snapshots. The publisher
//! boundary owns both ring appends and the adjacent Core-then-Window PUTs.

use super::evo_notifier::{decode_notifier, NotifierClass, NotifierStatus, NOTIFIER_DWORDS};
use super::flip_chain_model::{FlipChain, FlipChainError};

pub const DEFAULT_GET_READ_CEILING_PER_CHANNEL: u16 = 8;
pub const MAX_PUBLISH_TRACE: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublishOutcome {
    InProgress,
    NotPublished,
    PutUncertain,
    HoldForQuiescence,
    Accepted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublishAckError {
    InvalidGetCeiling,
    WrongPhase,
    TraceOverflow,
    Chain(FlipChainError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublishEvent {
    Rearm,
    AppendCore,
    AppendWindow,
    PutCore,
    PutWindow,
    SampleCoreGets,
    SampleWindowGets,
    CoreFinished,
    WindowFinished,
    Ack,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Initial,
    Rearmed,
    Published,
    Sampled,
    Finished,
    NotPublished,
    PutUncertain,
    HoldForQuiescence,
    Accepted,
}

/// Bounded, inspectable trace for one publication attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PublishTrace {
    pub events: [Option<PublishEvent>; MAX_PUBLISH_TRACE],
    pub len: usize,
}

impl PublishTrace {
    const fn new() -> Self {
        Self {
            events: [None; MAX_PUBLISH_TRACE],
            len: 0,
        }
    }

    fn push(&mut self, event: PublishEvent) -> Result<(), PublishAckError> {
        // This fixed sequence has exactly ten possible events. Callers
        // cannot choose trace length or append events directly.
        if let Some(slot) = self.events.get_mut(self.len) {
            *slot = Some(event);
            self.len += 1;
            Ok(())
        } else {
            Err(PublishAckError::TraceOverflow)
        }
    }
}

/// Pure publisher/CP handshake. Construction requires an explicit
/// nonzero per-channel sampler ceiling; the default ceiling is a policy
/// value for host modeling, not a hardware timing claim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EvoPublishAck {
    phase: Phase,
    max_get_reads_per_channel: u16,
    core_appended_dwords: usize,
    window_appended_dwords: usize,
    trace: PublishTrace,
}

impl EvoPublishAck {
    pub const fn new(max_get_reads_per_channel: u16) -> Result<Self, PublishAckError> {
        if max_get_reads_per_channel == 0 {
            return Err(PublishAckError::InvalidGetCeiling);
        }
        Ok(Self {
            phase: Phase::Initial,
            max_get_reads_per_channel,
            core_appended_dwords: 0,
            window_appended_dwords: 0,
            trace: PublishTrace::new(),
        })
    }

    /// Record fresh notifier re-arm. Must precede any ring append.
    pub fn note_rearmed(&mut self) -> Result<(), PublishAckError> {
        if self.phase != Phase::Initial {
            return Err(PublishAckError::WrongPhase);
        }
        self.phase = Phase::Rearmed;
        self.trace.push(PublishEvent::Rearm)?;
        Ok(())
    }

    /// Publisher-owned append and interlocked Core-then-Window PUT pair.
    /// An empty stream is a refusal before any append or PUT. Once this
    /// returns `Ok`, the pair may have reached hardware and cannot be
    /// converted to a CP refusal by this sequencer.
    pub fn publish_pair(
        &mut self,
        core_dwords: &[u32],
        window_dwords: &[u32],
    ) -> Result<PublishOutcome, PublishAckError> {
        if self.phase != Phase::Rearmed {
            return Err(PublishAckError::WrongPhase);
        }
        if core_dwords.is_empty() || window_dwords.is_empty() {
            self.phase = Phase::NotPublished;
            return Ok(PublishOutcome::NotPublished);
        }
        self.core_appended_dwords = core_dwords.len();
        self.trace.push(PublishEvent::AppendCore)?;
        self.window_appended_dwords = window_dwords.len();
        self.trace.push(PublishEvent::AppendWindow)?;
        self.trace.push(PublishEvent::PutCore)?;
        self.trace.push(PublishEvent::PutWindow)?;
        self.phase = Phase::Published;
        Ok(PublishOutcome::InProgress)
    }

    /// Separate bounded sampler; there is no API that samples between
    /// the two PUTs. Exhaustion is ambiguous and therefore held.
    pub fn sample_gets(
        &mut self,
        core_reads: u16,
        window_reads: u16,
        core_caught_up: bool,
        window_caught_up: bool,
    ) -> Result<PublishOutcome, PublishAckError> {
        if self.phase != Phase::Published {
            return Err(PublishAckError::WrongPhase);
        }
        if core_reads > self.max_get_reads_per_channel
            || window_reads > self.max_get_reads_per_channel
        {
            self.phase = Phase::HoldForQuiescence;
            return Ok(PublishOutcome::HoldForQuiescence);
        }
        self.trace.push(PublishEvent::SampleCoreGets)?;
        self.trace.push(PublishEvent::SampleWindowGets)?;
        if !core_caught_up || !window_caught_up {
            self.phase = Phase::PutUncertain;
            return Ok(PublishOutcome::PutUncertain);
        }
        self.phase = Phase::Sampled;
        Ok(PublishOutcome::InProgress)
    }

    /// Require both coherent records to decode as FINISHED. A malformed
    /// or pending snapshot is held; GET reaching PUT alone is insufficient.
    pub fn observe_finished_records(
        &mut self,
        core_words: &[u32; NOTIFIER_DWORDS],
        window_words: &[u32; NOTIFIER_DWORDS],
    ) -> Result<PublishOutcome, PublishAckError> {
        if self.phase != Phase::Sampled {
            return Err(PublishAckError::WrongPhase);
        }
        let core = decode_notifier(NotifierClass::C67dCore, core_words);
        let window = decode_notifier(NotifierClass::C67eWindow, window_words);
        if !matches!(core, Ok(record) if record.status == NotifierStatus::Finished)
            || !matches!(window, Ok(record) if record.status == NotifierStatus::Finished)
        {
            self.phase = Phase::HoldForQuiescence;
            return Ok(PublishOutcome::HoldForQuiescence);
        }
        self.trace.push(PublishEvent::CoreFinished)?;
        self.trace.push(PublishEvent::WindowFinished)?;
        self.phase = Phase::Finished;
        Ok(PublishOutcome::InProgress)
    }

    /// CP-3 acceptance is possible only after re-arm, pair publication,
    /// bounded GET sampling, and both FINISHED records.
    pub fn note_program_accepted(
        &mut self,
        chain: &mut FlipChain,
        token: u64,
    ) -> Result<PublishOutcome, PublishAckError> {
        if self.phase != Phase::Finished {
            return Err(PublishAckError::WrongPhase);
        }
        chain
            .note_program_accepted(token)
            .map_err(PublishAckError::Chain)?;
        self.phase = Phase::Accepted;
        self.trace.push(PublishEvent::Ack)?;
        Ok(PublishOutcome::Accepted)
    }

    /// CP-3 refusal is legal only when this sequencer proved no PUT was
    /// published. Ambiguous/potentially published states never call it.
    pub fn note_program_refused(
        &mut self,
        chain: &mut FlipChain,
        token: u64,
        ts_ns: u64,
    ) -> Result<(), PublishAckError> {
        if self.phase != Phase::NotPublished {
            return Err(PublishAckError::WrongPhase);
        }
        chain
            .note_program_refused(token, ts_ns)
            .map_err(PublishAckError::Chain)?;
        Ok(())
    }

    pub const fn outcome(&self) -> Option<PublishOutcome> {
        match self.phase {
            Phase::NotPublished => Some(PublishOutcome::NotPublished),
            Phase::PutUncertain => Some(PublishOutcome::PutUncertain),
            Phase::HoldForQuiescence => Some(PublishOutcome::HoldForQuiescence),
            Phase::Accepted => Some(PublishOutcome::Accepted),
            _ => None,
        }
    }

    pub const fn trace(&self) -> PublishTrace {
        self.trace
    }

    pub const fn appended_dwords(&self) -> (usize, usize) {
        (self.core_appended_dwords, self.window_appended_dwords)
    }
}
