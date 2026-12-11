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

// ---------------------------------------------------------------------------
// GA10x (DISP v04.01) head-timing (vblank) interrupt layer
// ---------------------------------------------------------------------------
//
// Clean-room provenance (open sources only):
// - `open-gpu-kernel-modules/src/common/inc/swref/published/disp/v03_00/dev_disp.h:217-247`
//   (`NV_PDISP_FE_RM_INTR_DISPATCH` at `0x611EC0`, per-head `HEAD_TIMING(i)`
//   pending bit `i`; `NV_PDISP_FE_RM_INTR_STAT_HEAD_TIMING(i)` at
//   `0x611C00 + 4*i` with `LAST_DATA` bit 1 / `VBLANK` bit 2 /
//   `RG_LINE_A` bit 5 / `RG_LINE_B` bit 6; `NV_PDISP_FE_EVT_STAT_HEAD_TIMING(i)`
//   at `0x611800 + 4*i`, write-`1`-to-clear, `RESET = 0x1` per bit)
// - `open-gpu-kernel-modules/src/common/inc/swref/published/disp/v04_01/dev_disp.h:46-57`
//   (GA10x disp generation: same STAT `0x611C00` / EVT `0x611800` bases,
//   8 heads, 6 RG semaphores at EVT bits `16+i`)
// - `open-gpu-kernel-modules/src/common/inc/swref/published/disp/v04_00/dev_disp.h:31-40`
//   (`NV_PDISP_FE_CORE_HEAD_STATE(i)` at `0x612078 + 2048*i`,
//   `OPERATING_MODE` bits `9:8` with `AWAKE = 0x2`;
//   `NV_PDISP_FE_RM_INTR_EN_HEAD_TIMING(i)` at `0x611D80 + 4*i`,
//   `LAST_DATA` enable bit 1)
// - `open-gpu-kernel-modules/src/nvidia/generated/g_kernel_head_nvoc.c`
//   (GA102..GA107 dispatch to DISPv0401; `kheadReadPendingVblank` and
//   `kheadReadPendingRgLineIntr` resolve to the `_v03_00` register
//   implementation on every non-zero disp generation, so the v03
//   offsets above apply to GA104; `kheadResetPendingVblank` resolves
//   to `kheadResetPendingLastData`, i.e. write `LAST_DATA RESET` to
//   the per-head EVT word; enable read/write resolve to `_v04_00`)
// - `open-gpu-kernel-modules/src/nvidia/src/kernel/gpu/disp/arch/v03/kern_disp_0300.c:434-540`
//   (pending-read order: DISPATCH head bit first, then STAT word;
//   `LAST_DATA` pending is the vblank predicate, `VBLANK` bit only
//   when panel replay is enabled; ack overwrites the EVT word with
//   the single `RESET` bit)
// - `open-gpu-kernel-modules/src/nvidia/inc/kernel/gpu/intr/engine_idx.h:41,154,168`
//   (`MC_ENGINE_IDX_DISP = 2`, `MC_ENGINE_IDX_DISP_GSP = 169`,
//   `MC_ENGINE_IDX_DISP_LOW = 181`)
// - `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/engine/disp/tu102.c:119-180`
//   ("The GSP-RM display path leaves head-timing (vblank) interrupts
//   and their enables to us"; `vblank_get`: ack `0x2` to
//   `0x611800 + 4*head` then set bit 1 of `0x611D80 + 4*head`;
//   `vblank_put`: clear bit 1; `tu102_disp_intr`: DISPATCH `0x611EC0`
//   low 8 bits, per-head STAT `0x611C00 + 4*head` bit 1, ack `0x2`)
// - `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/engine/disp/ga102.c:147-165`
//   (GA102 under GSP-RM uses `.gsp.intr = tu102_disp_intr` and
//   `.gsp.head = tu102_gsp_head`, i.e. the host owns the registers
//   above even when GSP-RM owns the rest of display)
// - `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/subdev/gsp/rm/r535/disp.c`
//   (`nvkm_gsp_intr_stall` + `nvkm_inth_add` route the head-timing
//   vector as a host stall interrupt; HPD/`DP_IRQ` arrive instead as
//   RM device events `NV2080_NOTIFIERS_HOTPLUG = 1` / `DP_IRQ = 7`)
// - `open-gpu-kernel-modules/src/nvidia-modeset/.../nvkms-evo3.c`
//   `EvoSetupVBlankRgSemaphoreInterruptC6` (Ampere RG release
//   semaphore `NVKMS_VBLANK_INTR_SEMAPHORE_INDEX = 5` of 6 per head,
//   `WRITE_AWAKEN` + `CONTINUOUS` at a raster line; the AWAKEN feeds
//   the `NVC370_NOTIFIERS_RG_SEM_NOTIFICATION` RM event consumed by
//   `RgVBlankCallback` in `nvkms-rm.c`)
//
// Display generations other than DISP v04.xx (notably v05, whose
// enable register moves to `NV_PDISP_FE_RM_INTR_EN1_HEAD_TIMING` at
// `0x611EF0`) are NOT covered by the constants below; callers must
// select them by architecture first.

