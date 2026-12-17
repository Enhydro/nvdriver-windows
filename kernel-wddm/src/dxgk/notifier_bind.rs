//! S1b notifier-binding executor seat (Item 3): PASSIVE 4 KiB record-page
//! map/rebind/unmap plus the notifier binding adoption callers and the
//! mapped-VA-only sampler refresh.
//!
//! Clean-room provenance: `docs/NOTIFIER_BIND_EXECUTOR_DESIGN.md` §2-4
//! (executor protocol, invariants I1-I5), `docs/PROOF_READINESS_SEAM.md`
//! §2-3 (u64 generation + readiness adoption), `docs/G5_7_DESIGN_RULINGS.md`
//! Rulings 2-4 (pre-mapped primary, IRQL split, monotonic generation),
//! plan §11.4/§11.5, and `docs/OQ_W1_NOTIFIER_SNAPSHOT.md` / public
//! `open-gpu-kernel-modules` `clc67d.h:34-54` (MIT) for the 16 B record
//! layout (`core_sync.start + record_index*16`). PRESENT_COUNT production
//! remains probe-required/OPEN (absent from every open source) and is not
//! invented here; the sampler only decodes the record through the core
//! `evo_notifier::decode_notifier` guard.
//!
//! IRQL: `bind_notifier_record`, `bind_notifier_record_from_coords`,
//! `bind_notifier_for_registration` and `unbind_notifier_record` run at
//! PASSIVE_LEVEL for the map/unmap and hold `state_lock` only for the
//! bounded plain-state publish/clear slices (<= DISPATCH_LEVEL).
//! `refresh_notifier_snapshot` acquires `state_lock` to DISPATCH_LEVEL and
//! performs mapped-VA volatile reads only (no mapping, no waits).
//!
//! Deny-first: zero live callers today. The S2 executor sits behind the
//! hardwired `StaticScanout` deny and steps 2-3 deny; the publish/ack
//! path sits behind the hardwired gate-6 deny and the C4 seat never
//! returns `SEAT_OK` until FLIP-5, so the per-flip re-arm call site is
//! unreachable. The mapped page is never written through.
//!
//! FLIP-4b stop/TDR release seat: `stop_vblank` / `tdr_reset` /
//! `restart_after_tdr` clear proof/readiness (and now stash the
//! withdrawn VA as pending-release) but never unmap; the DDI seats call
//! `release_pending_notifier_record` at PASSIVE_LEVEL outside
//! `state_lock` to take + unmap exactly once (§298: the D3 power seat
//! drains at D3 and again before the D0 fresh-chain init; surprise
//! removal clears under the lock but leaves the drain to Remove/Stop).
//! Quiesce basis (SRC-2b,
//! public WDK interrupt contract): the ISR at DIRQL may only dismiss,
//! `DxgkCbNotifyInterrupt`, and `DxgkCbQueueDpc` — it never reads the
//! mapped VA (lock-free seqlock snapshot only) — and the one-per-adapter
//! DPC sampler reads only the published VA under `state_lock`, which the
//! preceding clear already zeroed. So once the clear has landed under
//! the lock, unmapping the pending VA cannot race any reader; Stop /
//! Remove additionally release only after the completion-poller join.

use crate::nt::{MmMapIoSpaceEx, MmUnmapIoSpace, Pvoid, PAGE_NOCACHE, PAGE_READWRITE};
use crate::sync::SpinLock;
use crate::vblank_chain::{self, VblankChainState};
use nv_win_core::gpu::display::evo_channel_model::{
    NotifierCtxDma, DMA_ACCESS_RDWR, DMA_TARGET_VRAM,
};
use nv_win_core::gpu::display::evo_notifier::NotifierSlot;

/// 4 KiB page covering the single 16 B record (plan §11.4).
const PAGE_BYTES: usize = 0x1000;
/// `NV_DISP_NOTIFIER_SIZEOF = 0x10` (`clc67d.h:35`, MIT).
const RECORD_BYTES: u64 = 16;
const PAGE_MASK: u64 = (PAGE_BYTES as u64) - 1;

/// Validate the record PA before any mapping: nonzero, 16-byte aligned,
/// and the complete 16 B record lies inside one 4 KiB page.
fn record_pa_valid(record_pa: u64) -> bool {
    record_pa != 0
        && record_pa & (RECORD_BYTES - 1) == 0
        && record_pa & PAGE_MASK <= PAGE_BYTES as u64 - RECORD_BYTES
}

/// Resolve the record PA from executor-stored slot coordinates only
/// (`core_sync` + `core_record` from the handle map, never a caller echo).
fn record_pa_from_coords(core_sync: NotifierCtxDma, core_record: u8) -> Option<u64> {
    if core_sync.handle == 0
        || core_sync.target != DMA_TARGET_VRAM
        || core_sync.access != DMA_ACCESS_RDWR
        || core_sync.start > core_sync.limit
    {
        return None;
    }
    let offset = u64::from(core_record).checked_mul(RECORD_BYTES)?;
    let record_pa = core_sync.start.checked_add(offset)?;
    let _slot = NotifierSlot::from_dma_range(core_sync, record_pa)?;
    Some(record_pa)
}

