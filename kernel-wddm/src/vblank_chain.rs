//! Hardware vblank ISR -> DPC chain (G6-11 R1 flip fix, WDK contract rev).
//!
//! Wires the pure models to the WDDM interrupt surface:
//! - `isr_handoff_model` (admission + SPSC handoff + seqlock snapshot,
//!   pure, host-tested),
//! - `vblank_notify_model::VblankNotifyChain` (sole proof authority, M1,
//!   sole owner, M2),
//! - `flip_chain_model::FlipChain` (token lifecycle, fed only accepted
//!   proven events).
//!
//! WDK contract (glm audit T-g rows N1/N2/N7/N13, public DXGK interrupt
//! docs): the ISR dismisses the hardware interrupt, issues
//! `DxgkCbNotifyInterrupt(CRTC_VSYNC)` at DIRQL, calls
//! `DxgkCbQueueDpc`, and only then returns TRUE. The DPC drains the
//! handoff, replays each admitted retrace through the owned chain under
//! the state lock, mutates the flip chain, and leaves NotifyDpc and the
//! fence publish to the caller after unlock.
//!
//! Order of one hardware retrace (C-1..C-5):
//! 1. ISR (DIRQL, atomics + MMIO only, never `state_lock`):
//!    decode PDISP -> dismiss every decoded head (C-5, before TRUE) ->
//!    seqlock-read the proof snapshot -> `isr_admit` -> ring space ->
//!    head-state MMIO re-read -> `DxgkCbNotifyInterrupt` (admitted,
//!    VSYNC on, no DMA pending) or defer to the DPC (C-3: DMA pending)
//!    -> ring push -> `DxgkCbQueueDpc` (C-2) -> return TRUE.
//! 2. DPC (DISPATCH, under `state_lock`): pop every entry -> replay on
//!    the owned chain (authority) -> flip chain `on_hardware_vblank`
//!    (single `HardwareVblank` construction) -> counters -> publish.
//! 3. DPC after unlock: deferred notifies at DIRQL via the synchronize
//!    callback (DMA precedent), counters to klog.
//!
//! Non-negotiables: no synthetic notify (every notify follows a decoded
//! PDISP bit AND an admitted proof), no notify with address 0 (C-4),
//! shed never notifies, no timer, no EN write without the hw permit.
//! Evidence: [A] in-repo analysis, [D] public WDK contract, [V]
//! host-compiled only. No VM or hardware run.

use crate::dxgk::kmdod::pacing::PacingSeat;
use crate::dxgk::{DxgkArgCbNotifyInterruptData, DxgkInterface, WddmAdapterContext};
use crate::klog;
use crate::nt::{KeQueryPerformanceCounter, Pvoid};
use crate::pci::MappedBar0;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use nv_win_core::gpu::display::evo_notifier::{
    decode_notifier, NotifierClass, NotifierStatus, NOTIFIER_DWORDS,
};
use nv_win_core::gpu::display::flip_chain_model::{
    CompletionKind, DrainReason, FlipChain, FlipChainBatch, FlipChainOutcome, FlipSubmit,
    FlipTiming, HardwareVblank,
};
use nv_win_core::gpu::display::isr_handoff_model::{
    binding_is_current, isr_admit, HandoffEntry, HandoffKind, HandoffRing, IsrVerdict, ProofSeqlock,
};
use nv_win_core::gpu::display::present_model::{
    FlipFenceObservation, FlipFenceTracker, InterruptKind, PresentFormat,
};
use nv_win_core::gpu::display::proof_readiness::{ClearReason, ProofReadiness};
use nv_win_core::gpu::display::scanout_backing::ScanoutBacking;
use nv_win_core::gpu::display::vblank_notify_model::{
    qpc_counts_to_ns, PresentCountEpoch, ProofSnapshot, VblankNotifyChain, VblankSource,
};
use nv_win_core::gpu::irq_demux_model::{
    ack_head_timing, classify_head_timing, head_state_is_awake, pdisp_enable_offset,
    pdisp_head_state_offset, pdisp_stat_offset, HeadTimingSnapshot, IrqClaim, IrqWorkEvent,
    MAX_DISP_TIMING_HEADS, NV_PDISP_FE_RM_INTR_DISPATCH, PDISP_LAST_DATA_BIT,
};
use nv_win_core::gpu::MmioAccess;

/// `DXGK_INTERRUPT_CRTC_VSYNC` (public Learn page "DXGK_INTERRUPT_TYPE":
/// value 3). The const form is load-bearing for the synthetic-events
/// auditor's type resolution.
pub const INTERRUPT_CRTC_VSYNC: u32 = 3;
/// The single VidPn target this adapter reports (source 0 -> 0x100).
pub const VIDPN_TARGET_ID: u32 = 0x100;
/// Max deferred notifies collected per DPC drain (hard cap; overflow is
/// counted as shed, never silent).
pub const MAX_DRAIN_NOTIFIES: usize = 8;
/// Every CRTC_VSYNC notify is raised at vertical-blank start, so each
/// admitted retrace is a latch boundary (N3). Only the CRTC_VSYNC head-timing
/// retrace reaches the handoff ring (C-1), so this constant cannot mask a
/// missed boundary: a non-boundary event is refused by the model, never
/// latched. The single construction site is `drain_one`.
pub const CRTC_VSYNC_IS_BOUNDARY: bool = true;
/// Seqlock retry budget is owned by `isr_handoff_model::PROOF_READ_RETRIES`.

/// One deferred CRTC_VSYNC notify for the post-unlock emit phase.
// IRQL: DISPATCH_LEVEL (produced by the DPC drain, consumed after unlock).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VblankNotifyItem {
    pub head: u8,
    pub target_id: u32,
    pub address: u64,
    /// Hardware timestamp (monotonic ns, M3) of the accepted retrace.
    pub ts_ns: u64,
}

/// Outcome of one `drain_to_notify` pass.
// IRQL: DISPATCH_LEVEL (returned from the DPC drain to the caller).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VblankDrain {
    pub items: [Option<VblankNotifyItem>; MAX_DRAIN_NOTIFIES],
    pub len: usize,
    /// Flip tokens retired this drain (all completion kinds).
    pub retired: u64,
    /// Entries shed or rejected this drain (any reason).
    pub shed: u64,
    /// Admitted-and-notified entries the replay then rejected (a
    /// divergence between ISR admission and the authoritative gate).
    pub divergence: u64,
    /// `ProgramFlip` outcomes produced (EVO write is a gate-5 seat, OQ-P1).
    pub program_flips: u64,
}

impl VblankDrain {
    /// IRQL: any (pure constructor).
    pub const fn empty() -> Self {
        Self {
            items: [None; MAX_DRAIN_NOTIFIES],
            len: 0,
            retired: 0,
            shed: 0,
            divergence: 0,
            program_flips: 0,
        }
    }
}

/// Feed-batch scratch newtype (P3): type-distinct from the refusal
/// scratch so each field's role is visible at every site; the
/// inner batch is reached only via the owning field's `.0`.
pub(crate) struct FlipBatchScratch(pub FlipChainBatch);

/// Refusal-batch scratch newtype (P3, see `FlipBatchScratch`).
pub(crate) struct FlipRefusalScratch(pub FlipChainBatch);

/// Per-adapter hardware-vblank chain state. One instance lives in
/// `WddmAdapterContext::vblank_chain` (added by the KMD lead's hook).
///
/// Concurrency domains:
/// - `ring`, `proof`, `panel_replay`, `dma_pending` and every counter:
///   atomic, readable and writable at DIRQL without `state_lock`;
/// - `chain`, `flip_chain`, `tracked_address`, `ack_count_epoch`, notifier
///   fields: plain, touched only under the caller's `state_lock` (PASSIVE..DISPATCH).
pub struct VblankChainState {
    /// ISR -> DPC handoff (SPSC) with the storm counter.
    ring: HandoffRing,
    /// ISR-readable copy of the proof inputs (published under the lock).
    proof: ProofSeqlock,
    /// Panel-replay predicate for the head-timing decode.
    panel_replay: AtomicBool,
    /// DMA completions still awaiting their OS notify (C-3 ordering).
    dma_pending: AtomicU32,
    /// Replayed retraces the owned chain accepted (DPC-side).
    hw_accepted: AtomicU64,
    /// `ts_ns` of the last accepted retrace (DPC-side).
    hw_last_ts_ns: AtomicU64,
    /// Admissions shed by the ISR or replays shed without a notify.
    hw_shed: AtomicU64,
    /// Admitted-and-notified retraces the authoritative replay rejected.
    divergence: AtomicU64,
    /// CRTC_VSYNC notifies issued from the ISR body.
    isr_notified: AtomicU64,
    /// Enable requests that arrived without the hw permit.
    gate_denied: AtomicU64,
    /// Flip tokens issued into the flip chain (`note_flip` successes).
    flip_issued: AtomicU64,
    /// Flip tokens retired (flip-chain `Complete` outcomes).
    flip_retired: AtomicU64,
    /// `ProgramFlip` outcomes produced by accepted replays.
    flip_programs: AtomicU64,
    /// Program-ahead holds (PutUncertain/HoldForQuiescence/InProgress): token
    /// retained in PendingAck, counted separately from `flip_refused`.
    program_held: AtomicU64,
    /// DPC drain passes entered.
    dpc_runs: AtomicU64,
    /// Accepted retraces the flip chain did not take (N4): a refused event
    /// or a head mismatch. Counted, never swallowed; sticky.
    flip_refused: AtomicU64,
    /// Arm-seat failures (arm_head/set_head_running nonzero codes at the
    /// CommitVidPn seat; audit F-d). Counted, never swallowed; sticky.
    arm_failures: AtomicU64,
    /// S2 step-1 unwinds (slot freed after downstream failure).
    /// Counted, sticky; emitted on the CommitVP record `b` field.
    unwind_count: AtomicU64,
    /// S2 step-1 completeness-attestation refusals (P1: caller
    /// reserve list incomplete). Counted, sticky; emitted on the
    /// CommitVP record `c` field (existing site, no klog growth).
    s2_refusals: AtomicU64,
    /// Mode-change flush/confirm rejects at the CommitVidPn seat
    /// (F-A7). Counted, sticky; emitted on the CommitVP record `d`
    /// field (existing site, no klog growth).
    mode_change_failures: AtomicU64,

