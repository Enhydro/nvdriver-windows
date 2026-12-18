//! C4 fast flip publication executor over the pure G5-2 receipt contract.
//!
//! Ring-append ownership (docs/C4_PROGRAMFLIP_SEAT.md §12): the executor owns
//! ring appends plus Core-then-Window PUT publication; C4 passes only the two
//! encoded dword streams and never touches ring memory, PUT, or GET. This
//! module orchestrates one bounded, non-waiting publication over a narrow
//! [`G5bPublishIo`] capability and classifies receipts exactly as
//! `evo_publish_ack` defines (`NotPublished` / `PutUncertain` /
//! `HoldForQuiescence` / both-FINISHED records).
//!
//! IRQL: DISPATCH_LEVEL and caller holds `state_lock` (plan §11.5 accepted
//! split): bounded PUT writes + bounded GET reads, no waits, allocation,
//! pageable access, RM/GSP calls, or `KeStall` primitives. The numeric GET
//! ceiling is a test-contract bound, not hardware timing evidence; budget
//! exhaustion holds for quiescence and never spins. The concrete mapped
//! ring/control-page/notifier implementation is not wired on this tree
//! (BLOCKED-ON-CHANNEL-STATE — no S2/channel ring state exists to own).
//! The caller owns the persistent `PresentCountEpoch` for the core ack
//! record; this module only borrows it for one publication and never
//! mints or resets an epoch internally.
//! Evidence tags: `[A]` source/design + `[V]` core receipt tests; no VM/HW.

use crate::g5b_executor::Gate6Consult;
use nv_win_core::gpu::display::evo_notifier::NOTIFIER_DWORDS;
use nv_win_core::gpu::display::evo_publish_ack::{
    AppendReceipt, EvoPublishAck, PublishOutcome, PublishReceipt, PutOrder, PutReceipt,
    DEFAULT_GET_READ_CEILING_PER_CHANNEL,
};
use nv_win_core::gpu::display::vblank_notify_model::PresentCountEpoch;
use nv_win_core::hw_gate::{Gate6Stage, GateDecision};

/// Bounded post-PUT GET reads per channel. Test-contract policy ceiling (8),
/// not a hardware-derived value; exhausting it returns Hold and never spins.
pub const GET_READ_CEILING_PER_CHANNEL: u16 = DEFAULT_GET_READ_CEILING_PER_CHANNEL;

/// Outcome of one C4 fast publication attempt, mapped to seat verdict codes
/// in `flip_program`: only `PublishedFinished` (both FINISHED records observed)
/// maps to `SEAT_OK`; `Refused` permits CP-3 cancellation; `Held` retains
/// PendingAck; `Denied` means the gate-6 consult refused before any IO.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum G5bPublishVerdict {
    Denied,
    Refused,
    Held,
    PublishedFinished,
}

/// Narrow executor-owned publication capability for one C4 flip.
///
/// A live implementation owns the Core/Window pushbuffer rings, their user
/// control-page PUT/GET access, and coherent notifier-record reads. It must
/// append complete streams before any PUT, issue Core PUT then Window PUT
/// immediately adjacent (no GET/read/wait between), and perform no waiting or
/// allocation. No concrete implementation is wired today.
pub trait G5bPublishIo {
    /// Append one complete Core dword stream to the executor-owned ring.
    fn append_core(&mut self, dwords: &[u32]) -> AppendReceipt;
    /// Append one complete Window dword stream to the executor-owned ring.
    fn append_window(&mut self, dwords: &[u32]) -> AppendReceipt;
    /// Issue the Core user-channel PUT (first leg of the adjacent pair).
    /// Returns its receipt and the published PUT value for GET comparison.
    fn publish_core_put(&mut self) -> (PutReceipt, u32);
    /// Issue the Window user-channel PUT immediately after Core (second leg).
    fn publish_window_put(&mut self) -> (PutReceipt, u32);
    /// Read the Core GET register once (bounded by the caller's budget loop).
    fn read_core_get(&mut self) -> Option<u32>;
    /// Read the Window GET register once.
    fn read_window_get(&mut self) -> Option<u32>;
    /// Read the coherent Core UPDATE notifier record (four dwords).
    fn read_core_notifier(&mut self) -> [u32; NOTIFIER_DWORDS];
    /// Read the coherent Window UPDATE notifier record (four dwords).
    fn read_window_notifier(&mut self) -> [u32; NOTIFIER_DWORDS];
}