/// PASSIVE, no lock: map the 4 KiB page covering `record_pa` and return the
/// VA of the 16 B record (page base + offset). Null map fails closed.
fn map_record_page(record_pa: u64) -> Option<usize> {
    let page_pa = record_pa & !PAGE_MASK;
    // SAFETY: PASSIVE_LEVEL outside state_lock (caller contract); page_pa
    // is a 4 KiB-aligned page derived from the validated notifier ctxdma
    // range; the mapping is read-only in use (volatile reads only).
    let page = unsafe { MmMapIoSpaceEx(page_pa, PAGE_BYTES, PAGE_READWRITE | PAGE_NOCACHE) };
    if page.is_null() {
        return None;
    }
    let offset = (record_pa & PAGE_MASK) as usize;
    Some(page as usize + offset)
}

/// PASSIVE, no lock: unmap the 4 KiB page holding `record_va` exactly once.
/// Callers must have cleared the published binding/readiness under
/// `state_lock` and attested that drain readers are quiesced first.
fn release_record_mapping(record_va: usize) {
    if record_va == 0 {
        return;
    }
    let page_base = (record_va & !(PAGE_BYTES - 1)) as Pvoid;
    // SAFETY: page_base is the page-aligned base returned by the earlier
    // map_record_page MmMapIoSpaceEx call (record_va = base + offset), and
    // this is its single unmap after the lock-held clear + quiesce.
    unsafe { MmUnmapIoSpace(page_base, PAGE_BYTES) };
}

/// Withdraw any published binding and mapping under `state_lock`, returning
/// the old record VA for the PASSIVE release after the lock is dropped.
fn withdraw_binding(state: &mut VblankChainState, lock: &SpinLock) -> usize {
    // SAFETY: state_lock was initialized at AddDevice before first use;
    // acquisition raises IRQL to DISPATCH_LEVEL, and the clear is bounded
    // plain state (no waits, allocation, or mapping).
    let _guard = unsafe { lock.lock_raise_to_dpc() };
    let old_va = vblank_chain::notifier_mapped_va(state);
    vblank_chain::note_notifier_binding(state, 0);
    old_va
}

/// Publish the new PA binding (new chain generation + readiness sample
/// clear, F-A3) and then the mapped VA under one `state_lock` hold.
/// Returns 0 ok, 3 binding refused (generation exhaustion; already cleared).
fn publish_binding(
    state: &mut VblankChainState,
    lock: &SpinLock,
    record_pa: u64,
    record_va: usize,
) -> u64 {
    // SAFETY: state_lock was initialized at AddDevice before first use;
    // acquisition raises IRQL to DISPATCH_LEVEL; the publish pair is bounded
    // plain memory state with no waits, allocation, or mapping.
    let _guard = unsafe { lock.lock_raise_to_dpc() };
    vblank_chain::note_notifier_binding(state, record_pa);
    if !vblank_chain::notifier_binding_current(state) {
        vblank_chain::note_notifier_binding(state, 0);
        return 3;
    }
    vblank_chain::note_notifier_mapped(state, record_va);
    0
}

/// Bind/rebind the core UPDATE notifier record (PASSIVE, withdraw-first).
/// Returns 0 bound, 1 bad PA/coordinates, 2 map failed, 3 binding refused.
/// A rebind requires the caller's drain-quiesced attestation (registration
/// context only today; zero live callers).
pub(crate) fn bind_notifier_record(
    state: &mut VblankChainState,
    lock: &SpinLock,
    record_pa: u64,
) -> u64 {
    // Withdraw-first (I3): clear readiness/binding under lock and release
    // the previous mapping BEFORE validating or mapping the new PA, so
    // even a bad-PA or failed-map rebind leaves the executor unbound,
    // never stale-bound.
    let old_va = withdraw_binding(state, lock);
    if old_va != 0 {
        release_record_mapping(old_va);
    }
    if !record_pa_valid(record_pa) {
        return 1;
    }
    let Some(record_va) = map_record_page(record_pa) else {
        return 2;
    };
    let code = publish_binding(state, lock, record_pa, record_va);
    if code != 0 {
        release_record_mapping(record_va);
    }
    code
}

/// Bind from executor-stored slot coordinates (`core_sync`/`core_record`).
pub(crate) fn bind_notifier_record_from_coords(
    state: &mut VblankChainState,
    lock: &SpinLock,
    core_sync: Option<NotifierCtxDma>,
    core_record: Option<u8>,
) -> u64 {
    let (Some(core_sync), Some(core_record)) = (core_sync, core_record) else {
        return 1;
    };
    let Some(record_pa) = record_pa_from_coords(core_sync, core_record) else {
        return 1;
    };
    bind_notifier_record(state, lock, record_pa)
}

