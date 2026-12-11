//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` gate-5 rollback safety net.
//!
//! A failed or hung first modeset (1920x1080@60 DP, displayId `0x800`)
//! must unwind every gate-5 mutation in exact reverse order, return the
//! `hw_gate` latch to DENY, disarm the hardware-vblank notify chain so
//! no stale vsync/flip completion can fire afterwards, and leave a
//! crash-dump-able, bisectable record. This module is that offline
//! rehearsal: no I/O, no MMIO, no heap. The KMD executes the plan; this
//! model decides it and proves the invariants for every failure point.
//!
//! Composition (all pre-existing pure models, reused not reinvented):
//! forward sequence mirrors `first_modeset_model` + `evo_bringup`
//! (`advance_allocation` -> `arm_notifiers` -> `kick_interlocked` ->
//! head arm); channel/pushbuffer/root freeing order mirrors
//! `evo_bringup::unwind` (reverse `Kind`: Window, then Core) including
//! its `QuiescenceRequired` / `ResetRequired` (Held) semantics; the
//! total time bound reuses `stop_budget_model::StopBudget` (default
//! 5 s, per-step decisions, local steps exempt from expiry); notify
//! suppression reuses `vblank_notify_model::VblankNotifyChain`
//! (disarmed chain fails `hardware_vblank` closed, software ticks are
//! ignored); lifecycle interplay reuses `power_lifecycle_model`
//! transition vocabulary (TDR / stop / D3 / surprise removal).
//!
//! Evidence: `[A]` static composition only; host tests `[V]`. No VM
//! (`[VM]`) or hardware (`[H]`) execution is claimed.

use super::present_model::{FlipRequest, InterruptKind, PresentFormat};
use super::vblank_notify_model::VblankNotifyChain;
use crate::gpu::power_lifecycle_model::LifecycleState;
use crate::gpu::stop_budget_model::{StopBudget, StopDecision, StopPhase};

/// Panel under rehearsal (same fixture as `first_modeset_model`).
pub const PANEL_DISPLAY_ID: u32 = 0x800;
/// EVO head armed by gate 5 (head 0 of displayId `0x800`).
pub const GATE5_HEAD: u8 = 0;
/// 1080p60 totals from `first_modeset_model` (2200x1125, 1080 active).
pub const MODE_HTOTAL: u32 = 2200;
pub const MODE_VTOTAL: u32 = 1125;
pub const MODE_VACTIVE: u32 = 1080;
/// Surface programmed at ArmHead (arbitrary nonzero GPU VA; the chain
/// only compares latch addresses for equality).
pub const SURFACE_GPU_VA: u64 = 0x1000_2000;
pub const SURFACE_PITCH_BYTES: u32 = 7680;
/// Default total rollback budget: the shared stop-device budget.
pub const ROLLBACK_BUDGET_MS: u64 = crate::gpu::stop_budget_model::STOP_BUDGET_MS;
/// Max undo steps in one plan (full forward sequence unwinds in 15).
pub const MAX_UNDO_STEPS: usize = 20;
/// Max recorded step outcomes in a report (plan + seal headroom).
pub const MAX_REPORT_STEPS: usize = 24;

/// Forward gate-5 mutations, in execution order. Indices are stable
/// (bit positions in `completed_mask`, journal `step_id` space 0..12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForwardStep {
    AuxPowerD0,
    WriteLinkConfig,
    TrainLink,
    AllocRootCaps,
    RegisterPushBuffers,
    AllocChannels,
    AllocIsoResources,
    ArmNotifiers,
    HwGateAllow,
    PublishCore,
    PublishWindow,
    ArmHead,
    SetVisible,
}

impl ForwardStep {
    pub const COUNT: usize = 13;
    pub const fn index(self) -> usize {
        match self {
            Self::AuxPowerD0 => 0,
            Self::WriteLinkConfig => 1,
            Self::TrainLink => 2,
            Self::AllocRootCaps => 3,
            Self::RegisterPushBuffers => 4,
            Self::AllocChannels => 5,
            Self::AllocIsoResources => 6,
            Self::ArmNotifiers => 7,
            Self::HwGateAllow => 8,
            Self::PublishCore => 9,
            Self::PublishWindow => 10,
            Self::ArmHead => 11,
            Self::SetVisible => 12,
        }
    }

    pub const fn from_index(idx: usize) -> Option<Self> {
        match idx {
            0 => Some(Self::AuxPowerD0),
            1 => Some(Self::WriteLinkConfig),
            2 => Some(Self::TrainLink),
            3 => Some(Self::AllocRootCaps),
            4 => Some(Self::RegisterPushBuffers),
            5 => Some(Self::AllocChannels),
            6 => Some(Self::AllocIsoResources),
            7 => Some(Self::ArmNotifiers),
            8 => Some(Self::HwGateAllow),
            9 => Some(Self::PublishCore),
            10 => Some(Self::PublishWindow),
            11 => Some(Self::ArmHead),
            12 => Some(Self::SetVisible),
            _ => None,
        }
    }

    pub const fn bit(self) -> u16 {
        1u16 << self.index()
    }

    /// Resource holdings this step acquires (cleared by its undo step).
    pub const fn acquires(self) -> u32 {
        match self {
            Self::AuxPowerD0 => Resource::AuxLinkPower.bit(),
            Self::WriteLinkConfig => Resource::LinkConfig.bit(),
            Self::TrainLink => Resource::TrainedLink.bit(),
            Self::AllocRootCaps => Resource::RootCaps.bit(),
            Self::RegisterPushBuffers => Resource::PushBuffers.bit(),
            Self::AllocChannels => Resource::EvoChannels.bit(),
            Self::AllocIsoResources => {
                Resource::IsoCtxdma.bit() | Resource::NotifierDma.bit() | Resource::SurfacePin.bit()
            }
            Self::ArmNotifiers => Resource::NotifiersArmed.bit(),
            Self::HwGateAllow => Resource::GateInProgress.bit(),
            Self::PublishCore => Resource::CorePublished.bit(),
            Self::PublishWindow => Resource::WindowPublished.bit(),
            Self::ArmHead => Resource::HeadArmed.bit(),
            Self::SetVisible => Resource::Visible.bit(),
        }
    }
}