/// Gate-first, bounded C4 fast publication.
///
/// IRQL: DISPATCH_LEVEL under the caller's `state_lock` (plan §11.5).
/// Never waits, sleeps, stalls, allocates, maps, or calls RM/GSP. Core PUT
/// and Window PUT are issued adjacent with no GET call between them; GET
/// sampling runs afterward in a fixed `0..GET_READ_CEILING_PER_CHANNEL` loop.
pub fn publish_interlocked_pair(
    gate: &impl Gate6Consult,
    io: &mut dyn G5bPublishIo,
    core_dwords: &[u32],
    window_dwords: &[u32],
    epoch: &mut PresentCountEpoch,
) -> G5bPublishVerdict {
    let decision = gate.consult_gate6(Gate6Stage::FlipChain);
    if decision != GateDecision::Allow {
        return G5bPublishVerdict::Denied;
    }
    if core_dwords.is_empty() || window_dwords.is_empty() {
        return G5bPublishVerdict::Refused;
    }
    let core_append = io.append_core(core_dwords);
    let window_append = if core_append == AppendReceipt::Complete {
        io.append_window(window_dwords)
    } else {
        AppendReceipt::NotAttempted
    };
    let both_appended =
        core_append == AppendReceipt::Complete && window_append == AppendReceipt::Complete;
    let (core_put, core_put_value) = if both_appended {
        io.publish_core_put()
    } else {
        (PutReceipt::NotAttempted, 0)
    };
    let (window_put, window_put_value) = if both_appended && core_put == PutReceipt::Issued {
        io.publish_window_put()
    } else {
        (PutReceipt::NotAttempted, 0)
    };
    let put_order = match (core_put, window_put) {
        (PutReceipt::NotAttempted, PutReceipt::NotAttempted) => PutOrder::NotAttempted,
        (PutReceipt::Issued, PutReceipt::NotAttempted) => PutOrder::CoreOnly,
        (PutReceipt::NotAttempted, PutReceipt::Issued) => PutOrder::WindowOnly,
        (PutReceipt::Issued, PutReceipt::Issued) => PutOrder::CoreThenWindowAdjacent,
        _ => PutOrder::CoreThenWindowInterleaved,
    };
    let receipt = PublishReceipt {
        core_append,
        window_append,
        core_put,
        window_put,
        put_order,
    };
    let mut seq = match EvoPublishAck::new(GET_READ_CEILING_PER_CHANNEL) {
        Ok(seq) => seq,
        Err(_) => return G5bPublishVerdict::Refused,
    };
    if seq.note_rearmed().is_err() {
        return G5bPublishVerdict::Refused;
    }
    let outcome = match seq.publish_pair_with_receipt(core_dwords, window_dwords, receipt) {
        Ok(outcome) => outcome,
        Err(_) => return G5bPublishVerdict::Refused,
    };
    match outcome {
        PublishOutcome::NotPublished => return G5bPublishVerdict::Refused,
        PublishOutcome::PutUncertain | PublishOutcome::HoldForQuiescence => {
            return G5bPublishVerdict::Held;
        }
        PublishOutcome::InProgress => {}
        PublishOutcome::Accepted => return G5bPublishVerdict::Held,
    }
    let mut core_reads = 0u16;
    let mut window_reads = 0u16;
    let mut core_caught = false;
    let mut window_caught = false;
    for _ in 0..GET_READ_CEILING_PER_CHANNEL {
        if core_caught && window_caught {
            break;
        }
        if !core_caught {
            core_reads = core_reads.saturating_add(1);
            core_caught = io.read_core_get() == Some(core_put_value);
        }
        if !window_caught {
            window_reads = window_reads.saturating_add(1);
            window_caught = io.read_window_get() == Some(window_put_value);
        }
    }
    if !(core_caught && window_caught) {
        // Ceiling exhaustion is classified through the core receiver as a
        // ceiling overrun -> HoldForQuiescence; never spin or retry in-seat.
        let over = GET_READ_CEILING_PER_CHANNEL.saturating_add(1);
        let _ = seq.sample_gets(over, over, false, false);
        return G5bPublishVerdict::Held;
    }
    match seq.sample_gets(core_reads, window_reads, true, true) {
        Ok(PublishOutcome::InProgress) => {}
        _ => return G5bPublishVerdict::Held,
    }
    let core_record = io.read_core_notifier();
    let window_record = io.read_window_notifier();
    match seq.observe_finished_records(&core_record, &window_record, epoch) {
        Ok(PublishOutcome::InProgress) => G5bPublishVerdict::PublishedFinished,
        _ => G5bPublishVerdict::Held,
    }
}
