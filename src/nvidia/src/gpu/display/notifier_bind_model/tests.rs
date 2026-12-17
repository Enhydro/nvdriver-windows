//! Host tests for the notifier-binding executor and tick sampler gate (`[V]`,
//! no VM/HW). Each test pins one ordering, rollback, or source rule from
//! `docs/NOTIFIER_BIND_EXECUTOR_DESIGN.md`. The mutant table there names the
//! test(s) that must turn RED for each source-level mutation.

use super::super::evo_notifier::NotifierClass;
use super::super::proof_readiness::{ClearReason, ProofReadiness};
use super::super::vblank_notify_model::VblankNotifyChain;
use super::*;
use core::cell::Cell;

const PA_A: u64 = 0x0000_0002_0000_1000;
const PA_B: u64 = 0x0000_0002_0000_2000;
/// `decode_notifier` accepts it; status 2 = FINISHED; ts 0x2_0000_0009.
const FINISHED: [u32; NOTIFIER_DWORDS] = [0x8000_0005, 0, 9, 2];
/// Armed by `arm_notifier`: status 0, ts invalid markers.
const NOT_BEGUN: [u32; NOTIFIER_DWORDS] = [0, 0, 1, 0];

fn chain() -> VblankNotifyChain {
    VblankNotifyChain::new(0x100, 2200, 1125, 1080)
}

#[derive(Default)]
struct FakeMapper {
    maps: usize,
    unmaps: usize,
    last_unmap: usize,
    last_pa: u64,
    fail_next: bool,
}

impl RecordMapper for FakeMapper {
    fn map_record(&mut self, record_pa: u64) -> Option<usize> {
        self.maps += 1;
        self.last_pa = record_pa;
        if core::mem::take(&mut self.fail_next) {
            return None;
        }
        Some(0x7000_0000 + self.maps * 0x1000)
    }

    fn unmap_record(&mut self, va: usize) {
        self.unmaps += 1;
        self.last_unmap = va;
    }
}

struct FakeReader {
    words: Cell<[u32; NOTIFIER_DWORDS]>,
    reads: Cell<usize>,
    last_va: Cell<usize>,
}

impl FakeReader {
    fn with(words: [u32; NOTIFIER_DWORDS]) -> Self {
        Self {
            words: Cell::new(words),
            reads: Cell::new(0),
            last_va: Cell::new(0),
        }
    }
}

impl RecordReader for FakeReader {
    fn read_record(&self, va: usize) -> [u32; NOTIFIER_DWORDS] {
        self.reads.set(self.reads.get() + 1);
        self.last_va.set(va);
        self.words.get()
    }
}

fn bound(
    pa: u64,
    m: &mut FakeMapper,
    c: &mut VblankNotifyChain,
    r: &mut ProofReadiness,
) -> NotifierBinder {
    let mut b = NotifierBinder::new();
    b.stage(pa, m).unwrap();
    b.publish(c, r).unwrap();
    b
}

// --- ordering: map before publish, publish exposes only the mapped VA ---

#[test]
fn stage_maps_the_record_before_anything_is_published() {
    let mut m = FakeMapper::default();
    let mut b = NotifierBinder::new();
    b.stage(PA_A, &mut m).unwrap();
    assert_eq!(m.maps, 1);
    assert_eq!(m.last_pa, PA_A);
    assert!(b.staged_va().is_some());
    assert_eq!(
        b.published_va(),
        None,
        "a staged VA is not visible to the sampler"
    );
}

#[test]
fn publish_exposes_exactly_the_mapped_va_and_binds_both_epochs() {
    let (mut m, mut c, mut r) = (FakeMapper::default(), chain(), ProofReadiness::new());
    let mut b = NotifierBinder::new();
    b.stage(PA_A, &mut m).unwrap();
    let va = b.staged_va().unwrap();
    b.publish(&mut c, &mut r).unwrap();
    assert_eq!(b.published_va(), Some(va));
    assert_eq!(b.published_pa(), Some(PA_A));
    assert_eq!(c.current_binding_generation(), 1);
    assert_eq!(
        r.binding_generation(),
        1,
        "readiness mirrors the chain epoch"
    );
}

