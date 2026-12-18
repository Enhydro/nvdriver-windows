#![forbid(unsafe_code)]

//! Pure G5-5 CP-3 publication/ack contract for the future EVO publisher.
//!
//! This state machine models ordering only. It performs no ring writes,
//! PUT/GET MMIO, waiting, or notifier DMA access. The caller supplies the
//! sampled GET counts and coherent notifier snapshots. The publisher
//! boundary owns both ring appends and the adjacent Core-then-Window PUTs.

use super::evo_notifier::{decode_notifier, NotifierClass, NotifierStatus, NOTIFIER_DWORDS};
use super::flip_chain_model::{FlipChain, FlipChainError};
use super::vblank_notify_model::PresentCountEpoch;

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

/// What the program-and-ack seat does with one publish outcome
/// (Hold-branch groundwork for `program_and_ack_head`): only
/// `Accepted` (bounded GET sampled, both channels FINISHED) may
/// sample-and-ack; `NotPublished` consumes the refusal batch;
/// every uncertain outcome retains `PendingAck` -- no ack and no
/// refusal -- until a later pass classifies it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublishAckAction {
    SampleAndAck,
    ConsumeRefusal,
    HoldRetainPendingAck,
}

/// Classify one [`PublishOutcome`] into its seat action (pure).
pub const fn ack_action(outcome: PublishOutcome) -> PublishAckAction {
    match outcome {
        PublishOutcome::Accepted => PublishAckAction::SampleAndAck,
        PublishOutcome::NotPublished => PublishAckAction::ConsumeRefusal,
        PublishOutcome::PutUncertain
        | PublishOutcome::HoldForQuiescence
        | PublishOutcome::InProgress => PublishAckAction::HoldRetainPendingAck,
    }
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

/// Receipt for one publisher-owned pushbuffer append. `Partial(n)` means
/// exactly `n` dwords were written before the append stopped; `Ambiguous`
/// means the written count cannot be established. Neither can be CP-refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppendReceipt {
    NotAttempted,
    Partial(usize),
    Ambiguous,
    Complete,
}

/// Receipt for one channel PUT operation. `Issued` means the ordered write
/// was issued; it does not prove that EVO consumed the ring. `Ambiguous`
/// means the caller cannot prove whether the write reached the device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PutReceipt {
    NotAttempted,
    Issued,
    Ambiguous,
}

/// Order observed around the two PUT operations. Only
/// `CoreThenWindowAdjacent` satisfies the interlock contract; all other
/// attempted orders remain uncertain and cannot advance to GET sampling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PutOrder {
    NotAttempted,
    CoreOnly,
    WindowOnly,
    CoreThenWindowAdjacent,
    WindowThenCore,
    CoreThenWindowInterleaved,
}

/// Bounded summary of the four publisher operations. It contains no address,
/// memory reference, or hardware capability and performs no IO itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PublishReceipt {
    pub core_append: AppendReceipt,
    pub window_append: AppendReceipt,
    pub core_put: PutReceipt,
    pub window_put: PutReceipt,
    pub put_order: PutOrder,
}

impl PublishReceipt {
    pub const NO_WRITES: Self = Self {
        core_append: AppendReceipt::NotAttempted,
        window_append: AppendReceipt::NotAttempted,
        core_put: PutReceipt::NotAttempted,
        window_put: PutReceipt::NotAttempted,
        put_order: PutOrder::NotAttempted,
    };

