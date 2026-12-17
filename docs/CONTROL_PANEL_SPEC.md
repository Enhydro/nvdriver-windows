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
| System information | `0x08DE0004` enumerate; `0x08DE0008` + `KMD_ADAPTER_INFO (0x01000001)`, `KMD_GET_VRAM_MEMORY_INFO (0x01000012)`, `KMD_GET_PCI_LOCATION (0x0100002B)`. | **verified from repo** typed codecs cover adapter info, VRAM, and the 0x24-byte PCI payload; domain/bus/device are at payload offsets `0x0c/0x10/0x14`, other bytes remain reserved. | `WinBackend` reads adapter name, branch/version, VRAM, and PCI location. |
| Telemetry | `0x08DE0008` + `KMD_NVML_GET_TELEMETRY (0x01000177)` and `KMD_NVML_GET_UTILIZATION (0x0100017B)`. | **verified from repo** 0x48-byte telemetry and 0x20-byte utilization codecs; NVML escape IDs. These are driver responses, not independent hardware validation. | Read-only display of temperature, power, clocks, memory, P-state, utilization, encoder/decoder load, and reported session limit. |
| Display topology / mode | Windows CCD: `QueryDisplayConfig`, `GetDisplayConfigBufferSizes`, `SetDisplayConfig`, and `DisplayConfigGetDeviceInfo` / `DisplayConfigSetDeviceInfo`. | **documented** Windows topology APIs. No matching `nv-win-abi` mode-setting escape is established here. CCD owns topology/mode policy; the WDDM miniport must report and implement its supported VidPN. | `WinBackend` queries active paths and monitor/color state. `display apply` is validate-only by default; confirmed Windows requests are constrained by the guard described in §9. |
| Color / HDR | Windows advanced-color `DISPLAYCONFIG_*` device-info requests plus CCD topology/mode APIs. | **documented** public OS path; repo has display/color hardware-core models, but no verified Control Panel setter packet mapped to a current Windows escape. | Show capability/state fields only when the backend has a supported CCD query; otherwise mark unavailable. |
| VRR / G-SYNC | WDDM VidPN/MPO and monitor capabilities through CCD; actual VRR mode programming remains a display-driver contract. | **verified from repo** offline display core contains VRR/MPO3 models. A live Windows KMD setter mapping is **unverified**. | No enable/disable action in this scaffold. Report hardware/monitor capability separately from active state. |
| Multi-monitor | Windows CCD path configuration and target/source mode sets. | **documented** Windows topology route. Live RTX 3070 scanout is still being brought up; see `DISPLAY_SCANOUT_CONTRACT.md`. | Read/validate a model. Do not claim a mode is active from the configured request alone. |
| Global 3D profile | `COMMON_DRS_QUERY (0x0200000C)` exists as a common escape in the stock-driver REA inventory `[A]`. | **verified from repo** that the ID is present; a complete profile get/set ABI and DRS setting database are **not implemented** here. | Local profile file only. Do not send the query escape until its packet and semantics are typed and verified. |
| Per-application profile | Same DRS/profile surface plus executable identity. | Escape ID exists; set/update semantics, setting IDs, app association and precedence are **unverified**. | Store and validate app-specific preferences locally; do not apply them to a live GPU. |
| Video / NVENC / NVDEC | `KMD_QUERY_NVENC_CAPS (0x0100010E)`; NVML telemetry/utilization (`0x01000177`, `0x0100017B`); per-engine RM controls only after each is specified. | **verified from repo** `KMD_QUERY_NVENC_CAPS` is a 4-byte response whose first dword is the handler's session-limit value; telemetry/utilization have typed codecs. | `WinBackend` queries the caps escape and displays the raw session-limit value; no encode session or engine state is changed. |
| P2P unlock / peer access | `KMD_CUDA_GET_P2P_CAPS (0x0100016B)` returns the typed `KmdCudaP2pCaps`; CUDA registration and mapping escapes also exist. | **verified from repo** payload codec exists. The request meaning of `peer_gpu_id` and response semantics are **unverified**. | Report that no P2P query was sent until request semantics are documented; do not toggle peer access or bypass platform DMA policy. |
| Resizable BAR | `KMD_QUERY_REBAR_STATE (0x01000080)`. | **verified from repo** typed 4-byte raw state codec; the RM handler returns `1`. The meaning of values is not independently verified. | Read and display raw query state only. Never resize BAR from this app. |
| TCC | `KMD_QUERY_TCC_MODE (0x01000140)`; the RM escape packet is 6 bytes total payload. | **verified from repo** typed 6-byte codec interprets byte 0 and preserves five opaque reserved bytes. The handler returns byte 0 = 1; mode meaning and applicability are **unverified**. | Read and display raw query state only. No mode-switch action. |
| Fan / power / clock tuning | `KMD_NVML_QUERY_POWER_STATE (0x01000176)` and telemetry query exist. RM_CONTROL transport exists, but no reviewed set-control parameter mapping is supplied by this ticket. | **verified from repo** typed 6-byte power-state codec interprets byte 0 and preserves five opaque reserved bytes. Handler returns byte 0 = 1. Safe setter control IDs/limits/restore semantics are **not implemented**. | Read and display raw power state plus telemetry. Live `WinBackend` rejects all tuning writes. |

### Read-only escape codec notes (Wave 4)

- **verified from repo:** `KMD_GET_PCI_LOCATION` handler requires at least `0x18` bytes and writes domain, bus, and device at payload offsets `0x0c`, `0x10`, and `0x14`; the escape ID documentation gives a `0x24`-byte payload. The codec preserves all undocumented bytes as raw reserved fields.
- **verified from repo:** `KMD_QUERY_NVENC_CAPS` returns one raw 32-bit session-limit value; `KMD_QUERY_REBAR_STATE` returns one raw 32-bit state value. Do not infer richer feature semantics from these values.
- **verified from repo:** `KMD_QUERY_TCC_MODE` and `KMD_NVML_QUERY_POWER_STATE` each declare a `0x36`-byte escape (six-byte payload); the handler zeroes payload and writes `1` to byte 0. The five remaining bytes are represented as opaque reserved bytes.
- **verified from repo:** `KMD_CUDA_GET_P2P_CAPS` has an 8-byte in/out payload. The codec places `peer_gpu_id` at offset `0x00` and returned `p2p_caps_mask` at `0x04`. The RM handler decodes the same two dwords, overwrites the mask, and encodes them back. The semantics and valid domain of `peer_gpu_id` remain **unverified**, so `WinBackend` does not issue this query.
- **verified from repo:** `esc_id::KMD_GET_DRIVER_VERSION` is currently an alias of `KMD_GET_VRAM_MEMORY_INFO` (`0x01000012`), while `KmdAdapterInfo` carries the displayed version number. Do not send a second request or treat `KmdDriverVersion` as a distinct escape response without resolving that alias against source/REA evidence.
- **verified from repo:** these codecs are `no_std`, `forbid(unsafe_code)` `Wire` implementations. Offline layout and round-trip tests establish codec behavior, not stock NVIDIA compatibility or physical hardware truth.

Parity claim rule: **a UI control, a public constant, and an unlocked policy statement are not the same as an implemented feature.** List each as supported only when its wire contract is typed, the backend is implemented, and the behavior has the evidence required by `AGENTS.md`.

## 3. Windows CCD read-only query contract (Cycle 2)

- **documented:** Windows CCD discovery uses `GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS)` followed by `QueryDisplayConfig`, retrying a bounded number of times if topology changes and the arrays need resizing. `DisplayConfigSetDeviceInfo` is not used. The guarded `SetDisplayConfig` path is described in §9.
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
- **[A]** The original Cycle 2 validation covered Linux only. See §11 for the current Windows-target check and runtime evidence.
- Profile edits remain local. The GUI has testable profile view-model actions; CLI persistence is available through `--profile-file PATH`.

## 6. CLI JSON, profile schema, and GUI state (Cycle 6)

- **[V]** `--json` is accepted before or after a command. Cycle 7 replaces the prior text envelope with typed domain objects for adapter information, telemetry, display topology, profile data/schema/diffs, unlock controls, and tuning state/limits. Tuning and display plans explicitly report `writes_enabled: false` where applicable.
- **[A]** The profile catalog is a clean-room UI schema, not a claim about NVAPI numeric enums or registry encodings. It validates the named enum/range settings listed in `profiles schema`; unknown custom keys remain supported under the existing key/value syntax rules.
- **[V]** Profile version 1 INI serialization remains unchanged. `profiles reset global`, `profiles reset app EXE`, `profiles export PATH`, `profiles import PATH`, and `profiles diff [PATH]` operate on local files only. `diff` compares the selected profile against an optional file; without a path it compares against an empty profile.
- **[V]** The GUI view model provides selected-adapter telemetry, profile setting selection/cycling, and profile-file save/reload helpers. A sixth Tuning page states that live writes are disabled. Windows code requests a 1000 ms `WM_TIMER` and refreshes read-only backend data; Windows-target compilation/runtime behavior remains unverified here.
- **[A]** The timer refresh reopens the selected backend. Mock mode remains selected across refresh, adapter changes and export. The live path reopens NvAdminDevice.

## 7. Presets, display mode plans, and interactive controls (Cycle 7)