    /// THE `VblankNotifyChain` (M2 sole owner): proven gate, scanline
    /// anchor, present-id fence. Stepped only in `drain_one`.
    chain: VblankNotifyChain,
    /// Flip-token lifecycle (M1 consumer of accepted proven events).
    flip_chain: Option<FlipChain>,
    /// Frame-pacing shadow seat (P1–P8, spec §2.7): plain field in the
    /// same `state_lock` concurrency domain as `flip_chain`; never
    /// changes a status, cap, or chain decision.
    pub(crate) pacing: PacingSeat,
    /// Caller-provided batch storage for flip-chain drains/feeds (PE
    /// stack bound: the 776 B batch lives in pool state, never on stack).
    flip_batch_scratch: FlipBatchScratch,
    /// Dedicated scratch for the refusal batch written by
    /// `consume_refusal_batch` (P2: must NEVER alias
    /// `flip_batch_scratch` — `feed_flip_chain` holds that batch
    /// across `program_and_ack_head`, whose refusal path writes
    /// here; sharing would clobber the outer in-flight batch).
    flip_refusal_scratch: FlipRefusalScratch,
    /// Software-tracked scanout address (SetVidPnSourceAddress hook).
    tracked_address: u64,
    /// Readiness single source (Pi-K2 seam): registration/program
    /// bits, binding epoch, and the sampled notifier record live
    /// here only; kernel predicates delegate. Cleared wholesale
    /// via `clear_readiness` on stop/TDR/restart/unbind.
    readiness: ProofReadiness,
    /// CP-3 ack PRESENT_COUNT epoch (OQ-W1 two-baseline rule, G5-7
    /// Ruling 1) for the core-channel record. Plain field in the
    /// `state_lock` domain (same as `chain`/`flip_chain`/`readiness`);
    /// never touched by the ISR. It must SURVIVE publishes: reset only
    /// on binding change, head arm, or stop/TDR/restart clearing --
    /// never by the per-flip software re-arm (`program_and_ack_head`),
    /// which would re-open the replay hole this epoch closes.
    ack_count_epoch: PresentCountEpoch,
    /// Executor-resolved BAR1 PA of the core UPDATE notifier record
    /// (binding identity for epoch checks; 0 = unbound — the
    /// sampler reads only the pre-mapped VA, never this PA). Written only by
    /// the C3 executor via `note_notifier_binding` after the GMMU
    /// map + ctxdma bind are live; cleared by `clear_readiness`.
    notifier_record_pa: u64,
    /// Pre-mapped kernel VA of the notifier record page (0 = none;
    /// sampler publishes invalid while unmapped, fail-closed).
    /// Set by the C3 executor at bind (PASSIVE map), cleared
    /// by `clear_readiness` before the PASSIVE unmap point.
    notifier_mapped_va: usize,
    /// FLIP-4b deferred unmap: the withdrawn record VA awaiting its
    /// single PASSIVE `MmUnmapIoSpace` (0 = none pending). Written by
    /// `clear_readiness` (stop/TDR/restart) when it drops the published
    /// VA, and by the executor's non-quiesced unbind stash; taken (and
    /// zeroed) under `state_lock` by the PASSIVE release seat in
    /// `dxgk::notifier_bind`, which unmaps only after the take. At most
    /// one VA is ever pending: a second distinct VA offered while one
    /// is pending is abandoned (page leaks, never double-unmaps and
    /// never use-after-unmap) — correct call sequences withdraw before
    /// every rebind, so the collision arm is unreachable by contract.
    /// The D0 seat drains the stash at PASSIVE before `init_in_place`
    /// rewrites the chain (§298), so the init zeroing never drops a
    /// live VA on that path; a fresh init over an undrained stash from
    /// any other path leaks the same safe way (never blind-unmaps).
    notifier_pending_release_va: usize,
    /// Head armed before the last TDR reset (A6): the re-arm source for
    /// `restart_after_tdr`. `None` when no head was armed or after stop.
    tdr_head: Option<u8>,
    /// QPC frequency and construction-time base count (M3: the ns
    /// conversion is a pure function of these; no mutable anchor, so
    /// the ISR and the DPC can never disagree on a conversion).
    qpc_freq: u64,
    qpc_base: u64,
    /// S3 explicit DXGK allocation-handle -> planner slot/alloc-id map
    /// (per adapter; populated at registration, consulted at decode;
    /// the raw DXGK handle is never compared with a planner id).
    allocation_identities: nv_win_core::gpu::display::flip_chain_model::AllocationIdentityMap,
    /// S5 QueryCurrentFence change-only tracker (per adapter; exact
    /// tuple over every logged changing field, never function-static).
    qcf_flip_tracker: FlipFenceTracker,
}

/// Throttle counter for the emit-phase klog records (budget guard).
static EMIT_KLOG_CNT: AtomicU64 = AtomicU64::new(0);

impl VblankChainState {
    /// Fresh state for `head` (the gate-5 modeset head, normally 0) with
    /// `num_buffers` flip buffers (2..=4) and the mode timing, constructed
    /// in place into caller-owned storage. Everything starts disarmed,
    /// disabled, and unpermitted. In-place construction keeps the whole
    /// state ( >1 KiB) out of any caller's stack frame (PE gate bound).
    ///
    /// IRQL: PASSIVE_LEVEL (queries the QPC frequency).
    ///
    /// # Safety
    /// `dst` must point to valid, aligned, uninitialized storage, or to
    /// expired plain-data state with no Drop obligations.
    #[inline(never)]
    // SAFETY: caller guarantees `dst` valid/aligned/uninitialized (or expired
    // plain data with no Drop obligations) per the Safety contract above.
    pub unsafe fn init_in_place(dst: *mut Self, head: u8, num_buffers: usize, timing: FlipTiming) {
        let mut freq: i64 = 0;
        // SAFETY: KeQueryPerformanceCounter writes the frequency through the
        // out pointer; `freq` is valid stack storage for the call.
        unsafe {
            KeQueryPerformanceCounter(&mut freq);
        }
        // Windows QPC frequency is never 0; 1 is the no-divide-by-zero guard.
        let qpc_freq = if freq > 0 { freq as u64 } else { 1 };
        // SAFETY: dst valid per contract; every field written exactly once
        // below before any read.
        unsafe {
            core::ptr::write(core::ptr::addr_of_mut!((*dst).ring), HandoffRing::new());
            core::ptr::write(core::ptr::addr_of_mut!((*dst).proof), ProofSeqlock::new());
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).panel_replay),
                AtomicBool::new(false),
            );
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).dma_pending),
                AtomicU32::new(0),
            );
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).hw_accepted),
                AtomicU64::new(0),
            );
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).hw_last_ts_ns),
                AtomicU64::new(0),
            );
            core::ptr::write(core::ptr::addr_of_mut!((*dst).hw_shed), AtomicU64::new(0));
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).divergence),
                AtomicU64::new(0),
            );
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).isr_notified),
                AtomicU64::new(0),
            );
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).gate_denied),
                AtomicU64::new(0),
            );
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).flip_issued),
                AtomicU64::new(0),
            );
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).flip_retired),
                AtomicU64::new(0),
            );
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).flip_programs),
                AtomicU64::new(0),
            );
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).program_held),
                AtomicU64::new(0),
            );
            core::ptr::write(core::ptr::addr_of_mut!((*dst).dpc_runs), AtomicU64::new(0));
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).flip_refused),
                AtomicU64::new(0),
            );
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).arm_failures),
                AtomicU64::new(0),
            );
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).unwind_count),
                AtomicU64::new(0),
            );
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).s2_refusals),
                AtomicU64::new(0),
            );
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).mode_change_failures),
                AtomicU64::new(0),
            );
            Self::init_chain_field(dst, timing);
            Self::init_flip_field(dst, head, num_buffers, timing);
            Self::init_flip_identity_fields(dst);
            Self::init_batch_scratch_field(dst);
            core::ptr::write(core::ptr::addr_of_mut!((*dst).pacing), PacingSeat::new());
            core::ptr::write(core::ptr::addr_of_mut!((*dst).tracked_address), 0);
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).readiness),
                ProofReadiness::new(),
            );
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).ack_count_epoch),
                PresentCountEpoch::new(),
            );
            core::ptr::write(core::ptr::addr_of_mut!((*dst).notifier_record_pa), 0);
            core::ptr::write(core::ptr::addr_of_mut!((*dst).notifier_mapped_va), 0);
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).notifier_pending_release_va),
                0,
            );
            core::ptr::write(core::ptr::addr_of_mut!((*dst).tdr_head), None);
            core::ptr::write(core::ptr::addr_of_mut!((*dst).qpc_freq), qpc_freq);
            core::ptr::write(core::ptr::addr_of_mut!((*dst).qpc_base), qpc_now_counts());
        }
    }

    /// Write only the owned chain field (outlined: 416 B temp stays in
    /// this frame, never in `init_in_place` callers).
    ///
    /// # Safety
    /// `dst` valid per `init_in_place` contract; field written exactly once.
    #[inline(never)]
    // SAFETY: `dst` valid per `init_in_place` contract; field written once.
    unsafe fn init_chain_field(dst: *mut Self, timing: FlipTiming) {
        // SAFETY: dst valid per contract; single field write
        unsafe {
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).chain),
                VblankNotifyChain::new(
                    VIDPN_TARGET_ID,
                    timing.htotal,
                    timing.vtotal,
                    timing.vactive,
                ),
            );
        }
    }

    /// Write only the flip-chain field (outlined: 640 B temp stays here).
    ///
    /// # Safety
    /// `dst` valid per `init_in_place` contract; field written exactly once.
    #[inline(never)]
    // SAFETY: `dst` valid per `init_in_place` contract; field written once.
    unsafe fn init_flip_field(dst: *mut Self, head: u8, num_buffers: usize, timing: FlipTiming) {
        let fc = Self::make_flip_chain(head, num_buffers, timing);
        // SAFETY: dst valid per contract; single field write
        unsafe {
            core::ptr::write(core::ptr::addr_of_mut!((*dst).flip_chain), fc);
        }
    }

    /// Construct the flip chain in its own frame (outlined constructor:
    /// the 632 B return slot must not land in `init_flip_field`).
    #[inline(never)]
    fn make_flip_chain(head: u8, num_buffers: usize, timing: FlipTiming) -> Option<FlipChain> {
        FlipChain::new(head, num_buffers, timing).ok()
    }

    /// Write the per-adapter S3 identity map and S5 flip-fence tracker
    /// (outlined so the founding value's temporary never widens
    /// `init_in_place`'s frame).
    ///
    /// # Safety
    /// `dst` valid per `init_in_place` contract; fields written exactly once.
    #[inline(never)]
    // SAFETY: `dst` valid per `init_in_place` contract; fields written once.
    unsafe fn init_flip_identity_fields(dst: *mut Self) {
        // SAFETY: dst valid per contract; single field writes
        unsafe {
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).allocation_identities),
                nv_win_core::gpu::display::flip_chain_model::AllocationIdentityMap::empty(),
            );
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).qcf_flip_tracker),
                FlipFenceTracker::new(),
            );
        }
    }

    /// Write only the batch-scratch fields (outlined: 776 B temps
    /// stay here; feed + refusal scratches are distinct fields, P2).
    ///
    /// # Safety
    /// `dst` valid per `init_in_place` contract; fields written exactly once.
    #[inline(never)]
    // SAFETY: `dst` valid per `init_in_place` contract; fields written once.
    unsafe fn init_batch_scratch_field(dst: *mut Self) {
        // SAFETY: dst valid per contract; single field writes
        unsafe {
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).flip_batch_scratch),
                FlipBatchScratch(FlipChainBatch::empty()),
            );
            core::ptr::write(
                core::ptr::addr_of_mut!((*dst).flip_refusal_scratch),
                FlipRefusalScratch(FlipChainBatch::empty()),
            );
        }
    }
}

/// Monotonic QPC count (kernel-edge raw units, converted by `counts_to_ns`).
///
/// IRQL: any (counter read only).
fn qpc_now_counts() -> u64 {
    // SAFETY: KeQueryPerformanceCounter with a null frequency pointer is
    // the documented count-only form; the count never goes backwards.
    let count = unsafe { KeQueryPerformanceCounter(core::ptr::null_mut()) };
    count as u64
}

/// QPC counts -> monotonic ns (M3: the only place QPC units enter core
/// timestamps). Exact integer math from a fixed base, so the same count
/// always maps to the same ns on every IRQL and every call.
///
/// IRQL: any (pure).
fn counts_to_ns(freq: u64, base: u64, now: u64) -> u64 {
    // Pure core conversion (host-tested): backwards or unset -> 0, saturating.
    qpc_counts_to_ns(freq, base, now)
}

