# UMD slot audit (P1-25)

Evidence: `[A]` read of `umd/nvdriver-umd` at `1096ffc` (`device.rs`, `dxgi.rs`, `adapter.rs`, `warp_delegate.rs`) against the measured 150-slot table in `docs/UMD_D3D11_CONTRACT.md` section 6. The tables below are that baseline. The section "Logic slice" is the delta in this worktree, covered by `[V]` tests in `umd/nvdriver-umd`. Nothing here is a `[VM]` or `[H]` claim. No `d3d11.dll` trace was taken, so which calls are mandatory for `D3D11CreateDevice` to return `S_OK` is marked **UNVERIFIED** where it is not fixed by the public DDI.

Baseline build (`warp-delegate` off). With `--features warp-delegate` on Windows, `OpenAdapter10_2` does not fill these tables: it loads `d3d10warp.dll` from System32 and calls that DLL's `OpenAdapter10_2`. There is no per-slot forward. Rendering that needs a real device stays on that path.

## Behavior labels

| Label | Meaning in this tree |
|---|---|
| `partial` | Reads the arguments and writes a real answer for a subset of inputs. |
| `E_NOTIMPL` | `ddi_unsupported` or `dxgi_stub`. Return value is `0x80004001`. |
| `no-op` | The function runs and drops the handle. It allocates nothing and frees nothing. |
| `returns 0` | `ddi_stub`. A `SIZE_T` result of 0 asks the runtime for a zero-byte private allocation. An `HRESULT` result of 0 is `S_OK` with no work. A `void` entry ignores the integer return and does not write its output struct. |

Every slot is non-null. A null slot is not one of the behaviors below.

## Priority for FL 11_0 device creation and a windowed swapchain Present

Priority is `[A]` from the call chain in `docs/UMD_D3D11_CONTRACT.md` section 3 (OpenAdapter, GetCaps, CalcPrivateDeviceSize, CreateDevice, CreateResource, DXGI Present) plus the public requirement that feature level 11_0 report format and sample support. Which of the optional `GetCaps` types fail device creation is **UNVERIFIED**.

| Priority | Runtime need |
|---|---|
| P0 | Answer a query `D3D11CreateDevice` makes while bringing up an 11_0 device, or tear that device down. The other 144 slots must still be non-null; they are not in this set. |
| P1 | Create the swapchain back buffer and a render-target view, then reach DXGI `Present` / `Present1`. |
| P2 | Clear or draw once into that buffer. Still not a renderer. Left on WARP in this slice. |
| P3 | Not on the FL 11_0 create plus windowed Present path (tessellation, compute, deferred contexts, queries, indirect draws). |

## Counts (`D3D11DDI_DEVICEFUNCS`, 150 slots)

| Behavior | Count |
|---|---|
| `returns 0` | 124 |
| `E_NOTIMPL` | 23 |
| `partial` | 2 |
| `no-op` | 1 |

| Priority | Count |
|---|---|
| P0 | 6 |
| P1 | 8 |
| P2 | 53 |
| P3 | 83 |

`CheckFormatSupport` (slot 95) accepts only `DXGI_FORMAT_R8G8B8A8_UNORM` (28) and `DXGI_FORMAT_B8G8R8A8_UNORM` (87). The mask it writes is `TEXTURE2D | SHADER_SAMPLE | RENDER_TARGET | BLENDABLE` using the API `D3D10_FORMAT_SUPPORT` positions (`0x20`, `0x200`, `0x4000`, `0x8000`). Any other format, including sRGB and `R10G10B10A2_UNORM`, returns `DXGI_ERROR_UNSUPPORTED` (`0x887A0004`). A null output pointer returns `E_FAIL`.

