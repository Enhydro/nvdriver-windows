# Wave 15 Live RTX 5090 Silicon Bring-Up & R620 GSP-RM Verification Report (`nvdriver-windows`)

**Date:** 2026-12-05  
**Live Silicon Under Test:** NVIDIA GeForce RTX 5090 (`GB202-A`, `PCI\VEN_10DE&DEV_2B85&SUBSYS_176119DA&REV_A1\4&253C4BB5&0&0015`, PCI Bus `00000000:06:00.0`) attached via VFIO inside a disposable Windows 11 Build `26300` KVM/QEMU VM (`Red Hat VirtIO GPU DOD controller` `PCI\VEN_1AF4&DEV_1050` active as fallback display)  
**Driver Under Test:** 100% pure `#![no_std]` Rust WDDM 3.3 kernel miniport `nvdriver_wddm.sys` (`DriverVer = 12/05/2026,0.4.0.0`, canonical test-signed OEM package `oem88.inf`, **zero** C/C++ driver code)  
**Stock Reference Retained:** NVIDIA `621.01` (`oem68.inf`) preserved intact in DriverStore for one-command rollback  

> **Evidence Tags:**
> - `[VM]` = Directly verified live on real VFIO RTX 5090 (`GB202`) silicon running `nvdriver_wddm.sys` inside the KVM/QEMU VM (`0` BSODs, `0` minidumps).
> - `[H]` = bare-metal silicon only; not used anywhere in this report.
> - `[A]` = Static clean-room REA verified against reference `621.01` (`nvlddmkm.sys` / `rm.elf`).
> - `[O]` = Directly observed live against stock `621.01` (`Wave 14` baseline).
> - `[V]` = Verified offline by `tools/validate_all.ps1` **6/6 PASS** (`43/43` Rust tests + `7/7` PE gate self-tests).

---

## 1. Executive Summary (`[VM]`)

Wave 15 achieved full live hardware bring-up of `nvdriver_wddm.sys` (`v0.4.0.0`) on a live **NVIDIA GeForce RTX 5090 (`GB202`, `0x2b85`)**:

1. **Full Live R620 (`621.01`) GSP-RM Silicon Boot to `GspReady` (`[VM]`):**
   - `DxgkDdiStartDevice` enumerated PCI BAR0 (`64 MiB`), BAR1 (`32 GiB` ReBAR), BAR2 (`32 MiB`), verified `PMC_BOOT_0 = 0x1b2000a1` / `PMC_BOOT_42 = 0x1b2a1000` (`GB202`), loaded DriverStore firmware (`gsp_ga10x.bin`, `fmc_gb202.bin`, `bootloader_gb202.bin`), executed FSP Chain-of-Trust (`NVDM_TYPE_COT`), booted GSP BootROM -> GSP-FMC -> WPR2 (`0x07f11200..0x07f5d000`) -> LibOS3 -> R620 V2 `msgq`, completed `GMCAPI_CMD_GSP_INIT (0x0001_0001)` with **`NV_OK` (`0`)** and a **`1,112`-byte (`0x458`) live TLV response**, decoded live `GspStaticConfigInfo`, and transitioned to **`GspReady` (`GspDone ready=1, status=NV_OK, bus=6`)**.
2. **Clean R620 Unload & Zero-SBR Re-Boot Cycle (`[VM]`):**
   - `Disable-PnpDevice` sends R620 `GMCAPI_CMD_GSP_UNLOAD (0x0001_0004)` -> GSP-RM cleanly tears down WPR2 (`0x7ffffe00..0x0`) and halts (`CPUCTL = 0x410`, `halted = 1`, zero leaked DMA buffers).
   - `Enable-PnpDevice` immediately cold-boots FSP -> GSP-FMC -> `GspReady` in `0 ms` wait (`FspWait = 0`) with **zero Secondary Bus Reset (SBR)** and **zero VM reboots**.
