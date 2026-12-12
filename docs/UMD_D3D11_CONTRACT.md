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

`[A]` The offsets in this section were first computed by hand; section 6 supersedes them with sizes/offsets
measured by clang's record-layout dump of the real WDK 10.0.26100.0 headers (`[VM]` tool run, see section 6). Pointers are 8 B, `UINT` 4 B, natural alignment.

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

Device function tables: `D3D11DDI_DEVICEFUNCS` has **150** function pointers (1200 B, measured in section 6; an earlier
text count of 152 was wrong because it counted typedef lines). Even a "minimal" DWM-capable UMD must populate resource creation, views, shaders,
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
   feature level 10_0/11_0, with the `dwm` dump harness as the
   acceptance check: `dwm.exe` must stay alive and `SetDisplayConfig`
   re-submission must stop. Rendering correctness comes afterwards.
3. Register it in the INF via `UserModeDriverName`/`InstalledDisplayDrivers` (already referenced as `nvwgf2umx.dll`;
   rename or provide that file name) and verify `D3DKMTQueryAdapterInfo(UMDRIVERNAME)` returns it.

## 6. Measured WDK 10.0.26100.0 x64 layouts (`[VM]` probe on `vm-debugger`)

Method: a throw-away C++ translation unit (kept outside this repo, in the session scratchpad) that only includes
`windows.h`, `winternl.h`, `d3d10umddi.h`, `dxgiddi.h` and declares one variable of each type was compiled with
`clang-cl` (LLVM 23.1.7, target x86_64-pc-windows-msvc, `D3D11DDI_MINOR_HEADER_VERSION = 25` and
`D3D10DDI_MINOR_HEADER_VERSION = 2`, the header defaults) using `-Xclang -fdump-record-layouts-complete`. Nothing was
linked or run, and no header text is copied here: only the computed sizes/offsets. These are layout facts, not proof
that a UMD built from them works (`[V]` layout tests do not exist yet).

| Type | sizeof | Offsets |
|---|---|---|
| `D3D10DDIARG_OPENADAPTER` | 0x28 | hRTAdapter 0x00, hAdapter 0x08, Interface 0x10, Version 0x14, pAdapterCallbacks 0x18, pAdapterFuncs / pAdapterFuncs_2 0x20 |
| `D3D10_2DDI_ADAPTERFUNCS` | 0x28 | CalcPrivateDeviceSize 0x00, CreateDevice 0x08, CloseAdapter 0x10, GetSupportedVersions 0x18, GetCaps 0x20 |
| `D3D10DDIARG_CALCPRIVATEDEVICESIZE` | 0x0C | Interface 0x00, Version 0x04, Flags 0x08 |
| `D3D10DDIARG_CREATEDEVICE` | 0x58 | hRTDevice 0x00, Interface 0x08, Version 0x0C, pKTCallbacks 0x10, device-funcs union 0x18 (`pDeviceFuncs`, `p10_1`, `p11` when Interface = D3D11_0, `p11_1`, WDDM1_3, WDDM2_0, 2_1, 2_2, 2_6 variants), hDrvDevice 0x20, DXGIBaseDDI (`DXGI_DDI_BASE_ARGS`) 0x28 (pDXGIBaseCallbacks 0x28, function-table union 0x30), hRTCoreLayer 0x38, UM-callbacks union 0x40 (`pUMCallbacks`, `p11UMCallbacks`, WDDM2_0/2_2/2_6 variants), Flags 0x48, ppfnRetrieveSubObject 0x50 |
| `D3D10_2DDIARG_GETCAPS` | 0x20 | Type 0x00, pInfo 0x08, pData 0x10, DataSize 0x18 |
| `DXGI_DDI_BASE_ARGS` | 0x10 | pDXGIBaseCallbacks 0x00, function-table union 0x08 (`pDXGIDDIBaseFunctions` ... `Functions6_1`, chosen by `D3D_UMD_INTERFACE_VERSION`) |
| `DXGI_DDI_BASE_CALLBACKS` | 0x28 | pfnPresentCb 0x00, PresentMultiplaneOverlayCb 0x08, PresentMultiplaneOverlay1Cb 0x10, SubmitPresentBltToHwQueueCb 0x18, SubmitPresentToHwQueueCb 0x20 |
| `DXGI_DDI_BASE_FUNCTIONS` | 0x38 | Present 0x00, GetGammaCaps 0x08, SetDisplayMode 0x10, SetResourcePriority 0x18, QueryResourceResidency 0x20, RotateResourceIdentities 0x28, Blt 0x30 |
| `DXGI1_3_DDI_BASE_FUNCTIONS` | 0x90 | 18 slots: the 7 above, then ResolveSharedResource, Blt1, OfferResources, ReclaimResources, GetMultiplaneOverlayCaps, GetMultiplaneOverlayGroupCaps, Reserved1, PresentMultiplaneOverlay, Reserved2, Present1, CheckPresentDurationSupport (last at 0x88) |
| `D3DDDI_ADAPTERCALLBACKS` | 0x18 | pfnQueryAdapterInfoCb 0x00, pfnGetMultisampleMethodListCb 0x08, pfnQueryAdapterInfoCb2 0x10 |
| `D3DDDI_DEVICECALLBACKS` | 0x208 | 65 pointers, slot i at `8*i` (first pfnAllocateCb 0x00, pfnPresentCb 0x28, pfnRenderCb 0x30, pfnLockCb 0x38, pfnUnlockCb 0x40, pfnEscapeCb 0x48, pfnCreateContextCb 0x70, last pfnSubmitHistorySequenceCb 0x200). Section 11 corrects an earlier 0x78 for `pfnCreateContextCb`. |
| `D3D11DDI_DEVICEFUNCS` | 0x4B0 (1200) | 150 pointers, slot i at `8*i`, full list below |
| `DXGK_DRIVERCAPS` (KMD) | 0x250 (592) | PresentationCaps 0x34, MaxQueuedFlipOnVSync 0x38, FlipCaps 0x3C, SchedulingCaps 0x40, MemoryManagementCaps 0x44, WDDMVersion 0x150, SupportDirectFlip 0x21B |

