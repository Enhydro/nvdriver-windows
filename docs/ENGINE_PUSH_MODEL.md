# GA10x Engine Pushbuffer, Method-Stream & Work-Item Builder Model

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document describes [`engine_push_model.rs`](../src/nvidia/src/gpu/engine_push_model.rs) (with [`engine_push_model/tests.rs`](../src/nvidia/src/gpu/engine_push_model/tests.rs)), the pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free GPU pushbuffer encoder, Copy Engine paging-plan serializer, minimal Compute/3D method-stream builder, and work-item integration seam connecting [`vidmm_model.rs`](../src/nvidia/src/gpu/vidmm_model.rs), [`channel_alloc_model.rs`](../src/nvidia/src/gpu/channel_alloc_model.rs), and [`submit_model.rs`](../src/nvidia/src/gpu/submit_model.rs). **[A]**

## Open Reference Provenance (`file:line`)

**[A]** Every host, Copy Engine, Compute, and 3D method offset and bitfield in `engine_push_model.rs` is derived from read-only open headers and existing repo modules:

- `open-gpu-kernel-modules/kernel-open/nvidia-uvm/clc56f.h:68-75,119-193,206-251,287-338` — `NVC56F_SET_OBJECT` (`0x0000`, `NVCLASS` `15:0`, `ENGINE` `20:16`), `NVC56F_MEM_OP_A..D` (`0x0028..0x0034`, `MEMBAR` `0x5` shifted `31:27`, TLB invalidation methods), `NVC56F_SEM_ADDR_LO..SEM_EXECUTE` (`0x005c..0x006c`, `OP_RELEASE=0x1`, `RELEASE_WFI` bit `20`, `PAYLOAD_SIZE` bit `24`, `RELEASE_TIMESTAMP` bit `25`), `NVC56F_WFI` (`0x0078`, `SCOPE_CURRENT_VEID=0`, `SCOPE_ALL=1`), and DMA pushbuffer method headers (`INCR=1`, `NON_INCR=3`, `IMMD=4`, `ONE_INC=5`, `NOP=0`). **[A]**
- `open-gpu-kernel-modules/kernel-open/nvidia-uvm/clc6b5.h:33-206` — `AMPERE_DMA_COPY_A` (`0xC6B5`), `NVC6B5_SET_SRC_PHYS_MODE`/`NVC6B5_SET_DST_PHYS_MODE` (`0x0260..0x0264`), `NVC6B5_LAUNCH_DMA` (`0x0300`), `NVC6B5_OFFSET_IN_UPPER..LINE_COUNT` (`0x0400..0x041C`), and `NVC6B5_SET_REMAP_*` (`0x0700..0x0708`). **[A]**
- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/class/clc6c0.h:32-53,357-410` — `AMPERE_COMPUTE_A` (`0xC6C0`), `NVC6C0_SET_OBJECT` (`0x0000`), `NVC6C0_NO_OPERATION` (`0x0100`), `NVC6C0_WAIT_FOR_IDLE` (`0x0110`), `NVC6C0_SEND_PCAS_A/B` (`0x02b4..0x02b8`), `NVC6C0_SEND_SIGNALING_PCAS2_B` (`0x02c0`), `NVC6C0_SET_INLINE_QMD_ADDRESS_A/B` (`0x0318..0x031c`), and `NVC6C0_LOAD_INLINE_QMD_DATA` (`0x0320 + i*4`). **[A]**
- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/class/clc697.h:34-53,1156-1165,2252-2256` (matching `clc797.h:34-53`) — `NVC697_SET_OBJECT` (`0x0000`), `NVC697_NO_OPERATION` (`0x0100`), `NVC697_WAIT_FOR_IDLE` (`0x0110`), `NVC697_INVALIDATE_SHADER_CACHES_NO_WFI` (`0x0da4`, bits `0`/`4`/`12`), and `NVC697_INVALIDATE_TEXTURE_DATA_CACHE_NO_WFI` (`0x1288`, `LINES_ALL=0`). **[A]**
- Repo contracts [`vidmm_model.rs`](../src/nvidia/src/gpu/vidmm_model.rs) (`CopyEngineDmaDesc::to_clc6b5_methods`, `PagingPlan`), [`gmmu_ga10x.rs`](../src/nvidia/src/gpu/gmmu_ga10x.rs) (`TlbInvalidateRequest::to_host_methods`), [`submit_model.rs`](../src/nvidia/src/gpu/submit_model.rs) (`ContextRingModel::submit_dma`, `encode_dma_header`, `FenceWidth`), [`channel_alloc_model.rs`](../src/nvidia/src/gpu/channel_alloc_model.rs) (`ChannelBringupPlan`, `ChannelReplyState`), and [`channels.rs`](../src/nvidia/src/channels.rs). **[A]**

