//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` flip-model present-queue
//! semantics model (P3 of the pacing plan).
//!
//! Public contract modeled `[D]` (Microsoft Learn, read 2026-12-16;
//! no proprietary NVIDIA code/headers/SDK/NVAPI/binaries):
//! - `IDXGISwapChain::Present` / `IDXGISwapChain1::Present1` flip
//!   presentation model (`DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL`):
//!   - sync interval **0** — "Cancel the remaining time on the
//!     previously presented frame and discard this frame if a newer
//!     frame is queued."
//!   - sync intervals **1 through 4** — "Synchronize presentation for
//!     at least n vertical blanks."
//!   - documented queue example (oldest A to newest E):
//!     `A:3, B:0, C:0, D:1, E:0` -> A is shown for only 1 vertical
//!     blank (terminated early by B's sync interval 0), B and C are
//!     discarded, D is shown for 1 vblank, E until a new presentation.
//! - `DXGI_PRESENT_RESTART` (`0x4`): flip-model/full-screen present
//!   that discards outstanding queued presents.
//! - `DXGI_PRESENT_DO_NOT_WAIT` (`0x8`): if the calling thread is
//!   blocked, `Present1` fails with `DXGI_ERROR_WAS_STILL_DRAWING`
//!   instead of sleeping until the dependency resolves.
//! - `DXGI_PRESENT_DO_NOT_SEQUENCE` (`0x2`): re-presents the current
//!   buffer instead of rotating the chain; on the first present (no
//!   current buffer) the runtime ignores the present and does not call
//!   the driver.
//!
//! Scope honesty: dxgkrnl/DXGI owns most of this queueing above the
//! KMD. This module is the pure KMD-visible decision shadow: it decides
//! what a queued-token window should do when a new present arrives,
//! not a reimplementation of the user-mode runtime queue. Discarding a
//! token already accepted/programmed by the CP-3 flip chain is OPEN-Q2
//! in the pacing plan (needs the Stage-B seat ruling) — this model
//! changes no chain behavior and is unwired.
//!
//! Queue-window invariant: [`decide_present`] expects the canonical
//! pending window that results from applying earlier decisions (at most
//! the newest token may carry sync interval 0; an older interval-0
//! token was already discarded when a newer frame arrived). A
//! non-canonical window is refused fail-closed. [`resolve_flip_queue`]
//! accepts any raw queued window (including the documented A..E
//! example) and collapses it to the effective display schedule.
//!
//! Evidence `[A]` static contract; `[V]` host unit + fuzz tests only.

/// `DXGI_PRESENT_DO_NOT_SEQUENCE` (`dxgi.h` / public Learn
/// "DXGI_PRESENT": `0x00000002UL`).
pub const DXGI_PRESENT_DO_NOT_SEQUENCE: u32 = 0x0000_0002;

/// `DXGI_PRESENT_RESTART` (`DXGI_PRESENT`: `0x00000004UL`).
pub const DXGI_PRESENT_RESTART: u32 = 0x0000_0004;

/// `DXGI_PRESENT_DO_NOT_WAIT` (`DXGI_PRESENT`: `0x00000008UL`).
pub const DXGI_PRESENT_DO_NOT_WAIT: u32 = 0x0000_0008;

/// Highest documented flip-model sync interval ("1 through 4").
pub const MAX_FLIP_SYNC_INTERVAL: u32 = 4;

/// Bound on the modeled queued-token window (small fixed array, no
/// heap). The KMD's own pending depth (`present_model::MAX_PENDING_FLIPS`
/// = 3) is supplied per call through [`PresentQueueContext`], keeping
/// the queue-depth interplay OPEN rather than baking a depth here.
pub const MAX_QUEUED_TOKENS: usize = 8;

/// One present submission in the queued-token window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresentToken {
    /// Caller-assigned monotonic present identity.
    pub token: u32,
    /// Raw DXGI sync interval; validated against `0..=4` at decision /
    /// resolution time.
    pub sync_interval: u32,
    /// `DXGI_PRESENT_*` flags; only the modeled bits are interpreted.
    pub flags: u32,
}

