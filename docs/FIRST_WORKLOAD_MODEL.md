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

## Pre-GSP Variant & Architecture Matrix (`[A]`/`[V]`)

**[A]** `first_workload_pre_gsp(buf, arch, fault_at)` replays the same 10-stage ordering on the Pre-GSP direct-channel path (`FirmwarePath::PreGsp`): the bringup stage builds a `pre_gsp_exec_model::PreGspBringupPlan` (runlist submission + arch-correct doorbell asserted in-run); Ver2 pre-GSP (Pascal/Volta/Turing) executes a full Copy Engine transfer with the arch-correct class (`copy_class_for_arch`: `0xC0B5`/`0xC3B5`/`0xC5B5`, method offsets verified identical to `0xC6B5`) under the open-source 47-bit VA window (`vmmgp100.c:603`, `vmmgv100.c:72`, `vmmtu102.c:62` — not 49-bit; only Ampere uses 49 bits per `uvm_ampere_mmu.c:27-31`); Ver1 pre-GSP (Maxwell) maps the upload through the `gmmu_v1_model` dual-PDE/SPT builder (walk-verified, valid bit pinned in the report) and executes a fence-only NOP stream bound to the Maxwell compute class; teardown skips RM teardown (the plan is pure descriptors) while still unregistering the sim channel. `run_pre_gsp_tdr_path` mirrors the stall/detect/recover/resubmit shape. `first_workload_gsp_arch(buf, arch, fault_at)` replays the same ordering on the GSP path for non-Ampere GSP arches: Ver2 Ada executes on the sim v2 transport, Ver3 Hopper/Blackwell map through the `gmmu_v3_model` 5-level builder (walk-verified, raw PTE pinned) under the open-source 57-bit window (`uvm_hopper_mmu.c:113-115`, `uvm_blackwell_mmu.c:26-32`). Submit streaming follows `submit_kind_for_arch`: Hopper executes an arch-correct `0xC8B5` Copy Engine transfer (`clc8b5.h` offsets verified identical), Blackwell a `0xCDC0` compute NOP (`clcdc0.h` offsets verified), Ada a class-free host-only fence stream (no Ada copy class exists in the open headers; `0xC9B5` is Blackwell's). Per-arch capability rows come from `arch_capability()`, derived from the models, never aspirational. **[A]**

**[V]** [`src/nvidia/tests/first_workload_matrix.rs`](../src/nvidia/tests/first_workload_matrix.rs) pins one arch per family: profile/MMU/PMC/doorbell/subcontext invariants plus `gpu_va_bits_for_arch` (40/47/49/57) and per-kind submit selection, GSP viability flags, runlist + doorbell presence in built Pre-GSP plans, Pascal completion (GTX 1070 target: byte-verified copy with `0xC0B5` methods), Volta/Turing completion with usermode doorbell and byte-verified copies, Maxwell completion via the v1 mapping (walk-verified, valid PTE bit pinned) plus an arch-correct `0xB0B5` byte-verified copy through the v2 transport, Hopper GSP completion (byte-verified `0xC8B5` copy, Ver3 mapping walk-verified, PTE pinned), Blackwell GSP completion (fence-only `0xCDC0` NOP, Ver3 mapping pinned), Ada GSP completion (host-only fence, Ver2), Ampere rejection on the pre-GSP entry, non-GSP rejection on the GSP-arch entry, full fault loops + determinism, and pre-GSP TDR recovery. **[V]**

## Per-Arch Gaps, Ranked by Blocking Severity

1. **Native v1/v3 execution in the sim (top gap).** Maxwell and Hopper/Blackwell upload translations are proven in their native builders, but Copy Engine execution still runs on the sim's v2 transport; a natively-translated Maxwell CE transfer or Hopper Blackwell v3-executed transfer is UNVERIFIED. **[A]**
2. **Unverified engine-kind offsets fail closed per kind.** Ada copy class (absent from open headers), Hopper/Ada compute offsets and Blackwell copy/3D offsets (ID-only stubs) have no execution path; those submits fall back to fence-only streams. UNVERIFIED: the missing method layouts. **[A]**
3. **GSP availability per SKU (bounds path selection).** The `gsp_viable` row is a modeling choice (Turing/Ampere/Ada carry a GSP, Hopper+ require it); exact SKU firmware configurations are UNVERIFIED. **[A]**
4. **Submit executes on a GPFIFO shaped by the Ampere ring contract.** PFIFO-depth, runlist scheduling weight, and BAR1 USERD fencing timing differences across generations are UNVERIFIED; the scenario proves ordering and fence delivery, not cycle behavior. (`[VM]`/`[H]`). **[A]**
5. **Subcontext switching, huge pages, and out-of-window faults are modeled, not executed.** `subcontext_capable`, VA-width guards, and v3 huge-page rejection (`UnsupportedSize`) are asserted on plans and addresses, but subcontext switching, `2M`/`512M`/`256G` mappings, and out-of-window faults have no execution coverage. **[A]**

## Findings

- Payload placement rule (found by failing test, fixed in the model): DMA payloads must be staged clear of the ring allocator's semaphore area (offset `+2048` pattern); after init/reinit the ring restarts its own appends at offset 0 and would clobber a payload staged at `+0`, surfacing as a pushbuffer overrun on the next `step`. **[V]**
- Open-source cross-check, four divergences found and fixed with tests: v3 PTE `KIND` is 4 bits at `11:8` (the model wrote 8 bits at `11:4`, decoding as undefined `PCF=12` on real Hopper HW); v3 PTE `PCF (7:3)` now follows the 8-row `(priv, ro, vol)` table from `gh100_vmm_valid`; v3 PDE/dual-PDE0 `PCF (5:3)`/`(69:67)` now follows the per-aperture mapping from `gh100_vmm_pde` (VRAM 2, syscoh 1, sysncoh 0); v2 directory-PDE bit 5 is `PRIV` (nouveau sparse-ignore marker), never `NO_ATS` (Rubin-only); v1 geometry is family-selected (`Desc16` = `PGD 14 + SPT 14`, 64 KiB LPT vs `Desc17` = `PGD 13 + SPT 15`, 128 KiB LPT, via `fb->page`) with family-locked big pages (`K64`/`K128` fail closed cross-family). The old v1 shift-16-for-all hybrid aliased the upper half of every Desc17 PGD entry. All phantom `tu102/dev_mmu.h:5xx-6xx` citations now point at `gp100/dev_mmu.h` VER2 sections and nouveau word-construction sites. **[V]**
- Compute/3D push *execution* on simulated Compute/Graphics engines is UNVERIFIED (the sim executes Copy Engine + host methods; `pcas_launches`/`gr_syncs` stay zero on this path by design) — only method-stream *encoding* is pinned. **[A]**

## UNVERIFIED Items

- Real PBDMA fetch, engine scheduling weight, and interrupt latency are UNVERIFIED; the sim advances GPFIFO entries synchronously per `step()`. **[A]**
- IOMMU remap, per-BIOS DMA limits, and live firmware behavior remain UNVERIFIED on VM/physical hardware (`[VM]`/`[H]`).
- Compute/3D engine execution, QMD payload semantics, and multi-queue priority arbitration are UNVERIFIED.
