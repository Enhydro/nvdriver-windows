# Ampere GPFIFO Submission, Interrupt, TDR & Node-Metadata Model

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document describes [`submit_model.rs`](../src/nvidia/src/gpu/submit_model.rs) (with [`submit_model/tests.rs`](../src/nvidia/src/gpu/submit_model/tests.rs)), the pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free extraction of the GPU submission, ring-management, completion-notification, preemption, TDR recovery, and node-metadata logic currently coupled to WDK/MMIO code in [`dxgk.rs`](../kernel-wddm/src/dxgk.rs). **[A]**

## Open Reference Provenance (`file:line`)

**[A]** Every GPFIFO, USERD, pushbuffer, semaphore, and Ampere engine mapping in `submit_model.rs` is derived from read-only open headers and existing repo contracts:

- `open-gpu-kernel-modules/kernel-open/nvidia-uvm/clc56f.h:43,48-64` — `AMPERE_CHANNEL_GPFIFO_A` (`0x0000_C56F`) and `Nvc56fControl` USERD layout (`Put` `0x40`, `Get` `0x44`, `Reference` `0x48`, `PutHi` `0x4c`, `TopLevelGet` `0x58`, `GetHi` `0x60`, `GPGet` `0x88`, `GPPut` `0x8c`). **[A]**
- `open-gpu-kernel-modules/kernel-open/nvidia-uvm/clc56f.h:76-109,206-246` — Host semaphore release methods `NVC56F_SEMAPHOREA..D` (`0x10..0x1c`: `OP_RELEASE=0x2`, `WFI` bit `20`, `SIZE_4BYTE` bit `24`) and 64-bit `NVC56F_SEM_ADDR_LO..SEM_EXECUTE` (`0x5c..0x6c`: `OP_RELEASE=0x1`, `WFI` bit `20`, `PAYLOAD_SIZE_64BIT` bit `24`, `RELEASE_TIMESTAMP` bit `25`). **[A]**
- `open-gpu-kernel-modules/kernel-open/nvidia-uvm/clc56f.h:265-284` — `NVC56F_GP_ENTRY` (`8` B): `FETCH` (`0:0`), `GET` (`31:2`), `GET_HI` (`7:0` of word 1), `LEVEL` (`9:9`, `MAIN=0`, `SUBROUTINE=1`), `LENGTH` (`30:10`, 21-bit dword count), `SYNC` (`31:31`), and control `OPCODE` (`7:0`: `NOP=0`, `ILLEGAL=1`, `GP_CRC=2`, `PB_CRC=3`), plus Maxwell legacy `PRIV` bit `8` of word 1 (`channels.rs:80-81`). **[A]**
- `open-gpu-kernel-modules/kernel-open/nvidia-uvm/clc56f.h:287-361` — Pushbuffer method headers: `ADDRESS` (`11:0`, byte offset `>> 2`), `SUBCHANNEL` (`15:13`, 0..7), `COUNT`/`IMMD_DATA` (`28:16`), `SEC_OP` (`31:29`: `1=INCR`, `3=NON_INCR`, `4=IMMD`, `5=ONE_INC`, `7=END_PB_SEGMENT`, `0x0000_0000=NOP`). **[A]**
- `open-gpu-kernel-modules/kernel-open/nvidia-uvm/clc6b5.h:39-44` & `clc0b5.h:39-44` — Copy-engine semaphore setup `NVC6B5_SET_SEMAPHORE_{A,B,PAYLOAD}` (`0x240..0x248`). **[A]**
- `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/engine/fifo/ga100.c:36-120` & `subdev/top/ga100.c:72-81` — Ampere channel doorbell token `(runlist_id << 16) | chid`, runlist preempt, and PTOP hardware engine classes (`GR`, `CE`, `NVDEC`, `NVENC`, `NVJPG`, `OFA`). **[A]**
- Repo contracts [`dxgk.rs`](../kernel-wddm/src/dxgk.rs) (`DdiSubmitCommand*`, `DdiPreemptCommand`, `DdiQueryCurrentFence`, `DdiInterruptRoutine`, `DdiDpcRoutine`, `DdiResetFromTimeout`, `DdiRestartFromTimeout`, `DdiGetNodeMetadata`) and [`rmapi/mod.rs`](../src/nvidia/src/rmapi/mod.rs) (`fill_node_metadata` `0x4a`-byte layout and `DXGK_ENGINE_TYPE` values `1, 2, 3, 5, 7`). **[A]**