impl PresentToken {
    /// Construct a present submission token.
    pub const fn new(token: u32, sync_interval: u32, flags: u32) -> Self {
        Self {
            token,
            sync_interval,
            flags,
        }
    }
}

const EMPTY_TOKEN: PresentToken = PresentToken {
    token: 0,
    sync_interval: 1,
    flags: 0,
};

/// Fixed-capacity, oldest-to-newest queued-token window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueWindow {
    tokens: [PresentToken; MAX_QUEUED_TOKENS],
    len: usize,
}

impl QueueWindow {
    /// Construct an empty queued-token window.
    pub const fn new() -> Self {
        Self {
            tokens: [EMPTY_TOKEN; MAX_QUEUED_TOKENS],
            len: 0,
        }
    }

    /// Number of queued tokens (oldest-to-newest window length).
    pub const fn len(&self) -> usize {
        self.len
    }

    /// True when no tokens are queued.
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Copy the token at `idx` (0 = oldest), `None` out of range.
    pub fn token(&self, idx: usize) -> Option<PresentToken> {
        if idx >= self.len {
            return None;
        }
        self.tokens.get(idx).copied()
    }

    /// Append a token at the newest end. Storage validates capacity
    /// only; interval validity is checked by the decision/resolution
    /// entry points so malformed windows are refused explicitly.
    pub fn push(&mut self, token: PresentToken) -> Result<(), QueueError> {
        if self.len >= MAX_QUEUED_TOKENS {
            return Err(QueueError::Full);
        }
        match self.tokens.get_mut(self.len) {
            Some(slot) => {
                *slot = token;
                self.len += 1;
                Ok(())
            }
            None => Err(QueueError::Full),
        }
    }
}

impl Default for QueueWindow {
    fn default() -> Self {
        Self::new()
    }
}

/// Stable failure classes (NOT numeric DXGI HRESULTs; the runtime/KMD
/// maps them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueError {
    /// Window capacity reached.
    Full,
    /// Sync interval outside the documented `0..=4` flip-model range.
    InvalidSyncInterval,
}

/// Effective flip-model display hold derived from a raw queued window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// Sync interval 1..=4: synchronize presentation for at least `n`
    /// vertical blanks.
    AtLeastVblanks(u8),
    /// Newest sync-interval-0 frame: shown until a newer present
    /// arrives.
    UntilNewPresent,
}

/// One surviving frame in the resolved display schedule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedFrame {
    /// Original present identity.
    pub token: u32,
    /// Original sync interval (0..=4).
    pub sync_interval: u32,
    /// Original `DXGI_PRESENT_*` flags carried through unchanged.
    pub flags: u32,
    /// Effective hold time after interval-0 clamping/discard.
    pub hold: Hold,
    /// True when a later sync-interval-0 frame canceled this frame's
    /// remaining hold time, clamping it from >1 vblank to 1.
    pub truncated: bool,
}

/// Collapsed queue result: kept frames oldest-to-newest plus bitmask of
/// discarded input indices (`bit i` = input index `i`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueResolution {
    /// Surviving frames, packed oldest-to-newest in `0..len`.
    pub frames: [Option<ResolvedFrame>; MAX_QUEUED_TOKENS],
    /// Number of occupied entries in `frames`.
    pub len: usize,
    /// Bit `i` set when input index `i` was discarded.
    pub discarded_mask: u16,
    /// Popcount of `discarded_mask`.
    pub discarded_count: usize,
}

/// Collapse a raw queued-token window according to the documented
/// flip-model rules. Accepts the documented example
/// `A:3, B:0, C:0, D:1, E:0` and yields:
/// - A: `AtLeastVblanks(1)`, truncated (B's interval 0 canceled its
///   remaining time),
/// - D: `AtLeastVblanks(1)`,
/// - E: `UntilNewPresent`,
/// - B and C discarded.
pub fn resolve_flip_queue(window: &QueueWindow) -> Result<QueueResolution, QueueError> {
    resolve_slice(&window.tokens, window.len)
}

