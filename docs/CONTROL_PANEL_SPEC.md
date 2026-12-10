# `nvdriver-cpl` Control Panel parity and safety specification

This document separates user-interface scope from controls that have a verified Windows wire contract. The existence of an escape opcode does not prove that every GPU/driver supports it, that its parameter block is known, or that a setting is safe to change.

Evidence labels:

- **verified from repo** — a constant, codec, implementation, or feature statement exists in this checkout.
- **documented** — public Windows API contract.
- **unverified** — requires driver REA, a typed ABI codec, or a disposable VM/silicon run.
- **not implemented** — the control plane must display this state and must not issue a guessed command.

## 1. Transport and adapter selection

| Operation | Current wire contract | Evidence / limit |
|---|---|---|
| Enumerate NVIDIA adapter IDs | `DeviceIoControl` on `\\.\NvAdminDevice`, `IOCTL_NV_ADMIN_ENUM_ADAPTERS = 0x08DE0004`; request/reply is `NvAdminEnumAdapters`, 0x88 bytes, mode 1 = WDDM and mode 2 = TCC. | **verified from repo** in `src/common/abi/src/wddm.rs`; stock-driver observed layout for the 621.01 baseline. |
| Send a private escape | `DeviceIoControl` `IOCTL_NV_ADMIN_ESCAPE = 0x08DE0008`; 12-byte `NvAdminIoctlHeader` (adapter id, flags, escape size) followed by the 0x30-byte `NvlEscapeHeader` and escape-specific payload. | **verified from repo**; header codec exists. Escape IDs and payload codecs are per-operation. |
| WDDM escape path | `D3DKMTEscape` carries the 0x30-byte `NvlEscapeHeader` and payload. | **verified from repo**; API use requires an opened WDDM device/context and valid escape type. The CLI scaffold does not synthesize a graphics context. |
| Generic RM control transport | `esc_id::RM_CONTROL = 0x05000024` (NVOS54 pointer form) or `RM_CONTROL_INLINE = 0x0500002B` (inline form). Their outer layouts/codecs exist in `nv-win-abi`. | **verified from repo**. This is transport, not authorization to issue any arbitrary RM control. Every `cmd` plus parameter structure needs its own REA and safety policy. |

The application must bind an operation to the explicitly selected adapter ID, validate all lengths against the corresponding codec, and reject unknown escape IDs. Never accept raw escape IDs, raw RM command IDs, arbitrary parameter bytes, or user pointers from the CLI.

## 2. Feature map and implementation status