    pub const PAIRED_PUTS_ISSUED: Self = Self {
        core_append: AppendReceipt::Complete,
        window_append: AppendReceipt::Complete,
        core_put: PutReceipt::Issued,
        window_put: PutReceipt::Issued,
        put_order: PutOrder::CoreThenWindowAdjacent,
    };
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
        let receipt = if core_dwords.is_empty() || window_dwords.is_empty() {
            PublishReceipt::NO_WRITES
        } else {
            PublishReceipt::PAIRED_PUTS_ISSUED
        };
        self.publish_pair_with_receipt(core_dwords, window_dwords, receipt)
    }

    /// Classify the bounded append/PUT result of a real or simulated
    /// publisher. Only a complete Core+Window append followed by both
    /// ordered PUTs enters `Published`. A partial append with no PUT is held
    /// because the ring state may need quiescence; any attempted/ambiguous
    /// PUT is `PutUncertain` unless both PUTs were issued after both complete
    /// appends. Only a no-PUT result with no partial append is `NotPublished`
    /// and eligible for CP refusal.
    pub fn publish_pair_with_receipt(
        &mut self,
        core_dwords: &[u32],
        window_dwords: &[u32],
        receipt: PublishReceipt,
    ) -> Result<PublishOutcome, PublishAckError> {
        if self.phase != Phase::Rearmed {
            return Err(PublishAckError::WrongPhase);
        }
        self.core_appended_dwords = append_count(receipt.core_append, core_dwords.len());
        self.window_appended_dwords = append_count(receipt.window_append, window_dwords.len());

        if receipt.core_append != AppendReceipt::NotAttempted {
            self.trace.push(PublishEvent::AppendCore)?;
        }
        if receipt.window_append != AppendReceipt::NotAttempted {
            self.trace.push(PublishEvent::AppendWindow)?;
        }
        if receipt.core_put != PutReceipt::NotAttempted {
            self.trace.push(PublishEvent::PutCore)?;
        }
        if receipt.window_put != PutReceipt::NotAttempted {
            self.trace.push(PublishEvent::PutWindow)?;
        }

        let both_streams_nonempty = !core_dwords.is_empty() && !window_dwords.is_empty();
        let both_appends_complete = both_streams_nonempty
            && receipt.core_append == AppendReceipt::Complete
            && receipt.window_append == AppendReceipt::Complete;
        let any_put_attempted = receipt.core_put != PutReceipt::NotAttempted
            || receipt.window_put != PutReceipt::NotAttempted
            || receipt.put_order != PutOrder::NotAttempted;
        let both_puts_issued = receipt.core_put == PutReceipt::Issued
            && receipt.window_put == PutReceipt::Issued
            && receipt.put_order == PutOrder::CoreThenWindowAdjacent;

        if any_put_attempted {
            if both_appends_complete && both_puts_issued {
                self.phase = Phase::Published;
                return Ok(PublishOutcome::InProgress);
            }
            self.phase = Phase::PutUncertain;
            return Ok(PublishOutcome::PutUncertain);
        }

        let no_append_attempted = receipt.core_append == AppendReceipt::NotAttempted
            && receipt.window_append == AppendReceipt::NotAttempted;
        if no_append_attempted || both_appends_complete {
            self.phase = Phase::NotPublished;
            return Ok(PublishOutcome::NotPublished);
        }

        self.phase = Phase::HoldForQuiescence;
        Ok(PublishOutcome::HoldForQuiescence)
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

    /// Require both coherent records to decode as FINISHED **and** the
    /// core record's `PRESENT_COUNT` to be fresh in `epoch` (OQ-W1 /
    /// G5-7 Ruling 1). A malformed or pending snapshot is held; a
    /// replayed or serial-older count is held too (deny-default: it is
    /// never acked). GET reaching PUT alone is insufficient.
    ///
    /// `epoch` is the caller's persistent baseline for the core-channel
    /// record (the record the OQ-W1 proof uses). It must outlive this
    /// one-shot sequencer and be reset with
    /// `PresentCountEpoch::note_rearmed` wherever the S1b owner calls
    /// `VblankNotifyChain::note_notifier_rearmed` (R1). The window
    /// record is checked for FINISHED only: no open source proves the
    /// two channels share a `PRESENT_COUNT` sequence, so a second epoch
    /// is deliberately not assumed here.
    pub fn observe_finished_records(
        &mut self,
        core_words: &[u32; NOTIFIER_DWORDS],
        window_words: &[u32; NOTIFIER_DWORDS],
        epoch: &mut PresentCountEpoch,
    ) -> Result<PublishOutcome, PublishAckError> {
        if self.phase != Phase::Sampled {
            return Err(PublishAckError::WrongPhase);
        }
        let core = decode_notifier(NotifierClass::C67dCore, core_words);
        let window = decode_notifier(NotifierClass::C67eWindow, window_words);
        let (Ok(core), Ok(window)) = (core, window) else {
            self.phase = Phase::HoldForQuiescence;
            return Ok(PublishOutcome::HoldForQuiescence);
        };
        if core.status != NotifierStatus::Finished || window.status != NotifierStatus::Finished {
            self.phase = Phase::HoldForQuiescence;
            return Ok(PublishOutcome::HoldForQuiescence);
        }
        // The notifier keeps FINISHED until re-armed, so a replayed
        // record must not accept a later program. Stale holds.
        if !epoch.admit(core.present_count) {
            self.phase = Phase::HoldForQuiescence;
            return Ok(PublishOutcome::HoldForQuiescence);
        }
        self.trace.push(PublishEvent::CoreFinished)?;
        self.trace.push(PublishEvent::WindowFinished)?;
        epoch.note_accepted(core.present_count);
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
        // Ambiguous append counts are intentionally not fabricated; callers
        // must use the HoldForQuiescence outcome to retain those rings.
        (self.core_appended_dwords, self.window_appended_dwords)
    }
}

const fn append_count(receipt: AppendReceipt, stream_len: usize) -> usize {
    match receipt {
        AppendReceipt::NotAttempted => 0,
        AppendReceipt::Partial(written) => written,
        AppendReceipt::Ambiguous => 0,
        AppendReceipt::Complete => stream_len,
    }
}

#[cfg(test)]
#[path = "evo_publish_ack/tests.rs"]
mod tests;