#[test]
fn publish_refuses_without_a_completed_stage_and_changes_no_epoch() {
    let (mut c, mut r) = (chain(), ProofReadiness::new());
    let mut b = NotifierBinder::new();
    assert_eq!(b.publish(&mut c, &mut r), Err(BindError::NotStaged));
    assert_eq!(c.current_binding_generation(), 0);
    assert_eq!(r.binding_generation(), 0);
}

#[test]
fn a_second_publish_without_a_new_stage_is_refused() {
    let (mut m, mut c, mut r) = (FakeMapper::default(), chain(), ProofReadiness::new());
    let mut b = bound(PA_A, &mut m, &mut c, &mut r);
    let before = b;
    assert_eq!(b.publish(&mut c, &mut r), Err(BindError::NotStaged));
    assert_eq!(b, before);
    assert_eq!(c.current_binding_generation(), 1);
}

#[test]
fn stage_refuses_bad_record_addresses_without_mapping() {
    let mut m = FakeMapper::default();
    let mut b = NotifierBinder::new();
    assert_eq!(b.stage(0, &mut m), Err(BindError::BadPa));
    assert_eq!(b.stage(PA_A + 8, &mut m), Err(BindError::BadPa));
    assert_eq!(m.maps, 0);
}

// --- rebind: withdraw first, release the old VA once, then stage/publish ---

#[test]
fn stage_refuses_while_bound_so_a_rebind_must_withdraw_first() {
    let (mut m, mut c, mut r) = (FakeMapper::default(), chain(), ProofReadiness::new());
    let mut b = bound(PA_A, &mut m, &mut c, &mut r);
    let before = b;
    assert_eq!(b.stage(PA_B, &mut m), Err(BindError::NotWithdrawn));
    assert_eq!(b, before, "a refused stage changes no state");
    assert_eq!(m.maps, 1, "a refused stage never maps");
}

#[test]
fn stage_refuses_while_an_old_va_is_unreleased() {
    let (mut m, mut c, mut r) = (FakeMapper::default(), chain(), ProofReadiness::new());
    let mut b = bound(PA_A, &mut m, &mut c, &mut r);
    b.withdraw(&mut c, &mut r, ClearReason::Unbind);
    assert_eq!(b.stage(PA_B, &mut m), Err(BindError::UnmapPending));
    assert_eq!(m.maps, 1);
}

#[test]
fn rebind_withdraws_releases_the_old_va_once_then_publishes_the_new_one() {
    let (mut m, mut c, mut r) = (FakeMapper::default(), chain(), ProofReadiness::new());
    let mut b = bound(PA_A, &mut m, &mut c, &mut r);
    let old = b.published_va().unwrap();
    b.withdraw(&mut c, &mut r, ClearReason::Unbind);
    assert_eq!(
        b.published_va(),
        None,
        "withdraw unpublishes before any unmap"
    );
    assert_eq!(b.pending_unmap(), Some(old));
    b.release_pending(&mut m).unwrap();
    assert_eq!((m.unmaps, m.last_unmap), (1, old));
    b.stage(PA_B, &mut m).unwrap();
    b.publish(&mut c, &mut r).unwrap();
    let new = b.published_va().unwrap();
    assert_ne!(new, old);
    assert_eq!(b.published_pa(), Some(PA_B));
    assert_eq!(
        b.release_pending(&mut m),
        Err(BindError::NothingPending),
        "the old VA was released exactly once"
    );
    assert_eq!(m.unmaps, 1);
}

#[test]
fn release_before_any_withdraw_is_nothing_pending() {
    let mut m = FakeMapper::default();
    let mut b = NotifierBinder::new();
    assert_eq!(b.release_pending(&mut m), Err(BindError::NothingPending));
    assert_eq!(m.unmaps, 0);
}