/// One held resource. Bit positions are stable (report masks, journal).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resource {
    AuxLinkPower,
    LinkConfig,
    TrainedLink,
    RootCaps,
    PushBuffers,
    EvoChannels,
    IsoCtxdma,
    NotifierDma,
    SurfacePin,
    NotifiersArmed,
    GateInProgress,
    CorePublished,
    WindowPublished,
    HeadArmed,
    Visible,
}

impl Resource {
    pub const COUNT: usize = 15;
    pub const fn bit(self) -> u32 {
        1u32 << self.index()
    }
    pub const fn index(self) -> usize {
        match self {
            Self::AuxLinkPower => 0,
            Self::LinkConfig => 1,
            Self::TrainedLink => 2,
            Self::RootCaps => 3,
            Self::PushBuffers => 4,
            Self::EvoChannels => 5,
            Self::IsoCtxdma => 6,
            Self::NotifierDma => 7,
            Self::SurfacePin => 8,
            Self::NotifiersArmed => 9,
            Self::GateInProgress => 10,
            Self::CorePublished => 11,
            Self::WindowPublished => 12,
            Self::HeadArmed => 13,
            Self::Visible => 14,
        }
    }
}

/// Budget class of an undo step (mirrors `StopBudget` phase rules):
/// local steps always run (CPU-only, non-blocking); bounded steps are
/// skipped once the total budget expires (ownership leaks to the OS,
/// safe at stop/remove); the quiesce gate is bounded and, on failure,
/// holds every dependent free (nothing a live engine may touch is
/// released — `evo_bringup` Held semantics).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepClass {
    LocalAlways,
    Bounded,
    QuiesceGate,
}

/// One undo action. Ids are stable (journal `step_id` space 16..32,
/// klog `a` field). Order invariants are enforced by construction in
/// [`plan_undo`] and pinned by tests, not by the executor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UndoStep {
    DisarmVblankChain,
    MaskInterrupts,
    BlankHead,
    ProveQuiesce,
    TeardownEvoChannels,
    UnregisterPushBuffers,
    FreeSurfacePin,
    FreeNotifierDma,
    FreeIsoCtxdma,
    FreeRootCaps,
    SorDpPowerDown,
    ClearLinkConfig,
    AuxPowerD3,
    ReturnGateDeny,
    SealJournal,
}

impl UndoStep {
    pub const COUNT: usize = 15;

    pub const fn id(self) -> u32 {
        match self {
            Self::DisarmVblankChain => 16,
            Self::MaskInterrupts => 17,
            Self::BlankHead => 18,
            Self::ProveQuiesce => 19,
            Self::TeardownEvoChannels => 20,
            Self::UnregisterPushBuffers => 21,
            Self::FreeSurfacePin => 22,
            Self::FreeNotifierDma => 23,
            Self::FreeIsoCtxdma => 24,
            Self::FreeRootCaps => 25,
            Self::SorDpPowerDown => 26,
            Self::ClearLinkConfig => 27,
            Self::AuxPowerD3 => 28,
            Self::ReturnGateDeny => 29,
            Self::SealJournal => 30,
        }
    }

    /// Per-step time bound in ms. Sum over the full 15-step plan is
    /// 2235 ms, leaving headroom inside the 5000 ms total budget for
    /// one slow RPC leg (see `docs/GATE5_ROLLBACK.md` budget table).
    pub const fn budget_ms(self) -> u64 {
        match self {
            Self::DisarmVblankChain => 0,
            Self::MaskInterrupts => 10,
            Self::BlankHead => 25,
            Self::ProveQuiesce => 250,
            Self::TeardownEvoChannels => 750,
            Self::UnregisterPushBuffers => 400,
            Self::FreeSurfacePin => 100,
            Self::FreeNotifierDma => 100,
            Self::FreeIsoCtxdma => 100,
            Self::FreeRootCaps => 300,
            Self::SorDpPowerDown => 100,
            Self::ClearLinkConfig => 50,
            Self::AuxPowerD3 => 50,
            Self::ReturnGateDeny => 0,
            Self::SealJournal => 0,
        }
    }

    pub const fn class(self) -> StepClass {
        match self {
            Self::DisarmVblankChain
            | Self::MaskInterrupts
            | Self::ReturnGateDeny
            | Self::SealJournal => StepClass::LocalAlways,
            Self::ProveQuiesce => StepClass::QuiesceGate,
            _ => StepClass::Bounded,
        }
    }

    /// True when the step touches the GPU (MMIO/RM/AUX). The
    /// surprise-removal plan filters these out entirely.
    pub const fn requires_gpu(self) -> bool {
        !matches!(
            self,
            Self::DisarmVblankChain | Self::ReturnGateDeny | Self::SealJournal
        )
    }

    /// Resource bits this step releases on success.
    pub const fn clears(self) -> u32 {
        match self {
            Self::DisarmVblankChain => Resource::HeadArmed.bit(),
            Self::MaskInterrupts => 0,
            Self::BlankHead => Resource::Visible.bit(),
            Self::ProveQuiesce => 0,
            Self::TeardownEvoChannels => {
                Resource::EvoChannels.bit()
                    | Resource::NotifiersArmed.bit()
                    | Resource::CorePublished.bit()
                    | Resource::WindowPublished.bit()
            }
            Self::UnregisterPushBuffers => Resource::PushBuffers.bit(),
            Self::FreeSurfacePin => Resource::SurfacePin.bit(),
            Self::FreeNotifierDma => Resource::NotifierDma.bit(),
            Self::FreeIsoCtxdma => Resource::IsoCtxdma.bit(),
            Self::FreeRootCaps => Resource::RootCaps.bit(),
            Self::SorDpPowerDown => Resource::TrainedLink.bit(),
            Self::ClearLinkConfig => Resource::LinkConfig.bit(),
            Self::AuxPowerD3 => Resource::AuxLinkPower.bit(),
            Self::ReturnGateDeny => Resource::GateInProgress.bit(),
            Self::SealJournal => 0,
        }
    }
}

/// Resource mask held after completing exactly the prefix `completed`
/// (bit-or of `ForwardStep::acquires`). Bits above the prefix are 0.
pub const fn held_mask(completed: u16) -> u32 {
    let mut mask: u32 = 0;
    let mut i = 0;
    while i < ForwardStep::COUNT {
        match ForwardStep::from_index(i) {
            Some(f) if completed & f.bit() != 0 => mask |= f.acquires(),
            _ => {}
        }
        i += 1;
    }
    mask
}