/// `NV_PDISP_FE_RM_INTR_DISPATCH` (read-only head summary).
pub const NV_PDISP_FE_RM_INTR_DISPATCH: u32 = 0x0061_1EC0;
/// `NV_PDISP_FE_RM_INTR_STAT_HEAD_TIMING` base (read-only, stride 4).
pub const NV_PDISP_FE_RM_INTR_STAT_HEAD_TIMING_BASE: u32 = 0x0061_1C00;
/// `NV_PDISP_FE_EVT_STAT_HEAD_TIMING` base (write-1-to-clear, stride 4).
pub const NV_PDISP_FE_EVT_STAT_HEAD_TIMING_BASE: u32 = 0x0061_1800;
/// `NV_PDISP_FE_RM_INTR_EN_HEAD_TIMING` base (read/write, stride 4).
pub const NV_PDISP_FE_RM_INTR_EN_HEAD_TIMING_BASE: u32 = 0x0061_1D80;
/// `NV_PDISP_FE_CORE_HEAD_STATE` base (read-only, stride 2048).
pub const NV_PDISP_FE_CORE_HEAD_STATE_BASE: u32 = 0x0061_2078;
/// Stride of the per-head STAT/EVT/EN words.
pub const PDISP_HEAD_TIMING_STRIDE: u32 = 4;
/// Stride of the per-head CORE state words.
pub const PDISP_HEAD_STATE_STRIDE: u32 = 2048;
/// Heads covered by the DISPATCH/STAT/EVT words (`__SIZE_1 = 8`).
pub const MAX_DISP_TIMING_HEADS: usize = 8;
/// RG semaphores per head (`NVKMS_MAX_RG_SEMAPHORES_PER_HEAD = 6`).
pub const MAX_RG_SEMAPHORES_PER_HEAD: usize = 6;
/// Semaphore index nvkms dedicates to the vblank interrupt
/// (`NVKMS_VBLANK_INTR_SEMAPHORE_INDEX = 6 - 1`).
pub const VBLANK_INTR_SEMAPHORE_INDEX: usize = 5;

/// STAT/EVT `LAST_DATA` bit: the vblank predicate / ack bit.
pub const PDISP_LAST_DATA_BIT: u32 = 1;
/// EVT/STAT `VBLANK` bit: vblank predicate only with panel replay.
pub const PDISP_VBLANK_BIT: u32 = 2;
/// STAT/EVT `RG_LINE_A` bit.
pub const PDISP_RG_LINE_A_BIT: u32 = 5;
/// STAT/EVT `RG_LINE_B` bit.
pub const PDISP_RG_LINE_B_BIT: u32 = 6;
/// `OPERATING_MODE` field shift inside `FE_CORE_HEAD_STATE`.
pub const PDISP_HEAD_STATE_MODE_SHIFT: u32 = 8;
/// `OPERATING_MODE == AWAKE`: the head is driving a display.
pub const PDISP_HEAD_STATE_AWAKE: u32 = 2;

