#![forbid(unsafe_code)]
//! Full primary-surface flip-chain lifecycle (gate 6): submit ->
//! program -> hardware latch -> in-order token retirement.
//!
//! This is the model the KMD wires between `DxgkDdiPresentDisplayOnly` /
//! `DxgkDdiSetVidPnSourceAddress` and the EVO window UPDATE. Its central
//! honesty rule (the R1 fix in `docs/ACTIVATION_FAILURE_AUDIT.md`): a
//! successful flip completion is produced ONLY by an explicit
//! `HardwareVblank` input event carrying a real PDISP head-timing IRQ
//! (`irq_demux_model::IrqWorkEvent::DisplayHeadVblank` for this head) and
//! a hardware timestamp. There is no timer, no software vblank, and no
//! other completion source: submits, cancels, and mode flushes only
//! *stage* terminal outcomes, which are emitted — in strict token
//! order, exactly once — at the next hardware event, or as cancellations
//! at an explicit TDR/stop drain event (never as successful flips).
//!
//! Consumed (not duplicated) seams:
//! - `present_model`: `PresentFormat`, `program_iso_params` (the ISO
//!   `SET_OFFSET`/`SET_PLANAR_STORAGE` payloads for the latch outcome).
//! - `scanout_backing::validate_scanout_layout` at buffer registration.
//! - `vblank_notify_model::VblankNotifyChain`: every accepted hardware
//!   event first advances the real chain (armed+running head gate), so
//!   vblank/scanline counters move only on hardware events.
//! - `irq_demux_model::IrqWorkEvent::to_vblank_head`: event provenance.

use super::present_model::{program_iso_params, PresentFormat, ScanoutError};
use super::scanout_backing::{validate_scanout_layout, ScanoutBacking, ScanoutBackingError};
use super::vblank_notify_model::{ChainError, VblankNotifyChain};
use crate::gpu::display::present_model::InterruptKind;
use crate::gpu::irq_demux_model::IrqWorkEvent;

/// Flip-chain ring size: DWM primary chains carry 2-4 buffers.
pub const MAX_BUFFERS: usize = 4;
/// Live token records (at most one in flight per buffer).
pub const MAX_PENDING_TOKENS: usize = MAX_BUFFERS;
/// Outcomes emitted per hardware/drain event (terminal drain + one latch).
pub const MAX_FLIP_OUTCOMES: usize = 16;

/// Flip synchronization requested by the submitter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncMode {
    /// Latch only at a vsync-boundary hardware event.
    VsyncLocked,
    /// Latch at the next hardware event of any kind.
    Immediate,
}

/// Terminal kind of an emitted completion. Only `Flipped` is a success;
/// `Cancelled`/`Superseded` are honest non-flip retirements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionKind {
    Flipped,
    Cancelled,
    Superseded,
}

/// One retired token. `ts` is the hardware event timestamp that
/// retired it (vblank event or drain event), never a software clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipCompletion {
    pub token: u64,
    pub buffer: usize,
    pub kind: CompletionKind,
    pub ts: u64,
    pub address: u64,
}

/// One ordered outcome of a hardware/drain event batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlipOutcome {
    /// Program this surface into the EVO window (KMD encodes via the
    /// method-stream builder / `program_iso_params` seam).
    ProgramFlip {
        token: u64,
        buffer: usize,
        address: u64,
        segment: u32,
        pitch_bytes: u32,
        format: PresentFormat,
    },
    /// A token retired (exactly once, in token order).
    Complete(FlipCompletion),
    /// The hardware vsync notification for this event.
    NotifyVsync { ts: u64 },
}

/// Bounded outcome batch for one event. Total emissions per token are
/// exactly-once across all batches (property-tested).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipBatch {
    pub outcomes: [Option<FlipOutcome>; MAX_FLIP_OUTCOMES],
    pub len: usize,
}

impl FlipBatch {
    pub const fn empty() -> Self {
        Self {
            outcomes: [None; MAX_FLIP_OUTCOMES],
            len: 0,
        }
    }