3. **Automatic Zero-Reboot WPR2 Recovery (`[VM]`):**
   - Sanctioned Windows `pci.sys` V2 `SecondaryBusReset` (`GUID_DEVICE_RESET_INTERFACE_STANDARD`) is wired in `kernel-wddm/src/pci.rs` + `kernel-wddm/src/gsp_session.rs` as automatic recovery whenever a prior abnormal driver exit leaves WPR2 locked, verified across 5 consecutive zero-reboot live installs.
4. **Live `\\.\NvAdminDevice`, `D3DKMTEscape`, `UMDRIVERPRIVATE`, & Live VRAM Telemetry (`[VM]`):**
   - `tools/live_wire_probe` passed **100%** live against `nvdriver_wddm.sys` `v0.4.0.0` across `\\.\NvAdminDevice` (`0x08DE0004` + `0x08DE0008` + AllocRoot/Device/Subdevice/Free + all 19 RM controls returning `"NVIDIA GeForce RTX 5090"` and `"GB202-A"`), `D3DKMTEscape` KMD/Common/RM escapes (with `KMD_NVML_GET_TELEMETRY` reporting live GSP-decoded `32,607 MiB` VRAM), and `KMTQAITYPE_UMDRIVERPRIVATE (0xCDF8)`.
5. **Zero BSODs & Clean PE Hygiene (`[V][VM]`):**
   - Canonical `target/wddm/nvdriver_wddm.sys`: **`102,400` bytes**, SHA-256 `5e702c24519bd4d74aa248d4900d6dd379c6adb5597f2c8e4234602b4e6f8a8e`, **`ntoskrnl.exe` only (37 imports)**, **`largest_stack = 552` bytes** (`<= 1024`), **`simd_instructions = 0`**, **0 Rust/clippy warnings**, `43/43` Rust tests + `7/7` PE gate self-tests passing.

---

## 2. Live RTX 5090 GSP-RM Boot & Telemetry Evidence (`[VM]`)

| Stage / Metric | Live RTX 5090 (`GB202`) Observation (`[VM]`) |
|---|---|
| PnP Instance & Status | `PCI\VEN_10DE&DEV_2B85&SUBSYS_176119DA&REV_A1\4&253C4BB5&0&0015`, `Status: OK`, `Problem: CM_PROB_NONE`, `oem88.inf` (`v0.4.0.0`) |
| FSP Chain-of-Trust | `NVDM_TYPE_COT` (`868 B`) accepted (`error = 0`), GSP BootROM `BR_RETCODE = 3`, GSP-FMC verified & locked live WPR2 |
| Live WPR2 Window | `0x07f11200 .. 0x07f5d000` (programmed dynamically by GSP-FMC below usable FB top `0x07f5f00000`) |
| R620 `GMCAPI_CMD_GSP_INIT` | `cmd = 0x0001_0001` -> `GspGmcRx status = 0x00000000 (NV_OK)`, payload = `0x0458` (`1,112` bytes live TLV) |
| Decoded `gpu_name` / `short_name` | `"NVIDIA GeForce RTX 5090"` / `"GB202-A"` (decoded live from `GspStaticConfigInfo` TLV) |
| Decoded `fb_length` | `0x0000_0007_f5f0_0000` (**`32,607` MiB** usable GDDR7 VRAM, propagated into `RmServer::set_vram_total`) |
| Decoded `bar1_pde_base` / `bar2_pde_base` | `0x0000_0007_efb6_2000` / `0x0000_0007_efd7_2000` |
| Decoded Internal RM Handles | `internal_client = 0xc2000006`, `internal_device = 0xabcd0080` |
| Final Boot State | `GspReady`, `GspDone a=0x00000001 (ready=1) b=0x00000000 (NV_OK) c=0x00000006 (PCI Bus 6)` |
| Live R620 Unload (`Disable-PnpDevice`) | `GMCAPI_CMD_GSP_UNLOAD (0x0001_0004)` -> `GspUnload halted=1, CPUCTL=0x00000410, WPR2=0x7ffffe00..0x00000000`, `0` leaked DMA buffers |
| Live Re-Boot (`Enable-PnpDevice`) | `FspWait = 0 ms`, **0 SBR needed**, immediate `GspReady` -> `GspDone ready=1, NV_OK` |

