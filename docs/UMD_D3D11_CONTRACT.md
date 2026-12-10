# D3D11 user-mode driver (UMD) contract for `nvdriver_wddm.sys`

Cycle 3 / ticket `P1-5`. Evidence tags: `[VM]` observed on the disposable VFIO VMs, `[A]` static analysis of a
disassembly or of the WDK 10.0.26100.0 headers (read on `vm-debugger`; headers are not copied into this repo),
`[V]` offline tests. Nothing here is a claim that a UMD exists or works: **none exists yet.**

## 1. Proof: DWM requires a working D3D11 device on our adapter

`[VM]` `dwm.exe` (10.0.26100.9818) crash-loops about every 2-4 s on the target (build #151/#152). Every crash is
identical: `dwmcore.dll` 10.0.26100.10248, fault offset `0x236dc6`, exception `0x889800b3`, `Dwminit` exit code
`0x889800b3`. Each respawn re-submits `NtUserSetDisplayConfig(0x380A0)`; that is the display blink.

`[VM]` Full dump (`WER LocalDumps`, `DumpType=2`) analysed with `cdb` on `vm-debugger` (`C:\dwm.dmp`):

```text
KERNELBASE!RaiseFailFastException
dwmcore!MilFailFastForHR+0x55
dwmcore!CFailFastError::~CFailFastError+0x3f
dwmcore!CD3DDevice::CreateD3D11Device+0x1b6        <- exception address
dwmcore!CD3DDevice::Create+0x51
dwmcore!CDeviceManager::CreateNewDevice+0x97 / GetDevice+0xc1
dwmcore!CLegacyRenderTarget::EnsureSwapChain+0x21fe43
dwmcore!CLegacyRenderTarget::CheckOcclusionState / CRenderTargetManager::CheckOcclusionState
dwmcore!CComposition::PreRender+0xa47  <- ProcessComposition <- MainCompositionThreadLoop
```

`[VM]` Stack slot `[rsp+0x50]` of `CreateD3D11Device` at the fault holds `0x887A0004` =
`DXGI_ERROR_UNSUPPORTED`: the HRESULT returned by `D3D11CreateDevice` for our adapter.

`[A]` `CreateD3D11Device` disassembly (`uf` on the dump):

1. `CD3DDevice::GetAdapterInfo` fills a block; the adapter `VendorId` is read from it (`[rbp+0x70]`).
2. It calls `d3d11!D3D11CreateDevice(pAdapter = <our IDXGIAdapter>, DriverType = 0 /*D3D_DRIVER_TYPE_UNKNOWN*/,
   Software = NULL, Flags = ..., FeatureLevels..., SDKVersion = 7, ...)` through `_imp_D3D11CreateDevice`.
3. If the HRESULT is negative it fail-fasts. The code chosen depends only on the vendor id:
   `0x1002` -> `0x889800B2`, `0x10DE` -> `0x889800B3`, `0x8086` -> `0x889800B1`, `0x4D4F4351` ("QCOM") ->
   `0x889800B4`, anything else -> `0x889800B0`. `!error 889800b3` = "DWM failed to create an nVidia graphics device".
4. This function contains **no WARP/software fallback**. DWM passes our adapter and `UNKNOWN`; the only way to
   continue is for `D3D11CreateDevice` on that adapter to succeed.

`[VM]` Why it fails: the INF names `nvwgf2umx.dll` / `nvoglv64.dll` as UMDs, and none of `nvwgf2umx.dll`,
`nvoglv64.dll`, `nvldumdx.dll`, `nvwgf2um.dll` exists on the target (`System32`, `DriverStore`). `dwm.exe` loads only
`dxgi.dll`, `d3d11.dll`, `d3d10warp.dll`. `d3d11` resolves the per-adapter UMD file name through
`D3DKMTQueryAdapterInfo(KMTQAITYPE_UMDRIVERNAME = 1)` with `D3DKMT_UMDFILENAMEINFO.Version = KMTUMDVERSION_DX11 (2)`
(`[A]` d3dkmthk.h) and then calls `OpenAdapter10_2` in that DLL.

## 2. Is there a documented Full-WDDM mechanism that lets DWM compose with WARP instead?

`[A]` Searched `d3dkmddi.h` (WDK 10.0.26100.0) for any `DXGK_DRIVERCAPS` / adapter-type / flag allowing a full WDDM
adapter to be rendered by WARP. Findings:

- `DXGK_DRIVERCAPS` has no render-only, software-device or "use Basic Render Driver" capability. The only match
  for "software device" is `SupportSoftwareDeviceBitmaps` (GDI redirection bitmaps), which is unrelated.
- The only render-less model in the headers is **display-only**: `DXGKDDI_PRESENTDISPLAYONLY`,
  `DXGKARG_PRESENT_DISPLAYONLY`, `DXGK_INTERRUPT_DISPLAYONLY_VSYNC`, `DXGK_INTERRUPT_DISPLAYONLY_PRESENT_PROGRESS`.
  That is the KMDOD path (how the Microsoft Basic Display Adapter is driven with WARP rendering). Project rule
  (`AGENTS.md`, memory "Full WDDM only") excludes it.
- `WDDMVersion`, `FlipCaps`, `PresentationCaps`, `SupportDirectFlip` etc. describe KMD capabilities; none of them
  changes which user-mode DLL `d3d11` opens for the adapter.

**Conclusion (`[A]` + `[VM]`): there is no documented Full-WDDM setting that stops `0x889800b3`. A Full-WDDM `0x10DE`
adapter needs a D3D11-capable UMD (Branch B).** (A negative search is not a proof of impossibility; it is
"no mechanism found in the selected WDK headers and none in the observed `dwmcore` code path".)

## 3. UMD entry-point ABI (WDK 10.0.26100.0, x64)

`[A]` Offsets below are computed from the declared field order of `d3d10umddi.h` / `dxgiddi.h`; they have not been
compiled against a header (no layout test yet). Pointers are 8 B, `UINT` 4 B, natural alignment.

Exports of the reference `d3d10warp.dll` 10.0.26100.9278 `[VM]`: `OpenAdapter`, `OpenAdapter10_2`, `OpenAdapter12`,
`OpenDisplayAdapter1`. `d3d11.dll` calls `OpenAdapter10_2` in the vendor UMD (`D3D11_UMD_MODE_NATIVE11`). Minimum
for our `nvdriver_umd64.dll`: export `OpenAdapter10_2` (and `OpenAdapter10` for the D3D10 path if needed).

```text
HRESULT APIENTRY OpenAdapter10_2(D3D10DDIARG_OPENADAPTER*)

D3D10DDIARG_OPENADAPTER (0x28)
  +0x00 hRTAdapter      D3D10DDI_HRTADAPTER   in   runtime handle (pointer-sized)
  +0x08 hAdapter        D3D10DDI_HADAPTER     out  driver handle (pointer-sized, driver-owned)
  +0x10 Interface       UINT                  in   interface version
  +0x14 Version         UINT                  in   runtime version
  +0x18 pAdapterCallbacks CONST D3DDDI_ADAPTERCALLBACKS*  in
  +0x20 pAdapterFuncs / pAdapterFuncs_2 (union)  out  driver function table

D3D10_2DDI_ADAPTERFUNCS (0x28)
  +0x00 pfnCalcPrivateDeviceSize  SIZE_T (D3D10DDI_HADAPTER, const D3D10DDIARG_CALCPRIVATEDEVICESIZE*)
  +0x08 pfnCreateDevice           HRESULT (D3D10DDI_HADAPTER, D3D10DDIARG_CREATEDEVICE*)
  +0x10 pfnCloseAdapter           HRESULT (D3D10DDI_HADAPTER)
  +0x18 pfnGetSupportedVersions   HRESULT (D3D10DDI_HADAPTER, UINT32* puEntries, UINT64* pSupportedDDIInterfaceVersions)
  +0x20 pfnGetCaps                HRESULT (D3D10DDI_HADAPTER, const D3D10_2DDIARG_GETCAPS*)
```

DDI interface versions `[A]` (`D3D1xDDI_INTERFACE_VERSION = (major << 16) | minor`, `SUPPORTED = (iface << 32) | (build << 16)`):

| Name | Interface | Build | `*_SUPPORTED` |
|---|---|---|---|
| `D3D10_0_DDI` | `0x000A0001` | 4 | `0x000A0001_00040000` |
| `D3D10_1_DDI` | `0x000A0002` | 1 | `0x000A0002_00010000` |
| `D3D11_0_DDI` | `0x000B000A` | 2 | `0x000B000A_00020000` |

`D3D10DDIARG_CREATEDEVICE` (`[A]`, first fields only): `+0x00 hRTDevice`, `+0x08 Interface`, `+0x0C Version`,
`+0x10 pKTCallbacks (D3DDDI_DEVICECALLBACKS*)`, `+0x18` union of device-function-table pointers
(`pDeviceFuncs`, `p10_1DeviceFuncs`, `p11DeviceFuncs` when `Interface == D3D11_0_DDI_INTERFACE_VERSION`,
`p11_1DeviceFuncs`, `pWDDM1_3DeviceFuncs`, `pWDDM2_0DeviceFuncs`, ...). Fields after the union (UM callbacks,
`DXGI_DDI_BASE_ARGS`) are **not yet extracted**; extract them before writing code.

DXGI base table the UMD fills via `DXGI_DDI_BASE_ARGS` (`dxgiddi.h`), `DXGI_DDI_BASE_FUNCTIONS` (0x38, seven
`__stdcall` pointers): `+0x00 pfnPresent`, `+0x08 pfnGetGammaCaps`, `+0x10 pfnSetDisplayMode`,
`+0x18 pfnSetResourcePriority`, `+0x20 pfnQueryResourceResidency`, `+0x28 pfnRotateResourceIdentities`, `+0x30 pfnBlt`.
`DXGI_DDI_BASE_ARGS.pDXGIBaseCallbacks` is an input pointer to record; the function-table union
(`pDXGIDDIBaseFunctions6_1` / `5` / `4` ... by `D3D_UMD_INTERFACE_VERSION`) is output.

Device function tables: `D3D11DDI_DEVICEFUNCS` has 152 function pointers and `D3DWDDM2_0DDI_DEVICEFUNCS` 153
(`[A]` counted in the header). Even a "minimal" DWM-capable UMD must populate resource creation, views, shaders,
state objects, `Draw*`, `Map/Unmap`, `Flush`, query/predicate, `CheckFormatSupport`, `CheckMultisampleQualityLevels`
and the DXGI present path, and must report D3D feature-level >= 10_0 caps through `pfnGetCaps`
(`D3D11DDICAPS_*` enum in `d3d10umddi.h`). This is a large piece of work; there is no shortcut in the DDI.

Call chain needed for DWM (`[A]`, from the DDI shape): `OpenAdapter10_2` -> `pfnGetSupportedVersions` /
`pfnGetCaps` -> `pfnCalcPrivateDeviceSize` -> `pfnCreateDevice` (fills the function table, records runtime
callbacks) -> `CreateResource` (swap-chain buffers / primary) -> `DXGI pfnPresent` -> runtime callback
`pfnPresentCb` / `D3DKMTPresent` -> KMD `DxgkDdiPresent`/`SetVidPnSourceAddress`. UMD <-> KMD private data goes
through `D3DDDICB_QUERYADAPTERINFO` (our `DxgkDdiQueryAdapterInfo` `KMTQAITYPE_UMDRIVERPRIVATE = 0`) and
`DxgkDdiEscape` / context-allocation private data.

## 4. KMD items to fix together with the UMD (do not skip)

- `[A]` `kernel-wddm/src/dxgk.rs` `WddmDeviceCaps` query answers `0x2400` (`DXGKDDI_WDDMv2_4`) while
  `DXGK_DRIVERCAPS.WDDMVersion` is `0x2600` (`DXGKDDI_WDDMv2_6`) in `src/nvidia/src/rmapi/mod.rs` (and `0x3300` at
  `rmapi/mod.rs:797`). Align these before the UMD negotiates a DDI interface version against the KMD.
  `d3dkmddi.h` values: `v2_4=0x2400`, `v2_6=0x2600`, `v2_9=0x2900`.
- `[VM]` `PresentationCaps` is zero; `FlipCaps = 0x2` (`FlipOnVSyncMmIo`) is reported without an implemented DIRQL flip
  (see `docs/DISPLAY_SCANOUT_CONTRACT.md` section 3).
- `[VM]` `ControlInterrupt2` for `DXGK_INTERRUPT_CRTC_VSYNC` is enabled/disabled by dxgkrnl, but no
  `DxgkCbNotifyInterrupt` VSync is ever delivered (interrupt counter 0). DWM's present throttle relies on VSync; needs a
  real or timer-driven VSync `DxgkCbNotifyInterrupt` + `DxgkCbNotifyDpc`.
- `[VM]` Present from the CDD is a full-screen Blt (`Flags = 1`, `NumSrc = NumDst = 0`); the source/destination
  are not in the allocation-list count fields. A D3D11 UMD present will arrive through different DDIs
  (`DxgkDdiPresent` with UMD-built DMA buffer / `SetVidPnSourceAddress`), so the scanout copy design must wait
  for the UMD present path.

## 5. Decision needed / next cycle

1. Branch B is selected on the evidence above: scaffold a clean-room, pure `#![no_std]`-where-possible Rust
   `nvdriver_umd64.dll` (user-mode: `std` is allowed there, but zero C/C++ and no NVIDIA binaries/headers copied).
2. First deliverable should be the smallest UMD for which `D3D11CreateDevice(our adapter)` returns `S_OK` at
   feature level 10_0/11_0, verified with the `dwm` dump harness: `dwm.exe` must stay alive and `SetDisplayConfig`
   re-submission must stop. Rendering correctness comes afterwards.
3. Register it in the INF via `UserModeDriverName`/`InstalledDisplayDrivers` (already referenced as `nvwgf2umx.dll`;
   rename or provide that file name) and verify `D3DKMTQueryAdapterInfo(UMDRIVERNAME)` returns it.