- **[V]** `profiles preset balanced|performance|quality|low_latency` validates and stores clean-room profile strings in the existing INI file. Presets are local recommendations and do not assert matching NVIDIA driver registry values or activate settings in a live driver.
- **[V]** `display check WIDTHxHEIGHT@HZ [sdr|hdr10|wcg] [vrr=on|off]` checks dimensions, refresh, pixel format, and HDR10 consistency in the model. It never calls `SetDisplayConfig` or changes a mode.
- **[A]** GUI buttons provide adapter cycling, immediate read-only refresh, a 1 s auto-refresh toggle, profile setting selection/value cycling, and local save/reload. The controls use the same `GuiState` methods covered by host tests. Native Windows button behavior remains pending a Windows-target build/runtime check.
- **[A]** Integer-Hz mode-plan input is intentionally limited to a conservative model validator; it does not enumerate monitor-supported modes or prove a requested mode is available.

## 8. Additional read-only escape coverage (P3-6)

- **[A]** `KMD_QUERY_FEATURE_MASK` (`0x0100_0046`) uses the fixed 12-byte payload size (`0x3c` escape total less the 48-byte NVL header). `KmdFeatureMask` identifies the first dword as the mask because the RM handler writes only payload `[0..4]`; the remaining two dwords are retained as raw reserved bytes. Layout and round-trip proofs are in `src/common/abi/src/wddm.rs`.
- **[A]** `KMD_QUERY_WDDM_CAPS` (`0x0100_013e`) and `KMD_CUDA_GET_API_VERSION` (`0x0100_0150`) each have a fixed four-byte result payload. Their codecs preserve the raw returned dword (`caps_mask` and `api_version`); the RM handlers return `1` and `12080` respectively.
- **[A]** `KMD_CUDA_GET_P2P_CAPS` (`0x0100_016b`) already had a proven eight-byte wire codec with request dword at payload `+0x00` and returned mask at `+0x04`. CPL sends a zero request dword and reports the mask. The request dword's peer-ID meaning remains unverified, so no peer-specific interpretation is made.
- **[A]** `KMD_CUDA_QUERY_ENGINE_CAPS` has a `0xcc8`-byte escape size, but its RM handler only writes a success dword and leaves the remaining payload opaque. The CPL does not issue it, and no codec or capability claim is added for that opaque buffer.
- **[A]** Other coverage-table capability payloads such as `KMD_CUDA_GET_STATIC_TOPOLOGY` (`0x404d` bytes) and `KMD_CUDA_QUERY_GPU_VA_CAPS` are not included in CPL queries: their layouts are absent or opaque in the available ABI source. The existing NVML telemetry/utilization, PCI, NVENC, REBAR, TCC, and power-state codecs remain the paths used for their established fields.
- **[V]** Windows adapter enumeration now queries Feature Mask, WDDM Caps, CUDA API Version, and the raw P2P capability mask when available. System Info, Unlocks, and typed `info --json` expose these results as nullable raw numeric fields. MockBackend supplies deterministic values for offline view-model/CLI checks.
- **[V]** The scalar codec size/offset assertions and encode/decode round trips are covered by the `nv-win-abi` tests. The CPL has Linux unit coverage for mock parity and typed JSON; the Windows FFI queries have not been compiled or run on a Windows target in this environment.

## 9. Diagnostics, effective profiles, and guarded display apply (P3-7)

- **[V]** `diag bundle [--out PATH] [--json]` emits schema version 3 with adapter data and available read-only capability fields (PCI, ReBAR, TCC, power, NVENC, Feature Mask, WDDM Caps, CUDA API and P2P), per-adapter telemetry, CCD topology, local global/per-app profiles, effective per-app profiles, optional v3 sections (OS build, driver health, driver-store summary, staged package files, vm-evidence summary), a section-to-source manifest, and `redactions_applied`. Redaction runs on the export copy only; inputs are never mutated. See §19 for the v3 field table and source labels. The same bundle can be written to a caller-selected path. MockBackend tests cover export and expected sections.
- **[V]** `profiles effective APP.exe` normalizes a supplied path/case to a lower-case executable basename, combines global values with per-app overrides, and labels each setting `global` or `application_override`. `profiles list-apps` returns the normalized application keys. Existing INI persistence remains the source of profile data.
- **[A]** The implementation follows the documented Windows `SetDisplayConfig` contract: validation uses `SDC_VALIDATE | SDC_USE_SUPPLIED_DISPLAY_CONFIG` and application uses `SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG`; see [SetDisplayConfig](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setdisplayconfig).
- **[V]** `display apply WIDTHxHEIGHT@HZ [sdr|hdr10|wcg] [vrr=on|off]` performs model validation only unless `--confirm` is supplied. The Linux `MockCcdApplier` tests verify dry-run behavior, commit, rollback on guard drop, and rollback after a partial mock failure.
- **[A]** The Windows apply adapter captures the current CCD configuration and uses the documented validation/apply flags, but currently accepts only a requested mode that already matches an active SDR 32-bpp path. It rejects HDR/WCG/VRR and any new mode selection because monitor-supported mode enumeration and exact mode construction are not wired. Thus `--confirm` does not yet provide general mode switching.
- **[A]** GUI view-model actions expose diagnostics export and selecting/resolving per-app profiles. Native controls invoke those actions on Windows; only the OS-neutral behavior is covered by host tests. Windows-target compilation/runtime and real CCD validation remain unverified.

## MPO3, audio, HDR/VRR, and power lifecycle diagnostics (P1-33)

- **[V]** `display check WIDTHxHEIGHT@HZ [sdr|hdr10|wcg] [vrr=on|off] [--hdr] [--vrr] [--mpo-planes N]` preserves the existing positional color/VRR syntax and adds flag aliases plus a modeled plane count. Validation calls `nv_win_core::gpu::display::mpo_model`; it reports plane acceptance, aggregate estimated scanout bandwidth, and a clamped frame time when VRR is enabled. It never applies a mode.
- **[A]** The MPO check uses an explicitly named `offline_model_profile` for formats, rotations, plane count, scale limits, pixel clock, scanout bandwidth, and VRR range. These are policy inputs for testing the shared model, not measured GA10x limits or a claim that the KMD advertises MPO3. `--hdr` selects the existing HDR10 mode plan; WDK formats, colorimetry codes, flip flags, and NTSTATUS values remain symbolic/unverified at this UI boundary.
- **[V]** `display audio [--edid PATH] [--json]` summarizes CEA-861 AVI/audio InfoFrames and an ELD summary using `nv_win_core::gpu::display::hdmi_audio_model`. With `--edid`, the CLI validates a supplied EDID base block and CTA extensions and extracts VIC/SAD data. Mock mode without a file uses a deterministic fixture and returns `source: "mock_fixture"`.
- **[A]** The current Windows CCD backend does not expose raw EDID bytes to this command. Live use therefore requires `--edid PATH`; no monitor audio or HDMI/DP capability is claimed from the mock fixture. The generated InfoFrames/ELD are diagnostic model output and are not written to hardware.
- **[V]** `status [ADAPTER_ID]` and `gpu_status [ADAPTER_ID]` show the existing adapter/telemetry snapshot plus the core `power_lifecycle_model` scenario. GUI Display and GPU Status view models display the MPO/audio/power lifecycle diagnostics as well.
- **[A]** The JSON status object includes `reported_power_state_raw` from the selected backend and a separate `power_lifecycle` object (`source`, `scenario`, `steps`, `live_kmd_state`). Its `offline_lifecycle_model` scenario is a deterministic example path from initialization through D3; `live_kmd_state` remains `null` because the current backend does not query a live WDDM lifecycle state. This scenario must not be interpreted as the adapter's present power state.
- **[V]** Offline tests cover MPO plane-count and feature validation, supplied/mock EDID audio summaries, typed JSON fields, and GUI rendering. They validate model integration only; Windows CCD EDID access, MPO acceptance by dxgkrnl, actual InfoFrame/ELD programming, live VRR/HDR, and runtime power transitions remain unverified.

## Native display and 3D settings UI (P3)

- **[V]** The native Windows `gui` page for 3D Settings edits a versioned, validated local profile file. It offers global and per-application scopes, schema-guided setting selection/value editing, and save/reload actions. Defaults are application-local schema defaults; they do not claim vendor defaults.
- **[A]** Current profile keys include power management, low latency, frame rate, VSync, texture filtering, anisotropic filtering, threaded optimization, shader cache size, CUDA GPU selection, Vulkan/OpenGL presentation, triple buffering, and VR pre-rendered frames. The values are clean-room profile data and are not DRS IDs or registry settings.
- **[A]** Every listed 3D setting is marked `NOT AVAILABLE IN DRIVER BUILD` for live application. There is no verified profile consumer in the KMD or UMD in this build, so the GUI makes no `APPLIED` claim and writes no registry keys. A saved profile can be read back by this application only.
- **[V]** The settings editor validates every default and each edited value against the schema. Global and per-application overrides preserve existing INI profile compatibility and per-app inheritance. Tests run on the host and do not invoke a graphics API or driver setting escape.

## System, Task Manager, and diagnostics GUI pages (P4)

- **[V]** The native window exposes System Info, Live Telemetry, GPU Status, Display, Scanout Status, Manage 3D Settings, Video & Unlocked Features, Tuning, Task Manager (WDDM), Driver Health, HLK Preflight, and About & Diagnostics pages. Every page is built through the host-testable [`page_model/mod.rs`](../apps/nvdriver-cpl/src/page_model/mod.rs) view model: each row either carries data from an existing read-only backend query (source recorded) or an explicit `not available` state with a reason. Mock-backend fixtures render a mock-source banner; synthetic offline model constants are not injected into page rows. VidMm usage, per-engine utilization, and unsupported adapter performance fields render as `N/A`/`UNKNOWN`/`not available`.
- **[A]** The WDDM Task Manager page keeps backend telemetry readings separate from VidSch engine utilization and VidMm process/segment accounting. Current CPL backend has no live segment descriptor, node metadata, adapter perfdata, or scheduler-accounting query, so those rows are explicit `not available` rather than offline sample values. No utilization percentage or memory usage is fabricated. The About page reports unknown values where there is no source and shows only a bounded tail of any returned klog excerpt.
- **[A]** Backend refresh and diagnostic collection/export run on a worker thread. Results return through a pointer-free window message; a 15-second UI timeout invalidates late results. Auto-refresh starts worker requests and does not query the backend on the UI thread. Windows GUI execution is not part of offline verification.
- **[V]** Linux tests exercise page rendering, unavailable-value labels, profile schema validation, worker timeout/late-result rejection, and diagnostics view-model behavior. The Windows-only shell remains subject to Windows-target compilation; no GUI was launched against a display or adapter.