/// MC engine index of the display interrupt class.
pub const MC_ENGINE_IDX_DISP: u16 = 2;
/// MC engine index of the GSP-side display interrupt class.
pub const MC_ENGINE_IDX_DISP_GSP: u16 = 169;
/// MC engine index of the low-latency display interrupt line.
pub const MC_ENGINE_IDX_DISP_LOW: u16 = 181;

// ---------------------------------------------------------------------------
// Display-IRQ ownership: host-direct PDISP vs GSP-RM-event fallback
// ---------------------------------------------------------------------------
//
// Clean-room provenance (open sources only):
// - GSP-RM leaves head-timing to the host: nouveau
//   `nvkm/engine/disp/tu102.c` ("leaves head-timing (vblank)
//   interrupts and their enables to us"), `.gsp.intr` / `.gsp.head`
//   bindings in `tu102.c:307-322` (Turing), `ga102.c:147-165`
//   (GA102..GA107, GH100, AD102..AD107 via `ga102_disp_new` in
//   `nvkm/engine/device/base.c`), and `gb202.c:173-190` (Blackwell,
//   low-latency instance 1).
// - RM-event fallback shape: `class/clc370_notification.h:35-36`
//   (`NVC370_NOTIFIERS_RG_SEM_NOTIFICATION = BEGIN + 0`,
//   `WIN_SEM = RG_SEM + 1`, with `NV5070_NOTIFIERS_MAXCOUNT = 1`
//   from `class/cl5070_notification.h:33`, so the values are 1/2),
//   `ctrl/ctrlc370/ctrlc370event.h:43-100`
//   (`NVC370_RG_SEM_NOTIFICATION_PARAMS { headId, rgSemId }`,
//   `NVC370_CTRL_CMD_EVENT_SET_NOTIFICATION = 0xc3700901`, params
//   inherited from `NV0073_CTRL_CMD_EVENT_SET_NOTIFICATION =
//   0x730301` in `ctrl/ctrl0073/ctrl0073event.h:96-110` with
//   `DISABLE/SINGLE/REPEAT = 0/1/2`), `class/cl2080_notification.h`
//   (`NV2080_NOTIFIERS_HOTPLUG = 1`, `DP_IRQ = 7`).
// - Fallback consumption: nvkms `nvRmRegisterRgInterruptCallback`
//   + `RgVBlankCallback`/`RgVBlankDeferredWork` in
//   `nvidia-modeset/src/nvkms-rm.c` (cross-head event, keep only
//   `rgSemId == NVKMS_VBLANK_INTR_SEMAPHORE_INDEX`, route hwHead
//   to apiHead, read the timestamp from RG semaphore memory).
//
// Honest decision for GA104 under GSP-RM: `HostDirectPdisp`. The
// GSP-RM-event path is modeled (decodable, testable) but NOT
// selected for any shipped chip: no open source shows the GSP
// message-queue event delivery a third-party KMD would need
// (OQ-1 in `docs/VBLANK_HW_PATH.md`). Selecting it requires both
// new open evidence and a proved queue decode.

/// `NVC370_NOTIFIERS_RG_SEM_NOTIFICATION` (BEGIN + 0 = 1).
pub const NVC370_NOTIFIERS_RG_SEM_NOTIFICATION: u32 = 1;
/// `NVC370_NOTIFIERS_WIN_SEM_NOTIFICATION` (RG_SEM + 1 = 2).
pub const NVC370_NOTIFIERS_WIN_SEM_NOTIFICATION: u32 = 2;
/// `NVC370_CTRL_CMD_EVENT_SET_NOTIFICATION`.
pub const NVC370_CTRL_CMD_EVENT_SET_NOTIFICATION: u32 = 0xc370_0901;
/// `NV0073_CTRL_CMD_EVENT_SET_NOTIFICATION` (generic base).
pub const NV0073_CTRL_CMD_EVENT_SET_NOTIFICATION: u32 = 0x0073_0301;
/// Event-notification actions (`*_DISABLE/SINGLE/REPEAT`).
pub const RM_EVENT_ACTION_DISABLE: u32 = 0;
pub const RM_EVENT_ACTION_SINGLE: u32 = 1;
pub const RM_EVENT_ACTION_REPEAT: u32 = 2;
/// `NV2080_NOTIFIERS_HOTPLUG` (RM device event, nouveau `r535_disp`).
pub const NV2080_NOTIFIERS_HOTPLUG: u32 = 1;
/// `NV2080_NOTIFIERS_DP_IRQ` (RM device event, nouveau `r535_disp`).
pub const NV2080_NOTIFIERS_DP_IRQ: u32 = 7;