---

## 3. Root Causes Solved During Live Silicon Bring-Up (`[A][VM]`)

| # | Symptom on Live RTX 5090 | Root Cause (`[A]`) | Fix Implemented (`[VM]`) |
|---|---|---|---|
| **1** | R620 GSP-RM rejected R580-era `GSP_ARGUMENTS_CACHED` / LibOS2 layout | R620 `621.01` requires `"GSP "` (`0x00c8` B) shifted queue geometry, LibOS3 `OOMRPT` (`0x4000` B), `GspFwWprMeta` `crash_report_dma`, and `GB20X_PMU_RESERVED = 0x0090_0000` | Updated `ga10x_gsp.rs`, `gsp_boot.rs`, and `gsp_session.rs` to exact R620 `621.01` layouts |
| **2** | Stale WPR2 lock after abnormal teardown required manual VM reboot | GSP-FMC refuses boot when WPR2 is already locked; cold reset needed PCIe Secondary Bus Reset | Wired sanctioned `pci.sys` `GUID_DEVICE_RESET_INTERFACE_STANDARD` V2 `SecondaryBusReset` (`kernel-wddm/src/pci.rs`) as automatic recovery |
| **3** | `480+` `osReadRegistryDword` assertion traps (`rm.elf` `0x1030d88`) | `bRegistryInitialized` stayed `0` unless `GMCAPI_CMD_GSP_INIT` included at least one registry TLV entry (`621.01` `0x1401ad4f7..0x1401ad55a`) | Added minimal registry TLV (`tag 0x3070 = "RmGspLogLevel\0"`, `tag 0x3071 = 0u32`) in `src/nvidia/src/gpu/gsp_rpc.rs` |
| **4** | `LOGRM` spin in `rm.elf` `0x101d6e8` + `BAR0[0x8802c]` PRI fault (`0xbadf1100`) | `tag 0x0010..0x0011` carries `pciConfigMirrorBase`/`Size`; Blackwell `GB202` mirrors full 4 KiB PCIe config space at `NV_EP_PCFGM_BASE = 0x0009_2000` (not legacy `0x88000`) | Fixed `tag 0x0010 = 0x0009_2000` and `tag 0x0011 = 0x1000` (`BAR0[0x92000]=0x2b8510de`, `BAR0[0x9202c]=0x176119da`) -> `GMCAPI_CMD_GSP_INIT` returned `NV_OK` + `0x458` B TLV |
| **5** | `GET_GSP_STATIC_INFO (0x41)` returned `0x2a` (`NV_ERR_NOT_SUPPORTED`) & legacy `0x2f` unload didn't halt GSP | R620 returns `GspStaticConfigInfo` inline inside the `GMCAPI_CMD_GSP_INIT` TLV reply and uses `GMCAPI_CMD_GSP_UNLOAD (0x0001_0004)` with 8-byte `0u64` flags | Added `GspStaticConfigInfo::decode_r620_gsp_init_tlv`, removed deprecated `0x41`/`0x4a` post-init calls, and switched `stop_live` to `0x0001_0004` |
| **6** | `CreateFileW(\\.\NvAdminDevice)` failed with `ERROR_NO_SUCH_DEVICE (433)` | `IoCreateDevice` called outside `DriverEntry` (inside `DxgkDdiAddDevice`) leaves `DO_DEVICE_INITIALIZING (0x80)` set at `DEVICE_OBJECT+0x30` | Cleared `DO_DEVICE_INITIALIZING` in `kernel-wddm/src/admin.rs` (`kernel-wddm/src/nt.rs`) |
| **7** | `sleep_us` risked IRQL violations during live RPC polling & VRAM telemetry defaulted to static size | `KeDelayExecutionThread` requires `PASSIVE_LEVEL`; `RmServer` needed live `fb_length` from GSP | Made `sleep_us` IRQL-safe (`SpinLock::at_or_above_dpc()` bounded spin), wired `LiveGspForwarder`, and added `RmServer::set_vram_total` (`32,607` MiB live) |