fn validate_queue_intervals(
    tokens: &[PresentToken; MAX_QUEUED_TOKENS],
    len: usize,
) -> Result<(), QueueError> {
    for i in 0..len {
        let Some(tok) = tokens.get(i) else {
            break;
        };
        if tok.sync_interval > MAX_FLIP_SYNC_INTERVAL {
            return Err(QueueError::InvalidSyncInterval);
        }
    }
    Ok(())
}

/// A later sync-interval-0 token cancels the previously kept frame's
/// remaining hold time, clamping a >1-vblank hold to 1.
fn clamp_previous_hold(frames: &mut [Option<ResolvedFrame>; MAX_QUEUED_TOKENS], out_len: usize) {
    if out_len == 0 {
        return;
    }
    let Some(prev) = frames.get_mut(out_len - 1).and_then(|slot| slot.as_mut()) else {
        return;
    };
    if let Hold::AtLeastVblanks(n) = prev.hold {
        if n > 1 {
            prev.hold = Hold::AtLeastVblanks(1);
            prev.truncated = true;
        }
    }
}

fn keep_frame(
    frames: &mut [Option<ResolvedFrame>; MAX_QUEUED_TOKENS],
    out_len: &mut usize,
    tok: &PresentToken,
    hold: Hold,
) {
    if let Some(slot) = frames.get_mut(*out_len) {
        *slot = Some(ResolvedFrame {
            token: tok.token,
            sync_interval: tok.sync_interval,
            flags: tok.flags,
            hold,
            truncated: false,
        });
        *out_len += 1;
    }
}

fn resolve_slice(
    tokens: &[PresentToken; MAX_QUEUED_TOKENS],
    len: usize,
) -> Result<QueueResolution, QueueError> {
    validate_queue_intervals(tokens, len)?;

    let mut frames: [Option<ResolvedFrame>; MAX_QUEUED_TOKENS] = [None; MAX_QUEUED_TOKENS];
    let mut out_len = 0usize;
    let mut discarded_mask = 0u16;
    let mut discarded_count = 0usize;

    for i in 0..len {
        let Some(tok) = tokens.get(i) else {
            break;
        };
        let has_newer = i + 1 < len;
        if tok.sync_interval == 0 {
            // Interval 0 cancels the remaining time on the previously
            // presented frame (documented A:3 -> 1 by B:0).
            clamp_previous_hold(&mut frames, out_len);
            if has_newer {
                // "discard this frame if a newer frame is queued"
                if i < u16::BITS as usize {
                    discarded_mask |= 1u16 << i;
                }
                discarded_count += 1;
            } else {
                keep_frame(&mut frames, &mut out_len, tok, Hold::UntilNewPresent);
            }
        } else {
            keep_frame(
                &mut frames,
                &mut out_len,
                tok,
                Hold::AtLeastVblanks(tok.sync_interval as u8),
            );
        }
    }

    Ok(QueueResolution {
        frames,
        len: out_len,
        discarded_mask,
        discarded_count,
    })
}

/// Mask a raw `DXGI_PRESENT_*` flags word down to the modeled bits
/// (`DO_NOT_SEQUENCE | RESTART | DO_NOT_WAIT`); unrelated bits are
/// discarded before a shadow token is built.
pub const fn modeled_present_flags(flags: u32) -> u32 {
    flags & (DXGI_PRESENT_DO_NOT_SEQUENCE | DXGI_PRESENT_RESTART | DXGI_PRESENT_DO_NOT_WAIT)
}

fn remove_token_range(window: &mut QueueWindow, start: usize, end: usize) -> bool {
    if start > end || end > window.len {
        return false;
    }
    let count = end - start;
    let mut i = start;
    while i + count < window.len {
        let tok = match window.tokens.get(i + count) {
            Some(&token) => token,
            None => return false,
        };
        if let Some(slot) = window.tokens.get_mut(i) {
            *slot = tok;
        }
        i += 1;
    }
    let new_len = window.len - count;
    let mut clear = new_len;
    while clear < window.len {
        if let Some(slot) = window.tokens.get_mut(clear) {
            *slot = EMPTY_TOKEN;
        }
        clear += 1;
    }
    window.len = new_len;
    true
}

