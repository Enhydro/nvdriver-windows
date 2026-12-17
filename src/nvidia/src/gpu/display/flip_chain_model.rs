#![forbid(unsafe_code)]
//! Full primary-surface flip-chain lifecycle (gate 6): submit ->
//! program -> hardware latch -> in-order token retirement.
//!
//! This is the model the KMD wires between `DxgkDdiPresentDisplayOnly` /
//! `DxgkDdiSetVidPnSourceAddress` and the EVO window UPDATE. Its central
//! honesty rule (the R1 fix in `docs/ACTIVATION_FAILURE_AUDIT.md`, M1
//! ruling): the single completion authority is the kernel's accepted
//! `hardware_vblank_proven` event, consumed here as the one
//! `HardwareVblank{ts_ns}` type. This module never calls the unproven
//! detach path and never trusts an event whose `proven_address` does
//! not match the queued head flip. Submits, cancels, and mode flushes
//! only *stage* terminal outcomes, emitted — in strict token order,
//! exactly once — at the next proven event, or as cancellations at an
//! explicit TDR/stop drain event (never as successful flips).
//!
//! Consumed (not duplicated) seams:
//! - `present_model`: `PresentFormat`, `program_iso_params` (the ISO
//!   `SET_OFFSET`/`SET_PLANAR_STORAGE` payloads for the latch outcome).
//! - `scanout_backing::validate_scanout_layout` at buffer registration.
//! - The kernel-owned `VblankNotifyChain` (`hardware_vblank_proven`):
//!   this module owns NO chain instance (M2: G5-4's kernel
//!   `vblank_chain` is the single owner) and performs NO storm-drain
//!   cadence (M13: `note_dpc_drained` stays KMD-owned). The accepted
//!   proven event arrives pre-built as `HardwareVblank`.
//! - Token allocation (M5): this module is the ONE token/present-id
//!   allocator; `next_token_id()` is exposed for Pi-K2/KMD adoption
//!   instead of parallel counters elsewhere.

use super::present_model::{program_iso_params, PresentFormat, ScanoutError};
use super::scanout_backing::{validate_scanout_layout, ScanoutBacking, ScanoutBackingError};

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

/// Terminal kind of an emitted completion. Only `Flipped` is a success.
/// `Cancelled` is a caller-requested cancellation, `Superseded` a
/// mode-change/replacement retirement, and `FailedHonest` the honest
/// close for a queued flip retired by a TDR/stop drain: a terminal
/// failure outcome that closes the token exactly once (A8) — the KMD
/// maps it to an OS-wait failure, never a silent hang.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionKind {
    Flipped,
    Cancelled,
    Superseded,
    FailedHonest,
}

/// One retired token. `ts` is the hardware event timestamp that
/// retired it (vblank event or drain event), never a software clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipChainCompletion {
    pub token: u64,
    pub buffer: usize,
    pub kind: CompletionKind,
    pub ts_ns: u64,
    pub address: u64,
}

/// One ordered outcome of a hardware/drain event batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlipChainOutcome {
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
    Complete(FlipChainCompletion),
    /// The hardware vsync notification for this event.
    NotifyVsync { ts_ns: u64 },
}

/// Bounded outcome batch for one event. Total emissions per token are
/// exactly-once across all batches (property-tested).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipChainBatch {
    pub outcomes: [Option<FlipChainOutcome>; MAX_FLIP_OUTCOMES],
    pub len: usize,
}

impl FlipChainBatch {
    pub const fn empty() -> Self {
        Self {
            outcomes: [None; MAX_FLIP_OUTCOMES],
            len: 0,
        }
    }

    fn push(&mut self, outcome: FlipChainOutcome) -> Result<(), FlipChainError> {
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

    pub fn get(&self, idx: usize) -> Option<FlipChainOutcome> {
        match self.outcomes.get(idx) {
            Some(v) => *v,
            None => None,
        }
    }
}

/// One ACCEPTED proven hardware event: the single latch/event type
/// (M1). Constructed only by the kernel seam after
/// `hardware_vblank_proven` accepts a retrace (R-G611); fields are
/// plain data because the proof already happened upstream.
/// `proven_address` is the ISR-latched scanout address that proof
/// matched; `ts_ns` is monotonic nanoseconds (M3: QPC counts are
/// converted at the kernel edge, never here).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HardwareVblank {
    pub ts_ns: u64,
    pub vsync_boundary: bool,
    pub proven_address: u64,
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

/// Result of staging one flip (CP-1): the token id and whether it became
/// the queue head immediately (an empty queue at submit). A head submit
/// is programmed by the S3 seat before/around queueing; a non-head is
/// programmed later when the drain-batch `ProgramFlip` names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubmitResult {
    pub token: u64,
    pub became_head: bool,
}

