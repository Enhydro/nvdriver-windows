//! Fake publisher/executor for the completable-flip proof. Writes only to
//! test-owned ring buffers, models the G5-2 ordering with `EvoPublishAck`,
//! and applies the seat's hold / refusal / ack action to the real
//! `FlipChain`. No MMIO, PUT, GET, DMA, or hardware access exists here.

use nv_win_core::gpu::display::evo_notifier::NOTIFIER_DWORDS;
use nv_win_core::gpu::display::evo_publish_ack::{
    ack_action, AppendReceipt, EvoPublishAck, PublishAckAction, PublishOutcome, PublishReceipt,
    PublishTrace, PutOrder, PutReceipt, DEFAULT_GET_READ_CEILING_PER_CHANNEL,
};
use nv_win_core::gpu::display::flip_chain_model::{FlipChain, FlipChainBatch};
use nv_win_core::gpu::display::vblank_notify_model::PresentCountEpoch;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProgramMode {
    Happy,
    NotPublished,
    PutUncertain,
    HoldPartialAppend,
    HoldGetBudgetExhausted,
}

// Fixed fake streams written into test buffers only (even-length method
// dword pairs); the real encoder is not part of this pure-core proof.
pub(crate) const CORE_STREAM: [u32; 6] = [0xC67D_0001, 0xA1, 0xC67D_0002, 0xA2, 0xC67D_0003, 0xA3];
pub(crate) const WINDOW_STREAM: [u32; 8] = [
    0xC67E_0001,
    0xB1,
    0xC67E_0002,
    0xB2,
    0xC67E_0003,
    0xB3,
    0xC67E_0004,
    0xB4,
];

pub(crate) struct ProgramResult {
    pub(crate) outcome: PublishOutcome,
    pub(crate) action: PublishAckAction,
    pub(crate) trace: PublishTrace,
    pub(crate) refusal_batch: Option<FlipChainBatch>,
    pub(crate) core_get_reads: u16,
    pub(crate) window_get_reads: u16,
}

pub(crate) struct FakeExecutor {
    pub(crate) core_ring: Vec<u32>,
    pub(crate) window_ring: Vec<u32>,
    pub(crate) core_put: u32,
    pub(crate) window_put: u32,
    pub(crate) core_get: u32,
    pub(crate) window_get: u32,
}

impl FakeExecutor {
    pub(crate) fn new() -> Self {
        Self {
            core_ring: Vec::new(),
            window_ring: Vec::new(),
            core_put: 0,
            window_put: 0,
            core_get: 0,
            window_get: 0,
        }
    }

    fn append_core_all(&mut self) -> AppendReceipt {
        self.core_ring.extend_from_slice(&CORE_STREAM);
        AppendReceipt::Complete
    }

    fn append_window_all(&mut self) -> AppendReceipt {
        self.window_ring.extend_from_slice(&WINDOW_STREAM);
        AppendReceipt::Complete
    }

    fn put_core(&mut self) -> PutReceipt {
        self.core_put = self.core_ring.len() as u32;
        PutReceipt::Issued
    }

    fn put_window(&mut self) -> PutReceipt {
        self.window_put = self.window_ring.len() as u32;
        PutReceipt::Issued
    }

    fn append_and_put_pair(&mut self) -> PublishReceipt {
        let core_append = self.append_core_all();
        let window_append = self.append_window_all();
        let core_put = self.put_core();
        let window_put = self.put_window();
        PublishReceipt {
            core_append,
            window_append,
            core_put,
            window_put,
            put_order: PutOrder::CoreThenWindowAdjacent,
        }
    }

    fn append_pair_core_put_only(&mut self) -> PublishReceipt {
        let core_append = self.append_core_all();
        let window_append = self.append_window_all();
        let core_put = self.put_core();
        PublishReceipt {
            core_append,
            window_append,
            core_put,
            window_put: PutReceipt::NotAttempted,
            put_order: PutOrder::CoreOnly,
        }
    }

    fn append_partial_core(&mut self, dwords: &[u32]) -> AppendReceipt {
        self.core_ring.extend_from_slice(dwords);
        AppendReceipt::Partial(dwords.len())
    }

