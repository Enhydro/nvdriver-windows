# Offline Deterministic Fake-GPU / Fake-GSP Execution Oracle (`SimGpuPlatform`)

**[A]** Static analysis, offline simulation, and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document describes [`sim_gpu_model.rs`](../src/nvidia/src/gpu/sim_gpu_model.rs) (with [`sim_gpu_model/tests.rs`](../src/nvidia/src/gpu/sim_gpu_model/tests.rs)), the pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free offline execution oracle composing [`vidmm_model.rs`](../src/nvidia/src/gpu/vidmm_model.rs), [`gmmu_ga10x.rs`](../src/nvidia/src/gpu/gmmu_ga10x.rs), [`channel_alloc_model.rs`](../src/nvidia/src/gpu/channel_alloc_model.rs), [`engine_push_model.rs`](../src/nvidia/src/gpu/engine_push_model.rs), and [`submit_model.rs`](../src/nvidia/src/gpu/submit_model.rs) over caller-owned simulated VRAM, coherent system memory, and 5-level GMMU page tables. **[A]**

## Open Reference & Composed Module Provenance

**[A]** Every simulated register transition, MMU lookup, method decode, and GSP-RM object lifecycle rule delegates directly to our verified clean-room models derived from open SDK headers (`clc56f.h`, `clc6b5.h`, `clc6c0.h`, `clc697.h`, `tu102/dev_mmu.h`, `nvos.h`):

- **Fake GSP-RM (`FakeGspRm`, `[A]`):** Executes each step of `ChannelBringupPlan` via `ChannelBringupPlan::encode_step_params`, enforces parent-before-child ownership (`NV01_ROOT_CLIENT`, `NV01_DEVICE_0`, `NV20_SUBDEVICE_0`, `FERMI_VASPACE_A`, `NV01_MEMORY_*`, `KEPLER_CHANNEL_GROUP_A`, `AMPERE_CHANNEL_GPFIFO_A`, engine objects), synthesizes `cid` + `hw_runlist_id` + `work_submit_token` replies for `channel_alloc_model`, and executes `TeardownPlan` verifying leaf-first free with zero handle leaks. **[A]**
- **GMMU Translation & Bus (`SimGpuDevice`, `[A]`):** Routes virtual reads/writes (`GpFifoFetch`, `PushbufferFetch`, `DmaRead`, `DmaWrite`, `SemaphoreWrite`) through `gmmu_ga10x::PageTableBuilder::walk`, enforcing PDE/PTE validity and read-only protection checks before indexing caller-provided VRAM or coherent sysmem slices. **[A]**
- **PBDMA & `0xC6B5` Copy Engine Interpreter (`[A]`):** Applies `SubmitPlan` writes (`apply_submit_plan`), fetches `GpEntry` descriptors (`decode_gp_entry`), decodes DMA method bursts (`decode_dma_header`), dispatches host methods (`NVC56F_SET_OBJECT`, `MEM_OP_A..D`, `SEM_ADDR_LO..SEM_EXECUTE`), and executes `AMPERE_DMA_COPY_A` (`0xC6B5`) virtual/physical `Transfer` and `REMAP_ENABLE` `Fill` operations in simulated VRAM/sysmem before advancing `GP_GET` and raising `DmaInterruptNotify::DmaCompleted` via `SchedulerModel::poll_dma_completions` + `ContextRingModel::retire`. **[A]**
- **Fault Injection & Recovery (`[A]`):** Models unmapped GPU VA (`SimFault::UnmappedVa`), write-protection violation (`SimFault::WriteProtectedVa`), stalled engine hang detection (`SchedulerModel::check_hang`), deterministic `TdrResetPlan` execution (`apply_tdr_recovery`), and capacity exhaustion (`HandleTableFull`, `ChannelTableFull`) without panics. **[A]**

## Verification (`[V]`)

**[V]** Host unit tests in [`sim_gpu_model/tests.rs`](../src/nvidia/src/gpu/sim_gpu_model/tests.rs) verify end-to-end execution across `ChannelBringupPlan` -> `FakeGspRm` -> `VidMmModel` `Transfer` + `Fill` -> `PageTableBuilder::map_range` -> `emit_paging_plan_pushbuffer` -> `ContextRingModel::submit_dma` -> `SimGpuDevice::step` -> `DmaCompleted` retire -> byte-accurate VRAM verification -> reverse `TeardownPlan`, as well as unmapped/read-only MMU faults, stalled-engine TDR hang detection & recovery, fixed-table capacity errors, and byte-identical determinism across repeated runs. **[V]**

## UNVERIFIED Items

- Hardware concurrency, PBDMA timing, cache coherence latency, and live GSP-RM firmware responses on physical silicon or Windows WDDM VMs remain UNVERIFIED (`[VM]`/`[H]`).
- Simulated `AMPERE_COMPUTE_A` (`0xC6C0`) QMD shader execution and `AMPERE_A` (`0xC697`) 3D rasterization pixel shaders beyond NOP/PCAS/WFI counters are NOT modeled and remain UNVERIFIED.