fn done(completed: u16, fwd: ForwardStep) -> bool {
    completed & fwd.bit() != 0
}

/// Bounded undo plan for a completed-forward prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UndoPlan {
    pub steps: [Option<UndoStep>; MAX_UNDO_STEPS],
    pub len: usize,
}

impl UndoPlan {
    pub const fn empty() -> Self {
        Self {
            steps: [None; MAX_UNDO_STEPS],
            len: 0,
        }
    }

    fn push_new(&mut self, step: UndoStep) {
        if self.contains(step) || self.len >= MAX_UNDO_STEPS {
            return;
        }
        if let Some(slot) = self.steps.get_mut(self.len) {
            *slot = Some(step);
            self.len += 1;
        }
    }

    pub fn contains(&self, step: UndoStep) -> bool {
        let mut i = 0;
        while i < self.len.min(MAX_UNDO_STEPS) {
            match self.steps.get(i) {
                Some(Some(s)) if *s == step => return true,
                _ => {}
            }
            i += 1;
        }
        false
    }

    pub fn get(&self, idx: usize) -> Option<UndoStep> {
        match self.steps.get(idx) {
            Some(s) => *s,
            None => None,
        }
    }

    pub fn index_of(&self, step: UndoStep) -> Option<usize> {
        let mut i = 0;
        while i < self.len.min(MAX_UNDO_STEPS) {
            match self.steps.get(i) {
                Some(Some(s)) if *s == step => return Some(i),
                _ => {}
            }
            i += 1;
        }
        None
    }
}

/// Exact undo order for the completed prefix `completed` (a forward
/// prefix mask; non-prefix masks still unwind exactly the set bits).
///
/// Conditional prefix, emitted only when the step created the need:
/// `DisarmVblankChain` iff `ArmHead` ran; `MaskInterrupts` iff
/// notifiers were armed or anything past them ran; `BlankHead` +
/// `ProveQuiesce` iff `PublishCore` ran (a PUT was attempted, so
/// `evo_bringup::teardown` demands scanout quiescence). Then the
/// release tiers in dependency order — channel teardown, pushbuffer
/// unregister, ISO frees (surface pin, notifier DMA, ISO ctxdma),
/// root caps, then the link tail (SOR/DP power-down, link-config
/// clear, AUX D3) — then `ReturnGateDeny` iff the gate latch was
/// taken, then `SealJournal`. Tiers are reverse-forward except the
/// channel tier pulled ahead of the ISO frees: a live EVO channel
/// may reference its ctxdma/notifier/surface, so those frees wait
/// for teardown exactly as pushbuffer DMA waits in
/// `evo_bringup::unwind` (channels, then DMA, then root/common).
pub fn plan_undo(completed: u16) -> UndoPlan {
    let mut plan = UndoPlan::empty();
    let any_past_notifiers = done(completed, ForwardStep::ArmNotifiers)
        || done(completed, ForwardStep::PublishCore)
        || done(completed, ForwardStep::PublishWindow)
        || done(completed, ForwardStep::ArmHead)
        || done(completed, ForwardStep::SetVisible);
    if done(completed, ForwardStep::ArmHead) {
        plan.push_new(UndoStep::DisarmVblankChain);
    }
    if any_past_notifiers {
        plan.push_new(UndoStep::MaskInterrupts);
    }
    if done(completed, ForwardStep::PublishCore) {
        plan.push_new(UndoStep::BlankHead);
        plan.push_new(UndoStep::ProveQuiesce);
    }
    if done(completed, ForwardStep::AllocChannels) {
        plan.push_new(UndoStep::TeardownEvoChannels);
    }
    if done(completed, ForwardStep::RegisterPushBuffers) {
        plan.push_new(UndoStep::UnregisterPushBuffers);
    }
    if done(completed, ForwardStep::AllocIsoResources) {
        plan.push_new(UndoStep::FreeSurfacePin);
        plan.push_new(UndoStep::FreeNotifierDma);
        plan.push_new(UndoStep::FreeIsoCtxdma);
    }
    if done(completed, ForwardStep::AllocRootCaps) {
        plan.push_new(UndoStep::FreeRootCaps);
    }
    if done(completed, ForwardStep::TrainLink) {
        plan.push_new(UndoStep::SorDpPowerDown);
    }
    if done(completed, ForwardStep::WriteLinkConfig) {
        plan.push_new(UndoStep::ClearLinkConfig);
    }
    if done(completed, ForwardStep::AuxPowerD0) {
        plan.push_new(UndoStep::AuxPowerD3);
    }
    if done(completed, ForwardStep::HwGateAllow) {
        plan.push_new(UndoStep::ReturnGateDeny);
    }
    plan.push_new(UndoStep::SealJournal);
    plan
}

/// Sum of per-step budgets over a plan (saturating).
pub fn plan_budget_ms(plan: &UndoPlan) -> u64 {
    let mut total: u64 = 0;
    let mut i = 0;
    while i < plan.len.min(MAX_UNDO_STEPS) {
        if let Some(s) = plan.get(i) {
            total = total.saturating_add(s.budget_ms());
        }
        i += 1;
    }
    total
}

/// Binary journal capacity (entries). Worst case per attempt:
/// 13 forward intents + 13 forward outcomes + 15 undo intents +
/// 15 undo outcomes + 1 seal = 57, under the 64-entry cap.
pub const JOURNAL_CAP: usize = 64;
/// Bytes per encoded journal entry (see [`encode_journal`]).
pub const JOURNAL_ENTRY_BYTES: usize = 16;
/// Binary journal size in RAM: 64 x 16 B = 1024 B of nonpaged adapter
/// context. It is structured state, not klog text, so the 16 KiB
/// overwriting klog ring cannot evict the in-flight record.
pub const JOURNAL_BYTES: usize = JOURNAL_CAP * JOURNAL_ENTRY_BYTES;
/// Proposed klog text tag for rollback step outcomes (change-only).
pub const KLOG_TAG_ROLLBACK: &[u8] = b"G5Rb";
/// Proposed klog text tag for journal seal/checkpoint records.
pub const KLOG_TAG_JOURNAL: &[u8] = b"G5Jnl";
/// Proposed klog text tag for failure/hold records.
pub const KLOG_TAG_FAILURE: &[u8] = b"G5Fail";
/// Worst-case text klog records per attempt under the change-only
/// rule: 15 undo outcomes (seal included) + 4 forward checkpoints
/// = 19. At the `klog::record` line size (~52 B) that is ~1 KiB,
/// ~6% of the 16 KiB ring — bounded no matter how often a step is
/// retried inside one attempt (retries overwrite the same outcome).
pub const MAX_KLOG_RECORDS: usize = 19;