## Page availability and first Windows run

| GUI page | Available behavior | Explicitly unavailable / limit |
|---|---|---|
| System Info | **[A]** Queries the existing read-only NvAdmin adapter information and typed capability escapes when the Windows backend is available. | Query failures/missing fields render explicit `not available` rows; values are not hardware-validated by host tests. |
| Live Telemetry | **[A]** Displays fields returned by the existing NVML telemetry escape when a snapshot is returned. | The current RM dispatcher refuses telemetry/utilization escapes with `NOT_SUPPORTED`; the page then shows explicit `not available` per field. These are backend-reported readings, not Task Manager VidSch engine counters or VidMm process usage. |
| GPU Status | **[V]** Shows adapter query data and live telemetry when available via `GpuStatusView`/`page_model` rows. | Missing telemetry, PCIe, ECC, shared memory, per-engine utilization, and live lifecycle query rows are `not available`; offline policy/lifecycle models are CLI-only and not rendered as adapter state. |
| Display | **[D]/[A]** Shows CCD-enumerated displays and OS-enumerated resolution/refresh modes. Apply is guarded by `CDS_TEST`, explicit user action, and a 15-second Keep/Revert interval. | Only modes enumerated by Windows are selectable. MPO/HDR/VRR live capability is not queried and renders `not available`; `display check` remains a local model. This does not prove the nvdriver adapter is driving the active panel. |
| Scanout Status | **[A]** Reports CCD paths and any returned KMD klog/readback fields. | Missing CCD paths, link, head, vblank, flip, or scanout evidence renders `not available`/UNKNOWN; a configured path is not proof of displayed pixels. |
| Manage 3D Settings | **[V]** Edits validated global/per-app values in the local versioned profile file. | All settings are NOT AVAILABLE IN DRIVER BUILD for live application; none are APPLIED, and no registry values are written. |
| Video & Unlocked Features | **[A]** Shows supported read-only capability queries and reports raw values conservatively. | Failed/empty capability queries render `not available`; no encode/decode workload, unlock mutation, or feature enable action is exposed. |
| Tuning | **[A]** Queries `tuning_state`/`tuning_limits` through the backend and explains that live tuning writes are disabled. | Backend errors render explicit `not available` per field; fan, power, and clock writes are fail-closed. |
| Task Manager (WDDM) | **[V]** Shows backend adapter/telemetry rows separated from WDDM runtime rows. | No live VidMm segment, node metadata, perfdata, process, or scheduler-accounting query exists in the CPL backend, so those rows are explicit `not available`/N/A/UNKNOWN. |
| About & Diagnostics | **[A]** Shows available driver identity, bounded klog excerpt, and a diagnostics export action. | Missing adapter/klog reads render `not available`/UNKNOWN; Windows Event Viewer/AppHang data remain not included. |

First-run manual checklist for a Windows machine (not executed by host tests):

1. Launch `nvdriver-cpl gui` without `--mock`; confirm the window opens when the NVIDIA adapter is absent or disabled and labels unavailable data instead of failing.
2. Use Tab, arrow keys, Enter, and the sidebar to reach every page; check text scaling at the active display DPI and ensure refresh/export does not freeze the window.
3. On Display, compare each listed mode and refresh rate with Windows Settings for the selected display. Select only an enumerated entry; verify a rejected `CDS_TEST` request leaves the current mode unchanged.
4. If intentionally testing a mode change, ensure the current mode is recoverable, press Apply, and verify that Keep retains the tested mode while timeout, Revert, or closing the app restores the captured mode. This is a manual Windows display action; it is not part of automated validation.
5. On Manage 3D Settings, edit and save one local test profile, reload it, and verify the page continues to say NOT AVAILABLE IN DRIVER BUILD rather than APPLIED. Confirm the app did not create vendor registry settings.
6. Compare Task Manager fields with Windows Task Manager: only separately labeled backend telemetry may contain readings; WDDM utilization, VidMm usage, and process attribution must remain N/A until sourced.
7. Export diagnostics and inspect the JSON for source labels, bounded klog excerpt, and null/UNKNOWN values wherever the backend has no data.

