# WDDM 2.4-3.3 Hardware-Queue & Monitored-Fence Scheduling Model

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document describes [`hw_queue_model.rs`](../src/nvidia/src/gpu/hw_queue_model.rs) (with [`hw_queue_model/tests.rs`](../src/nvidia/src/gpu/hw_queue_model/tests.rs)), the pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free extraction of the WDDM 2.4+ hardware-scheduled context/queue lifecycle, 64-bit monitored-fence timeline, cross-queue wait-for-fence blocking, priority-band preemption, and TDR reset logic currently coupled to WDK/MMIO code in [`dxgk.rs`](../kernel-wddm/src/dxgk.rs). **[A]**

## Open Reference Provenance (`file:line`)

**[A]** Every layout, transition, and integration seam in `hw_queue_model.rs` is derived from read-only open headers and existing repo contracts:

- `kernel-wddm/src/dxgk.rs:794-806` — `DxgkArgCreateHwQueue` field subset (`hHwQueue`, private-driver-data size/pointer, progress-fence handle, progress-fence CPU VA, `u64` GPU VA). **[A]**
- `kernel-wddm/src/dxgk.rs:807-820` — `DxgkArgSubmitCommandToHwQueue` layout verified in stock `621.47` (`hHwQueue`, DMA buffer VA, `DmaBufferSize`, private-data size/pointer, `u64 HwQueueProgressFenceId`). **[A]**
- `kernel-wddm/src/dxgk.rs:822-848` — `DxgkArgSignalMonitoredFence` exact `0x50`-byte layout (`p_dma_buffer +0x08`, `dma_size +0x18`, `p_dma_buffer_private_data +0x20`, `monitored_fence_gpu_va +0x30`, `monitored_fence_value +0x38`, `monitored_fence_cpu_va +0x40`). **[A]**
- `kernel-wddm/src/dxgk.rs:1138-1140,1295` — WDDM 2.4 `DxgkDdiSignalMonitoredFence` slot `144` / offset `0x480` in `DRIVER_INITIALIZATION_DATA`. **[A]**
- `src/nvidia/src/fence_tracker.rs` — wrap-aware 32-bit stale/ahead-of-submitted completion filter (`is_stale`, `is_ahead_of_submitted`), mirrored here in 64-bit form (`fence_le_u64`, `fence_lt_u64`). **[A]**
- `src/nvidia/src/gpu/submit_model.rs` — `SchedulerModel` completion/preemption/TDR semantics, `TdrResetStep` / `TdrResetPlan`, `HangVerdict`, `EngineProgressSnapshot`, and `FenceWidth::Bits64` reused by the integration seams. **[A]**
- `src/nvidia/src/gpu/channel_alloc_model.rs` — `ChannelRequest` / `TargetEngine` backing-store seam (`channel_request_for_queue`). **[A]**

## Model Components

- **Lifecycle state machine (`[A]`):** `HwQueueScheduler` enforces `create_context` -> `create_queue` (queue starts `Active`) -> `submit_to_queue` / `signal_monitored_fence` / `present_to_queue` -> `poll_queue_completion` -> `destroy_queue` -> `destroy_context`, with deterministic `0x0800`/`0x1000`-based handle assignment. Destroying a context with live queues, destroying a queue with pending work or in `TdrReset`, and submitting to a non-`Active` queue all return `Err(BadState)`; a rejected submit never advances the fence timeline (checked before `note_submit`). **[A]**
- **Monitored-fence 64-bit timeline (`[A]`):** `MonitoredFenceState` tracks (`gpu_va`, `cpu_va`, `last_submitted`, `last_completed`) with wrap-safe `2^64` comparison (`HALF_U64 = 1 << 63`). Submissions must be strictly newer (`FenceNotMonotonic` otherwise); completions ahead of anything submitted are rejected (`FenceAheadOfSubmitted`, mirroring the `submit_model` ahead filter); stale duplicates retire nothing and raise no notification. **[A]**
- **Cross-queue waits & out-of-order submission (`[A]`):** `wait_for_fence` reports `Satisfied` when the target timeline already passed the waited value and otherwise installs a deduplicated `WaitEdge` (`Blocked`); `poll_queue_completion` retires covered slots in FIFO fence order, raises `DmaCompleted`, and fans out `WaitUnblocked` to every newly satisfied waiter. Per-queue timelines are independent, so a higher fence completing on one queue never advances another. **[A]**
- **Priority-band preemption & TDR (`[A]`):** `PriorityBand` (`Low < Normal < High < Realtime`) orders TDR quiesce; `request_preempt` / `complete_preempt` gate `Active <-> Suspended`; injected-tick `check_hang` reports `HangVerdict::Hung` when pending work makes no progress for `deadline_ticks`; `plan_tdr_reset` freezes all queues (`TdrReset`), emits suspend/doorbell/fail/synthesize/reinit/ready steps deterministically, and `restart_from_timeout` drains and re-arms every queue. `export_tdr_into_submit` maps each step onto `submit_model::TdrResetStep`, and `snapshot_for_submit` maps a queue onto `EngineProgressSnapshot` for shared hang/TDR paths. **[A]**
- **Present path (`[A]`):** `present_to_queue` is a present-flavored submission that sets `present_pending` until its fence retires, modelling `DxgkDdiPresentToHwQueue` ordering against the same progress fence. **[A]**

## Verification (`[V]`)

**[V]** Host unit tests in [`hw_queue_model/tests.rs`](../src/nvidia/src/gpu/hw_queue_model/tests.rs) check lifecycle ordering and destroy guards, `2^64` wrap-around monotonicity, ahead-of-submitted rejection and stale filtering, cross-queue wait block/unblock, per-queue independence under out-of-order submission, preemption suspend/resume (including no-timeline-advance on rejected submit), injected-tick hang detection and full TDR freeze/export/restart, table/queue/wait capacity exhaustion, byte-identical `encode_tdr_plan` determinism, and the `submit_model` / `channel_alloc_model` integration seams. **[V]**

## UNVERIFIED Items

- Numeric WDK `NTSTATUS` codes, exact WDK `DXGKARG_*` field values, `DXGKDDI_*` function-table slots, and `DXGK_NODEMETADATA`/priority numeric discriminants beyond what `kernel-wddm/src/dxgk.rs` asserts are UNVERIFIED and intentionally excluded (the model uses its own `HwQueueError` and `PriorityBand` ordering instead).
- The node-ordinal-to-`TargetEngine` heuristic in `channel_request_for_queue` (node 0 -> 3D, nodes 1-3 -> copy, rest -> compute) is a host-side policy guess and is UNVERIFIED against stock `dxgkrnl` scheduling behavior.
- Live KMD integration (`kernel-wddm`), real PBDMA fence advancement, and multi-queue GPU execution remain UNVERIFIED on VM/physical hardware (`[VM]`/`[H]`).