| Control Panel area | Windows / ABI route | Current verified mapping | Current behavior |
|---|---|---|---|
| System information | `0x08DE0004` enumerate; `0x08DE0008` + `KMD_ADAPTER_INFO (0x01000001)`, `KMD_GET_VRAM_MEMORY_INFO (0x01000012)`, `KMD_GET_PCI_LOCATION (0x0100002B)`. | **verified from repo** codecs for adapter info and VRAM; PCI escape ID exists but no typed payload codec is present. | Read adapter name, branch/version, VRAM; PCI location is unavailable and no untyped query is sent. |
| Telemetry | `0x08DE0008` + `KMD_NVML_GET_TELEMETRY (0x01000177)` and `KMD_NVML_GET_UTILIZATION (0x0100017B)`. | **verified from repo** 0x48-byte telemetry and 0x20-byte utilization codecs; NVML escape IDs. These are driver responses, not independent hardware validation. | Read-only display of temperature, power, clocks, memory, P-state, utilization, encoder/decoder load, and reported session limit. |
| Display topology / mode | Windows CCD: `QueryDisplayConfig`, `GetDisplayConfigBufferSizes`, `SetDisplayConfig`, and `DisplayConfigGetDeviceInfo` / `DisplayConfigSetDeviceInfo`. | **documented** Windows topology APIs. No matching `nv-win-abi` mode-setting escape is established here. CCD owns topology/mode policy; the WDDM miniport must report and implement its supported VidPN. | `WinBackend` performs read-only active-path topology and monitor-name/advanced-color queries. It never issues `SetDisplayConfig` or a guessed RM mode command. |
| Color / HDR | Windows advanced-color `DISPLAYCONFIG_*` device-info requests plus CCD topology/mode APIs. | **documented** public OS path; repo has display/color hardware-core models, but no verified Control Panel setter packet mapped to a current Windows escape. | Show capability/state fields only when the backend has a supported CCD query; otherwise mark unavailable. |
| VRR / G-SYNC | WDDM VidPN/MPO and monitor capabilities through CCD; actual VRR mode programming remains a display-driver contract. | **verified from repo** offline display core contains VRR/MPO3 models. A live Windows KMD setter mapping is **unverified**. | No enable/disable action in this scaffold. Report hardware/monitor capability separately from active state. |
| Multi-monitor | Windows CCD path configuration and target/source mode sets. | **documented** Windows topology route. Live RTX 3070 scanout is still being brought up; see `DISPLAY_SCANOUT_CONTRACT.md`. | Read/validate a model. Do not claim a mode is active from the configured request alone. |
| Global 3D profile | `COMMON_DRS_QUERY (0x0200000C)` exists as an observed common escape. | **verified from repo** that the ID is present; a complete profile get/set ABI and DRS setting database are **not implemented** here. | Local profile file only. Do not send the query escape until its packet and semantics are typed and verified. |
| Per-application profile | Same DRS/profile surface plus executable identity. | Escape ID exists; set/update semantics, setting IDs, app association and precedence are **unverified**. | Store and validate app-specific preferences locally; do not apply them to a live GPU. |
| Video / NVENC / NVDEC | `KMD_QUERY_NVENC_CAPS (0x0100010E)`; NVML telemetry/utilization (`0x01000177`, `0x0100017B`); per-engine RM controls only after each is specified. | **verified from repo** NVENC escape ID and telemetry/utilization codecs exist, but a typed NVENC caps payload codec is absent; NVDEC engine models exist in `nv-win-core`. | Show telemetry-reported session limit and utilization. The caps escape is not sent without its payload codec; do not create sessions or change engine state. |
| P2P unlock / peer access | `KMD_CUDA_GET_P2P_CAPS (0x0100016B)` returns the typed `KmdCudaP2pCaps`; CUDA registration and mapping escapes also exist. | **verified from repo** payload codec exists. The request meaning of `peer_gpu_id` and response semantics are **unverified**. | Report that no P2P query was sent until request semantics are documented; do not toggle peer access or bypass platform DMA policy. |
| Resizable BAR | `KMD_QUERY_REBAR_STATE (0x01000080)`. | **verified from repo** escape ID only; no typed payload codec or setter is present. Platform firmware/PCI resource state governs whether it is active. | Mark state unavailable until a verified query codec is added. Never resize BAR from this app. |
| TCC | `KMD_QUERY_TCC_MODE (0x01000140)` is a typed-query candidate; adapter enumeration supports mode 2 = TCC. | **verified from repo** escape ID/enumeration mode; mode switching and GPU family applicability are **unverified**. | Read-only mode status only if the query is wired. No mode-switch action. |
| Fan / power / clock tuning | `KMD_NVML_QUERY_POWER_STATE (0x01000176)` and telemetry query exist. RM_CONTROL transport exists, but no reviewed set-control parameter mapping is supplied by this ticket. | Query IDs **verified from repo**; safe setter control IDs/limits/restore semantics are **not implemented**. | Read-only current telemetry. Mock backend exercises validation and rollback; live `WinBackend` rejects all tuning writes. |

Parity claim rule: **a UI control, a public constant, and an unlocked policy statement are not the same as an implemented feature.** List each as supported only when its wire contract is typed, the backend is implemented, and the behavior has the evidence required by `AGENTS.md`.

## 3. Windows CCD read-only query contract (Cycle 2)

- **documented:** Windows CCD discovery uses `GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS)` followed by `QueryDisplayConfig`, retrying a bounded number of times if topology changes and the arrays need resizing. The implementation never calls `SetDisplayConfig` or `DisplayConfigSetDeviceInfo`.
- **documented:** target names come from `DisplayConfigGetDeviceInfo(DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME)`; advanced color state comes from `DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO`. The implementation treats a failed optional device-info query as unavailable.
- **documented:** the FFI mirrors `DISPLAYCONFIG_PATH_INFO`, `DISPLAYCONFIG_MODE_INFO`, source/target mode and signal info, `DISPLAYCONFIG_TARGET_DEVICE_NAME`, and `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO`. Compile-time size assertions cover the x64 path, mode, target-name, and advanced-color records. Virtual-mode-aware CCD is not requested; the legacy mode-index interpretation is used.
- **[V]** platform-independent snapshot decoders convert CCD path/mode/name/color results into the app display model and have offline tests. The CCD `DISPLAYCONFIG_PIXELFORMAT` enum only distinguishes GDI bit depth and `NONGDI`; it does not identify RGB10 or scRGB. Those raw enum values therefore remain unknown, and the legacy advanced-color query is shown as advanced-color state, not asserted to mean HDR specifically.
- **[A]** Windows-target compilation and live CCD results have not been run in this environment. VRR/G-SYNC state is not exposed by this query implementation and remains unavailable.

