//! Hardware vblank ISR -> DPC -> notify chain (G6-11, the R1 flip fix).
//!
//! Wires the pure models (`irq_demux_model` decode semantics,
//! `vblank_notify_model::VblankNotifyChain` proven latch,
//! `flip_chain_model` token lifecycle) to the WDDM interrupt
//! surface under the gate-6 integration rulings (M1/M2/M3/M7):
//! - M2 single owner: `VblankChainState.chain` is the ONLY
//!   `VblankNotifyChain` instance in production wiring. The flip
//!   chain never constructs, steps, or drains one (storm cadence
//!   is kernel-owned, M13); Pi-K2 adoption seats step this chain
//!   through the same kernel API only.
//! - M1 single completion authority: the proven gate
//!   (`hardware_vblank_proven_ts`: notifier `Finished` + latched
//!   address + armed/running head + monotonic `ts_ns`) runs HERE
//!   in the drain. Only its accepted plan becomes the single
//!   `HardwareVblank{ts_ns, vsync_boundary, proven_address}` event
//!   handed to `FlipChain::on_hardware_vblank` (the only
//!   construction site is `drain_one` below).
//! - M3 units: core timestamps are monotonic nanoseconds (`ts_ns`).
//!   QPC counts exist ONLY at this kernel edge: `qpc_to_ns`
//!   converts with the `KeQueryPerformanceCounter` frequency.
//! - M7: Immediate flips are denied at the kernel edge
//!   (`note_flip`) and in the flip chain; gate 6 is vsync-locked
//!   only (`FlipOnVSyncMmIo` advertised, nothing else).
//!
//! A real PDISP head-timing interrupt is claimed lock-free at
//! DIRQL, handed to the DPC through a single-producer /
//! single-consumer atomic ring, proven, and only then reported to
//! dxgkrnl as `DXGK_INTERRUPT_CRTC_VSYNC` (type 3) from a
//! `DxgkCbSynchronizeExecution` callback at DIRQL. There is NO
//! timer in this file, and every gate fails closed (no claim
//! without decoded PDISP bits, no EN write without the hw permit,
//! no notify without an accepted proven retrace, nothing at all
//! before gate 5 arms a head). Adoption seats (KMD lead,
//! `kernel-wddm/src/dxgk.rs`) are tabled in
//! `docs/VBLANK_KERNEL_WIRING_SPEC.md` §10.
//!
//! Concurrency contract: ring indices/slots and counters are
//! atomic (ISR sole producer, DPC sole consumer, one display MSI
//! vector). Plain fields (chain, flip chain, tracked address,
//! notifier snapshot, QPC anchor) are touched only under the
//! caller's `state_lock`; the ISR never touches them, so DIRQL
//! claim stays lock-free. Evidence: [A] static in-repo analysis,
//! [D] public WDK contract, [V] host-compiled — no VM/HW run yet.

use crate::dxgk::{DxgkArgCbNotifyInterruptData, DxgkInterface, WddmAdapterContext};
use crate::klog;
use crate::nt::{KeQueryPerformanceCounter, Pvoid};
use crate::pci::MappedBar0;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use nv_win_core::gpu::display::evo_notifier::{NotifierClass, NOTIFIER_DWORDS};
use nv_win_core::gpu::display::flip_chain_model::{
    DrainReason, FlipChain, FlipChainOutcome, FlipSubmit, FlipTiming, HardwareVblank,
};
use nv_win_core::gpu::display::present_model::{InterruptKind, PresentFormat};
use nv_win_core::gpu::display::scanout_backing::ScanoutBacking;
use nv_win_core::gpu::display::vblank_notify_model::{NotifyOp, VblankNotifyChain, VblankSource};
use nv_win_core::gpu::irq_demux_model::{
    ack_head_timing, classify_head_timing, head_state_is_awake, pdisp_enable_offset,
    pdisp_head_state_offset, pdisp_stat_offset, HeadTimingSnapshot, IrqClaim, IrqWorkEvent,
    MAX_DISP_TIMING_HEADS, NV_PDISP_FE_RM_INTR_DISPATCH, PDISP_LAST_DATA_BIT, IRQ_RING_CAP,
};
use nv_win_core::gpu::MmioAccess;

/// `DXGK_INTERRUPT_CRTC_VSYNC` (public Learn page "DXGK_INTERRUPT_TYPE":
/// value 3). The const form is load-bearing for the synthetic-events
/// auditor's type resolution.
pub const INTERRUPT_CRTC_VSYNC: u32 = 3;
/// The single VidPn target this adapter reports (source 0 -> 0x100).
pub const VIDPN_TARGET_ID: u32 = 0x100;
/// Max notifies collected per DPC drain (the chain storm guard sheds
/// beyond `STORM_LIMIT` undrained notifies, so a drain never produces
/// more; the bound here is a hard collection cap, overflow is counted).
pub const MAX_DRAIN_NOTIFIES: usize = 8;