/// Current monotonic ns for this adapter (read-only, no mutable anchor).
///
/// IRQL: any (one counter read + pure math).
fn now_ns(state: &VblankChainState) -> u64 {
    // A9: base-equal/backwards QPC reads stamp 0, which is invalid
    // evidence at every layer (chain HW events reject ts_ns==0);
    // clamp the seat clock to >= 1 so stamps are always valid.
    counts_to_ns(state.qpc_freq, state.qpc_base, qpc_now_counts()).max(1)
}

/// Publish the proof snapshot for the lock-free ISR. Caller holds
/// `state_lock`: this is the single writer of the seqlock. Writers
/// run at PASSIVE..DISPATCH_LEVEL under the lock; DIRQL readers only
/// consume the published snapshot lock-free and never call this.
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`.
pub(crate) fn publish(state: &mut VblankChainState) {
    // A2: the proof address comes from the flip-chain head (single source),
    // and the owned chain's gate is set to the same value, so the snapshot and
    // the authoritative replay can never disagree about which token is proven.
    let addr = proof_address(state);
    state.chain.set_head_latch_address(Some(addr));
    // OQ-W1 feed: refresh flip-retire-pending from the flip chain
    // truth BEFORE snapshotting (single source — every publish path
    // (note_flip/register/resident/sampler/drain) passes here).
    // Setter only when the flip chain exists: with no chain, the
    // core presenter fallback applies instead of a forced false
    // (defense-in-depth, Hardening minor).
    if let Some(fc) = state.flip_chain.as_ref() {
        state.chain.set_flip_retire_pending(fc.head_queued());
    }
    let words = state.readiness.notifier_words();
    let mut snap: ProofSnapshot = state
        .chain
        .proof_snapshot(state.readiness.notifier_class(), &words);
    if !state.readiness.notifier_valid() {
        snap.notifier_finished = false;
    }
    if addr == 0 {
        snap.expected_address = 0;
    }
    state.proof.publish(&snap);
}

/// The proof address source (A2): the queued flip-chain head's address while a
/// flip waits (`next_latch_address`); the latest tracked address only when
/// nothing is queued. Never the latest DDI address while a head waits.
/// 0 = nothing latched (fail closed).
///
/// IRQL: any (reads the chain; caller holds `state_lock` for the writer path).
fn proof_address(state: &VblankChainState) -> u64 {
    match state.flip_chain.as_ref() {
        Some(fc) if fc.head_queued() => fc.next_latch_address(),
        _ => state.tracked_address,
    }
}

/// Flip-chain refusals (N4): every accepted retrace the flip chain did not
/// take (a refused event or a head mismatch). Sticky; read by the evidence path.
///
/// IRQL: any (atomic read).
pub fn flip_refused(state: &VblankChainState) -> u64 {
    state.flip_refused.load(Ordering::Relaxed)
}

/// The DIRQL CRTC_VSYNC notify (ISR body or synchronize callback): re-reads
/// the head's CORE state (living-head check, and the MMIO evidence inside
/// this body), then calls `DxgkCbNotifyInterrupt`. Returns false with no
/// notify when the head is no longer AWAKE or the callback is absent.
///
/// The zeroed 256 B buffer layout: type@+0x00, VidPnTargetId@+0x08 (proven
/// by the display-only arm), PhysicalAddress@+0x10 (docs/PRESENT_HANG_AUDIT.md
/// F1; residual OQ-W1: pin against dispmprt.h before any VM enable). Zeroed
/// so every union arm and Flags read beyond the small struct sees 0 (the
/// 0x119 truncation lesson).
///
/// IRQL: DIRQL (interrupt routine or `DxgkCbSynchronizeExecution` callback).
fn notify_crtc_at_dirql(
    bar0: &MappedBar0,
    iface: &DxgkInterface,
    head: u8,
    target_id: u32,
    address: u64,
) -> bool {
    let Some(state_off) = pdisp_head_state_offset(head) else {
        return false;
    };
    if !head_state_is_awake(bar0.read32(state_off)) {
        return false;
    }
    let Some(notify) = iface.dxgk_cb_notify_interrupt else {
        return false;
    };
    let mut buf = [0u64; 32];
    buf[0] = u64::from(INTERRUPT_CRTC_VSYNC);
    buf[1] = u64::from(target_id);
    buf[2] = address;
    let data = buf.as_mut_ptr().cast::<DxgkArgCbNotifyInterruptData>();
    // SAFETY: `notify` is the DxgkCbNotifyInterrupt callback from the copied
    // DXGKRNL_INTERFACE (Some-checked above); `data` points at the zeroed
    // 256 B stack buffer built above, alive until this call returns.
    unsafe { notify(iface.device_handle, data) };
    true
}

/// Call `DxgkCbQueueDpc` once before the ISR returns TRUE (WDK contract,
/// glm N2): the DPC is what drains the handoff.
///
/// IRQL: DIRQL (interrupt routine).
fn queue_dpc_at_dirql(iface: &DxgkInterface) {
    if let Some(queue_dpc) = iface.dxgk_cb_queue_dpc {
        // SAFETY: `queue_dpc` is the DxgkCbQueueDpc callback from the copied
        // DXGKRNL_INTERFACE (Some-checked above), called at DIRQL from the ISR
        // per the WDK contract, with the adapter's device handle.
        let _ = unsafe { queue_dpc(iface.device_handle) };
    }
}

/// ISR (seat 4): the WDDM interrupt routine body. Dismisses every decoded
/// display head vblank BEFORE returning TRUE (C-5), admits each retrace
/// through the lock-free proof, issues `CRTC_VSYNC` only for admitted and
/// proven retraces (C-1), queues the DPC (C-2), and returns TRUE. Returns
/// FALSE with no ack and no queue when the interrupt is not ours (N7).
///
/// IRQL: DIRQL (interrupt routine). Never takes `state_lock`, never
/// allocates, never logs (klog raises to DISPATCH; see module doc).
#[inline(never)]
pub fn isr_claim_and_notify(
    state: &VblankChainState,
    bar0: &mut MappedBar0,
    iface: &DxgkInterface,
) -> u8 {
    let dispatch = bar0.read32(NV_PDISP_FE_RM_INTR_DISPATCH);
    if dispatch & 0xFF == 0 {
        return 0;
    }
    let mut snapshot = HeadTimingSnapshot::empty();
    snapshot.dispatch = dispatch;
    let mut head = 0usize;
    while head < MAX_DISP_TIMING_HEADS {
        if (dispatch >> head) & 1 == 1 {
            if let Ok(head_u8) = u8::try_from(head) {
                if let Some(off) = pdisp_stat_offset(head_u8) {
                    let word = bar0.read32(off);
                    if let Some(slot) = snapshot.stat.get_mut(head) {
                        *slot = word;
                    }
                }
            }
        }
        head += 1;
    }
    let replay = state.panel_replay.load(Ordering::Relaxed);
    let (claim, events, count) = classify_head_timing(&snapshot, replay);
    if claim == IrqClaim::NotOurs {
        return 0;
    }
    // C-5: dismiss every decoded head first; no notify and no TRUE before this.
    let mut heads = [0u8; MAX_DISP_TIMING_HEADS];
    let mut claimed = 0usize;
    let mut i = 0usize;
    while i < count {
        if let Some(Some(IrqWorkEvent::DisplayHeadVblank { head: h })) = events.get(i) {
            if let Some(ack) = ack_head_timing(*h) {
                bar0.write32(ack.evt_offset, ack.clear_value);
            }
            if let Some(slot) = heads.get_mut(claimed) {
                *slot = *h;
                claimed += 1;
            }
        }
        i += 1;
    }
    if claimed == 0 {
        return 0;
    }
    let mut j = 0usize;
    while j < claimed {
        if let Some(h) = heads.get(j) {
            admit_one(state, bar0, iface, *h);
        }
        j += 1;
    }
    // C-2: the DPC is queued before TRUE, even when nothing was admitted
    // (the dismissed interrupt still owes the DPC its counters).
    queue_dpc_at_dirql(iface);
    1
}

/// One claimed head-timing retrace: lock-free proof, then notify and
/// handoff. Every path that is not a proven admission sheds and counts.
///
/// IRQL: DIRQL (called only from `isr_claim_and_notify`).
fn admit_one(state: &VblankChainState, bar0: &MappedBar0, iface: &DxgkInterface, head: u8) {
    let (prev, ts_ns) = state.ring.clamp_ts(now_ns(state));
    let Some(snap) = state.proof.read() else {
        state.hw_shed.fetch_add(1, Ordering::Relaxed);
        return;
    };
    let pending = state.ring.pending();
    match isr_admit(&snap, head, ts_ns, Some(prev), pending) {
        IsrVerdict::Shed(_) => {
            state.hw_shed.fetch_add(1, Ordering::Relaxed);
        }
        IsrVerdict::Admit {
            notify,
            ts_ns,
            address,
        } => {
            if !state.ring.has_space() {
                state.hw_shed.fetch_add(1, Ordering::Relaxed);
                return;
            }
            let dma_waiting = state.dma_pending.load(Ordering::Relaxed) > 0;
            let kind = if !notify {
                HandoffKind::ReplayOnly
            } else if dma_waiting {
                // C-3: DMA completions first; the DPC emits this notify.
                HandoffKind::DeferredNotify
            } else {
                HandoffKind::NotifiedInIsr
            };
            if kind == HandoffKind::NotifiedInIsr {
                if !notify_crtc_at_dirql(bar0, iface, head, VIDPN_TARGET_ID, address) {
                    state.hw_shed.fetch_add(1, Ordering::Relaxed);
                    return;
                }
                state.isr_notified.fetch_add(1, Ordering::Relaxed);
            }
            let entry = HandoffEntry {
                head,
                kind,
                ts_ns,
                address,
            };
            if state
                .ring
                .try_push_with_binding(entry, state.chain.current_binding_generation())
                .is_err()
            {
                // Unreachable after `has_space` (sole producer); counted anyway.
                state.hw_shed.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

/// DIRQL synchronize callback for the deferred (C-3) notify, run from the
/// DPC through `DxgkCbSynchronizeExecution` (the DMA precedent). Re-reads
/// the head state in `notify_crtc_at_dirql`; no QueueDpc (we are already
/// in the DPC).
///
/// IRQL: DIRQL (`DxgkCbSynchronizeExecution` callback).
unsafe extern "system" fn dirql_notify_deferred(context: Pvoid) -> u8 {
    if context.is_null() {
        return 0;
    }
    // SAFETY: context is the DeferredNotifyCtx built by notify_one and kept
    // alive on its stack until this synchronous callback returns.
    let s = unsafe { &*context.cast::<DeferredNotifyCtx>() };
    // SAFETY: s.bar0 points at the live adapter context's MappedBar0; it
    // outlives this synchronous callback because notify_one holds the context.
    let bar0 = unsafe { &*s.bar0 };
    // SAFETY: s.dxgk_interface points at the copied DXGKRNL_INTERFACE of the
    // same live adapter context, valid for the same synchronous callback.
    let iface = unsafe { &*s.dxgk_interface };
    u8::from(notify_crtc_at_dirql(
        bar0,
        iface,
        s.head,
        s.target_id,
        s.address,
    ))
}

/// Payload for the deferred DIRQL synchronize callback.
struct DeferredNotifyCtx {
    bar0: *const MappedBar0,
    dxgk_interface: *const DxgkInterface,
    head: u8,
    target_id: u32,
    address: u64,
}

/// Emit one deferred notify at DIRQL through the synchronize callback.
///
/// IRQL: DISPATCH_LEVEL, caller NOT holding `state_lock`.
fn notify_one(ctx: &WddmAdapterContext, item: &VblankNotifyItem) {
    let Some(sync_exec) = ctx.dxgk_interface.dxgk_cb_synchronize_execution else {
        return;
    };
    let mut payload = DeferredNotifyCtx {
        bar0: &ctx.bar0_map,
        dxgk_interface: &ctx.dxgk_interface,
        head: item.head,
        target_id: item.target_id,
        address: item.address,
    };
    let mut ret: u8 = 0;
    // SAFETY: sync_exec is the dxgk_cb_synchronize_execution callback from the
    // copied DXGKRNL_INTERFACE (Some-checked above); payload is stack storage
    // kept alive until the synchronous callback returns.
    unsafe {
        let _ = sync_exec(
            ctx.dxgk_interface.device_handle,
            dirql_notify_deferred,
            (&mut payload as *mut DeferredNotifyCtx).cast(),
            0,
            &mut ret,
        );
    }
}

/// DPC drain (seat 5, inside the caller's `lock_at_dpc` block): pop every
/// handoff entry and replay it on the owned chain (authority), feed
/// accepted retraces to the flip chain, collect deferred notifies for the
/// post-unlock emit, and publish the proof snapshot. Never calls
/// `DxgkCbNotifyInterrupt` under the lock.
///
/// IRQL: DISPATCH_LEVEL, caller holds `state_lock`.
#[inline(never)]
pub fn drain_to_notify(
    state: &mut VblankChainState,
    gate: &crate::dxgk::kmdod::present_gate::PresentGate,
) -> VblankDrain {
    state.dpc_runs.fetch_add(1, Ordering::Relaxed);
    let mut out = VblankDrain::empty();
    // Bounded by the SPSC ring capacity (pop returns None when empty);
    // the capped range-for keeps the blocking audit's finiteness proof.
    for _ in 0..nv_win_core::gpu::display::isr_handoff_model::HANDOFF_CAP {
        let Some((entry, generation)) = state.ring.pop_with_binding() else {
            break;
        };
        if !binding_is_current(generation, state.chain.current_binding_generation()) {
            // Captured under an older binding generation (rebind/
            // unbind since): shed fail-closed, never replayed.
            state.hw_shed.fetch_add(1, Ordering::Relaxed);
            out.shed = out.shed.saturating_add(1);
            continue;
        }
        drain_one(state, gate, &mut out, entry);
    }
    publish(state);
    out
}

/// One handoff entry: authoritative replay -> flip-chain feed -> collect.
///
/// IRQL: DISPATCH_LEVEL under `state_lock` (only from `drain_to_notify`).
#[inline(never)]
fn drain_one(
    state: &mut VblankChainState,
    gate: &crate::dxgk::kmdod::present_gate::PresentGate,
    out: &mut VblankDrain,
    entry: HandoffEntry,
) {
    // The ISR storm gate owns the undrained-notify count (ring `pending`,
    // settled by `pop`); this DPC has drained the entry, so the chain's own
    // per-drain counter is reset before the replay. Chain storm sheds
    // therefore cannot diverge from ISR admission.
    state.chain.note_dpc_drained();
    // A2: refresh the single proof source per entry. A flip completed earlier
    // in this drain moves the head, so the replay must prove the head as it
    // is now; a retrace the ISR admitted against a stale head is refused
    // (counted as divergence) instead of proven.
    let addr = proof_address(state);
    state.chain.set_head_latch_address(Some(addr));
    // OQ-W1 per-entry refresh: pending must reflect the CURRENT head
    // (which moves as earlier entries in this drain retire flips).
    if let Some(fc) = state.flip_chain.as_ref() {
        state.chain.set_flip_retire_pending(fc.head_queued());
    }
    let words = state.readiness.notifier_words();
    let replay = state.chain.hardware_vblank_proven_ts(
        entry.head,
        entry.address,
        state.readiness.notifier_class(),
        &words,
        entry.ts_ns,
    );
    if replay.is_err() {
        if entry.kind.notifies() {
            state.divergence.fetch_add(1, Ordering::Relaxed);
            out.divergence = out.divergence.saturating_add(1);
        } else {
            state.hw_shed.fetch_add(1, Ordering::Relaxed);
        }
        out.shed = out.shed.saturating_add(1);
        return;
    }
    // Accepted proven retrace (M1): the ONLY HardwareVblank construction.
    state.hw_accepted.fetch_add(1, Ordering::Relaxed);
    state.hw_last_ts_ns.store(entry.ts_ns, Ordering::Relaxed);
    if entry.kind == HandoffKind::DeferredNotify {
        match out.items.get_mut(out.len) {
            Some(slot) if out.len < MAX_DRAIN_NOTIFIES => {
                *slot = Some(VblankNotifyItem {
                    head: entry.head,
                    target_id: VIDPN_TARGET_ID,
                    address: entry.address,
                    ts_ns: entry.ts_ns,
                });
                out.len += 1;
            }
            _ => {
                state.hw_shed.fetch_add(1, Ordering::Relaxed);
                out.shed = out.shed.saturating_add(1);
            }
        }
    }
    let ev = HardwareVblank {
        ts_ns: entry.ts_ns,
        vsync_boundary: CRTC_VSYNC_IS_BOUNDARY,
        proven_address: entry.address,
    };
    // N4: every refusal is counted. The retrace was still proven and any
    // notify still flows; only the retirement is withheld. With no flip chain
    // there is no flip to refuse, so that case is not a refusal.
    if feed_flip_chain(state, gate, out, entry.head, ev) {
        state.flip_refused.fetch_add(1, Ordering::Relaxed);
    }
}

/// Feed one accepted proven event to the flip chain and account the
/// batch. Outlined so the by-value `FlipChainBatch` (776 B) lives only
/// in this frame (PE stack bound). Returns true iff refused (any
/// refusal, including wrong-head and model error).
///
/// IRQL: DISPATCH_LEVEL under `state_lock` (only from `drain_one`).
#[inline(never)]
fn feed_flip_chain(
    state: &mut VblankChainState,
    gate: &crate::dxgk::kmdod::present_gate::PresentGate,
    out: &mut VblankDrain,
    head: u8,
    ev: HardwareVblank,
) -> bool {
    match state.flip_chain.as_mut() {
        None => false,
        Some(fc) if fc.head() != head => true,
        Some(fc) => {
            // SAFETY: flip_batch_scratch is a disjoint field of the same
            // allocation; fc borrows only the flip_chain field.
            let scratch = unsafe { &mut *core::ptr::addr_of_mut!(state.flip_batch_scratch.0) };
            match fc.on_hardware_vblank_into(ev, scratch) {
                Ok(()) => {
                    let hw_refresh = state.hw_accepted.load(Ordering::Relaxed);
                    let mut failed_honest = false;
                    let mut k = 0usize;
                    while k < scratch.len {
                        match scratch.get(k) {
                            Some(FlipChainOutcome::Complete(completion)) => {
                                state.flip_retired.fetch_add(1, Ordering::Relaxed);
                                out.retired = out.retired.saturating_add(1);
                                match completion.kind {
                                    CompletionKind::Flipped => {
                                        state.pacing.on_flip_completion(&completion, hw_refresh);
                                        state.pacing.on_flip_retirement(&completion);
                                    }
                                    CompletionKind::FailedHonest => failed_honest = true,
                                    CompletionKind::Cancelled | CompletionKind::Superseded => {}
                                }
                                state.pacing.on_completion_mapped(&completion);
                            }
                            Some(FlipChainOutcome::ProgramFlip {
                                token,
                                buffer,
                                address,
                                segment,
                                pitch_bytes,
                                format,
                            }) => {
                                state.flip_programs.fetch_add(1, Ordering::Relaxed);
                                out.program_flips = out.program_flips.saturating_add(1);
                                // C4 seat via the program-ahead wrapper:
                                // sample-after-push then ack, or consume
                                // the synchronous refusal batch (s11).
                                let _ = program_and_ack_head(
                                    state,
                                    gate,
                                    out,
                                    token,
                                    buffer,
                                    address,
                                    segment,
                                    pitch_bytes,
                                    format,
                                );
                            }
                            _ => {}
                        }
                        k += 1;
                    }
                    if failed_honest {
                        state.pacing.drain_failed_honest();
                    }
                    false
                }
                Err(_) => true,
            }
        }
    }
}

/// Post-unlock emit phase (seat 5b): fire every deferred notify at DIRQL
/// (the caller must have emitted the DMA notifies first, C-3), then record
/// the guarded counters (throttled: first emit + every 1024th).
///
/// IRQL: DISPATCH_LEVEL, caller NOT holding `state_lock`.
#[inline(never)]
pub fn emit_drain_notifies(ctx: &mut WddmAdapterContext, drain: &VblankDrain) {
    // Pacing shadow sync sample: QPC is read at DISPATCH after unlock
    // (never DIRQL); state mutation re-enters state_lock briefly.
    let qpc_ticks = qpc_now_counts();
    let n = EMIT_KLOG_CNT.fetch_add(1, Ordering::Relaxed);
    let log_now = n == 0 || n % 1024 == 1023;
    let mut pace_epoch = 0u64;
    let mut pace_snap = None;
    let mut pace_bad = 0u64;
    let mut pace_present = 0u64;
    {
        // SAFETY: state_lock was initialized at AddDevice before first use;
        // this DPC runs at DISPATCH_LEVEL (contract in sync.rs).
        let _guard = unsafe { ctx.state_lock.lock_at_dpc() };
        let state = &mut ctx.vblank_chain;
        let hw_refresh = state.hw_accepted.load(Ordering::Relaxed);
        state.pacing.on_sync_sample(hw_refresh, qpc_ticks);
        if log_now {
            pace_epoch = state.pacing.mode_epoch();
            pace_snap = Some(state.pacing.snapshot_for_log());
            pace_bad = state.pacing.bad_samples();
            pace_present = state.pacing.committed_presents();
        }
    }
    let mut i = 0usize;
    while i < drain.len {
        if let Some(Some(item)) = drain.items.get(i) {
            notify_one(ctx, item);
        }
        i += 1;
    }
    if log_now {
        let state = &ctx.vblank_chain;
        let issued = state.flip_issued.load(Ordering::Relaxed);
        let retired = state.flip_retired.load(Ordering::Relaxed);
        klog::record(
            b"HwVblank",
            state.hw_accepted.load(Ordering::Relaxed),
            state.hw_last_ts_ns.load(Ordering::Relaxed),
            state.hw_shed.load(Ordering::Relaxed),
            state.gate_denied.load(Ordering::Relaxed),
        );
        klog::record(
            b"DpcRuns",
            state.dpc_runs.load(Ordering::Relaxed),
            state.ring.dropped(),
            retired,
            state.divergence.load(Ordering::Relaxed),
        );
        klog::record(
            b"FlipTokI",
            issued,
            retired,
            state.chain.last_retired_present_id(),
            state.tracked_address,
        );
        klog::record(
            b"FlipTokR",
            retired,
            issued,
            flip_token_fence(state),
            state.hw_shed.load(Ordering::Relaxed),
        );
        if let Some(snapshot) = pace_snap {
            crate::dxgk::kmdod::pacing::emit_stats_log(
                pace_epoch,
                snapshot,
                pace_bad,
                pace_present,
            );
        }
    }
}

/// ControlInterrupt arm/disarm (seats 3, inside the existing locked
/// regions of `dxgk_ddi_control_interrupt{2,3}`). Mirrors the enable into
/// the OWNED chain always (OS intent), but programs the PDISP EN bit ONLY
/// under the caller's hw permit. Without the permit nothing is written and
/// `gate_denied` counts the enable. Non-CRTC_VSYNC kinds are ignored.
///
/// Returns 0 = applied, 1 = kind ignored, 2 = gate denied (intent recorded),
/// 3 = no head armed (recorded only).
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`.
#[inline(never)]
pub fn control_vblank(
    state: &mut VblankChainState,
    bar0: &mut MappedBar0,
    kind: u32,
    enable: bool,
    hw_permit: bool,
) -> u64 {
    if kind != INTERRUPT_CRTC_VSYNC {
        return 1;
    }
    state
        .chain
        .control_interrupt(InterruptKind::CrtcVsync, enable);
    let head = match state.chain.source() {
        VblankSource::HardwareHead { head } => head,
        VblankSource::None => {
            if enable {
                state.gate_denied.fetch_add(1, Ordering::Relaxed);
            }
            publish(state);
            return 3;
        }
    };
    publish(state);
    if !hw_permit {
        if enable {
            state.gate_denied.fetch_add(1, Ordering::Relaxed);
        }
        return 2;
    }
    let Some(en_off) = pdisp_enable_offset(head) else {
        return 3;
    };
    if enable {
        if let Some(ack) = ack_head_timing(head) {
            bar0.write32(ack.evt_offset, ack.clear_value);
        }
        let word = bar0.read32(en_off);
        bar0.write32(en_off, word | (1u32 << PDISP_LAST_DATA_BIT));
    } else {
        let word = bar0.read32(en_off);
        bar0.write32(en_off, word & !(1u32 << PDISP_LAST_DATA_BIT));
    }
    0
}