/// Journal entry status. `Intent` is write-ahead: it is recorded
/// BEFORE the step runs, so a hang inside the step leaves an intent
/// with no matching outcome — the bisected hung step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JournalStatus {
    Intent,
    Ok,
    Failed,
    SkippedBudget,
    SkippedDependency,
    Held,
    SealedClean,
    SealedLeaked,
    SealedHeld,
}

impl JournalStatus {
    pub const fn code(self) -> u32 {
        match self {
            Self::Intent => 0,
            Self::Ok => 1,
            Self::Failed => 2,
            Self::SkippedBudget => 3,
            Self::SkippedDependency => 4,
            Self::Held => 5,
            Self::SealedClean => 6,
            Self::SealedLeaked => 7,
            Self::SealedHeld => 8,
        }
    }
}

/// One binary journal entry (16 B encoded, see [`encode_journal`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JournalEntry {
    pub seq: u32,
    pub step_id: u16,
    pub status: JournalStatus,
    pub elapsed_ms: u32,
    pub detail: u32,
}

impl JournalEntry {
    pub const fn new(
        seq: u32,
        step_id: u16,
        status: JournalStatus,
        elapsed_ms: u32,
        detail: u32,
    ) -> Self {
        Self {
            seq,
            step_id,
            status,
            elapsed_ms,
            detail,
        }
    }
}

/// Fixed ring journal living in nonpaged adapter context (KMD-owned;
/// this pure model defines the format and the ring discipline).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RollbackJournal {
    entries: [JournalEntry; JOURNAL_CAP],
    head: usize,
    total: u32,
    sealed: Option<JournalStatus>,
}

impl RollbackJournal {
    pub const fn new() -> Self {
        Self {
            entries: [JournalEntry::new(0, 0, JournalStatus::Intent, 0, 0); JOURNAL_CAP],
            head: 0,
            total: 0,
            sealed: None,
        }
    }

    /// Append one entry; returns its sequence number. After sealing,
    /// further records are refused (returns `None`) so a sealed
    /// attempt is immutable evidence.
    pub fn record(
        &mut self,
        step_id: u16,
        status: JournalStatus,
        elapsed_ms: u32,
        detail: u32,
    ) -> Option<u32> {
        if self.sealed.is_some() {
            return None;
        }
        let seq = self.total;
        let entry = JournalEntry::new(seq, step_id, status, elapsed_ms, detail);
        let slot = self.entries.get_mut(self.head)?;
        *slot = entry;
        self.head = (self.head + 1) % JOURNAL_CAP;
        self.total = self.total.saturating_add(1);
        if matches!(
            status,
            JournalStatus::SealedClean | JournalStatus::SealedLeaked | JournalStatus::SealedHeld
        ) {
            self.sealed = Some(status);
        }
        Some(seq)
    }

    pub fn sealed(&self) -> Option<JournalStatus> {
        self.sealed
    }

    pub const fn is_empty(&self) -> bool {
        self.total == 0
    }

    /// Entries currently retained (<= cap; older ones were overwritten).
    pub const fn len(&self) -> usize {
        if self.total < JOURNAL_CAP as u32 {
            self.total as usize
        } else {
            JOURNAL_CAP
        }
    }

    /// Total entries ever written (ring wrap counter).
    pub const fn total_written(&self) -> u32 {
        self.total
    }

    /// Chronological entry `idx` (0 = oldest retained).
    pub fn get(&self, idx: usize) -> Option<JournalEntry> {
        if idx >= self.len() {
            return None;
        }
        let start = if self.total < JOURNAL_CAP as u32 {
            0
        } else {
            self.head
        };
        self.entries.get((start + idx) % JOURNAL_CAP).copied()
    }

    /// Newest Intent with no later outcome for the same step: the
    /// step the attempt hung or died in. `None` when every intent
    /// was closed (clean finish or no attempt started).
    pub fn last_unclosed(&self) -> Option<JournalEntry> {
        let mut i = self.len();
        while i > 0 {
            i -= 1;
            let e = self.get(i)?;
            if e.status == JournalStatus::Intent {
                let mut j = i + 1;
                let mut closed = false;
                while j < self.len() {
                    match self.get(j) {
                        Some(later)
                            if later.step_id == e.step_id
                                && later.status != JournalStatus::Intent =>
                        {
                            closed = true;
                        }
                        _ => {}
                    }
                    j += 1;
                }
                if !closed {
                    return Some(e);
                }
            }
        }
        None
    }
}

impl Default for RollbackJournal {
    fn default() -> Self {
        Self::new()
    }
}

/// Stable encoding: per entry `[seq u32 LE][step_id u16 LE]
/// [status u8][reserved u8 = 0][elapsed_ms u32 LE][detail u32 LE]`,
/// chronological order. Truncates cleanly at `out` capacity.
pub fn encode_journal(journal: &RollbackJournal, out: &mut [u8]) -> usize {
    let mut pos = 0usize;
    let mut i = 0;
    while i < journal.len() {
        match journal.get(i) {
            Some(e) => {
                pos = push_u32(out, pos, e.seq);
                pos = push_u16(out, pos, e.step_id);
                pos = push_u8(out, pos, e.status.code() as u8);
                pos = push_u8(out, pos, 0);
                pos = push_u32(out, pos, e.elapsed_ms);
                pos = push_u32(out, pos, e.detail);
            }
            None => break,
        }
        i += 1;
    }
    pos
}

fn push_u8(out: &mut [u8], pos: usize, v: u8) -> usize {
    if pos >= out.len() {
        return pos;
    }
    match out.get_mut(pos) {
        Some(slot) => {
            *slot = v;
            pos + 1
        }
        None => pos,
    }
}

fn push_u16(out: &mut [u8], pos: usize, v: u16) -> usize {
    if pos.saturating_add(2) > out.len() {
        return pos;
    }
    match out.get_mut(pos..pos + 2) {
        Some(slot) => {
            let b = v.to_le_bytes();
            let mut i = 0;
            while i < 2 {
                if let (Some(d), Some(s)) = (slot.get_mut(i), b.get(i)) {
                    *d = *s;
                }
                i += 1;
            }
            pos + 2
        }
        None => pos,
    }
}

