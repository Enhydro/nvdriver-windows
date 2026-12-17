//! Monitor/child-device discovery model (pure, heap-free, no unsafe).
//!
//! Extracts the child/connection/descriptor logic behind
//! `DxgkDdiQueryChildRelations`, `DxgkDdiQueryChildStatus`,
//! `DxgkDdiQueryDeviceDescriptor`, and hotplug notification into testable
//! pure functions. The KMD keeps every WDK struct, NTSTATUS literal, and
//! callback; this module decides *what* to answer and signal.
//!
//! WDK public-doc page names cited (no numeric values copied; every numeric
//! WDK enum/status is UNVERIFIED and kept out of the plan encoding):
//! "Enumerating child devices of a display adapter",
//! "DXGK_CHILD_DESCRIPTOR", "DxgkDdiQueryChildStatus",
//! "DxgkDdiQueryDeviceDescriptor", "DxgkCbIndicateChildStatus",
//! "DxgkDdiDisplayDetectControl", "Monitor class function driver".
//! The descriptor-exhaustion NTSTATUS (`0xC0262507` vs `0xC01D0008`, REA
//! `docs/MONITOR_DISCOVERY_REA.md`) is explicitly UNVERIFIED: the model
//! reports `ChildError::DescriptorExhausted` and the KMD maps it.
//!
//! Evidence: every row `[A]` static analysis only. No VM/HW execution.

/// Max video-output children modeled (one per connector).
pub const MAX_CHILDREN: usize = 8;
/// VidPN target-ID base: connector N -> `0x100 + N` (matches `dxgk.rs`).
pub const TARGET_ID_BASE: u32 = 0x100;
/// EDID block size; all descriptor math is in these units.
pub const EDID_BLOCK: usize = 128;
pub const MAX_PLAN_OPS: usize = 24;

/// HPD awareness. WDK numeric codes UNVERIFIED; the repo-measured policy is
/// AlwaysConnected (stale Polled comment fixed per `VIDPN_STUB_FIXES.md`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HpdAwareness {
    AlwaysConnected,
    Interruptible,
}

/// `DXGK_DISPLAYDETECTCONTROLTYPE` values in the
/// `DXGKARG_DISPLAYDETECTCONTROL` bitfield word (Type at bits
/// 24..28) [D].
pub const DISPLAYDETECTCONTROL_POLLONE: u32 = 1;
pub const DISPLAYDETECTCONTROL_POLLALL: u32 = 2;
pub const DISPLAYDETECTCONTROL_ENABLEHPD: u32 = 3;
pub const DISPLAYDETECTCONTROL_DISABLEHPD: u32 = 4;

/// Verdict for `DxgkDdiDisplayDetectControl` [D], corrected after
/// liverun1 (image 2a175985): dxgkrnl sends POLLALL during init
/// even for AlwaysConnected children and treats poll failure as
/// post-start failure (CM_PROB_FAILED_POST_START). The contract
/// licenses INVALID_PARAMETER only when a poll cannot be serviced
/// at all ("HPD is not enabled" + no known status); an
/// AlwaysConnected child's status is known by construction, and
/// an Interruptible child's poll is submittable ("return once
/// submitted" [D]) — both Accept. Only undefined Type values
/// (> DISABLEHPD) refuse.
///
/// Scope note (G5-7 F4): ENABLEHPD/DISABLEHPD accept without side
/// effects — for today's AlwaysConnected child pending
/// notifications are already indicated via IndicateChildStatus
/// and QueryChildStatus reports known status; Interruptible polls
/// likewise accept but are unreachable while
/// `child_policy_always_connected()` is constant-true. Recorded
/// no-ops, not implemented detection programming.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayDetectVerdict {
    Accept,
    InvalidParameter,
}

pub const fn display_detect_verdict(word: u32, awareness: HpdAwareness) -> DisplayDetectVerdict {
    let _ = awareness;
    let ty = (word >> 24) & 0xf;
    if ty > DISPLAYDETECTCONTROL_DISABLEHPD {
        DisplayDetectVerdict::InvalidParameter
    } else {
        DisplayDetectVerdict::Accept
    }
}

/// Connection answer with the unknown-yet state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectAnswer {
    /// Never polled: the driver has no reading yet — not a disconnect.
    UnknownYet,
    Connected,
    Disconnected,
}

