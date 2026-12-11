# GPU Interrupt / MSI-X Controller & Engine Notification/Fault Demux Model

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document describes [`irq_demux_model.rs`](../src/nvidia/src/gpu/irq_demux_model.rs) (with [`irq_demux_model/tests.rs`](../src/nvidia/src/gpu/irq_demux_model/tests.rs)), the pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free model of architecture-aware interrupt-tree snapshot decode, a bounded ISR-to-DPC ring, the WDDM `ControlInterrupt` mask state machine, and acknowledgment/rearm step generation, with read-only routing adapters into [`submit_model.rs`](../src/nvidia/src/gpu/submit_model.rs), [`hw_queue_model.rs`](../src/nvidia/src/gpu/hw_queue_model.rs), and [`present_model.rs`](../src/nvidia/src/gpu/display/present_model.rs). **[A]**

## Open Reference Provenance (`file:line`)

**[A]** Every register offset, tree shape, and seam type in `irq_demux_model.rs` is derived from open-source headers, `linux-nouveau`, public WDK contract names already recorded in the repo, and existing clean-room repo models:

- `open-gpu-kernel-modules/src/common/inc/swref/published/maxwell/gm107/dev_pmc.h:28-37` — `NV_PMC_INTR(i)` at `0x100 + 4*i` (3 instances), `NV_PMC_INTR_EN(i)` at `0x140 + 4*i`, `NV_PMC_INTR_0 = 0x100`. **[A]**
- `open-gpu-kernel-modules/src/common/inc/swref/published/ampere/ga100/dev_vm.h:26-55` — VF CPU-interrupt tree: `NV_VIRTUAL_FUNCTION_PRIV_CPU_INTR_LEAF(i)` at `0x1000 + 4*i` (8 leaves), `LEAF_EN_SET` at `0x1200`, `TOP(i)` at `0x1600 + 4*i` (64 subtrees), `TOP_EN_SET` at `0x1608`, `TOP_EN_CLEAR` at `0x1610`. **[A]**
- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/class/cl907f.h` sibling `cl906f.h:99` — `NV906F_NON_STALL_INTERRUPT` channel method offset `0x20` on the GPFIFO channel class. **[A]**
- `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/subdev/mc/` — per-generation MC interrupt block layouts (legacy PMC tree through Turing, CPU-intr tree from Ampere). **[A]**
- Repo contracts: [`submit_model.rs`](../src/nvidia/src/gpu/submit_model.rs) (`DmaInterruptNotify::DmaCompleted`), [`hw_queue_model.rs`](../src/nvidia/src/gpu/hw_queue_model.rs) (`HwNotification`, `HwNotificationKind::DmaCompleted`), [`present_model.rs`](../src/nvidia/src/gpu/display/present_model.rs) (`InterruptKind::CrtcVsync`/`DisplayOnlyVsync` WDK names and `control_interrupt` state), [`chip_arch.rs`](../src/nvidia/src/gpu/chip_arch.rs) (`ArchFamily`). **[A]**

## Interrupt-Tree Decode

**[A]** `IrqTreeMode::for_arch` selects the legacy PMC tree for Maxwell..Turing and the modern CPU-intr tree for Ampere and later. `classify` turns one latched `IrqSnapshot` (PMC/top pending word, stall word, nonstall word, display word, fault word, GSP doorbell and timer flags, plus node/engine/fence routing context) into typed `IrqWorkEvent` records in fixed priority order: `MmuFault`, `PbdmaFault`, `NonstallNotify`, `DisplayVblank`, `DisplayHpd`, `GspMsgqDoorbell`, `TimerRollover`. An empty snapshot returns `IrqClaim::NotOurs` (spurious/foreign) and produces no events. **[A]**

## GA10x Head-Timing (Vblank) Layer

**[A]** G5-4 extension, fully provenanced in `docs/VBLANK_HW_PATH.md`: GA102..GA107 are DISP v04.01, and the generated HAL table resolves their pending-vblank read to the v03 register implementation, so the pinned constants are `NV_PDISP_FE_RM_INTR_DISPATCH = 0x611EC0`, per-head STAT `0x611C00 + 4*i` (`LAST_DATA` bit 1, `VBLANK` bit 2 panel-replay only, `RG_LINE_A/B` bits 5/6), W1C EVT `0x611800 + 4*i` (ack `0x2`), enable `0x611D80 + 4*i` (bit 1), and CORE head state `0x612078 + 2048*i` (`AWAKE = 2`). `HeadTimingSnapshot` + `classify_head_timing` decode DISPATCH+STAT into head-carrying `DisplayHeadVblank{head}` events (both-bits rule, ascending heads, torn/spurious rejection); `ack_head_timing` builds the EVT ack descriptor; `IrqRing::enqueue_head_timing` is the storm-shedding ISR entry point; `to_vblank_head` exposes the head only for the head-carrying variant (fail-closed for the legacy model-local bit). MC engine indices `DISP/DISP_GSP/DISP_LOW = 2/169/181`. Nouveau proves the host owns these registers under GSP-RM (`tu102.c` / `ga102.c` GSP binding, host stall vector). Display generations other than DISP v04.xx are NOT covered by these constants. **[A]**

## ISR-to-DPC Ring

**[A]** `IrqRing` is a fixed 64-slot single-producer/single-consumer ring (`IRQ_RING_CAP`). `enqueue_from_isr` classifies and enqueues without blocking or allocating; when full, excess events increment the sticky `dropped_events` counter and are accounted in the outcome instead of panicking. `dequeue_dpc` drains in FIFO order across index wrap. **[A]**

## ControlInterrupt Mask and Acknowledgment/Rearm Steps

**[A]** `ControlInterruptState` tracks the four WDDM kinds (`Vsync`, `DisplayOnly`, `Nonstall`, `Fences`), all disabled at construction. `ack_and_rearm_steps` emits bounded clear-mask step descriptors against the pinned registers (`NV_PMC_INTR_0` legacy; CPU-intr leaf/top bases modern): display acknowledgment is gated by Vsync/DisplayOnly, nonstall acknowledgment by Nonstall/Fences, and fault acknowledgment is unconditional in this model. Routing adapters map `NonstallNotify` to `submit_model::DmaInterruptNotify::DmaCompleted` and `hw_queue_model::HwNotification` (DMA-completed), and `DisplayVblank` to `present_model::InterruptKind::CrtcVsync`. **[A]**

## UNVERIFIED Items

- Exact numeric stall/nonstall vector bit indices inside the latched words (`NV_CTRL_*` / `NV_PMC_INTR_*` per-engine bit assignments per generation): the inspected open headers pin register bases and tree shapes, not the per-engine vector bit map, so snapshot words are caller-latched values and `FAULT_*`/legacy-`DISPLAY_*` bit constants are model-local assignments. (The GA10x head-timing PDISP bits above ARE pinned; the legacy `display_mask` bits stay model-local.) UNVERIFIED.
- CPU-intr subtree/leaf assignments for display, GSP message queue, timer, hub, and MMU fault classes (which subtree index carries which class): UNVERIFIED in the sources read; ack steps use base registers only. (Display stall tree = leaf 6 on Ampere per `intr_ga100.c`; the GA104 display vector malloc itself is OQ-2 in `docs/VBLANK_HW_PATH.md`.)
- MSI-X vector allocation counts and per-engine vector assignment on Ampere+: no table-size or allocation-count constant is established in the inspected headers; the model treats vectors as caller-latched snapshot words. UNVERIFIED.
- The legacy-to-modern tree cutover point (Turing→Ampere) follows the header generations read (gm107 PMC tree, ga100 CPU-intr tree); intermediate steppings are UNVERIFIED.
- GSP message-queue doorbell association with a specific interrupt class and the timer-rollover source register: UNVERIFIED beyond the snapshot flags modeled here.
- Live interrupt behavior on Windows WDDM (`[VM]`/`[H]`, including `DxgkDdiInterruptRoutine`/`DxgkDdiDpcRoutine` entry conditions) remains UNVERIFIED.

## Verification (`[V]`)

**[V]** Host unit tests in [`irq_demux_model/tests.rs`](../src/nvidia/src/gpu/irq_demux_model/tests.rs) cover: tree-mode selection per architecture, empty-snapshot `NotOurs` claims, full classification priority and payloads for a combined snapshot, bare legacy PMC-word claims, ring FIFO order across wrap with sticky overflow accounting (64 enqueued, next dropped, counter survives draining), multi-event snapshot enqueue/dequeue, control-interrupt gating of ack steps (masked vsync/nonstall suppression, unconditional fault ack, legacy PMC ack), routing adapters into `submit_model` (DMA-completed code path), `hw_queue_model`, and `present_model` (CRTC vsync kind), deterministic classification, plus the G5-4 head-timing layer (DISPATCH+STAT decode with torn/spurious rejection, panel-replay predicate, all offset helpers over `0..=u8::MAX`, `AWAKE` truth table, head-timing ring storm accounting, head-evidence routing). `fuzz_irq_head_timing_decode_properties` in `src/nvidia/tests/fuzz_models.rs` adds seeded decode/oracle/ring-accounting properties. **[V]**