fn push_u32(out: &mut [u8], pos: usize, v: u32) -> usize {
    if pos.saturating_add(4) > out.len() {
        return pos;
    }
    match out.get_mut(pos..pos + 4) {
        Some(slot) => {
            let b = v.to_le_bytes();
            let mut i = 0;
            while i < 4 {
                if let (Some(d), Some(s)) = (slot.get_mut(i), b.get(i)) {
                    *d = *s;
                }
                i += 1;
            }
            pos + 4
        }
        None => pos,
    }
}

/// KMD `klog::record(tag, a, b, c, d)` field mapping for one journal
/// event (change-only rule in `docs/GATE5_ROLLBACK.md`):
/// `a = step_id | status_code << 16`, `b = elapsed_ms`,
/// `c = completed_mask`, `d = budget_remaining_ms`.
pub const fn klog_fields(
    step_id: u16,
    status: JournalStatus,
    elapsed_ms: u32,
    completed_mask: u16,
    budget_remaining_ms: u64,
) -> (u64, u64, u64, u64) {
    let a = (step_id as u64) | ((status.code() as u64) << 16);
    (
        a,
        elapsed_ms as u64,
        completed_mask as u64,
        budget_remaining_ms,
    )
}

/// CPU-only subset of a plan (surprise removal: no MMIO/RM/AUX step).
pub fn cpu_only_plan(plan: &UndoPlan) -> UndoPlan {
    let mut out = UndoPlan::empty();
    let mut i = 0;
    while i < plan.len.min(MAX_UNDO_STEPS) {
        match plan.get(i) {
            Some(s) if !s.requires_gpu() => out.push_new(s),
            _ => {}
        }
        i += 1;
    }
    out
}

/// Why the forward sequence stopped (KMD maps to NTSTATUS).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForwardFailure {
    /// Step failed before applying (its holdings were never taken).
    FailedAt(ForwardStep),
    /// `PublishCore` PUT was attempted but completion is unconfirmed:
    /// scanout may be live, quiescence must be proven before teardown.
    PutUnconfirmed,
}

/// Injected rollback fault (exactly one per simulated attempt).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollbackFault {
    None,
    /// RPC/MMIO error when this step runs.
    FailStep(UndoStep),
    /// This step consumes `extra_ms` beyond nominal (slow leg; may
    /// blow the total budget for later bounded steps).
    SlowStep(UndoStep, u64),
    /// Quiescence never proves (notifier poll exhausts its bound).
    QuiesceNeverProves,
}

/// Rollback run configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RollbackConfig {
    /// Total budget in ms (`ROLLBACK_BUDGET_MS` by default).
    pub budget_ms: u64,
    /// `evo_bringup` verified-retirement proof for pushbuffers.
    /// When false and pushbuffers are registered, unregistering is
    /// `ResetRequired` (Held) — mirrors `evo_bringup::unwind`.
    pub verified_pushbuffer_retirement: bool,
    pub fault: RollbackFault,
}

impl RollbackConfig {
    pub const fn clean() -> Self {
        Self {
            budget_ms: ROLLBACK_BUDGET_MS,
            verified_pushbuffer_retirement: true,
            fault: RollbackFault::None,
        }
    }
}

/// Per-step executor outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepOutcome {
    Ok,
    Failed,
    SkippedBudget,
    SkippedDependency,
    HeldStop,
}

/// One executed plan row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StepRecord {
    pub step: UndoStep,
    pub outcome: StepOutcome,
    pub elapsed_ms: u64,
}

/// Terminal rollback state. `Clean`: every holding released, a retry
/// may start from scratch. `LeakedSafe`: budget/failure left some
/// holdings to the OS; a stop/remove + fresh start recovers the VM
/// with no guest restart (leaked pool/DMA is reclaimed by the OS at
/// unload, never freed under a live engine). `Held`: quiescence or
/// retirement is unproven — dependent memory stays pinned until a
/// confirmed engine/GSP reset calls `release_after_confirmed_reset`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Terminal {
    Clean,
    LeakedSafe,
    Held,
}

impl Terminal {
    /// Recoverable in the disposable VM without a guest restart
    /// (Clean immediately; LeakedSafe after stop/remove + restart of
    /// the device stack; Held only after confirmed reset).
    pub const fn recoverable_without_guest_restart(self) -> bool {
        matches!(self, Self::Clean | Self::LeakedSafe)
    }

    pub const fn journal_status(self) -> JournalStatus {
        match self {
            Self::Clean => JournalStatus::SealedClean,
            Self::LeakedSafe => JournalStatus::SealedLeaked,
            Self::Held => JournalStatus::SealedHeld,
        }
    }
}

/// Full rollback report (bounded, no heap).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RollbackReport {
    pub completed_mask: u16,
    pub plan: UndoPlan,
    pub records: [Option<StepRecord>; MAX_REPORT_STEPS],
    pub records_len: usize,
    pub terminal: Terminal,
    /// Resource bits still held at the end, split by disposition:
    /// `held_mask` must stay pinned until confirmed reset;
    /// `leaked_mask` is OS-reclaimable at unload.
    pub held_mask: u32,
    pub leaked_mask: u32,
    /// True when the gate latch was taken and `ReturnGateDeny` ran:
    /// `hw_gate` is deny-by-default again for the next request (the
    /// persisted kick counter is monotonic and is never rewound).
    pub gate_returns_deny: bool,
    pub total_elapsed_ms: u64,
    /// First bounded step skipped for budget (sticky, `StopBudget`).
    pub first_skipped_step: Option<UndoStep>,
    /// Vblank counter frozen after rollback (chain disarmed).
    pub vblank_at_seal: u32,
    pub journal: RollbackJournal,
}

impl RollbackReport {
    pub fn record_for(&self, step: UndoStep) -> Option<StepRecord> {
        let mut i = 0;
        while i < self.records_len.min(MAX_REPORT_STEPS) {
            match self.records.get(i) {
                Some(Some(r)) if r.step == step => return Some(*r),
                _ => {}
            }
            i += 1;
        }
        None
    }

    pub fn remaining_mask(&self) -> u32 {
        self.held_mask | self.leaked_mask
    }
}

