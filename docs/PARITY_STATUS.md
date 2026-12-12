# Parity Status Dashboard

Aggregated offline audit status. Evidence tags: `[A]` static mechanical audits, `[V]` offline test verification. Offline `[A]`/`[V]` green checks do not constitute `[VM]`/`[H]` runtime verification on any live adapter or VM.

Overall: **PASS** (13/13 sections passing)

| Section | Status | Summary |
|---|---|---|
| INF Hygiene | PASS | 5/5 hygiene checks passed |
| Architecture & PCI Matrix | PASS | arch_count=11 pci_matched=95 |
| WDDM DDI & Display Coverage | PASS | display slots wired=35/35 null=0 (slot wiring only; scanout [VM] pending) |
| Clean-Room UMD ABI | PASS | device_func_slots=150 violations=0 |
| Control Panel ABI Coverage | PASS | covered=14/41 codecs=16 cpl_invokes=14 |
| Unlock Parity | PASS | violations=0 |
| Pure-Rust & Zero-External-Deps | PASS | c_cpp_files=0 cargo_toml=7 cargo_lock=5 violations=0 |
| Provenance & Host Safety | PASS | 6/6 provenance/script checks passed |
| Docs Links | PASS | files=143 checked=738 broken=0 |
| Klog Tags | PASS | unique=342 sites=443 violations=0 |
| Generated Docs Freshness | PASS | checked=20 stale=0 |
| Model-to-KMD Wiring | PASS | models=57 wired=2 partial=23 unwired=32 |
| KMD Wiring Readiness | PASS | items=40 ready=24 wdk_probe=11 hardware_gate=5 |

## INF Hygiene

Status: **PASS** `[V]` — 5/5 hygiene checks passed
- clean_room: PASS
- required_sections: PASS
- driverver: PASS
- pci_ids: PASS
- copyfiles: PASS

## Architecture & PCI Matrix

Status: **PASS** `[V]` — arch_count=11 pci_matched=95
- architectures fully mapped: 11
- PCI matched: 95 (wddm-stub auditor matched_count=95)

## WDDM DDI & Display Coverage

Status: **PASS** `[V]` — display slots wired=35/35 null=0 (slot wiring only; scanout [VM] pending)
- DDI handlers total=90 by_classification={'trivial_noop': 16, 'not_supported': 4, 'logging_or_partial': 4, 'implemented': 66}
- DxgkCbNotifyInterrupt call sites: 1
- DxgkCbNotifyDpc call sites: 1
- VSync timer-fallback sites: 0
- Slot wiring is a code-coverage metric; scanout/presentation remains [VM] pending (GATE_ACCEPTANCE_AUDIT.md O11)

## Clean-Room UMD ABI

Status: **PASS** `[V]` — device_func_slots=150 violations=0

## Control Panel ABI Coverage

Status: **PASS** `[V]` — covered=14/41 codecs=16 cpl_invokes=14
- kernel_handled=41
- gap_counts={'codec_missing': 25, 'cpl_missing': 27}
- highlighted: KMD_GET_PCI_LOCATION gaps=none, KMD_QUERY_NVENC_CAPS gaps=none, KMD_CUDA_GET_P2P_CAPS gaps=none

## Unlock Parity

Status: **PASS** `[V]` — violations=0

## Pure-Rust & Zero-External-Deps

Status: **PASS** `[V]` — c_cpp_files=0 cargo_toml=7 cargo_lock=5 violations=0
- inventory checks: {'no_c_cpp_files': True, 'crate_root_attributes': True, 'kernel_panic_abort': True}

## Provenance & Host Safety

Status: **PASS** `[V]` — 6/6 provenance/script checks passed

## Docs Links

Status: **PASS** `[V]` — files=143 checked=738 broken=0

## Klog Tags

Status: **PASS** `[V]` — unique=342 sites=443 violations=0
- long_tags (>8 bytes, warnings): 65
- 8-byte-prefix collisions (warnings): 4
- unresolved param-tag calls: 3

## Generated Docs Freshness

Status: **PASS** `[V]` — checked=20 stale=0
- uncheckable: docs/PARITY_STATUS.md
- uncheckable: docs/HANDOFF_STRUCTURE_AUDIT.md
- uncheckable: docs/GATE_LEDGER.md

## Model-to-KMD Wiring

Status: **PASS** `[V]` — models=57 wired=2 partial=23 unwired=32
- child_model: PARTIAL coverage=38% call_sites=14
- color_cursor_model: PARTIAL coverage=6% call_sites=10
- dp_link_model: PARTIAL coverage=3% call_sites=3
- edid: PARTIAL coverage=8% call_sites=2
- evo_gate_model: WIRED coverage=50% call_sites=22
- evo_notifier: PARTIAL coverage=44% call_sites=14
- evo_ring: PARTIAL coverage=15% call_sites=2
- fence_tracker: PARTIAL coverage=18% call_sites=3
- flip_chain_model: PARTIAL coverage=16% call_sites=24
- gate5_rm_sequence_model: PARTIAL coverage=4% call_sites=18
- head_readback: PARTIAL coverage=37% call_sites=42
- hw_gate: WIRED coverage=58% call_sites=46
- irq_demux_model: PARTIAL coverage=11% call_sites=19
- isr_handoff_model: PARTIAL coverage=28% call_sites=15
- mpo_model: PARTIAL coverage=3% call_sites=1
- mst_topology_model: PARTIAL coverage=6% call_sites=3
- nvml_policy_model: PARTIAL coverage=3% call_sites=3
- power_lifecycle_model: PARTIAL coverage=26% call_sites=28
- present_model: PARTIAL coverage=12% call_sites=24
- stop_budget_model: PARTIAL coverage=37% call_sites=32
- submit_model: PARTIAL coverage=2% call_sites=7
- telemetry: PARTIAL coverage=6% call_sites=3
- vblank_notify_model: PARTIAL coverage=8% call_sites=9
- vidpn_model: PARTIAL coverage=23% call_sites=11
- vram_vaspace_model: PARTIAL coverage=3% call_sites=2
- UNWIRED models are offline-only by design until wired into kernel-wddm; counts are informational, not a failure.

## KMD Wiring Readiness

Status: **PASS** `[V]` — items=40 ready=24 wdk_probe=11 hardware_gate=5
- P0: 6 handlers (ready=4, wdk_probe=0, hardware_gate=2)
- Counts are informational: blocked handlers are tracked work, not dashboard failures.

Offline `[A]`/`[V]` green checks do not constitute `[VM]`/`[H]` runtime verification on any live adapter or VM.
