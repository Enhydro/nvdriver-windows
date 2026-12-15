# UMD state tracker (P1-27)

`[V]` Host-only. `umd/nvdriver-umd/src/state.rs` validates state-object descriptors and tracks bound pipeline slots. It does not draw, present, or touch a GPU. The DDI `Create*` / `Set*` entry points still return `E_NOTIMPL` or 0: their argument structs are not measured yet (`tools/umd_probe/state_objects_probe.c` is waiting for a vm-debugger run).

Enum numbers below are the published API values. They were not printed by a WDK probe, so the numeric mapping is **UNVERIFIED** against `d3d10umddi.h`.

## Private memory

`CalcPrivate*State` / element-layout / query sizes are 16 bytes (`logic.rs`). That blob holds only an id, a kind, and a FNV-1a hash of the canonical descriptor. The full descriptor stays in an in-driver table of 32 slots. Two equal descriptors hash equal and get different ids. A full table returns `E_OUTOFMEMORY`. Destroy of an unknown or already-freed id returns `E_INVALIDARG`.

## Validation

| Object | HRESULT | Rule | Source |
|---|---|---|---|
| Blend | `E_INVALIDARG` | Blend factor outside 1..=19, blend op outside 1..=5, write mask outside 0xF. Independent blend checks all 8 RTs; otherwise only RT 0. | [CreateBlendState](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-id3d11device-createblendstate) |
| Depth-stencil | `E_INVALIDARG` | Depth write mask not 0 or 1. Comparison not 1..=8. Stencil op not 1..=8. | [CreateDepthStencilState](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-id3d11device-createdepthstencilstate) |
| Rasterizer | `E_INVALIDARG` | Fill not wireframe/solid (2..=3). Cull not 1..=3. Non-finite bias floats. | [CreateRasterizerState](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-id3d11device-createrasterizerstate) |
| Sampler | `E_INVALIDARG` | Address mode not 1..=5. Anisotropic filter with MaxAnisotropy outside 1..=16. MinLOD > MaxLOD. Non-finite LOD bias. | [CreateSamplerState](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-id3d11device-createsamplerstate) |
| Element layout | `E_INVALIDARG` | More than 32 elements, input slot >= 32, empty semantic, per-vertex step rate not 0, slot class not 0 or 1. `0xFFFF_FFFF` is an allowed aligned offset. Zero elements is allowed. | [CreateInputLayout](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-id3d11device-createinputlayout) |
| Query | `E_INVALIDARG` | Query type above 13, or misc flags other than 0 or `0x1`. | [CreateQuery](https://learn.microsoft.com/en-us/windows/win32/api/d3d11/nf-d3d11-id3d11device-createquery) |

## Bound-slot limits (feature level 11_0)

From [Resource Limits](https://learn.microsoft.com/en-us/windows/win32/direct3d11/overviews-direct3d-11-resources-limits). A start+count that passes the last legal slot returns `E_INVALIDARG`. The last legal slot itself succeeds.

| Binding | Count | Boundary that succeeds | Boundary that fails |
|---|---|---|---|
| Constant buffers, each of VS/HS/DS/GS/PS/CS | 14 | start 13, count 1 | start 13, count 2 |
| Shader resource views, each stage | 128 | start 127, count 1 | start 0, count 129 |
| Samplers, each stage | 16 | start 15, count 1 | start 15, count 2 |
| Render targets | 8 | 8 slots | 9 slots |
| Viewports and scissors | 16 | 16 | 17 |
| Vertex buffer slots | 32 | start 31, count 1 | start 31, count 2 |

Viewports must be finite, width and height >= 0, `x + width` and `y + height` <= 32767, and depth in 0..=1 with min <= max. That bound is `D3D11_VIEWPORT_BOUNDS_MAX`. A vertex-buffer stride must be 1..=2048. An index buffer format must be `R16_UINT` (57) or `R32_UINT` (42). Topology values outside the published list return `E_INVALIDARG`.

`CalcPrivate*Size` for these objects is wired and returns 16 bytes. `Destroy*` reads that 16-byte private blob (id, kind, hash), the same handle-in-private-memory pattern as the measured `CreateResource` path. `CreateBlendState`, `CreateDepthStencilState`, `CreateRasterizerState`, `CreateSampler`, `CreateElementLayout`, and `CreateQuery` stay unimplemented (`E_NOTIMPL` in the host model) but now report through `pfnSetErrorCb` like every creation slot below. Their argument layouts are **UNVERIFIED**: `tools/umd_probe/state_objects_probe.c` has not been run, and `create_resource_probe.measured.txt` does not include them.

## Error reporting: `pfnSetErrorCb` for VOID slots

`[V]` Host tests record the callback; nothing was run against a runtime. Most D3D10/D3D11 DDI entry points return `VOID`; per the public `PFND3D10DDI_SETERROR_CB` and Handling Errors pages, the only error channel is the runtime callback at slot 0 of the core-layer callback table (`pUMCallbacks`, supplied at `CreateDevice` with `hRTCoreLayer` as the handle argument), and not calling it is indistinguishable from `S_OK`. The UMD stores the table pointer per device (never the function value — the runtime may change the pointers) and re-reads slot 0 on every report, calling it after dropping the device-registry lock. The HRESULT return values below are the host-side model only; the real prototypes have no return channel.

| Entry points | Error path |
|---|---|
| `CreateResource` (slot 58) | `SetErrorCb(DXGI_ERROR_UNSUPPORTED)` when the header validates (documented for this function), else `SetErrorCb(validation status)`; host return `E_NOTIMPL`/validation status |
| Creation/open: `OpenResource`, `CreateShaderResourceView`, `CreateRenderTargetView`, `CreateDepthStencilView`, `CreateElementLayout`, `CreateBlendState`, `CreateDepthStencilState`, `CreateRasterizerState`, `CreateVertexShader`, `CreateGeometryShader`, `CreatePixelShader`, `CreateGeometryShaderWithStreamOutput`, `CreateSampler`, `CreateQuery`, `CreateHullShader`, `CreateDomainShader`, `CreateDeferredContext`, `CreateCommandList`, `CreateComputeShader`, `CreateUnorderedAccessView` (20 slots) | `SetErrorCb(E_OUTOFMEMORY)` — the documented code for a creation the driver cannot perform; host return `E_NOTIMPL` |
| Map: `ResourceMap`, `DynamicIABufferMapNoOverwrite`, `DynamicConstantBufferMapDiscard`, `DynamicIABufferMapDiscard`, `DynamicResourceMapDiscard`, `StagingResourceMap` (6 slots) | `SetErrorCb(E_NOTIMPL)`; host return `E_NOTIMPL`. **UNVERIFIED** acceptance: the public `ResourceMap` page names only `D3DDDIERR_DEVICEREMOVED`/`DXGI_DDI_ERR_WASSTILLDRAWING`, so the runtime may treat this as critical — still preferable to fake success with an unwritten `D3D10DDI_MAPPED_SUBRESOURCE` |
| Copy/clear: `DefaultConstantBufferUpdateSubresourceUP`, `ResourceCopyRegion`, `ResourceUpdateSubresourceUP`, `GenMips`, `ResourceCopy`, `ResourceResolveSubresource`, `ResourceConvert`, `ResourceConvertRegion`, `ClearRenderTargetView`, `ClearDepthStencilView`, `ClearUnorderedAccessViewUint`, `ClearUnorderedAccessViewFloat`, `CopyStructureCount` (13 slots) | `SetErrorCb(E_NOTIMPL)`; host return `E_NOTIMPL` (same UNVERIFIED-acceptance caveat as map) |
| Draw/dispatch: `DrawIndexedInstanced`, `DrawInstanced`, `DrawAuto`, `DrawIndexedInstancedIndirect`, `DrawInstancedIndirect`, `Dispatch`, `DispatchIndirect` (7 slots) | `SetErrorCb(E_NOTIMPL)`; host return `E_NOTIMPL` (same caveat) |
| `RecycleCreateCommandList` / `RecycleCreateDeferredContext` (slots 147/148) | Real `HRESULT` return `E_OUTOFMEMORY` (previous lane); no `SetErrorCb` |
| DXGI `Present` / `Present1` / `Blt` / `Blt1` | Real `HRESULT` return `E_NOTIMPL` (previous lane) |

Silently no-op, deliberately (truthful: there is nothing to do): all `Destroy*`, all `*Unmap` (no map ever succeeds), both read-after-write hazard hints (no GPU work is ever outstanding), `Flush` (queue always empty), `RelocateDeviceFuncs` (no stored table pointer to relocate), `AbandonCommandList`/`RecycleCommandList`/`RecycleDestroyCommandList` (no command lists exist), and `ResourceIsStagingBusy` returning `FALSE` (wired).

Still silent — remaining fake successes, next lane (state setters, out of this lane's creation/map/copy/draw scope): `SetShader` for every stage plus the six `SetShaderWithIfaces`, `SetBlendState`, `SetDepthStencilState`, `SetRasterizerState`, `IaSetInputLayout`, `Gs/Hs/Ds/CsSetShaderResources`, `Gs/Hs/Ds/CsSetSamplers`, `SoSetTargets`, `SetPredication`, `SetTextFilterSize`, `SetResourceMinLOD`, `CsSetUnorderedAccessViews`. The wired record-only setters and `Draw`/`DrawIndexed` also report nothing: they record to the host stream and are never submitted (see the submission gap in [UMD_HANG_AUDIT.md](UMD_HANG_AUDIT.md)).

`SetViewports`, `SetScissorRects`, `SetRenderTargets`, `IaSetTopology`, `IaSetIndexBuffer`, `IaSetVertexBuffers`, and the per-stage `SetConstantBuffers` / `SetShaderResources` / `SetSamplers` entry points that are wired update the tracker and append a record to the command stream in [UMD_CMDSTREAM.md](UMD_CMDSTREAM.md). HS/DS/GS/CS resource and sampler setters that are not listed there stay stubs. Draw records a command and returns `S_OK` when the stream accepts it. That is **NOT-GPU-VERIFIED**. No command is submitted. The measured `DXGI_DDI_ARG_PRESENT` path returns `E_NOTIMPL` (honest-failure slice): no `PresentCb` is stored and nothing is submitted, so `S_OK` would fake a displayed frame. `Present1` stays `E_NOTIMPL`.
