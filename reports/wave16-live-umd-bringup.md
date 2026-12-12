# Wave 16 — Live RTX 5090 UMD Bring-Up (`nvidia-smi`, Live CUDA 13.5 Discovery, WDDM 2.4 & Vulkan ICD Init)

**Evidence-tag note (G-ACC-2):** this run used a KVM/QEMU VM with the RTX 5090 passed through. Per `AGENTS.md`, that is `[VM]` (VFIO VM), not `[H]` (bare metal); the former `[H]` tags in this report were corrected. See [docs/GATE_ACCEPTANCE_AUDIT.md](../docs/GATE_ACCEPTANCE_AUDIT.md) O1.

- **Date:** 2026-12-05
- **Driver:** `nvdriver_wddm.sys` (`DriverVer = 12/05/2026,0.5.1.5`, installed as `oem21.inf`, 100% pure `#![no_std]` Rust, zero C/C++ driver code)
- **Canonical Artifact:** `target/wddm/nvdriver_wddm.sys` (`111,616` bytes, SHA-256 `d9e2db2a7d27b1ee42920eba7c2b314ee8dd9ec779a1929c836986c459b9d373`)
- **Target Hardware (`[VM]`):** VFIO-attached NVIDIA GeForce RTX 5090 (`GB202`, `PCI\VEN_10DE&DEV_2B85&SUBSYS_176119DA&REV_A1\4&253C4BB5&0&0015`, PCI Bus `6`, Windows 11 Build `26300` KVM/QEMU VM with `Red Hat VirtIO GPU DOD controller` active as fallback display; stock `621.01` intact on `oem68.inf`)
- **Safety Record:** **ZERO BSODs, ZERO VM reboots** across all Wave 16 iterations.

---

## 1. Evidence Legend

- `[A]` Static clean-room reverse-engineering / WDK specification audit
- `[O]` Live runtime observation against stock NVIDIA `621.01` driver
- `[V]` Offline automated validation (`cargo fmt`, `cargo clippy -D warnings`, `cargo test`, PE32+ kernel hygiene gate)
- `[VM]` Live execution on VFIO-attached NVIDIA GeForce RTX 5090 silicon running `nvdriver_wddm.sys`

---

## 2. Executive Summary

Wave 16 brings up stock NVIDIA user-mode components directly on our pure-Rust WDDM miniport (`nvdriver_wddm.sys`) over live RTX 5090 GSP-RM (`620.67.01`):

1. **Live `nvidia-smi` & `nvml.dll` over `\\.\NvAdminDevice` + WDDM 2.4 (`[VM]`):**
   - `nvidia-smi` exits `0` with **zero `ERR!` cells**: reports live **`NVIDIA GeForce RTX 5090`**, **`WDDM`**, **`28–29 C`** live GPU silicon temperature (`28.30–29.40 C` in `nvidia-smi -q`), **`P0`**, **`41–43W / 575W`** (`Average 3.26 W`, `Instantaneous 6.28 W`), **`0MiB / 32607MiB`** VRAM, **`CUDA UMD Version: 13.5`**, **`GPU UUID: GPU-a169f577-172e-bbb9-ce7b-db1b7929cfa2`**, **`GPU Part Number: 2B85-300-A1`**, **`GSP Firmware Version: 620.67.01`**, and live **`GPU Current T.Limit Temp: 61–62 C`**.
   - Up-leveled `nvdriver_wddm.sys` to **WDDM 2.4** (`DXGKDDI_INTERFACE_VERSION_WDDM2_4 = 0x9006`, `DXGK_DRIVERCAPS.WDDMVersion = 0x2400`, **64** compile-time `offset_of!`-proven WDDM DDI slots) and wired `DXGKQAITYPE_ADAPTERPERFDATA (25)` (`0x35`-byte `#pragma pack(1)` struct) directly to live RTX 5090 GSP-RM thermal telemetry (`NV2080_CTRL_CMD_THERM_POLICY_GET_STATUS` `0x2080_852b`).