/// Who services the display head-timing interrupt on this chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayIrqOwnership {
    /// Power-on state: no notify path is admissible until ownership
    /// is resolved (fail-closed).
    Unknown,
    /// The host ISR owns the PDISP head-timing words (latch
    /// DISPATCH/STAT, ack EVT, enable EN) even when GSP-RM owns the
    /// rest of display. This is the GA104 verdict.
    HostDirectPdisp,
    /// The firmware owns the head-timing interrupt; the host learns
    /// of vblank only through RM event notifications drained from
    /// the GSP message queue. Modeled but not selected for any
    /// shipped chip (see OQ-1).
    GspRmEvents,
}

/// Honest per-architecture ownership from open code. Turing,
/// Ampere, Ada, and Blackwell resolve to `HostDirectPdisp` via the
/// nouveau GSP head-timing bindings above; Maxwell..Volta predate
/// GSP-RM, so the host trivially owns the interrupt. Hopper and
/// Rubin resolve to `Unknown`: no open display-ownership evidence
/// was surveyed for them, and guessing would invent a notify path.
pub const fn resolve_ownership(arch: ArchFamily) -> DisplayIrqOwnership {
    match arch {
        ArchFamily::Maxwell1
        | ArchFamily::Maxwell2
        | ArchFamily::Pascal
        | ArchFamily::Volta
        | ArchFamily::Turing
        | ArchFamily::Ampere
        | ArchFamily::Ada
        | ArchFamily::Blackwell1
        | ArchFamily::Blackwell2 => DisplayIrqOwnership::HostDirectPdisp,
        ArchFamily::Hopper | ArchFamily::Rubin => DisplayIrqOwnership::Unknown,
    }
}

/// One drained `NVC370_NOTIFIERS_RG_SEM_NOTIFICATION` event payload
/// (`NVC370_RG_SEM_NOTIFICATION_PARAMS { headId, rgSemId }`). The
/// KMD obtains these by draining the GSP message queue after its
/// doorbell MSI-X; this struct is only the decoded payload, never
/// the queue format (OQ-1: UNVERIFIED).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RmVblankEvent {
    pub head_id: u32,
    pub rg_sem_id: u32,
}

impl RmVblankEvent {
    pub const fn new(head_id: u32, rg_sem_id: u32) -> Self {
        Self { head_id, rg_sem_id }
    }
}

/// Fallback decode: an RM vblank event names a head vblank only
/// when its semaphore index is the dedicated vblank-interrupt
/// semaphore (`rgSemId == VBLANK_INTR_SEMAPHORE_INDEX`, mirroring
/// nvkms `RgVBlankDeferredWork`) and its head id addresses the
/// DISPATCH word. Any other event (window semaphores, other RG
/// semaphores, out-of-range heads) maps to `None`: it is real
/// firmware traffic, but not a vblank.
pub const fn classify_rm_vblank_event(event: RmVblankEvent) -> Option<u8> {
    if event.rg_sem_id != VBLANK_INTR_SEMAPHORE_INDEX as u32 {
        return None;
    }
    if event.head_id >= MAX_DISP_TIMING_HEADS as u32 {
        return None;
    }
    Some(event.head_id as u8)
}

/// Ownership-gated event router: the single choke point between the
/// two interrupt sources and the ISR ring. A source whose ownership
/// does not match the resolved ownership is shed and counted
/// (sticky), never notified: under `HostDirectPdisp` (GA104) RM
/// events can never become vblanks, and under `GspRmEvents`
/// host-latched PDISP words can never become vblanks. `Unknown`
/// sheds both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayIrqRouter {
    ownership: DisplayIrqOwnership,
    dropped_host_events: u64,
    dropped_rm_events: u64,
}