```text
nvdriver-cpl [--mock] [--profile-file PATH] info
nvdriver-cpl [--mock] [--profile-file PATH] telemetry [ADAPTER_ID]
nvdriver-cpl [--mock] [--profile-file PATH] display [validate]
nvdriver-cpl [--mock] [--profile-file PATH] display check 3840x2160@120 hdr10 vrr=on
nvdriver-cpl [--mock] [--profile-file PATH] profiles [list|schema|preset NAME|reset|export|import|diff|set ...]
nvdriver-cpl [--mock] [--profile-file PATH] unlocks [ADAPTER_ID]
nvdriver-cpl [--mock] [--profile-file PATH] tuning [show|check ...]
nvdriver-cpl gui
nvdriver-cpl --json info
nvdriver-cpl telemetry --json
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

## 10. CUDA UVA range and remaining read-only ABI gaps (P3-8)

- **[A]** `KMD_CUDA_QUERY_UVA_RANGE` (`0x0100_0113`) uses a 21-byte payload and a 69-byte NVL packet. The RM handler reads no payload input, sets validity byte `+0x00` to 1, clears the four reserved bytes at `+0x01`, and writes little-endian u64 endpoints at `+0x05` and `+0x0d`. `KmdCudaUvaRange` uses byte arrays to represent the unaligned fields. The endpoints are a fixed reply from the current handler. Endpoint inclusivity and actual hardware enforcement are unverified. [RM handler and packet test](../src/nvidia/src/rmapi/mod.rs), [ABI codec](../src/common/abi/src/wddm.rs).
- **[A]** `WinBackend` sends the zero-filled payload via `\\.\NvAdminDevice` using `IOCTL_NV_ADMIN_ESCAPE` (`0x08DE0008`). A query or decode failure, or a validity byte other than 1, yields unavailable. `info` and the System Info view show the reported endpoints in hex. `info --json` and `diag --json` share the adapter serializer and expose `cuda_uva_range` as an object with numeric `va_start` and `va_end`, or `null`. The Windows-only query has not been built for Windows or run live. [Admin dispatch](../kernel-wddm/src/admin.rs), [CPL backend](../apps/nvdriver-cpl/src/backend.rs).
- **[V]** Offline tests cover the codec size and offsets, the handler's exact reply bytes, round-trip encoding, short buffers, mock JSON and GUI output, and JSON null for an unavailable range.

| Candidate | [A] Current handler evidence |
|---|---|
| `KMD_GET_DRIVER_VERSION` | Intentional compatibility alias in the ABI source for `KMD_GET_VRAM_MEMORY_INFO` (`0x0100_0012`). NVL dispatch matches the alias and then the common handler writes `KmdVramMemoryInfo`. The historical `KmdDriverVersion` codec is not a valid interpretation of this reply. No distinct version-query ID was established. CPL reads version and branch via `KMD_ADAPTER_INFO`. |
| `KMD_CUDA_QUERY_GPU_VA_CAPS`, `KMD_CUDA_GET_STATIC_TOPOLOGY`, `KMD_CUDA_QUERY_ENGINE_CAPS`, `KMD_CUDA_QUERY_CTX_ID` | Opaque. The handler writes a first dword of 1 when the buffer is large enough and establishes no remaining layout. |
| `KMD_QUERY_CAPS_69`, `KMD_QUERY_GL_CAPS_A7`, `KMD_QUERY_GL_CAPS_124`, `KMD_QUERY_GL_FEATURE`, `KMD_D3D_QUERY_152`, `KMD_D3D_QUERY_06B`, `KMD_QUERY_REGISTRY` | Opaque. The handlers validate a minimum length and leave the payload unchanged. |
| `KMD_GET_REGISTRY_DWORD` | Opaque as a general read-only query. NVL dispatch interprets the packet by client signature. NVDX/NVGL receive zeros at `[4..12]` for the timer address route. Other signatures receive 1 and an OK code. The first dword and a general registry key/value contract are undefined here. |
| `KMD_CUDA_QUERY_VA_162`, `KMD_GET_DEVICE_CONTEXT_HANDLE` | Outside the read-only panel. The handlers advance allocation or cookie state. The VA reply also leaves its prefix opaque. |

**[A] Audit blind spot.** The name derivation for `KMD_QUERY_WDDM_CAPS` produces `KmdQueryWddmCaps` and `KmdWddmCaps`. For `KMD_CUDA_GET_API_VERSION` it produces `KmdCudaGetApiVersion` and `KmdCudaApiVersion`. Both real names already match. The declarations and `impl Wire` bodies are generated by `one_dword_query_wire!`, so the scanner sees a literal `$name` in the macro body and no literal declaration for either type. Its doc pass also ignores the invocation lines, which carry the escape tokens as string literals rather than comments. OpenCode can index the macro's two relevant arguments as a type/escape pair or scan expanded Rust. [ABI macro](../src/common/abi/src/wddm.rs), [audit implementation](../tools/audit_cpl_abi.py).

## 11. Scanout diagnostics and feature gaps (P3-9)

| Feature | Status after P3-9 | What blocks the next step |
| --- | --- | --- |
| System info, telemetry and read-only unlock queries | Existing typed adapter, telemetry and capability fields. Missing readings stay unavailable. | Needs-KMD-escape for richer per-feature values and verified write contracts. |
| Scanout diagnostics | CLI text/JSON and GUI view model show active and inactive CCD paths, target availability, and raw path/source/target flags. NvAdmin identity is shown alongside CCD groups. | Needs-KMD-escape for a verified CCD LUID to NvAdmin ID mapping or active scanout hardware state. |
| Diagnostics export and error decoding | Versioned JSON export includes CCD path snapshots and unlock rows. CLI resolves named status domains against repository constants. | Offline-doable extensions include more source-verified status values. A Win32 error cannot identify a specific RM failure after the kernel maps it. |
| Display modes, color, HDR, VRR and multi-monitor | Reads topology and advanced color; the native GUI enumerates OS modes and has a guarded apply/revert flow for those modes. | Needs-Win32 for separate depth/orientation/scaling and richer CCD controls. Needs-KMD-escape for driver-specific VRR and scanout telemetry. |
| 3D profiles | Global and per-app local edits, effective values, preset/import/export and GUI editing. | Needs-KMD-escape or another verified driver application contract for live settings. |
| Fan, power, clocks, ReBAR, TCC, P2P and video controls | Selected capability reads, mock tuning and range checks. | Needs-KMD-escape for verified setters and live rollback. |

- **[A]** `display scanout-status [--json]` runs a bounded `QDC_ALL_PATHS` query with a null topology-ID output pointer. It groups paths by target adapter LUID and preserves both endpoint LUIDs, since endpoint IDs are scoped to adapters. The `active` bit and `target_available` are independent. The report keeps raw flags and encodes LUIDs as fixed-width hex strings to preserve all 64 bits in JSON. NvAdmin IDs and CCD LUIDs are reported separately because `KMD_ADAPTER_INFO` has no verified LUID field. CCD reports desktop configuration. Hardware scanout, a committed private VidPn state, and pixel delivery remain unverified. [QueryDisplayConfig](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-querydisplayconfig), [Target availability](https://learn.microsoft.com/en-us/windows/desktop/api/wingdi/ns-wingdi-displayconfig_path_target_info), [Adapter ABI](../src/common/abi/src/wddm.rs).
- **[A]** `diag bundle [--out PATH] [--json]` and the existing `diag` alias emit schema version 3. The report includes adapter data, telemetry, unlocks, active display topology, the all-paths CCD snapshot, local profiles, effective per-app profiles, optional source-labelled v3 sections, a section-to-source manifest, and `redactions_applied`. Failed queries are recorded in `errors`. A failed all-paths query shows `ccd_adapters: null`; an empty successful snapshot shows `[]`. CCD still runs when NvAdmin is unavailable. New optional sections default to `null` on Mock until injected or collected; see §19.
- **[A]** `diag status ntstatus|nv_status CODE [--json]` decodes a supplied number against the selected domain. Unknown values produce `UNVERIFIED` or JSON `name: null` with `verified: false`. `DeviceIoControl` exposes Win32 last-error codes. The NVL header carries a separate success marker and the kernel can map multiple RM failures to one NTSTATUS. [Status constants](../src/common/abi/src/lib.rs), [Admin completion](../kernel-wddm/src/admin.rs).

- **[V]** Linux tests cover CLI and bundle output, CCD grouping with repeated IDs on different LUIDs, partial data when NvAdmin is unavailable, and preservation and removal of the GUI adapter selection. Live CCD, GUI runtime and real scanout have not been exercised.
- **[V]** The Windows-only code also passed an `x86_64-pc-windows-msvc` type check with the installed Rust 1.98.1 target and `--ignore-rust-version`. The normal Rust 1.100.1 gate ran on Linux. The [ABI audit](CPL_ABI_COVERAGE.md) still records 14 fully covered escapes out of 41.

## 16. Native Windows Control Panel — P1/P2

- **[A]** The native `gui` subcommand opens a Win32 window with a left navigation rail, a page detail area, native controls, and keyboard navigation. The Display page lists OS-reported modes. `EnumDisplayDevicesW` supplies adapter/monitor names and attachment state; `EnumDisplaySettingsExW` supplies the logical display device's width, height, bit depth, refresh frequency, and orientation. Mode enumeration runs on a worker thread and posts a pointer-free completion message; a 10-second UI wait limit leaves late results ignored. Basic Display uses the same OS query path when present. [EnumDisplayDevicesW](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-enumdisplaydevicesw), [DISPLAY_DEVICEW](https://learn.microsoft.com/en-us/windows/win32/api/wingdi/ns-wingdi-display_devicew), [EnumDisplaySettingsExW](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-enumdisplaysettingsexw), [DEVMODEW](https://learn.microsoft.com/en-us/windows/win32/api/wingdi/ns-wingdi-devmodew).
- **[V]** The platform-neutral display-mode view model preserves supplied OS records, labels an unspecified refresh field as unspecified, and does not create fallback modes. Host unit tests cover those rules. The native Windows API call and visible UI have not been run here.
- **[A]** The Display page lists color depth and orientation from returned mode records; scaling remains `UNKNOWN`. P2 adds mode selection through the `Next OS Mode` control, plus `Apply Mode`, `Keep Mode`, and `Revert Mode` actions. There is no synthesized resolution or refresh rate. [ChangeDisplaySettingsExW](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-changedisplaysettingsexw).

## 17. Guarded display mode application — P2

- **[A]** The mode list stores the zero-based `EnumDisplaySettingsExW` index and reported width, height, bits per pixel, refresh frequency, and orientation. Before applying, the Windows backend re-queries that exact index and rejects it if those reported fields no longer match. A mode absent from the attached adapter/monitor catalog cannot enter the apply path.
- **[A]** A user action captures the current `DEVMODEW`, calls `ChangeDisplaySettingsExW` with `CDS_TEST`, then applies with `CDS_UPDATEREGISTRY | CDS_RESET`. `Keep Mode` accepts the new mode; `Revert Mode`, window close, or a 15-second deadline restores the captured `DEVMODEW`. The one-second timer polls the deadline. This path uses Windows display settings only and does not call the NVIDIA KMD or modify driver gate state.
- **[V]** The host-tested `DisplayModeApplySession` requires an exact catalog match, verifies test-before-apply ordering, confirms that a rejected test never applies, checks manual and timed rollback, and verifies that confirmation disarms rollback. The Win32 FFI path has only been type-checked; it has not been run against a display.
- **[A]** The native Resolution and Refresh rate (Hz) combo boxes select only entries in the `EnumDisplaySettingsExW` mode list for the attached Windows logical display device. A refresh choice retains the exact reported mode index, bit depth, and orientation for re-query and apply. Separate color-depth/orientation/scaling controls and HDR/VRR switching remain future work. A failure to restore is reported and retried while the app remains open; Windows may still reject the saved mode, and forced process termination cannot run the in-process revert timer.
- **[A]** The shell is raw Rust Win32 FFI with no added third-party crate. The app includes an `nvdriver-cpl.exe.manifest` sidecar declaring PerMonitorV2 DPI awareness and Common Controls v6; packaging must keep it next to the executable. GDI text/background use system colors and refresh on `WM_SETTINGCHANGE` / `WM_THEMECHANGED`. The view model and mode formatter are host-testable. View-model accessible names/values (`accessible_label`, `accessible_value`, `accessible_text`, `accessible_lines`, and shell action-control descriptions) have landed and are host-tested; the Windows UI Automation/MSAA provider bridge (`win_uia.rs`) and screen-reader announcement verification remain unimplemented / `[VM]`-only, as does worker-thread wrapping of existing KMD escape refreshes. The Windows shell and mode apply path were type-checked only; they were not run against a display.

## 18. 3D settings profile editor — P3

- **[A]** Manage 3D Settings edits the versioned local `.nvdriver-cpl-profiles.ini` store through the existing `ProfileSet` parser, schema validation, and serializer. Global and per-application scopes are separate. The app selector normalizes an `.exe` key; the scope switch and value editor update only the selected local scope. Save/Reload use this validated profile file; the GUI does not write these settings to the registry.
- **[A]** Defaults are local editor defaults, not vendor-driver defaults. Rows identify `DEFAULT`, `SAVED GLOBAL`, `SAVED APP OVERRIDE`, or `INHERITED GLOBAL`, and also show `live apply NOT SUPPORTED`. No profile setting is marked `APPLIED`: this build has no verified KMD escape or UMD contract that consumes these 3D values.
- **[V]** Host tests cover setting schema validation, profile parsing/persistence, scope switching, per-app edits, invalid value rejection, and status rendering. Windows GUI execution was not performed. Invalid enum/range values are rejected without changing the profile.
- **[A]** The local schema includes power management, low-latency mode, max frame rate, VSync, texture quality, anisotropic filtering, threaded optimization, shader cache size, CUDA GPU selection, Vulkan/OpenGL present method, triple buffering, and pre-rendered frames. These are file-backed profile values only. Fan, power, and clock controls remain read-only because verified safe write escapes and rollback are not available.

## 12. GPU policy, video, memory, and BAR/init model summaries (P1-34)

- **[A]** `nvdriver-cpl policy`, `video`, `memory`, and `bar-init` expose deterministic diagnostics from the shared `nvml_policy_model`, `video_engine_model`, `vram_vaspace_model`, and `bar_engine_init_model`. The current sample architecture is explicitly `Ampere (model input only)`; it is not detected from the selected adapter.
- **[A]** Policy output reports the model throttle mask and policy power-limit default. ECC is labeled `not queried`; the CPL does not have a live ECC query in this path. `report_from_snapshot` and `evaluate_throttle` run against an empty synthetic telemetry snapshot for these standalone commands. No live thermal, power, or ECC result is inferred.
- **[A]** Video output reports architecture-model NVENC/NVDEC/OFA counts and the shared model's `NVENC_SESSIONS_UNLIMITED` value (`65535`). The session limit is model policy, not a per-SKU hardware measurement or a live RM capability response. The `unlock_parity` field says that live unlock state was not queried.
- **[A]** Memory output compares an illustrative 8 GiB VRAM sample with two `PhysicalMemory` BAR1 inputs: full-visible aperture and a 256 MiB fallback. These are examples of the model's ReBAR/fallback split, not detected BAR sizes. Per-SKU ReBAR support and actual BAR assignments remain **unverified**.
- **[A]** `bar-init` reports the length of a cold-boot plan built for the same model architecture with no per-engine reset requests. It does not read or write BAR registers, execute initialization, or establish that the real device is in that state.
- **[V]** `status [ADAPTER_ID]` includes these model summaries beside the backend's separate adapter and telemetry readings. JSON commands return typed `data` objects and the status JSON has an `offline_models` object. All model results carry `source: "synthetic_offline_model"` and `per_sku_verified: false` where they describe SKU-dependent values. Offline tests cover deterministic BAR1 sizes, video session policy, and command output. Windows hardware behavior and live KMD integration remain unverified.

```text
nvdriver-cpl [--json] policy
nvdriver-cpl [--json] video
nvdriver-cpl [--json] memory
nvdriver-cpl [--json] bar-init
```

## 13. Offline display model and Task Manager diagnostics (P1-35)

- **[V]** `display models [--json]` runs an explicitly synthetic 4K EDID sample through the shared EDID parser and mode-list builder, a one-connector child-discovery sample through `child_model`, a one-source/target topology through `vidpn_model`, a sample pixel clock through the DP link chooser, and an unknown head record through the readback formatter. Text and JSON list the outputs by model. These values do not represent a queried monitor, active VidPn, negotiated DP link, or hardware-head state.
- **[V]** `taskmgr [ADAPTER_ID] [--json]` renders a model-only view of local-visible, local-invisible, and system-memory regions, Ampere node candidates, and `AdapterPerfData` fields. It uses `PhysicalMemory`, `AMPERE_WDDM_NODES`, and `to_adapter_perfdata` with an empty telemetry snapshot. Unsupported performance values, region usage/budget, and all node utilization are JSON `null` and text `N/A`. It labels the six-node driver-caps model separately from eight shared-core node candidates and marks candidates beyond the count as model-only. It also queries existing backend telemetry for the selected adapter and presents those readings in a separate `adapter_telemetry` object/section.
- **[A]** Modeled segment capacities, node names, and perfdata remain synthetic and identify `source: "synthetic_offline_model"` / `hardware_detected: false`. `adapter_telemetry.source` distinguishes `mock_backend` from `backend_query`. Backend total GPU utilization is explicitly not VidSch per-engine utilization, and backend VRAM use is not VidMm segment usage or process attribution. Node names are a shared-core proposal, not a claim about the active adapter; `driver_caps_node_count_model` mirrors the current six-node value in `fill_driver_caps_baseline`, while the extra candidates are not advertised by that count. Exact WDK layouts are tracked in [Task Manager telemetry contract](TASKMGR_GPU_TELEMETRY.md). Per-engine utilization remains unavailable until actual WDDM submissions complete and scheduler intervals are measured.
- **[V]** Linux tests use `MockBackend` and cover typed display-model and Task Manager JSON fields, including the separation between mock backend telemetry and unavailable WDDM runtime readings. The tests do not issue RM requests, query CCD, or access a GPU. **[A]** On Windows, the optional `adapter_telemetry` section uses the existing read-only backend telemetry query; its values still do not represent VidSch node utilization or VidMm segment/process accounting.

## 14. Display runtime status (G6-9)

- **[A]** `display status [KLOG_DUMP] [--edid PATH] [--json]` combines Windows CCD topology/path queries, the existing NvAdmin adapter endpoint, the existing `IOCTL_NV_ADMIN_READ_KLOG` (`0x08DE00F0`) ring read, and optional caller-supplied EDID bytes. It adds no display mutation or new KMD escape. `MockBackend` never fabricates runtime klog records.
- **[V]** The report separates CCD monitor names and active modes from guest KMD readback. It shows active `displayId` when present, `AmpEdid`/`AmpEdOk` probe/checksum summary, and associates `EvoHeadLk` link bandwidth code and vblank count to the display only through the matching `EvoHead` head-index record. `EvoGate` gate reached and `TdrRst`/`TdrPlan` tag counts are included. EDID manufacturer/name/mode summaries are produced only from `--edid PATH`. Each source is identified in JSON; missing values are `null` or text `UNKNOWN`.
- **[A]** The klog record writer emits only the low 32 bits of each 64-bit argument. In `EvoHeadLk`, that retains link bandwidth and vblank count but drops lane count and scanline packed into the high halves. The current ring has no hardware-vblank timestamp, flip-token issue/retire counters, or AppHang event counter. The page reports those fields as `UNKNOWN`; DWM/AppHang state must be obtained from Windows event/debugger logs separately.
- **[V]** Fixture tests cover present and absent klog evidence, EDID summary parsing, counters, and explicit unknown fields. They do not query a Windows device or establish that the guest is currently scanning pixels.

```text
nvdriver-cpl [--json] display models
nvdriver-cpl [--json] taskmgr
```

## 14. Saved VM klog evidence decoder (P1-36)

- **[V]** `nvdriver-cpl vm-evidence <klog-dump-file> [--json]` decodes the KMD's saved klog ring bytes without connecting to a guest or adapter. The ring reader exposes printable text records (`tag a=0x... b=... c=... d=...`); a file named `.bin` is still parsed as bytes and is not assumed to contain a binary struct envelope. [Klog implementation](../kernel-wddm/src/klog.rs), [tag catalog](KLOG_TAGS.md).
- **[A]** The report includes the `ProbeOK` StartDevice identity (`boot0`, `boot42`, `chip_id`, `arch_family`), `EvoGate` gate/mask/head/channel fields, `EvoAct` status/raw display ID/raw SOR bytes, `EvoSup` supported and DDC masks, `EvoHot` connected mask, and per-display `EvoTyp`/`EvoOr`/`EvoIdx`/`EvoDfp` fields. It preserves raw DFP flags and DP link values. `record()` truncates each field to 32 bits; values packed into a high 32-bit half (including `EvoHeadLk` lane count and scanline/vblank) are reported unavailable rather than reconstructed. See [readback contract](DISPLAY_READBACK_REA.md).
- **[A]** DFP `link_state_bits` is the raw two-bit field extracted from documented `DFP_GET_INFO.flags` bits 21:20; the decoder does not assign symbolic enum names. Link lanes are unavailable where they were packed into the high half of `EvoHeadLk.b` and truncated by the logger.
- **[A]** Tag totals, top five tag counts, repeated-tag counts, malformed/partial lines, status-bearing failures, and expected-but-missing gate tags are exposed. For `KdNoMon`, `KdSupChk`, `KdEnRet`, `KdAllocD`, `KdSubmitD`, `KdPageOp`, `FlipVis`, `GateKick`, `PwrPlan`, and `EvoSafe`, JSON/text also retain the latest raw `a/b/c/d` fields and total count. Unknown valid tags remain in the count table. Repeated tags are reported as observations because some tags are expected once per connector or operation.
- **[A]** The ring is 16,384 bytes and does not expose a wrap counter in its dump. A dump at that size is marked saturated and wraparound-suspected; a malformed first nonblank line is marked as a possible partial start. Neither proves that bytes were overwritten. `total_records` counts nonblank lines; malformed lines are counted separately.
- **[A]** The CLI reads at most the last 16,384 bytes of an oversized file, matching the ring's maximum size and bounding memory use.
- **[A]** Gate 1 and 2 use explicit root/caps and allocation status records, following the evidence rules in [the existing analyzer](EVO_KLOG_ANALYZER.md). Gate 2 requires successful Core PB registration/allocation/idle-control evidence and one Window PB/allocation/idle-control tuple. Gate 3 kick attempts, gate 4 interlock/completion, and gate 5 first scanout are reported conservatively. The current klog's eight-digit fields discard the high half of packed PUT/GET/completion values, `GateKick` records policy consultation rather than an UPDATE result, and visibility/Present records do not prove pixel delivery. Those gates therefore remain `WARN` unless a future log format provides enough proof; the CLI never labels pixels verified from klog tags alone. This extends the older Python analyzer, which currently evaluates gates 1–3.
- **[V]** Core tests cover the HANDOFF gate-1 excerpt format, connector/SOR decoding, status anomalies, ring saturation, and arbitrary bytes without panicking. CPL tests cover file input, text output and typed JSON. No VM, Windows API, GPU, or hardware is accessed by this command.

- **[A]** Typed JSON includes adapter boot/chip fields, allocation-stage masks, gate verdicts, connector rows, kick/interlock raw evidence, per-tag counts, top five tags by count, repeated tags, missing expected tags, anomalies, and ring-pressure flags. A nonzero field is preserved numerically; the decoder only treats fields with a source-defined status position as statuses and does not claim that an unknown code has a verified symbolic name.

```text
nvdriver-cpl vm-evidence nvwin_evo_klog.txt
nvdriver-cpl --json vm-evidence nvwin_evo_klog.bin
```

### Hang signature and ring-retention diagnostics

- **[V]** `vm-evidence FILE [--kd-log PATH] [--json]` includes a bounded hang-signature section. It reports counts for emitted WDDM-DDI entry tags and associated display/present tags (`SetVis`, `SetVisN`, `FlipVis`, `SetSrcMpo`, `CommitVP`, `SetTimng`, `CtrlInt*`, `DdiSubmit`, `DdiPres0`, `PresFl`, and related records), the maximum repeated identical argument tuple per tag, and latest raw fields. `DdiPres0`/`PresFl` are only emitted for the first six Present calls, so these are logged-row counts, not an unbounded Present total. A repeated identical tuple is a polling-pattern indicator, not proof by itself.
- **[A]** Latest `DdiCnt1/2/3` samples are decoded by source order into `BuildPagingBuffer`, `SubmitCommand`, `CreateDevice`, `CreateContext`, `QueryChildStatus`, `EnumVidPnCofuncModality`, `InterruptRoutine`, `DpcRoutine`, `CreateAllocation`, and `QueryEngineStatus`. These are cumulative snapshots at the sampled poll, not per-tag ring row counts.
- **[V]** Optional `--kd-log PATH` scans at most 1 MiB of plain text, counts lines containing recognized `DxgkDdi*` symbols, and reports first/last timestamps and maximum gap for `HH:MM:SS.mmm` timestamps. If the kd log uses another timestamp format, it reports no timing data rather than guessing. Usage: `nvdriver-cpl vm-evidence klog.txt --kd-log kd.log [--json]`.
- **[A]** The completion section separately reports whether logs contain a ControlInterrupt enable, `KdVsync` event, or recognized DMA-completion event tag. Current `dxgk.rs` emits the first two kinds in some paths but has no dedicated klog event at `DxgkCbNotifyInterrupt(DMA_COMPLETED)`; therefore “DMA completion absent” means not represented in the available tag stream, not that the callback definitely did not execute. In a full-WDDM ring, `KdVsync` comes from the display-only timer and is not treated as a completion signal. The heuristic `repeated_ddi_without_completion` remains triage-only; wrapped or partial rings limit what its missing-event fields can establish.
- **[V]** The report now includes latest `ScanC`, `QcfC`, `PresHwQ`, and `SetVisC/D/E/I` samples with per-tag sample counts in text and JSON. `ScanC` and `QcfC` are emitted once per 1024 calls, `PresHwQ` records only the first six valid calls, and `SetVisC/D/E/I` are cumulative snapshots emitted every 1024 visibility calls. Missing samples are inconclusive and may also reflect ring overwrite. For a ring containing full-WDDM `Ddi*` records, `KdVsync=0` is explicitly expected because that tag belongs to the display-only software timer; this does not establish hardware VSync. The JSON records this as `display_counters.kd_vsync_timer_expectation: "expected_absent"`, and excludes that expected absence from the generic missing-completion boolean.
- **[A]** Ring wrap is detectable as possible/likely when the returned input reaches the fixed 16,384-byte ring capacity, but the current dump ABI has no monotonic byte or record sequence number, so exact total loss cannot be reconstructed from arbitrary logs. The report exposes `estimated_lost_visibility_records = max(SetVisN lifetime count - retained FlipVis rows, 0)`. This is a visibility-event lower-bound estimate under the current one-`FlipVis`-per-visibility-call logging scheme; it is not an exact count of all overwritten klog records. Capturing a source file larger than 16 KiB is bounded by the reader and only its tail is parsed.
- **[A] Orchestrator-supplied `[VM]` evidence, not independently observed here:** the supplied run reports `SetVisN` total `0x74e0` (29,920), visible count 0; 133 retained `FlipVis` rows with `req=0`; and 132 `KdDescAl` rows. The report's visibility-event loss estimate for these values is 29,787. The 16 KiB ring had overwritten earlier records. This pattern is consistent with repeated hidden-source handling and no logged completion, but does not establish the cause of the Explorer/DWM hang.
- **[A] Kernel-side retention recommendation for the KMD owner:** first add a small fixed per-DDI counter array of saturating atomics, incremented at entry and retained independently of the printable ring; expose/reset it through a versioned read-only diagnostic query. This preserves lifetime counts without consuming ring space. Keep the ring for ordered context and consider raising it from 16 KiB to 64 KiB only after measuring nonpaged-memory and flush costs. Add a monotonic sequence/overwrite counter to the dump envelope so tools can distinguish truncation from a complete short log and calculate exact overwritten-record counts. Do not infer exact loss from a larger ring alone.
- **[V]** Core tests cover repeated-argument detection, supplied SetVisN/FlipVis/KdDescAl totals, loss estimate, missing completion indicators, optional kd symbol/timestamp parsing, and arbitrary bytes. No guest, Windows API, GPU, or hardware is accessed.

```text
nvdriver-cpl vm-evidence nvwin_klog.txt --kd-log kd.log
nvdriver-cpl --json vm-evidence nvwin_klog.txt --kd-log kd.log
```

## 19. Driver health and diagnostics bundle v3 (CPL-1 / CPL-2)

- **[V]** `driver health [--scenario NAME] [--problem-code CODE] [--safe-boot MODE] [--json]` is a purely read-only assessment model over injected records: provider, driver version/date, SetupAPI/Configuration Manager problem code, service state, injected safe-boot flag, active display provider, CCD-LUID-to-NvAdmin identity mapping state, and adapter/backend presence. It is available only with the mock backend; live SetupAPI/SCM/safe-boot reads are not wired in this commit (no FFI, no process spawn, no registry read, no mutation, no IPC). Text and JSON report evidence source labels, ordered guidance-only actions, `guidance_only: true`, `mutating_actions_taken: false`, and `allow_driver_debug_in_safe_mode: false`.
- **[A]** Problem-code names and numeric values follow the public Windows `cfg.h` `CM_PROB_*` contract and the public Device Manager error-code table (`CM_PROB_NONE = 0`, through `CM_PROB_GUEST_ASSIGNMENT_FAILED = 0x39`). Unknown nonzero values are preserved numerically with `problem_name: null` and `problem_class: "unknown"`; the model never guesses. Safe actions are copyable guidance (for example documented `pnputil /disable-device`, `/delete-driver ... /uninstall`, `/scan-devices`, `/add-driver ... /install`, `/enable-device` or `/restart-device`) using placeholders rather than executing anything. Restart guidance requires a manual restart and never issues a reboot command. Blocked/unsigned drivers require a signed package; the panel never changes `bcdedit`, Secure Boot, or test-signing.
- **[A]** BasicDisplay recovery guidance treats `BasicDisplay.sys` as the safe-mode/setup/fallback driver per the public Microsoft Basic Display Driver contract. In safe mode the KMD is not expected to run; recovery is disable/uninstall/reinstall and the model explicitly forbids debugging the KMD in safe mode (`allow_driver_debug_in_safe_mode: false`). Rollback guidance notes that Device Manager Roll Back Driver is available only when Windows designated a backup after a successful install and functioning device, not merely because an older package exists in the Driver Store.
- **[A] Safe-boot OPEN:** safe-boot state is read only as an injected input (`safe_boot_detection: "injected_input_registry_read_not_performed"`). The classic `SafeBoot\Option` registry mechanism is UNVERIFIED against current Windows builds and is not consulted by this model; a future live reader must be checked on a Windows host before coding.
- **[A] Display-attribution OPEN:** the assessment distinguishes `basic_display_reported` from the LUID-to-NvAdmin gap: when the injected display provider claims our driver but the CCD LUID to NvAdmin adapter ID mapping is unverified, `display_attribution` is explicitly `unknown` with reason `ccd_luid_to_nvadmin_mapping_unverified`. Driver-active status from injected inputs does not prove Tier-1 scanout or pixel delivery.

### Diagnostics bundle v3 field table

`diag bundle [--out PATH] [--json]` remains the entry point; existing sections are preserved and new sections default to `null` on Mock.

| Field | Source / label | Notes |
| --- | --- | --- |
| `command`, `ok`, `schema_version` | build metadata | Always `diag`, true, `3`. |
| `cp_version` | build metadata | Crate version string. |
| `backend_kind` | `mock` or live | Derived from `GpuControlBackend::is_mock()`. |
| `adapters`, `telemetry`, `unlocks`, `display_topology`, `ccd_adapters` | `mock` or `backend_query` | Existing v2 read-only data; every string value is redacted in the export copy. |
| `profiles`, `effective_profiles` | `local_profile_file` | Existing local `ProfileSet`; effective rows resolve per application with `global` / `application_override` origins. |
| `os_build` | injected `Source` or `unavailable` | Optional `{source, version, build}`; offline default is `null`. |
| `driver_health` | injected CPL-1 assessment `source` or `unavailable` | Reuses the typed `HealthAssessment` records, including evidence labels; default `null` on Mock. |
| `driver_store` | injected `Source` or `unavailable` | Optional read-only CPL-5 inventory summary; default `null`. |
| `staged_package` | injected `Source` or `unavailable` | Optional staged INF/catalog file list with sizes and optional caller-supplied digest fields; no hashing is performed and no cryptographic digest is claimed. Default `null`. |
| `vm_evidence` | injected `Source` or `unavailable` | Optional bounded counts-only summary (parsed/malformed/total, ring flags, gate, verdict, tag count); no raw klog excerpt; default `null`. |
| `manifest` | section labels | Maps each section to its source label (`mock`, `backend_query`, `synthetic_offline_model`, `unavailable`, or `local_profile_file` for local profile data). |
| `redactions_applied` | integer count | Number of replacements made in the export copy only. |
| `errors` | backend source | Existing optional-query failures. |

- **[V]** Redaction is a pure helper (`diagnostics_v3.rs`) applied to every exported JSON string and key in the export copy; original input structures are never mutated. It replaces Windows user-profile paths (`\Users\<name>`, `\Documents and Settings\<name>`), Unix/macOS home paths (`/home/<name>`, `/Users/<name>`) with `<user>`, and UNC hostnames (`\\host\share`, `//host/share`) with `<host>`, plus optional configured user/host path segments. It is idempotent (second pass reports zero replacements) and tested against degenerate and adversarial inputs.
- **[V]** Host tests cover problem-code classification, safe-mode/BasicDisplay/absent-driver fixtures, guidance-only/never-mutating invariants, schema v3 sections and manifest labels, effective profiles, bounded vm-evidence summary, redaction counts and idempotence. No Windows FFI, live driver/device state, GPU, or VM behavior is claimed by these tests.
- **[A]** Both the CLI `diag bundle` and the native GUI Export Diagnostics action use the shared `diagnostics_export` schema-v3 redaction/write path (no second exporter). The GUI chooses its destination with the public Win32 save dialog (`OFN_OVERWRITEPROMPT`, no fixed working-directory filename), refuses silent overwrite in the model/job seam unless replacement was explicitly confirmed, and no longer appends raw klog excerpts; a host GUI-job test pins that unredacted user/host paths in adapter/profile fields cannot reach the written file.