    fn push(&mut self, outcome: FlipOutcome) -> Result<(), FlipChainError> {
        if self.len >= MAX_FLIP_OUTCOMES {
            return Err(FlipChainError::BatchFull);
        }
        match self.outcomes.get_mut(self.len) {
            Some(slot) => {
                *slot = Some(outcome);
                self.len += 1;
                Ok(())
            }
            None => Err(FlipChainError::BatchFull),
        }
    }

    pub fn get(&self, idx: usize) -> Option<FlipOutcome> {
        match self.outcomes.get(idx) {
            Some(v) => *v,
            None => None,
        }
    }
}

/// Explicit hardware vblank input. `irq` must decode (via
/// `irq_demux_model`) to this chain's head; anything else is rejected
/// with no state change. `vsync_boundary` distinguishes retrace from
/// mid-frame head-timing events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HardwareVblank {
    pub ts: u64,
    pub vsync_boundary: bool,
    pub irq: IrqWorkEvent,
}

/// Raster timing for scanline estimation (totals + pixel clock).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipTiming {
    pub active_width: u32,
    pub active_height: u32,
    pub htotal: u32,
    pub vtotal: u32,
    pub vactive: u32,
    pub pixel_clock_khz: u32,
}

impl FlipTiming {
    pub const fn valid(self) -> bool {
        self.active_width > 0
            && self.active_width <= u16::MAX as u32
            && self.active_height > 0
            && self.active_height <= u16::MAX as u32
            && self.htotal >= self.active_width
            && self.vtotal >= self.active_height
            && self.vactive <= self.vtotal
            && self.pixel_clock_khz > 0
    }

    /// Frame period in nanoseconds: `htotal * vtotal` pixel clocks.
    pub const fn frame_period_ns(self) -> u64 {
        if self.pixel_clock_khz == 0 {
            return 0;
        }
        ((self.htotal as u64) * (self.vtotal as u64) * 1000) / (self.pixel_clock_khz as u64)
    }
}

/// One present submission against a registered buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipSubmit {
    pub buffer: usize,
    pub address: u64,
    pub segment: u32,
    pub pitch_bytes: u32,
    pub format: PresentFormat,
    pub sync: SyncMode,
}

/// Why a drain was invoked (completion kinds differ: drains never flip).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrainReason {
    TdrReset,
    Stop,
}

/// Observable counters (sticky; never reset by restart).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FlipCounters {
    pub submitted: u64,
    pub flipped: u64,
    pub cancelled: u64,
    pub superseded: u64,
    pub hw_events: u64,
    pub invalid_events: u64,
}

/// Chain failures. Fail-closed: an `Err` never mutates chain state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlipChainError {
    BadBufferCount,
    BadTiming,
    BadBuffer,
    BufferNotRegistered,
    BufferInUse,
    BufferOnScreen,
    NotResident,
    NullAddress,
    AddressMismatch,
    BadPitch,
    BadToken,
    TokenNotQueued,
    NonMonotonicTimestamp,
    NotHardwareVblank,
    ModeChangePending,
    Stopped,
    BatchFull,
    WrongState,
    Layout(ScanoutBackingError),
    Vblank(ChainError),
    Iso(ScanoutError),
}

impl From<ScanoutBackingError> for FlipChainError {
    fn from(err: ScanoutBackingError) -> Self {
        Self::Layout(err)
    }
}

impl From<ChainError> for FlipChainError {
    fn from(err: ChainError) -> Self {
        Self::Vblank(err)
    }
}