`D3D10_2DDICAPS_TYPE` values used for `GetCaps` (`[A]`, header): `D3D11DDICAPS_THREADING = 128`, `SHADER = 129`,
`3DPIPELINESUPPORT = 130`, `D3D11_1DDICAPS_D3D11_OPTIONS = 131`, `ARCHITECTURE_INFO = 132`,
`SHADER_MIN_PRECISION_SUPPORT = 134`, `D3DWDDM1_3DDICAPS_D3D11_OPTIONS1 = 136`, `MARKER = 137`,
`D3DWDDM2_0DDICAPS_D3D11_OPTIONS2 = 143`, `MEMORY_ARCHITECTURE = 145`, `TEXTURE_LAYOUT = 149`,
`SWIZZLE_PATTERN = 150`, `D3D11_OPTIONS3 = 152`, `GPUVA_CAPS = 153`, `TEXTURE_LAYOUT1 = 154`,
`D3DWDDM2_2DDICAPS_SHADERCACHE = 155`, `D3DWDDM2_2DDICAPS_TEXTURE_LAYOUT = 156`, `SWIZZLE_PATTERN = 157`,
`D3DWDDM3_2DDICAPS_D3D11_OPTIONS6 = 158`, `D3D12_DOWNLEVEL_DDICAPS_UMDFILENAME = 200`.
Payloads for the three mandatory ones are a single `UINT Caps`: threading (`FREETHREADED 0x1`, `COMMANDLISTS 0x2`,
`COMMANDLISTS_BUILD_2 0x4`), shader (`DOUBLES 0x1`, compute+raw/structured in SM4.x `0x2`, `DEBUGGABLE 0x4`, plus
`0x8..0x40` for WDDM1.3+/2.0 features) and 3D pipeline support (bit `1 << level`, levels `10_0 = 0`, `10_1 = 1`,
`11_0 = 2`, `11_1 = 3`, `9_1..9_3 = 4..6`, `12_0 = 7`, `12_1 = 8`). Interface versions: `D3D11_0 = 0x000B000A`,
`D3D10_1 = 0x000A0002`, `D3D10_0 = 0x000A0001`.

`D3D11DDI_DEVICEFUNCS` slot table (`+offset` name, three columns in slot order; names are the public API member
names minus the `pfn` prefix):