## 20. Telemetry history and threshold model (CPL-4)

- **[A]** `apps/nvdriver-cpl/src/telemetry_history.rs` is a pure, bounded, in-memory model (`HISTORY_CAPACITY = 600`) over the existing `Telemetry` fields returned by the read-only backend query (including the stacked impl5 `pcie_gen` / `pcie_width` / `ecc_errors` fields, which stay `None`/`null` when the mock or backend does not supply them). It stores `TimedTelemetry { at_ms, source, sample }` records pushed by callers; it does not sleep, sample, write files, persist history, or interpolate missing fields. Each retained sample keeps its `Source` label (`backend_query` / `mock` / `synthetic_offline_model` / `unavailable`).
- **[V]** Per-field stats record `min`, integer-truncated `avg`, `max`, `present`/`samples`, latest value/source/time, stale age relative to the newest sample, and the distinct source labels seen for present values. Missing readings are `None` or JSON `null` gaps and are never treated as zero. The JSON export (`capacity`, `count`, `samples`, `series` with per-sample points) is deterministic and bounded by the ring capacity.
- **[V]** `ThresholdRule { field, warn_at, clear_below }` is a caller-supplied UI preference, not a hardware thermal/power policy claim. `evaluate` implements hysteresis: enter `warn` at or above `warn_at`, stay `warn` inside the band, clear at or below `clear_below`, and return `unknown` whenever the latest value is missing or the rule is invalid (`clear_below >= warn_at`). A missing value never carries over `clear` or `warn`.
- **[V]** CLI `telemetry history [ADAPTER_ID] [--samples N] [--json]` samples `1..=600` read-only `telemetry()` calls from the injected backend and prints the source-labelled stats rows or JSON history. The samples remain process-local memory; the existing worker-thread refresh and 15-second late-result invalidation are unchanged. Mock output is a deterministic fixture; no live measurement claim is made. GUI graph rendering is a later commit.

