# Parity Status Dashboard

Aggregated offline audit status. Evidence tags: `[A]` static mechanical audits, `[V]` offline test verification. Offline `[A]`/`[V]` green checks do not constitute `[VM]`/`[H]` runtime verification on any live adapter or VM.

Overall: **PASS** (10/10 sections passing)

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
| Docs Links | PASS | files=31 checked=101 broken=0 |
| Klog Tags | PASS | unique=310 sites=368 violations=0 |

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
- DDI handlers total=90 by_classification={'trivial_noop': 21, 'not_supported': 3, 'logging_or_partial': 10, 'implemented': 56}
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

Status: **PASS** — files=31 checked=101 broken=0

## Klog Tags

Status: **PASS** — unique=310 sites=368 violations=0
- long_tags (>8 bytes, warnings): 67
- 8-byte-prefix collisions (warnings): 5
- unresolved param-tag calls: 2

Offline `[A]`/`[V]` green checks do not constitute `[VM]`/`[H]` runtime verification on any live adapter or VM.
