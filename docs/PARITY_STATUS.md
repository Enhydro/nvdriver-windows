# Parity Status Dashboard

Aggregated offline audit status. Evidence tags: `[A]` static mechanical audits, `[V]` offline test verification. Offline `[A]`/`[V]` green checks do not constitute `[VM]`/`[H]` runtime verification on any live adapter or VM.

Overall: **FAIL** (12/13 sections passing)

| Section | Status | Summary |
|---|---|---|
| INF Hygiene | PASS | 5/5 hygiene checks passed |
| Architecture & PCI Matrix | PASS | arch_count=11 pci_matched=95 |
| WDDM DDI & Display Coverage | PASS | display slots wired=35/35 null=0 |
| Clean-Room UMD ABI | PASS | device_func_slots=150 violations=0 |
| Control Panel ABI Coverage | PASS | covered=14/41 codecs=16 cpl_invokes=14 |
| Unlock Parity | PASS | violations=0 |
| Pure-Rust & Zero-External-Deps | PASS | c_cpp_files=0 cargo_toml=7 cargo_lock=5 violations=0 |
| Provenance & Host Safety | PASS | 6/6 provenance/script checks passed |
| Docs Links | FAIL | files=88 checked=390 broken=23 |
| Klog Tags | PASS | unique=339 sites=433 violations=0 |
| Generated Docs Freshness | PASS | checked=14 stale=0 |
| Model-to-KMD Wiring | PASS | models=42 wired=1 partial=17 unwired=24 |
| KMD Wiring Readiness | PASS | items=40 ready=24 wdk_probe=11 hardware_gate=5 |

## INF Hygiene

Status: **PASS** — 5/5 hygiene checks passed
- clean_room: PASS
- required_sections: PASS
- driverver: PASS
- pci_ids: PASS
- copyfiles: PASS

## Architecture & PCI Matrix

Status: **PASS** — arch_count=11 pci_matched=95
- architectures fully mapped: 11
- PCI matched: 95 (wddm-stub auditor matched_count=95)

## WDDM DDI & Display Coverage

Status: **PASS** — display slots wired=35/35 null=0
- DDI handlers total=90 by_classification={'trivial_noop': 20, 'not_supported': 3, 'logging_or_partial': 9, 'implemented': 58}
- DxgkCbNotifyInterrupt call sites: 1
- DxgkCbNotifyDpc call sites: 1
- VSync timer-fallback sites: 1

## Clean-Room UMD ABI

Status: **PASS** — device_func_slots=150 violations=0

## Control Panel ABI Coverage

Status: **PASS** — covered=14/41 codecs=16 cpl_invokes=14
- kernel_handled=41
- gap_counts={'codec_missing': 25, 'cpl_missing': 27}
- highlighted: KMD_GET_PCI_LOCATION gaps=none, KMD_QUERY_NVENC_CAPS gaps=none, KMD_CUDA_GET_P2P_CAPS gaps=none

## Unlock Parity

Status: **PASS** — violations=0

## Pure-Rust & Zero-External-Deps

Status: **PASS** — c_cpp_files=0 cargo_toml=7 cargo_lock=5 violations=0
- inventory checks: {'no_c_cpp_files': True, 'crate_root_attributes': True, 'kernel_panic_abort': True}

## Provenance & Host Safety

Status: **PASS** — 6/6 provenance/script checks passed

## Docs Links