/// One connector's polled input. EDID arrives validated via `edid.rs`:
/// `edid_blocks` = validated 128-byte blocks (0 = none), `edid_tag` changes
/// whenever the bytes change (e.g. checksum word).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConnectorInput {
    pub index: u8,
    pub polled: bool,
    pub present: bool,
    pub edid_blocks: u8,
    pub edid_tag: u64,
}

/// Cached per-child driver state (what the KMD persists across calls).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CachedChild {
    pub uid: u32,
    pub connected: bool,
    pub edid_blocks: u8,
    pub edid_tag: u64,
    pub notified_connected: bool,
}

impl CachedChild {
    pub const fn empty() -> Self {
        Self {
            uid: 0,
            connected: false,
            edid_blocks: 0,
            edid_tag: 0,
            notified_connected: false,
        }
    }
}

/// Discovery inputs: connectors plus the previous cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiscoveryInputs {
    pub connectors: [Option<ConnectorInput>; MAX_CHILDREN],
    pub count: usize,
    pub prev: [Option<CachedChild>; MAX_CHILDREN],
    /// A mode set is currently programmed (teardown needed on removal).
    pub mode_active: bool,
}

impl DiscoveryInputs {
    pub const fn empty() -> Self {
        Self {
            connectors: [None; MAX_CHILDREN],
            count: 0,
            prev: [None; MAX_CHILDREN],
            mode_active: false,
        }
    }
}

/// Failure classes (NOT numeric NTSTATUS; the KMD maps them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChildError {
    UnknownChild,
    /// Offset past the validated extent. NTSTATUS mapping UNVERIFIED.
    DescriptorExhausted,
    BadOffset,
    BadLength,
    NoEdid,
    NotConnected,
}

/// Ordered discovery answers/notifications for the KMD to execute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChildOp {
    Enumerate { count: u8 },
    ChildDescriptor { uid: u32, index: u8 },
    AnswerStatus { uid: u32, answer: ConnectAnswer },
    CacheEdid { uid: u32, blocks: u8 },
    InvalidateCache { uid: u32 },
    SignalHotplug { uid: u32, connected: bool },
    ReleaseModeSet { uid: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChildPlan {
    pub ops: [Option<ChildOp>; MAX_PLAN_OPS],
    pub len: usize,
}

impl ChildPlan {
    pub const fn empty() -> Self {
        Self {
            ops: [None; MAX_PLAN_OPS],
            len: 0,
        }
    }

    pub fn push(&mut self, op: ChildOp) -> Result<(), ChildError> {
        if self.len >= MAX_PLAN_OPS {
            return Err(ChildError::DescriptorExhausted);
        }
        match self.ops.get_mut(self.len) {
            Some(slot) => {
                *slot = Some(op);
                self.len += 1;
                Ok(())
            }
            None => Err(ChildError::DescriptorExhausted),
        }
    }
}

pub const fn child_uid(index: u8) -> u32 {
    TARGET_ID_BASE + index as u32
}

/// Status answer rule: unpolled -> UnknownYet (never a disconnect);
/// polled + present -> Connected; polled + absent -> Disconnected.
pub const fn answer_status(polled: bool, present: bool) -> ConnectAnswer {
    if !polled {
        return ConnectAnswer::UnknownYet;
    }
    if present {
        return ConnectAnswer::Connected;
    }
    ConnectAnswer::Disconnected
}

/// What `QueryDeviceDescriptor(uid, offset, length)` should do, without
/// touching bytes. Returns the block to copy from and the byte count.
/// `validated_blocks` = checksum-validated 128-byte blocks for this child.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DescriptorSlice {
    pub block_index: u8,
    pub block_offset: u8,
    pub copy_len: usize,
}