/// Per-token kernel program state (CP-3). `Unprogrammed` is the
/// fail-closed default: no `Complete{Flipped}` can fire until
/// `note_program_accepted` for that token. `PendingAck` is set when a
/// drain-batch `ProgramFlip` asks the kernel to program the next head;
/// `Accepted` is the only state that permits a successful completion.
/// A refusal is terminal immediately (`Complete{Cancelled}`), so there
/// is no persistent `Refused` state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgramState {
    Unprogrammed,
    PendingAck,
    Accepted,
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
    pub failed_honest: u64,
    pub hw_events: u64,
    pub invalid_events: u64,
    /// Same-timestamp events shed as duplicates of the vblank already
    /// consumed (A3): counted, never latched, never an error.
    pub duplicate_events: u64,
    /// CP-3: program refusals that retired a token as `Cancelled`
    /// (deterministic, exactly-once, never `Flipped`).
    pub program_refused: u64,
    /// CP-3: late refusals after `ProgramAccepted` rejected as a
    /// counted no-op (the token stays accepted/queued; no second
    /// terminal, never un-Flips).
    pub program_state_invalid: u64,
    /// CP-3: proven events that reached an unaccepted head and were
    /// shed NotifyVsync-only (fail-closed; the token stays queued).
    pub unacked_program_shed: u64,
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
    /// Timestamp 0 is the unset sentinel, never valid evidence (A9).
    InvalidTimestamp,
    NotHardwareVblank,
    ModeChangePending,
    Stopped,
    BatchFull,
    WrongState,
    /// `SyncMode::Immediate` while `FlipImmediateMmIo` is not
    /// advertised (M7): gate 6 is VsyncLocked only.
    ImmediateNotAdvertised,
    /// S2 registration alias: another slot already owns this
    /// `gpu_va`/`alloc_id`, or the physical ranges overlap. Uniqueness
    /// keeps core resolution identical to the kernel's first-match
    /// `registered_buffer_at`.
    AliasedBuffer,
    /// S3 allocation-identity map miss: no binding exists for the
    /// presented DXGK allocation handle. Distinct from
    /// `BufferNotRegistered` (mapped handle whose hidden buffer is
    /// missing, non-resident, or VA-mismatched); decode never compares
    /// a DXGK handle with a planner `alloc_id` directly.
    AllocationNotMapped,
    /// S3 allocation-identity binding rejected (zero handle or alloc
    /// id, out-of-range slot, or duplicate/conflicting slot entry).
    BadAllocationIdentity,
    /// S2 proof quarantine: the VA was unregistered and its kernel
    /// proof has not been cleared (`note_proof_cleared`) yet.
    ProofPending,
    /// S2 stale proof: a proven event stamped at or before the
    /// proof-clear fence, so it cannot name the current registration.
    StaleProof,
    /// S2 proof-clear mismatch: unknown or already-consumed
    /// invalidation (wrong VA/alloc/gen or double clear).
    StaleProofInvalidation,
    /// S2 registration format pin: only `B8G8R8A8` registers until
    /// allocation-desc format decode lands.
    UnsupportedFormat,
    /// Submit format does not match the registered backing format
    /// (metadata divergence would program the wrong `SET_PARAMS`).
    FormatMismatch,
    Layout(ScanoutBackingError),
    Iso(ScanoutError),
}

impl From<ScanoutBackingError> for FlipChainError {
    fn from(err: ScanoutBackingError) -> Self {
        Self::Layout(err)
    }
}

impl From<ScanoutError> for FlipChainError {
    fn from(err: ScanoutError) -> Self {
        Self::Iso(err)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlipChainTokenState {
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
    state: FlipChainTokenState,
    program: ProgramState,
    /// `true` for legacy `submit()` tokens: pre-CP staging (Accepted)
    /// and the pre-CP `ProgramFlip`-then-`Complete` batch shape.
    legacy: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FlipChainState {
    Active,
    /// TDR drain done; submissions/hardware refused until restart.
    DrainedByTdr,
    /// Stop drain done; terminal.
    Stopped,
}

/// One buffer slot of the ring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipChainBufferSlot {
    pub backing: Option<ScanoutBacking>,
    pub resident: bool,
    pub on_screen: bool,
    pub in_flight_token: Option<u64>,
}

impl FlipChainBufferSlot {
    const fn empty() -> Self {
        Self {
            backing: None,
            resident: false,
            on_screen: false,
            in_flight_token: None,
        }
    }
}

/// One explicit allocation-identity binding: DXGK allocation handle
/// (opaque value from the DXGK DDI handle domain, e.g.
/// `DXGKARG_SETVIDPNSOURCEADDRESS.hAllocation` or
/// `DXGK_ALLOCATIONLIST.hDeviceSpecificAllocation`) -> presenter
/// planner slot index + planner allocation id
/// (`ScanoutBacking.alloc_id` / `ScanoutAlloc.id`). The numeric spaces
/// are unrelated; decode consults this map and never casts a DXGK
/// handle into a planner id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AllocationIdentityBinding {
    pub dxgk_handle: u64,
    pub slot: usize,
    pub alloc_id: u64,
}

/// Fixed-capacity per-adapter allocation-identity map. Registration
/// inserts the binding; unregister removes it; decode resolves only
/// through this map (a raw DXGK handle equal in value to a planner
/// `alloc_id` still denies `AllocationNotMapped` without a binding).
/// Pure safe code; bounded by `MAX_BUFFERS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AllocationIdentityMap {
    entries: [Option<AllocationIdentityBinding>; MAX_BUFFERS],
}

impl AllocationIdentityMap {
    pub const fn empty() -> Self {
        Self {
            entries: [None; MAX_BUFFERS],
        }
    }

    /// Insert a DXGK-handle -> (slot, planner alloc id) binding. Zero
    /// identities and out-of-range slots refuse `BadAllocationIdentity`;
    /// reusing an existing slot/handle/planner id refuses
    /// `AliasedBuffer` (one handle, one slot, one planner id).
    pub fn bind(
        &mut self,
        dxgk_handle: u64,
        slot: usize,
        alloc_id: u64,
    ) -> Result<(), FlipChainError> {
        if dxgk_handle == 0 || alloc_id == 0 || slot >= MAX_BUFFERS {
            return Err(FlipChainError::BadAllocationIdentity);
        }
        let mut i = 0usize;
        while i < MAX_BUFFERS {
            if let Some(entry) = self.entries.get(i).and_then(|slot_entry| *slot_entry) {
                if entry.slot == slot
                    || entry.dxgk_handle == dxgk_handle
                    || entry.alloc_id == alloc_id
                {
                    return Err(FlipChainError::AliasedBuffer);
                }
            }
            i += 1;
        }
        let mut i = 0usize;
        while i < MAX_BUFFERS {
            if let Some(free) = self.entries.get_mut(i) {
                if free.is_none() {
                    *free = Some(AllocationIdentityBinding {
                        dxgk_handle,
                        slot,
                        alloc_id,
                    });
                    return Ok(());
                }
            }
            i += 1;
        }
        Err(FlipChainError::BufferInUse)
    }