## 21. Driver-store inventory and dry-run plans (CPL-5 read-only slice)

- **[A]** `apps/nvdriver-cpl/src/driver_packages.rs` defines `DriverPackageRecord`, `PackageDiff`, `DryRunPlan`, rollback availability, and pure plan builders for `pnputil /add-driver ... /install`, `/delete-driver ... /uninstall`, `/disable-device`, and the no-PnPUtil-verb Device Manager rollback. Public basis: PnPUtil command syntax/examples and `DiRollbackDriver` (Microsoft Learn, links in module docs). No child process is ever spawned; a host test asserts the module contains no process-spawn API.
- **[A]** Rollback availability follows `DiRollbackDriver`, not "an older package exists": a rollback backup is designated only after a successful install on a functioning device. The pure record carries an optional `rollback_backup_designated` input (false for fixture PnPUtil text, which cannot observe designation) and the rollback plan emits an empty argv plus an explicit explanation because PnPUtil has no rollback verb.
- **[V]** A recorded `pnputil /enum-drivers` text fixture (`apps/nvdriver-cpl/tests/fixtures/pnputil_enum_drivers.txt`) is parsed by the pure fallback parser; it is labelled unstable/human-interface input and rejects malformed entries, missing provider/version fields, and duplicate published names. The mock backend supplies fixture inventory (via the optional default-unavailable `DriverPackageSource` trait) and marks the newest fixture package loaded only for offline demo/tests.
- **[V]** Plans explain lower-ranked installs (a non-highest-ranked package does not take effect under `/install`) and blocked reasons collect unknown elevation, unknown signer, or health-gate state. `apply_health_gate` blocks mutating plans in safe mode, unknown safe-boot state, or BasicDisplay fallback (`HealthInputs::safe_mode_mock`, `basic_display_mock`, `healthy_mock` tests). `driver list [--json]` and `driver plan install|rollback|delete|disable TARGET [--health-scenario NAME] [--json]` are mock-only, read-only, and print plans without executing them. Mutating execution remains blocked on KMD HLK seats S1–S3 and a `[VM]` lifecycle rehearsal.