2. **Live CUDA 13.5 (`nvcuda.dll` -> `nvcuda64.dll` -> `nvdxgdmal64.dll`) Bring-Up (`[VM]`):**
   - Stock NVIDIA CUDA driver DLL (`621.01`, CUDA 13.5) initializes and enumerates our RTX 5090 cleanly over `D3DKMTQueryAdapterInfo(UMDRIVERPRIVATE)` + `D3DKMTEscape` + live GSP-RM:
     - `cuInit(0) == 0` (`CUDA_SUCCESS`)
     - `cuDriverGetVersion == 13050` (CUDA 13.5)
     - `cuDeviceGetCount == 1`
     - `cuDeviceGetName == "NVIDIA GeForce RTX 5090"`
     - `cuDeviceTotalMem_v2 == 32607 MiB`
     - Compute Capability `12.0` (`sm_120`), **`170` SMs** (queried live from RTX 5090 GSP-RM via 10,332-byte `NV2080_CTRL_CMD_GR_GET_GLOBAL_SM_ORDER` `0x2080_121b` over `D3DKMTEscape`), `PCI_BUS = 6`, `UUID = a169f577172ebbb9ce7bdb1b7929cfa2`, `MAX_THREADS_PER_BLOCK = 1024`, `WARP_SIZE = 32`, `MAX_THREADS_PER_MP = 1536`, `VMM = 1`.
3. **Live Vulkan ICD (`nvoglv64.dll`) Initialization Progress (`[VM]`):**
   - `vulkan-1.dll` discovers `nv-vk64.json` and loads `nvoglv64.dll`; `nvoglv64.dll` completes `UMDRIVERPRIVATE (0xCDF8)`, `KMD_QUERY_REGISTRY (0x0100_0003)`, `COMMON_DRS_QUERY (0x0200_000c)`, `KMD_QUERY_CAPS_69 (0x0100_0069)`, `CreateProcess`, `CreateDevice`, `KMD_GET_DEVICE_CONTEXT_HANDLE (0x0100_0057)`, and loads `nvgpucomp64.dll` cleanly with zero unhandled escapes during ICD init.

---

## 3. Technical Changes Implemented

### 3.1 Live GSP-RM Forwarding (`\\.\NvAdminDevice` & `D3DKMTEscape`)
- **`kernel-wddm/src/admin.rs` & `kernel-wddm/src/nt.rs` & `kernel-wddm/defs/ntoskrnl.def`:**
  - Unified `\\.\NvAdminDevice` onto `ACTIVE_ADAPTER_CTX.rm_server` and added `PASSIVE_LEVEL` `MmCopyVirtualMemory` (`copy_from_user` / `copy_to_user`, bringing `ntoskrnl.exe` imports to **39**).
  - Marshals pointer-bearing `NVOS54` (`0x0500_0024` `RM_CONTROL`) parameter buffers and `NV2080_CTRL_CMD_BUS_GET_INFO` (`0x2080_1802` -> `0x2080_1823` V2) at `PASSIVE_LEVEL` before acquiring `state_lock`.
  - Added `IOCTL_NV_ADMIN_CLEAR_KLOG (0x08DE_00F4)` in `kernel-wddm/src/klog.rs`.
- **`src/nvidia/src/gpu/gsp_rpc.rs` & `kernel-wddm/src/gsp_session.rs`:**
  - Ported `RmControlHeader` (`0x28` B), `RmAllocHeader` (`0x20` B), `FreePayload` (`0x10` B), and `pack_rpc_chunk_620`.
  - Implemented `GspRuntimeSession::forward_rm_control_live` using GSP's pre-allocated internal shadow handles (`internal_client = 0xc2000006`, `internal_device = 0xabcd0080`, `internal_subdevice = 0xabcd2080`), 128 KiB NonPagedPool `wire_buf`, and full `CONTINUATION_RECORD (0x47)` TX splitting & RX reassembly (live-verified on 96 KiB `0x2080_a637`, 54 KiB `0x2080_a612`, and 10.3 KiB `0x2080_121b`).
  - Wired `GspRuntimeSession::dispatch_escape` to forward flat `NV0080`/`NV2080` `RM_CONTROL_INLINE (0x0500_002b)` calls over `D3DKMTEscape` directly to live RTX 5090 GSP-RM.
  - Added `GspRuntimeSession::query_live_temp_deci_c` calling `NV2080_CTRL_CMD_THERM_POLICY_GET_STATUS` (`0x2080_852b`, `0xcfc` B) over live GSP-RM (`TjMax = 90 C` minus live `T.Limit` at `+0x2e0`).