fn terminal_for(held: u32, leaked: u32) -> Terminal {
    if held != 0 {
        Terminal::Held
    } else if leaked != 0 {
        Terminal::LeakedSafe
    } else {
        Terminal::Clean
    }
}

/// Steps that may not run until EVO channels are actually freed:
/// everything whose backing memory a live channel could still touch,
/// plus the root that owns the channels.
fn depends_on_channels_freed(step: UndoStep) -> bool {
    matches!(
        step,
        UndoStep::UnregisterPushBuffers
            | UndoStep::FreeSurfacePin
            | UndoStep::FreeNotifierDma
            | UndoStep::FreeIsoCtxdma
            | UndoStep::FreeRootCaps
    )
}

/// Steps that may not run until scanout is blanked + quiesced (or was
/// never published): channel teardown itself and the link power-down
/// tail. Root-cause order: unknown scanout state freezes the GPU tail.
fn depends_on_quiesce(step: UndoStep) -> bool {
    matches!(
        step,
        UndoStep::TeardownEvoChannels
            | UndoStep::SorDpPowerDown
            | UndoStep::ClearLinkConfig
            | UndoStep::AuxPowerD3
    )
}

/// Simulate the rollback executor for a forward prefix that stopped
/// at `failure` (or completed fully when `failure` is `None`).
/// `completed_prefix` is the mask of steps that completed BEFORE the
/// failure point; a `FailedAt(s)` step's own holdings are excluded
/// (it never applied), while `PutUnconfirmed` includes `PublishCore`.
/// The executor composes the real `VblankNotifyChain`: when `ArmHead`
/// completed, the chain is armed with interrupts on and one flip
/// queued, so the report can prove post-rollback vblanks fail closed.
pub fn simulate_rollback(
    completed_prefix: u16,
    failure: Option<ForwardFailure>,
    cfg: &RollbackConfig,
) -> RollbackReport {
    let mask = match failure {
        Some(ForwardFailure::PutUnconfirmed) => completed_prefix | ForwardStep::PublishCore.bit(),
        _ => completed_prefix,
    };
    let plan = plan_undo(mask);
    let needs_quiesce = done(mask, ForwardStep::PublishCore);
    let channels_held = done(mask, ForwardStep::AllocChannels);

    let mut chain =
        VblankNotifyChain::new(PANEL_DISPLAY_ID, MODE_HTOTAL, MODE_VTOTAL, MODE_VACTIVE);
    if done(mask, ForwardStep::ArmHead) {
        let _ = chain.arm_head(GATE5_HEAD);
        chain.control_interrupt(InterruptKind::CrtcVsync, true);
        let _ = chain.queue_flip(FlipRequest {
            present_id: 1,
            address: SURFACE_GPU_VA,
            segment: 0,
            pitch_bytes: SURFACE_PITCH_BYTES,
            format: PresentFormat::X8R8G8B8,
        });
    }
    let vblank_before = chain.vblank();

    let mut journal = RollbackJournal::new();
    let mut idx = 0;
    while idx < ForwardStep::COUNT {
        if let Some(f) = ForwardStep::from_index(idx) {
            if done(completed_prefix, f) {
                let _ = journal.record(f.index() as u16, JournalStatus::Intent, 0, 0);
                let _ = journal.record(f.index() as u16, JournalStatus::Ok, 0, 0);
            } else if failure == Some(ForwardFailure::PutUnconfirmed)
                && f == ForwardStep::PublishCore
            {
                let _ = journal.record(f.index() as u16, JournalStatus::Intent, 0, 0);
                let _ = journal.record(f.index() as u16, JournalStatus::Failed, 0, 0);
            }
        }
        idx += 1;
    }

    let mut budget = StopBudget::new(0, cfg.budget_ms);
    let mut now: u64 = 0;
    let mut held: u32 = held_mask(mask);
    let mut held_disposition: u32 = 0;
    let mut leaked: u32 = 0;
    let mut quiesced = !needs_quiesce;
    let mut channels_freed = !channels_held;
    let mut first_skipped: Option<UndoStep> = None;
    let mut records: [Option<StepRecord>; MAX_REPORT_STEPS] = [None; MAX_REPORT_STEPS];
    let mut records_len = 0usize;
    let gate_taken = done(mask, ForwardStep::HwGateAllow);
    let mut gate_returns_deny = false;

    let mut i = 0;
    while i < plan.len.min(MAX_UNDO_STEPS) {
        let step = match plan.get(i) {
            Some(s) => s,
            None => break,
        };
        let elapsed_u32 = now.min(u64::from(u32::MAX)) as u32;
        let dep_blocked = (depends_on_channels_freed(step) && !channels_freed)
            || (depends_on_quiesce(step) && needs_quiesce && !quiesced);
        // Reuse the shared stop budget for the go/no-go decision:
        // RPC-heavy steps map to ChannelTeardown, link/display RPCs
        // to GspStop; local steps are exempt (Cleanup rule).
        let budget_decision = if step.class() == StepClass::LocalAlways {
            StopDecision::Proceed
        } else {
            let phase = if matches!(
                step,
                UndoStep::SorDpPowerDown
                    | UndoStep::ClearLinkConfig
                    | UndoStep::AuxPowerD3
                    | UndoStep::BlankHead
            ) {
                StopPhase::GspStop
            } else {
                StopPhase::ChannelTeardown
            };
            budget.decision_before(phase, now)
        };
        let outcome = if step.class() == StepClass::LocalAlways {
            StepOutcome::Ok
        } else if held_disposition != 0 {
            // Frozen: a held (unproven) state stops every remaining
            // GPU step; resources stay pinned for confirmed reset.
            StepOutcome::HeldStop
        } else if dep_blocked {
            if budget_decision == StopDecision::SkipTeardown {
                StepOutcome::SkippedBudget
            } else {
                StepOutcome::SkippedDependency
            }
        } else if budget_decision == StopDecision::SkipTeardown {
            StepOutcome::SkippedBudget
        } else if (step == UndoStep::ProveQuiesce && cfg.fault == RollbackFault::QuiesceNeverProves)
            || (step == UndoStep::UnregisterPushBuffers
                && !cfg.verified_pushbuffer_retirement
                && done(mask, ForwardStep::RegisterPushBuffers))
            || cfg.fault == RollbackFault::FailStep(step)
        {
            StepOutcome::Failed
        } else {
            StepOutcome::Ok
        };

        let _ = journal.record(
            step.id() as u16,
            JournalStatus::Intent,
            elapsed_u32,
            mask as u32,
        );
        let journal_status = match outcome {
            StepOutcome::Ok => JournalStatus::Ok,
            StepOutcome::Failed => {
                if step == UndoStep::ProveQuiesce || step == UndoStep::UnregisterPushBuffers {
                    JournalStatus::Held
                } else {
                    JournalStatus::Failed
                }
            }
            StepOutcome::SkippedBudget => JournalStatus::SkippedBudget,
            StepOutcome::SkippedDependency | StepOutcome::HeldStop => {
                JournalStatus::SkippedDependency
            }
        };
        let _ = journal.record(step.id() as u16, journal_status, elapsed_u32, mask as u32);

        match outcome {
            StepOutcome::Ok => {
                if step == UndoStep::DisarmVblankChain {
                    chain.disarm();
                }
                if step == UndoStep::BlankHead || step == UndoStep::ProveQuiesce {
                    quiesced = true;
                }
                if step == UndoStep::TeardownEvoChannels {
                    channels_freed = true;
                }
                if step == UndoStep::ReturnGateDeny {
                    gate_returns_deny = true;
                }
                held &= !step.clears();
                held_disposition &= !step.clears();
                now = now.saturating_add(step.budget_ms());
                if let RollbackFault::SlowStep(s, extra) = cfg.fault {
                    if s == step {
                        now = now.saturating_add(extra);
                    }
                }
            }
            StepOutcome::Failed => {
                let clears = step.clears();
                match step {
                    // Unproven scanout/retirement freezes everything
                    // still held (`evo_bringup` Held): nothing the
                    // engine may touch is released until reset proof.
                    UndoStep::BlankHead
                    | UndoStep::ProveQuiesce
                    | UndoStep::TeardownEvoChannels
                    | UndoStep::UnregisterPushBuffers => {
                        if step == UndoStep::BlankHead || step == UndoStep::ProveQuiesce {
                            quiesced = false;
                        }
                        held_disposition = held;
                    }
                    _ => {
                        leaked |= held & clears;
                        held &= !clears;
                    }
                }
                now = now.saturating_add(step.budget_ms());
            }
            StepOutcome::SkippedBudget => {
                if first_skipped.is_none() {
                    first_skipped = Some(step);
                }
                let clears = step.clears();
                leaked |= held & clears;
                held &= !clears;
                // channels_freed stays false: dependents skip below.
            }
            StepOutcome::SkippedDependency => {
                leaked |= held & step.clears();
                held &= !step.clears();
            }
            StepOutcome::HeldStop => {
                // Frozen: resource stays in held_disposition.
            }
        }
        if records_len < MAX_REPORT_STEPS {
            if let Some(slot) = records.get_mut(records_len) {
                *slot = Some(StepRecord {
                    step,
                    outcome,
                    elapsed_ms: now,
                });
                records_len += 1;
            }
        }
        i += 1;
    }

    // Post-rollback probe: a late hardware vblank must fail closed.
    let _ = chain.hardware_vblank(GATE5_HEAD);
    let vblank_at_seal = chain.vblank();
    debug_assert_eq!(vblank_at_seal, vblank_before);

    if gate_taken && !gate_returns_deny {
        // ReturnGateDeny is LocalAlways and always in-plan when the
        // latch was taken; this is unreachable by construction.
        gate_returns_deny = false;
    }
    held_disposition &= held;
    let terminal = terminal_for(held_disposition, (held & !held_disposition) | leaked);
    let final_leaked = (held & !held_disposition) | leaked;
    let _ = journal.record(
        UndoStep::SealJournal.id() as u16,
        terminal.journal_status(),
        now.min(u64::from(u32::MAX)) as u32,
        mask as u32,
    );

    RollbackReport {
        completed_mask: mask,
        plan,
        records,
        records_len,
        terminal,
        held_mask: held_disposition,
        leaked_mask: final_leaked,
        gate_returns_deny: gate_taken && gate_returns_deny,
        total_elapsed_ms: now,
        first_skipped_step: first_skipped,
        vblank_at_seal,
        journal,
    }
}