/// Address-latch seat (1): `DxgkDdiSetVidPnSourceAddress` pure consult
/// inside the existing `note_address` lock block. Latches the software
/// tracked address the proven drain compares against (source 0 only).
/// Programs nothing.
///
/// IRQL: any (under `state_lock`). Returns 0 = latched, 1 = bad source,
/// 2 = model reject.
pub fn note_source_address(
    state: &mut VblankChainState,
    source_id: u32,
    segment: u32,
    address: u64,
) -> u64 {
    if source_id != 0 {
        return 1;
    }
    match state.chain.latch_address(segment, address) {
        Ok(()) => {
            state.tracked_address = address;
            publish(state);
            0
        }
        Err(_) => 2,
    }
}

/// Kernel-side submit outcome (CP-1 adoption): queue code plus
/// the chain's became-head bit driving the program-ahead seat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipSubmitOutcome {
    /// 0 = queued, 1 = model reject, 2 = no flip chain,
    /// 3 = Immediate denied, 4 = buffer busy (retryable).
    pub code: u64,
    /// Chain token id when queued (0 otherwise).
    pub token: u64,
    /// True when this submit became the queue head (program-ahead).
    pub became_head: bool,
}

/// Present consult seat (6): queue one flip token via the CP-1
/// `submit_with_head` path (M5). Immediate requests are denied at
/// this edge (M7, code 3).
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`. Code 4 =
/// buffer busy (`BufferInUse` from the core submit's in-flight
/// check — the reachable cause; core queue-full is unreachable with
/// at most 4 buffers x 1 in-flight token each, and `BatchFull` belongs
/// to outcome batches, never submit). Audit B5 maps 4 to
/// INSUFFICIENT_RESOURCES as the retryable busy status (code 4 means
/// "slot busy, retry next retrace", never a malformed request).
pub fn submit_flip(
    state: &mut VblankChainState,
    buffer: usize,
    address: u64,
    segment: u32,
    pitch_bytes: u32,
    format: PresentFormat,
    immediate: bool,
) -> FlipSubmitOutcome {
    if immediate {
        return FlipSubmitOutcome {
            code: 3,
            token: 0,
            became_head: false,
        };
    }
    let req = FlipSubmit {
        buffer,
        address,
        segment,
        pitch_bytes,
        format,
        sync: nv_win_core::gpu::display::flip_chain_model::SyncMode::VsyncLocked,
    };
    let out = match state.flip_chain.as_mut() {
        Some(fc) => match fc.submit_with_head(req) {
            Ok(res) => {
                state.flip_issued.fetch_add(1, Ordering::Relaxed);
                FlipSubmitOutcome {
                    code: 0,
                    token: res.token,
                    became_head: res.became_head,
                }
            }
            Err(nv_win_core::gpu::display::flip_chain_model::FlipChainError::BufferInUse) => {
                FlipSubmitOutcome {
                    code: 4,
                    token: 0,
                    became_head: false,
                }
            }
            Err(_) => FlipSubmitOutcome {
                code: 1,
                token: 0,
                became_head: false,
            },
        },
        None => FlipSubmitOutcome {
            code: 2,
            token: 0,
            became_head: false,
        },
    };
    // A2: a submit can create the queue head; republish the proof source.
    publish(state);
    out
}

/// Outlined call shim for the C4 seat (PE frame bound: the seat's
/// encode body must not inline into program_and_ack_head callers).
#[inline(never)]
fn call_program_seat(
    gate: &crate::dxgk::kmdod::present_gate::PresentGate,
    state: &mut VblankChainState,
    token: u64,
    buffer: usize,
    address: u64,
    segment: u32,
    pitch_bytes: u32,
    format: PresentFormat,
) -> u64 {
    crate::flip_program::on_program_flip(
        gate,
        state,
        token,
        buffer,
        address,
        segment,
        pitch_bytes,
        format,
        None,
        None,
    )
}

/// Held return code from `program_and_ack_head` (distinct from 4 refusal):
/// PutUncertain / HoldForQuiescence / InProgress retain PendingAck; caller
/// must not CP-3 refuse, ack, or count the token in `flip_refused`.
pub const PROGRAM_HELD: u64 = 5;

/// Program-ahead seat (plan s11): drive one head token through the
/// C4 seat, sample, then ack — or, on refusal, consume the chain's
/// synchronous refusal batch and program the next head it names.
/// Loop is bounded by queue depth (each refusal removes at least
/// one token; fuel 8 covers any queue the chain can hold).
///
/// Returns 0 = accepted+acked, 4 = program refused (token retired
/// Cancelled by the chain), 5 = held (PutUncertain/HoldForQuiescence/
/// InProgress retain PendingAck; no ack/refusal), 1 = chain error.
///
/// IRQL: DISPATCH_LEVEL under `state_lock` (push path bounded
/// non-waiting per s11.5; sampler reads mapped VA inline).
/// Outlined: the refusal-batch loop must not inflate caller frames
/// (feed_flip_chain PE bound).
#[inline(never)]
pub fn program_and_ack_head(
    state: &mut VblankChainState,
    gate: &crate::dxgk::kmdod::present_gate::PresentGate,
    out: &mut VblankDrain,
    token: u64,
    buffer: usize,
    address: u64,
    segment: u32,
    pitch_bytes: u32,
    format: PresentFormat,
) -> u64 {
    let mut cur = (token, buffer, address, segment, pitch_bytes, format);
    for _ in 0..8 {
        // S1b per-flip re-arm (plan s11.4 / G5-7 Ruling 1): the publish/ack
        // path is the single owner and calls it BEFORE the C4 seat push so
        // the order is re-arm -> push -> sampler -> ack. Unreachable today:
        // the caller gate-6 consult denies and the C4 seat never returns
        // SEAT_OK until FLIP-5. The persistent ack-count epoch is
        // deliberately NOT reset here: it must survive publishes so a
        // replayed FINISHED record is shed (P1 remains probe-required;
        // restart-at-0 holds fail-closed).
        state.chain.note_notifier_rearmed();
        let verdict = call_program_seat(gate, state, cur.0, cur.1, cur.2, cur.3, cur.4, cur.5);
        if verdict == crate::flip_program::SEAT_OK {
            sample_notifier_snapshot(state);
            // Defensive ack failure (plan s11.2): treat as a
            // refusal (counted) — never leave the token stuck
            // PendingAck (F-A5).
            let acked = match state.flip_chain.as_mut() {
                Some(fc) => fc.note_program_accepted(cur.0).is_ok(),
                None => false,
            };
            if acked {
                return 0;
            }
            state.flip_refused.fetch_add(1, Ordering::Relaxed);
            let (code, next) = consume_refusal_batch(state, out, cur.0);
            match next {
                Some(n) => cur = n,
                None => return code,
            }
            continue;
        }
        if crate::flip_program::is_hold_verdict(verdict) {
            state.program_held.fetch_add(1, Ordering::Relaxed);
            return PROGRAM_HELD;
        }
        let (code, next) = consume_refusal_batch(state, out, cur.0);
        match next {
            Some(n) => cur = n,
            None => return code,
        }
    }
    1
}

/// Outlined refusal consumption (PE frame bound: the by-value
/// batch temp lives only in this frame). Returns (4, next-head)
/// when the refusal batch was consumed, (1, None) on chain error.
#[inline(never)]
fn consume_refusal_batch(
    state: &mut VblankChainState,
    out: &mut VblankDrain,
    token: u64,
) -> (u64, Option<(u64, usize, u64, u32, u32, PresentFormat)>) {
    let ts = now_ns(state);
    // The refusal scratch is a disjoint field of the same
    // allocation; fc borrows only the flip_chain field. It must
    // NEVER be the feed batch scratch (P2): the caller chain
    // (feed_flip_chain) may still hold that batch across this call.
    // SAFETY: disjoint-field borrow via raw pointer (see above).
    let scratch = unsafe { &mut *core::ptr::addr_of_mut!(state.flip_refusal_scratch.0) };
    match state.flip_chain.as_mut() {
        Some(fc) => {
            if fc.note_program_refused_into(token, ts, scratch).is_err() {
                return (1, None);
            }
        }
        None => return (1, None),
    }
    let mut next = None;
    let mut k = 0usize;
    while k < scratch.len {
        match scratch.get(k) {
            Some(nv_win_core::gpu::display::flip_chain_model::FlipChainOutcome::Complete(
                completion,
            )) => {
                state.flip_retired.fetch_add(1, Ordering::Relaxed);
                out.retired = out.retired.saturating_add(1);
                state.pacing.on_completion_mapped(&completion);
            }
            Some(nv_win_core::gpu::display::flip_chain_model::FlipChainOutcome::ProgramFlip {
                token: t2,
                buffer: b2,
                address: a2,
                segment: s2,
                pitch_bytes: p2,
                format: f2,
            }) => {
                state.flip_programs.fetch_add(1, Ordering::Relaxed);
                out.program_flips = out.program_flips.saturating_add(1);
                next = Some((t2, b2, a2, s2, p2, f2));
            }
            _ => {}
        }
        k += 1;
    }
    (4, next)
}

/// Whether `idx` addresses an existing flip-chain buffer slot
/// (S2 step-5 validation shell; read-only).
///
/// IRQL: any (pure read under the caller's lock).
pub fn buffer_slot_valid(state: &VblankChainState, idx: usize) -> bool {
    state
        .flip_chain
        .as_ref()
        .is_some_and(|fc| idx < fc.num_buffers())
}

/// Exact registered-buffer lookup for the submit seat: the resident
/// slot whose backing `gpu_va` equals `address`. Returns
/// `(index, pitch_bytes)`; `None` on no exact hit (honest deny —
/// never substitute the latest tracked address, A2).
///
/// IRQL: any (pure read under the caller's lock).
pub fn registered_buffer_at(state: &VblankChainState, address: u64) -> Option<(usize, u32)> {
    let fc = state.flip_chain.as_ref()?;
    let mut idx = 0usize;
    while idx < fc.num_buffers() {
        if let Some(slot) = fc.slot(idx) {
            if slot.resident {
                if let Some(backing) = slot.backing.as_ref() {
                    if backing.gpu_va == address {
                        return Some((idx, backing.pitch_bytes));
                    }
                }
            }
        }
        idx += 1;
    }
    None
}

/// S3 identity decode (exact form, SetVidPnSourceAddress seat):
/// resolve the opaque DXGK allocation handle through the per-adapter
/// `AllocationIdentityMap` to the bound resident slot whose planner
/// backing `alloc_id` and `gpu_va` match. The DXGK handle value is
/// NEVER compared with a planner `alloc_id`; a missing binding is the
/// distinct `AllocationNotMapped` deny, while a mapped handle whose
/// slot is missing/non-resident/VA-mismatched denies
/// `BufferNotRegistered`. Pure read.
///
/// IRQL: any (pure read under the caller's lock).
pub fn decode_present_buffer(
    state: &VblankChainState,
    dxgk_handle: usize,
    address: u64,
) -> Result<(usize, u32), nv_win_core::gpu::display::flip_chain_model::FlipChainError> {
    let fc = state
        .flip_chain
        .as_ref()
        .ok_or(nv_win_core::gpu::display::flip_chain_model::FlipChainError::AllocationNotMapped)?;
    let (idx, backing) =
        state
            .allocation_identities
            .decode_source(fc, dxgk_handle as u64, address)?;
    Ok((idx, backing.pitch_bytes))
}

/// S3 identity decode (handle-only form, Present seat): consult the
/// explicit DXGK-handle -> planner-slot identity map and read
/// `(index, gpu_va, pitch_bytes)` back from the bound resident
/// registration — caller VA/pitch are never echoed. Map miss is the
/// distinct `AllocationNotMapped` deny.
///
/// IRQL: any (pure read under the caller's lock).
pub fn decode_present_buffer_handle(
    state: &VblankChainState,
    dxgk_handle: usize,
) -> Result<(usize, u64, u32), nv_win_core::gpu::display::flip_chain_model::FlipChainError> {
    let fc = state
        .flip_chain
        .as_ref()
        .ok_or(nv_win_core::gpu::display::flip_chain_model::FlipChainError::AllocationNotMapped)?;
    let (idx, backing) = state
        .allocation_identities
        .decode_source_handle(fc, dxgk_handle as u64)?;
    Ok((idx, backing.gpu_va, backing.pitch_bytes))
}

/// Register a flip buffer's backing together with its DXGK
/// allocation-handle identity binding (S2 registration seat). Both
/// domains are linked atomically: bind failure rolls the registration
/// back; unregister drops the binding.
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`. Returns 0 ok,
/// 1 = no flip chain, 2 = model reject.
pub fn register_buffer(
    state: &mut VblankChainState,
    idx: usize,
    dxgk_handle: u64,
    backing: ScanoutBacking,
) -> u64 {
    let code = {
        let (flip_chain, allocation_identities) =
            (&mut state.flip_chain, &mut state.allocation_identities);
        match flip_chain.as_mut() {
            Some(fc) => {
                match nv_win_core::gpu::display::flip_chain_model::register_buffer_with_identity(
                    fc,
                    allocation_identities,
                    idx,
                    backing,
                    dxgk_handle,
                ) {
                    Ok(()) => 0,
                    Err(_) => 2,
                }
            }
            None => 1,
        }
    };
    publish(state);
    code
}