#[test]
fn same_pa_rebind_after_withdraw_issues_a_new_generation_with_cleared_snapshot() {
    // G5-7 Ruling 4 chain semantics (`vblank_notify_model`): unbind
    // retains the monotonic u64 counter (current generation 0 while
    // unbound), and the next bind issues generation 2 — never 1
    // again. Withdraw also clears the sampled record in the same
    // locked step, so no pre-withdraw snapshot alias survives.
    let (mut m, mut c, mut r) = (FakeMapper::default(), chain(), ProofReadiness::new());
    let mut b = bound(PA_A, &mut m, &mut c, &mut r);
    let reader = FakeReader::with(FINISHED);
    b.refresh_on_tick(TickSource::CrtcVsyncIrq, &reader, &c, &mut r)
        .unwrap();
    assert!(r.notifier_valid());
    b.withdraw(&mut c, &mut r, ClearReason::Unbind);
    assert_eq!(c.current_binding_generation(), 0);
    assert_eq!(c.binding_generation(), 1, "counter retained, never reset");
    assert_eq!(r.binding_generation(), 0);
    assert!(
        !r.notifier_valid(),
        "pre-withdraw snapshot cannot alias the next binding"
    );
    assert_eq!(r.notifier_words(), [0; NOTIFIER_DWORDS]);
    b.release_pending(&mut m).unwrap();
    b.stage(PA_A, &mut m).unwrap();
    b.publish(&mut c, &mut r).unwrap();
    assert_eq!(
        r.binding_generation(),
        2,
        "same-PA rebind issues generation 2, never 1 again"
    );
    assert_eq!(r.binding_generation(), c.current_binding_generation());
    assert!(!r.notifier_valid(), "no sample yet under the new binding");
}

// --- rollback: a failed map leaves the executor unbound, never stale-bound ---

#[test]
fn a_failed_first_map_leaves_the_executor_unbound() {
    let (mut m, mut c, mut r) = (
        FakeMapper {
            fail_next: true,
            ..Default::default()
        },
        chain(),
        ProofReadiness::new(),
    );
    let mut b = NotifierBinder::new();
    assert_eq!(b.stage(PA_A, &mut m), Err(BindError::MapFailed));
    assert_eq!(b.published_va(), None);
    assert_eq!(b.staged_va(), None);
    assert_eq!(b.publish(&mut c, &mut r), Err(BindError::NotStaged));
    assert_eq!(c.current_binding_generation(), 0);
    assert_eq!(r.binding_generation(), 0);
}

#[test]
fn a_failed_rebind_map_is_fail_closed_because_the_old_binding_was_withdrawn() {
    let (mut m, mut c, mut r) = (FakeMapper::default(), chain(), ProofReadiness::new());
    let mut b = bound(PA_A, &mut m, &mut c, &mut r);
    b.withdraw(&mut c, &mut r, ClearReason::Unbind);
    b.release_pending(&mut m).unwrap();
    m.fail_next = true;
    assert_eq!(b.stage(PA_B, &mut m), Err(BindError::MapFailed));
    assert_eq!(
        b.published_va(),
        None,
        "no stale binding survives a failed rebind"
    );
    assert_eq!(c.current_binding_generation(), 0);
    assert_eq!(r.binding_generation(), 0);
}

// --- withdraw (stop / TDR / unbind) clears publication and readiness at once ---

#[test]
fn withdraw_unpublishes_and_fully_clears_readiness_in_one_step() {
    let (mut m, mut c, mut r) = (FakeMapper::default(), chain(), ProofReadiness::new());
    let mut b = bound(PA_A, &mut m, &mut c, &mut r);
    let va = b.published_va().unwrap();
    r.note_program_flip_ready(true);
    r.note_registration_ready(true);
    r.note_snapshot(NotifierClass::C67dCore, FINISHED, true);
    assert!(r.proof_ready());
    b.withdraw(&mut c, &mut r, ClearReason::Stop);
    assert_eq!(b.published_va(), None);
    assert_eq!(b.pending_unmap(), Some(va));
    assert_eq!(c.current_binding_generation(), 0);
    assert_eq!(r.binding_generation(), 0);
    assert!(!r.program_flip_ready() && !r.registration_ready());
    assert!(!r.notifier_valid());
    assert_eq!(r.notifier_words(), [0; NOTIFIER_DWORDS]);
}

#[test]
fn withdraw_from_unbound_is_a_harmless_full_clear() {
    let (mut c, mut r) = (chain(), ProofReadiness::new());
    let mut b = NotifierBinder::new();
    b.withdraw(&mut c, &mut r, ClearReason::TdrReset);
    assert_eq!(b, NotifierBinder::new());
    assert_eq!(c.current_binding_generation(), 0);
}

// --- program gate: closed until a bound publish ---