    /// Resolve a DXGK allocation handle binding. Zero/unknown handles
    /// fail closed with the distinct `AllocationNotMapped` deny.
    pub fn resolve(&self, dxgk_handle: u64) -> Result<AllocationIdentityBinding, FlipChainError> {
        if dxgk_handle == 0 {
            return Err(FlipChainError::AllocationNotMapped);
        }
        let mut i = 0usize;
        while i < MAX_BUFFERS {
            if let Some(entry) = self.entries.get(i).and_then(|slot_entry| *slot_entry) {
                if entry.dxgk_handle == dxgk_handle {
                    return Ok(entry);
                }
            }
            i += 1;
        }
        Err(FlipChainError::AllocationNotMapped)
    }

    /// Remove the binding owned by `slot` (registration rollback /
    /// teardown). Returns the removed binding, if any.
    pub fn unbind_slot(&mut self, slot: usize) -> Option<AllocationIdentityBinding> {
        let mut i = 0usize;
        while i < MAX_BUFFERS {
            if let Some(entry_slot) = self.entries.get_mut(i) {
                if let Some(entry) = *entry_slot {
                    if entry.slot == slot {
                        *entry_slot = None;
                        return Some(entry);
                    }
                }
            }
            i += 1;
        }
        None
    }

    /// S3 identity decode (handle+address form): consume ONLY the
    /// explicit DXGK-handle binding, then require the bound slot's
    /// resident backing to carry the bound planner `alloc_id` and the
    /// presented `gpu_va`. Map miss = `AllocationNotMapped`; mapped but
    /// missing/non-resident/VA-mismatched/backing-mismatched =
    /// `BufferNotRegistered`.
    pub fn decode_source(
        &self,
        chain: &FlipChain,
        dxgk_handle: u64,
        gpu_va: u64,
    ) -> Result<(usize, ScanoutBacking), FlipChainError> {
        let binding = self.resolve(dxgk_handle)?;
        if gpu_va == 0 {
            return Err(FlipChainError::BufferNotRegistered);
        }
        let slot = chain
            .slot(binding.slot)
            .ok_or(FlipChainError::BufferNotRegistered)?;
        if !slot.resident {
            return Err(FlipChainError::BufferNotRegistered);
        }
        let backing = slot.backing.ok_or(FlipChainError::BufferNotRegistered)?;
        if backing.alloc_id != binding.alloc_id || backing.gpu_va != gpu_va {
            return Err(FlipChainError::BufferNotRegistered);
        }
        Ok((binding.slot, backing))
    }

    /// S3 identity decode (handle-only form, Present seat): resolve the
    /// DXGK handle binding and read the VA/pitch back from the bound
    /// resident registration — caller values are never echoed.
    pub fn decode_source_handle(
        &self,
        chain: &FlipChain,
        dxgk_handle: u64,
    ) -> Result<(usize, ScanoutBacking), FlipChainError> {
        let binding = self.resolve(dxgk_handle)?;
        let slot = chain
            .slot(binding.slot)
            .ok_or(FlipChainError::BufferNotRegistered)?;
        if !slot.resident {
            return Err(FlipChainError::BufferNotRegistered);
        }
        let backing = slot.backing.ok_or(FlipChainError::BufferNotRegistered)?;
        if backing.alloc_id != binding.alloc_id {
            return Err(FlipChainError::BufferNotRegistered);
        }
        Ok((binding.slot, backing))
    }
}

/// Register a buffer together with its DXGK allocation-handle identity
/// binding. Bind failure rolls the chain registration back (fail
/// closed); the map is populated at the same registration point that
/// stores `backing.alloc_id`, so the two domains are always linked.
pub fn register_buffer_with_identity(
    chain: &mut FlipChain,
    identities: &mut AllocationIdentityMap,
    idx: usize,
    backing: ScanoutBacking,
    dxgk_handle: u64,
) -> Result<(), FlipChainError> {
    chain.register_buffer(idx, backing)?;
    if let Err(err) = identities.bind(dxgk_handle, idx, backing.alloc_id) {
        let _ = chain.unregister_buffer(idx);
        return Err(err);
    }
    Ok(())
}

/// Unregister a buffer and drop its DXGK handle binding. A refused
/// unregister (`BufferInUse`/`BadBuffer`) leaves the binding intact
/// with the still-live registration.
pub fn unregister_buffer_with_identity(
    chain: &mut FlipChain,
    identities: &mut AllocationIdentityMap,
    idx: usize,
) -> Result<(), FlipChainError> {
    chain.unregister_buffer(idx)?;
    identities.unbind_slot(idx);
    Ok(())
}

/// The flip chain for one VidPn source/head.
#[derive(Clone, Copy, Debug)]
pub struct FlipChain {
    head: u8,
    num_buffers: usize,
    timing: FlipTiming,
    slots: [FlipChainBufferSlot; MAX_BUFFERS],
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
    last_ts_ns: Option<u64>,
    mode_change_pending: bool,
    state: FlipChainState,
    counters: FlipCounters,
}