/// Remove a buffer registration and its DXGK-handle identity binding
/// (S2 rollback seat): drains must have settled tokens first (core
/// refuses in-flight/on-screen and leaves the binding intact on
/// refusal).
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`. Returns 0 ok,
/// 1 = no flip chain, 2 = model reject.
pub fn unregister_buffer(state: &mut VblankChainState, idx: usize) -> u64 {
    let code = {
        let (flip_chain, allocation_identities) =
            (&mut state.flip_chain, &mut state.allocation_identities);
        match flip_chain.as_mut() {
            Some(fc) => {
                match nv_win_core::gpu::display::flip_chain_model::unregister_buffer_with_identity(
                    fc,
                    allocation_identities,
                    idx,
                ) {
                    Ok(()) => 0,
                    Err(_) => 2,
                }
            }
            None => 1,
        }
    };
    publish(state);
    code
}

/// Mirror buffer residency into the flip chain (modeset/VidMm seat).
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`. Returns 0 ok,
/// 1 = no flip chain, 2 = model reject.
pub fn note_buffer_resident(state: &mut VblankChainState, idx: usize, resident: bool) -> u64 {
    let code = match state.flip_chain.as_mut() {
        Some(fc) => match fc.note_buffer_resident(idx, resident) {
            Ok(()) => 0,
            Err(_) => 2,
        },
        None => 1,
    };
    publish(state);
    code
}

