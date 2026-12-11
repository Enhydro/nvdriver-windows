# First-Workload End-to-End Integration Scenario

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document describes [`first_workload_model.rs`](../src/nvidia/src/gpu/first_workload_model.rs) (with integration tests in [`src/nvidia/tests/first_workload.rs`](../src/nvidia/tests/first_workload.rs)), the pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free deterministic pipeline that composes every GPU submission model on the offline `SimGpuDevice` oracle in the exact order the KMD will mirror when real submission lands. **[A]**

## Pipeline Order (`[A]`)

**[A]** `run_workload` executes ten stages in `WorkloadStage::ORDER`, each calling the real model APIs against caller-owned fixed storage:

1. `SegmentPlan` — `vram_vaspace_model::PhysicalMemory` split (visible/invisible/GART) plus a VRAM allocation proving the segment plan. **[A]**
2. `VidmmAlloc` — `VidMmModel::init` (Vram/CpuVisibleAperture/SystemMemory) plus one VRAM allocation for the upload destination. **[A]**
3. `ChannelBringup` — `ChannelBringupPlan::build` (Copy engine) validated by `FakeGspRm::execute_bringup`, converted with `to_ring_config`, registered on the sim, ring initialized, scheduler fence width armed. **[A]**
4. `GmmuMap` — ring backing pages plus the VidMm upload allocation mapped into the sim GMMU. **[A]**
5. `PushBuild` — `translate_paging_op` Transfer (Sysmem→Vram) + Fill encoded with `emit_paging_plan_pushbuffer` (2 CE launches asserted), plus minimal Compute NOP/WFI/sync and Graphics sync method streams (built and pinned; execution UNVERIFIED, see below). The DMA payload is staged at pushbuffer offset `+2048`, clear of the ring allocator's own semaphore area. **[A]**
6. `GpfifoSubmit` — `ContextRingModel::submit_dma` + `SchedulerModel::note_submitted` + `apply_submit_plan`. **[A]**
7. `GpuStep` — `SimGpuDevice::step` executes the GPFIFO entries; `poll_and_retire_channel` raises `DmaCompleted`; VRAM bytes and the fill pattern are verified word-for-word. **[A]**
8. `IrqDispatch` — an `IrqSnapshot` (nonstall + fence id) classifies to `NonstallNotify`, traverses `IrqRing` ISR→DPC, and dequeues with the exact fence id. **[A]**
9. `HwQueueSignal` — `HwQueueScheduler` context/queue create, `signal_monitored_fence`, poll to `DmaCompleted`, destroy. **[A]**
10. `DmaUpload` — the staged Sysmem source pages are validated (`DmaMask`), coalesced, mapped into a host-side staging `PageTableBuilder` via `map_sg_into_gmmu`, and reverse-looked-up; the staging translation must agree with the GPU-side mapping on the source physical address. **[A]**

`Complete` then tears everything down in reverse (queue/context destroy, GSP-RM teardown + channel unregister, GMMU unmaps, VidMm free, segment free). A dedicated `run_tdr_path` stalls the engine, detects the hang on injected ticks, recovers via the `submit_model` TDR plan applied to the fake GPU, round-trips `power_lifecycle_model` (`RunningD0` → `TdrResetting` → `RunningD0`, asserting the `ResetGspRm` step), and proves the channel alive with a post-recovery submit. **[A]**

## Verification (`[V]`)

**[V]** Integration tests in [`src/nvidia/tests/first_workload.rs`](../src/nvidia/tests/first_workload.rs) prove the happy path digests (bytes, fence, GP count, IRQ event, queue handle, spans, compute/graphics word counts, zero leftovers), fault injection at every one of the ten stages (each rolls back exactly its completed prefix in reverse with zero RM handles, queues, and allocations left), byte-identical determinism across two runs, and the TDR path (hang detected, `>= 8` TDR steps, recovery fence completes, power round-trip). **[V]**

## Findings

- Payload placement rule (found by failing test, fixed in the model): DMA payloads must be staged clear of the ring allocator's semaphore area (offset `+2048` pattern); after init/reinit the ring restarts its own appends at offset 0 and would clobber a payload staged at `+0`, surfacing as a pushbuffer overrun on the next `step`. **[V]**
- Compute/3D push *execution* on simulated Compute/Graphics engines is UNVERIFIED (the sim executes Copy Engine + host methods; `pcas_launches`/`gr_syncs` stay zero on this path by design) — only method-stream *encoding* is pinned. **[A]**

## UNVERIFIED Items

- Real PBDMA fetch, engine scheduling weight, and interrupt latency are UNVERIFIED; the sim advances GPFIFO entries synchronously per `step()`. **[A]**
- IOMMU remap, per-BIOS DMA limits, and live firmware behavior remain UNVERIFIED on VM/physical hardware (`[VM]`/`[H]`).
- Compute/3D engine execution, QMD payload semantics, and multi-queue priority arbitration are UNVERIFIED.