/// Confirm-reset release (mirrors `evo_bringup::
/// release_after_confirmed_reset`): after the platform proves the
/// engine/firmware reset destroyed the RM objects and stopped all
/// accesses, CPU ownership of held DMA/state is released. Returns
/// the resource mask that was held and is now released. No GPU step
/// runs here; this is the CPU bookkeeping half only.
pub fn release_after_confirmed_reset(report: &RollbackReport) -> u32 {
    report.held_mask
}

/// True when no resource bit is held or leaked (fully unwound).
pub fn fully_unwound(report: &RollbackReport) -> bool {
    report.held_mask == 0 && report.leaked_mask == 0
}

/// True when `mask` is a contiguous forward prefix (bits 0..k).
pub const fn is_prefix(mask: u16) -> bool {
    // A prefix mask satisfies mask + 1 is a power of two (or mask==0/MAX trick):
    // (mask & (mask + 1)) == 0 with wrapping add for the all-ones case.
    let m = mask as u32;
    m & m.wrapping_add(1) == 0
}

/// Mask of the first `k` forward steps (k clamped to COUNT).
pub const fn prefix_mask(k: usize) -> u16 {
    if k >= ForwardStep::COUNT {
        (1u16 << ForwardStep::COUNT) - 1
    } else if k == 0 {
        0
    } else {
        (1u16 << k) - 1
    }
}

/// External DDI/lifecycle events that can arrive while the gate-5
/// head is running (or held). Mirrors `power_lifecycle_model`
/// `LifecycleEvent` rows for `DxgkDdiResetFromTimeout`,
/// `DxgkDdiRestartFromTimeout`, `DxgkDdiStopDevice`, remove,
/// `DxgkDdiSetPowerState`, and surprise removal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalEvent {
    TdrReset,
    TdrRestart,
    StopDevice,
    RemoveDevice,
    PowerD3,
    PowerD0Resume,
    Hibernate,
    SurpriseRemoval,
}