---

## 4. Live Wire Probe & Parity Suite Results (`[VM]`)

### 4.1 Clean-Room Wire Probe (`tools/live_wire_probe`) — **100% PASS (`[VM]`)**
- **`\\.\NvAdminDevice`:**
  - `IOCTL 0x08DE0004` (`mode 1` WDDM -> `count = 1`, `adapter_id = 0x600`; `mode 2` TCC -> `count = 0`).
  - `IOCTL 0x08DE0008` full lifecycle: `NV01_ROOT_CLIENT` (`0x05000003`) -> `NV01_DEVICE_0` & `NV20_SUBDEVICE_0` (`0x0500002a`) -> **19 RM controls (`0x0500002b`)** returning `NV_OK` (`"NVIDIA GeForce RTX 5090"`, `"GB202-A"`, `GB202` arch/PCI/BARs/P-state/GID/GSP telemetry) -> `RM_FREE` (`0x0500000c`).
- **`D3DKMTEscape` & `D3DKMTQueryAdapterInfo`:**
  - `KMTQAITYPE_UMDRIVERPRIVATE (0xCDF8)` -> `NTSTATUS = 0x0`.
  - `KMD_ADAPTER_INFO (0x01000001)`, `KMD_GET_VRAM_MEMORY_INFO (0x01000012)`, `KMD_NVML_GET_TELEMETRY` (**live `32,607` MiB VRAM** from GSP-RM), Common escapes, and RM escapes -> `NTSTATUS = 0x0`, `hdr+0x2c = 1`, `rm_status = 0x0`.

### 4.2 Wave 15 Parity Scorecard (`tools/replay_parity_suite.ps1`) (`[VM]`)
Ran against the Wave 14 stock baseline (`target/captures/stock-621.01-rtx5090/` -> `target/captures/nvdriver-wave15-rtx5090/parity_scorecard.json`, excluded from git):
- `stock_gpu_count: 6`, `nvdriver_gpu_count: 6` (PnP device enumeration matches).
- **Honest Remaining Gaps (Wave 16 Scope):**
  - Clean-room `nvdriver_wddm.inf` intentionally does **not** bundle proprietary NVIDIA user-mode binaries (`nvml.dll`, `nvcuda64.dll`, `nv-vk64.json`, `nvwgf2umx.dll`).
  - Stock `nvidia-smi` opens `\\.\NvAdminDevice` cleanly on `nvdriver_wddm.sys` and currently returns `Failed to initialize NVML: Unknown Error` — completing full live `nvidia-smi -q` requires forwarding additional NVML RM controls and maintaining a full Windows-to-GSP handle shadow table for `GSP_RM_ALLOC` / `GSP_RM_CONTROL`.
  - `vulkaninfo` reports no Vulkan ICD (`vulkan_present: false`) until Vulkan ICD registration + live UMD WDDM command submission / VidMm page-table backing are brought up in Wave 16.

---

## 5. Final Validation Gate (`[V]`) & Rollback

- **`tools/validate_all.ps1`:** **6 / 6 PASS** (`cargo fmt --check`, `cargo clippy -- -D warnings`, `43/43` Rust tests, `7/7` PE gate self-tests).
- **`target/wddm/nvdriver_wddm.sys` (`v0.4.0.0`):** `102,400` bytes, SHA-256 `5e702c24519bd4d74aa248d4900d6dd379c6adb5597f2c8e4234602b4e6f8a8e`, `ntoskrnl.exe` only (**37** imports), `largest_stack = 552`, `simd_instructions = 0`.
- **One-Command Rollback to Stock `621.01` (`oem68.inf`):**
  ```powershell
  pnputil /add-driver "C:\Windows\System32\DriverStore\FileRepository\nv_dispi.inf_amd64_20f49c6eb5c9b39b\nv_dispi.inf" /install
  ```