`CheckMultisampleQualityLevels` (slot 96) returns one quality level only for those two formats at sample count 1. Every other pair writes 0 and returns `DXGI_ERROR_UNSUPPORTED`. The published WDDM 1.3 DDI is `void` and reports an unsupported sample count as 0 rather than a failure `HRESULT` ([PFND3DWDDM1_3DDI_CHECKMULTISAMPLEQUALITYLEVELS](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3d10umddi/nc-d3d10umddi-pfnd3dwddm1_3ddi_checkmultisamplequalitylevels)). This wrapper's `HRESULT` return is **UNVERIFIED** against that `void` contract.

`CheckCounterInfo` (slot 97) is `returns 0`: it does not write `D3D10DDI_COUNTER_INFO`. `CheckCounter` (slot 98) is `E_NOTIMPL`. The DDI allows `DXGI_DDI_ERR_UNSUPPORTED` from `CheckCounter` ([Handling Errors](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/handling-errors)); `E_NOTIMPL` is not that code.

Every `CalcPrivate*` device slot returns 0, including resource, view, shader, and state sizes. `pfnCalcPrivateDeviceSize` on the adapter table also returns 0.

## Device slots

| Index | Offset | Name | Behavior | Priority |
|---|---|---|---|---|

| 0 | `0x000` | `DefaultConstantBufferUpdateSubresourceUP` | returns 0 | P2 |
| 1 | `0x008` | `VsSetConstantBuffers` | returns 0 | P2 |
| 2 | `0x010` | `PsSetShaderResources` | returns 0 | P2 |
| 3 | `0x018` | `PsSetShader` | returns 0 | P2 |
| 4 | `0x020` | `PsSetSamplers` | returns 0 | P2 |
| 5 | `0x028` | `VsSetShader` | returns 0 | P2 |
| 6 | `0x030` | `DrawIndexed` | returns 0 | P2 |
| 7 | `0x038` | `Draw` | returns 0 | P2 |
| 8 | `0x040` | `DynamicIABufferMapNoOverwrite` | returns 0 | P3 |
| 9 | `0x048` | `DynamicIABufferUnmap` | returns 0 | P2 |
| 10 | `0x050` | `DynamicConstantBufferMapDiscard` | returns 0 | P2 |
| 11 | `0x058` | `DynamicIABufferMapDiscard` | returns 0 | P2 |
| 12 | `0x060` | `DynamicConstantBufferUnmap` | returns 0 | P2 |
| 13 | `0x068` | `PsSetConstantBuffers` | returns 0 | P2 |
| 14 | `0x070` | `IaSetInputLayout` | returns 0 | P2 |
| 15 | `0x078` | `IaSetVertexBuffers` | returns 0 | P2 |
| 16 | `0x080` | `IaSetIndexBuffer` | returns 0 | P2 |
| 17 | `0x088` | `DrawIndexedInstanced` | returns 0 | P3 |
| 18 | `0x090` | `DrawInstanced` | returns 0 | P3 |
| 19 | `0x098` | `DynamicResourceMapDiscard` | returns 0 | P3 |
| 20 | `0x0a0` | `DynamicResourceUnmap` | returns 0 | P3 |
| 21 | `0x0a8` | `GsSetConstantBuffers` | returns 0 | P3 |
| 22 | `0x0b0` | `GsSetShader` | returns 0 | P3 |
| 23 | `0x0b8` | `IaSetTopology` | returns 0 | P2 |
| 24 | `0x0c0` | `StagingResourceMap` | returns 0 | P3 |
| 25 | `0x0c8` | `StagingResourceUnmap` | returns 0 | P3 |
| 26 | `0x0d0` | `VsSetShaderResources` | returns 0 | P2 |
| 27 | `0x0d8` | `VsSetSamplers` | returns 0 | P2 |
| 28 | `0x0e0` | `GsSetShaderResources` | returns 0 | P3 |
| 29 | `0x0e8` | `GsSetSamplers` | returns 0 | P3 |
| 30 | `0x0f0` | `SetRenderTargets` | returns 0 | P2 |
| 31 | `0x0f8` | `ShaderResourceViewReadAfterWriteHazard` | returns 0 | P3 |
| 32 | `0x100` | `ResourceReadAfterWriteHazard` | returns 0 | P3 |
| 33 | `0x108` | `SetBlendState` | returns 0 | P2 |
| 34 | `0x110` | `SetDepthStencilState` | returns 0 | P2 |
| 35 | `0x118` | `SetRasterizerState` | returns 0 | P2 |
| 36 | `0x120` | `QueryEnd` | partial | P3 |
| 37 | `0x128` | `QueryBegin` | partial | P3 |
| 38 | `0x130` | `ResourceCopyRegion` | returns 0 | P3 |
| 39 | `0x138` | `ResourceUpdateSubresourceUP` | returns 0 | P2 |
| 40 | `0x140` | `SoSetTargets` | returns 0 | P3 |
| 41 | `0x148` | `DrawAuto` | returns 0 | P3 |
| 42 | `0x150` | `SetViewports` | returns 0 | P2 |
| 43 | `0x158` | `SetScissorRects` | returns 0 | P2 |
| 44 | `0x160` | `ClearRenderTargetView` | returns 0 | P2 |
| 45 | `0x168` | `ClearDepthStencilView` | returns 0 | P2 |
| 46 | `0x170` | `SetPredication` | returns 0 | P3 |
| 47 | `0x178` | `QueryGetData` | partial | P3 |
| 48 | `0x180` | `Flush` | returns 0 | P2 |
| 49 | `0x188` | `GenMips` | returns 0 | P3 |
| 50 | `0x190` | `ResourceCopy` | returns 0 | P3 |
| 51 | `0x198` | `ResourceResolveSubresource` | returns 0 | P3 |
| 52 | `0x1a0` | `ResourceMap` | E_NOTIMPL | P2 |
| 53 | `0x1a8` | `ResourceUnmap` | returns 0 | P2 |
| 54 | `0x1b0` | `ResourceIsStagingBusy` | no-op | P3 |
| 55 | `0x1b8` | `RelocateDeviceFuncs` | returns 0 | P0 |
| 56 | `0x1c0` | `CalcPrivateResourceSize` | returns 0 | P1 |
| 57 | `0x1c8` | `CalcPrivateOpenedResourceSize` | returns 0 | P1 |
| 58 | `0x1d0` | `CreateResource` | E_NOTIMPL | P1 |
| 59 | `0x1d8` | `OpenResource` | E_NOTIMPL | P1 |
| 60 | `0x1e0` | `DestroyResource` | returns 0 | P1 |
| 61 | `0x1e8` | `CalcPrivateShaderResourceViewSize` | returns 0 | P2 |
| 62 | `0x1f0` | `CreateShaderResourceView` | E_NOTIMPL | P2 |
| 63 | `0x1f8` | `DestroyShaderResourceView` | returns 0 | P2 |
| 64 | `0x200` | `CalcPrivateRenderTargetViewSize` | returns 0 | P1 |
| 65 | `0x208` | `CreateRenderTargetView` | E_NOTIMPL | P1 |
| 66 | `0x210` | `DestroyRenderTargetView` | returns 0 | P1 |
| 67 | `0x218` | `CalcPrivateDepthStencilViewSize` | returns 0 | P3 |
| 68 | `0x220` | `CreateDepthStencilView` | E_NOTIMPL | P3 |
| 69 | `0x228` | `DestroyDepthStencilView` | returns 0 | P3 |
| 70 | `0x230` | `CalcPrivateElementLayoutSize` | returns 0 | P2 |
| 71 | `0x238` | `CreateElementLayout` | E_NOTIMPL | P2 |
| 72 | `0x240` | `DestroyElementLayout` | returns 0 | P2 |
| 73 | `0x248` | `CalcPrivateBlendStateSize` | returns 0 | P2 |
| 74 | `0x250` | `CreateBlendState` | E_NOTIMPL | P2 |
| 75 | `0x258` | `DestroyBlendState` | returns 0 | P2 |
| 76 | `0x260` | `CalcPrivateDepthStencilStateSize` | returns 0 | P2 |
| 77 | `0x268` | `CreateDepthStencilState` | E_NOTIMPL | P2 |
| 78 | `0x270` | `DestroyDepthStencilState` | returns 0 | P2 |
| 79 | `0x278` | `CalcPrivateRasterizerStateSize` | returns 0 | P2 |
| 80 | `0x280` | `CreateRasterizerState` | E_NOTIMPL | P2 |
| 81 | `0x288` | `DestroyRasterizerState` | returns 0 | P2 |
| 82 | `0x290` | `CalcPrivateShaderSize` | returns 0 | P2 |
| 83 | `0x298` | `CreateVertexShader` | E_NOTIMPL | P2 |
| 84 | `0x2a0` | `CreateGeometryShader` | E_NOTIMPL | P3 |
| 85 | `0x2a8` | `CreatePixelShader` | E_NOTIMPL | P2 |
| 86 | `0x2b0` | `CalcPrivateGeometryShaderWithStreamOutput` | returns 0 | P3 |
| 87 | `0x2b8` | `CreateGeometryShaderWithStreamOutput` | E_NOTIMPL | P3 |
| 88 | `0x2c0` | `DestroyShader` | returns 0 | P2 |
| 89 | `0x2c8` | `CalcPrivateSamplerSize` | returns 0 | P2 |
| 90 | `0x2d0` | `CreateSampler` | E_NOTIMPL | P2 |
| 91 | `0x2d8` | `DestroySampler` | returns 0 | P2 |
| 92 | `0x2e0` | `CalcPrivateQuerySize` | returns 0 | P3 |
| 93 | `0x2e8` | `CreateQuery` | E_NOTIMPL | P3 |
| 94 | `0x2f0` | `DestroyQuery` | returns 0 | P3 |
| 95 | `0x2f8` | `CheckFormatSupport` | partial | P0 |
| 96 | `0x300` | `CheckMultisampleQualityLevels` | partial | P0 |
| 97 | `0x308` | `CheckCounterInfo` | returns 0 | P0 |
| 98 | `0x310` | `CheckCounter` | E_NOTIMPL | P0 |
| 99 | `0x318` | `DestroyDevice` | no-op | P0 |
| 100 | `0x320` | `SetTextFilterSize` | returns 0 | P3 |
| 101 | `0x328` | `ResourceConvert` | returns 0 | P3 |
| 102 | `0x330` | `ResourceConvertRegion` | returns 0 | P3 |
| 103 | `0x338` | `DrawIndexedInstancedIndirect` | returns 0 | P3 |
| 104 | `0x340` | `DrawInstancedIndirect` | returns 0 | P3 |
| 105 | `0x348` | `CommandListExecute` | returns 0 | P3 |
| 106 | `0x350` | `HsSetShaderResources` | returns 0 | P3 |
| 107 | `0x358` | `HsSetShader` | returns 0 | P3 |
| 108 | `0x360` | `HsSetSamplers` | returns 0 | P3 |
| 109 | `0x368` | `HsSetConstantBuffers` | returns 0 | P3 |
| 110 | `0x370` | `DsSetShaderResources` | returns 0 | P3 |
| 111 | `0x378` | `DsSetShader` | returns 0 | P3 |
| 112 | `0x380` | `DsSetSamplers` | returns 0 | P3 |
| 113 | `0x388` | `DsSetConstantBuffers` | returns 0 | P3 |
| 114 | `0x390` | `CreateHullShader` | E_NOTIMPL | P3 |
| 115 | `0x398` | `CreateDomainShader` | E_NOTIMPL | P3 |
| 116 | `0x3a0` | `CheckDeferredContextHandleSizes` | returns 0 | P3 |
| 117 | `0x3a8` | `CalcDeferredContextHandleSize` | returns 0 | P3 |
| 118 | `0x3b0` | `CalcPrivateDeferredContextSize` | returns 0 | P3 |
| 119 | `0x3b8` | `CreateDeferredContext` | E_NOTIMPL | P3 |
| 120 | `0x3c0` | `AbandonCommandList` | returns 0 | P3 |
| 121 | `0x3c8` | `CalcPrivateCommandListSize` | returns 0 | P3 |
| 122 | `0x3d0` | `CreateCommandList` | E_NOTIMPL | P3 |
| 123 | `0x3d8` | `DestroyCommandList` | returns 0 | P3 |
| 124 | `0x3e0` | `CalcPrivateTessellationShaderSize` | returns 0 | P3 |
| 125 | `0x3e8` | `PsSetShaderWithIfaces` | returns 0 | P3 |
| 126 | `0x3f0` | `VsSetShaderWithIfaces` | returns 0 | P3 |
| 127 | `0x3f8` | `GsSetShaderWithIfaces` | returns 0 | P3 |
| 128 | `0x400` | `HsSetShaderWithIfaces` | returns 0 | P3 |
| 129 | `0x408` | `DsSetShaderWithIfaces` | returns 0 | P3 |
| 130 | `0x410` | `CsSetShaderWithIfaces` | returns 0 | P3 |
| 131 | `0x418` | `CreateComputeShader` | E_NOTIMPL | P3 |
| 132 | `0x420` | `CsSetShader` | returns 0 | P3 |
| 133 | `0x428` | `CsSetShaderResources` | returns 0 | P3 |
| 134 | `0x430` | `CsSetSamplers` | returns 0 | P3 |
| 135 | `0x438` | `CsSetConstantBuffers` | returns 0 | P3 |
| 136 | `0x440` | `CalcPrivateUnorderedAccessViewSize` | returns 0 | P3 |
| 137 | `0x448` | `CreateUnorderedAccessView` | E_NOTIMPL | P3 |
| 138 | `0x450` | `DestroyUnorderedAccessView` | returns 0 | P3 |
| 139 | `0x458` | `ClearUnorderedAccessViewUint` | returns 0 | P3 |
| 140 | `0x460` | `ClearUnorderedAccessViewFloat` | returns 0 | P3 |
| 141 | `0x468` | `CsSetUnorderedAccessViews` | returns 0 | P3 |
| 142 | `0x470` | `Dispatch` | returns 0 | P3 |
| 143 | `0x478` | `DispatchIndirect` | returns 0 | P3 |
| 144 | `0x480` | `SetResourceMinLOD` | returns 0 | P3 |
| 145 | `0x488` | `CopyStructureCount` | returns 0 | P3 |
| 146 | `0x490` | `RecycleCommandList` | returns 0 | P3 |
| 147 | `0x498` | `RecycleCreateCommandList` | returns 0 | P3 |
| 148 | `0x4a0` | `RecycleCreateDeferredContext` | returns 0 | P3 |
| 149 | `0x4a8` | `RecycleDestroyCommandList` | returns 0 | P3 |

