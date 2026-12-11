//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` GPU interrupt /
//! MSI-X controller and engine notification/fault demultiplex model:
//! architecture-aware interrupt-tree snapshot decode, a lock-free
//! bounded ISR-to-DPC ring, the WDDM `ControlInterrupt` mask state
//! machine, acknowledgment/rearm step generation, and read-only
//! routing adapters into `submit_model`, `hw_queue_model`, and
//! `present_model`.
//!
//! Zero WDK pointers, zero MMIO/I/O, zero heap, zero unchecked
//! indexing. Overflow of the ISR ring never panics: the sticky
//! `dropped_events` counter records the loss fail-safely.
//!
//! Clean-room provenance (open sources only):
//! - `open-gpu-kernel-modules/src/common/inc/swref/published/maxwell/gm107/dev_pmc.h:28-37`
//!   (`NV_PMC_INTR(i)` at `0x100 + 4*i`, 3 instances;
//!   `NV_PMC_INTR_EN(i)` at `0x140 + 4*i`; `NV_PMC_INTR_0 = 0x100`)
//! - `open-gpu-kernel-modules/src/common/inc/swref/published/ampere/ga100/dev_vm.h:26-55`
//!   (VF CPU-interrupt tree: `CPU_INTR_LEAF(i)` at `0x1000 + 4*i`, 8 leaves;
//!   `CPU_INTR_LEAF_EN_SET` at `0x1200`; `CPU_INTR_TOP(i)` at `0x1600 + 4*i`,
//!   64 subtrees; `TOP_EN_SET` at `0x1608`, `TOP_EN_CLEAR` at `0x1610`)
//! - `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/class/cl906f.h:99`
//!   (`NV906F_NON_STALL_INTERRUPT` channel method at `0x20`)
//! - `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/subdev/mc/` (MC interrupt
//!   block layout per generation)
//! - Repo contracts: `submit_model.rs` (`DmaInterruptNotify`),
//!   `hw_queue_model.rs` (`HwNotification`), `present_model.rs`
//!   (`InterruptKind::{CrtcVsync, DisplayOnlyVsync}`, WDK names),
//!   `chip_arch.rs` (`ArchFamily`)
//!
//! Exact stall/nonstall vector bit indices and CPU-intr subtree
//! assignments are not pinned in the inspected open headers; the
//! snapshot words below are caller-latched register values and the
//! named bit constants are model-local assignments, documented
//! UNVERIFIED in docs/IRQ_DEMUX_MODEL.md.

#[cfg(test)]
mod tests;

use super::chip_arch::ArchFamily;
use super::display::present_model::InterruptKind;
use super::hw_queue_model::{HwNotification, HwNotificationKind};
use super::submit_model::DmaInterruptNotify;

// ---------------------------------------------------------------------------
// Pinned register offsets (dev_pmc.h gm107, dev_vm.h ga100)
// ---------------------------------------------------------------------------
pub const NV_PMC_INTR_0: u32 = 0x0000_0100;
pub const NV_PMC_INTR_EN_BASE: u32 = 0x0000_0140;
pub const NV_PMC_INTR_COUNT: u32 = 3;
pub const NV_VF_CPU_INTR_LEAF_BASE: u32 = 0x0000_1000;
pub const NV_VF_CPU_INTR_LEAF_EN_SET_BASE: u32 = 0x0000_1200;
pub const NV_VF_CPU_INTR_LEAF_COUNT: u32 = 8;
pub const NV_VF_CPU_INTR_TOP_BASE: u32 = 0x0000_1600;
pub const NV_VF_CPU_INTR_TOP_EN_SET: u32 = 0x0000_1608;
pub const NV_VF_CPU_INTR_TOP_EN_CLEAR: u32 = 0x0000_1610;
pub const NV_VF_CPU_INTR_TOP_SUBTREES: u32 = 64;
/// `NV906F_NON_STALL_INTERRUPT` channel method offset (cl906f.h:99).
pub const NV906F_NON_STALL_INTERRUPT_METHOD: u32 = 0x20;

// ---------------------------------------------------------------------------
// Snapshot and classification
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IrqTreeMode {
    /// Maxwell..Turing: legacy `NV_PMC_INTR_0` top-level word plus
    /// per-engine stall/nonstall subwords.
    LegacyPmc,
    /// Ampere+: CPU-interrupt tree (per-leaf/top words) / MSI-X vectors.
    ModernCpuIntr,
}

impl IrqTreeMode {
    pub const fn for_arch(arch: ArchFamily) -> Self {
        match arch {
            ArchFamily::Ampere
            | ArchFamily::Hopper
            | ArchFamily::Ada
            | ArchFamily::Blackwell1
            | ArchFamily::Blackwell2
            | ArchFamily::Rubin => Self::ModernCpuIntr,
            _ => Self::LegacyPmc,
        }
    }
}