| a | b | c |
|---|---|---|
| `+0x0` DefaultConstantBufferUpdateSubresourceUP | `+0x190` ResourceCopy | `+0x320` SetTextFilterSize |
| `+0x8` VsSetConstantBuffers | `+0x198` ResourceResolveSubresource | `+0x328` ResourceConvert |
| `+0x10` PsSetShaderResources | `+0x1a0` ResourceMap | `+0x330` ResourceConvertRegion |
| `+0x18` PsSetShader | `+0x1a8` ResourceUnmap | `+0x338` DrawIndexedInstancedIndirect |
| `+0x20` PsSetSamplers | `+0x1b0` ResourceIsStagingBusy | `+0x340` DrawInstancedIndirect |
| `+0x28` VsSetShader | `+0x1b8` RelocateDeviceFuncs | `+0x348` CommandListExecute |
| `+0x30` DrawIndexed | `+0x1c0` CalcPrivateResourceSize | `+0x350` HsSetShaderResources |
| `+0x38` Draw | `+0x1c8` CalcPrivateOpenedResourceSize | `+0x358` HsSetShader |
| `+0x40` DynamicIABufferMapNoOverwrite | `+0x1d0` CreateResource | `+0x360` HsSetSamplers |
| `+0x48` DynamicIABufferUnmap | `+0x1d8` OpenResource | `+0x368` HsSetConstantBuffers |
| `+0x50` DynamicConstantBufferMapDiscard | `+0x1e0` DestroyResource | `+0x370` DsSetShaderResources |
| `+0x58` DynamicIABufferMapDiscard | `+0x1e8` CalcPrivateShaderResourceViewSize | `+0x378` DsSetShader |
| `+0x60` DynamicConstantBufferUnmap | `+0x1f0` CreateShaderResourceView | `+0x380` DsSetSamplers |
| `+0x68` PsSetConstantBuffers | `+0x1f8` DestroyShaderResourceView | `+0x388` DsSetConstantBuffers |
| `+0x70` IaSetInputLayout | `+0x200` CalcPrivateRenderTargetViewSize | `+0x390` CreateHullShader |
| `+0x78` IaSetVertexBuffers | `+0x208` CreateRenderTargetView | `+0x398` CreateDomainShader |
| `+0x80` IaSetIndexBuffer | `+0x210` DestroyRenderTargetView | `+0x3a0` CheckDeferredContextHandleSizes |
| `+0x88` DrawIndexedInstanced | `+0x218` CalcPrivateDepthStencilViewSize | `+0x3a8` CalcDeferredContextHandleSize |
| `+0x90` DrawInstanced | `+0x220` CreateDepthStencilView | `+0x3b0` CalcPrivateDeferredContextSize |
| `+0x98` DynamicResourceMapDiscard | `+0x228` DestroyDepthStencilView | `+0x3b8` CreateDeferredContext |
| `+0xa0` DynamicResourceUnmap | `+0x230` CalcPrivateElementLayoutSize | `+0x3c0` AbandonCommandList |
| `+0xa8` GsSetConstantBuffers | `+0x238` CreateElementLayout | `+0x3c8` CalcPrivateCommandListSize |
| `+0xb0` GsSetShader | `+0x240` DestroyElementLayout | `+0x3d0` CreateCommandList |
| `+0xb8` IaSetTopology | `+0x248` CalcPrivateBlendStateSize | `+0x3d8` DestroyCommandList |
| `+0xc0` StagingResourceMap | `+0x250` CreateBlendState | `+0x3e0` CalcPrivateTessellationShaderSize |
| `+0xc8` StagingResourceUnmap | `+0x258` DestroyBlendState | `+0x3e8` PsSetShaderWithIfaces |
| `+0xd0` VsSetShaderResources | `+0x260` CalcPrivateDepthStencilStateSize | `+0x3f0` VsSetShaderWithIfaces |
| `+0xd8` VsSetSamplers | `+0x268` CreateDepthStencilState | `+0x3f8` GsSetShaderWithIfaces |
| `+0xe0` GsSetShaderResources | `+0x270` DestroyDepthStencilState | `+0x400` HsSetShaderWithIfaces |
| `+0xe8` GsSetSamplers | `+0x278` CalcPrivateRasterizerStateSize | `+0x408` DsSetShaderWithIfaces |
| `+0xf0` SetRenderTargets | `+0x280` CreateRasterizerState | `+0x410` CsSetShaderWithIfaces |
| `+0xf8` ShaderResourceViewReadAfterWriteHazard | `+0x288` DestroyRasterizerState | `+0x418` CreateComputeShader |
| `+0x100` ResourceReadAfterWriteHazard | `+0x290` CalcPrivateShaderSize | `+0x420` CsSetShader |
| `+0x108` SetBlendState | `+0x298` CreateVertexShader | `+0x428` CsSetShaderResources |
| `+0x110` SetDepthStencilState | `+0x2a0` CreateGeometryShader | `+0x430` CsSetSamplers |
| `+0x118` SetRasterizerState | `+0x2a8` CreatePixelShader | `+0x438` CsSetConstantBuffers |
| `+0x120` QueryEnd | `+0x2b0` CalcPrivateGeometryShaderWithStreamOutput | `+0x440` CalcPrivateUnorderedAccessViewSize |
| `+0x128` QueryBegin | `+0x2b8` CreateGeometryShaderWithStreamOutput | `+0x448` CreateUnorderedAccessView |
| `+0x130` ResourceCopyRegion | `+0x2c0` DestroyShader | `+0x450` DestroyUnorderedAccessView |
| `+0x138` ResourceUpdateSubresourceUP | `+0x2c8` CalcPrivateSamplerSize | `+0x458` ClearUnorderedAccessViewUint |
| `+0x140` SoSetTargets | `+0x2d0` CreateSampler | `+0x460` ClearUnorderedAccessViewFloat |
| `+0x148` DrawAuto | `+0x2d8` DestroySampler | `+0x468` CsSetUnorderedAccessViews |
| `+0x150` SetViewports | `+0x2e0` CalcPrivateQuerySize | `+0x470` Dispatch |
| `+0x158` SetScissorRects | `+0x2e8` CreateQuery | `+0x478` DispatchIndirect |
| `+0x160` ClearRenderTargetView | `+0x2f0` DestroyQuery | `+0x480` SetResourceMinLOD |
| `+0x168` ClearDepthStencilView | `+0x2f8` CheckFormatSupport | `+0x488` CopyStructureCount |
| `+0x170` SetPredication | `+0x300` CheckMultisampleQualityLevels | `+0x490` RecycleCommandList |
| `+0x178` QueryGetData | `+0x308` CheckCounterInfo | `+0x498` RecycleCreateCommandList |
| `+0x180` Flush | `+0x310` CheckCounter | `+0x4a0` RecycleCreateDeferredContext |
| `+0x188` GenMips | `+0x318` DestroyDevice | `+0x4a8` RecycleDestroyCommandList |