### 3.2 WDDM 2.4 Upgrade & Live Telemetry Path
- **`src/common/abi/src/wddm.rs` & `kernel-wddm/src/dxgk.rs` & `src/nvidia/src/rmapi/mod.rs`:**
  - Upgraded `DriverInitializationData.version` to `DXGKDDI_INTERFACE_VERSION_WDDM2_4 (0x9006)` and `DXGK_DRIVERCAPS.WDDMVersion` / `WddmDeviceCaps` to `0x2400`.
  - Wired **8** additional WDDM 2.2/2.4 display DDIs (`SetTimingsFromVidPn`, `SetTargetGamma`, `SetTargetContentType`, `SetTargetAnalogCopyProtection`, `SetTargetAdjustedColorimetry`, `DisplayDetectControl`, `QueryConnectionChange`, `ExchangePreStartInfo`) with compile-time `offset_of!` proofs against WDK `dispmprt.h` (**64** total wired DDI slots).
  - Implemented `DXGKQAITYPE_QUERYCOLORIMETRYOVERRIDES (19)`, `DXGKQAITYPE_NODEPERFDATA (24)`, `DXGKQAITYPE_ADAPTERPERFDATA (25)` (handling `#pragma pack(1)` `sizeof(DXGK_ADAPTER_PERFDATA) == 0x35`), `DXGKQAITYPE_ADAPTERPERFDATA_CAPS (26)`, and `DXGKQAITYPE_GPUVERSION (27)`.
  - Fixed `NV00DE_RUSD` (`0x00de`) mapping fallback in `handle_map_memory_dma` (`0x0500_001B`, 48-byte `NVOS33` layout) to return `NV_ERR_NOT_SUPPORTED (0x56)`, triggering `nvml.dll`'s `D3DKMTQueryAdapterInfo(KMTQAITYPE_ADAPTERPERFDATA = 62)` live thermal path.

### 3.3 `UMDRIVERPRIVATE` (`0xCDF8`), Client Signatures & CUDA/Vulkan Escapes
- **`src/common/abi/src/wddm.rs`:**
  - Accepted `"NV**"` / `"NVDX"` / `"NVGL"` / `"NVKM"` client signatures (`(client_signature >> 16) == 0x4E56`).
  - Added CUDA & Vulkan/GL escape opcodes: `0x0100_0003`, `0x0100_002b`, `0x0100_0057`, `0x0100_0069`, `0x0100_0107`, `0x0100_0113`, `0x0100_0162`, `0x0100_0170`, `0x0100_0171`, `0x0200_000c`.
- **`src/nvidia/src/rmapi/mod.rs` & `src/nvidia/src/rmapi/controls.rs`:**
  - Populated `UMDRIVERPRIVATE (0xCDF8)` fields parsed by `nvdxgdmal64.dll` / `nvcuda64.dll` / `nvml.dll`: `+0x00f0` (`impl_id`), `+0x13d7` (`bus_type = 3` PCIe), `+0x144f/+0x1457/+0x1537` & `+0x18a3..+0x18af` & `+0x3e84/+0x3e88` (PCI domain/bus/dev), `+0x15cb` (16-byte GPU UUID), `+0x1763` (`0x3200`), `+0xb968` (64-bit total VRAM bytes `32,607` MiB), `+0xb998/+0xb99c` (compute/graphics class list led by `0xcec0` `BLACKWELL_COMPUTE_B`), `+0xccf8` (UTF-16LE adapter name), `+0xcd78` (ASCII branch `"r620_97-3"`).
  - Handled 48B `0x0500_0003` (`RM_ALLOC_NVOS21` / NVOS64), `NV0000` attach/detach/topology controls (`0x0000_0215`/`0216`/`021b`/`0279`/`0289`/`0290`), `0x2080_0406` timer correlation, and `0x0000_0101` pointer preservation.

---

## 4. Live Verification Results (`[VM]` on `v0.5.1.5`, `oem21.inf`)