    pub(crate) fn program(
        &mut self,
        chain: &mut FlipChain,
        token: u64,
        mode: ProgramMode,
        words: &[u32; NOTIFIER_DWORDS],
        ts_ns: u64,
    ) -> ProgramResult {
        let ceiling = DEFAULT_GET_READ_CEILING_PER_CHANNEL;
        let mut seq = EvoPublishAck::new(ceiling).unwrap();
        seq.note_rearmed().unwrap();
        let (outcome, core_get_reads, window_get_reads) = match mode {
            ProgramMode::Happy => self.run_happy(&mut seq, chain, token, words, ceiling),
            ProgramMode::NotPublished => (run_not_published(&mut seq), 0, 0),
            ProgramMode::PutUncertain => (self.run_put_uncertain(&mut seq), 0, 0),
            ProgramMode::HoldPartialAppend => (self.run_hold_partial_append(&mut seq), 0, 0),
            ProgramMode::HoldGetBudgetExhausted => {
                (self.run_hold_get_budget(&mut seq, ceiling), 0, 0)
            }
        };
        let action = ack_action(outcome);
        let refusal_batch = match action {
            PublishAckAction::ConsumeRefusal => Some(
                chain
                    .note_program_refused(token, ts_ns)
                    .expect("the seat consumes a legal program-pending refusal"),
            ),
            PublishAckAction::SampleAndAck | PublishAckAction::HoldRetainPendingAck => None,
        };
        ProgramResult {
            outcome,
            action,
            trace: seq.trace(),
            refusal_batch,
            core_get_reads,
            window_get_reads,
        }
    }

    fn run_happy(
        &mut self,
        seq: &mut EvoPublishAck,
        chain: &mut FlipChain,
        token: u64,
        words: &[u32; NOTIFIER_DWORDS],
        ceiling: u16,
    ) -> (PublishOutcome, u16, u16) {
        let receipt = self.append_and_put_pair();
        assert_eq!(
            seq.publish_pair_with_receipt(&CORE_STREAM, &WINDOW_STREAM, receipt),
            Ok(PublishOutcome::InProgress)
        );
        let (core_reads, core_caught) = poll_get(&mut self.core_get, self.core_put, ceiling);
        let (window_reads, window_caught) =
            poll_get(&mut self.window_get, self.window_put, ceiling);
        assert_eq!(
            seq.sample_gets(core_reads, window_reads, core_caught, window_caught),
            Ok(PublishOutcome::InProgress)
        );
        let mut epoch = PresentCountEpoch::new();
        assert_eq!(
            seq.observe_finished_records(words, words, &mut epoch),
            Ok(PublishOutcome::InProgress)
        );
        assert_eq!(
            seq.note_program_accepted(chain, token),
            Ok(PublishOutcome::Accepted)
        );
        (PublishOutcome::Accepted, core_reads, window_reads)
    }

    fn run_put_uncertain(&mut self, seq: &mut EvoPublishAck) -> PublishOutcome {
        let receipt = self.append_pair_core_put_only();
        let outcome = seq
            .publish_pair_with_receipt(&CORE_STREAM, &WINDOW_STREAM, receipt)
            .unwrap();
        assert_eq!(outcome, PublishOutcome::PutUncertain);
        outcome
    }

    fn run_hold_partial_append(&mut self, seq: &mut EvoPublishAck) -> PublishOutcome {
        let core_append = self.append_partial_core(&CORE_STREAM[..2]);
        assert_eq!(core_append, AppendReceipt::Partial(2));
        let receipt = PublishReceipt {
            core_append,
            window_append: AppendReceipt::NotAttempted,
            core_put: PutReceipt::NotAttempted,
            window_put: PutReceipt::NotAttempted,
            put_order: PutOrder::NotAttempted,
        };
        let outcome = seq
            .publish_pair_with_receipt(&CORE_STREAM, &WINDOW_STREAM, receipt)
            .unwrap();
        assert_eq!(outcome, PublishOutcome::HoldForQuiescence);
        outcome
    }

    fn run_hold_get_budget(&mut self, seq: &mut EvoPublishAck, ceiling: u16) -> PublishOutcome {
        let receipt = self.append_and_put_pair();
        assert_eq!(
            seq.publish_pair_with_receipt(&CORE_STREAM, &WINDOW_STREAM, receipt),
            Ok(PublishOutcome::InProgress)
        );
        let outcome = seq.sample_gets(ceiling + 1, 0, false, true).unwrap();
        assert_eq!(outcome, PublishOutcome::HoldForQuiescence);
        outcome
    }
}

fn run_not_published(seq: &mut EvoPublishAck) -> PublishOutcome {
    let outcome = seq.publish_pair(&[], &[]).unwrap();
    assert_eq!(outcome, PublishOutcome::NotPublished);
    outcome
}

/// Bounded GET sampling model: reaches the published PUT in at most one
/// bounded read; zero budget without catch-up is not caught up.
fn poll_get(get: &mut u32, put: u32, budget: u16) -> (u16, bool) {
    if *get == put {
        return (0, true);
    }
    if budget == 0 {
        return (0, false);
    }
    *get = put;
    (1, true)
}