impl DisplayIrqRouter {
    pub const fn new(ownership: DisplayIrqOwnership) -> Self {
        Self {
            ownership,
            dropped_host_events: 0,
            dropped_rm_events: 0,
        }
    }

    pub const fn for_arch(arch: ArchFamily) -> Self {
        Self::new(resolve_ownership(arch))
    }

    pub const fn ownership(&self) -> DisplayIrqOwnership {
        self.ownership
    }

    pub const fn dropped_host_events(&self) -> u64 {
        self.dropped_host_events
    }

    pub const fn dropped_rm_events(&self) -> u64 {
        self.dropped_rm_events
    }

    /// Route one host-decoded head-timing head. Admissible only
    /// under `HostDirectPdisp`.
    pub fn route_host_timing(&mut self, head: u8) -> Option<IrqWorkEvent> {
        if self.ownership != DisplayIrqOwnership::HostDirectPdisp {
            self.dropped_host_events = self.dropped_host_events.saturating_add(1);
            return None;
        }
        if (head as usize) >= MAX_DISP_TIMING_HEADS {
            self.dropped_host_events = self.dropped_host_events.saturating_add(1);
            return None;
        }
        Some(IrqWorkEvent::DisplayHeadVblank { head })
    }

    /// Route one drained RM vblank event. Admissible only under
    /// `GspRmEvents`, and only when the event decodes as a vblank
    /// (see `classify_rm_vblank_event`).
    pub fn route_rm_event(&mut self, event: RmVblankEvent) -> Option<IrqWorkEvent> {
        if self.ownership != DisplayIrqOwnership::GspRmEvents {
            self.dropped_rm_events = self.dropped_rm_events.saturating_add(1);
            return None;
        }
        match classify_rm_vblank_event(event) {
            Some(head) => Some(IrqWorkEvent::DisplayHeadVblank { head }),
            None => {
                self.dropped_rm_events = self.dropped_rm_events.saturating_add(1);
                None
            }
        }
    }
}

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
    /// Head-timing vblank decoded from latched PDISP words (DISPATCH +
    /// per-head STAT). Unlike `DisplayVblank` (model-local display bit),
    /// this carries the head the hardware reported, so the DPC side can
    /// map it to a VidPn source and ack exactly that head's EVT word.
    DisplayHeadVblank {
        head: u8,
    },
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
// Head-timing snapshot decode and ack (pure halves of the ISR fast path)
// ---------------------------------------------------------------------------

/// Per-head STAT/EN/EVT/STATE register offsets. `None` for heads the
/// DISPATCH word cannot address (`>= MAX_DISP_TIMING_HEADS`).
pub const fn pdisp_stat_offset(head: u8) -> Option<u32> {
    if (head as usize) >= MAX_DISP_TIMING_HEADS {
        return None;
    }
    Some(NV_PDISP_FE_RM_INTR_STAT_HEAD_TIMING_BASE + (head as u32) * PDISP_HEAD_TIMING_STRIDE)
}

/// Write-1-to-clear EVT offset for one head.
pub const fn pdisp_evt_offset(head: u8) -> Option<u32> {
    if (head as usize) >= MAX_DISP_TIMING_HEADS {
        return None;
    }
    Some(NV_PDISP_FE_EVT_STAT_HEAD_TIMING_BASE + (head as u32) * PDISP_HEAD_TIMING_STRIDE)
}

/// Interrupt-enable word offset for one head.
pub const fn pdisp_enable_offset(head: u8) -> Option<u32> {
    if (head as usize) >= MAX_DISP_TIMING_HEADS {
        return None;
    }
    Some(NV_PDISP_FE_RM_INTR_EN_HEAD_TIMING_BASE + (head as u32) * PDISP_HEAD_TIMING_STRIDE)
}