#[test]
fn program_ready_is_closed_until_a_bound_publish() {
    let (mut m, mut c, mut r) = (FakeMapper::default(), chain(), ProofReadiness::new());
    let mut b = NotifierBinder::new();
    r.note_program_flip_ready(true);
    r.note_registration_ready(true);
    assert!(!b.may_set_program_ready(&c, &r), "unbound");
    b.stage(PA_A, &mut m).unwrap();
    assert!(
        !b.may_set_program_ready(&c, &r),
        "staged is not yet published"
    );
    b.publish(&mut c, &mut r).unwrap();
    assert!(b.may_set_program_ready(&c, &r));
}

// --- tick sampler: only the real CRTC_VSYNC IRQ, only the published VA ---

#[test]
fn only_the_crtc_vsync_irq_may_refresh_the_sample() {
    let (mut m, mut c, mut r) = (FakeMapper::default(), chain(), ProofReadiness::new());
    let b = bound(PA_A, &mut m, &mut c, &mut r);
    let reader = FakeReader::with(FINISHED);
    assert_eq!(
        b.refresh_on_tick(TickSource::SyntheticTimer, &reader, &c, &mut r),
        Err(TickRefusal::NotHardwareSource)
    );
    assert_eq!(
        b.refresh_on_tick(TickSource::DisplayOnlyTimer, &reader, &c, &mut r),
        Err(TickRefusal::NotHardwareSource)
    );
    assert_eq!(
        reader.reads.get(),
        0,
        "a refused source never touches the record"
    );
    assert!(!r.notifier_valid());
}

#[test]
fn a_tick_reads_only_the_published_va_and_publishes_the_finished_record() {
    let (mut m, mut c, mut r) = (FakeMapper::default(), chain(), ProofReadiness::new());
    let b = bound(PA_A, &mut m, &mut c, &mut r);
    let reader = FakeReader::with(FINISHED);
    let s = b
        .refresh_on_tick(TickSource::CrtcVsyncIrq, &reader, &c, &mut r)
        .unwrap();
    assert!(s.valid);
    assert_eq!(reader.reads.get(), 1);
    assert_eq!(reader.last_va.get(), b.published_va().unwrap());
    assert!(r.proof_ready());
    assert_eq!(r.notifier_words(), FINISHED);
}

#[test]
fn a_tick_never_reads_a_staged_va_or_a_released_one() {
    let (mut m, mut c, mut r) = (FakeMapper::default(), chain(), ProofReadiness::new());
    let reader = FakeReader::with(FINISHED);
    let mut b = NotifierBinder::new();
    b.stage(PA_A, &mut m).unwrap();
    let s = b
        .refresh_on_tick(TickSource::CrtcVsyncIrq, &reader, &c, &mut r)
        .unwrap();
    assert!(!s.valid, "a staged mapping is not a published binding");
    assert_eq!(reader.reads.get(), 0, "staged VA is never read");

    b.publish(&mut c, &mut r).unwrap();
    b.withdraw(&mut c, &mut r, ClearReason::Stop);
    b.refresh_on_tick(TickSource::CrtcVsyncIrq, &reader, &c, &mut r)
        .unwrap();
    assert_eq!(
        reader.reads.get(),
        0,
        "withdrawn-but-unreleased VA is never read"
    );
    assert!(!r.proof_ready());

    b.release_pending(&mut m).unwrap();
    b.refresh_on_tick(TickSource::CrtcVsyncIrq, &reader, &c, &mut r)
        .unwrap();
    assert_eq!(reader.reads.get(), 0, "released VA is never read");
}

#[test]
fn the_last_flip_completes_on_a_later_vblank_without_a_second_flip() {
    let (mut m, mut c, mut r) = (FakeMapper::default(), chain(), ProofReadiness::new());
    let b = bound(PA_A, &mut m, &mut c, &mut r);
    let reader = FakeReader::with(NOT_BEGUN);
    b.refresh_on_tick(TickSource::CrtcVsyncIrq, &reader, &c, &mut r)
        .unwrap();
    assert_eq!(r.notifier_words()[0] >> 30, 0, "GPU not done at this tick");
    reader.words.set(FINISHED);
    b.refresh_on_tick(TickSource::CrtcVsyncIrq, &reader, &c, &mut r)
        .unwrap();
    assert_eq!(
        r.notifier_words()[0] >> 30,
        2,
        "FINISHED is visible at the next IRQ tick, with no executor call"
    );
}