## 7. `d3d10warp.dll!OpenAdapter10_2` feasibility (`[A]` from the `dwm` dump, WARP 10.0.26100.9278)

Disassembly (`uf` in `cdb` on `vm-debugger`, symbols from the Microsoft symbol server):

1. `OpenAdapter10_2` -> `InitDLL()`; takes a global DDI critical section; if a WARP config flag is set it forces
   MXCSR `0x1F80`; calls `OpenAdapterInternal<D3D10DDIARG_OPENADAPTER>(pArg)`.
2. `OpenAdapterInternal` allocates a 0x90-byte `UMAdapter`, constructs it and calls `UMAdapter::Open` ->
   `UMAdapter::OpenCommon`.
3. `OpenCommon` stores `hRTAdapter` and the runtime callbacks, then calls the runtime's
   **`pAdapterCallbacks->pfnQueryAdapterInfoCb`** (offset 0x00 of `D3DDDI_ADAPTERCALLBACKS`, via the saved pointer at
   `UMAdapter+0x18`) with a **0x0C-byte** private-data buffer inside the adapter object; if that call fails it retries
   with an **8-byte** buffer. **Both paths then return success** (the failure is ignored).

Conclusions `[A]`:
- `OpenAdapter10_2` itself uses only the standard `D3D10DDIARG_OPENADAPTER` fields and the standard first adapter
  callback; it calls no WARP-private runtime hook at open time and does not fail if the KMD rejects the 12/8-byte
  private-data query. Our KMD currently answers `DXGKQAITYPE_UMDRIVERPRIVATE` only for sizes
  `UMDRIVERPRIVATE_SIZE_621`, `_582` and `COMPACT (0x40D)` and returns `STATUS_INVALID_PARAMETER` otherwise, which `d3d10warp`
  tolerates.