/// Model-local fault-word bit assignments. The exact hardware bit
/// indices inside hub/MMU fault registers are UNVERIFIED (see doc);
/// the snapshot carries the latched word so a KMD-side REA can remap.
pub const FAULT_MMU_BIT: u32 = 1 << 0;
pub const FAULT_PBDMA_BIT: u32 = 1 << 1;
/// Model-local display-word bit assignments (UNVERIFIED indices).
pub const DISPLAY_VSYNC_BIT: u32 = 1 << 0;
pub const DISPLAY_HPD_BIT: u32 = 1 << 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct IrqSnapshot {
    /// Latched `NV_PMC_INTR_0` (legacy) / top pending word.
    pub pmc_or_top_mask: u32,
    /// Latched stall vector word.
    pub stall_mask: u32,
    /// Latched nonstall vector word.
    pub nonstall_mask: u32,
    /// Display interrupt word (vsync/HPD bits, model-local).
    pub display_mask: u32,
    /// Hub/MMU fault word (model-local bits above).
    pub fault_mask: u32,
    pub gsp_msgq_doorbell: bool,
    pub timer_rollover: bool,
    /// Routing context for completion adapters.
    pub node_ordinal: u16,
    pub engine_ordinal: u16,
    pub fence_id: u64,
}

impl IrqSnapshot {
    pub const fn empty() -> Self {
        Self {
            pmc_or_top_mask: 0,
            stall_mask: 0,
            nonstall_mask: 0,
            display_mask: 0,
            fault_mask: 0,
            gsp_msgq_doorbell: false,
            timer_rollover: false,
            node_ordinal: 0,
            engine_ordinal: 0,
            fence_id: 0,
        }
    }