/// S2 executor post-step hook (F4b): bind -> sampler refresh ->
/// registration-ready, all through the landed seats. Returns 0 or the bind
/// refusal; registration-ready is never raised on refusal.
pub(crate) fn bind_notifier_for_registration(
    state: &mut VblankChainState,
    lock: &SpinLock,
    core_sync: Option<NotifierCtxDma>,
    core_record: Option<u8>,
) -> u64 {
    let code = bind_notifier_record_from_coords(state, lock, core_sync, core_record);
    if code != 0 {
        return code;
    }
    refresh_notifier_snapshot(state, lock);
    // SAFETY: state_lock was initialized at AddDevice before first use;
    // acquisition raises IRQL to DISPATCH_LEVEL; the readiness bit set is a
    // bounded plain-state write.
    let _guard = unsafe { lock.lock_raise_to_dpc() };
    vblank_chain::note_registration_ready(state, true);
    0
}

/// Stash a withdrawn VA as pending-release under `state_lock` (FLIP-4b):
/// the non-quiesced unbind arm retains the mapping for the next PASSIVE
/// release instead of dropping the VA (the pre-FLIP-4b leak).
fn stash_pending_release(state: &mut VblankChainState, lock: &SpinLock, va: usize) {
    // SAFETY: state_lock was initialized at AddDevice before first use;
    // acquisition raises IRQL to DISPATCH_LEVEL; the stash is one bounded
    // plain-state write with the one-pending rule in the setter.
    let _guard = unsafe { lock.lock_raise_to_dpc() };
    vblank_chain::note_notifier_pending_release(state, va);
}

/// Take the pending-release VA under `state_lock` (FLIP-4b drain): the
/// field is zeroed by the take, so the caller's PASSIVE unmap runs
/// exactly once per withdrawn VA. No mapping token in this slice.
fn take_pending_release(state: &mut VblankChainState, lock: &SpinLock) -> usize {
    // SAFETY: state_lock was initialized at AddDevice before first use;
    // acquisition raises IRQL to DISPATCH_LEVEL; the take is one bounded
    // plain-state read+clear.
    let _guard = unsafe { lock.lock_raise_to_dpc() };
    vblank_chain::take_notifier_pending_release(state)
}

/// Unbind the notifier record (PASSIVE, plan §11.4 lifetime rule): clear
/// readiness/binding under `state_lock` FIRST, then unmap only when the
/// caller attests the drain is quiesced. Returns 0 cleared/released,
/// 1 cleared but mapping retained as pending-release (caller did not
/// attest quiescence; the next PASSIVE release seat unmaps it once).
pub(crate) fn unbind_notifier_record(
    state: &mut VblankChainState,
    lock: &SpinLock,
    quiesced: bool,
) -> u64 {
    let old_va = withdraw_binding(state, lock);
    if old_va == 0 {
        return 0;
    }
    if !quiesced {
        stash_pending_release(state, lock, old_va);
        return 1;
    }
    release_record_mapping(old_va);
    0
}

/// PASSIVE_LIFECYCLE release seat for stop/TDR/restart (FLIP-4b): take
/// the pending-release VA under `state_lock` FIRST (zeroing the field),
/// then unmap it outside the lock exactly once. Returns 0 released (or
/// nothing pending — idempotent no-op).
///
/// IRQL: PASSIVE_LEVEL only (the unmap may wait; `MmUnmapIoSpace` is a
/// PASSIVE operation). Callers at DIRQL/DISPATCH must NOT call this:
/// they only clear (which stashes the VA) and the next PASSIVE seat —
/// `DxgkDdiStopDevice`, `DxgkDdiRemoveDevice`, `DxgkDdiResetFromTimeout`,
/// or `DxgkDdiRestartFromTimeout` — drains it. Quiesce: see the module
/// SRC-2b note; Stop/Remove call this only after their poller join.
pub(crate) fn release_pending_notifier_record(
    state: &mut VblankChainState,
    lock: &SpinLock,
) -> u64 {
    let pending_va = take_pending_release(state, lock);
    if pending_va != 0 {
        release_record_mapping(pending_va);
    }
    0
}

/// IRQ-tick sampler gate (<= DISPATCH under `state_lock`): thin caller of
/// the landed mapped-VA-only `sample_notifier_snapshot`; no map/unmap token
/// belongs in this path (the sampler reads 4 volatile dwords, fail-closed
/// when unmapped or generation-stale).
pub(crate) fn refresh_notifier_snapshot(state: &mut VblankChainState, lock: &SpinLock) {
    // SAFETY: state_lock was initialized at AddDevice before first use;
    // acquisition raises IRQL to DISPATCH_LEVEL; the sampler performs four
    // bounded volatile reads on the published VA and plain publishes only.
    let _guard = unsafe { lock.lock_raise_to_dpc() };
    vblank_chain::sample_notifier_snapshot(state);
}