## DXGI base functions

`CreateDevice` writes the 18-slot `DXGI1_3_DDI_BASE_FUNCTIONS` table (`dxgi.rs` `fill_dxgi13`). All 18 entries are `dxgi_stub` (`E_NOTIMPL`). The 7-slot `DXGI_DDI_BASE_FUNCTIONS` filler exists for the layout test only; `CreateDevice` does not install it.

| Index | Offset | Name | Behavior | Priority | Why |
|---|---|---|---|---|---|
| 0 | `0x00` | `Present` | E_NOTIMPL (honest failure) | P1 | Validates args/flip interval, then returns `E_NOTIMPL` like the other 17 slots: no `PresentCb` is stored and nothing is submitted, so the earlier record-only `S_OK` faked a displayed frame ([UMD_HANG_AUDIT.md](UMD_HANG_AUDIT.md) H4) and is withdrawn. `[A]` contract section 3. |
| 1 | `0x08` | `GetGammaCaps` | E_NOTIMPL | P3 | Fullscreen gamma. Not the windowed path. |
| 2 | `0x10` | `SetDisplayMode` | E_NOTIMPL | P3 | Fullscreen mode set. Windowed Present does not require it. **UNVERIFIED** for exclusive flip. |
| 3 | `0x18` | `SetResourcePriority` | E_NOTIMPL | P3 | Eviction hint. Not required to Present once. |
| 4 | `0x20` | `QueryResourceResidency` | E_NOTIMPL | P3 | Residency query. Not required to Present once. |
| 5 | `0x28` | `RotateResourceIdentities` | E_NOTIMPL | P1 | Swapchain buffer rotation. **UNVERIFIED** whether DXGI 1.3 Present1 still calls it. |
| 6 | `0x30` | `Blt` | E_NOTIMPL | P1 | Blit present model. |
| 7 | `0x38` | `ResolveSharedResource` | E_NOTIMPL | P3 | Shared-resource resolve. |
| 8 | `0x40` | `Blt1` | E_NOTIMPL | P1 | DXGI 1.2 blit present. |
| 9 | `0x48` | `OfferResources` | E_NOTIMPL | P3 | Memory offer. |
| 10 | `0x50` | `ReclaimResources` | E_NOTIMPL | P3 | Memory reclaim. |
| 11 | `0x58` | `GetMultiplaneOverlayCaps` | E_NOTIMPL | P3 | MPO. Not the windowed blit path. |
| 12 | `0x60` | `GetMultiplaneOverlayGroupCaps` | E_NOTIMPL | P3 | MPO. |
| 13 | `0x68` | `Reserved1` | E_NOTIMPL | P3 | Reserved slot. Must stay non-null. |
| 14 | `0x70` | `PresentMultiplaneOverlay` | E_NOTIMPL | P3 | MPO present. |
| 15 | `0x78` | `Reserved2` | E_NOTIMPL | P3 | Reserved slot. Must stay non-null. |
| 16 | `0x80` | `Present1` | E_NOTIMPL | P1 | DXGI 1.2+ present. This is the call a current runtime uses for a windowed swapchain. **UNVERIFIED** against a trace. |
| 17 | `0x88` | `CheckPresentDurationSupport` | E_NOTIMPL | P3 | Duration query. |