pub const fn query_descriptor(
    validated_blocks: u8,
    connected: bool,
    offset: usize,
    length: usize,
) -> Result<DescriptorSlice, ChildError> {
    if !connected {
        return Err(ChildError::NotConnected);
    }
    if validated_blocks == 0 {
        return Err(ChildError::NoEdid);
    }
    if length == 0 {
        return Err(ChildError::BadLength);
    }
    let total = (validated_blocks as usize) * EDID_BLOCK;
    if offset >= total {
        return Err(ChildError::DescriptorExhausted);
    }
    let remaining = total - offset;
    let copy_len = if length < remaining {
        length
    } else {
        remaining
    };
    let block_index = (offset / EDID_BLOCK) as u8;
    let block_offset = (offset % EDID_BLOCK) as u8;
    Ok(DescriptorSlice {
        block_index,
        block_offset,
        copy_len,
    })
}

/// Deterministic discovery plan: enumerate, describe, answer, cache, and
/// signal exactly the transitions since `prev`. Re-running identical inputs
/// emits answers but no duplicate hotplug signals.
pub fn plan_discovery(
    inputs: &DiscoveryInputs,
) -> Result<(ChildPlan, [Option<CachedChild>; MAX_CHILDREN]), ChildError> {
    let mut plan = ChildPlan::empty();
    let mut next: [Option<CachedChild>; MAX_CHILDREN] = [None; MAX_CHILDREN];
    let count = if inputs.count > MAX_CHILDREN {
        MAX_CHILDREN
    } else {
        inputs.count
    };
    plan.push(ChildOp::Enumerate { count: count as u8 })?;
    let mut i = 0;
    while i < count {
        let conn = match inputs.connectors.get(i) {
            Some(Some(c)) => *c,
            _ => return Err(ChildError::UnknownChild),
        };
        let uid = child_uid(conn.index);
        plan.push(ChildOp::ChildDescriptor {
            uid,
            index: conn.index,
        })?;
        let answer = answer_status(conn.polled, conn.present);
        plan.push(ChildOp::AnswerStatus { uid, answer })?;
        let prev = match inputs.prev.get(i) {
            Some(&p) => p,
            None => None,
        };
        let was_connected = match prev {
            Some(p) => p.connected,
            None => false,
        };
        let edid_changed = match prev {
            Some(p) => p.edid_tag != conn.edid_tag || p.edid_blocks != conn.edid_blocks,
            None => conn.edid_blocks > 0,
        };
        if conn.present && conn.polled {
            if edid_changed {
                if was_connected {
                    plan.push(ChildOp::InvalidateCache { uid })?;
                }
                if conn.edid_blocks > 0 {
                    plan.push(ChildOp::CacheEdid {
                        uid,
                        blocks: conn.edid_blocks,
                    })?;
                }
            } else if !was_connected && conn.edid_blocks > 0 {
                plan.push(ChildOp::CacheEdid {
                    uid,
                    blocks: conn.edid_blocks,
                })?;
            }
            let was_notified = match prev {
                Some(p) => p.notified_connected && p.connected,
                None => false,
            };
            if !was_notified {
                plan.push(ChildOp::SignalHotplug {
                    uid,
                    connected: true,
                })?;
            }
            match next.get_mut(i) {
                Some(slot) => {
                    *slot = Some(CachedChild {
                        uid,
                        connected: true,
                        edid_blocks: conn.edid_blocks,
                        edid_tag: conn.edid_tag,
                        notified_connected: true,
                    });
                }
                None => return Err(ChildError::DescriptorExhausted),
            }
        } else {
            if was_connected {
                plan.push(ChildOp::InvalidateCache { uid })?;
                plan.push(ChildOp::SignalHotplug {
                    uid,
                    connected: false,
                })?;
                if inputs.mode_active {
                    plan.push(ChildOp::ReleaseModeSet { uid })?;
                }
            }
            match next.get_mut(i) {
                Some(slot) => {
                    *slot = Some(CachedChild {
                        uid,
                        connected: false,
                        edid_blocks: 0,
                        edid_tag: conn.edid_tag,
                        notified_connected: false,
                    });
                }
                None => return Err(ChildError::DescriptorExhausted),
            }
        }
        i += 1;
    }
    Ok((plan, next))
}

/// Stable byte encoding of a plan for determinism checks.
pub fn encode_plan(plan: &ChildPlan, out: &mut [u8]) -> usize {
    let mut pos = 0usize;
    let mut i = 0;
    while i < plan.len {
        let op = match plan.ops.get(i) {
            Some(Some(o)) => *o,
            _ => break,
        };
        let (tag, a, b) = op_code(&op);
        pos = push_u32(out, pos, tag);
        pos = push_u32(out, pos, a);
        pos = push_u32(out, pos, b);
        i += 1;
    }
    pos
}