impl From<ScanoutError> for FlipChainError {
    fn from(err: ScanoutError) -> Self {
        Self::Iso(err)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenState {
    Queued,
    CancelledPending,
    SupersededPending,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TokenRecord {
    token: u64,
    buffer: usize,
    sync: SyncMode,
    address: u64,
    segment: u32,
    pitch_bytes: u32,
    format: PresentFormat,
    state: TokenState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChainState {
    Active,
    /// TDR drain done; submissions/hardware refused until restart.
    DrainedByTdr,
    /// Stop drain done; terminal.
    Stopped,
}

/// One buffer slot of the ring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferSlot {
    pub backing: Option<ScanoutBacking>,
    pub resident: bool,
    pub on_screen: bool,
    pub in_flight_token: Option<u64>,
}

impl BufferSlot {
    const fn empty() -> Self {
        Self {
            backing: None,
            resident: false,
            on_screen: false,
            in_flight_token: None,
        }
    }
}

/// The flip chain for one VidPn source/head.
#[derive(Clone, Copy, Debug)]
pub struct FlipChain {
    head: u8,
    num_buffers: usize,
    timing: FlipTiming,
    slots: [BufferSlot; MAX_BUFFERS],
    queue: [Option<TokenRecord>; MAX_PENDING_TOKENS],
    queue_len: usize,
    next_token: u64,
    last_emitted_token: u64,
    programmed_token: Option<u64>,
    programmed_buffer: Option<usize>,
    programmed_address: u64,
    programmed_segment: u32,
    programmed_pitch: u32,
    programmed_format: PresentFormat,
    last_ts: Option<u64>,
    mode_change_pending: bool,
    state: ChainState,
    /// Consumed vblank chain: every accepted hardware event advances
    /// this first, so counters only ever move on hardware events.
    vblank_chain: VblankNotifyChain,
    counters: FlipCounters,
}

impl FlipChain {
    /// Create a chain for `head` (armed+running in the vblank chain:
    /// the caller supplies the head-running evidence) with
    /// `num_buffers` in 2..=4 and a valid timing.
    pub fn new(
        head: u8,
        target_id: u32,
        num_buffers: usize,
        timing: FlipTiming,
    ) -> Result<Self, FlipChainError> {
        if !(2..=MAX_BUFFERS).contains(&num_buffers) {
            return Err(FlipChainError::BadBufferCount);
        }
        if !timing.valid() {
            return Err(FlipChainError::BadTiming);
        }
        let mut vblank_chain =
            VblankNotifyChain::new(target_id, timing.htotal, timing.vtotal, timing.vactive);
        vblank_chain.arm_head(head)?;
        vblank_chain.set_head_running(head, true)?;
        vblank_chain.control_interrupt(InterruptKind::CrtcVsync, true);
        Ok(Self {
            head,
            num_buffers,
            timing,
            slots: [BufferSlot::empty(); MAX_BUFFERS],
            queue: [None; MAX_PENDING_TOKENS],
            queue_len: 0,
            next_token: 1,
            last_emitted_token: 0,
            programmed_token: None,
            programmed_buffer: None,
            programmed_address: 0,
            programmed_segment: 0,
            programmed_pitch: 0,
            programmed_format: PresentFormat::X8R8G8B8,
            last_ts: None,
            mode_change_pending: false,
            state: ChainState::Active,
            vblank_chain,
            counters: FlipCounters::default(),
        })
    }

    pub const fn head(&self) -> u8 {
        self.head
    }

    pub const fn num_buffers(&self) -> usize {
        self.num_buffers
    }

    pub const fn counters(&self) -> FlipCounters {
        self.counters
    }

    /// Tokens staged but not yet emitted (queued or terminal-pending).
    pub const fn pending_len(&self) -> usize {
        self.queue_len
    }

    /// Highest emitted token: the fence `QueryCurrentFence` reports.
    /// Advances only when a completion is emitted at a hardware/drain
    /// event, in strict token order.
    pub const fn completed_fence(&self) -> u64 {
        self.last_emitted_token
    }

    pub const fn query_current_fence(&self) -> u64 {
        self.last_emitted_token
    }

    pub const fn programmed_buffer(&self) -> Option<usize> {
        self.programmed_buffer
    }

    pub const fn programmed_address(&self) -> u64 {
        self.programmed_address
    }

    pub const fn mode_change_pending(&self) -> bool {
        self.mode_change_pending
    }

    /// Hardware vblank count from the consumed vblank chain.
    pub fn vblank_count(&self) -> u32 {
        self.vblank_chain.vblank()
    }

    pub fn slot(&self, idx: usize) -> Option<BufferSlot> {
        if idx >= self.num_buffers {
            return None;
        }
        self.slots.get(idx).copied()
    }

    fn slot_mut(&mut self, idx: usize) -> Result<&mut BufferSlot, FlipChainError> {
        if idx >= self.num_buffers {
            return Err(FlipChainError::BadBuffer);
        }
        match self.slots.get_mut(idx) {
            Some(s) => Ok(s),
            None => Err(FlipChainError::BadBuffer),
        }
    }

    /// Register a buffer's backing store (validated against the ISO
    /// layout contract). Re-registering a free slot replaces it.
    pub fn register_buffer(
        &mut self,
        idx: usize,
        backing: ScanoutBacking,
    ) -> Result<(), FlipChainError> {
        validate_scanout_layout(
            backing.pitch_bytes,
            self.timing.active_width as u16,
            self.timing.active_height as u16,
            backing.size_bytes,
        )?;
        if backing.gpu_va == 0 {
            return Err(FlipChainError::NullAddress);
        }
        let slot = self.slot_mut(idx)?;
        if slot.in_flight_token.is_some() {
            return Err(FlipChainError::BufferInUse);
        }
        slot.backing = Some(backing);
        slot.on_screen = false;
        Ok(())
    }

    /// Mirror VidMm/session residency for a buffer (the session-side
    /// `note_resident` seam). Submissions require this flag.
    pub fn note_buffer_resident(
        &mut self,
        idx: usize,
        resident: bool,
    ) -> Result<(), FlipChainError> {
        let slot = self.slot_mut(idx)?;
        slot.resident = resident;
        Ok(())
    }

    fn queue_get(&self, pos: usize) -> Option<TokenRecord> {
        match self.queue.get(pos) {
            Some(Some(r)) => Some(*r),
            _ => None,
        }
    }

    fn queue_remove_at(&mut self, pos: usize) {
        if pos >= self.queue_len {
            return;
        }
        let mut i = pos;
        while i + 1 < self.queue_len {
            let next = self.queue_get(i + 1);
            if let Some(slot) = self.queue.get_mut(i) {
                *slot = next;
            }
            i += 1;
        }
        if let Some(slot) = self.queue.get_mut(self.queue_len - 1) {
            *slot = None;
        }
        self.queue_len -= 1;
    }

    fn find_token_pos(&self, token: u64) -> Option<usize> {
        let mut i = 0;
        while i < self.queue_len {
            match self.queue_get(i) {
                Some(r) if r.token == token => return Some(i),
                _ => {}
            }
            i += 1;
        }
        None
    }

    /// Stage one flip. Returns its token; stages nothing else. No
    /// completion can result from this call.
    pub fn submit(&mut self, req: FlipSubmit) -> Result<u64, FlipChainError> {
        if self.state != ChainState::Active {
            return Err(FlipChainError::Stopped);
        }
        if self.mode_change_pending {
            return Err(FlipChainError::ModeChangePending);
        }
        let idx = req.buffer;
        let slot = self.slot_mut(idx)?;
        let backing = match slot.backing {
            Some(b) => b,
            None => return Err(FlipChainError::BufferNotRegistered),
        };
        if slot.in_flight_token.is_some() {
            return Err(FlipChainError::BufferInUse);
        }
        if slot.on_screen {
            return Err(FlipChainError::BufferOnScreen);
        }
        if !slot.resident {
            return Err(FlipChainError::NotResident);
        }
        if req.address == 0 {
            return Err(FlipChainError::NullAddress);
        }
        if req.address != backing.gpu_va {
            return Err(FlipChainError::AddressMismatch);
        }
        if req.pitch_bytes != backing.pitch_bytes {
            return Err(FlipChainError::BadPitch);
        }
        if self.queue_len >= MAX_PENDING_TOKENS {
            return Err(FlipChainError::BufferInUse);
        }
        let token = self.next_token;
        self.next_token = self.next_token.saturating_add(1);
        let rec = TokenRecord {
            token,
            buffer: idx,
            sync: req.sync,
            address: req.address,
            segment: req.segment,
            pitch_bytes: req.pitch_bytes,
            format: req.format,
            state: TokenState::Queued,
        };
        match self.queue.get_mut(self.queue_len) {
            Some(slotq) => *slotq = Some(rec),
            None => return Err(FlipChainError::BufferInUse),
        }
        self.queue_len += 1;
        if let Ok(s) = self.slot_mut(idx) {
            s.in_flight_token = Some(token);
        }
        self.counters.submitted = self.counters.submitted.saturating_add(1);
        Ok(token)
    }

    /// Stage a cancellation: the token's completion (kind `Cancelled`)
    /// is emitted at the next hardware event, in token order.
    pub fn cancel(&mut self, token: u64) -> Result<(), FlipChainError> {
        self.mark_pending(token, TokenState::CancelledPending)
    }

    /// Stage a supersede: same emission discipline, kind `Superseded`.
    pub fn supersede(&mut self, token: u64) -> Result<(), FlipChainError> {
        self.mark_pending(token, TokenState::SupersededPending)
    }

    fn mark_pending(&mut self, token: u64, state: TokenState) -> Result<(), FlipChainError> {
        if token == 0 {
            return Err(FlipChainError::BadToken);
        }
        let pos = match self.find_token_pos(token) {
            Some(p) => p,
            None => return Err(FlipChainError::BadToken),
        };
        match self.queue.get_mut(pos) {
            Some(Some(r)) => {
                if r.state != TokenState::Queued {
                    return Err(FlipChainError::TokenNotQueued);
                }
                let buffer = r.buffer;
                r.state = state;
                if let Ok(s) = self.slot_mut(buffer) {
                    s.in_flight_token = None;
                }
                Ok(())
            }
            _ => Err(FlipChainError::BadToken),
        }
    }

    /// Emit one terminal-pending record (FIFO head). Caller guarantees
    /// the head record is terminal-pending.
    fn emit_terminal_head(&mut self, batch: &mut FlipBatch, ts: u64) -> Result<(), FlipChainError> {
        let rec = match self.queue_get(0) {
            Some(r) => r,
            None => return Ok(()),
        };
        let kind = match rec.state {
            TokenState::CancelledPending | TokenState::Queued => CompletionKind::Cancelled,
            TokenState::SupersededPending => CompletionKind::Superseded,
        };
        self.queue_remove_at(0);
        self.last_emitted_token = rec.token;
        match kind {
            CompletionKind::Cancelled => {
                self.counters.cancelled = self.counters.cancelled.saturating_add(1);
            }
            CompletionKind::Superseded => {
                self.counters.superseded = self.counters.superseded.saturating_add(1);
            }
            CompletionKind::Flipped => {}
        }
        batch.push(FlipOutcome::Complete(FlipCompletion {
            token: rec.token,
            buffer: rec.buffer,
            kind,
            ts,
            address: rec.address,
        }))
    }

    /// Token lifecycle state for a still-staged token (`None` once
    /// emitted or never issued).
    pub fn token_state(&self, token: u64) -> Option<TokenState> {
        let pos = self.find_token_pos(token)?;
        self.queue_get(pos).map(|r| r.state)
    }

    /// The one completion-producing entry point for successful flips.
    /// Advances the consumed vblank chain, drains terminal-pending
    /// heads in FIFO order, and latches at most one queued flip (only
    /// at a vsync boundary unless the flip is `Immediate`).
    pub fn on_hardware_vblank(&mut self, ev: HardwareVblank) -> Result<FlipBatch, FlipChainError> {
        if ev.irq.to_vblank_head() != Some(self.head) {
            self.counters.invalid_events = self.counters.invalid_events.saturating_add(1);
            return Err(FlipChainError::NotHardwareVblank);
        }
        if self.state != ChainState::Active {
            return Err(FlipChainError::Stopped);
        }
        if let Some(last) = self.last_ts {
            if ev.ts < last {
                self.counters.invalid_events = self.counters.invalid_events.saturating_add(1);
                return Err(FlipChainError::NonMonotonicTimestamp);
            }
        }
        // Consumed chain first: counters move only on hardware events.
        // Its storm guard sheds events until the DPC drain is noted;
        // this chain drains its notify plan synchronously per event
        // (the KMD DPC equivalent), so the guard never sheds a latch.
        self.vblank_chain.hardware_vblank(self.head)?;
        self.vblank_chain.note_dpc_drained();
        self.last_ts = Some(ev.ts);
        self.counters.hw_events = self.counters.hw_events.saturating_add(1);

        let mut batch = FlipBatch::empty();
        batch.push(FlipOutcome::NotifyVsync { ts: ev.ts })?;
        let mut latched = false;
        while let Some(rec) = self.queue_get(0) {
            match rec.state {
                TokenState::CancelledPending | TokenState::SupersededPending => {
                    self.emit_terminal_head(&mut batch, ev.ts)?;
                }
                TokenState::Queued => {
                    if latched {
                        break;
                    }
                    let eligible = rec.sync == SyncMode::Immediate || ev.vsync_boundary;
                    if !eligible {
                        break;
                    }
                    self.queue_remove_at(0);
                    if let Some(prev) = self.programmed_buffer {
                        if let Ok(s) = self.slot_mut(prev) {
                            s.on_screen = false;
                        }
                    }
                    if let Ok(s) = self.slot_mut(rec.buffer) {
                        s.on_screen = true;
                        s.in_flight_token = None;
                    }
                    self.programmed_token = Some(rec.token);
                    self.programmed_buffer = Some(rec.buffer);
                    self.programmed_address = rec.address;
                    self.programmed_segment = rec.segment;
                    self.programmed_pitch = rec.pitch_bytes;
                    self.programmed_format = rec.format;
                    self.last_emitted_token = rec.token;
                    self.counters.flipped = self.counters.flipped.saturating_add(1);
                    batch.push(FlipOutcome::ProgramFlip {
                        token: rec.token,
                        buffer: rec.buffer,
                        address: rec.address,
                        segment: rec.segment,
                        pitch_bytes: rec.pitch_bytes,
                        format: rec.format,
                    })?;
                    batch.push(FlipOutcome::Complete(FlipCompletion {
                        token: rec.token,
                        buffer: rec.buffer,
                        kind: CompletionKind::Flipped,
                        ts: ev.ts,
                        address: rec.address,
                    }))?;
                    latched = true;
                }
            }
        }
        Ok(batch)
    }

    /// TDR/stop drain: every staged token completes exactly once as a
    /// cancellation-kind completion stamped with the drain event `ts`
    /// (never `Flipped`). Idempotent on an empty queue.
    pub fn drain(&mut self, ts: u64, reason: DrainReason) -> Result<FlipBatch, FlipChainError> {
        if let Some(last) = self.last_ts {
            if ts < last {
                self.counters.invalid_events = self.counters.invalid_events.saturating_add(1);
                return Err(FlipChainError::NonMonotonicTimestamp);
            }
        }
        let mut batch = FlipBatch::empty();
        while self.queue_len > 0 {
            self.emit_terminal_head(&mut batch, ts)?;
        }
        let mut i = 0;
        while i < MAX_BUFFERS {
            if let Some(s) = self.slots.get_mut(i) {
                s.on_screen = false;
                s.in_flight_token = None;
            }
            i += 1;
        }
        self.programmed_token = None;
        self.programmed_buffer = None;
        self.programmed_address = 0;
        self.last_ts = Some(ts);
        self.state = match reason {
            DrainReason::TdrReset => ChainState::DrainedByTdr,
            DrainReason::Stop => ChainState::Stopped,
        };
        Ok(batch)
    }

    /// Restart after a TDR drain: fresh Active chain (token counter,
    /// fence, and counters continue monotonically; buffers keep their
    /// registrations and residency flags re-driven by the caller).
    pub fn restart_after_tdr(&mut self) -> Result<(), FlipChainError> {
        if self.state != ChainState::DrainedByTdr {
            return Err(FlipChainError::WrongState);
        }
        self.state = ChainState::Active;
        self.mode_change_pending = false;
        Ok(())
    }

    /// Mode-change flush: staged flips become superseded (emitted at
    /// the next hardware event), the head blanks, and submissions are
    /// refused until `confirm_mode_change`.
    pub fn flush_for_mode_change(&mut self, timing: FlipTiming) -> Result<(), FlipChainError> {
        if self.state != ChainState::Active {
            return Err(FlipChainError::Stopped);
        }
        if !timing.valid() {
            return Err(FlipChainError::BadTiming);
        }
        self.timing = timing;
        let mut i = 0;
        while i < self.queue_len {
            if let Some(Some(r)) = self.queue.get_mut(i) {
                if r.state == TokenState::Queued {
                    r.state = TokenState::SupersededPending;
                }
            }
            i += 1;
        }
        let mut j = 0;
        while j < MAX_BUFFERS {
            if let Some(s) = self.slots.get_mut(j) {
                s.on_screen = false;
                s.in_flight_token = None;
            }
            j += 1;
        }
        self.programmed_token = None;
        self.programmed_buffer = None;
        self.programmed_address = 0;
        self.mode_change_pending = true;
        Ok(())
    }

    pub fn confirm_mode_change(&mut self) -> Result<(), FlipChainError> {
        if self.state != ChainState::Active {
            return Err(FlipChainError::Stopped);
        }
        self.mode_change_pending = false;
        Ok(())
    }

    /// Raster estimate at `now_ts` from the last hardware event:
    /// `(line, in_vblank)`, wrapping modulo `vtotal` until the next
    /// hardware event re-anchors. `None` before the first event or on
    /// a backwards timestamp. Authoritative counters stay in the
    /// consumed vblank chain (`vblank_count`).
    pub fn scanline_at(&self, now_ts: u64) -> Option<(u32, bool)> {
        let last = self.last_ts?;
        let period = self.timing.frame_period_ns();
        if period == 0 || self.timing.vtotal == 0 {
            return None;
        }
        let elapsed = now_ts.checked_sub(last)?;
        let line128 = (elapsed as u128 * self.timing.vtotal as u128) / period as u128;
        let line = (line128 % self.timing.vtotal as u128) as u32;
        Some((line, line >= self.timing.vactive))
    }

    /// ISO programming payloads for a staged or just-latched token via
    /// the consumed `present_model::program_iso_params` seam (the KMD
    /// feeds these to the EVO window `SET_CONTEXT_DMA_ISO`/`SET_OFFSET`
    /// methods next to the batch's `ProgramFlip` outcome).
    pub fn iso_program_for(
        &self,
        token: u64,
        ctx_dma: u32,
        ctxdma_base: u64,
    ) -> Result<super::present_model::IsoProgram, FlipChainError> {
        let (address, pitch, format) = if self.programmed_token == Some(token) {
            (
                self.programmed_address,
                self.programmed_pitch,
                self.programmed_format,
            )
        } else {
            match self.find_token_pos(token) {
                Some(pos) => match self.queue_get(pos) {
                    Some(r) if r.state == TokenState::Queued => {
                        (r.address, r.pitch_bytes, r.format)
                    }
                    _ => return Err(FlipChainError::BadToken),
                },
                None => return Err(FlipChainError::BadToken),
            }
        };
        let offset = address
            .checked_sub(ctxdma_base)
            .ok_or(FlipChainError::AddressMismatch)?;
        Ok(program_iso_params(
            ctx_dma,
            offset,
            pitch,
            self.timing.active_width as u16,
            format,
        )?)
    }
}

#[cfg(test)]
#[path = "flip_chain_model/tests.rs"]
mod tests;