DXGI counts: `E_NOTIMPL` 17, real 1, forwarded to WARP 0.

## Adapter functions (`D3D10_2DDI_ADAPTERFUNCS`)

| Offset | Name | Behavior | Priority |
|---|---|---|---|
| `0x00` | `CalcPrivateDeviceSize` | returns 0 | P0 |
| `0x08` | `CreateDevice` | real: writes all 150 device slots and the 18 DXGI slots, stores no per-device state | P0 |
| `0x10` | `CloseAdapter` | no-op | P0 |
| `0x18` | `GetSupportedVersions` | real: reports D3D11_0, D3D10_1, D3D10_0 supported versions | P0 |
| `0x20` | `GetCaps` | partial: threading `0`, shader `0`, 3D pipeline `0b111` (feature levels 10_0, 10_1, 11_0). Every other type returns `DXGI_ERROR_UNSUPPORTED` | P0 |

`GetCaps` types past 130, including `D3D11_OPTIONS` (131), are **UNVERIFIED** as optional. A runtime that requires them will fail device creation on this table.

## Gap for the P1-25 goal

A FL 11_0 `D3D11CreateDevice` plus a windowed `Present` cannot succeed on the baseline table:

- Private-object sizes are 0, so the runtime has no driver storage for the device, the back buffer, or the render-target view.
- Format support covers two UNORM formats and omits sRGB, `R10G10B10A2`, float, depth, `R8`/`R8G8`, and BC1–BC7.
- Sample-count 4 and 8, required at feature level 11_0 for render-target formats ([CheckMultisampleQualityLevels](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-id3d11device-checkmultisamplequalitylevels)), are reported as unsupported.
- `CreateResource`, `CreateRenderTargetView`, `Present`, `Present1`, and `Blt`/`Blt1` return `E_NOTIMPL`.
- Those create and present entries stay unimplemented here on purpose. They need a renderer; that stays on WARP until a later slice.