## Model Components

- **`MethodStreamWriter` (`[A]`):** Bounds-checked pushbuffer cursor over `&mut [u32]` enforcing subchannel (`0..=7`), 4-byte method offset alignment (`0x0000..=0x3ffc`), burst length (`1..=0x1fff`), and 13-bit immediate limits; emits `INCR`, `NON_INCR`, `ONE_INC`, `IMMD`, `NOP`, `NVC56F_SET_OBJECT`, `NVC56F_WFI`, `NVC56F_MEM_OP` barriers/TLB invalidates, and 32/64-bit host `SEM_ADDR_LO..SEM_EXECUTE` releases. **[A]**
- **Copy Engine Paging Stream (`[A]`):** `emit_ce_dma_desc` coalesces contiguous `CopyEngineDmaDesc::to_clc6b5_methods` register sequences into minimal `INCR` bursts; `emit_paging_plan_pushbuffer` emits all `CopyEngineDma` transfers/fills and `TlbInvalidate` operations in a `PagingPlan`, closing with an optional host semaphore release. **[A]**
- **Compute & Graphics Sync/Dispatch Builders (`[A]`):** `emit_compute_nop_sync`, `emit_compute_pcas_dispatch` (`SEND_PCAS_A/B`, `SEND_SIGNALING_PCAS2_B`, opaque inline-QMD loading), and `emit_graphics_sync` (`NO_OPERATION`, `WAIT_FOR_IDLE`, shader/texture cache invalidates). **[A]**
- **Ring Integration Seam (`[A]`):** `submit_work_item_to_ring` validates pushbuffer arena bounds on `ChannelBringupPlan` and invokes `ContextRingModel::submit_dma` with `ChannelReplyState` channel/runlist/token bindings to produce a `SubmitPlan`. **[A]**

## Verification (`[V]`)

**[V]** Host unit tests in [`engine_push_model/tests.rs`](../src/nvidia/src/gpu/engine_push_model/tests.rs) check DMA header bit encodings, `SetObject`/`WFI`/`MEM_OP` barrier & TLB invalidate sequences, 64-bit/WFI/timestamp `SEM_EXECUTE` encoding, bounds/alignment/overflow error guards, Copy Engine `Transfer`/`Fill` `PagingPlan` coalesced serialization, Compute `NO_OPERATION`/`WAIT_FOR_IDLE`/PCAS dispatch & alignment errors, 3D cache-invalidate/`WAIT_FOR_IDLE` stream construction, and end-to-end submission through `channel_alloc_model` + `submit_model::ContextRingModel`. **[V]**

## UNVERIFIED Items

- QMD (Queue Meta Data, e.g., `QMDV03_00`) internal word layout, CTA/grid dimension bitfields, shader local/shared memory windows, and barrier control bits for `AMPERE_COMPUTE_A` (`0xC6C0`) are UNVERIFIED from `clc6c0.h` alone and are excluded; `emit_compute_pcas_dispatch` treats `inline_qmd_words` as caller-supplied opaque dwords.
- Shader pipeline / render target / blend / rasterizer state setup methods for `AMPERE_A` (`0xC697`) / `AMPERE_B` (`0xC797`) beyond `SET_OBJECT`, `NO_OPERATION`, `WAIT_FOR_IDLE`, and cache invalidation are UNVERIFIED and excluded.
- Hardware subchannel-to-engine binding order constraints across mixed Copy/GR/Compute streams on live GA10x GSP-RM silicon remain UNVERIFIED (`[VM]`/`[H]`).