### 4.1 `nvidia-smi` (`rc = 0`, zero `ERR!` cells)
```text
+-----------------------------------------------------------------------------------------+
| NVIDIA-SMI 621.01                 KMD Version: 000.0         CUDA UMD Version: 13.5     |
+-----------------------------------------+------------------------+----------------------+
| GPU  Name                  Driver-Model | Bus-Id          Disp.A | Volatile Uncorr. ECC |
| Fan  Temp   Perf          Pwr:Usage/Cap |           Memory-Usage | GPU-Util  Compute M. |
|                                         |                        |               MIG M. |
|=========================================+========================+======================|
|   0  NVIDIA GeForce RTX 5090      WDDM  |   00000000:00:00.0 N/A |                  N/A |
|  0%   29C    P0             43W /  575W |       0MiB /  32607MiB |      0%      Default |
|                                         |                        |                  N/A |
+-----------------------------------------+------------------------+----------------------+
```

Selected live `nvidia-smi -q` fields (`[VM]`):
- `Product Name`: `NVIDIA GeForce RTX 5090`
- `GPU UUID`: `GPU-a169f577-172e-bbb9-ce7b-db1b7929cfa2`
- `GPU Part Number`: `2B85-300-A1`
- `GSP Firmware Version`: `620.67.01`
- `FB Memory Usage Total`: `32607 MiB`
- `GPU Current Temp`: `28.30 C` – `29.40 C` (tracking live `GPU Current T.Limit Temp`: `62 C` – `61 C`)
- `Average Power Draw`: `3.26 W`, `Instantaneous Power Draw`: `6.28 W`, `Current Power Limit`: `575.00 W`

### 4.2 Live CUDA 13.5 (`nvcuda.dll` -> `nvcuda64.dll`)
```text
cuInit=0 drvVer=13050 count=1 name="NVIDIA GeForce RTX 5090" mem=32607MiB CC=12.0 SMs=170 PCI_BUS=6 UUID=a169f577172ebbb9ce7bdb1b7929cfa2
MAX_THREADS_PER_BLOCK=1024 WARP_SIZE=32 MAX_THREADS_PER_MP=1536 VMM=1
cuCtxCreate_v2=101
```

---

## 5. Offline Validation Gate Summary (`[V]`)

`tools\validate_all.ps1` passed **6/6**:
1. `cargo fmt --check` (workspace) — **PASS**
2. `cargo fmt --check` (`kernel-wddm`) — **PASS**
3. `cargo clippy -D warnings` (workspace) — **PASS** (`0` warnings)
4. `cargo test` (workspace) — **PASS** (`7/7` `nv-win-abi` + `39/39` `nv-win-core` = **46/46** tests)
5. Pure-Rust WDDM `.sys` build — **PASS** (`111,616` bytes, SHA-256 `d9e2db2a7d27b1ee42920eba7c2b314ee8dd9ec779a1929c836986c459b9d373`)
6. PE32+ kernel hygiene gate — **PASS** (`machine = 0x8664`, `subsystem = 1`, `ntoskrnl.exe = 39` imports, `largest_stack = 552 <= 1024`, `simd_instructions = 0`, `7/7` gate self-tests)

---

## 6. Known Boundaries & Wave 17 Targets

Observed honestly on live `v0.5.1.5` (`[VM]`):
- **CUDA context creation & kernel launch:** `cuCtxCreate_v2` currently returns `101` (`CUDA_ERROR_INVALID_DEVICE`) cleanly without crashing; Wave 17 will populate the remaining `UMDRIVERPRIVATE` engine/channel metadata (`+0x77ff`), per-client GSP shadow handles (`GSP_RM_ALLOC` / `FREE`), and live VidMm paging/GPFIFO command submission.
- **Vulkan physical device enumeration:** `nvoglv64.dll` completes ICD initialization and loads `nvgpucomp64.dll`, but `vk_icdEnumerateAdapterPhysicalDevices` currently reports `0` physical devices (`0xa80(%rcx) == 0`); Wave 17 will populate the OpenGL/Vulkan adapter capability block in `UMDRIVERPRIVATE` and `CreateDevice`/`CreateContext` private data.
- **Minor `nvidia-smi` polish:** `Bus-Id` in `nvidia-smi` displays `00000000:00:00.0` (while CUDA reports `PCI_BUS = 6`), and `KMD Version` displays `000.0` because `nvml.dll` parses the last 5 digits of `DriverVersion` (`0.5.1.5` vs NVIDIA's `32.0.16.2101`).