- **Not established:** `pfnCreateDevice` / resource creation / present in `d3d10warp` were not disassembled. WARP is a
  software renderer that draws into allocations obtained through `pfnAllocateCb` and CPU-maps them with
  `pfnLockCb`; against our adapter that means our KMD must create CPU-visible system allocations from WARP-supplied
  private data and implement `DxgkDdiLock`/`Unlock` and a real Blt for `DxgkDdiPresent`. Whether WARP also requires
  Basic-Render-Driver-private escapes or allocation private data is unknown.
- Therefore a **delegating shim (`nvdriver_umd64.dll` forwarding `OpenAdapter10_2` to the inbox `d3d10warp.dll`) is a
  cheap, falsifiable experiment** (stage 1: does `D3D11CreateDevice(our adapter)` return `S_OK` and does `dwm.exe` stop
  crashing?), but it is NOT proven feasible, and a full 150-slot pure-Rust implementation remains the fallback.
  The shim would also need a way to be named by `UserModeDriverName` while still loading `d3d10warp.dll` from
  System32; not verified.

## 8. KMD checks done for build #153 (`[A]`/`[VM]`)

- `DXGK_QUERYADAPTERINFOTYPE` in the KMD DDI is a different enum from `D3DKMT_QUERYADAPTERINFOTYPE`:
  `DXGKQAITYPE_UMDRIVERPRIVATE = 0`, `DXGKQAITYPE_DRIVERCAPS = 1`, `QUERYSEGMENT = 2`. `KMTQAITYPE_UMDRIVERNAME = 1`
  is a **user-mode D3DKMT** query that dxgkrnl answers itself from the adapter's registry (`UserModeDriverName`
  written by the INF); it is not a miniport callback. So there is no KMD handler to add for the UMD file name: the
  INF is what makes `d3d11` find `nvdriver_umd64.dll` (or whatever name we ship), and the file must be in System32.
- `WddmDeviceCaps` answer changed `0x2400` -> `0x2600` to match `DXGK_DRIVERCAPS.WDDMVersion` (`0x2600`).
- `FlipCaps` (`DXGK_DRIVERCAPS +0x3C`): `[VM]` build #153 with `FlipCaps = 0` made dxgkrnl fail the adapter start
  (`CM_PROB_FAILED_POST_START`, no bugcheck). Build #154 with `FlipCaps = 0x2` and `WddmDeviceCaps = 0x2600` started
  normally (`OK / CM_PROB_NONE`). **Conclusion: a full WDDM adapter must advertise a flip capability; `FlipCaps` stays
  `0x2` until a real DIRQL flip + null-DMA present exists.** `PresentationCaps` (`+0x34`) stays 0. Offsets confirmed
  against the measured `DXGK_DRIVERCAPS` layout above.

## 9. `d3d10warp` CreateDevice / allocation / present against a hardware KMD (`[A]`, `cdb` on `C:\dwm.dmp`, WARP 10.0.26100.9278)

Scope: static disassembly of the loaded `d3d10warp.dll` in the `dwm` crash dump (Microsoft symbols), call graph only.
Nothing here was executed against our KMD. Callback-table offsets use the measured `D3DDDI_DEVICECALLBACKS` slots from
section 6 (slot `i` at `8*i`) and `DXGI_DDI_BASE_CALLBACKS` (`PresentCb` 0x00, `SubmitPresentToHwQueueCb` 0x20).

**Device creation.** `UMAdapter::CreateDevice` takes the adapter critical section and calls `UMDevice::UMDevice` /
`UMDevice::Create` (about 1600 instructions). `UMDevice::Create` compares the runtime `Interface` against the D3D11
DDI interface versions (`0x000B000F`, `0x000B0020`, `0x000B0022` seen) and, through the runtime device-callback table,
calls these `D3DDDI_DEVICECALLBACKS` slots:

| Slot offset | Callback | Handled by |
|---|---|---|
| 0x70 | `pfnCreateContextCb` | dxgkrnl -> our `DxgkDdiCreateContext` |
| 0x118 | `pfnCreatePagingQueueCb` (`UMDevice::CreatePagingQueue`) | dxgkrnl (GpuMmu) |
| 0x140 / 0x148 | `pfnReserveGpuVirtualAddressCb` / `pfnMapGpuVirtualAddressCb` | dxgkrnl (GpuMmu) |
| 0x160 | `pfnCreateContextVirtualCb` | dxgkrnl -> our `DxgkDdiCreateContext` |
| 0x1C8 | `pfnCreateHwQueueCb` (hardware-scheduling path only) | dxgkrnl -> our HwQueue DDIs |