/// Interplay decision for one external event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InterplayPlan {
    /// Gate-5 undo steps to execute (subset of `plan_undo`).
    pub undo: UndoPlan,
    /// Lifecycle state after the event (power_lifecycle vocabulary).
    pub lifecycle_after: LifecycleState,
    /// Head mode/state was saved and may be restored on resume
    /// (only D3/hibernate with a valid saved state). Never true for
    /// TDR/stop: a stale vblank chain is never re-armed.
    pub head_saved_for_resume: bool,
    /// The guest must be restarted for recovery (no path in this
    /// model requires it; `true` only when the event is invalid
    /// from the current lifecycle state and no plan exists).
    pub guest_restart_required: bool,
    /// Bad (state, event) pair: no steps emitted.
    pub bad_transition: bool,
}

fn filter_prefix(plan: &UndoPlan, max_id: u32) -> UndoPlan {
    let mut out = UndoPlan::empty();
    let mut i = 0;
    while i < plan.len.min(MAX_UNDO_STEPS) {
        match plan.get(i) {
            Some(s) if s.id() <= max_id => out.push_new(s),
            _ => {}
        }
        i += 1;
    }
    out
}

fn filter_only(plan: &UndoPlan, a: UndoStep, b: UndoStep) -> UndoPlan {
    let mut out = UndoPlan::empty();
    let mut i = 0;
    while i < plan.len.min(MAX_UNDO_STEPS) {
        match plan.get(i) {
            Some(s) if s == a || s == b => out.push_new(s),
            _ => {}
        }
        i += 1;
    }
    out
}

/// Decide the gate-5 undo subset + lifecycle target for an external
/// event arriving with forward prefix `mask` held and head state
/// saved-valid iff `head_saved_valid` (D3/hibernate resume only).
///
/// Rules (honest, fail-closed):
/// - TDR reset: full rollback under the stop budget, chain disarmed
///   first; lifecycle `TdrResetting`. Restart re-runs the forward
///   sequence — head state is never restored into a stale chain.
/// - Stop/remove: full rollback bounded by the same 5 s budget
///   (skipped RPC legs leak to the OS; local cleanup still gated by
///   the poller-stopped rule in `StopBudget`); `Stopping`.
/// - D3/hibernate entry: disarm + mask + blank only; every holding
///   is retained for resume (journal survives hibernate in the
///   memory image; on resume the chain stays disarmed until the
///   head is revalidated). Resume with invalid saved state falls
///   back to full rollback.
/// - Surprise removal: CPU-only undo subset (no GPU-touching step),
///   matching the power-lifecycle no-MMIO invariant.
pub fn plan_for_event(
    event: ExternalEvent,
    mask: u16,
    lifecycle: LifecycleState,
    head_saved_valid: bool,
) -> InterplayPlan {
    let full = plan_undo(mask);
    let bad = InterplayPlan {
        undo: UndoPlan::empty(),
        lifecycle_after: lifecycle,
        head_saved_for_resume: false,
        guest_restart_required: true,
        bad_transition: true,
    };
    match event {
        ExternalEvent::TdrReset => {
            if lifecycle != LifecycleState::RunningD0 {
                return bad;
            }
            InterplayPlan {
                undo: full,
                lifecycle_after: LifecycleState::TdrResetting,
                head_saved_for_resume: false,
                guest_restart_required: false,
                bad_transition: false,
            }
        }
        ExternalEvent::TdrRestart => {
            if lifecycle != LifecycleState::TdrResetting {
                return bad;
            }
            // Resources must already be unwound (mask == 0). Anything
            // still held means the reset did not prove quiescence:
            // stay in TdrResetting and require the confirmed-reset
            // release path; the forward sequence re-runs from scratch.
            InterplayPlan {
                undo: UndoPlan::empty(),
                lifecycle_after: if mask == 0 {
                    LifecycleState::RunningD0
                } else {
                    LifecycleState::TdrResetting
                },
                head_saved_for_resume: false,
                guest_restart_required: false,
                bad_transition: false,
            }
        }
        ExternalEvent::StopDevice => {
            if !matches!(
                lifecycle,
                LifecycleState::RunningD0
                    | LifecycleState::SleepingD3
                    | LifecycleState::TdrResetting
            ) {
                return bad;
            }
            InterplayPlan {
                undo: full,
                lifecycle_after: LifecycleState::Stopping,
                head_saved_for_resume: false,
                guest_restart_required: false,
                bad_transition: false,
            }
        }
        ExternalEvent::RemoveDevice => {
            if !matches!(
                lifecycle,
                LifecycleState::RunningD0
                    | LifecycleState::SleepingD3
                    | LifecycleState::TdrResetting
                    | LifecycleState::Stopping
            ) {
                return bad;
            }
            InterplayPlan {
                undo: full,
                lifecycle_after: LifecycleState::Stopping,
                head_saved_for_resume: false,
                guest_restart_required: false,
                bad_transition: false,
            }
        }
        ExternalEvent::PowerD3 | ExternalEvent::Hibernate => {
            if lifecycle != LifecycleState::RunningD0 {
                return bad;
            }
            InterplayPlan {
                undo: filter_prefix(&full, UndoStep::BlankHead.id()),
                lifecycle_after: LifecycleState::TransitioningD3,
                head_saved_for_resume: true,
                guest_restart_required: false,
                bad_transition: false,
            }
        }
        ExternalEvent::PowerD0Resume => {
            if lifecycle != LifecycleState::SleepingD3 {
                return bad;
            }
            if head_saved_valid {
                InterplayPlan {
                    undo: filter_only(&full, UndoStep::DisarmVblankChain, UndoStep::MaskInterrupts),
                    lifecycle_after: LifecycleState::ResumingD0,
                    head_saved_for_resume: true,
                    guest_restart_required: false,
                    bad_transition: false,
                }
            } else {
                InterplayPlan {
                    undo: full,
                    lifecycle_after: LifecycleState::ResumingD0,
                    head_saved_for_resume: false,
                    guest_restart_required: false,
                    bad_transition: false,
                }
            }
        }
        ExternalEvent::SurpriseRemoval => {
            if matches!(
                lifecycle,
                LifecycleState::Uninitialized
                    | LifecycleState::Stopped
                    | LifecycleState::SurpriseRemoved
            ) {
                return bad;
            }
            InterplayPlan {
                undo: cpu_only_plan(&full),
                lifecycle_after: LifecycleState::SurpriseRemoved,
                head_saved_for_resume: false,
                guest_restart_required: false,
                bad_transition: false,
            }
        }
    }
}

#[cfg(test)]
#[path = "gate5_rollback_model/tests.rs"]
mod tests;