#[test]
fn a_chain_epoch_moved_without_the_readiness_mirror_fails_closed() {
    let (mut m, mut c, mut r) = (FakeMapper::default(), chain(), ProofReadiness::new());
    let b = bound(PA_A, &mut m, &mut c, &mut r);
    let _ = c.note_notifier_bound();
    let reader = FakeReader::with(FINISHED);
    let s = b
        .refresh_on_tick(TickSource::CrtcVsyncIrq, &reader, &c, &mut r)
        .unwrap();
    assert!(!s.valid, "epoch mismatch is invalid, never stale-valid");
    assert_eq!(
        reader.reads.get(),
        0,
        "epoch is checked BEFORE any record read (review regression)"
    );
    assert_eq!(
        s.words, [0; NOTIFIER_DWORDS],
        "mismatch publishes a zeroed sample, never read-then-discard words"
    );
    assert!(!r.proof_ready());
    assert_eq!(r.notifier_words(), [0; NOTIFIER_DWORDS]);
}

#[test]
fn tick_with_unbound_chain_and_zeroed_readiness_never_reads() {
    // Survivor corner (Helper 5 verify): binder still Bound, but the
    // chain was unbound directly (current generation 0) and readiness
    // cleared to 0. Without the `generation != 0` guard the currency
    // check `readiness == generation` reads 0 == 0 and the tick would
    // read the record and publish a stale-valid sample for an unbound
    // binding. The guard must refuse with zero reads.
    let (mut m, mut c, mut r) = (FakeMapper::default(), chain(), ProofReadiness::new());
    let b = bound(PA_A, &mut m, &mut c, &mut r);
    c.note_notifier_unbound();
    r.clear(ClearReason::Unbind);
    assert_eq!(c.current_binding_generation(), 0);
    assert_eq!(r.binding_generation(), 0);
    let reader = FakeReader::with(FINISHED);
    let s = b
        .refresh_on_tick(TickSource::CrtcVsyncIrq, &reader, &c, &mut r)
        .unwrap();
    assert!(!s.valid, "unbound chain tick is invalid, never stale-valid");
    assert_eq!(s.words, [0; NOTIFIER_DWORDS]);
    assert_eq!(
        reader.reads.get(),
        0,
        "zero-generation currency is refused BEFORE any record read"
    );
    assert!(!r.proof_ready());
    assert!(!r.notifier_valid());
}

#[test]
fn an_unbound_tick_publishes_invalid_never_a_stale_valid_sample() {
    let (mut m, mut c, mut r) = (FakeMapper::default(), chain(), ProofReadiness::new());
    let mut b = bound(PA_A, &mut m, &mut c, &mut r);
    b.withdraw(&mut c, &mut r, ClearReason::Restart);
    let reader = FakeReader::with(FINISHED);
    let s = b
        .refresh_on_tick(TickSource::CrtcVsyncIrq, &reader, &c, &mut r)
        .unwrap();
    assert!(!s.valid);
    assert!(!r.notifier_valid());
    assert_eq!(r.notifier_words(), [0; NOTIFIER_DWORDS]);
}

#[test]
fn bind_sample_finished_same_pa_rebind_clears_sample_on_generation_bump() {
    // FLIP-4 host model pin: bind -> sample valid(Finished) -> same-PA
    // rebind (withdraw-first) -> the generation bump clears the sampled
    // record so no pre-rebind sample survives as stale-valid; only a fresh
    // tick read under the new generation can publish a valid sample.
    let (mut m, mut c, mut r) = (FakeMapper::default(), chain(), ProofReadiness::new());
    let mut b = bound(PA_A, &mut m, &mut c, &mut r);
    let reader = FakeReader::with(FINISHED);
    b.refresh_on_tick(TickSource::CrtcVsyncIrq, &reader, &c, &mut r)
        .unwrap();
    assert!(r.notifier_valid());
    assert_eq!(r.notifier_words(), FINISHED);
    assert!(r.proof_ready());
    assert_eq!(r.binding_generation(), 1);

    b.withdraw(&mut c, &mut r, ClearReason::Unbind);
    b.release_pending(&mut m).unwrap();
    b.stage(PA_A, &mut m).unwrap();
    b.publish(&mut c, &mut r).unwrap();
    assert_eq!(c.current_binding_generation(), 2, "same-PA rebind bumps");
    assert_eq!(r.binding_generation(), 2);
    assert!(
        !r.notifier_valid(),
        "same-PA rebind clears the old sample instead of reusing it"
    );
    assert_eq!(r.notifier_words(), [0; NOTIFIER_DWORDS]);
    assert!(!r.proof_ready());

    let fresh = b
        .refresh_on_tick(TickSource::CrtcVsyncIrq, &reader, &c, &mut r)
        .unwrap();
    assert!(fresh.valid);
    assert!(r.proof_ready());
}

