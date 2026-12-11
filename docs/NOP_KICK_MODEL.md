# Gate-2 (Allocation) to Gate-3 (NOP Kick) Handoff Model

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document describes [`nop_kick_model.rs`](../src/nvidia/src/gpu/nop_kick_model.rs) (with [`nop_kick_model/tests.rs`](../src/nvidia/src/gpu/nop_kick_model/tests.rs)), the pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free model of the offline gate-2 to gate-3 transition: gate 2 ends when every GSP-RM allocation the first engine kick needs exists with exact sizes, alignments, and apertures; gate 3 is the first NOP pushbuffer submitted through the GPFIFO ring, completed by the fence semaphore, and retired in order. The module only orders the handoff and pins the fence values — allocation mechanics stay in [`channel_alloc_model.rs`](../src/nvidia/src/gpu/channel_alloc_model.rs), ring mechanics in [`submit_model.rs`](../src/nvidia/src/gpu/submit_model.rs), pushbuffer encoding in [`engine_push_model.rs`](../src/nvidia/src/gpu/engine_push_model.rs), and execution in the [`sim_gpu_model.rs`](../src/nvidia/src/gpu/sim_gpu_model.rs) offline oracle. **[A]**

## Open Reference Provenance (`file:line`)

**[A]** Every layout rule in `nop_kick_model.rs` is inherited from the cited owner modules, which in turn derive from read-only open sources:

- `open-gpu-kernel-modules/.../cla06c.h`, `clc56f.h`, `clc6b5.h` (allocation parameter structs, consumed via `channel_alloc_model`; class IDs `AMPERE_CHANNEL_GPFIFO_A 0xc56f`, `AMPERE_DMA_COPY_A 0xc6b5` cited at `channel_alloc_model.rs:64-65`). **[A]**
- `linux-nouveau/.../nvkm/subdev/mmu/vmmgp100.c:237-252` (`gp100_vmm_pde` host-table VOL precedent for the table placement checks the handoff inherits). **[A]**
- Repo contracts [`gsp_rpc.rs`](../src/nvidia/src/gpu/gsp_rpc.rs) (RM control header `0x00..0x14`), [`submit_model.rs`](../src/nvidia/src/gpu/submit_model.rs) (`RingConfig`, `SubmitPlan`, fence retire), and [`engine_push_model.rs`](../src/nvidia/src/gpu/engine_push_model.rs) (`emit_nop`, `emit_host_semaphore_release`). **[A]**

## Model Components

- **Gate-2 exit checklist (`[A]`):** `check_gate2_exit` verifies every memory role the NOP kick touches (`GpFifoRing`, `Userd`, `PushbufferArena`, `SemaphorePage`, `ErrorNotifier`) is present with a 4 KiB-aligned VA and nonzero size, the ring holds at least `MIN_NOP_KICK_RING_ENTRIES` (4, power of two, mirroring `ContextRingModel::new`) entries, and the pushbuffer holds `MIN_NOP_KICK_PB_DWORDS` (16, mirroring `to_ring_config`). Missing or under-sized roles fail closed with the existing `ChannelAllocError` variants — no new error type, only stricter presence rules. **[A]**
- **Gate-3 NOP kick plan (`[A]`):** `build_nop_kick_plan` emits one `RunlistSubmit` plus `kick_count` dense-fence `SubmitNop`/`GpuStepAndRetire` pairs (at most `MAX_KICKS_PER_PLAN = 8`). The ring config must describe the same VAs the gate-2 checklist approved — any VA substitution between the gates is rejected (`MissingReplyData`). **[A]**
- **Handoff rollback (`[A]`):** `kick_rollback` maps a `HandoffFaultPoint` to undo work: `BringupOp` faults delegate to `build_rollback_for_failed_step` (per-step RM free sequence); `KickStep` faults roll back all RM ops plus report `KICK_UNMAP_COUNT = 3` VA unmaps (ring, pushbuffer, semaphore) for the caller to perform in reverse. **[A]**

## Verification (`[V]`)

**[V]** Host unit tests in [`nop_kick_model/tests.rs`](../src/nvidia/src/gpu/nop_kick_model/tests.rs) verify gate-2 acceptance of a complete `ChannelBringupPlan`, rejection when the notifier role is dropped, dense fence ordering (`0x1001`, `0x1002`) with `StepOutOfRange`/`InvalidInput`/`VaRangeOverflow` fail-closed paths, VA-substitution rejection, and full handoff rollback (empty at step 0, full reverse at `op_count`, live drain to zero RM handles). The sim execution test maps the kick VAs into `SimGpuDevice`, emits a NOP + 64-bit WFI fence-release pushbuffer at arena offset `+2048` (clear of the ring allocator's stub area), submits two kicks, steps the fake GPU, and proves `poll_and_retire_channel` observes the fences strictly in order before the final teardown drains all handles. **[V]**

## UNVERIFIED Items

- Real runlist programming, PBDMA fetch timing, interrupt routing, and TDR timeouts in wall-clock time are UNVERIFIED; the sim advances GPFIFO entries synchronously per `step()` with injected ticks. **[A]**
- Live GSP-RM reply contents (`cid`, `hw_runlist_id`, work-submit token) are UNVERIFIED on real firmware; the oracle consumes `FakeGspRm` replies. (`[VM]`/`[H]`). **[A]**
- Per-SKU GSP availability and firmware configurations that bound path selection are UNVERIFIED. **[A]**