/// Apply one decided present to the queued-token window.
///
/// - `Accept` pushes the request.
/// - `DiscardQueued { start, end, .. }` removes `start..end`
///   (preserving order) and then pushes the request.
/// - `WouldBlock`, `DoNotWaitWouldStillDrawing`,
///   `DoNotSequenceIgnored`, and `Reject(..)` are no-ops.
///
/// The window is updated transactionally: a `QueueError::Full` (or a
/// malformed discard range, fail-closed no-op) leaves it unchanged.
pub fn apply_decision(
    window: &mut QueueWindow,
    request: PresentToken,
    decision: PresentDecision,
) -> Result<(), QueueError> {
    let mut next = *window;
    match decision {
        PresentDecision::Accept { .. } => {
            next.push(request)?;
        }
        PresentDecision::DiscardQueued { start, end, .. } => {
            if !remove_token_range(&mut next, start, end) {
                return Ok(());
            }
            next.push(request)?;
        }
        PresentDecision::WouldBlock
        | PresentDecision::DoNotWaitWouldStillDrawing
        | PresentDecision::DoNotSequenceIgnored
        | PresentDecision::Reject(_) => return Ok(()),
    }
    *window = next;
    Ok(())
}

/// Context for one incoming present decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresentQueueContext {
    /// KMD/runtime pending-depth bound for this swapchain
    /// (`1..=MAX_QUEUED_TOKENS`; depth-3 interplay with
    /// `present_model::MAX_PENDING_FLIPS` stays OPEN).
    pub max_pending: usize,
    /// True in full-screen flip mode, required for `DXGI_PRESENT_RESTART`.
    pub full_screen: bool,
    /// False only before the first present (no current buffer exists).
    pub has_current_buffer: bool,
}

/// Fail-closed refusal classes for an incoming present.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentReject {
    /// Sync interval outside `0..=4`.
    InvalidSyncInterval,
    /// `max_pending` outside `1..=MAX_QUEUED_TOKENS`.
    InvalidCapacity,
    /// A queued token carries an interval outside `0..=4`.
    InvalidQueueWindow,
    /// Pending window has an interval-0 token before the newest token;
    /// canonical pending state never contains one.
    NonCanonicalQueue,
    /// `DXGI_PRESENT_RESTART` outside full-screen flip mode (`[D]`
    /// "valid only for flip-model swap chains and full screen").
    RestartNotFullscreen,
}

/// Pure decision for one incoming present over the queued window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentDecision {
    /// Accept the new present; no queued token is discarded. When
    /// `cancel_remaining` is true the new present has sync interval 0
    /// and cancels the remaining hold time of the current/previously
    /// presented frame (clamp to one vblank).
    Accept { cancel_remaining: bool },
    /// Accept the new present and discard queued tokens `start..end`
    /// (indices into the input window, oldest = 0). `cancel_remaining`
    /// as above. The discard is either the superseded tail token with
    /// sync interval 0, or every token on `DXGI_PRESENT_RESTART`.
    DiscardQueued {
        start: usize,
        end: usize,
        cancel_remaining: bool,
    },
    /// Queue capacity reached: Present would sleep until a slot frees.
    WouldBlock,
    /// Queue capacity reached with `DXGI_PRESENT_DO_NOT_WAIT`:
    /// Present fails with `DXGI_ERROR_WAS_STILL_DRAWING` instead of
    /// sleeping.
    DoNotWaitWouldStillDrawing,
    /// First present with `DXGI_PRESENT_DO_NOT_SEQUENCE` and no current
    /// buffer: runtime ignores it and does not call the driver.
    DoNotSequenceIgnored,
    /// Request refused fail-closed.
    Reject(PresentReject),
}