## Logic slice

`[V]` `umd/nvdriver-umd` `cargo +1.100.1-x86_64-unknown-linux-gnu fmt --check`, `clippy --all-targets -- -D warnings`, and `test` (10 tests, including the layout proofs). `git diff --check` is clean. `tools/check_umd_module.py` checks a built PE and was not run; this slice does not build a Windows DLL and does not change that script.

Host-testable logic lives in `umd/nvdriver-umd/src/logic.rs`. The DDI wrappers only read or write pointers.

| What changed | Baseline | After this slice |
|---|---|---|
| Adapter `CalcPrivateDeviceSize` | returns 0 | 16 bytes, 16-byte aligned |
| 17 `CalcPrivate*` device slots (resource, opened resource, SRV, RTV, DSV, UAV, element layout, blend, depth-stencil, rasterizer, shader, tessellation shader, GS with stream-out, sampler, query, deferred context, command list) | returns 0 | 16 or 32 bytes, all multiples of 16. Stream-out shader private data is larger than a plain shader. |
| `CheckFormatSupport` | two UNORM formats, four API bits | The compositor formats below. Still partial. |
| `CheckMultisampleQualityLevels` | quality 1 only for those two formats at sample count 1, else `DXGI_ERROR_UNSUPPORTED` | Writes a count and returns `S_OK`. Sample count 1 → 1. Count 0, above 32, or above 1 → 0 (follow-up honest-caps slice: this UMD creates no multisampled resource, so the earlier 4x/8x → 1 required-row answers were an overclaim and are withdrawn). An unknown format number → `E_INVALIDARG`. |
| `CheckCounterInfo` | does not write the output | Writes zeros. Layout of that write is **UNVERIFIED** (not in the section 6 clang dump). |
| `CheckCounter` | `E_NOTIMPL` | `DXGI_ERROR_UNSUPPORTED` |
| `CreateResource`, views, Present, `Present1`, `Blt`, `Blt1` | `E_NOTIMPL` | unchanged |
| Query `Begin`/`End`/`GetData` (slots 36, 37, 47) | `returns 0` | `partial`: per-object completion latch in the device store. Pending data returns `S_FALSE` (poll again, never block); completed data is zeroed into the caller buffer, `S_OK`. Unknown/freed/tampered blobs and bad flags are `E_INVALIDARG`. |
| `ResourceIsStagingBusy` (slot 54) | `returns 0` | `no-op`: always BOOL FALSE. No GPU work is ever outstanding, so nothing can be in flight; a nonzero code would read as busy-forever to a waiter. |

