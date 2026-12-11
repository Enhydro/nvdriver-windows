# UMD ABI Audit

Static audit by `tools/audit_umd_abi.py`. Evidence tags: `[A]` static mechanical audit; `[V]` offline test verification. Not a runtime claim about `nvdriver_umd64.dll` behavior on a live adapter.

Result: **PASS**

| Check | Status | Detail |
|---|---|---|
| `manifest_lib_name_cdylib` | PASS | lib.name='nvdriver_umd64' crate-type=['cdylib', 'rlib'] |
| `manifest_warp_delegate_feature` | PASS | features=['default', 'warp-delegate'] |
| `manifest_release_panic_abort` | PASS | profile.release.panic='abort' |
| `manifest_zero_external_deps` | PASS | zero external dependencies |
| `export_open_adapter10_2` | PASS | found=True line=35 no_mangle=True extern_system=True |
| `abi_device_funcs_size_and_slots` | PASS | slots=150 (expected 150) size_assertion={'struct': 'D3D11DdiDeviceFuncs', 'line': 571, 'size': '0x4b0'} |
| `abi_dxgi_base_sizes` | PASS | DxgiDdiBaseFunctions={'struct': 'DxgiBaseFunctions', 'line': 467, 'size': '0x38'}; Dxgi1_3DdiBaseFunctions={'struct': 'Dxgi13Functions', 'line': 481, 'size': '0x90'} |
| `abi_arg_sizes` | PASS | D3D10DdiArgOpenAdapter={'struct': 'D3D10DdiArgOpenAdapter', 'line': 403, 'size': '0x28'}; D3D10_2DdiAdapterFuncs={'struct': 'D3D10_2DdiAdapterFuncs', 'line': 410, 'size': '0x28'}; D3D10DdiArgCreateDevice={'struct': 'D3D10DdiArgCreateDevice', 'line': 426, 'size': '0x58'} |
| `warp_delegate_system32_load` | PASS | LOAD_LIBRARY_SEARCH_SYSTEM32=0x800:True d3d10warp_load='utf16 char array' |
| `no_forbidden_nvidia_refs` | PASS | zero forbidden proprietary NVIDIA references in umd src |

- D3D11DdiDeviceFuncs slots: 150