Status: **FAIL** — files=88 checked=390 broken=23
- docs/STOP_DEVICE_LATENCY.md:15: /home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/dxgk.rs:2190
- docs/STOP_DEVICE_LATENCY.md:16: /home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/dxgk.rs:6449
- docs/STOP_DEVICE_LATENCY.md:17: /home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/dxgk.rs:2324
- docs/STOP_DEVICE_LATENCY.md:18: /home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/dxgk.rs:3037
- docs/STOP_DEVICE_LATENCY.md:19: /home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/dxgk.rs:3162
- docs/STOP_DEVICE_LATENCY.md:26: /home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/dxgk/kmdod/vsync.rs:152
- docs/STOP_DEVICE_LATENCY.md:30: /home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/dxgk/kmdod/vsync.rs:67
- docs/STOP_DEVICE_LATENCY.md:36: /home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/dxgk.rs:4609
- docs/STOP_DEVICE_LATENCY.md:40: /home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/dxgk.rs:4374
- docs/STOP_DEVICE_LATENCY.md:51: /home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/hw_exec.rs:2781
- docs/STOP_DEVICE_LATENCY.md:51: /home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/hw_exec.rs:2294
- docs/STOP_DEVICE_LATENCY.md:59: /home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/gsp_session.rs:2213
- docs/STOP_DEVICE_LATENCY.md:60: /home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/hw_exec.rs:48
- docs/STOP_DEVICE_LATENCY.md:67: /home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/gsp_session.rs:278
- docs/STOP_DEVICE_LATENCY.md:68: /home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/gsp_session.rs:1899
- docs/STOP_DEVICE_LATENCY.md:69: /home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/gsp_session.rs:2115
- docs/STOP_DEVICE_LATENCY.md:79: /home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/hw_exec.rs:33
- docs/STOP_DEVICE_LATENCY.md:94: /home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/gsp_session.rs:673
- docs/STOP_DEVICE_LATENCY.md:102: /home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/gsp_session/ampere.rs:2756
- docs/STOP_DEVICE_LATENCY.md:106: /home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/gsp_session/ampere.rs:102
- docs/STOP_DEVICE_LATENCY.md:116: /home/pepe/Projects/nvdriver-wt-stop/kernel-wddm/src/klog.rs:162
- docs/STOP_DEVICE_LATENCY.md:153: /home/pepe/Projects/nvdriver-wt-stop/src/nvidia/src/gpu/stop_budget_model.rs:1
- docs/STOP_DEVICE_LATENCY.md:212: /home/pepe/Projects/nvdriver-wt-stop/src/nvidia/src/gpu/stop_budget_model.rs:1

## Klog Tags

Status: **PASS** — unique=339 sites=433 violations=0
- long_tags (>8 bytes, warnings): 67
- 8-byte-prefix collisions (warnings): 5
- unresolved param-tag calls: 3

## Generated Docs Freshness

Status: **PASS** — checked=14 stale=0
- uncheckable: docs/PARITY_STATUS.md
- uncheckable: docs/HANDOFF_STRUCTURE_AUDIT.md

## Model-to-KMD Wiring

Status: **PASS** — models=42 wired=1 partial=17 unwired=24
- child_model: PARTIAL coverage=25% call_sites=7
- color_cursor_model: PARTIAL coverage=8% call_sites=9
- dp_link_model: PARTIAL coverage=3% call_sites=3
- edid: PARTIAL coverage=8% call_sites=2
- evo_ring: PARTIAL coverage=15% call_sites=2
- fence_tracker: PARTIAL coverage=18% call_sites=3
- head_readback: PARTIAL coverage=42% call_sites=42
- hw_gate: WIRED coverage=80% call_sites=13
- mpo_model: PARTIAL coverage=3% call_sites=1
- mst_topology_model: PARTIAL coverage=6% call_sites=3
- nvml_policy_model: PARTIAL coverage=3% call_sites=3
- power_lifecycle_model: PARTIAL coverage=26% call_sites=28
- present_model: PARTIAL coverage=16% call_sites=13
- stop_budget_model: PARTIAL coverage=37% call_sites=32
- submit_model: PARTIAL coverage=2% call_sites=6
- telemetry: PARTIAL coverage=6% call_sites=3
- vidpn_model: PARTIAL coverage=21% call_sites=9
- vram_vaspace_model: PARTIAL coverage=5% call_sites=2
- UNWIRED models are offline-only by design until wired into kernel-wddm; counts are informational, not a failure.

## KMD Wiring Readiness

Status: **PASS** — items=40 ready=24 wdk_probe=11 hardware_gate=5
- P0: 6 handlers (ready=4, wdk_probe=0, hardware_gate=2)
- Counts are informational: blocked handlers are tracked work, not dashboard failures.

Offline `[A]`/`[V]` green checks do not constitute `[VM]`/`[H]` runtime verification on any live adapter or VM.