/// Decide one incoming flip-model present against a canonical pending
/// window. Pure: takes the window/request/context by value and returns
/// the decision with no side effects. The caller applies the returned
/// discard range and `cancel_remaining` to its own window state.
pub fn decide_present(
    window: &QueueWindow,
    request: PresentToken,
    ctx: PresentQueueContext,
) -> PresentDecision {
    if let Err(reject) = validate_present_request(window, request, &ctx) {
        return PresentDecision::Reject(reject);
    }
    let len = window.len;
    let cancel_remaining = request.sync_interval == 0;

    // `DXGI_PRESENT_DO_NOT_SEQUENCE` on the first present is ignored
    // and never reaches the driver (no capacity/queue mutation).
    if request.flags & DXGI_PRESENT_DO_NOT_SEQUENCE != 0 && !ctx.has_current_buffer {
        return PresentDecision::DoNotSequenceIgnored;
    }
    if request.flags & DXGI_PRESENT_RESTART != 0 {
        return decide_restart(len, cancel_remaining, &ctx);
    }
    decide_queued_present(window, len, request.flags, cancel_remaining, &ctx)
}

fn validate_present_request(
    window: &QueueWindow,
    request: PresentToken,
    ctx: &PresentQueueContext,
) -> Result<(), PresentReject> {
    if request.sync_interval > MAX_FLIP_SYNC_INTERVAL {
        return Err(PresentReject::InvalidSyncInterval);
    }
    if ctx.max_pending == 0 || ctx.max_pending > MAX_QUEUED_TOKENS {
        return Err(PresentReject::InvalidCapacity);
    }
    for i in 0..window.len {
        let Some(tok) = window.tokens.get(i) else {
            break;
        };
        if tok.sync_interval > MAX_FLIP_SYNC_INTERVAL {
            return Err(PresentReject::InvalidQueueWindow);
        }
    }
    // Canonical pending queue: only the newest token may be interval 0.
    let len = window.len;
    if len > 1 {
        for i in 0..(len - 1) {
            let Some(tok) = window.tokens.get(i) else {
                break;
            };
            if tok.sync_interval == 0 {
                return Err(PresentReject::NonCanonicalQueue);
            }
        }
    }
    Ok(())
}

fn decide_restart(
    len: usize,
    cancel_remaining: bool,
    ctx: &PresentQueueContext,
) -> PresentDecision {
    if !ctx.full_screen {
        return PresentDecision::Reject(PresentReject::RestartNotFullscreen);
    }
    if len > 0 {
        return PresentDecision::DiscardQueued {
            start: 0,
            end: len,
            cancel_remaining,
        };
    }
    PresentDecision::Accept { cancel_remaining }
}

fn blocked_decision(request_flags: u32) -> PresentDecision {
    if request_flags & DXGI_PRESENT_DO_NOT_WAIT != 0 {
        PresentDecision::DoNotWaitWouldStillDrawing
    } else {
        PresentDecision::WouldBlock
    }
}

fn tail_is_interval_zero(window: &QueueWindow, len: usize) -> bool {
    len > 0
        && window
            .tokens
            .get(len - 1)
            .map(|t| t.sync_interval == 0)
            .unwrap_or(false)
}

fn decide_queued_present(
    window: &QueueWindow,
    len: usize,
    request_flags: u32,
    cancel_remaining: bool,
    ctx: &PresentQueueContext,
) -> PresentDecision {
    // A queued tail interval-0 token is "this frame" in the documented
    // rule: once a newer frame (the new present) is queued, it is
    // discarded. Older tokens remain queued.
    let discard_tail = tail_is_interval_zero(window, len);
    let remaining = len - usize::from(discard_tail);
    if remaining.saturating_add(1) > ctx.max_pending {
        return blocked_decision(request_flags);
    }
    if discard_tail {
        PresentDecision::DiscardQueued {
            start: len - 1,
            end: len,
            cancel_remaining,
        }
    } else {
        PresentDecision::Accept { cancel_remaining }
    }
}

#[cfg(test)]
#[path = "present_queue_model/tests.rs"]
mod tests;