and `UMDevice::MSCB_Escape` (twice, with request sizes around `0x38` bytes) which sends a `D3DDDICB_ESCAPE`
(`pfnEscapeCb`, slot 0x48) to the KMD. **`[A]` WARP therefore issues Microsoft-private escapes to the miniport during
`CreateDevice`.** Their payload format was not decoded (it is the Basic Render Driver escape contract). Our
`DxgkDdiEscape` must accept an unknown escape and return a clean NTSTATUS (never fault or hang); whether WARP requires
`STATUS_SUCCESS` or tolerates failure is **unverified**.

**Resource memory.** `UMDevice::AllocateKmMemory` calls `pfnAllocateCb` (slot 0x00, through the device-callback
pointer stored at `UMDevice+0xA70`), then `pfnLockCb` (0x38) or, when the adapter's WDDM version is `>= 0x2000`
(`cmp [adapter+0x84], 0x2000`), **`pfnLock2Cb` (0x128)** to CPU-map the allocation, and later unlocks/frees it
(`FreeKmMemory`). `[A]` Consequence: WARP draws on the CPU into allocations created with `DxgkDdiCreateAllocation`
and mapped by dxgkrnl's lock path. Allocation private data format used by WARP is NOT decoded. During present it
also reads a 0x130-byte block whose first dword is the ASCII tag `PRAK` (`0x4B415250`) after
`ResourceShape::GetKMAllocationHandle` and a runtime callback (likely `pfnGetResourcePresentPrivateDriverDataCb`,
slot 0x188) - meaning WARP-private data is attached to presentable allocations and must round-trip through our KMD
allocation/present private-data handling unchanged.

**Present.** `UMDevice::Present1Impl` -> `UMContext::Present1`; blt-style presents run in
`UMContext::PresentRedirectedBlt` (`FlushAllRenderingTasks`, resource barriers, `PageInResources`, a GPU-signal
task, and event signalling). It calls the DXGI base callbacks table (stored at `UMDevice+0xA80`): `[+0x00]`
`pfnPresentCb` or `[+0x20]` `pfnSubmitPresentToHwQueueCb`; both reach our `DxgkDdiPresent` /
`DxgkDdiPresentToHwQueue` with a DMA buffer built by dxgkrnl from the WARP-supplied private data. A separate
display-UMD flavour exists (`OpenDisplayAdapter1`, `UMAdapter::CreateDeviceDisplay`,
`InvokeDXGIMPOPresentCbAsDisplayUMD`) that is the KMDOD/display-only path and is irrelevant to Full-WDDM.

### Answer for Cycle 6 (`nvdriver_umd64.dll --features warp-delegate`)

`[A]` The open path is lenient (section 7) and WARP drives a hardware adapter only through standard runtime
callbacks, so a delegating shim is *plausible*, but a live test needs these KMD behaviours checked first:

1. `DxgkDdiEscape` must return a defined status for WARP's `MSCB_Escape` requests during `CreateDevice` (currently the
   miniport escape handler is tuned to NVIDIA `KMD_*` escapes; behaviour for unknown headers must be confirmed).
2. `DxgkDdiCreateAllocation`: WARP supplies its own allocation private data (including the `PRAK` present block);
   the KMD must accept and store it, report a CPU-visible system-memory placement, and not require NVIDIA UMD
   private-data headers (`NVDA`/`NV**`).
3. `DxgkDdiCreateContext` / `CreateDevice` must accept WARP's context and node ordinal (WARP is a software renderer and
   submits only trivially; it is expected to use the 3D engine ordinal 0 but this was not decoded).
4. `DxgkDdiPresent` must actually copy (CPU) the WARP-rendered source allocation to the primary: this is the scanout
   work in `docs/DISPLAY_SCANOUT_CONTRACT.md`. Until that exists DWM would stop crashing (if `D3D11CreateDevice`
   succeeds) but the screen would stay unchanged.