impl FlipChain {
    /// Create a chain for `head` with `num_buffers` in 2..=4 and a
    /// valid timing. The chain owns NO `VblankNotifyChain` (M2: the
    /// kernel `vblank_chain` is the sole owner); proven events arrive
    /// pre-accepted from that owner.
    #[inline(never)]
    pub fn new(head: u8, num_buffers: usize, timing: FlipTiming) -> Result<Self, FlipChainError> {
        if !(2..=MAX_BUFFERS).contains(&num_buffers) {
            return Err(FlipChainError::BadBufferCount);
        }
        if !timing.valid() {
            return Err(FlipChainError::BadTiming);
        }
        Ok(Self {
            head,
            num_buffers,
            timing,
            slots: [FlipChainBufferSlot::empty(); MAX_BUFFERS],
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
            last_ts_ns: None,
            mode_change_pending: false,
            state: FlipChainState::Active,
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
    pub const fn last_emitted_token(&self) -> u64 {
        self.last_emitted_token
    }

    /// The single token/present-id allocator state (M5): the next
    /// id `submit` will issue. Pi-K2/KMD take ids from here (via a
    /// staged submit) instead of allocating parallel counters.
    pub const fn next_token_id(&self) -> u64 {
        self.next_token
    }

    /// Address the next latch must prove: the head queued flip's
    /// address, else the currently programmed address (0 if none).
    /// Whether the head record is a queued flip (the address the next
    /// retrace must prove, A2). `false` when the head is pending-terminal
    /// or nothing is queued.
    pub fn head_queued(&self) -> bool {
        matches!(self.queue_get(0), Some(r) if r.state == FlipChainTokenState::Queued)
    }

    pub fn next_latch_address(&self) -> u64 {
        match self.queue_get(0) {
            Some(r) if r.state == FlipChainTokenState::Queued => r.address,
            _ => self.programmed_address,
        }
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

    /// Current raster timing (construction timing, replaced by each
    /// successful `flush_for_mode_change`). Scanline estimation only;
    /// completion proof never depends on this value.
    pub const fn timing(&self) -> FlipTiming {
        self.timing
    }

    pub fn slot(&self, idx: usize) -> Option<FlipChainBufferSlot> {
        if idx >= self.num_buffers {
            return None;
        }
        self.slots.get(idx).copied()
    }

    fn slot_mut(&mut self, idx: usize) -> Result<&mut FlipChainBufferSlot, FlipChainError> {
        if idx >= self.num_buffers {
            return Err(FlipChainError::BadBuffer);
        }
        match self.slots.get_mut(idx) {
            Some(s) => Ok(s),
            None => Err(FlipChainError::BadBuffer),
        }
    }

    /// Register a buffer's backing store (validated against the ISO
    /// layout contract) into a free slot. S2 alias rule: a registration
    /// must own a unique `gpu_va` and `alloc_id`, and its physical range
    /// must not overlap another slot's — otherwise core address
    /// resolution could disagree with the kernel's first-match
    /// `registered_buffer_at`. A slot that still holds a backing is
    /// refused (`BufferInUse`): unregister first so the certificate/
    /// proof-clear path runs and residency is never inherited by a
    /// replacement backing.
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
        let mut other = 0;
        while other < self.num_buffers {
            if other != idx {
                if let Some(existing) = self.slots.get(other).and_then(|s| s.backing) {
                    let pa_end = backing
                        .pa
                        .checked_add(backing.size_bytes)
                        .ok_or(FlipChainError::AliasedBuffer)?;
                    let existing_end = existing
                        .pa
                        .checked_add(existing.size_bytes)
                        .ok_or(FlipChainError::AliasedBuffer)?;
                    if existing.gpu_va == backing.gpu_va
                        || existing.alloc_id == backing.alloc_id
                        || (backing.pa < existing_end && existing.pa < pa_end)
                    {
                        return Err(FlipChainError::AliasedBuffer);
                    }
                }
            }
            other += 1;
        }
        let slot = self.slot_mut(idx)?;
        if slot.in_flight_token.is_some() || slot.backing.is_some() || slot.on_screen {
            return Err(FlipChainError::BufferInUse);
        }
        slot.backing = Some(backing);
        slot.resident = false;
        Ok(())
    }

    /// S3 planner-domain exact identity decode: resolve a PLANNER
    /// `alloc_id` (never a raw DXGK allocation handle — use
    /// `AllocationIdentityMap::decode_source` for the DXGK domain) to
    /// the registered buffer index. Exact match only — a RESIDENT slot
    /// whose backing `alloc_id` AND `gpu_va` both equal the presented
    /// identity. Cross-matches (id of one slot, VA of another),
    /// unknown or zero identity, and non-resident registrations
    /// all refuse as `BufferNotRegistered`; never substitute
    /// the latest tracked address (A2). Pure read.
    pub fn decode_allocation(&self, alloc_id: u64, gpu_va: u64) -> Result<usize, FlipChainError> {
        if alloc_id == 0 || gpu_va == 0 {
            return Err(FlipChainError::BufferNotRegistered);
        }
        let mut idx = 0;
        while idx < self.num_buffers {
            if let Some(slot) = self.slots.get(idx) {
                if slot.resident {
                    if let Some(backing) = slot.backing {
                        if backing.alloc_id == alloc_id && backing.gpu_va == gpu_va {
                            return Ok(idx);
                        }
                    }
                }
            }
            idx += 1;
        }
        Err(FlipChainError::BufferNotRegistered)
    }

    /// Planner-domain handle-only form: resolve by PLANNER `alloc_id`
    /// alone (never a raw DXGK allocation handle — use
    /// `AllocationIdentityMap::decode_source_handle` for that domain);
    /// the VA/pitch are then read back from the registration, never
    /// echoed by the caller. Zero/unknown/non-resident refuse.
    pub fn decode_allocation_handle(&self, alloc_id: u64) -> Result<usize, FlipChainError> {
        if alloc_id == 0 {
            return Err(FlipChainError::BufferNotRegistered);
        }
        let mut idx = 0;
        while idx < self.num_buffers {
            if let Some(slot) = self.slots.get(idx) {
                if slot.resident {
                    if let Some(backing) = slot.backing {
                        if backing.alloc_id == alloc_id {
                            return Ok(idx);
                        }
                    }
                }
            }
            idx += 1;
        }
        Err(FlipChainError::BufferNotRegistered)
    }

    /// Remove a buffer registration (S2 teardown step, after the
    /// buffer is drained/non-resident). Refuses while a flip is in
    /// flight or the buffer is on screen — drains/flush settle
    /// tokens first. Frees the slot for a fresh registration.
    pub fn unregister_buffer(&mut self, idx: usize) -> Result<(), FlipChainError> {
        let slot = self.slot_mut(idx)?;
        if slot.in_flight_token.is_some() || slot.on_screen {
            return Err(FlipChainError::BufferInUse);
        }
        slot.backing = None;
        slot.resident = false;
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

    /// F-A4: invalidate residency on every registered slot (the TDR
    /// seat calls this on reset so a stale pre-TDR residency flag can
    /// never authorize a post-TDR submit). Registrations/backings and
    /// the on-screen/in-flight mirrors are preserved; the caller
    /// re-drives residency per buffer via `note_buffer_resident`
    /// before submissions resume. Idempotent.
    pub fn invalidate_all_residency(&mut self) {
        let mut i = 0;
        while i < MAX_BUFFERS {
            if let Some(s) = self.slots.get_mut(i) {
                s.resident = false;
            }
            i += 1;
        }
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

    /// Stage one flip on the CP-3 ack-gated path (CP-1). The token
    /// starts `Unprogrammed` (fail-closed) and reports whether it
    /// became the queue head; `became_head` is true only when the
    /// queue was empty at the successful submit. The S3 seat programs
    /// that head and calls `note_program_accepted`.
    pub fn submit_with_head(&mut self, req: FlipSubmit) -> Result<SubmitResult, FlipChainError> {
        self.stage_flip(req, ProgramState::Unprogrammed, false)
    }

    /// Stage one flip on the legacy path (pre-CP, bit-identical): the
    /// token is staged `Accepted` and needs no ack, so the live kernel
    /// `note_flip` keeps completing exactly as on main until the KMD
    /// adoption switches to `submit_with_head`. Returns the token.
    pub fn submit(&mut self, req: FlipSubmit) -> Result<u64, FlipChainError> {
        Ok(self.stage_flip(req, ProgramState::Accepted, true)?.token)
    }

    fn stage_flip(
        &mut self,
        req: FlipSubmit,
        program: ProgramState,
        legacy: bool,
    ) -> Result<SubmitResult, FlipChainError> {
        if self.state != FlipChainState::Active {
            return Err(FlipChainError::Stopped);
        }
        if self.mode_change_pending {
            return Err(FlipChainError::ModeChangePending);
        }
        if req.sync == SyncMode::Immediate {
            return Err(FlipChainError::ImmediateNotAdvertised);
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
        if req.format != backing.format {
            return Err(FlipChainError::FormatMismatch);
        }
        if self.queue_len >= MAX_PENDING_TOKENS {
            return Err(FlipChainError::BufferInUse);
        }
        let became_head = self.queue_len == 0;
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
            state: FlipChainTokenState::Queued,
            program,
            legacy,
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
        Ok(SubmitResult { token, became_head })
    }

    /// CP-3 ack: the kernel successfully pushed the program for the
    /// current queued head. Only `Unprogrammed`/`PendingAck` can be
    /// accepted; a double ack, a non-head token, or a terminal token
    /// refuses `WrongState`. This is the only transition that permits
    /// a later `Complete{Flipped}`.
    pub fn note_program_accepted(&mut self, token: u64) -> Result<(), FlipChainError> {
        if self.state != FlipChainState::Active {
            return Err(FlipChainError::WrongState);
        }
        let head = match self.queue_get(0) {
            Some(rec) if rec.token == token => rec,
            _ => return Err(FlipChainError::WrongState),
        };
        if head.state != FlipChainTokenState::Queued {
            return Err(FlipChainError::WrongState);
        }
        match head.program {
            ProgramState::Unprogrammed | ProgramState::PendingAck => {
                match self.queue.get_mut(0) {
                    Some(Some(rec)) => rec.program = ProgramState::Accepted,
                    _ => return Err(FlipChainError::WrongState),
                }
                Ok(())
            }
            ProgramState::Accepted => Err(FlipChainError::WrongState),
        }
    }

    /// CP-3 refusal: the kernel could not push the program for the
    /// current queued head. Legal ONLY in the program-pending window
    /// (`Unprogrammed`/`PendingAck`). From `Accepted` (or a terminal
    /// token) it returns `WrongState`, increments
    /// `program_state_invalid`, and changes nothing: the token stays
    /// accepted/queued, its next proven vblank may complete `Flipped`
    /// exactly once, and a post-Accepted failure takes the proof-shed/
    /// TDR path (accepted-at-drain retires `FailedHonest`). A legal
    /// refusal retires the token NOW as `Cancelled` (never `Flipped`)
    /// with no NotifyVsync, then settles following terminal heads and
    /// asks the kernel to program the next queued head via
    /// `ProgramFlip`. Deterministic: no future vblank is required.
    #[inline(never)]
    pub fn note_program_refused(
        &mut self,
        token: u64,
        ts_ns: u64,
    ) -> Result<FlipChainBatch, FlipChainError> {
        let mut batch = FlipChainBatch::empty();
        self.note_program_refused_into(token, ts_ns, &mut batch)?;
        Ok(batch)
    }

    /// `note_program_refused` writing into caller-provided batch
    /// storage (the KMD passes a pool-resident scratch batch so no
    /// 776 B batch value ever materializes on a kernel stack). `out`
    /// is reset on entry to the emission phase; validation errors
    /// leave it untouched. Semantics are identical to the wrapper.
    #[inline(never)]
    pub fn note_program_refused_into(
        &mut self,
        token: u64,
        ts_ns: u64,
        out: &mut FlipChainBatch,
    ) -> Result<(), FlipChainError> {
        if self.state != FlipChainState::Active {
            return Err(FlipChainError::WrongState);
        }
        if ts_ns == 0 {
            self.counters.invalid_events = self.counters.invalid_events.saturating_add(1);
            return Err(FlipChainError::InvalidTimestamp);
        }
        let head = match self.queue_get(0) {
            Some(rec) if rec.token == token => rec,
            _ => return Err(FlipChainError::WrongState),
        };
        if head.state != FlipChainTokenState::Queued
            || !matches!(
                head.program,
                ProgramState::Unprogrammed | ProgramState::PendingAck
            )
        {
            // A late refusal after acceptance is counted but changes
            // nothing; a terminal/cancelled token is a plain no-op.
            if head.state == FlipChainTokenState::Queued && head.program == ProgramState::Accepted {
                self.counters.program_state_invalid =
                    self.counters.program_state_invalid.saturating_add(1);
            }
            return Err(FlipChainError::WrongState);
        }
        self.queue_remove_at(0);
        if let Ok(slot) = self.slot_mut(head.buffer) {
            slot.in_flight_token = None;
        }
        self.last_emitted_token = head.token;
        self.counters.cancelled = self.counters.cancelled.saturating_add(1);
        self.counters.program_refused = self.counters.program_refused.saturating_add(1);
        *out = FlipChainBatch::empty();
        out.push(FlipChainOutcome::Complete(FlipChainCompletion {
            token: head.token,
            buffer: head.buffer,
            kind: CompletionKind::Cancelled,
            ts_ns,
            address: head.address,
        }))?;
        self.settle_after_head(ts_ns, out)?;
        Ok(())
    }

    /// F-A8 seat guard predicate: `token` is the queue head, still
    /// `Queued`, and its program state is `Unprogrammed` or
    /// `PendingAck` -- the only states a ProgramFlip may encode/push
    /// for. `Accepted` heads, non-heads, terminal/cancelled and
    /// unknown tokens are all refuse-before-encode at the seat.
    pub fn is_programmable_head(&self, token: u64) -> bool {
        match self.queue_get(0) {
            Some(head) => {
                head.token == token
                    && head.state == FlipChainTokenState::Queued
                    && matches!(
                        head.program,
                        ProgramState::Unprogrammed | ProgramState::PendingAck
                    )
            }
            None => false,
        }
    }

    /// Per-token program state (`None` once retired or never issued).
    pub fn program_state(&self, token: u64) -> Option<ProgramState> {
        let pos = self.find_token_pos(token)?;
        self.queue_get(pos).map(|rec| rec.program)
    }

    /// After a head retires outside the vblank loop: emit terminal
    /// heads in FIFO order and ask the kernel to program the next
    /// queued head (if any). `ProgramFlip` is emitted at most once per
    /// head transition (only an `Unprogrammed` next head).
    fn settle_after_head(
        &mut self,
        ts_ns: u64,
        out: &mut FlipChainBatch,
    ) -> Result<(), FlipChainError> {
        while let Some(rec) = self.queue_get(0) {
            match rec.state {
                FlipChainTokenState::CancelledPending | FlipChainTokenState::SupersededPending => {
                    self.emit_terminal_head(out, ts_ns)?;
                }
                FlipChainTokenState::Queued => {
                    if !rec.legacy && rec.program == ProgramState::Unprogrammed {
                        if let Some(Some(slot)) = self.queue.get_mut(0) {
                            slot.program = ProgramState::PendingAck;
                        }
                        out.push(FlipChainOutcome::ProgramFlip {
                            token: rec.token,
                            buffer: rec.buffer,
                            address: rec.address,
                            segment: rec.segment,
                            pitch_bytes: rec.pitch_bytes,
                            format: rec.format,
                        })?;
                    }
                    break;
                }
            }
        }
        Ok(())
    }

    /// Stage a cancellation: the token's completion (kind `Cancelled`)
    /// is emitted at the next hardware event, in token order.
    pub fn cancel(&mut self, token: u64) -> Result<(), FlipChainError> {
        self.mark_pending(token, FlipChainTokenState::CancelledPending)
    }

    /// Stage a supersede: same emission discipline, kind `Superseded`.
    pub fn supersede(&mut self, token: u64) -> Result<(), FlipChainError> {
        self.mark_pending(token, FlipChainTokenState::SupersededPending)
    }

    fn mark_pending(
        &mut self,
        token: u64,
        state: FlipChainTokenState,
    ) -> Result<(), FlipChainError> {
        if token == 0 {
            return Err(FlipChainError::BadToken);
        }
        let pos = match self.find_token_pos(token) {
            Some(p) => p,
            None => return Err(FlipChainError::BadToken),
        };
        match self.queue.get_mut(pos) {
            Some(Some(r)) => {
                if r.state != FlipChainTokenState::Queued {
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
    #[inline(never)]
    fn emit_terminal_head(
        &mut self,
        batch: &mut FlipChainBatch,
        ts_ns: u64,
    ) -> Result<(), FlipChainError> {
        let rec = match self.queue_get(0) {
            Some(r) => r,
            None => return Ok(()),
        };
        let kind = match rec.state {
            FlipChainTokenState::CancelledPending => CompletionKind::Cancelled,
            // Queued-at-drain flips close as FailedHonest (A8) only
            // when the program was accepted; an unaccepted program was
            // never a flip, so it retires Cancelled (CP-3 drain rule).
            FlipChainTokenState::Queued => {
                if rec.program == ProgramState::Accepted {
                    CompletionKind::FailedHonest
                } else {
                    CompletionKind::Cancelled
                }
            }
            FlipChainTokenState::SupersededPending => CompletionKind::Superseded,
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
            CompletionKind::FailedHonest => {
                self.counters.failed_honest = self.counters.failed_honest.saturating_add(1);
            }
            CompletionKind::Flipped => {}
        }
        batch.push(FlipChainOutcome::Complete(FlipChainCompletion {
            token: rec.token,
            buffer: rec.buffer,
            kind,
            ts_ns,
            address: rec.address,
        }))
    }

    /// Token lifecycle state for a still-staged token (`None` once
    /// emitted or never issued).
    pub fn token_state(&self, token: u64) -> Option<FlipChainTokenState> {
        let pos = self.find_token_pos(token)?;
        self.queue_get(pos).map(|r| r.state)
    }

    /// The one completion-producing entry point for successful flips.
    /// Advances the consumed vblank chain, drains terminal-pending
    /// heads in FIFO order, and latches at most one queued flip (only
    /// at a vsync boundary unless the flip is `Immediate`).
    /// Consume one ACCEPTED proven event (M1: the kernel
    /// `vblank_chain` built this value only after
    /// `hardware_vblank_proven` accepted the retrace). Rejects with
    /// `NotHardwareVblank` (no state change) when the proven address
    /// does not match the queued head flip at a vsync boundary — an
    /// event the proven path could not have produced for this chain.
    /// Terminal-pending heads emit without a latch claim. At most one
    /// flip latches per event; `Immediate` cannot exist (denied at
    /// submit, M7), so latching requires `vsync_boundary`.
    #[inline(never)]
    pub fn on_hardware_vblank(
        &mut self,
        ev: HardwareVblank,
    ) -> Result<FlipChainBatch, FlipChainError> {
        let mut batch = FlipChainBatch::empty();
        self.on_hardware_vblank_into(ev, &mut batch)?;
        Ok(batch)
    }

    /// `on_hardware_vblank` writing into caller-provided batch storage
    /// (the KMD passes a pool-resident scratch batch so no 776 B batch
    /// value ever materializes on a kernel stack). `out` is reset to
    /// empty on entry to the emission phase; error exits before that
    /// point leave it untouched except the duplicate-event empty case.
    #[inline(never)]
    pub fn on_hardware_vblank_into(
        &mut self,
        ev: HardwareVblank,
        out: &mut FlipChainBatch,
    ) -> Result<(), FlipChainError> {
        if self.state != FlipChainState::Active {
            return Err(FlipChainError::Stopped);
        }
        if ev.ts_ns == 0 {
            self.counters.invalid_events = self.counters.invalid_events.saturating_add(1);
            return Err(FlipChainError::InvalidTimestamp);
        }
        if let Some(last) = self.last_ts_ns {
            if ev.ts_ns < last {
                self.counters.invalid_events = self.counters.invalid_events.saturating_add(1);
                return Err(FlipChainError::NonMonotonicTimestamp);
            }
            if ev.ts_ns == last {
                // A3: a second event at the same timestamp is a duplicate of
                // a vblank already consumed. Shed it: no latch, no state
                // change, counted.
                self.counters.duplicate_events = self.counters.duplicate_events.saturating_add(1);
                *out = FlipChainBatch::empty();
                return Ok(());
            }
        }
        // Proven-address gate for a latchable head: the accepted
        // event must name the head flip's address.
        if ev.vsync_boundary {
            if let Some(head) = self.queue_get(0) {
                if head.state == FlipChainTokenState::Queued && ev.proven_address != head.address {
                    self.counters.invalid_events = self.counters.invalid_events.saturating_add(1);
                    return Err(FlipChainError::NotHardwareVblank);
                }
            }
        }
        self.last_ts_ns = Some(ev.ts_ns);
        self.counters.hw_events = self.counters.hw_events.saturating_add(1);

        *out = FlipChainBatch::empty();
        out.push(FlipChainOutcome::NotifyVsync { ts_ns: ev.ts_ns })?;
        let mut latched = false;
        let mut head_retired = false;
        while let Some(rec) = self.queue_get(0) {
            match rec.state {
                FlipChainTokenState::CancelledPending | FlipChainTokenState::SupersededPending => {
                    self.emit_terminal_head(out, ev.ts_ns)?;
                    head_retired = true;
                }
                FlipChainTokenState::Queued => {
                    if latched || !ev.vsync_boundary {
                        break;
                    }
                    // CP-3 fail-closed: an unaccepted program cannot
                    // complete. Shed the proof (NotifyVsync stays), keep
                    // the token queued; a later proof may retry.
                    if rec.program != ProgramState::Accepted {
                        self.counters.unacked_program_shed =
                            self.counters.unacked_program_shed.saturating_add(1);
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
                    // Legacy submit() keeps the pre-CP batch shape:
                    // ProgramFlip for the completing token, then the
                    // completion. The CP path never programs the
                    // completing token (CP-2).
                    if rec.legacy {
                        out.push(FlipChainOutcome::ProgramFlip {
                            token: rec.token,
                            buffer: rec.buffer,
                            address: rec.address,
                            segment: rec.segment,
                            pitch_bytes: rec.pitch_bytes,
                            format: rec.format,
                        })?;
                    }
                    out.push(FlipChainOutcome::Complete(FlipChainCompletion {
                        token: rec.token,
                        buffer: rec.buffer,
                        kind: CompletionKind::Flipped,
                        ts_ns: ev.ts_ns,
                        address: rec.address,
                    }))?;
                    latched = true;
                    head_retired = true;
                }
            }
        }
        if head_retired {
            self.settle_after_head(ev.ts_ns, out)?;
        }
        Ok(())
    }

    /// TDR/stop drain: every staged token completes exactly once as a
    /// cancellation-kind completion stamped with the drain event `ts`
    /// (never `Flipped`). Idempotent on an empty queue.
    #[inline(never)]
    pub fn drain(
        &mut self,
        ts_ns: u64,
        reason: DrainReason,
    ) -> Result<FlipChainBatch, FlipChainError> {
        let mut batch = FlipChainBatch::empty();
        self.drain_into(ts_ns, reason, &mut batch)?;
        Ok(batch)
    }

    /// `drain` writing into caller-provided batch storage (see
    /// `on_hardware_vblank_into`); `out` is reset on entry to emission.
    #[inline(never)]
    pub fn drain_into(
        &mut self,
        ts_ns: u64,
        reason: DrainReason,
        out: &mut FlipChainBatch,
    ) -> Result<(), FlipChainError> {
        // Stop is terminal (hardening ruling): once stopped, every
        // further drain refuses with no counters moved and no
        // outputs. Only a fresh `FlipChain::new` re-arms (the KMD
        // builds a fresh chain on device re-enable). TDR drains stay
        // idempotent and restartable via `restart_after_tdr`.
        if self.state == FlipChainState::Stopped {
            return Err(FlipChainError::WrongState);
        }
        if let Some(last) = self.last_ts_ns {
            if ts_ns < last {
                self.counters.invalid_events = self.counters.invalid_events.saturating_add(1);
                return Err(FlipChainError::NonMonotonicTimestamp);
            }
        }
        *out = FlipChainBatch::empty();
        while self.queue_len > 0 {
            self.emit_terminal_head(out, ts_ns)?;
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
        self.last_ts_ns = Some(ts_ns);
        self.state = match reason {
            DrainReason::TdrReset => FlipChainState::DrainedByTdr,
            DrainReason::Stop => FlipChainState::Stopped,
        };
        Ok(())
    }

    /// Restart after a TDR drain: fresh Active chain (token counter,
    /// fence, and counters continue monotonically; buffers keep their
    /// registrations and residency flags re-driven by the caller).
    pub fn restart_after_tdr(&mut self) -> Result<(), FlipChainError> {
        if self.state != FlipChainState::DrainedByTdr {
            return Err(FlipChainError::WrongState);
        }
        self.state = FlipChainState::Active;
        self.mode_change_pending = false;
        Ok(())
    }

    /// Mode-change flush: staged flips become superseded (emitted at
    /// the next hardware event), the head blanks, and submissions are
    /// refused until `confirm_mode_change`.
    /// Mode-change flush (A7): deterministic completion at flush
    /// time — every staged token retires NOW as `Superseded`
    /// (caller-cancelled keep `Cancelled`), stamped `ts_ns`; no
    /// dependence on a future vblank that may never arrive. The
    /// head blanks and submits stay refused until confirm.
    pub fn flush_for_mode_change(
        &mut self,
        timing: FlipTiming,
        ts_ns: u64,
    ) -> Result<FlipChainBatch, FlipChainError> {
        let mut batch = FlipChainBatch::empty();
        self.flush_for_mode_change_into(timing, ts_ns, &mut batch)?;
        Ok(batch)
    }

    /// `flush_for_mode_change` writing into caller-provided batch
    /// storage (PE stack bound: kernel seats must not return the
    /// 776 B batch by value). `out` is reset on entry to emission.
    #[inline(never)]
    pub fn flush_for_mode_change_into(
        &mut self,
        timing: FlipTiming,
        ts_ns: u64,
        out: &mut FlipChainBatch,
    ) -> Result<(), FlipChainError> {
        if self.state != FlipChainState::Active {
            return Err(FlipChainError::Stopped);
        }
        if !timing.valid() {
            return Err(FlipChainError::BadTiming);
        }
        if ts_ns == 0 {
            // A9: 0 is invalid evidence at every layer.
            self.counters.invalid_events = self.counters.invalid_events.saturating_add(1);
            return Err(FlipChainError::InvalidTimestamp);
        }
        if let Some(last) = self.last_ts_ns {
            if ts_ns < last {
                self.counters.invalid_events = self.counters.invalid_events.saturating_add(1);
                return Err(FlipChainError::NonMonotonicTimestamp);
            }
        }
        self.timing = timing;
        let mut i = 0;
        while i < self.queue_len {
            if let Some(Some(r)) = self.queue.get_mut(i) {
                if r.state == FlipChainTokenState::Queued {
                    r.state = FlipChainTokenState::SupersededPending;
                }
            }
            i += 1;
        }
        *out = FlipChainBatch::empty();
        while self.queue_len > 0 {
            self.emit_terminal_head(out, ts_ns)?;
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
        self.last_ts_ns = Some(ts_ns);
        self.mode_change_pending = true;
        Ok(())
    }

    pub fn confirm_mode_change(&mut self) -> Result<(), FlipChainError> {
        if self.state != FlipChainState::Active {
            return Err(FlipChainError::Stopped);
        }
        self.mode_change_pending = false;
        Ok(())
    }

    /// Raster estimate at `now_ts_ns` from the last hardware event:
    /// `(line, in_vblank)`, wrapping modulo `vtotal` until the next
    /// hardware event re-anchors. `None` before the first event or on
    /// a backwards timestamp. Authoritative counters stay in the
    /// consumed vblank chain (`vblank_count`).
    pub fn estimated_scanline_ns(&self, now_ts_ns: u64) -> Option<(u32, bool)> {
        let last = self.last_ts_ns?;
        let period = self.timing.frame_period_ns();
        if period == 0 || self.timing.vtotal == 0 {
            return None;
        }
        let elapsed = now_ts_ns.checked_sub(last)?;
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
                    Some(r) if r.state == FlipChainTokenState::Queued => {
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