/// Core head-state word offset for one head.
pub const fn pdisp_head_state_offset(head: u8) -> Option<u32> {
    if (head as usize) >= MAX_DISP_TIMING_HEADS {
        return None;
    }
    Some(NV_PDISP_FE_CORE_HEAD_STATE_BASE + (head as u32) * PDISP_HEAD_STATE_STRIDE)
}

/// `true` when a latched `FE_CORE_HEAD_STATE` word reports the head
/// driving a display (`OPERATING_MODE == AWAKE`; mirrors
/// `kheadGetDisplayInitialized_KERNEL`, v04_00).
pub const fn head_state_is_awake(core_head_state: u32) -> bool {
    ((core_head_state >> PDISP_HEAD_STATE_MODE_SHIFT) & 0x3) == PDISP_HEAD_STATE_AWAKE
}

/// Caller-latched PDISP head-timing words: the DISPATCH summary plus
/// one STAT word per timing head. The KMD latches DISPATCH first and
/// only the STAT words whose DISPATCH bit is set (mirroring
/// `kheadReadPendingVblank_v03_00` / `tu102_disp_intr`); unlatched
/// slots must read back as zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeadTimingSnapshot {
    pub dispatch: u32,
    pub stat: [u32; MAX_DISP_TIMING_HEADS],
}

impl HeadTimingSnapshot {
    pub const fn empty() -> Self {
        Self {
            dispatch: 0,
            stat: [0; MAX_DISP_TIMING_HEADS],
        }
    }

    pub const fn is_empty(self) -> bool {
        self.dispatch == 0
    }
}

/// Decode one head-timing snapshot into head-carrying vblank events.
///
/// Mirrors `kheadReadPendingVblank_v03_00`: a head counts as vblank
/// only when BOTH its DISPATCH bit and its STAT `LAST_DATA` bit are
/// pending (STAT `VBLANK` bit instead when `panel_replay` is set, as
/// in the open implementation). A STAT word with no DISPATCH bit is
/// stale/torn and ignored; a DISPATCH bit with no STAT predicate is
/// a different head-timing sub-event (RG line, RG semaphore) and is
/// ignored here. Heads arrive in ascending order; at most one event
/// per head. An empty decode claims nothing (spurious/foreign).
pub fn classify_head_timing(
    snapshot: &HeadTimingSnapshot,
    panel_replay: bool,
) -> (
    IrqClaim,
    [Option<IrqWorkEvent>; MAX_DISP_TIMING_HEADS],
    usize,
) {
    let mut events = [None; MAX_DISP_TIMING_HEADS];
    let mut count = 0usize;
    let predicate: u32 = if panel_replay {
        1 << PDISP_VBLANK_BIT
    } else {
        1 << PDISP_LAST_DATA_BIT
    };
    let mut head = 0usize;
    while head < MAX_DISP_TIMING_HEADS {
        let dispatch_pending = (snapshot.dispatch >> head) & 1 == 1;
        let stat_pending = match snapshot.stat.get(head) {
            Some(word) => *word & predicate != 0,
            None => false,
        };
        if dispatch_pending && stat_pending {
            if let (Some(slot), Ok(head_u8)) = (events.get_mut(count), u8::try_from(head)) {
                *slot = Some(IrqWorkEvent::DisplayHeadVblank { head: head_u8 });
                count += 1;
            }
        }
        head += 1;
    }
    let claim = if count == 0 {
        IrqClaim::NotOurs
    } else {
        IrqClaim::Claimed
    };
    (claim, events, count)
}

/// One head-timing ack: overwrite the head's EVT word with the single
/// `LAST_DATA RESET` bit (`0x2`), mirroring
/// `kheadResetPendingLastData_v03_00` and nouveau's
/// `tu102_disp_intr_head_timing`. The EVT words are write-1-to-clear,
/// so no read-modify-write is needed and no sibling head's bits are
/// disturbed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeadTimingAck {
    pub head: u8,
    pub evt_offset: u32,
    pub clear_value: u32,
}

