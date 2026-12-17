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
mod tests {
    use super::super::flip_chain_model::{
        FlipChain, FlipSubmit, FlipTiming, ProgramState, SyncMode,
    };
    use super::super::present_model::PresentFormat;
    use super::super::scanout_backing::ScanoutBacking;
    use super::*;

    const ADDRESS: u64 = 0x1_0000_0000;
    const PITCH: u32 = 7680;
    const FINISHED: [u32; NOTIFIER_DWORDS] = [0x8000_0001, 0, 1, 1];
    const NOT_FINISHED: [u32; NOTIFIER_DWORDS] = [0, 0, 0, 0];

    fn staged_chain() -> (FlipChain, u64) {
        let timing = FlipTiming {
            active_width: 1920,
            active_height: 1080,
            htotal: 2200,
            vtotal: 1125,
            vactive: 1080,
            pixel_clock_khz: 148_500,
        };
        let mut chain = FlipChain::new(0, 2, timing).unwrap();
        chain
            .register_buffer(
                0,
                ScanoutBacking {
                    alloc_id: 1,
                    gpu_va: ADDRESS,
                    pa: 0x20_0000,
                    size_bytes: 8_294_400,
                    pitch_bytes: PITCH,
                    format: PresentFormat::B8G8R8A8,
                },
            )
            .unwrap();
        chain.note_buffer_resident(0, true).unwrap();
        let staged = chain
            .submit_with_head(FlipSubmit {
                buffer: 0,
                address: ADDRESS,
                segment: 1,
                pitch_bytes: PITCH,
                format: PresentFormat::B8G8R8A8,
                sync: SyncMode::VsyncLocked,
            })
            .unwrap();
        (chain, staged.token)
    }

    #[test]
    fn ack_action_maps_every_outcome() {
        assert_eq!(
            ack_action(PublishOutcome::Accepted),
            PublishAckAction::SampleAndAck
        );
        assert_eq!(
            ack_action(PublishOutcome::NotPublished),
            PublishAckAction::ConsumeRefusal
        );
        assert_eq!(
            ack_action(PublishOutcome::PutUncertain),
            PublishAckAction::HoldRetainPendingAck
        );
        assert_eq!(
            ack_action(PublishOutcome::HoldForQuiescence),
            PublishAckAction::HoldRetainPendingAck
        );
        assert_eq!(
            ack_action(PublishOutcome::InProgress),
            PublishAckAction::HoldRetainPendingAck
        );
    }

    #[test]
    fn constructor_and_phase_ordering_fail_closed() {
        assert_eq!(
            EvoPublishAck::new(0),
            Err(PublishAckError::InvalidGetCeiling)
        );
        let mut seq = EvoPublishAck::new(1).unwrap();
        assert_eq!(
            seq.publish_pair(&[1], &[2]),
            Err(PublishAckError::WrongPhase)
        );
        assert_eq!(
            seq.sample_gets(0, 0, true, true),
            Err(PublishAckError::WrongPhase)
        );
        assert_eq!(
            seq.observe_finished_records(&FINISHED, &FINISHED),
            Err(PublishAckError::WrongPhase)
        );
        assert_eq!(seq.outcome(), None);
        assert_eq!(seq.note_rearmed(), Ok(()));
        assert_eq!(seq.note_rearmed(), Err(PublishAckError::WrongPhase));
        assert_eq!(seq.trace().len, 1);
    }

    #[test]
    fn empty_stream_is_refused_and_retires_chain_token_without_writes() {
        let (mut chain, token) = staged_chain();
        let mut seq = EvoPublishAck::new(4).unwrap();
        seq.note_rearmed().unwrap();
        assert_eq!(seq.publish_pair(&[], &[]), Ok(PublishOutcome::NotPublished));
        assert_eq!(seq.appended_dwords(), (0, 0));
        assert_eq!(seq.trace().len, 1);
        assert_eq!(seq.outcome(), Some(PublishOutcome::NotPublished));
        assert_eq!(seq.note_program_refused(&mut chain, token, 123), Ok(()));
        assert_eq!(chain.program_state(token), None);
    }