/// One collected CRTC_VSYNC notify for the post-unlock emit phase.
// IRQL: DISPATCH_LEVEL (produced by the DPC drain, consumed after unlock).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VblankNotifyItem {
    pub head: u8,
    pub target_id: u32,
    pub address: u64,
    /// Hardware timestamp (monotonic ns, M3) of the accepted retrace.
    pub ts_ns: u64,
}

/// Outcome of one `drain_to_notify` pass: the notifies to emit after
// IRQL: DISPATCH_LEVEL (returned from the DPC drain to the caller).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VblankDrain {
    pub items: [Option<VblankNotifyItem>; MAX_DRAIN_NOTIFIES],
    pub len: usize,
    /// Flip tokens retired this drain (all completion kinds).
    pub retired: u64,
    /// Events shed this drain (unproven / torn / storm / no snapshot).
    pub shed: u64,
}

impl VblankDrain {
    /// IRQL: any (pure constructor).
    pub const fn empty() -> Self {
        Self {
            items: [None; MAX_DRAIN_NOTIFIES],
            len: 0,
            retired: 0,
            shed: 0,
        }
    }
}

/// Per-adapter hardware-vblank chain state. One instance lives in
/// `WddmAdapterContext::vblank_chain` (added by the KMD lead's hook).
///
/// Field groups by concurrency domain (see module contract):
/// - atomic ring + counters: ISR/DPC/PASSIVE-safe, lock-free;
/// - plain fields: `state_lock`-protected, never touched at DIRQL.
pub struct VblankChainState {
    /// SPSC ring slots: 0 = empty (never written), else head+1.
    ring_slots: [AtomicU32; IRQ_RING_CAP],
    /// Producer index (ISR-owned monotonic count).
    ring_head: AtomicU64,
    /// Consumer index (DPC-owned monotonic count).
    ring_tail: AtomicU64,
    /// Events dropped because the ring was full (ISR-side, sticky).
    ring_dropped: AtomicU64,
    /// Panel-replay predicate for the head-timing decode (set by the
    /// modeset hook; default false = LAST_DATA bit, GA104 desktop).
    panel_replay: AtomicBool,
    /// Accepted proven retraces (DPC-side).
    hw_accepted: AtomicU64,
    /// `ts_ns` of the last accepted retrace (DPC-side).
    hw_last_ts_ns: AtomicU64,
    /// Retraces shed in the DPC (unproven/torn/storm/no snapshot).
    hw_shed: AtomicU64,
    /// Enable requests that arrived without the hw permit (no EN
    /// register was written for them; deny-by-default evidence).
    gate_denied: AtomicU64,
    /// Flip tokens issued into the flip chain (`note_flip` successes).
    flip_issued: AtomicU64,
    /// Flip tokens retired (flip-chain `Complete` outcomes executed
    /// across drains and TDR/stop drains).
    flip_retired: AtomicU64,
    /// DPC drain passes entered.
    dpc_runs: AtomicU64,

    /// THE `VblankNotifyChain` (M2 sole owner): proven gate, storm
    /// guard, scanline anchor, present-id fence. Stepped only here.
    chain: VblankNotifyChain,
    /// Flip-token lifecycle (M1 consumer of accepted proven events).
    /// `None` only when construction timing was invalid (deny by
    /// default: vblank notifies still flow, flips never queue).
    flip_chain: Option<FlipChain>,
    /// Software-tracked scanout address (SetVidPnSourceAddress hook):
    /// the address the next retrace must prove latched. 0 = nothing
    /// programmed (every drain event sheds until latched).
    tracked_address: u64,
    /// Latest EVO UPDATE completion-notifier snapshot (gate-5 hook
    /// reads the DMA record; this module never dereferences it).
    notifier_words: [u32; NOTIFIER_DWORDS],
    notifier_class: NotifierClass,
    notifier_valid: bool,
    /// Cached QPC frequency (counts/sec); 0 = not yet queried.
    qpc_freq: u64,
    /// Last raw QPC sample (delta-conversion anchor, M3 edge state).
    last_qpc_counts: u64,
    /// Accumulated monotonic ns at `last_qpc_counts` (0 at anchor).
    last_ts_ns: u64,
    /// Whether the QPC anchor has been taken.
    qpc_anchor_set: bool,
}

/// Throttle counter for the emit-phase klog records (budget guard).
static EMIT_KLOG_CNT: AtomicU64 = AtomicU64::new(0);