/// Ack descriptor for one decoded head. `None` for heads outside the
/// DISPATCH word (fail-closed: the KMD must not guess an address).
pub const fn ack_head_timing(head: u8) -> Option<HeadTimingAck> {
    match pdisp_evt_offset(head) {
        Some(evt_offset) => Some(HeadTimingAck {
            head,
            evt_offset,
            clear_value: 1 << PDISP_LAST_DATA_BIT,
        }),
        None => None,
    }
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

    /// ISR-side head-timing entry point: decode the latched PDISP
    /// words and enqueue one event per vblanking head. Overflow
    /// accounting is identical to `enqueue_from_isr` (sticky
    /// `dropped_events`, never a panic): under an interrupt storm the
    /// ring sheds whole vblanks instead of wedging the ISR.
    pub fn enqueue_head_timing(
        &mut self,
        snapshot: &HeadTimingSnapshot,
        panel_replay: bool,
    ) -> IrqEnqueueOutcome {
        let (claim, events, count) = classify_head_timing(snapshot, panel_replay);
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
            Self::DisplayVblank | Self::DisplayHeadVblank { .. } => Some(InterruptKind::CrtcVsync),
            _ => None,
        }
    }

    /// `vblank_notify_model` seam: the hardware head behind a
    /// head-timing vblank. The legacy `DisplayVblank` (model-local
    /// display bit with no latched head evidence) maps to `None` so
    /// the notify chain can require real head evidence fail-closed.
    pub const fn to_vblank_head(self) -> Option<u8> {
        match self {
            Self::DisplayHeadVblank { head } => Some(head),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Vector-table fetch and leaf math (OQ-2 resolution, G5-4c)
// ---------------------------------------------------------------------------
//
// Clean-room provenance (open sources only):
// - No static vector number exists in open code by design: host RM
//   fetches `{engineIdx, pmcIntrMask, vectorStall, vectorNonStall}`
//   per engine via `NV2080_CTRL_CMD_INTERNAL_INTR_GET_KERNEL_TABLE
//   (0x20800a5c)` (`nvidia/src/kernel/gpu/intr/intr.c:1107-1144`,
//   entry struct + `MAX_TABLE_SIZE = 128` in
//   `ctrl/ctrl2080/ctrl2080internal.h:1480-1498`); nouveau GSP
//   clients do the same fetch (`nvkm/subdev/gsp/rm/r535/gsp.c:
//   r535_gsp_intr_get_table`) and translate `engineIdx` to
//   (subdev, inst), with `MC_ENGINE_IDX_DISP` -> disp inst 0 and a
//   second DISP entry -> low-latency inst 1.
// - `MC_ENGINE_IDX_DISP = 2` is stable across open RM
//   (`nvidia/inc/kernel/gpu/intr/engine_idx.h:41`) and nouveau
//   r535/r570 (`nvkm/subdev/gsp/rm/r*/nvrm/engine.h`).
//   `DISP_LOW`/`DISP_GSP` skew by RM version (181/169 in open RM
//   vs 176/165 in nouveau r570, 163 in r535); the host path looks
//   up `DISP` only, so the skew is documented, not consumed.
// - Leaf math: `NV_CTRL_INTR_GPU_VECTOR_TO_LEAF_REG(i) = i / 32`,
//   `..._BIT(i) = i % 32`, `..._SUBTREE(i) = (i / 32) / 2`,
//   `NV_INTR_VECTOR_INVALID = u32::MAX`, `NV_MAX_INTR_LEAVES = 16`
//   (`nvidia/arch/nvalloc/common/inc/dev_ctrl_defines.h:67-87`).
// - GA102 VF tree (`published/ampere/ga102/dev_vm.h:26-60`): LEAF 8 words at
//   `0x1000`, EN_SET at `0x1200`, EN_CLEAR at `0x1400`, TOP at
//   `0x1600`, TOP_EN_SET/CLEAR at `0x1608`/`0x1610`, TRIGGER at
//   `0x1640`, DOORBELL at `0x2200`. Ampere engine-stall tree is
//   leaf 6, notification tree leaf 0
//   (`nvidia/src/kernel/gpu/intr/arch/ampere/intr_ga100.c`).
// - Single-message MSI + ISR leaf scan is the proven shape:
//   nouveau enables singular MSI (`nvkm/subdev/pci/base.c:
//   pci_enable_msi`) with `msi_rearm` and scans leaf stats in
//   `nvkm_intr` (`nvkm/core/intr.c`). Multi-message MSI-X routing
//   stays OQ-W2 (narrowed).

/// `NV2080_CTRL_CMD_INTERNAL_INTR_GET_KERNEL_TABLE`.
pub const NV2080_CTRL_CMD_INTERNAL_INTR_GET_KERNEL_TABLE: u32 = 0x2080_0a5c;
/// `NV2080_CTRL_INTERNAL_INTR_MAX_TABLE_SIZE`.
pub const NV2080_CTRL_INTERNAL_INTR_MAX_TABLE_SIZE: usize = 128;
/// `NV_INTR_VECTOR_INVALID`: no vector granted for this engine.
pub const NV_INTR_VECTOR_INVALID: u32 = u32::MAX;
/// `NV_MAX_INTR_LEAVES`.
pub const NV_MAX_INTR_LEAVES: usize = 16;
/// GA102 VF leaf enable-clear base (`LEAF_EN_CLEAR`, 8 words).
pub const NV_VF_CPU_INTR_LEAF_EN_CLEAR_BASE_GA102: u32 = 0x0000_1400;
/// GA102 VF leaf software-trigger register (12-bit vector field).
pub const NV_VF_CPU_INTR_LEAF_TRIGGER_GA102: u32 = 0x0000_1640;
/// GA102 VF doorbell register.
pub const NV_VF_CPU_INTR_DOORBELL_GA102: u32 = 0x0000_2200;

/// One fetched kernel-table entry
/// (`NV2080_CTRL_INTERNAL_INTR_GET_KERNEL_TABLE_ENTRY`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IntrTableEntry {
    pub engine_idx: u16,
    pub pmc_mask: u32,
    pub vector_stall: u32,
    pub vector_nonstall: u32,
}

impl IntrTableEntry {
    pub const fn new(
        engine_idx: u16,
        pmc_mask: u32,
        vector_stall: u32,
        vector_nonstall: u32,
    ) -> Self {
        Self {
            engine_idx,
            pmc_mask,
            vector_stall,
            vector_nonstall,
        }
    }
}

/// Look up the nth stall vector granted for an engine index in a
/// fetched table (`n = 0` = first, mirroring nouveau's
/// `xlat_mc_engine_idx` inst mapping where a second DISP entry is
/// the low-latency instance). Entries carrying
/// `NV_INTR_VECTOR_INVALID` are skipped: no grant, no vector.
/// `None` when fewer than `n + 1` valid entries exist (fail-closed:
/// the KMD must not enable or claim a vector it was not granted).
pub fn find_stall_vector(entries: &[IntrTableEntry], engine_idx: u16, n: usize) -> Option<u32> {
    let mut seen = 0usize;
    let mut i = 0usize;
    while i < entries.len() {
        match entries.get(i) {
            Some(entry)
                if entry.engine_idx == engine_idx
                    && entry.vector_stall != NV_INTR_VECTOR_INVALID =>
            {
                if seen == n {
                    return Some(entry.vector_stall);
                }
                seen += 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Vector -> (leaf register, leaf bit), mirroring
/// `NV_CTRL_INTR_GPU_VECTOR_TO_LEAF_REG/BIT`. Returns `None` for
/// `NV_INTR_VECTOR_INVALID` and for vectors past the leaf array.
pub const fn vector_to_leaf(vector: u32) -> Option<(u32, u32)> {
    if vector == NV_INTR_VECTOR_INVALID {
        return None;
    }
    let reg = vector / 32;
    if reg as usize >= NV_MAX_INTR_LEAVES {
        return None;
    }
    Some((reg, vector % 32))
}

/// Vector -> subtree, mirroring
/// `NV_CTRL_INTR_GPU_VECTOR_TO_SUBTREE`.
pub const fn vector_to_subtree(vector: u32) -> Option<u32> {
    match vector_to_leaf(vector) {
        Some((reg, _)) => Some(reg / 2),
        None => None,
    }
}