/// Stage a flip cancellation (retires at the next accepted event).
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`. Returns 0 ok,
/// 1 = no flip chain, 2 = model reject.
pub fn cancel_flip(state: &mut VblankChainState, token: u64) -> u64 {
    let code = match state.flip_chain.as_mut() {
        Some(fc) => match fc.cancel(token) {
            Ok(()) => 0,
            Err(_) => 2,
        },
        None => 1,
    };
    publish(state);
    code
}

/// Stage a flip supersede (same emission discipline as cancel).
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`. Returns 0 ok,
/// 1 = no flip chain, 2 = model reject.
pub fn supersede_flip(state: &mut VblankChainState, token: u64) -> u64 {
    let code = match state.flip_chain.as_mut() {
        Some(fc) => match fc.supersede(token) {
            Ok(()) => 0,
            Err(_) => 2,
        },
        None => 1,
    };
    publish(state);
    code
}

/// Scanline seat (2): flip-chain anchored estimate at the current ns time,
/// falling back to the chain tick raster (moves only on accepted retraces).
///
/// IRQL: DISPATCH_LEVEL under `state_lock` (reads the QPC; no mutation).
pub fn scanline_at_now(state: &VblankChainState) -> (u32, bool) {
    let now = now_ns(state);
    if let Some(fc) = state.flip_chain.as_ref() {
        if let Some(v) = fc.estimated_scanline_ns(now) {
            return v;
        }
    }
    state.chain.scanline()
}

/// Tick-based chain raster fallback (see `scanline_at_now`).
///
/// IRQL: any (pure read).
pub fn scanline(state: &VblankChainState) -> (u32, bool) {
    state.chain.scanline()
}

/// S5 QueryCurrentFence flip-fence observation (per adapter).
/// Compares the exact tuple of every recorded changing field
/// (flip-token fence, completed present id, DMA completed fence,
/// node ordinal) against this adapter's `FlipFenceTracker`; emits
/// `QcfFlip` on the first observation or any field change. The
/// tracker lives in `VblankChainState` (per adapter), never in a
/// function-static shared across adapters, and the DMA fence is
/// never merged into the token/present-id spaces.
///
/// IRQL: PASSIVE_LEVEL..DISPATCH_LEVEL under `state_lock` (pure
/// reads + change-only klog record; caller holds the lock).
pub fn observe_qcf_flip(state: &mut VblankChainState, dma_completed_fence: u32, node_ordinal: u32) {
    let next = FlipFenceObservation::new(
        flip_token_fence(state),
        completed_present_id(state),
        u64::from(dma_completed_fence),
        node_ordinal,
    );
    if state.qcf_flip_tracker.observe(next) {
        klog::record(
            b"QcfFlip",
            next.flip_token_fence,
            next.completed_present_id,
            next.dma_completed_fence,
            u64::from(next.node_ordinal),
        );
    }
}

/// Chain present-id fence (present-id space; R-G611.4).
///
/// IRQL: any (pure read under the caller's lock discipline).
pub fn completed_present_id(state: &VblankChainState) -> u64 {
    state.chain.last_retired_present_id()
}

/// Flip-chain token fence (token space; R-G611.4).
///
/// IRQL: any (pure read under the caller's lock discipline).
pub fn flip_token_fence(state: &VblankChainState) -> u64 {
    match state.flip_chain.as_ref() {
        Some(fc) => fc.query_current_fence(),
        None => 0,
    }
}

/// DMA completions still awaiting their OS notify (C-3). The DMA path sets
/// this before queueing its DPC notifies and clears it after. While nonzero,
/// the ISR defers CRTC_VSYNC to the DPC so DMA notifies come first.
///
/// IRQL: any (atomic store).
pub fn note_dma_pending(state: &VblankChainState, count: u32) {
    state.dma_pending.store(count, Ordering::Relaxed);
}

/// Whether `head` is currently armed as the vblank source (submit-seat
/// submit-or-fail predicate, audit B5).
///
/// IRQL: any (reads chain source under the caller's lock).
pub fn head_armed(state: &VblankChainState, head: u8) -> bool {
    matches!(
        state.chain.source(),
        VblankSource::HardwareHead { head: armed } if armed == head
    )
}

/// Whether `head` is recorded running (CORE head-state readback latched
/// via `set_head_running`; submit-seat predicate, audit F-b — an armed
/// but not-running head sheds every retrace `HeadNotRunning`).
///
/// IRQL: any (pure read under the caller's lock).
pub fn head_running(state: &VblankChainState, head: u8) -> bool {
    state.chain.head_running(head)
}

/// Whether the completion proof is currently satisfiable: a valid
/// notifier snapshot decoding to `Finished` (submit-seat predicate,
/// audit F-b). Until the S1b seat lands this stays false, keeping
/// the submit seat inert rather than queueing uncompletable tokens.
///
/// IRQL: any (pure read under the caller's lock).
pub fn completion_ready(state: &VblankChainState) -> bool {
    state.readiness.proof_ready()
        && matches!(
            decode_notifier(
                state.readiness.notifier_class(),
                &state.readiness.notifier_words()
            ),
            Ok(s) if s.status == NotifierStatus::Finished
        )
}

/// Whether the C3 executor has registered the scanout buffers
/// (submit-seat predicate, audit F-b).
///
/// IRQL: any (pure read under the caller's lock).
pub fn registration_ready(state: &VblankChainState) -> bool {
    state.readiness.registration_ready()
}

/// C3 executor seat: publish registration readiness (the only writer
/// of the flag). Called once per modeset registration lifecycle.
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`.
pub(crate) fn note_registration_ready(state: &mut VblankChainState, ready: bool) {
    state.readiness.note_registration_ready(ready);
}

/// Whether the C4 ProgramFlip seat is live (submit-seat predicate,
/// audit F-b): without it a queued flip can never be programmed or
/// completed, however valid the notifier proof is.
///
/// IRQL: any (pure read under the caller's lock).
pub fn program_flip_ready(state: &VblankChainState) -> bool {
    state.readiness.program_flip_ready()
}

/// Count of program-ahead hold outcomes (PutUncertain / HoldForQuiescence /
/// InProgress retained PendingAck; distinct from `flip_refused`).
///
/// IRQL: any (atomic read).
pub fn program_held_count(state: &VblankChainState) -> u64 {
    state.program_held.load(Ordering::Relaxed)
}

/// F-A8 head-bootstrap / non-head seat guard read: registration ready +
/// live binding, without `program_flip_ready` (the flag the first
/// successful head publish sets). Non-head submit still gates on
/// `program_flip_ready` / `ready_to_program`.
///
/// IRQL: DISPATCH_LEVEL under `state_lock` (pure read by the caller;
/// no state change).
pub(crate) fn readiness_may_program_head(state: &VblankChainState) -> bool {
    state.readiness.may_program_head()
}

/// F-A8 seat guard read: `token` is the flip-chain head in a
/// programmable state (head + Queued + Unprogrammed|PendingAck).
/// Pure read; no chain (`None`) is never programmable.
///
/// IRQL: DISPATCH_LEVEL under `state_lock` (pure read).
pub(crate) fn flip_head_programmable(state: &VblankChainState, token: u64) -> bool {
    match state.flip_chain.as_ref() {
        Some(fc) => fc.is_programmable_head(token),
        None => false,
    }
}

/// F-A4 seat guard read: the flip-chain residency mirror for
/// `buffer` (false when no chain or no such slot). Pure read.
///
/// IRQL: DISPATCH_LEVEL under `state_lock` (pure read).
pub(crate) fn flip_buffer_resident(state: &VblankChainState, buffer: usize) -> bool {
    match state.flip_chain.as_ref() {
        Some(fc) => fc.slot(buffer).map(|s| s.resident).unwrap_or(false),
        None => false,
    }
}

/// C4 seat: publish ProgramFlip readiness (the only writer of the
/// flag). Called once when the ProgramFlip consumption seat lands.
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`.
pub(crate) fn note_program_flip_ready(state: &mut VblankChainState, ready: bool) {
    state.readiness.note_program_flip_ready(ready);
}