impl VblankChainState {
    /// Fresh state for `head` (the gate-5 modeset head, normally 0)
    /// with `num_buffers` flip buffers (2..=4) and the mode timing
    /// (real pixel clock; all core timestamps are ns, M3). Everything
    /// starts disarmed, disabled, and unpermitted: no interrupt can
    /// be claimed or notified until the modeset + ControlInterrupt
    /// hooks drive it. Invalid timing leaves `flip_chain` as `None`
    /// (flips deny by default; vblank proof path still armed-able).
    ///
    /// IRQL: PASSIVE_LEVEL (AddDevice construction).
    pub fn new(head: u8, num_buffers: usize, timing: FlipTiming) -> Self {
        Self {
            ring_slots: core::array::from_fn(|_| AtomicU32::new(0)),
            ring_head: AtomicU64::new(0),
            ring_tail: AtomicU64::new(0),
            ring_dropped: AtomicU64::new(0),
            panel_replay: AtomicBool::new(false),
            hw_accepted: AtomicU64::new(0),
            hw_last_ts_ns: AtomicU64::new(0),
            hw_shed: AtomicU64::new(0),
            gate_denied: AtomicU64::new(0),
            flip_issued: AtomicU64::new(0),
            flip_retired: AtomicU64::new(0),
            dpc_runs: AtomicU64::new(0),
            chain: VblankNotifyChain::new(
                VIDPN_TARGET_ID,
                timing.htotal,
                timing.vtotal,
                timing.vactive,
            ),
            flip_chain: FlipChain::new(head, num_buffers, timing).ok(),
            tracked_address: 0,
            notifier_words: [0; NOTIFIER_DWORDS],
            notifier_class: NotifierClass::C67eWindow,
            notifier_valid: false,
            qpc_freq: 0,
            last_qpc_counts: 0,
            last_ts_ns: 0,
            qpc_anchor_set: false,
        }
    }
}

/// Monotonic QPC count (kernel-edge raw units, converted by `qpc_to_ns`).
///
/// IRQL: DISPATCH_LEVEL and above (counter read only).
fn qpc_now_counts() -> u64 {
    // SAFETY: KeQueryPerformanceCounter with a null frequency pointer is
    // the documented count-only form; the count never goes backwards.
    let count = unsafe { KeQueryPerformanceCounter(core::ptr::null_mut()) };
    count as u64
}

/// QPC counts -> monotonic ns (M3 edge conversion, the ONLY place
/// QPC units enter core timestamps). Delta-accumulated from the
/// first sample (anchor returns 0) so every multiply fits `u64`:
/// `delta = whole*freq + rem`, `ns = whole*1e9 + rem*1e9/freq` with
/// `rem < freq`, so no intermediate exceeds ~1e18 on any real freq.
///
/// IRQL: DISPATCH_LEVEL under `state_lock` (plain anchor fields).
fn qpc_to_ns(state: &mut VblankChainState) -> u64 {
    if state.qpc_freq == 0 {
        let mut freq: i64 = 0;
        // SAFETY: KeQueryPerformanceCounter writes the frequency through
        // the out pointer; `freq` is valid stack storage for the call.
        unsafe {
            KeQueryPerformanceCounter(&mut freq);
        }
        // Windows QPC frequency is never 0; 1 is the no-divide-by-zero
        // degenerate (ns == counts) documented guard.
        state.qpc_freq = if freq > 0 { freq as u64 } else { 1 };
    }
    let now = qpc_now_counts();
    if !state.qpc_anchor_set {
        state.last_qpc_counts = now;
        state.qpc_anchor_set = true;
        return state.last_ts_ns;
    }
    let delta = now.wrapping_sub(state.last_qpc_counts);
    state.last_qpc_counts = now;
    let freq = state.qpc_freq;
    let whole = delta / freq;
    let rem = delta % freq;
    let add_ns = whole
        .saturating_mul(1_000_000_000)
        .saturating_add(rem.saturating_mul(1_000_000_000) / freq);
    state.last_ts_ns = state.last_ts_ns.saturating_add(add_ns);
    state.last_ts_ns
}