fn op_code(op: &ChildOp) -> (u32, u32, u32) {
    match *op {
        ChildOp::Enumerate { count } => (1, count as u32, 0),
        ChildOp::ChildDescriptor { uid, index } => (2, uid, index as u32),
        ChildOp::AnswerStatus { uid, answer } => (3, uid, answer as u32),
        ChildOp::CacheEdid { uid, blocks } => (4, uid, blocks as u32),
        ChildOp::InvalidateCache { uid } => (5, uid, 0),
        ChildOp::SignalHotplug { uid, connected } => (6, uid, connected as u32),
        ChildOp::ReleaseModeSet { uid } => (7, uid, 0),
    }
}

fn push_u32(out: &mut [u8], pos: usize, v: u32) -> usize {
    if pos.saturating_add(4) > out.len() {
        return pos;
    }
    match out.get_mut(pos..pos + 4) {
        Some(slot) => {
            let b = v.to_le_bytes();
            slot[0] = b[0];
            slot[1] = b[1];
            slot[2] = b[2];
            slot[3] = b[3];
            pos + 4
        }
        None => pos,
    }
}

// --- Hotplug FSM + EDID generation counter (D6) ---------------------------
//
// This is a pure, side-effect-free extension: the existing AlwaysConnected
// discovery plan (`plan_discovery`/`encode_plan`) is untouched and stays
// byte-identical. The FSM makes Interruptible debounce/hotplug decisions
// explicit without claiming any hardware debounce or IRQ programming.
// Public WDK page names: "DxgkDdiQueryChildStatus",
// "DxgkDdiDisplayDetectControl", "DxgkCbIndicateChildStatus";
// "Enumerating child devices of a display adapter". Numeric HPD/IRQ
// encodings and all NTSTATUS mappings are UNVERIFIED and excluded.

/// Default debounce window in caller-defined ticks. This is an offline
/// model policy, not a measured silicon debounce value [A].
pub const HPD_DEFAULT_DEBOUNCE_TICKS: u32 = 100;

/// HPD observation class. Level samples are distinct from a short pulse
/// (IRQ_HPD-class): a short pulse requests service/refetch and must never
/// be interpreted as a disconnect. Numeric wire/IRQ codes are UNVERIFIED.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HpdSignal {
    LevelLow,
    LevelHigh,
    ShortPulse,
}

/// Debounced connector states. `Debouncing*` keep the last stable answer
/// until the candidate level persists for the full debounce window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotplugState {
    Unknown,
    Connected,
    Disconnected,
    DebouncingConnect,
    DebouncingDisconnect,
}

/// Hotplug FSM failures (NOT numeric NTSTATUS; the KMD maps them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotplugError {
    /// Debounce window must be at least one tick (zero bypasses debounce).
    ZeroDebounce,
    /// An observation timestamp went backwards; the event is not applied.
    TimeWentBackwards,
    /// The monotonic EDID generation counter is exhausted (no wrap/reset).
    GenerationExhausted,
    /// An EDID stamp belongs to an older generation and must not be served.
    StaleEdidGeneration,
    /// An EDID fetch arrived while the connector is not stably connected.
    NotConnected,
    /// Internal stable state invariant violated; fail closed without panic.
    InvalidState,
}

/// EDID extent/tag fetched under one specific connection generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EdidStamp {
    pub generation: u64,
    pub blocks: u8,
    pub tag: u64,
}

impl EdidStamp {
    /// Empty EDID stamp for `generation` (no blocks yet).
    pub const fn empty(generation: u64) -> Self {
        Self {
            generation,
            blocks: 0,
            tag: 0,
        }
    }
}

/// Result of one HPD observation. `transition` is `Some(true)` only on a
/// stable disconnect->connected edge and `Some(false)` only on a stable
/// connected->disconnected edge; debounce and short pulses report `None`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HotplugOutcome {
    pub state: HotplugState,
    pub transition: Option<bool>,
    /// A fresh EDID fetch is required for `edid_generation`.
    pub refetch_edid: bool,
    /// True when the observation was a short HPD pulse.
    pub short_pulse: bool,
    pub edid_generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PendingLevel {
    Connect { since: u32 },
    Disconnect { since: u32 },
}