// --- FLIP-4b pending-release lifecycle across stop / TDR / restart ---
//
// Kernel mapping: the stop/TDR/restart clears (`vblank_chain::
// clear_readiness`) run under `state_lock` and stash the withdrawn VA
// (core: `withdraw` -> `pending_unmap`); only the PASSIVE release seat
// (`dxgk::notifier_bind::release_pending_notifier_record`) unmaps, after
// the lock-held take. A clear that cannot unmap (DISPATCH/DIRQL caller)
// defers: the pending VA survives further clears (restart included)
// until the next PASSIVE release drains it exactly once.

#[test]
fn pending_release_survives_a_deferred_restart_clear_and_unmaps_once() {
    let (mut m, mut c, mut r) = (FakeMapper::default(), chain(), ProofReadiness::new());
    let mut b = bound(PA_A, &mut m, &mut c, &mut r);
    let va = b.published_va().unwrap();
    let reader = FakeReader::with(FINISHED);

    // TDR reset clear (lock-held, unmap deferred): nothing unmapped yet,
    // the VA is pending, and no tick can read it.
    b.withdraw(&mut c, &mut r, ClearReason::TdrReset);
    assert_eq!(m.unmaps, 0, "the clear itself never unmaps");
    assert_eq!(b.pending_unmap(), Some(va));
    assert_eq!(b.published_va(), None);
    b.refresh_on_tick(TickSource::CrtcVsyncIrq, &reader, &c, &mut r)
        .unwrap();
    assert_eq!(reader.reads.get(), 0, "pending VA is never sampled");

    // Restart clear (still deferred, nothing published): the pending VA
    // is retained, not dropped and not double-stashed.
    b.withdraw(&mut c, &mut r, ClearReason::Restart);
    assert_eq!(b.pending_unmap(), Some(va), "restart defers, never drops");
    assert_eq!(m.unmaps, 0);

    // Next PASSIVE point: release unmaps the pending VA exactly once;
    // a second release is refused and unmaps nothing more.
    b.release_pending(&mut m).unwrap();
    assert_eq!((m.unmaps, m.last_unmap), (1, va));
    assert_eq!(b.pending_unmap(), None);
    assert_eq!(b.release_pending(&mut m), Err(BindError::NothingPending));
    assert_eq!(m.unmaps, 1, "exactly one unmap per withdrawn VA");

    // The executor is reusable afterwards: a fresh bind publishes a new
    // generation and never aliases the released VA.
    b.stage(PA_B, &mut m).unwrap();
    b.publish(&mut c, &mut r).unwrap();
    assert_ne!(b.published_va(), Some(va));
    assert_eq!(b.published_pa(), Some(PA_B));
}

#[test]
fn stop_clear_then_immediate_passive_release_unmaps_exactly_once() {
    // StopDevice/RemoveDevice shape: lock-held clear, then the PASSIVE
    // release seat in the same DDI — one unmap, then nothing pending.
    let (mut m, mut c, mut r) = (FakeMapper::default(), chain(), ProofReadiness::new());
    let mut b = bound(PA_A, &mut m, &mut c, &mut r);
    let va = b.published_va().unwrap();
    b.withdraw(&mut c, &mut r, ClearReason::Stop);
    assert_eq!(b.pending_unmap(), Some(va));
    assert_eq!(m.unmaps, 0);
    b.release_pending(&mut m).unwrap();
    assert_eq!((m.unmaps, m.last_unmap), (1, va));
    assert_eq!(b, NotifierBinder::new());
    assert_eq!(b.release_pending(&mut m), Err(BindError::NothingPending));
    assert_eq!(m.unmaps, 1);
}