/// ISR claim (seat 4): lock-free atomic snapshot + ack at DIRQL.
///
/// Reads the PDISP dispatch word, latches STAT for pending heads,
/// decodes with the pure `classify_head_timing` (both-bits rule),
/// acks every decoded head (EVT write-1-to-clear, no RMW), and
/// enqueues SPSC. Returns nonzero iff a display head-timing vblank
/// was claimed (acked) — dxgkrnl then queues the DPC. Spurious or
/// foreign snapshots return 0 with no ack and no ring write. Ring
/// overflow still acks (storm must stop) but counts the drop.
///
/// IRQL: DIRQL (interrupt routine). Never takes `state_lock`, never
/// allocates, never logs (klog raises to DISPATCH — see module doc).
///
pub fn claim_vblank_atomic(state: &VblankChainState, bar0: &mut MappedBar0) -> u8 {
    let dispatch = bar0.read32(NV_PDISP_FE_RM_INTR_DISPATCH);
    if dispatch & 0xFF == 0 {
        return 0;
    }
    let mut snapshot = HeadTimingSnapshot::empty();
    snapshot.dispatch = dispatch;
    let mut head = 0usize;
    while head < MAX_DISP_TIMING_HEADS {
        let pending = (dispatch >> head) & 1 == 1;
        if pending {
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
    let mut i = 0usize;
    while i < count {
        match events.get(i) {
            Some(Some(IrqWorkEvent::DisplayHeadVblank { head: h })) => {
                if let Some(ack) = ack_head_timing(*h) {
                    bar0.write32(ack.evt_offset, ack.clear_value);
                }
                ring_push(state, *h);
            }
            _ => {}
        }
        i += 1;
    }
    1
}

/// SPSC enqueue (ISR producer). False = dropped (ring full, counted).
///
/// IRQL: DIRQL (called only from `claim_vblank_atomic`).
fn ring_push(state: &VblankChainState, head: u8) -> bool {
    let prod = state.ring_head.load(Ordering::Relaxed);
    let cons = state.ring_tail.load(Ordering::Acquire);
    if prod.wrapping_sub(cons) >= IRQ_RING_CAP as u64 {
        state.ring_dropped.fetch_add(1, Ordering::Relaxed);
        return false;
    }
    let idx = (prod % IRQ_RING_CAP as u64) as usize;
    match state.ring_slots.get(idx) {
        Some(slot) => slot.store(u32::from(head) + 1, Ordering::Relaxed),
        None => return false,
    }
    state.ring_head.store(prod.wrapping_add(1), Ordering::Release);
    true
}

/// DPC drain (seat 5, inside the caller's `lock_at_dpc` block): pop
/// every queued head-timing event, run each through the proven gate
/// on the kernel-owned chain, feed accepted events to the flip
/// chain, COLLECT notify ops for the post-unlock emit phase, and
/// reset the storm guard (`note_dpc_drained` — cadence owned here,
/// M13). Never calls `DxgkCbNotifyInterrupt` under the lock.
///
/// IRQL: DISPATCH_LEVEL, caller holds `state_lock` (the existing
/// `dxgk_ddi_dpc_routine` lock block).
pub fn drain_to_notify(state: &mut VblankChainState) -> VblankDrain {
    let _runs = state.dpc_runs.fetch_add(1, Ordering::Relaxed);
    let mut out = VblankDrain::empty();
    // One conversion per drain: all events in this batch share the
    // anchor sample (equal ts_ns is accepted by every gate).
    let ts_ns = qpc_to_ns(state);
    let head_n = state.ring_head.load(Ordering::Acquire);
    let mut idx = state.ring_tail.load(Ordering::Relaxed);
    // Counter-bounded by the SPSC invariant: head_n - idx <= CAP.
    while idx < head_n {
        let slot_idx = (idx % IRQ_RING_CAP as u64) as usize;
        let raw = match state.ring_slots.get(slot_idx) {
            Some(slot) => slot.load(Ordering::Acquire),
            None => 0,
        };
        if raw == 0 {
            break;
        }
        let head = (raw - 1) as u8;
        drain_one(state, &mut out, head, ts_ns);
        idx += 1;
        state.ring_tail.store(idx, Ordering::Relaxed);
    }
    state.ring_tail.store(idx, Ordering::Release);
    state.chain.note_dpc_drained();
    out
}

/// One drained event: proven gate (sole authority, M1) -> accepted
/// `HardwareVblank` construction (only site) -> flip-chain feed ->
/// canonical chain-plan notify collection.
///
/// IRQL: DISPATCH_LEVEL under `state_lock` (only from `drain_to_notify`).
fn drain_one(state: &mut VblankChainState, out: &mut VblankDrain, head: u8, ts_ns: u64) {
    if !state.notifier_valid || state.tracked_address == 0 {
        state.hw_shed.fetch_add(1, Ordering::Relaxed);
        out.shed = out.shed.saturating_add(1);
        return;
    }
    let plan = match state.chain.hardware_vblank_proven_ts(
        head,
        state.tracked_address,
        state.notifier_class,
        &state.notifier_words,
        ts_ns,
    ) {
        Ok(plan) => plan,
        Err(_) => {
            state.hw_shed.fetch_add(1, Ordering::Relaxed);
            out.shed = out.shed.saturating_add(1);
            return;
        }
    };
    if plan.len == 0 {
        // Storm shed inside the chain: counters already frozen there.
        state.hw_shed.fetch_add(1, Ordering::Relaxed);
        out.shed = out.shed.saturating_add(1);
        return;
    }
    // Accepted proven event (M1): the ONLY HardwareVblank construction.
    let ev = HardwareVblank {
        ts_ns,
        vsync_boundary: true,
        proven_address: state.tracked_address,
    };
    if let Some(fc) = state.flip_chain.as_mut() {
        if fc.head() == head {
            if let Ok(batch) = fc.on_hardware_vblank(ev) {
                let mut k = 0usize;
                while k < batch.len {
                    if let Some(FlipChainOutcome::Complete(_)) = batch.get(k) {
                        state.flip_retired.fetch_add(1, Ordering::Relaxed);
                        out.retired = out.retired.saturating_add(1);
                    }
                    k += 1;
                }
            }
            // Err here = flip-chain state refusal (stopped/drained):
            // the vblank itself was proven and notifies below; flip
            // retirement simply does not happen (honest stall).
        }
    }
    // Canonical notify collection from the chain plan (M6): the
    // flip-chain NotifyVsync echo is never emitted in parallel.
    let mut k = 0usize;
    while k < plan.len {
        match plan.ops.get(k) {
            Some(Some(NotifyOp::NotifyInterrupt {
                target_id,
                address,
                ts_ns: ots,
                ..
            })) => {
                state.hw_accepted.fetch_add(1, Ordering::Relaxed);
                state.hw_last_ts_ns.store(*ots, Ordering::Relaxed);
                match out.items.get_mut(out.len) {
                    Some(slot) if out.len < MAX_DRAIN_NOTIFIES => {
                        *slot = Some(VblankNotifyItem {
                            head,
                            target_id: *target_id,
                            address: *address,
                            ts_ns: *ots,
                        });
                        out.len += 1;
                    }
                    _ => {
                        // Collection cap (storm guard makes this
                        // unreachable in-spec; counted, never silent).
                        state.hw_shed.fetch_add(1, Ordering::Relaxed);
                        out.shed = out.shed.saturating_add(1);
                    }
                }
            }
            Some(Some(NotifyOp::CompleteFlip { .. })) => {
                // Chain-presenter retirements (only if a future seat
                // queue_flips into the chain directly; kernel flip
                // submits go to the flip chain above, never here).
                state.flip_retired.fetch_add(1, Ordering::Relaxed);
                out.retired = out.retired.saturating_add(1);
            }
            _ => {}
        }
        k += 1;
    }
}

/// Payload for the DIRQL synchronous-notify callback.
struct DirqlNotifyCtx {
    bar0: *const MappedBar0,
    dxgk_interface: *const DxgkInterface,
    head: u8,
    target_id: u32,
    address: u64,
}

/// DIRQL callback: re-reads the head's CORE state (living-head double
/// check + the auditor's depth-0 MMIO evidence in this body), then
/// notifies `CRTC_VSYNC` with the proven target/address and queues
/// the DPC. Refuses (returns 0, no notify) when the head is no
/// longer AWAKE — the chain gate at drain time is re-checked against
/// hardware at notify time.
///
/// IRQL: DIRQL (`DxgkCbSynchronizeExecution` callback).
unsafe extern "system" fn dirql_notify_hw_vblank(context: Pvoid) -> u8 {
    if context.is_null() {
        return 0;
    }
    // SAFETY: context is the DirqlNotifyCtx built by notify_one and kept
    // alive on its stack until this synchronous callback returns.
    let s = unsafe { &*context.cast::<DirqlNotifyCtx>() };
    let Some(state_off) = pdisp_head_state_offset(s.head) else {
        return 0;
    };
    // SAFETY: bar0 points at the adapter's live MappedBar0 (stored by
    // notify_one from the live WddmAdapterContext); read32 bounds-checks.
    let bar0 = unsafe { &*s.bar0 };
    if !head_state_is_awake(bar0.read32(state_off)) {
        return 0;
    }
    // Zeroed 256 B buffer per the vsync.rs precedent (dxgkrnl reads
    // union arms + Flags beyond the small struct; a truncated buffer
    // bugchecked 0x119 in run #138). CRTC arm: type@+0x00, VidPnTargetId
    // @+0x08 (proven by the display-only arm), PhysicalAddress @+0x10
    // (former type-3 code layout, docs/PRESENT_HANG_AUDIT.md F1;
    // residual OQ-W1: pin against dispmprt.h before VM enable).
    let mut buf = [0u64; 32];
    buf[0] = u64::from(INTERRUPT_CRTC_VSYNC);
    buf[1] = u64::from(s.target_id);
    buf[2] = s.address;
    let data = buf.as_mut_ptr().cast::<DxgkArgCbNotifyInterruptData>();
    // SAFETY: dxgk_interface is the copied DXGKRNL_INTERFACE pointer from
    // the live adapter context (stored by notify_one); callbacks are
    // Some-checked immediately below before invocation.
    let iface = unsafe { &*s.dxgk_interface };
    if let Some(notify) = iface.dxgk_cb_notify_interrupt {
        // SAFETY: notify callback from the copied interface, Some-checked
        // above; data is the zeroed 256 B stack buffer built above.
        unsafe { notify(iface.device_handle, data) };
    }
    if let Some(queue_dpc) = iface.dxgk_cb_queue_dpc {
        // SAFETY: queue-dpc callback from the copied interface, Some-checked
        // above; per its contract at DIRQL.
        unsafe { queue_dpc(iface.device_handle) };
    }
    1
}

/// Emit one collected notify at DIRQL (no-op without the synchronize
/// callback — the OS simply is not told this retrace; the next
/// retrace re-notifies unconditionally when enabled).
///
/// IRQL: DISPATCH_LEVEL, caller NOT holding `state_lock`.
fn notify_one(ctx: &WddmAdapterContext, item: &VblankNotifyItem) {
    let Some(sync_exec) = ctx.dxgk_interface.dxgk_cb_synchronize_execution else {
        return;
    };
    let mut payload = DirqlNotifyCtx {
        bar0: &ctx.bar0_map,
        dxgk_interface: &ctx.dxgk_interface,
        head: item.head,
        target_id: item.target_id,
        address: item.address,
    };
    let mut ret: u8 = 0;
    // SAFETY: sync_exec is the dxgk_cb_synchronize_execution callback from
    // the copied DXGKRNL_INTERFACE (Some-checked above); payload is stack
    // storage kept alive until the synchronous callback returns.
    unsafe {
        let _ = sync_exec(
            ctx.dxgk_interface.device_handle,
            dirql_notify_hw_vblank,
            (&mut payload as *mut DirqlNotifyCtx).cast(),
            0,
            &mut ret,
        );
    }
}

/// Post-unlock emit phase (seat 5b): fire every collected notify at
/// DIRQL, then record the guarded counters (HwVblank count/last-ts,
/// FlipTokIssued/Retired, DpcRuns) — the ticket-named klog counters,
/// throttled like the codebase's other hot counters (first emit +
/// every 1024th) because klog takes its own lock and must never run
/// under `state_lock`.
///
/// IRQL: DISPATCH_LEVEL, caller NOT holding `state_lock`.
///
pub fn emit_drain_notifies(ctx: &WddmAdapterContext, state: &VblankChainState, drain: &VblankDrain) {
    let mut i = 0usize;
    while i < drain.len {
        match drain.items.get(i) {
            Some(Some(item)) => notify_one(ctx, item),
            _ => {}
        }
        i += 1;
    }
    let n = EMIT_KLOG_CNT.fetch_add(1, Ordering::Relaxed);
    if n == 0 || n % 1024 == 1023 {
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
            state.ring_dropped.load(Ordering::Relaxed),
            retired,
            drain.len as u64,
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
    }
}

/// ControlInterrupt arm/disarm (seats 3, inside the existing locked
/// regions of `dxgk_ddi_control_interrupt{2,3}`). Mirrors the enable
/// into the OWNED chain always (OS intent), but programs the PDISP
/// EN bit ONLY under the caller's hw permit: enable = ack EVT (0x2)
/// first, then RMW-set EN bit 1; disable = RMW-clear EN bit 1.
/// Without the permit nothing is written and `gate_denied` counts it
/// — strict deny-by-default (no unmask, no write, and no notify can
/// follow because no interrupt fires). Non-CRTC_VSYNC kinds are
/// ignored (display-only vsync stays with `kmdod::vsync`).
///
/// Returns a stable code for the caller's VsCtlMd-style logging:
/// 0 = applied, 1 = kind ignored, 2 = gate denied (enable intent
/// recorded, nothing programmed), 3 = no head armed (recorded only).
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock` (MMIO RMW is
/// DIRQL-safe; the call sites hold the lock and are <= DISPATCH).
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
    state.chain.control_interrupt(InterruptKind::CrtcVsync, enable);
    let head = match state.chain.source() {
        VblankSource::HardwareHead { head } => head,
        VblankSource::None => {
            if enable {
                state.gate_denied.fetch_add(1, Ordering::Relaxed);
            }
            return 3;
        }
    };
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

/// Address-latch seat (1): `DxgkDdiSetVidPnSourceAddress` pure
/// consult inside the existing `note_address` lock block. Latches
/// the software-tracked address the proven drain will compare
/// against (source 0 only; other sources recorded nowhere — the
/// single-path miniport has no head for them). Programs nothing.
///
/// IRQL: any (pure consult; call sites run PASSIVE..DISPATCH under
/// `state_lock`). Returns 0 = latched, 1 = bad source, 2 = model reject.
///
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
            0
        }
        Err(_) => 2,
    }
}

/// Present consult seat (6): queue one flip token into the flip
/// chain (M5: the flip chain is the single token allocator;
/// `present_id` from the DDI is NOT used as a token — the kit
/// returns the chain token in the drain accounting only). The
/// caller supplies the decomposed request; Immediate requests are
/// denied at this edge (M7, code 3) and again in the model. No
/// completion can result from this call.
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock` (pure consult).
/// Returns 0 = queued (token issued), 1 = model reject,
/// 2 = no flip chain (misconfigured timing), 3 = Immediate denied.
///
pub fn note_flip(
    state: &mut VblankChainState,
    buffer: usize,
    address: u64,
    segment: u32,
    pitch_bytes: u32,
    format: PresentFormat,
    immediate: bool,
) -> u64 {
    if immediate {
        return 3;
    }
    let req = FlipSubmit {
        buffer,
        address,
        segment,
        pitch_bytes,
        format,
        sync: nv_win_core::gpu::display::flip_chain_model::SyncMode::VsyncLocked,
    };
    match state.flip_chain.as_mut() {
        Some(fc) => match fc.submit(req) {
            Ok(_token) => {
                state.flip_issued.fetch_add(1, Ordering::Relaxed);
                0
            }
            Err(_) => 1,
        },
        None => 2,
    }
}

/// Register a flip buffer's backing (modeset seat passthrough to the
/// flip chain; backing layout validated there).
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`. Returns 0 ok,
/// 1 = no flip chain, 2 = model reject.
///
pub fn register_buffer(state: &mut VblankChainState, idx: usize, backing: ScanoutBacking) -> u64 {
    match state.flip_chain.as_mut() {
        Some(fc) => match fc.register_buffer(idx, backing) {
            Ok(()) => 0,
            Err(_) => 2,
        },
        None => 1,
    }
}

/// Mirror buffer residency into the flip chain (modeset/VidMm seat).
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`. Returns 0 ok,
/// 1 = no flip chain, 2 = model reject.
///
pub fn note_buffer_resident(state: &mut VblankChainState, idx: usize, resident: bool) -> u64 {
    match state.flip_chain.as_mut() {
        Some(fc) => match fc.note_buffer_resident(idx, resident) {
            Ok(()) => 0,
            Err(_) => 2,
        },
        None => 1,
    }
}

/// Stage a flip cancellation (retires at the next accepted event, in
/// token order; never a successful flip).
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`. Returns 0 ok,
/// 1 = no flip chain, 2 = model reject.
///
pub fn cancel_flip(state: &mut VblankChainState, token: u64) -> u64 {
    match state.flip_chain.as_mut() {
        Some(fc) => match fc.cancel(token) {
            Ok(()) => 0,
            Err(_) => 2,
        },
        None => 1,
    }
}

/// Stage a flip supersede (same emission discipline as cancel).
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`. Returns 0 ok,
/// 1 = no flip chain, 2 = model reject.
///
pub fn supersede_flip(state: &mut VblankChainState, token: u64) -> u64 {
    match state.flip_chain.as_mut() {
        Some(fc) => match fc.supersede(token) {
            Ok(()) => 0,
            Err(_) => 2,
        },
        None => 1,
    }
}

/// Scanline seat (2): flip-chain anchored estimate at the current
/// converted ns time, falling back to the chain tick raster (which
/// only moves on accepted retraces — never a software clock).
/// Pure consult (plus the edge QPC read), no per-call logging.
///
/// IRQL: DISPATCH_LEVEL under `state_lock` (converts QPC -> ns).
pub fn scanline_at_now(state: &mut VblankChainState) -> (u32, bool) {
    let now_ns = qpc_to_ns(state);
    if let Some(fc) = state.flip_chain.as_ref() {
        if let Some(v) = fc.estimated_scanline_ns(now_ns) {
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

/// Chain present-id fence (R-G611.4): last present id retired by the
/// OWNED chain's presenter (present-id space). Distinct from the
/// flip-chain token space (`flip_token_fence`); the QueryCurrentFence
/// seat must not merge the two.
///
/// IRQL: any (pure read under the caller's lock discipline).
pub fn completed_present_id(state: &VblankChainState) -> u64 {
    state.chain.last_retired_present_id()
}

/// Flip-chain token fence (R-G611.4): last emitted flip token
/// (token space, the flip accounting `QueryCurrentFence` flip waits
/// observe). 0 with no flip chain / before any retirement.
///
/// IRQL: any (pure read under the caller's lock discipline).
pub fn flip_token_fence(state: &VblankChainState) -> u64 {
    match state.flip_chain.as_ref() {
        Some(fc) => fc.query_current_fence(),
        None => 0,
    }
}

/// Arm a head as the vblank source on the OWNED chain (gate-5
/// modeset hook; starts NOT running — pair with `set_head_running`
/// after observing AWAKE). The flip chain's head is fixed at
/// construction; arming a different head must reconstruct state.
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`. Returns 0 ok, 1 bad head.
///
pub fn arm_head(state: &mut VblankChainState, head: u8) -> u64 {
    match state.chain.arm_head(head) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

/// Record a head's running state from its latched CORE state word
/// (gate-5 modeset/DPC hook; `head_state_is_awake` decides).
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`. Returns 0 ok, 1 bad head.
///
pub fn set_head_running(state: &mut VblankChainState, head: u8, running: bool) -> u64 {
    match state.chain.set_head_running(head, running) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

/// Record the latest EVO UPDATE completion-notifier snapshot for the
/// proven drain (gate-5 EVO hook reads the DMA record and calls
/// this; words are copied by value, this module dereferences no DMA
/// pointer). Invalid snapshots shed every drain event until replaced.
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`.
///
pub fn note_notifier_snapshot(
    state: &mut VblankChainState,
    class: NotifierClass,
    words: [u32; NOTIFIER_DWORDS],
    valid: bool,
) {
    state.notifier_words = words;
    state.notifier_class = class;
    state.notifier_valid = valid;
}

/// Record whether the armed panel uses replay (ISR predicate bit:
/// STAT VBLANK instead of LAST_DATA). Atomic: readable at DIRQL.
///
/// IRQL: any (single atomic store).
pub fn note_panel_replay(state: &VblankChainState, replay: bool) {
    state.panel_replay.store(replay, Ordering::Relaxed);
}

/// Count `Complete` outcomes in a flip-chain batch (pure).
///
/// IRQL: DISPATCH_LEVEL under `state_lock` (only from stop/tdr seats).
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

/// StopDevice teardown (PASSIVE, under `state_lock`): drain every
/// staged flip exactly once as a cancellation (never `Flipped`),
/// disarm the chain, drop the notifier snapshot, drain the ring by
/// advancing the consumer index, and — only under the hw permit —
/// clear the PDISP EN bit for the armed head. The caller must
/// quiesce interrupts first (StopDevice contract: no ISR in flight),
/// same discipline as `kmdod::vsync::stop` flushing its DPC.
///
/// IRQL: PASSIVE_LEVEL.
pub fn stop_vblank(state: &mut VblankChainState, bar0: &mut MappedBar0, hw_permit: bool) {
    if hw_permit {
        if let VblankSource::HardwareHead { head } = state.chain.source() {
            if let Some(en_off) = pdisp_enable_offset(head) {
                let word = bar0.read32(en_off);
                bar0.write32(en_off, word & !(1u32 << PDISP_LAST_DATA_BIT));
            }
        }
    }
    let ts_ns = qpc_to_ns(state);
    let mut retired_now = 0u64;
    if let Some(fc) = state.flip_chain.as_mut() {
        if let Ok(batch) = fc.drain(ts_ns, DrainReason::Stop) {
            retired_now = count_batch_retired(&batch);
        }
    }
    state.flip_retired.fetch_add(retired_now, Ordering::Relaxed);
    state.chain.control_interrupt(InterruptKind::CrtcVsync, false);
    state.chain.disarm();
    state.notifier_valid = false;
    let produced = state.ring_head.load(Ordering::Relaxed);
    state.ring_tail.store(produced, Ordering::Release);
}

/// TDR reset (DISPATCH, under `state_lock`): drain every staged flip
/// exactly once as a cancellation (never `Flipped`), disarm the
/// chain, drop the snapshot, discard queued ring events. Restart
/// re-enters via `restart_after_tdr` at RestartFromTimeout; the
/// fence never goes backwards.
///
/// IRQL: DISPATCH_LEVEL under `state_lock`.
///
pub fn tdr_reset(state: &mut VblankChainState) {
    let ts_ns = qpc_to_ns(state);
    let mut retired_now = 0u64;
    if let Some(fc) = state.flip_chain.as_mut() {
        if let Ok(batch) = fc.drain(ts_ns, DrainReason::TdrReset) {
            retired_now = count_batch_retired(&batch);
        }
    }
    state.flip_retired.fetch_add(retired_now, Ordering::Relaxed);
    state.chain.disarm();
    state.notifier_valid = false;
    let produced = state.ring_head.load(Ordering::Relaxed);
    state.ring_tail.store(produced, Ordering::Release);
}

/// Restart after TDR (RestartFromTimeout seat): reopen flip submits
/// with continuing token ids (flip-chain `restart_after_tdr`).
///
/// IRQL: DISPATCH_LEVEL under `state_lock`. Returns 0 ok, 1 = no
/// flip chain, 2 = wrong state.
///
pub fn restart_after_tdr(state: &mut VblankChainState) -> u64 {
    match state.flip_chain.as_mut() {
        Some(fc) => match fc.restart_after_tdr() {
            Ok(()) => 0,
            Err(_) => 2,
        },
        None => 1,
    }
}

/// Mode-change flush (modeset seat passthrough): staged flips become
/// superseded (emitted at the next accepted event), submissions
/// refused until `confirm_mode_change`.
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`. Returns 0 ok,
/// 1 = no flip chain, 2 = model reject.
///
pub fn flush_for_mode_change(state: &mut VblankChainState, timing: FlipTiming) -> u64 {
    match state.flip_chain.as_mut() {
        Some(fc) => match fc.flush_for_mode_change(timing) {
            Ok(()) => 0,
            Err(_) => 2,
        },
        None => 1,
    }
}

/// Confirm a mode change (modeset seat passthrough; reopens submits).
///
/// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`. Returns 0 ok,
/// 1 = no flip chain, 2 = model reject.
///
pub fn confirm_mode_change(state: &mut VblankChainState) -> u64 {
    match state.flip_chain.as_mut() {
        Some(fc) => match fc.confirm_mode_change() {
            Ok(()) => 0,
            Err(_) => 2,
        },
        None => 1,
    }
}