/// Mutable borrow of the CP-3 ack PRESENT_COUNT epoch. Sole consumer:
/// the C4 publish path passing it to `publish_interlocked_pair`.
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`.
pub(crate) fn ack_count_epoch(state: &mut VblankChainState) -> &mut PresentCountEpoch {
    &mut state.ack_count_epoch
}

/// Clear both executor-readiness flags (audit F-b durable invariant):
/// Stop/TDR/restart must never leave a stale ready behind — after a
/// reset the C3/C4 seats must re-run before the submit predicate can
/// pass again. Called by `stop_vblank`, `tdr_reset`, and
/// `restart_after_tdr` (entry, covering early-return paths).
fn clear_readiness(state: &mut VblankChainState, reason: ClearReason, unbind_chain: bool) {
    if unbind_chain {
        state.chain.note_notifier_unbound();
    }
    state.readiness.clear(reason);
    state.ack_count_epoch.note_rearmed();
    state.notifier_record_pa = 0;
    // FLIP-4b: defer the unmap, never drop the VA. The published VA is
    // cleared here (sampler fails closed from this instant); the page
    // itself is unmapped later by the PASSIVE release seat, which takes
    // `notifier_pending_release_va` under the lock first. `note_` helper
    // owns the one-pending rule (see the field doc).
    let withdrawn_va = state.notifier_mapped_va;
    state.notifier_mapped_va = 0;
    note_notifier_pending_release(state, withdrawn_va);
}

/// FLIP-4b pending-release stash (sole writer besides init/take): retain
/// `va` for the next PASSIVE release when the sampler can no longer see
/// it. A zero VA is a no-op; when a VA is already pending the first one
/// wins and a distinct second VA is abandoned (leak-safe, see field doc).
///
/// IRQL: any IRQL the caller already holds under `state_lock`.
pub(crate) fn note_notifier_pending_release(state: &mut VblankChainState, va: usize) {
    if va != 0 && state.notifier_pending_release_va == 0 {
        state.notifier_pending_release_va = va;
    }
}

/// FLIP-4b pending-release take (sole drain): return the pending VA and
/// zero the field, so the PASSIVE seat unmaps it exactly once. Returns 0
/// when nothing is pending (release is then a no-op).
///
/// IRQL: any IRQL the caller already holds under `state_lock`.
pub(crate) fn take_notifier_pending_release(state: &mut VblankChainState) -> usize {
    let va = state.notifier_pending_release_va;
    state.notifier_pending_release_va = 0;
    va
}

/// Withdrawn notifier VA awaiting its PASSIVE unmap (0 = none pending).
/// Pure read for the release seat's caller and parity pins.
///
/// IRQL: any (pure read under the caller's lock).
pub(crate) fn notifier_pending_release_va(state: &VblankChainState) -> usize {
    state.notifier_pending_release_va
}

/// Count one arm-seat failure (audit F-d). Sticky; read by the
/// evidence path via [`arm_failures`].
///
/// IRQL: any (atomic increment).
pub fn note_arm_failure(state: &VblankChainState) {
    state.arm_failures.fetch_add(1, Ordering::Relaxed);
}

/// Arm-seat failures counted at the CommitVidPn seat (audit F-d).
///
/// IRQL: any (atomic read).
pub fn arm_failures(state: &VblankChainState) -> u64 {
    state.arm_failures.load(Ordering::Relaxed)
}

/// Count one S2 step-1 unwind (slot freed after downstream
/// failure). Sticky; emitted on the CommitVP record `b` field.
///
/// IRQL: any (atomic increment).
pub fn note_unwind(state: &VblankChainState) {
    state.unwind_count.fetch_add(1, Ordering::Relaxed);
}

/// S2 step-1 unwinds counted (CommitVP `b` field source).
///
/// IRQL: any (atomic read).
pub fn unwind_count(state: &VblankChainState) -> u64 {
    state.unwind_count.load(Ordering::Relaxed)
}

/// Count one S2 step-1 completeness-attestation refusal (P1).
/// Sticky; emitted on the CommitVP record `c` field (existing
/// site — no new klog record, baseline does not grow).
///
/// IRQL: any (atomic increment).
pub fn note_s2_refusal(state: &VblankChainState) {
    state.s2_refusals.fetch_add(1, Ordering::Relaxed);
}

/// S2 completeness refusals counted (CommitVP `c` field source).
///
/// IRQL: any (atomic read).
pub fn s2_refusal_count(state: &VblankChainState) -> u64 {
    state.s2_refusals.load(Ordering::Relaxed)
}

/// Count one mode-change flush/confirm reject at the CommitVidPn
/// seat (F-A7). Sticky; emitted on the CommitVP record `d` field
/// (existing site — no new klog record, baseline does not grow).
///
/// IRQL: any (atomic increment).
pub fn note_mode_change_failure(state: &VblankChainState) {
    state.mode_change_failures.fetch_add(1, Ordering::Relaxed);
}

/// Mode-change flush/confirm rejects counted (CommitVP `d` field
/// source).
///
/// IRQL: any (atomic read).
pub fn mode_change_failure_count(state: &VblankChainState) -> u64 {
    state.mode_change_failures.load(Ordering::Relaxed)
}

/// Arm a head as the vblank source on the OWNED chain (gate-5 modeset hook;
/// starts NOT running).
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`. Returns 0 ok, 1 bad head.
pub fn arm_head(state: &mut VblankChainState, head: u8) -> u64 {
    let code = match state.chain.arm_head(head) {
        Ok(()) => {
            state.ack_count_epoch.note_rearmed();
            0
        }
        Err(_) => 1,
    };
    publish(state);
    code
}

/// Record a head's running state from its latched CORE state word.
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`. Returns 0 ok, 1 bad head.
pub fn set_head_running(state: &mut VblankChainState, head: u8, running: bool) -> u64 {
    let code = match state.chain.set_head_running(head, running) {
        Ok(()) => 0,
        Err(_) => 1,
    };
    publish(state);
    code
}

/// Record the latest EVO UPDATE completion-notifier snapshot (words are
/// copied by value; this module dereferences no DMA pointer).
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`.
pub fn note_notifier_snapshot(
    state: &mut VblankChainState,
    class: NotifierClass,
    words: [u32; NOTIFIER_DWORDS],
    valid: bool,
) {
    let _ = state.readiness.note_snapshot(class, words, valid);
    publish(state);
}

/// C3 executor seat: publish the resolved BAR1 PA of the core UPDATE
/// notifier record (sole writer; called only after the GMMU map and
/// ctxdma bind + notifier programming are live — plan section 10.1).
/// `record_pa == 0` unbinds (sampler publishes invalid while
/// unmapped). Any binding
/// change invalidates the old snapshot; every (re)bind also
/// clears the mapped VA (F-A3), so the executor MUST re-publish
/// it via `note_notifier_mapped` after its PASSIVE map (the
/// sampler fails closed until then). Bounded concurrent-ISR note:
/// a DIRQL reader holding the previously published snapshot may admit
/// one old retrace before this publish lands; the DPC replay then
/// sheds it against the invalid words — no false completion.
///
/// IRQL: PASSIVE_LEVEL under `state_lock`.
pub(crate) fn note_notifier_binding(state: &mut VblankChainState, record_pa: u64) {
    // Generation bridge (Pi-K2 seam): every bind/rebind issues the
    // next chain u64 generation (same-PA included) and readiness clears the sampled
    // record; unbind (0) unbinds the chain and fully clears
    // readiness. The C3 executor must publish the mapped VA via
    // note_notifier_mapped after binding a nonzero PA (sampler is
    // mapped-only, fail-closed until then).
    if record_pa == 0 {
        state.chain.note_notifier_unbound();
        state.readiness.clear(ClearReason::Unbind);
        state.notifier_record_pa = 0;
        state.notifier_mapped_va = 0;
    } else {
        let generation = state.chain.note_notifier_bound();
        state.notifier_record_pa = record_pa;
        // F-A3: the mapped VA belongs to the PREVIOUS binding —
        // clear it so the sampler can never publish stale words
        // as valid for the new binding. The executor re-publishes
        // via note_notifier_mapped after its PASSIVE map.
        state.notifier_mapped_va = 0;
        state
            .readiness
            .note_bound(NotifierClass::C67dCore, generation);
    }
    state.ack_count_epoch.note_rearmed();
    publish(state);
}

/// C3 executor seat: publish the pre-mapped kernel VA of the
/// notifier record page (sole writer; caller mapped the 4 KiB
/// page at PASSIVE bind time and owns the matching unmap at
/// PASSIVE rebind/stop points AFTER `clear_readiness`).
/// `mapped_va == 0` clears the mapped path and publishes an
/// invalid snapshot immediately (no stale-valid window).
///
/// IRQL: PASSIVE_LEVEL under `state_lock` (setter); the sampler
/// reads the VA lock-held at any IRQL the caller holds.
pub(crate) fn note_notifier_mapped(state: &mut VblankChainState, mapped_va: usize) {
    state.notifier_mapped_va = mapped_va;
    if mapped_va == 0 {
        // R1 timing: invalidate immediately at clear, not at the
        // next sampler call — no stale-valid window for replay.
        note_notifier_snapshot(state, NotifierClass::C67dCore, [0; NOTIFIER_DWORDS], false);
    }
}

/// Whether an S1b binding is currently published.
///
/// IRQL: any (pure read under the caller's lock).
pub fn notifier_bound(state: &VblankChainState) -> bool {
    state.notifier_record_pa != 0
}

/// Executor-resolved PA of the core UPDATE notifier record (0 = unbound).
/// Pure read for the PASSIVE binding executor's withdraw/rebind decisions.
///
/// IRQL: any (pure read under the caller's lock).
pub(crate) fn notifier_record_pa(state: &VblankChainState) -> u64 {
    state.notifier_record_pa
}

/// Pre-mapped record VA of the notifier page (0 = none). Pure read for the
/// PASSIVE binding executor; the sampler itself reads this field directly.
///
/// IRQL: any (pure read under the caller's lock).
pub(crate) fn notifier_mapped_va(state: &VblankChainState) -> usize {
    state.notifier_mapped_va
}

