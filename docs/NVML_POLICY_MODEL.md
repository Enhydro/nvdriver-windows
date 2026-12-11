# NVML / `nvidia-smi` Policy, P-State, Power-Limit, Thermal-Throttle & ECC Reporting Model

**[A]** Static analysis and clean-room specification only; no VM execution (`[VM]`), no hardware execution (`[H]`). This document describes [`nvml_policy_model.rs`](../src/nvidia/src/gpu/nvml_policy_model.rs) (with [`nvml_policy_model/tests.rs`](../src/nvidia/src/gpu/nvml_policy_model/tests.rs)), the pure `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free model of per-architecture NVML policy rows (power-limit clamp, P0..P15 states, Graphics/SM/Memory/Video clock ceilings, thermal trips, PCIe link descriptors), the ECC volatile/aggregate accounting state machine with page-retirement threshold policy, and the throttle-reason bitmask evaluator, with a clean seam into [`telemetry.rs`](../src/nvidia/src/gpu/telemetry.rs) `GpuTelemetrySnapshot`. **[A]**

## Open Reference Provenance (`file:line`)

**[A]** Every throttle bit, clock-domain ordinal, ECC counter field, and control ID in `nvml_policy_model.rs` is derived from the read-only `open-gpu-kernel-modules` SDK headers and existing repo contracts:

- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/class/cl00de.h:67-77` — `RUSD_CLK_THROTTLE_REASON_*` bits 0 (GPU idle) through 10 (reliability). **[A]**
- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/class/cl00de.h:99-106` — public clock domains in order Graphics=0, Memory=1, Video=2, SM=3. **[A]**
- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/class/cl00de.h:165,173` — `RUSD_CLK_THROTTLE_INFO.reasonMask` is the bitmask of those reason bits. **[A]**
- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/class/cl00de.h:176-181` — `RUSD_MEM_ERROR_COUNTS` layout: correctedVolatile, correctedAggregate, uncorrectedVolatile, uncorrectedAggregate (all `u64`). **[A]**
- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/ctrl/ctrl2080/ctrl2080perf.h:893` — `NV2080_CTRL_CMD_PERF_GET_CURRENT_PSTATE = 0x20802068`. **[A]**
- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/ctrl/ctrl2080/ctrl2080ecc.h:37,85-110` — ECC client-exposed aggregate counters (`0x20803400`) and volatile counts command (`0x20803401`) with SRAM/DRAM corrected/uncorrected fields. **[A]**
- `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/ctrl/ctrl2080/ctrl2080fb.h:364` — `NV2080_CTRL_FB_INFO_INDEX_ALLOW_PAGE_RETIREMENT` (`0x2A`) info index. **[A]**
- Repo contracts: [`telemetry.rs`](../src/nvidia/src/gpu/telemetry.rs) (`GpuTelemetrySnapshot` with deci-Celsius temperature at line 96, mW power fields at lines 98-99, kHz clocks at lines 104-105, PCIe speed/width codes at lines 120-121 decoded per `ctrl2080bus.h` fields at lines 293-298) and [`chip_arch.rs`](../src/nvidia/src/gpu/chip_arch.rs) (`ArchFamily`). **[A]**

## Power Limits, P-States, and Clock Domains

**[A]** `PowerPolicy { min_mw, default_mw, max_mw }` plus `clamp_power_limit` encode the clamp shape only: requests inside `[min_mw, max_mw]` pass through unchanged, outside values clamp to the bound, and a zeroed row yields `None`. No additional restriction is layered on top (unlock parity). `PState` covers indices 0..=15 (P0 highest performance); `ClockDomain` follows the RUSD order above and `ClockLimits::for_domain` returns the per-domain ceiling. **[A]**

| ArchFamily | min_mw | default_mw | max_mw | Graphics/SM max MHz | Memory max (effective) | Max PCIe | Evidence |
|---|---:|---:|---:|---:|---:|---|---|
| Maxwell1 | 10000 | 60000 | 60000 | 1350 | 7001 MHz | Gen3 | values UNVERIFIED [A] |
| Maxwell2 | 50000 | 215000 | 250000 | 1400 | 7010 MHz | Gen3 | values UNVERIFIED [A] |
| Pascal | 50000 | 180000 | 250000 | 1900 | 10010 MHz | Gen3 | values UNVERIFIED [A] |
| Volta | 50000 | 250000 | 300000 | 1600 | 900 MHz | Gen3 | values UNVERIFIED [A] |
| Turing | 50000 | 215000 | 260000 | 1800 | 14000 MHz | Gen3 | values UNVERIFIED [A] |
| Ampere | 80000 | 320000 | 400000 | 1900 | 19500 MHz | Gen4 | values UNVERIFIED [A] |
| Hopper | 100000 | 350000 | 350000 | 2000 | 3000 MHz | Gen5 | values UNVERIFIED [A] |
| Ada | 100000 | 450000 | 450000 | 2800 | 21000 MHz | Gen4 | values UNVERIFIED [A] |
| Blackwell1 | 100000 | 700000 | 1000000 | 2000 | 8000 MHz | Gen5 | values UNVERIFIED [A] |
| Blackwell2 | 100000 | 575000 | 575000 | 2800 | 28000 MHz | Gen5 | values UNVERIFIED [A] |
| Rubin | 0 | 0 | 0 | 0 | 0 | — | zeroed [A] |

**[A]** Table values are generation reference defaults standing in for per-SKU VBIOS/GSP limits, which the open headers do not publish; they are UNVERIFIED per SKU. Runtime limits must come from the VBIOS/GSP policy source. **[A]**

## Thermal Trips and PCIe Descriptors

**[A]** `ThermalPolicy` carries slowdown and shutdown trips in deci-Celsius (850 / 950 on every nonzero row; UNVERIFIED per SKU, see above) and an `acoustic_deci_c: Option<u32>` that is `None` on every row because no acoustic trip value is established in the sources read. `PcieGen` encodes the standard rate table (2.5/5/8/16/32 GT/s; speed codes 1..5 per the `ctrl2080bus.h` field semantics already decoded in `telemetry.rs`) and raw theoretical bandwidth `rate × lanes` in Gbit/s with no encoding overhead deducted. **[A]**

## ECC and Retired-Page Accounting

**[A]** `EccState` mirrors the `RUSD_MEM_ERROR_COUNTS` layout (corrected = single-bit, uncorrected = double-bit; volatile and aggregate counter pairs). `record` adds deltas with checked arithmetic and retires one page per double-bit error; `status` is `Healthy`, `Degraded` (any double-bit count above zero), or `RetirementThresholdExceeded` once `retired_pages` reaches the caller-set threshold. `reset_volatile` clears only the volatile pair; aggregate counters and the retired-page total persist. **[A]**

## Throttle-Reason Evaluator

**[A]** `evaluate_throttle` returns a `reasonMask` in the `cl00de.h` bit positions: temperature at/above the slowdown trip sets SW thermal (bit 5), at/above shutdown also sets HW thermal (bit 6); power draw above the limit sets SW power cap (bit 2); the hardware-slowdown input sets bit 3; the idle input sets bit 0 only when no other reason is active (model rule). `clamp_clock_khz` applies the domain ceiling always and an optional slowdown cap while any thermal bit is active. **[A]**

## Telemetry Seam and Unlock Parity

**[A]** `report_from_snapshot` reads `GpuTelemetrySnapshot` (temperature, power draw/limit, graphics/memory clocks, PCIe speed/width codes), falls back to the generation policy default only when the snapshot carries no limit, decodes PCIe speed codes 1..5 to `PcieGen` (code 6 and above decode to `None`), and evaluates throttle reasons against the generation thermal row. No artificial NVML, power, or clock restriction is introduced anywhere in the model: every clamp bound comes from the caller-supplied policy row, and in-range requests pass through unchanged. **[A]**

## UNVERIFIED Items

- All per-SKU VBIOS/GSP power-limit values (min/default/max mW per row above): generation reference defaults, UNVERIFIED per SKU. UNVERIFIED.
- Thermal slowdown/shutdown trip temperatures (850/950 deci-C across rows) and the absent acoustic trip: UNVERIFIED per SKU; `acoustic_deci_c` is `None` until a source pins a value. UNVERIFIED.
- Clock ceiling values per domain (graphics/SM/memory/video columns): UNVERIFIED per SKU; memory figures are effective-transfer ceilings, not necessarily the register clock unit a given VBIOS reports.
- Raw `currentPstate` field encoding beyond the 0..=15 range (`PState::from_raw`): the `PERF_GET_CURRENT_PSTATE` params struct exists in the open header, but the value-to-index mapping is not pinned there. UNVERIFIED.
- ECC retirement policy details (pages retired per double-bit error, threshold choice) are model policy, matched to the `ALLOW_PAGE_RETIREMENT` info index and volatile/aggregate counter layout only; RM's internal retirement rules are UNVERIFIED.
- Rubin row: zeroed with no PCIe generation; no generation data established in the sources read. UNVERIFIED.
- Live GSP-RM execution on Windows WDDM (`[VM]`/`[H]`) remains UNVERIFIED.

## Verification (`[V]`)

**[V]** Host unit tests in [`nvml_policy_model/tests.rs`](../src/nvidia/src/gpu/nvml_policy_model/tests.rs) cover: policy-row well-formedness on all ten nonzero architectures plus the zeroed Rubin row, power-clamp pass-through inside the range and bounding outside it on every row (unlock parity), P-state range edges and the RUSD clock-domain order round-trip, PCIe rate/bandwidth arithmetic and per-arch generation ceilings, throttle-mask bits for idle/thermal/shutdown/power-cap/hardware-slowdown inputs, domain and thermal clock clamps, ECC volatile-vs-aggregate accounting with threshold crossing, volatile reset preserving aggregate and retired totals, overflow failing closed without partial updates, and the `GpuTelemetrySnapshot` seam (limit fallback, PCIe code decode, unknown-code rejection). **[V]**
