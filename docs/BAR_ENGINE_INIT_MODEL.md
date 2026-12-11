# GPU Master-Enable, PTIMER, WPR/GFW Boot-Gate & Engine-Reset Ordering Model

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document describes [`bar_engine_init_model.rs`](../src/nvidia/src/gpu/bar_engine_init_model.rs) (with [`bar_engine_init_model/tests.rs`](../src/nvidia/src/gpu/bar_engine_init_model/tests.rs)), the pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free extraction of the GPU master-enable and per-engine reset ordering, the lockless PTIMER 64-bit read, and the WPR/GFW firmware-path boot gate, all without touching MMIO: the model emits register/action step lists the KMD executes. **[A]**

## Open Reference Provenance (`file:line`)

**[A]** Every register address, mask, and algorithm in `bar_engine_init_model.rs` is derived from read-only open-source files and existing clean-room repo modules:

- `linux-nouveau/.../nvkm/subdev/mc/nv04.c:36-45` — legacy `NV_PMC_ENABLE` (`0x200`) masked disable/enable plus MMIO readback post. **[A]**
- `linux-nouveau/.../nvkm/subdev/mc/ga100.c:37-47,64` — Ampere `NV_PMC_DEVICE_ENABLE` (`0x600`) mask enable/disable/enabled with two readbacks, and `ga100_mc_init` writing `0xffffffff` to both `0x200` and `0x600`. **[A]**
- `linux-nouveau/.../nvkm/subdev/mc/gp10b.c:30` — `0x200 = 0xffffffff` ("everything on") at init. **[A]**
- `linux-nouveau/.../nvkm/subdev/mc/gk104.c:35-47` — Kepler per-engine reset masks (`DISP 0x04000000`, `FIFO 0x00000100`, `BUS 0x10000000`, `FB 0x08002000`, `LTC 0x02000000`, `PMU 0x01000000`, `TIMER 0x00100000`). **[A]**
- `linux-nouveau/.../nvkm/subdev/mc/gf100.c:44` — `GR 0x00001000`. **[A]**
- `linux-nouveau/.../nvkm/subdev/mc/gp100.c:30,40` — `DISP 0x04000000`, `TIMER 0x00100000` on Pascal. **[A]**
- `linux-nouveau/.../nvkm/subdev/timer/nv04.c:44-53` — hi-lo-hi `TIME_1` / `TIME_0` / `TIME_1` retry-stable 64-bit read. **[A]**
- `linux-nouveau/.../nvkm/subdev/timer/regsnv04.h:6-7` — `TIME_0 0x009400`, `TIME_1 0x009410`. **[A]**
- `linux-nouveau/.../nvkm/subdev/top/ga100.c:74-82` — Ampere engine reset vocabulary (`GR`, `SEC2`, `NVENC`, `NVDEC`, `CE`, `GSP`, `NVJPG`, `OFA`). **[A]**
- `linux-nouveau/.../nvkm/subdev/gsp/fwsec.c:353-371` — WPR2 region readback vocabulary (`0x1fa824`/`0x1fa828`). **[A]**
- Repo contracts: `chip_arch.rs` (`ArchFamily`, `is_pre_gsp`, `requires_gsp`, `live_gsp_boot_supported`), `ga10x_wpr_meta.rs` (`VERIFIED`), `power_lifecycle_model.rs` (`LifecycleState`, `LifecycleStep`, `LifecyclePlan`), `pre_gsp_exec_model.rs` (Pre-GSP fallback vocabulary). **[A]**

## Model Components

- **Master enable & reset ordering (`[A]`):** `PmcRegister::for_arch` selects legacy `NV_PMC_ENABLE` (`0x200`) for Maxwell1/2/Pascal/Volta/Turing and `NV_PMC_DEVICE_ENABLE` (`0x600`) for Ampere and newer; `plan_cold_boot` replays the open-source init shape (enable-all `0xffffffff` + readback, per-engine disable/reset/re-enable with readback posts, timer verification), `plan_tdr_reset` resets only the listed engines without the enable-all rewrite, and `plan_d3_resume` re-enables without reset pulses or firmware reload. **[A]**
- **Verified legacy mask table (`[A]`):** `verified_legacy_mask` carries the exact open-source values for `Pgraph`/`Fifo`/`Disp`/`Timer`/`Bus`/`Fb`/`Ltc`/`Pmu`; engines without a verified mask in the inspected sources (`Ce`, `Nvdec`, `Nvenc`, `Gsp`, `Sec2`) fail closed with `UnknownEngine`, and `EngineResetRequest::new` rejects zero masks so a missing Ampere+ mask cannot silently become zero. **[A]**
- **PTIMER hi-lo-hi decoder (`[A]`):** `read_timer_from_samples` decodes caller-provided `(TIME_1, TIME_0, TIME_1')` triples, accepting the first triple whose high halves agree and failing closed with `UnstableTimerRead` after `MAX_TIMER_RETRIES`; `timer_elapsed_ticks` is wrap-safe and `timer_elapsed_ns` takes the tick rate as a caller input. **[A]**
- **Boot gate (`[A]`):** `select_boot_firmware_path` routes `is_pre_gsp()` families to `PreGspDirect` regardless of WPR, requires `WprState::Verified` for the `GspRm` path on all other families (`WprNotReady` otherwise), and only accepts lifecycle states that own a firmware decision (`Starting`/`ResumingD0`/`TdrResetting` via `boot_reason_for_lifecycle`). `append_boot_lifecycle_steps` maps each decision onto `power_lifecycle_model::LifecyclePlan` steps (Pre-GSP cold boot skips `BootGspRm`; resume/TDR reuse the resume/restart tails). **[A]**

## Verification (`[V]`)

**[V]** Host unit tests in [`bar_engine_init_model/tests.rs`](../src/nvidia/src/gpu/bar_engine_init_model/tests.rs) check per-arch PMC register selection, legacy masks against the hand-copied open-source values, fail-closed unknown-engine/zero-mask handling, cold-boot vs TDR vs D3-resume plan shapes and step ordering, hi-lo-hi stabilization including low-word rollover, bounded retry exhaustion, wrap-safe elapsed math, `WprNotReady`/`BadLifecycleState` rejection, boot-gate routing across families, lifecycle-seam step prefixes, and byte-identical `encode_bar_plan` determinism with short-buffer rejection. **[V]**

## UNVERIFIED Items

- Exact numeric per-engine `NV_PMC_DEVICE_ENABLE` (`0x600`) bit IDs on uninspected SKUs are UNVERIFIED and intentionally caller-provided (`EngineResetRequest.device_enable_mask`).
- Exact numeric legacy `NV_PMC_ENABLE` (`0x200`) bit IDs for `Ce`, `Nvdec`, `Nvenc`, `Gsp`, and `Sec2` on Maxwell..Turing are UNVERIFIED (no verified mask found in the inspected open sources; the model fails closed).
- The PTIMER tick rate is UNVERIFIED from the inspected open sources and is therefore a caller input to `timer_elapsed_ns`, never a model constant.
- Live BAR2/PMC sequencing, GFW/FRTS handshake timing, and real firmware behavior remain UNVERIFIED on VM/physical hardware (`[VM]`/`[H]`).