## Model Components

- **Encoders & Decoders (`[A]`):** `encode_gp_entry` / `decode_gp_entry`, `encode_dma_header` / `decode_dma_header`, `UserdGpState`, and semaphore release pushbuffer builders (`encode_host_semaphore_release_abcd`, `encode_host_sem_release_64`, `encode_ce_semaphore_setup`). **[A]**
- **Per-Context Ring (`[A]`):** `ContextRingModel` tracks `gp_get`/`gp_put`, `pb_get_dword`/`pb_put_dword`, and an in-flight queue over fixed arrays; `submit_dma` emits ordered `SubmitPlan` writes (`PushbufferWord`, `GpEntry`, `UserdGpPut`, `Doorbell`) with atomic `RingFull`/`PushbufferFull` back-pressure, while `retire` advances `gp_get`/`pb_get` using monotonic wrap-safe 32-bit/64-bit fence comparisons (`fence_le` / `fence_lt`). **[A]**
- **Interrupt, Preemption & TDR (`[A]`):** `SchedulerModel` models `query_current_fence`, `poll_dma_completions` (`DXGK_INTERRUPT_DMA_COMPLETED` guarded against stale/ahead-of-submitted fences matching `dxgk.rs:5205-5211`), `request_preempt` / `complete_preempt` (`DXGK_INTERRUPT_DMA_PREEMPTED`), injected-tick hang detection (`check_hang` watching `gp_get` and `completed_fence`), and deterministic `plan_tdr_reset` recovery steps (`DisableRunlistDoorbell`, `StopChannel`, `PreemptRunlist`, `ResetEngine`, `FailFence`, `SynthesizeCompletion`, `ReinitChannelRing`, `MarkRestartReady`). **[A]**
- **Ampere Node Metadata (`[A]`):** `AMPERE_WDDM_NODES` maps Ampere hardware engines (`3D`, `Copy`, `Paging`, `Compute`, `Video Decode`, `Video Encode`, `Copy 1`, `Optical Flow`) to WDDM `DXGK_NODEMETADATA` fields for Task Manager GPU Engine counters. **[A]**

## Verification (`[V]`)

**[V]** Host unit tests in [`submit_model/tests.rs`](../src/nvidia/src/gpu/submit_model/tests.rs) check hand-computed GPFIFO/pushbuffer/semaphore round-trips, GPFIFO and pushbuffer ring wrap + back-pressure, monotonic `2^32` fence wrap/retire, `poll_dma_completions` duplicate/ahead-of-submitted filtering, preemption transitions, injected-tick hang detection + deadline reset, byte-identical `encode_submit_plan` / `encode_tdr_plan` determinism, short-buffer `Err` paths, and `AMPERE_WDDM_NODES` / `DXGK_NODEMETADATA` validation. **[V]**

## UNVERIFIED Items

- Numeric WDK `DXGK_ENGINE_TYPE` discriminants outside `{1=3D, 2=VideoDecode, 3=VideoEncode, 5=Copy, 7=Compute}` (already present in [`rmapi/mod.rs`](../src/nvidia/src/rmapi/mod.rs)) are UNVERIFIED; `WddmEngineType::VideoProcessing` (used for Optical Flow `OFA`) returns `None` from `verified_wdk_code()` and is rejected by `encode_node_metadata_payload` until verified against WDK headers.
- Numeric WDK `DXGK_NODEMETADATA.Flags` capabilities (e.g., `MaxHwQueuedCaps`) and `DXGK_INTERRUPT_TYPE` values beyond `1` (`DMA_COMPLETED`) and `2` (`DMA_PREEMPTED`) recorded in [`dxgk.rs`](../kernel-wddm/src/dxgk.rs) are UNVERIFIED and excluded.
- Hardware bit `8` of `NVC56F_GP_ENTRY1` (`PRIV` on Maxwell `channels.rs:80-81`, unallocated in `clc56f.h:272-276`) behavior on Ampere/Blackwell silicon is UNVERIFIED (`[VM]`/`[H]`).
- Live KMD integration (`kernel-wddm`), real hardware PBDMA `GP_GET` advancement, and Windows Task Manager GPU Engine counter reporting remain UNVERIFIED on VM/physical hardware (`[VM]`/`[H]`).