    pub const fn is_empty(self) -> bool {
        self.pmc_or_top_mask == 0
            && self.stall_mask == 0
            && self.nonstall_mask == 0
            && self.display_mask == 0
            && self.fault_mask == 0
            && !self.gsp_msgq_doorbell
            && !self.timer_rollover
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IrqWorkEvent {
    NonstallNotify {
        mask: u32,
        node_ordinal: u16,
        engine_ordinal: u16,
        fence_id: u64,
    },
    PbdmaFault {
        mask: u32,
    },
    MmuFault {
        mask: u32,
    },
    DisplayVblank,
    DisplayHpd,
    GspMsgqDoorbell,
    TimerRollover,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IrqClaim {
    Claimed,
    NotOurs,
}

pub const MAX_EVENTS_PER_SNAPSHOT: usize = 7;

/// Classify one latched snapshot into typed work events in fixed
/// priority order (faults, PB_DMA stall, nonstall notify, display,
/// GSP message queue, timer). An empty snapshot is spurious/foreign
/// and claims nothing.
pub fn classify(
    snapshot: &IrqSnapshot,
) -> (
    IrqClaim,
    [Option<IrqWorkEvent>; MAX_EVENTS_PER_SNAPSHOT],
    usize,
) {
    let mut events = [None; MAX_EVENTS_PER_SNAPSHOT];
    let mut count = 0usize;
    let mut push = |event: IrqWorkEvent| {
        if let Some(slot) = events.get_mut(count) {
            *slot = Some(event);
            count += 1;
        }
    };
    if snapshot.fault_mask & FAULT_MMU_BIT != 0 {
        push(IrqWorkEvent::MmuFault {
            mask: snapshot.fault_mask & FAULT_MMU_BIT,
        });
    }
    if snapshot.fault_mask & FAULT_PBDMA_BIT != 0 || snapshot.stall_mask != 0 {
        push(IrqWorkEvent::PbdmaFault {
            mask: (snapshot.fault_mask & FAULT_PBDMA_BIT) | snapshot.stall_mask,
        });
    }
    if snapshot.nonstall_mask != 0 || snapshot.pmc_or_top_mask != 0 {
        push(IrqWorkEvent::NonstallNotify {
            mask: snapshot.nonstall_mask | snapshot.pmc_or_top_mask,
            node_ordinal: snapshot.node_ordinal,
            engine_ordinal: snapshot.engine_ordinal,
            fence_id: snapshot.fence_id,
        });
    }
    if snapshot.display_mask & DISPLAY_VSYNC_BIT != 0 {
        push(IrqWorkEvent::DisplayVblank);
    }
    if snapshot.display_mask & DISPLAY_HPD_BIT != 0 {
        push(IrqWorkEvent::DisplayHpd);
    }
    if snapshot.gsp_msgq_doorbell {
        push(IrqWorkEvent::GspMsgqDoorbell);
    }
    if snapshot.timer_rollover {
        push(IrqWorkEvent::TimerRollover);
    }
    let claim = if count == 0 {
        IrqClaim::NotOurs
    } else {
        IrqClaim::Claimed
    };
    (claim, events, count)
}

// ---------------------------------------------------------------------------
// Bounded ISR -> DPC ring (single-producer/single-consumer semantics;
// methods are called from the model caller simulating ISR then DPC)
// ---------------------------------------------------------------------------
pub const IRQ_RING_CAP: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IrqEnqueueOutcome {
    pub claim: IrqClaim,
    pub enqueued: usize,
    pub dropped_now: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IrqRing {
    events: [Option<IrqWorkEvent>; IRQ_RING_CAP],
    head: usize,
    tail: usize,
    len: usize,
    dropped_events: u64,
}

impl IrqRing {
    pub const fn new() -> Self {
        Self {
            events: [None; IRQ_RING_CAP],
            head: 0,
            tail: 0,
            len: 0,
            dropped_events: 0,
        }
    }

    /// ISR-side entry point: classify the snapshot and enqueue every
    /// resulting event. When the ring is full, excess events are
    /// counted in the sticky `dropped_events` counter instead of
    /// blocking, allocating, or panicking.
    pub fn enqueue_from_isr(&mut self, snapshot: &IrqSnapshot) -> IrqEnqueueOutcome {
        let (claim, events, count) = classify(snapshot);
        let mut enqueued = 0usize;
        let mut dropped_now = 0usize;
        for event in events.iter().take(count).flatten() {
            if self.len >= IRQ_RING_CAP {
                self.dropped_events = self.dropped_events.saturating_add(1);
                dropped_now += 1;
                continue;
            }
            if let Some(slot) = self.events.get_mut(self.head) {
                *slot = Some(*event);
            }
            self.head = (self.head + 1) % IRQ_RING_CAP;
            self.len += 1;
            enqueued += 1;
        }
        IrqEnqueueOutcome {
            claim,
            enqueued,
            dropped_now,
        }
    }

    /// DPC-side dequeue in FIFO order.
    pub fn dequeue_dpc(&mut self) -> Option<IrqWorkEvent> {
        if self.len == 0 {
            return None;
        }
        let event = self.events.get(self.tail).copied().flatten();
        if let Some(slot) = self.events.get_mut(self.tail) {
            *slot = None;
        }
        self.tail = (self.tail + 1) % IRQ_RING_CAP;
        self.len -= 1;
        event
    }

    pub const fn len(&self) -> usize {
        self.len
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub const fn is_full(&self) -> bool {
        self.len >= IRQ_RING_CAP
    }

    /// Sticky count of events dropped on ring overflow (never cleared
    /// by dequeue; only diagnostic resets by constructing a new ring).
    pub const fn dropped_events(&self) -> u64 {
        self.dropped_events
    }
}

impl Default for IrqRing {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// ControlInterrupt mask state machine and ack/rearm steps
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlInterruptKind {
    Vsync,
    DisplayOnly,
    Nonstall,
    Fences,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ControlInterruptState {
    vsync: bool,
    display_only: bool,
    nonstall: bool,
    fences: bool,
}

impl ControlInterruptState {
    pub const fn new() -> Self {
        Self {
            vsync: false,
            display_only: false,
            nonstall: false,
            fences: false,
        }
    }

    pub fn control(&mut self, kind: ControlInterruptKind, enable: bool) {
        match kind {
            ControlInterruptKind::Vsync => self.vsync = enable,
            ControlInterruptKind::DisplayOnly => self.display_only = enable,
            ControlInterruptKind::Nonstall => self.nonstall = enable,
            ControlInterruptKind::Fences => self.fences = enable,
        }
    }

    pub const fn enabled(&self, kind: ControlInterruptKind) -> bool {
        match kind {
            ControlInterruptKind::Vsync => self.vsync,
            ControlInterruptKind::DisplayOnly => self.display_only,
            ControlInterruptKind::Nonstall => self.nonstall,
            ControlInterruptKind::Fences => self.fences,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AckRegister {
    /// Legacy top-level pending word (`NV_PMC_INTR_0`).
    PmcIntr0,
    /// Legacy top-level enable word (`NV_PMC_INTR_EN(0)`).
    PmcIntrEn0,
    /// Modern leaf pending base (`NV_VF_CPU_INTR_LEAF(0)`).
    CpuIntrLeafBase,
    /// Modern top pending base (`NV_VF_CPU_INTR_TOP(0)`).
    CpuIntrTopBase,
}

impl AckRegister {
    /// Register offset; subtree/leaf selection beyond the base is
    /// UNVERIFIED in the inspected headers and stays caller-side.
    pub const fn offset(self) -> u32 {
        match self {
            Self::PmcIntr0 => NV_PMC_INTR_0,
            Self::PmcIntrEn0 => NV_PMC_INTR_EN_BASE,
            Self::CpuIntrLeafBase => NV_VF_CPU_INTR_LEAF_BASE,
            Self::CpuIntrTopBase => NV_VF_CPU_INTR_TOP_BASE,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AckStep {
    pub register: AckRegister,
    pub clear_mask: u32,
}

pub const MAX_ACK_STEPS: usize = 4;

/// Acknowledgment/rearm write sequence for one claimed snapshot:
/// clear latched pending bits in the mode's top/leaf registers.
/// Display vsync acknowledgment is gated by the Vsync/DisplayOnly
/// control state, nonstall acknowledgment by Nonstall/Fences, and
/// fault acknowledgment is unconditional (faults are not masked by
/// `ControlInterrupt` kinds in this model).
pub fn ack_and_rearm_steps(
    mode: IrqTreeMode,
    state: &ControlInterruptState,
    snapshot: &IrqSnapshot,
) -> ([Option<AckStep>; MAX_ACK_STEPS], usize) {
    let (claim, _, _) = classify(snapshot);
    let mut steps = [None; MAX_ACK_STEPS];
    let mut count = 0usize;
    if claim == IrqClaim::NotOurs {
        return (steps, 0);
    }
    let mut push = |step: AckStep| {
        if let Some(slot) = steps.get_mut(count) {
            *slot = Some(step);
            count += 1;
        }
    };
    match mode {
        IrqTreeMode::LegacyPmc => {
            if snapshot.pmc_or_top_mask != 0 {
                push(AckStep {
                    register: AckRegister::PmcIntr0,
                    clear_mask: snapshot.pmc_or_top_mask,
                });
            }
        }
        IrqTreeMode::ModernCpuIntr => {
            if snapshot.stall_mask != 0 || snapshot.fault_mask != 0 {
                push(AckStep {
                    register: AckRegister::CpuIntrLeafBase,
                    clear_mask: snapshot.stall_mask | snapshot.fault_mask,
                });
            }
            let nonstall_gated = state.enabled(ControlInterruptKind::Nonstall)
                || state.enabled(ControlInterruptKind::Fences);
            if snapshot.nonstall_mask != 0 && nonstall_gated {
                push(AckStep {
                    register: AckRegister::CpuIntrTopBase,
                    clear_mask: snapshot.nonstall_mask,
                });
            }
        }
    }
    if snapshot.display_mask != 0
        && (state.enabled(ControlInterruptKind::Vsync)
            || state.enabled(ControlInterruptKind::DisplayOnly))
    {
        let register = match mode {
            IrqTreeMode::LegacyPmc => AckRegister::PmcIntr0,
            IrqTreeMode::ModernCpuIntr => AckRegister::CpuIntrTopBase,
        };
        push(AckStep {
            register,
            clear_mask: snapshot.display_mask,
        });
    }
    (steps, count)
}

// ---------------------------------------------------------------------------
// Read-only routing adapters into sibling models
// ---------------------------------------------------------------------------
impl IrqWorkEvent {
    /// `submit_model` seam: nonstall completion becomes a DMA-completed
    /// interrupt notification; all other events map to `None` here.
    pub const fn to_submit_notify(self) -> Option<DmaInterruptNotify> {
        match self {
            Self::NonstallNotify {
                node_ordinal,
                engine_ordinal,
                fence_id,
                ..
            } => Some(DmaInterruptNotify::DmaCompleted {
                node_ordinal,
                engine_ordinal,
                fence_id,
            }),
            _ => None,
        }
    }

    /// `hw_queue_model` seam: nonstall completion becomes a
    /// DMA-completed hardware-queue notification.
    pub const fn to_hw_notification(self, queue_handle: u32) -> Option<HwNotification> {
        match self {
            Self::NonstallNotify { fence_id, .. } => Some(HwNotification {
                kind: HwNotificationKind::DmaCompleted,
                queue_handle,
                fence_id,
            }),
            _ => None,
        }
    }

    /// `present_model` seam: vblank becomes the CRTC vsync interrupt
    /// kind; HPD and all other events have no present-model mapping.
    pub const fn to_present_interrupt(self) -> Option<InterruptKind> {
        match self {
            Self::DisplayVblank => Some(InterruptKind::CrtcVsync),
            _ => None,
        }
    }
}