    #[test]
    fn receipt_classification_holds_partial_and_uncertain_put_states() {
        let mut partial = EvoPublishAck::new(2).unwrap();
        partial.note_rearmed().unwrap();
        let receipt = PublishReceipt {
            core_append: AppendReceipt::Partial(2),
            window_append: AppendReceipt::NotAttempted,
            core_put: PutReceipt::NotAttempted,
            window_put: PutReceipt::NotAttempted,
            put_order: PutOrder::NotAttempted,
        };
        assert_eq!(
            partial.publish_pair_with_receipt(&[1, 2, 3], &[4], receipt),
            Ok(PublishOutcome::HoldForQuiescence)
        );
        assert_eq!(partial.appended_dwords(), (2, 0));
        assert_eq!(partial.outcome(), Some(PublishOutcome::HoldForQuiescence));
        let trace = partial.trace();
        assert_eq!(trace.len, 2);
        assert_eq!(trace.events[0], Some(PublishEvent::Rearm));
        assert_eq!(trace.events[1], Some(PublishEvent::AppendCore));

        let mut ambiguous = EvoPublishAck::new(2).unwrap();
        ambiguous.note_rearmed().unwrap();
        let receipt = PublishReceipt {
            core_append: AppendReceipt::Ambiguous,
            ..PublishReceipt::NO_WRITES
        };
        assert_eq!(
            ambiguous.publish_pair_with_receipt(&[1], &[2], receipt),
            Ok(PublishOutcome::HoldForQuiescence)
        );
        assert_eq!(ambiguous.appended_dwords(), (0, 0));

        let mut wrong_order = EvoPublishAck::new(2).unwrap();
        wrong_order.note_rearmed().unwrap();
        let receipt = PublishReceipt {
            core_append: AppendReceipt::Complete,
            window_append: AppendReceipt::Complete,
            core_put: PutReceipt::Issued,
            window_put: PutReceipt::Issued,
            put_order: PutOrder::WindowThenCore,
        };
        assert_eq!(
            wrong_order.publish_pair_with_receipt(&[1], &[2], receipt),
            Ok(PublishOutcome::PutUncertain)
        );
        assert_eq!(wrong_order.appended_dwords(), (1, 1));
        assert_eq!(wrong_order.outcome(), Some(PublishOutcome::PutUncertain));
        assert_eq!(wrong_order.trace().len, 5);

        let mut put_after_partial = EvoPublishAck::new(2).unwrap();
        put_after_partial.note_rearmed().unwrap();
        let receipt = PublishReceipt {
            core_append: AppendReceipt::Partial(1),
            window_append: AppendReceipt::Complete,
            core_put: PutReceipt::Issued,
            window_put: PutReceipt::Issued,
            put_order: PutOrder::CoreThenWindowAdjacent,
        };
        assert_eq!(
            put_after_partial.publish_pair_with_receipt(&[1, 2], &[3], receipt),
            Ok(PublishOutcome::PutUncertain)
        );
        assert_eq!(put_after_partial.appended_dwords(), (1, 1));

        let mut complete_without_puts = EvoPublishAck::new(2).unwrap();
        complete_without_puts.note_rearmed().unwrap();
        let receipt = PublishReceipt {
            core_append: AppendReceipt::Complete,
            window_append: AppendReceipt::Complete,
            core_put: PutReceipt::NotAttempted,
            window_put: PutReceipt::NotAttempted,
            put_order: PutOrder::NotAttempted,
        };
        assert_eq!(
            complete_without_puts.publish_pair_with_receipt(&[1], &[2], receipt),
            Ok(PublishOutcome::NotPublished)
        );
        assert_eq!(complete_without_puts.appended_dwords(), (1, 1));
    }

    #[test]
    fn sample_gets_ceiling_exhaustion_and_uncertain_catch_up_are_final() {
        let mut over_ceiling = EvoPublishAck::new(2).unwrap();
        over_ceiling.note_rearmed().unwrap();
        assert_eq!(
            over_ceiling.publish_pair(&[1], &[2]),
            Ok(PublishOutcome::InProgress)
        );
        assert_eq!(
            over_ceiling.sample_gets(3, 0, true, true),
            Ok(PublishOutcome::HoldForQuiescence)
        );
        assert_eq!(
            over_ceiling.outcome(),
            Some(PublishOutcome::HoldForQuiescence)
        );
        assert_eq!(over_ceiling.trace().len, 5);

        let mut not_caught_up = EvoPublishAck::new(2).unwrap();
        not_caught_up.note_rearmed().unwrap();
        assert_eq!(
            not_caught_up.publish_pair(&[1], &[2]),
            Ok(PublishOutcome::InProgress)
        );
        assert_eq!(
            not_caught_up.sample_gets(2, 2, true, false),
            Ok(PublishOutcome::PutUncertain)
        );
        assert_eq!(not_caught_up.outcome(), Some(PublishOutcome::PutUncertain));
        assert_eq!(not_caught_up.trace().len, 7);
    }

    #[test]
    fn observe_finished_records_and_accept_require_both_finished() {
        let mut pending = EvoPublishAck::new(2).unwrap();
        pending.note_rearmed().unwrap();
        pending.publish_pair(&[1], &[2]).unwrap();
        pending.sample_gets(0, 0, true, true).unwrap();
        assert_eq!(
            pending.observe_finished_records(&FINISHED, &NOT_FINISHED),
            Ok(PublishOutcome::HoldForQuiescence)
        );
        assert_eq!(pending.outcome(), Some(PublishOutcome::HoldForQuiescence));

        let mut malformed = EvoPublishAck::new(2).unwrap();
        malformed.note_rearmed().unwrap();
        malformed.publish_pair(&[1], &[2]).unwrap();
        malformed.sample_gets(0, 0, true, true).unwrap();
        let garbage = [0xffff_ffffu32; NOTIFIER_DWORDS];
        assert_eq!(
            malformed.observe_finished_records(&garbage, &FINISHED),
            Ok(PublishOutcome::HoldForQuiescence)
        );

        let (mut chain, token) = staged_chain();
        let mut accepted = EvoPublishAck::new(2).unwrap();
        accepted.note_rearmed().unwrap();
        accepted.publish_pair(&[1], &[2]).unwrap();
        accepted.sample_gets(0, 0, true, true).unwrap();
        assert_eq!(
            accepted.observe_finished_records(&FINISHED, &FINISHED),
            Ok(PublishOutcome::InProgress)
        );
        assert_eq!(
            accepted.note_program_accepted(&mut chain, token),
            Ok(PublishOutcome::Accepted)
        );
        assert_eq!(chain.program_state(token), Some(ProgramState::Accepted));
        assert_eq!(accepted.outcome(), Some(PublishOutcome::Accepted));
        assert_eq!(
            accepted.note_program_accepted(&mut chain, token),
            Err(PublishAckError::WrongPhase)
        );
        assert_eq!(accepted.trace().len, MAX_PUBLISH_TRACE);
    }
}