/// Whether a live binding is published and the readiness mirror carries the
/// same nonzero chain generation (the sampler's currency predicate as a read).
///
/// IRQL: any (pure read under the caller's lock).
pub(crate) fn notifier_binding_current(state: &VblankChainState) -> bool {
    let generation = state.chain.current_binding_generation();
    generation != 0 && state.readiness.binding_generation() == generation
}

/// S1b sampler seat (read-only): reads the 16 B notifier record
/// through the executor-prefmapped VA only (F-A2, plan s11.4 —
/// no on-demand mapping in lock-held DISPATCH slices; the S2
/// executor maps at PASSIVE bind time and publishes via
/// `note_notifier_mapped`). Unmapped publishes an invalid
/// snapshot (fail-closed, never stale-valid — R1). Programs
/// nothing and
/// writes nothing through the mapping.
///
/// IRQL: DISPATCH_LEVEL under `state_lock` (C1 arm seat and
/// ack-sample callers). Bounded work: four volatile reads when
/// mapped, no mapping, no waits.
///
/// # Safety
/// `notifier_mapped_va` is published only by
/// `note_notifier_mapped` after the executor's PASSIVE bind-time
/// map and cleared on every (re)bind/unbind, so the VA is valid
/// for the current binding epoch under the caller's lock.
#[inline(never)]
pub fn sample_notifier_snapshot(state: &mut VblankChainState) {
    if state.notifier_mapped_va != 0 {
        // Pre-mapped path (DISPATCH-safe): plain volatile reads of
        // the executor-mapped record page; validity additionally
        // requires the binding generation to still be current.
        // SAFETY: mapped VA published by note_notifier_mapped after the executor's PASSIVE bind-time map; cleared by clear_readiness before any PASSIVE unmap, so the VA stays valid under the caller's lock. Volatile reads only.
        let base = state.notifier_mapped_va as *const u32;
        // SAFETY: VA valid under caller's lock per note_notifier_mapped contract (see above).
        let words = unsafe {
            [
                core::ptr::read_volatile(base),
                core::ptr::read_volatile(base.add(1)),
                core::ptr::read_volatile(base.add(2)),
                core::ptr::read_volatile(base.add(3)),
            ]
        };
        let current = state.chain.current_binding_generation() != 0
            && state.readiness.binding_generation() == state.chain.current_binding_generation();
        let valid = current && decode_notifier(NotifierClass::C67dCore, &words).is_ok();
        note_notifier_snapshot(state, NotifierClass::C67dCore, words, valid);
        return;
    }
    // No on-demand mapping (F-A2, plan s11.4): the sampler reads
    // only the executor-prefmapped VA from the branch above.
    // Unmapped publishes an invalid snapshot (R1): a direct VA
    // clear must never leave stale-valid words behind.
    note_notifier_snapshot(state, NotifierClass::C67dCore, [0; NOTIFIER_DWORDS], false);
}

/// Record whether the armed panel uses replay (ISR predicate bit).
///
/// IRQL: any (single atomic store).
pub fn note_panel_replay(state: &VblankChainState, replay: bool) {
    state.panel_replay.store(replay, Ordering::Relaxed);
}

/// Count `Complete` outcomes in a flip-chain batch (pure).
///
/// IRQL: DISPATCH_LEVEL under `state_lock`.
fn count_batch_retired(batch: &nv_win_core::gpu::display::flip_chain_model::FlipChainBatch) -> u64 {
    let mut n = 0u64;
    let mut k = 0usize;
    while k < batch.len {
        if let Some(FlipChainOutcome::Complete(_)) = batch.get(k) {
            n = n.saturating_add(1);
        }
        k += 1;
    }
    n
}

/// Settle every queued handoff entry as a discard (teardown). Notify-bearing
/// entries leave the storm counter through `pop`.
///
/// IRQL: under `state_lock`, with the ISR quiesced by the caller's contract.
fn discard_handoff(state: &VblankChainState) {
    let _ = state.ring.discard_all();
}

/// Drain the flip chain and count retirements. Outlined so the by-value
/// `FlipChainBatch` (776 B) lives only in this frame, not in every
/// teardown caller's (PE stack bound).
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock` (callers' discipline).
#[inline(never)]
fn drain_flip_count(state: &mut VblankChainState, ts_ns: u64, reason: DrainReason) -> u64 {
    let mut retired_now = 0u64;
    if let Some(fc) = state.flip_chain.as_mut() {
        // SAFETY: flip_batch_scratch is a disjoint field of the same
        // allocation; fc borrows only the flip_chain field.
        let scratch = unsafe { &mut *core::ptr::addr_of_mut!(state.flip_batch_scratch.0) };
        if fc.drain_into(ts_ns, reason, scratch).is_ok() {
            retired_now = count_batch_retired(scratch);
            let mut failed_honest = false;
            let mut k = 0usize;
            while k < scratch.len {
                if let Some(FlipChainOutcome::Complete(completion)) = scratch.get(k) {
                    if completion.kind == CompletionKind::FailedHonest {
                        failed_honest = true;
                    }
                    state.pacing.on_completion_mapped(&completion);
                }
                k += 1;
            }
            if failed_honest {
                state.pacing.drain_failed_honest();
            }
        }
    }
    retired_now
}

/// StopDevice teardown (PASSIVE, under `state_lock`): drain every staged
/// flip exactly once as a cancellation, disarm the chain, drop the notifier
/// snapshot, discard the handoff, and (only under the hw permit) clear the
/// PDISP EN bit for the armed head. The caller must quiesce interrupts first.
///
/// IRQL: PASSIVE_LEVEL.
#[inline(never)]
pub fn stop_vblank(state: &mut VblankChainState, bar0: &mut MappedBar0, hw_permit: bool) {
    if hw_permit {
        if let VblankSource::HardwareHead { head } = state.chain.source() {
            if let Some(en_off) = pdisp_enable_offset(head) {
                let word = bar0.read32(en_off);
                bar0.write32(en_off, word & !(1u32 << PDISP_LAST_DATA_BIT));
            }
        }
    }
    let ts_ns = now_ns(state);
    let retired_now = drain_flip_count(state, ts_ns, DrainReason::Stop);
    state.flip_retired.fetch_add(retired_now, Ordering::Relaxed);
    state
        .chain
        .control_interrupt(InterruptKind::CrtcVsync, false);
    // A stop is not a TDR: nothing to re-arm on a later restart.
    state.tdr_head = None;
    state.chain.disarm();
    clear_readiness(state, ClearReason::Stop, true);
    state.pacing.bump_mode_epoch();
    discard_handoff(state);
    publish(state);
}

/// TDR reset (DISPATCH, under `state_lock`): drain every staged flip exactly
/// once as a cancellation, disarm the chain, drop the snapshot, discard the
/// handoff. Restart re-enters via `restart_after_tdr`; the fence never goes
/// backwards. Returns the flips retired by this drain (logged as
/// `TdrRst.b` by `DxgkDdiResetFromTimeout`, R1).
///
/// IRQL: DISPATCH_LEVEL under `state_lock`.
#[inline(never)]
pub fn tdr_reset(state: &mut VblankChainState) -> u64 {
    let ts_ns = now_ns(state);
    let retired_now = drain_flip_count(state, ts_ns, DrainReason::TdrReset);
    state.flip_retired.fetch_add(retired_now, Ordering::Relaxed);
    // A6: remember the armed head so `restart_after_tdr` can re-arm it.
    state.tdr_head = match state.chain.source() {
        VblankSource::HardwareHead { head } => Some(head),
        _ => None,
    };
    state.chain.disarm();
    clear_readiness(state, ClearReason::TdrReset, true);
    state.pacing.bump_mode_epoch();
    discard_handoff(state);
    publish(state);
    retired_now
}

/// Restart after TDR (RestartFromTimeout seat): reopen flip submits with
/// continuing token ids (flip-chain `restart_after_tdr`).
///
/// IRQL: DISPATCH_LEVEL under `state_lock`. Returns 0 ok, 1 = no flip
/// chain, 2 = wrong state.
#[inline(never)]
pub fn restart_after_tdr(state: &mut VblankChainState) -> u64 {
    // Readiness never survives a restart attempt: C3/C4 seats must
    // re-run before the submit predicate can pass again (even on the
    // early-return paths below). Chain binding epoch is untouched
    // here (TDR reset already unbound it; rebind re-earns it).
    clear_readiness(state, ClearReason::Restart, false);
    state.pacing.bump_mode_epoch();
    // A6: re-arm BOTH chains, proof chain first. Re-arm at the head armed
    // before the reset; the notifier stays invalid until a fresh snapshot and
    // the head stays not-running until the OS observes it awake, so nothing is
    // proven early (fail closed). The flip chain reopens only behind an armed
    // proof chain. Returns 3 when no head was armed before the reset.
    let Some(head) = state.tdr_head else {
        return 3;
    };
    if state.flip_chain.is_none() {
        return 1;
    }
    if state.chain.arm_head(head).is_err() {
        return 3;
    }
    state
        .chain
        .control_interrupt(InterruptKind::CrtcVsync, true);
    let code = match state.flip_chain.as_mut() {
        Some(fc) => match fc.restart_after_tdr() {
            Ok(()) => 0,
            Err(_) => 2,
        },
        None => 1,
    };
    if code == 0 {
        state.tdr_head = None;
    }
    publish(state);
    code
}

/// Current flip-chain timing, for the CommitVidPn modeset flush
/// (F-A7): the flush passes the chain's own timing until the gate-5
/// modeset executor supplies EDID timing at this seat. `None` when
/// no flip chain exists (flush/confirm are then inert).
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`.
pub fn current_flip_timing(state: &VblankChainState) -> Option<FlipTiming> {
    state.flip_chain.as_ref().map(|fc| fc.timing())
}

/// Mode-change flush (modeset seat passthrough).
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`. Returns 0 ok,
/// 1 = no flip chain, 2 = model reject.
pub fn flush_for_mode_change(state: &mut VblankChainState, timing: FlipTiming) -> u64 {
    // A7: the flush completes deterministically now, stamped with
    // the seat's own monotonic ts (same now_ns edge as stop/TDR).
    let ts_ns = now_ns(state);
    let code = match state.flip_chain.as_mut() {
        Some(fc) => {
            // SAFETY: flip_batch_scratch is a disjoint field of the
            // same allocation; fc borrows only the flip_chain field.
            // Outlined *_into: the 776 B batch never rides this frame.
            let scratch = unsafe { &mut *core::ptr::addr_of_mut!(state.flip_batch_scratch.0) };
            match fc.flush_for_mode_change_into(timing, ts_ns, scratch) {
                Ok(()) => {
                    state
                        .flip_retired
                        .fetch_add(count_batch_retired(scratch), Ordering::Relaxed);
                    let mut k = 0usize;
                    while k < scratch.len {
                        if let Some(FlipChainOutcome::Complete(completion)) = scratch.get(k) {
                            state.pacing.on_completion_mapped(&completion);
                        }
                        k += 1;
                    }
                    0
                }
                Err(_) => 2,
            }
        }
        None => 1,
    };
    // The flush cleared the flip chain: refresh the proof snapshot
    // now (mirror stop/TDR seats) instead of leaving it stale.
    publish(state);
    code
}

/// Confirm a mode change (modeset seat passthrough; reopens submits).
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`. Returns 0 ok,
/// 1 = no flip chain, 2 = model reject.
pub fn confirm_mode_change(state: &mut VblankChainState) -> u64 {
    state.pacing.bump_mode_epoch();
    match state.flip_chain.as_mut() {
        Some(fc) => match fc.confirm_mode_change() {
            Ok(()) => 0,
            Err(_) => 2,
        },
        None => 1,
    }
}