## 4. Profiles and tuning safety

- Profile files are local, versioned, deterministic UTF-8 data. Global settings and per-executable overrides are separate. Validation rejects malformed keys, duplicate sections, NULs, overlong names/values and invalid enum/range values. `--profile-file PATH` selects the persistence file; absent that flag, the CLI uses `.nvdriver-cpl-profiles.ini` in the current directory.
- Profile persistence does not imply driver application. Until a typed, reviewed set API exists, the CLI only edits local settings and prints that live application is unavailable.
- Tuning requests are checked against ranges returned by the backend. The API defaults to a scoped rollback guard: snapshot the old state, apply an allowed mock/test request, and restore on drop/error unless a caller explicitly commits. The live backend refuses writes until each setter has a verified command, bounds, privilege check, hardware support test and restore sequence.
- No automated undervolt, overclock, fan curve, voltage, power-limit or BAR mutation is enabled by this scaffold.

## 5. Native Win32 GUI and CLI surface (Cycle 2)

- **[V]** `nvdriver-cpl gui` has OS-neutral view models for System Info, Live Telemetry, Display/Color/HDR/VRR, Global/Per-App Profiles, and Video/Unlocked Features. Page rendering, refresh, and profile-edit actions are unit-tested on Linux.
- **[A]** the Windows UI is implemented with direct `user32.dll` and `gdi32.dll` FFI, with no UI framework dependency. It loads read-only backend data on launch and has no live tuning or display-mode setter.
- **[A]** only `x86_64-unknown-linux-gnu` is installed here. The Windows-only GUI and CCD FFI have not been compiled for a Windows target or run on Windows; Windows FFI validation remains required.
- Profile edits remain local. The GUI view-model profile actions are not yet wired to persistent GUI controls; CLI persistence is available through `--profile-file PATH`.

```text
nvdriver-cpl [--mock] [--profile-file PATH] info
nvdriver-cpl [--mock] [--profile-file PATH] telemetry [ADAPTER_ID]
nvdriver-cpl [--mock] [--profile-file PATH] display [validate]
nvdriver-cpl [--mock] [--profile-file PATH] profiles [list|validate|set ...]
nvdriver-cpl [--mock] [--profile-file PATH] unlocks [ADAPTER_ID]
nvdriver-cpl [--mock] [--profile-file PATH] tuning [show|check ...]
nvdriver-cpl gui
```

## 6. Cycle 1 CLI behavior

```text
nvdriver-cpl [--mock] info
nvdriver-cpl [--mock] telemetry [ADAPTER_ID]
nvdriver-cpl [--mock] display [validate]
nvdriver-cpl [--mock] profiles [list|validate|set ...]
nvdriver-cpl [--mock] unlocks [ADAPTER_ID]
nvdriver-cpl [--mock] tuning [show|check ...]
```

`--mock` selects the offline backend and is the supported path for deterministic demos/tests. On Windows, the live backend performs only typed read queries that exist in `nv-win-abi`; unsupported areas state that they are unavailable. Commands that would mutate live hardware must fail closed.

## References

- Repo ABI source: [`src/common/abi/src/wddm.rs`](../src/common/abi/src/wddm.rs), especially `ioctl_nv_admin`, `esc_id`, `NvlEscapeHeader`, `NvAdminIoctlHeader`, telemetry, utilization and P2P codecs.
- Windows topology APIs: [Configuring displays](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/configuring-displays), [QueryDisplayConfig](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-querydisplayconfig), [SetDisplayConfig](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setdisplayconfig).
- CCD records: [DISPLAYCONFIG_TARGET_DEVICE_NAME](https://learn.microsoft.com/en-us/windows/win32/api/wingdi/ns-wingdi-displayconfig_target_device_name), [DISPLAYCONFIG_PIXELFORMAT](https://learn.microsoft.com/en-us/windows/win32/api/wingdi/ne-wingdi-displayconfig_pixelformat), [DisplayConfigGetDeviceInfo](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-displayconfiggetdeviceinfo), and [DISPLAYCONFIG_DEVICE_INFO_TYPE](https://learn.microsoft.com/en-us/windows/win32/api/wingdi/ne-wingdi-displayconfig_device_info_type).
- Current Windows implementation and hardware-test limits: [`docs/PARITY_AND_UNLOCKS.md`](PARITY_AND_UNLOCKS.md), [`docs/WINDOWS_WDDM_ARCHITECTURE.md`](WINDOWS_WDDM_ARCHITECTURE.md), and [`docs/DISPLAY_SCANOUT_CONTRACT.md`](DISPLAY_SCANOUT_CONTRACT.md).