Device-slot counts after the slice: `returns 0` 102, `E_NOTIMPL` 22, constant-size `CalcPrivate*` 17, `partial` 5, counter-info write 1, counter unsupported 1, `no-op` 2. (Follow-up honest-failure slice: `RecycleCreateCommandList` and `RecycleCreateDeferredContext` no longer count as `returns 0`; both now return `E_OUTOFMEMORY`, the only documented failure for those `HRESULT` slots, instead of fake `S_OK`.) (SetErrorCb slices: the 20 creation/open slots, `CreateResource`, 6 map, 13 copy/clear, and 7 draw/dispatch VOID slots likewise no longer silently succeed — they report via `pfnSetErrorCb`; see [UMD_STATE_TRACKER.md](UMD_STATE_TRACKER.md) for the per-slot table. Counts above predate those slices and are not re-derived here.)

`CheckFormatSupport` advertises only the formats named for a desktop compositor. Other feature-level 11_0 formats (for example `R32G32B32A32_FLOAT`, format 2) return `DXGI_ERROR_UNSUPPORTED`. That is this table's limit, not a claim that the feature level forbids them. Format numbers outside `1..=99` return `E_FAIL` ("does not exist" on the DDI page). Enumerators past `BC7_UNORM_SRGB` are **UNVERIFIED** and take that path today. A null output pointer returns `E_INVALIDARG`.