/// Per-connector HPD debounce FSM with a monotonic EDID generation
/// counter. `AlwaysConnected` starts connected and ignores HPD level/pulse
/// signals so the legacy always-connected answer stays unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HotplugFsm {
    awareness: HpdAwareness,
    debounce_ticks: u32,
    /// Stable state: only Unknown, Connected, or Disconnected.
    stable: HotplugState,
    pending: Option<PendingLevel>,
    last_tick: Option<u32>,
    edid_generation: u64,
    refetch_required: bool,
}

impl HotplugFsm {
    /// Construct a connector FSM. Zero debounce is refused fail-closed.
    pub const fn new(awareness: HpdAwareness, debounce_ticks: u32) -> Result<Self, HotplugError> {
        if debounce_ticks == 0 {
            return Err(HotplugError::ZeroDebounce);
        }
        let stable = match awareness {
            HpdAwareness::AlwaysConnected => HotplugState::Connected,
            HpdAwareness::Interruptible => HotplugState::Unknown,
        };
        Ok(Self {
            awareness,
            debounce_ticks,
            stable,
            pending: None,
            last_tick: None,
            edid_generation: 0,
            refetch_required: false,
        })
    }

    pub const fn awareness(&self) -> HpdAwareness {
        self.awareness
    }

    /// Debouncing state if a candidate transition is pending, else stable.
    pub const fn state(&self) -> HotplugState {
        match self.pending {
            Some(PendingLevel::Connect { .. }) => HotplugState::DebouncingConnect,
            Some(PendingLevel::Disconnect { .. }) => HotplugState::DebouncingDisconnect,
            None => self.stable,
        }
    }

    /// Last debounced stable answer (never a Debouncing* state).
    pub const fn stable_state(&self) -> HotplugState {
        self.stable
    }

    pub const fn edid_generation(&self) -> u64 {
        self.edid_generation
    }

    pub const fn refetch_required(&self) -> bool {
        self.refetch_required
    }

    fn outcome(
        &self,
        transition: Option<bool>,
        refetch_edid: bool,
        short_pulse: bool,
    ) -> HotplugOutcome {
        HotplugOutcome {
            state: self.state(),
            transition,
            refetch_edid,
            short_pulse,
            edid_generation: self.edid_generation,
        }
    }