## 22. Overlay FPS decision: Game Bar widget vs Desktop Duplication (CPL-9)

This is a **decision record and offline estimator only**; no capture path is implemented or claimed. Capture remains blocked on escape F1–F7 closing, a protected-content policy, and (for any "FPS on our adapter" claim) Tier-1 hardware vblank/flip truth.

| Option | Public mechanism | Trade-offs / gates |
|---|---|---|
| Xbox Game Bar widget | Public Xbox Game Bar widget API (`[D]` Microsoft Learn: Xbox Game Bar widgets overview) | Hosted by Game Bar; requires a UWP/MSIX app-extension and MSIX signing/packaging decision (OPEN). Widget host may be absent/disabled on VMs, servers, or headless systems, so CPL must degrade to the CPL-6 desktop HUD. No injection or process hook. |
| DXGI Desktop Duplication | Public Desktop Duplication API (`[D]` Microsoft Learn: Desktop Duplication API) | Sees **composited desktop frames**, not app presents; must always be labelled `displayed_frame_cadence`, never "present FPS" or latency. Limited concurrent clients and fails on desktop switch / mode change / protected content; needs protected-content handling before shipping. |

- **[A]** Rejected outright: DLL injection, Present hooks, anti-cheat bypasses, and vendor overlay SDKs. Anti-cheat/title cooperation is not required for either public route because neither injects code.
- **[A]** `apps/nvdriver-cpl/src/frame_stats.rs` is a pure estimator over caller-supplied timestamps (`t_ns`, kind `presented|duplicated|mode_switch`). It performs no capture and imports no capture API. `ModeSwitch` breaks segments; duplicate and non-monotonic timestamps are dropped and counted; gaps are noted without interpolating.
- **[V]** Output fields: `fps`, 1%-low (mean of slowest 1% of intervals), `jitter_ms` (population standard deviation of intervals), `samples`, segment/reason counts, and the fixed semantic label `displayed_frame_cadence`. Degenerate/sub-2-sample series yield `None`/`null` statistics plus reason counts. CLI `frame-stats FILE [--json]` parses a simple timestamp fixture and labels the result `synthetic_offline_model` with `capture_performed: false`.

## 23. Desktop mini-HUD model (CPL-6)

- **[A]** `apps/nvdriver-cpl/src/hud.rs` is the pure `HudModel::from_telemetry(telemetry, source, stale)` view model with a fixed row order: Temperature, GPU utilization, VRAM used/total, Power, SM clock, Memory clock. Each row carries its `Source` label (`backend_query|mock|synthetic_offline_model|unavailable`) and missing values render literal `N/A` with source `unavailable` (never zero). A stale badge reports a failed refresh or late invalidated result.
- **[V]** `hud show [--json]` reads one existing `telemetry()` sample through the current backend and prints the model or typed JSON; a failed read degrades to all-`N/A` rows with `stale: true` and source `unavailable`. No window, tray icon, hotkey, injection, hook, capture, persistence, or autostart path ships in this commit. No `SetWindowsHookEx` or capture symbol is used.
- **[A]** The live desktop mini-HUD window + `Shell_NotifyIcon` tray chrome is a separate follow-up branch gated on escape **F7** (the NvAdmin device has no SD check) and must stay read-only using existing typed queries. Offline tests cover full, all-`None`, partial-`None`, stale, and source-banner cases; visible window/DPI behaviour remains `[VM]`-only.

## 24. Advertised page backing audit (Tier 4)

**`[A]`** Static audit of every advertised `NavPage` against the read-only queries
available in `GpuControlBackend`/`WinBackend` (`[V]` host tests below). The view
model in [`page_model/mod.rs`](../apps/nvdriver-cpl/src/page_model/mod.rs) (one
small submodule per page family: `system_info`, `telemetry`, `display`,
`profiles`, `tuning`, `task_manager`, `about`, `health`, `hlk`; tests in
sibling test files) records a
`RowSource` for every row/detail and renders an explicit `not available`
reason when the backing query fails or is absent. Offline/synthetic models are
never substituted into page rows; mock-backend pages carry a mock-source
banner and mock row sources.