The mask uses API `D3D10_FORMAT_SUPPORT` bit positions. The DDI page uses a shorter set (`SHADER_SAMPLE = 0x1`, no texture or display bit). Every bit written is therefore flagged `ddi_encoding_unverified`. Only rows the feature-level 11_0 page marks required are set. Typed-UAV and video-processor bits are omitted because their `D3D11_FORMAT_SUPPORT` numbers were not taken from a fetched page.

| Format | Numbers | Required rows encoded |
|---|---|---|
| `R8G8B8A8_UNORM`, `B8G8R8A8_UNORM`, `R10G10B10A2_UNORM` | 28, 87, 24 | buffer, vertex buffer, 1D/2D/3D/cube, load, sample, gather, mip, mip autogen, render target, blend, CPU lock, multisample resolve/load/target, display, cast, back-buffer cast |
| `R8G8B8A8_UNORM_SRGB`, `B8G8R8A8_UNORM_SRGB` | 29, 91 | same, without buffer and vertex buffer |
| `R16G16B16A16_FLOAT` | 10 | same as the UNORM display row, without back-buffer cast |
| `R8_UNORM`, `R8G8_UNORM` | 61, 49 | sampled render target, no display and no back-buffer cast |
| `R32_FLOAT` | 41 | buffer, vertex buffer, stream output, all texture kinds, load, sample, sample comparison, gather, mip, mip autogen, render target, blend, CPU lock, multisample, cast. No display. |
| `D32_FLOAT`, `D24_UNORM_S8_UINT` | 40, 45 | 1D/2D/cube, mip, depth-stencil, CPU lock, multisample target, cast. No 3D, no sample, no render target, no display. |
| BC1–BC7 typed (`UNORM`, `UNORM_SRGB`, BC4/BC5 `SNORM`, BC6H `UF16`/`SF16`) | 71, 72, 74, 75, 77, 78, 80, 81, 83, 84, 95, 96, 98, 99 | 2D/3D/cube, load, sample, gather, mip, CPU lock, cast. No 1D, no render target, no multisample, no display. |