    /// Apply one HPD observation at monotonic caller tick `now`.
    /// Non-monotonic timestamps and generation overflow fail closed with no
    /// state mutation.
    pub fn observe(&mut self, signal: HpdSignal, now: u32) -> Result<HotplugOutcome, HotplugError> {
        if let Some(last) = self.last_tick {
            if now < last {
                return Err(HotplugError::TimeWentBackwards);
            }
        }
        if matches!(self.awareness, HpdAwareness::AlwaysConnected) {
            self.last_tick = Some(now);
            return Ok(HotplugOutcome {
                state: HotplugState::Connected,
                transition: None,
                refetch_edid: false,
                short_pulse: matches!(signal, HpdSignal::ShortPulse),
                edid_generation: self.edid_generation,
            });
        }
        match signal {
            HpdSignal::ShortPulse => {
                let connected = matches!(self.stable, HotplugState::Connected);
                if connected {
                    match self.edid_generation.checked_add(1) {
                        Some(next) => self.edid_generation = next,
                        None => return Err(HotplugError::GenerationExhausted),
                    }
                    self.refetch_required = true;
                }
                self.last_tick = Some(now);
                let refetch = self.refetch_required;
                Ok(self.outcome(None, refetch, true))
            }
            HpdSignal::LevelHigh => {
                if matches!(self.stable, HotplugState::Connected) {
                    // High cancels any pending disconnect without an edge.
                    self.pending = None;
                    self.last_tick = Some(now);
                    return Ok(self.outcome(None, false, false));
                }
                match self.pending {
                    Some(PendingLevel::Connect { since }) => {
                        if now - since >= self.debounce_ticks {
                            let next = match self.edid_generation.checked_add(1) {
                                Some(v) => v,
                                None => return Err(HotplugError::GenerationExhausted),
                            };
                            self.edid_generation = next;
                            self.pending = None;
                            self.stable = HotplugState::Connected;
                            self.refetch_required = true;
                            self.last_tick = Some(now);
                            return Ok(self.outcome(Some(true), true, false));
                        }
                    }
                    _ => {
                        self.pending = Some(PendingLevel::Connect { since: now });
                    }
                }
                self.last_tick = Some(now);
                Ok(self.outcome(None, false, false))
            }
            HpdSignal::LevelLow => {
                if matches!(self.stable, HotplugState::Disconnected) {
                    self.pending = None;
                    self.last_tick = Some(now);
                    return Ok(self.outcome(None, false, false));
                }
                if matches!(self.stable, HotplugState::Unknown) {
                    match self.pending {
                        Some(PendingLevel::Disconnect { since }) => {
                            if now - since >= self.debounce_ticks {
                                self.pending = None;
                                self.stable = HotplugState::Disconnected;
                            }
                        }
                        _ => {
                            self.pending = Some(PendingLevel::Disconnect { since: now });
                        }
                    }
                    self.last_tick = Some(now);
                    return Ok(self.outcome(None, false, false));
                }
                // Stable Connected: low is only a candidate disconnect.
                match self.pending {
                    Some(PendingLevel::Disconnect { since }) => {
                        if now - since >= self.debounce_ticks {
                            let next = match self.edid_generation.checked_add(1) {
                                Some(v) => v,
                                None => return Err(HotplugError::GenerationExhausted),
                            };
                            self.edid_generation = next;
                            self.pending = None;
                            self.stable = HotplugState::Disconnected;
                            self.refetch_required = false;
                            self.last_tick = Some(now);
                            return Ok(self.outcome(Some(false), false, false));
                        }
                    }
                    _ => {
                        self.pending = Some(PendingLevel::Disconnect { since: now });
                    }
                }
                self.last_tick = Some(now);
                Ok(self.outcome(None, false, false))
            }
        }
    }

    /// Accept an EDID fetch only while stably connected and matching the
    /// current generation. Clears the refetch flag on success.
    pub fn accept_edid(&mut self, stamp: EdidStamp) -> Result<EdidStamp, HotplugError> {
        if !matches!(self.stable, HotplugState::Connected) {
            return Err(HotplugError::NotConnected);
        }
        let accepted = validate_edid_stamp(self.edid_generation, stamp)?;
        self.refetch_required = false;
        Ok(accepted)
    }

    /// Derive the `ConnectorInput` for `plan_discovery` from the *stable*
    /// debounced state plus an EDID stamp (validated against the current
    /// generation). Transient debounce never changes the reported answer.
    pub fn connector_input(
        &self,
        index: u8,
        edid: Option<EdidStamp>,
    ) -> Result<ConnectorInput, HotplugError> {
        let (polled, present) = match self.awareness {
            HpdAwareness::AlwaysConnected => (true, true),
            HpdAwareness::Interruptible => match self.stable {
                HotplugState::Connected => (true, true),
                HotplugState::Disconnected => (true, false),
                HotplugState::Unknown => (false, false),
                HotplugState::DebouncingConnect | HotplugState::DebouncingDisconnect => {
                    return Err(HotplugError::InvalidState);
                }
            },
        };
        let (edid_blocks, edid_tag) = match edid {
            Some(stamp) => {
                let accepted = validate_edid_stamp(self.edid_generation, stamp)?;
                if present {
                    (accepted.blocks, accepted.tag)
                } else {
                    (0, accepted.tag)
                }
            }
            None => (0, 0),
        };
        Ok(ConnectorInput {
            index,
            polled,
            present,
            edid_blocks,
            edid_tag,
        })
    }
}

/// Fail-closed generation gate: an EDID stamp is valid only for the exact
/// current generation, so bytes from a previous sink/connection can never
/// be served to a new one.
pub const fn validate_edid_stamp(
    current_generation: u64,
    stamp: EdidStamp,
) -> Result<EdidStamp, HotplugError> {
    if stamp.generation != current_generation {
        Err(HotplugError::StaleEdidGeneration)
    } else {
        Ok(stamp)
    }
}

#[cfg(test)]
#[path = "child_model/tests.rs"]
mod tests;