| Advertised page | Live/read-only backing | Explicit `not available` when backing absent |
|---|---|---|
| System Info | `NvAdminEnumAdapters`; `KMD_ADAPTER_INFO`, `KMD_GET_VRAM_MEMORY_INFO`, `KMD_GET_PCI_LOCATION`, `KMD_QUERY_REBAR_STATE`, `KMD_QUERY_TCC_MODE`, `KMD_NVML_QUERY_POWER_STATE`, `KMD_QUERY_NVENC_CAPS`, `KMD_QUERY_FEATURE_MASK`, `KMD_QUERY_WDDM_CAPS`, `KMD_CUDA_GET_API_VERSION`, `KMD_CUDA_QUERY_UVA_RANGE`, `KMD_CUDA_GET_P2P_CAPS`. | Per-field `not available` when an optional escape reply is missing/failed; whole-page row when enumeration fails/returns no adapters. |
| Live Telemetry | `KMD_NVML_GET_TELEMETRY`, `KMD_NVML_GET_UTILIZATION`, `KMD_QUERY_NVENC_CAPS` (when backend returns a snapshot). | Current RM dispatcher returns `NOT_SUPPORTED` for telemetry/utilization; page lists each field as `not available` with the backend error. |
| GPU Status | Adapter query fields plus `Telemetry` when present (including telemetry backend PCIe/ECC wire fields); `GpuStatusView::from_adapter_optional`. | Missing telemetry fields, shared memory, per-engine utilization, live lifecycle state, and policy throttle rows render `not available`; offline model diagnostics are CLI-only. |
| Display / Color / HDR / VRR | Windows CCD `QueryDisplayConfig` topology, Windows display mode enumeration, read-only CCD paths/klog display status when collected, supplied/read-only EDID audio summary (mock fixture only in mock mode). | CCD topology/mode/audio/status failures and uncollected MPO/HDR/VRR live capability each render `not available`; `offline_model_profile` is not presented as live capability. |
| Scanout Status | NvAdmin adapter identity, CCD `QDC_ALL_PATHS` snapshot, collected errors. | Missing snapshot, empty adapter list, missing CCD paths, and unqueried hardware scanout/vblank/flip tokens render `not available`. |
| Manage 3D Settings | Local versioned profile file and schema defaults (clearly labeled `DEFAULT`/local). | Live driver application is `NOT SUPPORTED` / `not available`; no setting claims `APPLIED`. |
| Video & Unlocked Features | Read-only adapter capability escapes via `unlock_status` (P2P, feature, WDDM caps, CUDA API, PCI, NVENC sessions, REBAR, TCC, power raw state). | Empty/failed capability query renders `not available` with reason; mock fixture values are labeled mock and missing optional values render unavailable. |
| Tuning (read-only) | `GpuControlBackend::tuning_state` / `tuning_limits` when a backend implements them without error. | `WinBackend` returns errors for both: every power/fan/clock state and limit row renders `not available` with the error; writes remain disabled. |
| Task Manager (WDDM) | Selected adapter identity and optional backend telemetry snapshot (separate from WDDM counters). | Segment capacity/usage, VidMm budgets, node metadata, DXGK_ADAPTER_PERFDATA, process GPU usage, per-engine utilization, and unsupported runtime rows render `not available`/N/A (`hardware detected: false`); no synthetic segment/node constants. |
| About & Diagnostics | Adapter identity/PCI, read-only klog ring decode/excerpt, diagnostics export. | Missing adapter, missing klog decode, and empty excerpt render `not available`/UNKNOWN; export appends only retained klog excerpt. |

**[V]** Host tests in `apps/nvdriver-cpl/src/page_model/tests.rs`, `health_tests.rs`, `hlk_tests.rs`, `profiles_tests.rs` and
`apps/nvdriver-cpl/src/gui/tests.rs` cover every page's backing invariants
(`PageModel::is_honest_backing`), explicit not-available rendering with a
failing backend, real query value propagation, mock-source labeling, and the
absence of synthetic offline-model constants on live pages. These tests are
offline only; no Windows VM, display, GPU, or driver was accessed.

## 25. Driver Health page view-model (CPL-1 landing)

- **[A]** `health_page(assessment, mock)` in `apps/nvdriver-cpl/src/page_model/health.rs` renders the pure CPL-1 `HealthAssessment` as a `PageModel` with a `Driver health state` row, problem code/name/class rows, `Display attribution`, one evidence row per `HealthEvidence` field with its source label, and ordered copyable `SafeAction` rows. Actions are text only (`guidance only; panel executed: false`); no executable action buttons or mutation paths exist in the page model.
- **[V]** The page renders all 15 `HealthState` labels from fixtures and keeps attribution `UNKNOWN` while `IdentityMapping::Unverified` (LUID-to-NvAdmin gap OPEN). Unavailable assessment inputs degrade to explicit `not available` rows rather than guessing state; read failures never abort the page. `GuiState` exposes a `NavPage::DriverHealth` page backed by `health_assessment` (mock refresh injects the healthy fixture; live refresh leaves inputs unavailable until a Windows probe lands).
- **[V]** Checked-in fixtures cover `lines()` and `to_json()` for all 11 mock scenarios (`tests/fixtures/driver_health_scenarios_lines.txt`, `driver_health_scenarios_json.jsonl`) and the rendered Driver Health page for all scenarios (`health_page_scenarios.txt`). No Windows FFI, registry read, SetupAPI/SCM probe, process spawn, or live driver state is claimed.

## 26. Per-application process picker model (CPL-3a)

- **[A]** `apps/nvdriver-cpl/src/app_picker.rs` implements the pure `ProcessRecord` → `PickerRow` model over injected process records: executable paths normalize through the existing `profiles::normalize_application_key`, invalid non-exe paths are skipped, duplicate app keys keep the lowest pid, and rows sort by app key then pid. `attach_process` inserts only into the local `ProfileSet` per-app scope (no-op on duplicate) and never writes the profile file or any driver/registry setting.
- **[V]** The optional default-unavailable `ProcessSource` trait returns a deterministic mock process fixture (`mock_processes`) on MockBackend/dyn mock and an explicit unavailable error elsewhere. `profiles pick [--profile-file PATH] [--json]` lists pid, exe basename/title, normalized app key, and attached badge; no live process enumeration or Toolhelp32 FFI ships here.
- **[V]** The Manage 3D Settings `profiles_page` (`page_model/profiles.rs`) shows `Add from running apps` rows from the picker (or an explicit `not available` row when empty). Attachment only edits the local profile file scope; no setting is marked `APPLIED`, and the Windows `UserGpuPreferences` OS preference bridge (`win_gpu_pref.rs`, read/write, backup/restore) is a separate Windows-FFI follow-up gated on OPEN-3a verification and a `[VM]` run.

## 27. HLK/WHQL preflight checklist (CPL-7)

- **[A]** `apps/nvdriver-cpl/src/hlk_preflight.rs` maps injected local hygiene results onto the 12 HLK/WHCP categories C1–C12 from `docs/HLK_AND_INSTALL_LIFECYCLE_SPEC.md` §1.2. State is one of `NotRun` / `Unknown` / `EvidencePresent` / `Failed`; there is no `PASS` state. Local imports yield at most `EvidencePresent`; `readiness_summary` never emits `certified` or `WHQL passed` for any input combination (exhaustive host test).
- **[V]** Empty inputs render every category `NOT RUN`, and the playlist label defaults to `UNKNOWN (read from HLK Studio)` (HLK spec Q1 / OPEN-C5). Optional `SignatureSource` trait defaults unavailable; Mock returns a clearly labeled fixture string (`WinVerifyTrust was not called`). The `.hlkx` importer (`import_hlkx`) refuses all bytes with an `UNVERIFIED` schema error until a real rig-produced package is inspected (OPEN-C6).
- **[V]** `hlk preflight [--inf-hygiene TEXT] [--pe-gate TEXT] [--driver-ver-stamped yes|no] [--catalog-present yes|no] [--signature-status TEXT] [--playlist TEXT] [--json]` prints text/JSON over injected inputs; default output matches a checked-in golden. `hlk_page(inputs, mock)` in `page_model/hlk.rs` renders a read-only page (`NavPage::HlkPreflight`) with playlist, category states, an explicit `.hlkx` not-available row, and no release-claim wording. No HLK execution, rig access, or certification claim is made.

## 28. Accessibility labels on page and control view-models (CPL-8 model slice)

- **[A]** `ViewRow` now carries `accessible_label` and `accessible_value` (derived from the row label and value; unavailable rows spell out `not available (<reason>)`) plus `accessible_text()` returning `"label, value, source"`. `DetailLine` carries the same fields (label `Detail`, value text). `PageModel::accessible_lines(mock)` includes the mock/live source banner first, then rows, details, and notices; no state is conveyed by colour or omission alone.
- **[V]** Host tests iterate all 12 `NavPage` builders (including Driver Health and HLK Preflight) and assert non-empty accessible label/value on every row/detail, mock banner presence in accessible lines, and checked-in goldens for two representative pages (`system_info_accessible_golden.txt`, `driver_health_accessible_golden.txt`). `GuiState::action_accessible_controls()` exposes non-empty label/value descriptions for every shell action button and is host-tested.
- **[A]** The Windows UI Automation/MSAA provider bridge (`win_uia.rs`) is a separate Windows-FFI follow-up; screen-reader announcements, focus order, and DPI text scaling remain `[VM]` manual verification items (spec §17). No GUI was launched and no accessibility API was called in this commit.