`validate_resource` is pure and not yet called from `CreateResource`. `D3D11DDIARG_CREATERESOURCE` is not in the section 6 dump, so the wrapper does not parse that struct.

- `E_INVALIDARG`: zero or over-limit dimensions, mip count past `floor(log2(max))+1` (0 means the full chain), sample count 0 or above 32, render-target and depth-stencil binds together, buffer-only binds on a texture, multisample with more than one mip, a constant buffer whose byte width is not a multiple of 16 or whose element count exceeds 4096, format number 0 except a constant-buffer-only buffer, format number above 99.
- `DXGI_ERROR_UNSUPPORTED`: the shape is legal and the format is in `1..=99`, but this table does not advertise that dimension, bind, or sample count. Block-compressed 1D, a BC render target, sampling `D32_FLOAT`, and sample count 2 are in the tests.

Failing a buffer above 128 MB uses the guaranteed resource-size term, not a measured hardware maximum. Rejecting a multisampled cube is **UNVERIFIED**. Returning `E_INVALIDARG` from the driver for a shape the runtime should already have rejected is **UNVERIFIED** as a DDI status: `CreateResource` remarks say the runtime validates parameters and that other driver errors are critical. The split matches the API categories.

Create and Present stay `E_NOTIMPL`. A real renderer remains the `warp-delegate` path.