`[VM]` Not yet run: whether `D3D11CreateDevice` on our adapter returns `S_OK` with the shim, and how
`CreateDevice`'s `MSCB_Escape` is answered by our KMD. These two results decide whether the shim is viable.

## 10. DCH DriverStore UMD Registration Contract

- **[documented]** Microsoft defines DirID `13` as the driver package directory in the Driver Store. `DefaultDestDir = 13` therefore stages copied package files in that directory; the canonical full reference to the UMD is `%13%\nvdriver_umd64.dll`. See [Using Dirids](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/using-dirids) and [Run From Driver Store](https://learn.microsoft.com/en-us/windows-hardware/drivers/develop/run-from-driver-store).
- **[documented]** The display software registry distinguishes a primary UMD path from the installed display-driver list: `UserModeDriverName` identifies the user-mode DLL path (the Microsoft example uses `%13%\<name>.dll`), while `InstalledDisplayDrivers` is a `REG_MULTI_SZ` list of module names without the `.dll` suffix. See [Adding Software Registry Settings](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/adding-software-registry-settings) and [Adding User-Mode Display Driver Names to the Registry](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/adding-user-mode-display-driver-names-to-the-registry).
- **[verified from repo]** [`packaging/inf/nvdriver_wddm.inf`](../packaging/inf/nvdriver_wddm.inf) sets `DefaultDestDir = 13`, but its current KMD copy section contains only `nvdriver_wddm.sys`; it does not yet stage `nvdriver_umd64.dll`. The current registry placeholders still name NVIDIA UMD modules.
- **[verified from repo]** [`tools/stage_umd_inf.py`](../tools/stage_umd_inf.py) is the staging transformation that adds the UMD to source/copy sections and rewrites the display registry values. Its generated `UserModeDriverName` is presently the bare filename `nvdriver_umd64.dll`, while `InstalledDisplayDrivers` uses the bare module stem. The former differs from the documented DriverStore-qualified path form above; the staging output must be aligned to `%13%\nvdriver_umd64.dll` before relying on DCH registration. This document records the discrepancy; the owned staging tool and INF were not changed here.
- **[unverified]** Windows installation and DWM loading of a staged `nvdriver_umd64.dll` have not been verified by this documentation change.

### Registration invariants

1. The INF must list the UMD in `SourceDisksFiles` and copy it to DirID 13 without renaming it; the runtime path must resolve inside the package Driver Store directory.
2. `UserModeDriverName` must resolve to the DLL path, including `%13%\` for this DCH package. `InstalledDisplayDrivers` contains module stems (for example `nvdriver_umd64`) without `.dll`; it is not a substitute for the path value.
3. Keep the registry value types and architecture-specific multi-string slots consistent with the WDK INF contract and the staging transformation. Do not interpret a bare filename as proof that the loader will search the package directory.

## 11. Measured create/present layouts (`[VM]` probe on `vm-debugger`, ticket P1-26)

`[VM]` `tools/umd_probe/create_resource_probe.c` was compiled and run on `vm-debugger` with clang-cl, WDK 10.0.26100.0, x64, header-default DDI minor versions (`D3D11DDI_MINOR_HEADER_VERSION` 25, `D3D10DDI_MINOR_HEADER_VERSION` 2). No GPU was involved. Raw stdout is `tools/umd_probe/create_resource_probe.measured.txt` (134 `STRUCT`/`FIELD` lines, build exit 0). The probe includes `winternl.h` immediately after `windows.h`; without it `d3dumddi.h` fails with `unknown type name 'NTSTATUS'`.

`[V]` `umd/nvdriver-umd` layout tests lock `D3D11DDIARG_CREATERESOURCE` (0x50), `DXGI_SAMPLE_DESC` (8), and `D3DDDI_DEVICECALLBACKS.pfnCreateContextCb` at 0x70. Section 6 previously listed that callback at 0x78. This probe measures 0x70, which matches section 9.

| Type | sizeof | Offsets |
|---|---|---|
| `D3D11DDIARG_CREATERESOURCE` | 0x50 | pMipInfoList 0x00, pInitialDataUP 0x08, ResourceDimension 0x10, Usage 0x14, BindFlags 0x18, MapFlags 0x1C, MiscFlags 0x20, Format 0x24, SampleDesc 0x28, MipLevels 0x30, ArraySize 0x34, pPrimaryDesc 0x38, ByteStride 0x40, DecoderBufferType 0x44, TextureLayout 0x48 |
| `DXGI_SAMPLE_DESC` | 0x8 | Count 0x00, Quality 0x04 |
| `D3D10DDIARG_BUFFER_SHADERRESOURCEVIEW` | 0x8 | FirstElement/ElementOffset 0x00, NumElements/ElementWidth 0x04 |
| `D3D11DDIARG_CREATESHADERRESOURCEVIEW` | 0x20 | hDrvResource 0x00, Format 0x08, ResourceDimension 0x0C, union (Buffer/Tex1D/Tex2D/Tex3D/TexCube/BufferEx) 0x10 |
| `D3D10DDIARG_CREATERENDERTARGETVIEW` | 0x20 | hDrvResource 0x00, Format 0x08, ResourceDimension 0x0C, union 0x10 |
| `D3D11DDIARG_CREATEDEPTHSTENCILVIEW` | 0x20 | hDrvResource 0x00, Format 0x08, ResourceDimension 0x0C, Flags 0x10, Tex union 0x14 |
| `D3D11DDIARG_CREATEUNORDEREDACCESSVIEW` | 0x20 | hDrvResource 0x00, Format 0x08, ResourceDimension 0x0C, union 0x10 |
| `DXGI_DDI_ARG_PRESENT` | 0x38 | hDevice 0x00, hSurfaceToPresent 0x08, SrcSubResourceIndex 0x10, hDstResource 0x18, DstSubResourceIndex 0x20, pDXGIContext 0x28, Flags 0x30, FlipInterval 0x34 |
| `DXGI_DDI_ARG_BLT` | 0x40 | hDevice 0x00, hDstResource 0x08, DstSubresource 0x10, DstLeft 0x14, DstTop 0x18, DstRight 0x1C, DstBottom 0x20, hSrcResource 0x28, SrcSubresource 0x30, Flags 0x34, Rotate 0x38 |
| `DXGI_DDI_ARG_PRESENT1` | 0x50 | hDevice 0x00, phSurfacesToPresent 0x08, SurfacesToPresent 0x10, hDstResource 0x18, DstSubResourceIndex 0x20, pDXGIContext 0x28, Flags 0x30, FlipInterval 0x34, Reserved 0x38, pDirtyRects 0x40, DirtyRects 0x48, BackBufferMultiplicity 0x4C |
| `D3D10DDI_MAPPED_SUBRESOURCE` | 0x10 | pData 0x00, RowPitch 0x08, DepthPitch 0x0C |
| `D3DDDI_ALLOCATIONINFO` | 0x28 | hAllocation 0x00, pSystemMem 0x08, pPrivateDriverData 0x10, PrivateDriverDataSize 0x18, VidPnSourceId 0x1C, Flags 0x20 |
| `D3DDDICB_ALLOCATE` | 0x28 | pPrivateDriverData 0x00, PrivateDriverDataSize 0x08, hResource 0x10, hKMResource 0x18, NumAllocations 0x1C, pAllocationInfo/pAllocationInfo2 0x20 |
| `D3D10DDIARG_CREATEDEVICE` | 0x58 | matches section 6, including pDeviceFuncs/p11DeviceFuncs 0x18 and pUMCallbacks 0x40 |
| `D3DDDI_DEVICECALLBACKS` | 0x208 | pfnAllocateCb 0x00, pfnDeallocateCb 0x08, pfnPresentCb 0x28, pfnRenderCb 0x30, pfnLockCb 0x38, pfnUnlockCb 0x40, pfnEscapeCb 0x48, pfnCreateContextCb 0x70 |
| `DXGI_DDI_BASE_CALLBACKS` | 0x28 | pfnPresentCb 0x00, pfnSubmitPresentToHwQueueCb 0x20 |

`D3D10DDI_MIPINFO` was not in this probe. `CreateResource` therefore validates only fields inside `D3D11DDIARG_CREATERESOURCE` and does not dereference `pMipInfoList`. A null mip-info pointer is `E_INVALIDARG`. A header that passes validation still returns `E_NOTIMPL` (no resource is created). `D3D10DDIRESOURCE_TYPE` and `D3D10_DDI_BIND_PRESENT = 0x80` are the published enum values and were not printed by the probe (**UNVERIFIED** numerics).
