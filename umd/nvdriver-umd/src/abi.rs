#![allow(non_snake_case, non_camel_case_types)]
use core::ffi::c_void;
/// Opaque function pointer slot. Concrete WDK callback prototypes are deliberately not guessed here.
pub type DdiFn = *const core::ffi::c_void;
pub type HAdapter = *mut c_void;
pub type HDevice = *mut c_void;
pub type HRuntime = *mut c_void;
pub type HCoreLayer = *mut c_void;
/// `PFND3D10DDI_SETERROR_CB` (public `d3d10umddi.h` page): `VOID (hRTDevice, HRESULT)`.
/// The first parameter is the core-layer device handle supplied in `CreateDevice`
/// (`D3D10DdiArgCreateDevice::hRTCoreLayer`); the second is the error to report for
/// driver functions whose prototype returns `VOID`.
pub type PfnSetErrorCb = unsafe extern "system" fn(HCoreLayer, i32);

pub const D3D10_0_DDI_INTERFACE_VERSION: u32 = 0x000A0001;
pub const D3D10_1_DDI_INTERFACE_VERSION: u32 = 0x000A0002;
pub const D3D11_0_DDI_INTERFACE_VERSION: u32 = 0x000B000A;
pub const D3D10_0_DDI_BUILD_VERSION: u32 = 4;
pub const D3D10_1_DDI_BUILD_VERSION: u32 = 1;
// The scaffold depends only on the base D3D11.0 contract, so it declares no later build floor.
pub const D3D11_0_DDI_BUILD_VERSION: u32 = 0;
pub const D3D10_0_DDI_SUPPORTED: u64 =
    ((D3D10_0_DDI_INTERFACE_VERSION as u64) << 32) | ((D3D10_0_DDI_BUILD_VERSION as u64) << 16);
pub const D3D10_1_DDI_SUPPORTED: u64 =
    ((D3D10_1_DDI_INTERFACE_VERSION as u64) << 32) | ((D3D10_1_DDI_BUILD_VERSION as u64) << 16);
pub const D3D11_0_DDI_SUPPORTED: u64 =
    ((D3D11_0_DDI_INTERFACE_VERSION as u64) << 32) | ((D3D11_0_DDI_BUILD_VERSION as u64) << 16);
pub const D3D10_0_DDI: u32 = D3D10_0_DDI_INTERFACE_VERSION;
pub const D3D10_1_DDI: u32 = D3D10_1_DDI_INTERFACE_VERSION;
pub const D3D11_0_DDI: u32 = D3D11_0_DDI_INTERFACE_VERSION;
pub const D3D11DDICAPS_THREADING: u32 = 128;
pub type D3D10_2DDICAPS_TYPE = u32;
pub const D3D11DDICAPS_SHADER: u32 = 129;
pub const D3D11DDICAPS_3DPIPELINESUPPORT: u32 = 130;
pub const D3D11_1DDICAPS_D3D11_OPTIONS: u32 = 131;
pub const D3D11_1DDICAPS_ARCHITECTURE_INFO: u32 = 132;
pub const D3D11_1DDICAPS_SHADER_MIN_PRECISION_SUPPORT: u32 = 134;
pub const D3DWDDM1_3DDICAPS_D3D11_OPTIONS1: u32 = 136;
pub const D3D11_1DDICAPS_MARKER: u32 = 137;
pub const D3DWDDM2_0DDICAPS_D3D11_OPTIONS2: u32 = 143;
pub const D3DWDDM2_0DDICAPS_MEMORY_ARCHITECTURE: u32 = 145;
pub const D3DWDDM2_0DDICAPS_TEXTURE_LAYOUT: u32 = 149;
pub const D3DWDDM2_0DDICAPS_SWIZZLE_PATTERN: u32 = 150;
pub const D3D11_1DDICAPS_D3D11_OPTIONS3: u32 = 152;
pub const D3DWDDM2_0DDICAPS_GPUVA_CAPS: u32 = 153;
pub const D3DWDDM2_0DDICAPS_TEXTURE_LAYOUT1: u32 = 154;
pub const D3DWDDM2_2DDICAPS_SHADERCACHE: u32 = 155;
pub const D3DWDDM2_2DDICAPS_TEXTURE_LAYOUT: u32 = 156;
pub const D3DWDDM2_2DDICAPS_SWIZZLE_PATTERN: u32 = 157;
pub const D3DWDDM3_2DDICAPS_D3D11_OPTIONS6: u32 = 158;
pub const D3D12_DOWNLEVEL_DDICAPS_UMDFILENAME: u32 = 200;
pub const E_FAIL: i32 = 0x80004005u32 as i32;
pub const E_INVALIDARG: i32 = 0x80070057u32 as i32;
pub const E_OUTOFMEMORY: i32 = 0x8007000Eu32 as i32;
pub const E_NOTIMPL: i32 = 0x80004001u32 as i32;
pub const DXGI_ERROR_UNSUPPORTED: i32 = 0x887A0004u32 as i32;
/// `DXGI_DDI_ERR_WASSTILLDRAWING` (public COM error-codes page): the GPU was
/// busy when the operation was requested. The documented `pfnSetErrorCb`
/// code for a `ResourceMap` call that arrived with
/// `D3D10_DDI_MAP_FLAG_DONOTWAIT` (`PFND3D10DDI_RESOURCEMAP` remarks).
pub const DXGI_DDI_ERR_WASSTILLDRAWING: i32 = 0x887B0001u32 as i32;
/// `D3D10_DDI_MAP_FLAG_DONOTWAIT`. The public enum page
/// (`D3D10_DDI_MAP_FLAG`) lists this as the only flag enumerator but prints
/// no numeric value, so the bit position is **UNVERIFIED**: `0x1` is assumed
/// (the runtime passes `Flags == 0` when the flag is absent — the
/// `ResourceMap` page's sample asserts show `MapFlags == 0` — and it is the
/// only defined flag bit).
pub const DDI_MAP_FLAG_DONOTWAIT: u32 = 0x1;
pub const S_OK: i32 = 0;
/// `S_FALSE` (1): async query data not yet available; the caller polls
/// again instead of blocking (D3D11 `GetData` contract). This is the
/// retryable, never-block status this UMD returns wherever the D3D11
/// contract allows it, instead of hanging on GPU work that never runs.
pub const S_FALSE: i32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D10DdiArgOpenAdapter {
    pub hRTAdapter: HRuntime,
    pub hAdapter: HAdapter,
    pub Interface: u32,
    pub Version: u32,
    pub pAdapterCallbacks: *const D3DDDIAdapterCallbacks,
    pub pAdapterFuncs_2: *mut D3D10_2DdiAdapterFuncs,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D10_2DdiAdapterFuncs {
    pub pfnCalcPrivateDeviceSize: Option<
        unsafe extern "system" fn(HAdapter, *const D3D10DdiArgCalcPrivateDeviceSize) -> usize,
    >,
    pub pfnCreateDevice:
        Option<unsafe extern "system" fn(HAdapter, *mut D3D10DdiArgCreateDevice) -> i32>,
    pub pfnCloseAdapter: Option<unsafe extern "system" fn(HAdapter)>,
    pub pfnGetSupportedVersions:
        Option<unsafe extern "system" fn(HAdapter, *mut u32, *mut u64) -> i32>,
    pub pfnGetCaps: Option<unsafe extern "system" fn(HAdapter, *const D3D10_2DdiArgGetCaps) -> i32>,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D10DdiArgCalcPrivateDeviceSize {
    pub Interface: u32,
    pub Version: u32,
    pub Flags: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D10DdiArgCreateDevice {
    pub hRTDevice: HRuntime,
    pub Interface: u32,
    pub Version: u32,
    pub pKTCallbacks: *const D3DDDIDeviceCallbacks,
    pub pDeviceFuncs: *mut D3D11DdiDeviceFuncs,
    pub hDrvDevice: HDevice,
    pub DXGIBaseDDI: DxgiDdiBaseArgs,
    pub hRTCoreLayer: HCoreLayer,
    /// Union of core-layer device-callback tables selected by `Interface`.
    /// Only slot 0 (`pfnSetErrorCb`) is modelled; see [`D3D11DdiCoreLayerCallbacks`].
    pub pUMCallbacks: *const D3D11DdiCoreLayerCallbacks,
    pub Flags: u32,
    pub ppfnRetrieveSubObject: *mut DdiFn,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D10_2DdiArgGetCaps {
    pub Type: u32,
    pub _padding: u32,
    pub pInfo: *const c_void,
    pub pData: *mut c_void,
    pub DataSize: usize,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DxgiDdiBaseArgs {
    pub pDXGIBaseCallbacks: *const DxgiBaseCallbacks,
    pub pDXGIFunctions: *mut c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DxgiBaseCallbacks {
    pub pfnPresentCb: DdiFn,
    pub pfnPresentMultiplaneOverlayCb: DdiFn,
    pub pfnPresentMultiplaneOverlay1Cb: DdiFn,
    pub pfnSubmitPresentBltToHwQueueCb: DdiFn,
    pub pfnSubmitPresentToHwQueueCb: DdiFn,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DxgiBaseFunctions {
    pub pfnPresent: DdiFn,
    pub pfnGetGammaCaps: DdiFn,
    pub pfnSetDisplayMode: DdiFn,
    pub pfnSetResourcePriority: DdiFn,
    pub pfnQueryResourceResidency: DdiFn,
    pub pfnRotateResourceIdentities: DdiFn,
    pub pfnBlt: DdiFn,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Dxgi13Functions {
    pub pfnPresent: DdiFn,
    pub pfnGetGammaCaps: DdiFn,
    pub pfnSetDisplayMode: DdiFn,
    pub pfnSetResourcePriority: DdiFn,
    pub pfnQueryResourceResidency: DdiFn,
    pub pfnRotateResourceIdentities: DdiFn,
    pub pfnBlt: DdiFn,
    pub pfnResolveSharedResource: DdiFn,
    pub pfnBlt1: DdiFn,
    pub pfnOfferResources: DdiFn,
    pub pfnReclaimResources: DdiFn,
    pub pfnGetMultiplaneOverlayCaps: DdiFn,
    pub pfnGetMultiplaneOverlayGroupCaps: DdiFn,
    pub pfnReserved1: DdiFn,
    pub pfnPresentMultiplaneOverlay: DdiFn,
    pub pfnReserved2: DdiFn,
    pub pfnPresent1: DdiFn,
    pub pfnCheckPresentDurationSupport: DdiFn,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3DDDIAdapterCallbacks {
    pub pfnQueryAdapterInfoCb: DdiFn,
    pub pfnGetMultisampleMethodListCb: DdiFn,
    pub pfnQueryAdapterInfoCb2: DdiFn,
}
/// Slot-0 view of the core-layer device-callback tables (`D3D11DDI_CORELAYER_DEVICECALLBACKS`
/// and the `D3D10`/`D3DWDDM2_x` variants): on every published version the first member is
/// `pfnSetErrorCb`, followed by state-refresh callbacks this UMD does not model. Only that
/// first slot is mirrored here; this is intentionally NOT a full-struct mirror, so its
/// `size_of` is a view size (8), not the runtime table size. The public pages for the
/// callback tables also warn that the runtime may change the function pointers, so callers
/// must read slot 0 through the table pointer at call time instead of caching the `fn`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D11DdiCoreLayerCallbacks {
    pub pfnSetErrorCb: Option<PfnSetErrorCb>,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3DDDIDeviceCallbacks {
    pub pfnAllocateCb: DdiFn,
    pub _slots_1_to_4: [DdiFn; 4],
    pub pfnPresentCb: DdiFn,
    pub pfnRenderCb: DdiFn,
    pub pfnLockCb: DdiFn,
    pub pfnUnlockCb: DdiFn,
    pub pfnEscapeCb: DdiFn,
    pub _slots_10_to_13: [DdiFn; 4],
    pub pfnCreateContextCb: DdiFn,
    pub _slots_15_to_63: [DdiFn; 49],
    pub pfnSubmitHistorySequenceCb: DdiFn,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D11DdiDeviceFuncs {
    pub pfnDefaultConstantBufferUpdateSubresourceUP: DdiFn,
    pub pfnVsSetConstantBuffers: DdiFn,
    pub pfnPsSetShaderResources: DdiFn,
    pub pfnPsSetShader: DdiFn,
    pub pfnPsSetSamplers: DdiFn,
    pub pfnVsSetShader: DdiFn,
    pub pfnDrawIndexed: DdiFn,
    pub pfnDraw: DdiFn,
    pub pfnDynamicIABufferMapNoOverwrite: DdiFn,
    pub pfnDynamicIABufferUnmap: DdiFn,
    pub pfnDynamicConstantBufferMapDiscard: DdiFn,
    pub pfnDynamicIABufferMapDiscard: DdiFn,
    pub pfnDynamicConstantBufferUnmap: DdiFn,
    pub pfnPsSetConstantBuffers: DdiFn,
    pub pfnIaSetInputLayout: DdiFn,
    pub pfnIaSetVertexBuffers: DdiFn,
    pub pfnIaSetIndexBuffer: DdiFn,
    pub pfnDrawIndexedInstanced: DdiFn,
    pub pfnDrawInstanced: DdiFn,
    pub pfnDynamicResourceMapDiscard: DdiFn,
    pub pfnDynamicResourceUnmap: DdiFn,
    pub pfnGsSetConstantBuffers: DdiFn,
    pub pfnGsSetShader: DdiFn,
    pub pfnIaSetTopology: DdiFn,
    pub pfnStagingResourceMap: DdiFn,
    pub pfnStagingResourceUnmap: DdiFn,
    pub pfnVsSetShaderResources: DdiFn,
    pub pfnVsSetSamplers: DdiFn,
    pub pfnGsSetShaderResources: DdiFn,
    pub pfnGsSetSamplers: DdiFn,
    pub pfnSetRenderTargets: DdiFn,
    pub pfnShaderResourceViewReadAfterWriteHazard: DdiFn,
    pub pfnResourceReadAfterWriteHazard: DdiFn,
    pub pfnSetBlendState: DdiFn,
    pub pfnSetDepthStencilState: DdiFn,
    pub pfnSetRasterizerState: DdiFn,
    pub pfnQueryEnd: DdiFn,
    pub pfnQueryBegin: DdiFn,
    pub pfnResourceCopyRegion: DdiFn,
    pub pfnResourceUpdateSubresourceUP: DdiFn,
    pub pfnSoSetTargets: DdiFn,
    pub pfnDrawAuto: DdiFn,
    pub pfnSetViewports: DdiFn,
    pub pfnSetScissorRects: DdiFn,
    pub pfnClearRenderTargetView: DdiFn,
    pub pfnClearDepthStencilView: DdiFn,
    pub pfnSetPredication: DdiFn,
    pub pfnQueryGetData: DdiFn,
    pub pfnFlush: DdiFn,
    pub pfnGenMips: DdiFn,
    pub pfnResourceCopy: DdiFn,
    pub pfnResourceResolveSubresource: DdiFn,
    pub pfnResourceMap: DdiFn,
    pub pfnResourceUnmap: DdiFn,
    pub pfnResourceIsStagingBusy: DdiFn,
    pub pfnRelocateDeviceFuncs: DdiFn,
    pub pfnCalcPrivateResourceSize: DdiFn,
    pub pfnCalcPrivateOpenedResourceSize: DdiFn,
    pub pfnCreateResource: DdiFn,
    pub pfnOpenResource: DdiFn,
    pub pfnDestroyResource: DdiFn,
    pub pfnCalcPrivateShaderResourceViewSize: DdiFn,
    pub pfnCreateShaderResourceView: DdiFn,
    pub pfnDestroyShaderResourceView: DdiFn,
    pub pfnCalcPrivateRenderTargetViewSize: DdiFn,
    pub pfnCreateRenderTargetView: DdiFn,
    pub pfnDestroyRenderTargetView: DdiFn,
    pub pfnCalcPrivateDepthStencilViewSize: DdiFn,
    pub pfnCreateDepthStencilView: DdiFn,
    pub pfnDestroyDepthStencilView: DdiFn,
    pub pfnCalcPrivateElementLayoutSize: DdiFn,
    pub pfnCreateElementLayout: DdiFn,
    pub pfnDestroyElementLayout: DdiFn,
    pub pfnCalcPrivateBlendStateSize: DdiFn,
    pub pfnCreateBlendState: DdiFn,
    pub pfnDestroyBlendState: DdiFn,
    pub pfnCalcPrivateDepthStencilStateSize: DdiFn,
    pub pfnCreateDepthStencilState: DdiFn,
    pub pfnDestroyDepthStencilState: DdiFn,
    pub pfnCalcPrivateRasterizerStateSize: DdiFn,
    pub pfnCreateRasterizerState: DdiFn,
    pub pfnDestroyRasterizerState: DdiFn,
    pub pfnCalcPrivateShaderSize: DdiFn,
    pub pfnCreateVertexShader: DdiFn,
    pub pfnCreateGeometryShader: DdiFn,
    pub pfnCreatePixelShader: DdiFn,
    pub pfnCalcPrivateGeometryShaderWithStreamOutput: DdiFn,
    pub pfnCreateGeometryShaderWithStreamOutput: DdiFn,
    pub pfnDestroyShader: DdiFn,
    pub pfnCalcPrivateSamplerSize: DdiFn,
    pub pfnCreateSampler: DdiFn,
    pub pfnDestroySampler: DdiFn,
    pub pfnCalcPrivateQuerySize: DdiFn,
    pub pfnCreateQuery: DdiFn,
    pub pfnDestroyQuery: DdiFn,
    pub pfnCheckFormatSupport: DdiFn,
    pub pfnCheckMultisampleQualityLevels: DdiFn,
    pub pfnCheckCounterInfo: DdiFn,
    pub pfnCheckCounter: DdiFn,
    pub pfnDestroyDevice: DdiFn,
    pub pfnSetTextFilterSize: DdiFn,
    pub pfnResourceConvert: DdiFn,
    pub pfnResourceConvertRegion: DdiFn,
    pub pfnDrawIndexedInstancedIndirect: DdiFn,
    pub pfnDrawInstancedIndirect: DdiFn,
    pub pfnCommandListExecute: DdiFn,
    pub pfnHsSetShaderResources: DdiFn,
    pub pfnHsSetShader: DdiFn,
    pub pfnHsSetSamplers: DdiFn,
    pub pfnHsSetConstantBuffers: DdiFn,
    pub pfnDsSetShaderResources: DdiFn,
    pub pfnDsSetShader: DdiFn,
    pub pfnDsSetSamplers: DdiFn,
    pub pfnDsSetConstantBuffers: DdiFn,
    pub pfnCreateHullShader: DdiFn,
    pub pfnCreateDomainShader: DdiFn,
    pub pfnCheckDeferredContextHandleSizes: DdiFn,
    pub pfnCalcDeferredContextHandleSize: DdiFn,
    pub pfnCalcPrivateDeferredContextSize: DdiFn,
    pub pfnCreateDeferredContext: DdiFn,
    pub pfnAbandonCommandList: DdiFn,
    pub pfnCalcPrivateCommandListSize: DdiFn,
    pub pfnCreateCommandList: DdiFn,
    pub pfnDestroyCommandList: DdiFn,
    pub pfnCalcPrivateTessellationShaderSize: DdiFn,
    pub pfnPsSetShaderWithIfaces: DdiFn,
    pub pfnVsSetShaderWithIfaces: DdiFn,
    pub pfnGsSetShaderWithIfaces: DdiFn,
    pub pfnHsSetShaderWithIfaces: DdiFn,
    pub pfnDsSetShaderWithIfaces: DdiFn,
    pub pfnCsSetShaderWithIfaces: DdiFn,
    pub pfnCreateComputeShader: DdiFn,
    pub pfnCsSetShader: DdiFn,
    pub pfnCsSetShaderResources: DdiFn,
    pub pfnCsSetSamplers: DdiFn,
    pub pfnCsSetConstantBuffers: DdiFn,
    pub pfnCalcPrivateUnorderedAccessViewSize: DdiFn,
    pub pfnCreateUnorderedAccessView: DdiFn,
    pub pfnDestroyUnorderedAccessView: DdiFn,
    pub pfnClearUnorderedAccessViewUint: DdiFn,
    pub pfnClearUnorderedAccessViewFloat: DdiFn,
    pub pfnCsSetUnorderedAccessViews: DdiFn,
    pub pfnDispatch: DdiFn,
    pub pfnDispatchIndirect: DdiFn,
    pub pfnSetResourceMinLOD: DdiFn,
    pub pfnCopyStructureCount: DdiFn,
    pub pfnRecycleCommandList: DdiFn,
    pub pfnRecycleCreateCommandList: DdiFn,
    pub pfnRecycleCreateDeferredContext: DdiFn,
    pub pfnRecycleDestroyCommandList: DdiFn,
}

/// `[VM]` WDK 10.0.26100.0 x64, P1-26 probe. `SampleDesc` is 8 bytes at 0x28.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DxgiSampleDesc {
    pub Count: u32,
    pub Quality: u32,
}

/// `[VM]` `DXGI_DDI_ARG_PRESENT` from the P1-26 probe, 0x38 bytes.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DxgiDdiArgPresent {
    pub hDevice: *mut core::ffi::c_void,
    pub hSurfaceToPresent: *mut core::ffi::c_void,
    pub SrcSubResourceIndex: u32,
    pub _pad_src: u32,
    pub hDstResource: *mut core::ffi::c_void,
    pub DstSubResourceIndex: u32,
    pub _pad_dst: u32,
    pub pDXGIContext: *mut core::ffi::c_void,
    pub Flags: u32,
    pub FlipInterval: u32,
}

/// `[VM]` `D3D11DDIARG_CREATERESOURCE` is 0x50. Texel size is not in this struct;
/// it lives in `D3D10DDI_MIPINFO`, which this probe did not measure.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct D3D11DdiArgCreateResource {
    pub pMipInfoList: *const core::ffi::c_void,
    pub pInitialDataUP: *const core::ffi::c_void,
    pub ResourceDimension: u32,
    pub Usage: u32,
    pub BindFlags: u32,
    pub MapFlags: u32,
    pub MiscFlags: u32,
    pub Format: u32,
    pub SampleDesc: DxgiSampleDesc,
    pub MipLevels: u32,
    pub ArraySize: u32,
    pub pPrimaryDesc: *mut core::ffi::c_void,
    pub ByteStride: u32,
    pub DecoderBufferType: u32,
    pub TextureLayout: u32,
}

// Exact WDK type-name aliases make call sites and layout audits easy to cross-reference.
pub type D3D10DDIARG_OPENADAPTER = D3D10DdiArgOpenAdapter;
pub type D3D10_2DDI_ADAPTERFUNCS = D3D10_2DdiAdapterFuncs;
pub type D3D10DDIARG_CALCPRIVATEDEVICESIZE = D3D10DdiArgCalcPrivateDeviceSize;
pub type D3D10DDIARG_CREATEDEVICE = D3D10DdiArgCreateDevice;
pub type D3D10_2DDIARG_GETCAPS = D3D10_2DdiArgGetCaps;
pub type DXGI_DDI_BASE_ARGS = DxgiDdiBaseArgs;
pub type DXGI_DDI_BASE_CALLBACKS = DxgiBaseCallbacks;
pub type DXGI_DDI_BASE_FUNCTIONS = DxgiBaseFunctions;
pub type DXGI1_3_DDI_BASE_FUNCTIONS = Dxgi13Functions;
pub type D3DDDI_ADAPTERCALLBACKS = D3DDDIAdapterCallbacks;
pub type D3DDDI_DEVICECALLBACKS = D3DDDIDeviceCallbacks;
pub type D3D11DDI_DEVICEFUNCS = D3D11DdiDeviceFuncs;
/// Slot-0 view only (see the struct doc); not the full runtime table.
pub type D3D11DDI_CORELAYER_DEVICECALLBACKS = D3D11DdiCoreLayerCallbacks;
pub type DXGI_SAMPLE_DESC = DxgiSampleDesc;
pub type D3D11DDIARG_CREATERESOURCE = D3D11DdiArgCreateResource;

#[cfg(test)]
mod layout_tests {
    use super::*;
    use core::mem::{offset_of, size_of};
    #[test]
    fn measured_wdk_26100_layouts_match() {
        assert_eq!(size_of::<D3D10DdiArgOpenAdapter>(), 0x28);
        assert_eq!(offset_of!(D3D10DdiArgOpenAdapter, hRTAdapter), 0);
        assert_eq!(offset_of!(D3D10DdiArgOpenAdapter, hAdapter), 8);
        assert_eq!(offset_of!(D3D10DdiArgOpenAdapter, Interface), 0x10);
        assert_eq!(offset_of!(D3D10DdiArgOpenAdapter, Version), 0x14);
        assert_eq!(offset_of!(D3D10DdiArgOpenAdapter, pAdapterCallbacks), 0x18);
        assert_eq!(offset_of!(D3D10DdiArgOpenAdapter, pAdapterFuncs_2), 0x20);
        assert_eq!(size_of::<D3D10_2DdiAdapterFuncs>(), 0x28);
        assert_eq!(
            offset_of!(D3D10_2DdiAdapterFuncs, pfnCalcPrivateDeviceSize),
            0
        );
        assert_eq!(offset_of!(D3D10_2DdiAdapterFuncs, pfnCreateDevice), 8);
        assert_eq!(offset_of!(D3D10_2DdiAdapterFuncs, pfnCloseAdapter), 0x10);
        assert_eq!(
            offset_of!(D3D10_2DdiAdapterFuncs, pfnGetSupportedVersions),
            0x18
        );
        assert_eq!(offset_of!(D3D10_2DdiAdapterFuncs, pfnGetCaps), 0x20);
        assert_eq!(size_of::<D3D10DdiArgCalcPrivateDeviceSize>(), 0xc);
        assert_eq!(offset_of!(D3D10DdiArgCalcPrivateDeviceSize, Interface), 0);
        assert_eq!(offset_of!(D3D10DdiArgCalcPrivateDeviceSize, Version), 4);
        assert_eq!(offset_of!(D3D10DdiArgCalcPrivateDeviceSize, Flags), 8);
        assert_eq!(size_of::<D3D10DdiArgCreateDevice>(), 0x58);
        assert_eq!(offset_of!(D3D10DdiArgCreateDevice, hRTDevice), 0);
        assert_eq!(offset_of!(D3D10DdiArgCreateDevice, Interface), 8);
        assert_eq!(offset_of!(D3D10DdiArgCreateDevice, Version), 0xc);
        assert_eq!(offset_of!(D3D10DdiArgCreateDevice, pKTCallbacks), 0x10);
        assert_eq!(offset_of!(D3D10DdiArgCreateDevice, pDeviceFuncs), 0x18);
        assert_eq!(offset_of!(D3D10DdiArgCreateDevice, hDrvDevice), 0x20);
        assert_eq!(offset_of!(D3D10DdiArgCreateDevice, DXGIBaseDDI), 0x28);
        assert_eq!(offset_of!(D3D10DdiArgCreateDevice, hRTCoreLayer), 0x38);
        assert_eq!(offset_of!(D3D10DdiArgCreateDevice, pUMCallbacks), 0x40);
        assert_eq!(offset_of!(D3D10DdiArgCreateDevice, Flags), 0x48);
        assert_eq!(
            offset_of!(D3D10DdiArgCreateDevice, ppfnRetrieveSubObject),
            0x50
        );
        assert_eq!(size_of::<D3D10_2DdiArgGetCaps>(), 0x20);
        assert_eq!(offset_of!(D3D10_2DdiArgGetCaps, Type), 0);
        assert_eq!(offset_of!(D3D10_2DdiArgGetCaps, pInfo), 8);
        assert_eq!(offset_of!(D3D10_2DdiArgGetCaps, pData), 0x10);
        assert_eq!(offset_of!(D3D10_2DdiArgGetCaps, DataSize), 0x18);
        assert_eq!(size_of::<DxgiDdiBaseArgs>(), 0x10);
        assert_eq!(offset_of!(DxgiDdiBaseArgs, pDXGIBaseCallbacks), 0);
        assert_eq!(offset_of!(DxgiDdiBaseArgs, pDXGIFunctions), 8);
        assert_eq!(size_of::<DxgiBaseCallbacks>(), 0x28);
        assert_eq!(offset_of!(DxgiBaseCallbacks, pfnPresentCb), 0x0);
        assert_eq!(
            offset_of!(DxgiBaseCallbacks, pfnPresentMultiplaneOverlayCb),
            0x8
        );
        assert_eq!(
            offset_of!(DxgiBaseCallbacks, pfnPresentMultiplaneOverlay1Cb),
            0x10
        );
        assert_eq!(
            offset_of!(DxgiBaseCallbacks, pfnSubmitPresentBltToHwQueueCb),
            0x18
        );
        assert_eq!(
            offset_of!(DxgiBaseCallbacks, pfnSubmitPresentToHwQueueCb),
            0x20
        );
        assert_eq!(size_of::<DxgiBaseFunctions>(), 0x38);
        assert_eq!(offset_of!(DxgiBaseFunctions, pfnPresent), 0x0);
        assert_eq!(offset_of!(DxgiBaseFunctions, pfnGetGammaCaps), 0x8);
        assert_eq!(offset_of!(DxgiBaseFunctions, pfnSetDisplayMode), 0x10);
        assert_eq!(offset_of!(DxgiBaseFunctions, pfnSetResourcePriority), 0x18);
        assert_eq!(
            offset_of!(DxgiBaseFunctions, pfnQueryResourceResidency),
            0x20
        );
        assert_eq!(
            offset_of!(DxgiBaseFunctions, pfnRotateResourceIdentities),
            0x28
        );
        assert_eq!(offset_of!(DxgiBaseFunctions, pfnBlt), 0x30);
        assert_eq!(size_of::<Dxgi13Functions>(), 0x90);
        assert_eq!(offset_of!(Dxgi13Functions, pfnPresent), 0x0);
        assert_eq!(offset_of!(Dxgi13Functions, pfnGetGammaCaps), 0x8);
        assert_eq!(offset_of!(Dxgi13Functions, pfnSetDisplayMode), 0x10);
        assert_eq!(offset_of!(Dxgi13Functions, pfnSetResourcePriority), 0x18);
        assert_eq!(offset_of!(Dxgi13Functions, pfnQueryResourceResidency), 0x20);
        assert_eq!(
            offset_of!(Dxgi13Functions, pfnRotateResourceIdentities),
            0x28
        );
        assert_eq!(offset_of!(Dxgi13Functions, pfnBlt), 0x30);
        assert_eq!(offset_of!(Dxgi13Functions, pfnResolveSharedResource), 0x38);
        assert_eq!(offset_of!(Dxgi13Functions, pfnBlt1), 0x40);
        assert_eq!(offset_of!(Dxgi13Functions, pfnOfferResources), 0x48);
        assert_eq!(offset_of!(Dxgi13Functions, pfnReclaimResources), 0x50);
        assert_eq!(
            offset_of!(Dxgi13Functions, pfnGetMultiplaneOverlayCaps),
            0x58
        );
        assert_eq!(
            offset_of!(Dxgi13Functions, pfnGetMultiplaneOverlayGroupCaps),
            0x60
        );
        assert_eq!(offset_of!(Dxgi13Functions, pfnReserved1), 0x68);
        assert_eq!(
            offset_of!(Dxgi13Functions, pfnPresentMultiplaneOverlay),
            0x70
        );
        assert_eq!(offset_of!(Dxgi13Functions, pfnReserved2), 0x78);
        assert_eq!(offset_of!(Dxgi13Functions, pfnPresent1), 0x80);
        assert_eq!(
            offset_of!(Dxgi13Functions, pfnCheckPresentDurationSupport),
            0x88
        );
        assert_eq!(size_of::<D3DDDIAdapterCallbacks>(), 0x18);
        assert_eq!(offset_of!(D3DDDIAdapterCallbacks, pfnQueryAdapterInfoCb), 0);
        assert_eq!(
            offset_of!(D3DDDIAdapterCallbacks, pfnGetMultisampleMethodListCb),
            8
        );
        assert_eq!(
            offset_of!(D3DDDIAdapterCallbacks, pfnQueryAdapterInfoCb2),
            0x10
        );
        assert_eq!(size_of::<D3DDDIDeviceCallbacks>(), 0x208);
        // Slot-0 view: pfnSetErrorCb is the first member of every published
        // core-layer callback table; the view itself is one pointer wide.
        assert_eq!(offset_of!(D3D11DdiCoreLayerCallbacks, pfnSetErrorCb), 0);
        assert_eq!(size_of::<D3D11DdiCoreLayerCallbacks>(), 8);
        assert_eq!(offset_of!(D3DDDIDeviceCallbacks, pfnAllocateCb), 0);
        assert_eq!(offset_of!(D3DDDIDeviceCallbacks, pfnPresentCb), 0x28);
        assert_eq!(offset_of!(D3DDDIDeviceCallbacks, pfnRenderCb), 0x30);
        assert_eq!(offset_of!(D3DDDIDeviceCallbacks, pfnLockCb), 0x38);
        assert_eq!(offset_of!(D3DDDIDeviceCallbacks, pfnUnlockCb), 0x40);
        assert_eq!(offset_of!(D3DDDIDeviceCallbacks, pfnEscapeCb), 0x48);
        assert_eq!(offset_of!(D3DDDIDeviceCallbacks, pfnCreateContextCb), 0x70);
        assert_eq!(size_of::<DxgiSampleDesc>(), 0x8);
        assert_eq!(offset_of!(DxgiSampleDesc, Count), 0);
        assert_eq!(offset_of!(DxgiSampleDesc, Quality), 4);
        assert_eq!(size_of::<DxgiDdiArgPresent>(), 0x38);
        assert_eq!(offset_of!(DxgiDdiArgPresent, hDevice), 0);
        assert_eq!(offset_of!(DxgiDdiArgPresent, hSurfaceToPresent), 0x08);
        assert_eq!(offset_of!(DxgiDdiArgPresent, SrcSubResourceIndex), 0x10);
        assert_eq!(offset_of!(DxgiDdiArgPresent, hDstResource), 0x18);
        assert_eq!(offset_of!(DxgiDdiArgPresent, DstSubResourceIndex), 0x20);
        assert_eq!(offset_of!(DxgiDdiArgPresent, pDXGIContext), 0x28);
        assert_eq!(offset_of!(DxgiDdiArgPresent, Flags), 0x30);
        assert_eq!(offset_of!(DxgiDdiArgPresent, FlipInterval), 0x34);
        assert_eq!(size_of::<D3D11DdiArgCreateResource>(), 0x50);
        assert_eq!(offset_of!(D3D11DdiArgCreateResource, pMipInfoList), 0);
        assert_eq!(offset_of!(D3D11DdiArgCreateResource, pInitialDataUP), 0x8);
        assert_eq!(
            offset_of!(D3D11DdiArgCreateResource, ResourceDimension),
            0x10
        );
        assert_eq!(offset_of!(D3D11DdiArgCreateResource, Usage), 0x14);
        assert_eq!(offset_of!(D3D11DdiArgCreateResource, BindFlags), 0x18);
        assert_eq!(offset_of!(D3D11DdiArgCreateResource, MapFlags), 0x1c);
        assert_eq!(offset_of!(D3D11DdiArgCreateResource, MiscFlags), 0x20);
        assert_eq!(offset_of!(D3D11DdiArgCreateResource, Format), 0x24);
        assert_eq!(offset_of!(D3D11DdiArgCreateResource, SampleDesc), 0x28);
        assert_eq!(offset_of!(D3D11DdiArgCreateResource, MipLevels), 0x30);
        assert_eq!(offset_of!(D3D11DdiArgCreateResource, ArraySize), 0x34);
        assert_eq!(offset_of!(D3D11DdiArgCreateResource, pPrimaryDesc), 0x38);
        assert_eq!(offset_of!(D3D11DdiArgCreateResource, ByteStride), 0x40);
        assert_eq!(
            offset_of!(D3D11DdiArgCreateResource, DecoderBufferType),
            0x44
        );
        assert_eq!(offset_of!(D3D11DdiArgCreateResource, TextureLayout), 0x48);
        assert_eq!(
            offset_of!(D3DDDIDeviceCallbacks, pfnSubmitHistorySequenceCb),
            0x200
        );
        assert_eq!(size_of::<D3D11DdiDeviceFuncs>(), 0x4b0);
        assert_eq!(
            offset_of!(
                D3D11DdiDeviceFuncs,
                pfnDefaultConstantBufferUpdateSubresourceUP
            ),
            0x0
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnVsSetConstantBuffers),
            0x8
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnPsSetShaderResources),
            0x10
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnPsSetShader), 0x18);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnPsSetSamplers), 0x20);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnVsSetShader), 0x28);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnDrawIndexed), 0x30);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnDraw), 0x38);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnDynamicIABufferMapNoOverwrite),
            0x40
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnDynamicIABufferUnmap),
            0x48
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnDynamicConstantBufferMapDiscard),
            0x50
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnDynamicIABufferMapDiscard),
            0x58
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnDynamicConstantBufferUnmap),
            0x60
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnPsSetConstantBuffers),
            0x68
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnIaSetInputLayout), 0x70);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnIaSetVertexBuffers), 0x78);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnIaSetIndexBuffer), 0x80);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnDrawIndexedInstanced),
            0x88
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnDrawInstanced), 0x90);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnDynamicResourceMapDiscard),
            0x98
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnDynamicResourceUnmap),
            0xa0
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnGsSetConstantBuffers),
            0xa8
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnGsSetShader), 0xb0);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnIaSetTopology), 0xb8);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnStagingResourceMap), 0xc0);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnStagingResourceUnmap),
            0xc8
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnVsSetShaderResources),
            0xd0
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnVsSetSamplers), 0xd8);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnGsSetShaderResources),
            0xe0
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnGsSetSamplers), 0xe8);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnSetRenderTargets), 0xf0);
        assert_eq!(
            offset_of!(
                D3D11DdiDeviceFuncs,
                pfnShaderResourceViewReadAfterWriteHazard
            ),
            0xf8
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnResourceReadAfterWriteHazard),
            0x100
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnSetBlendState), 0x108);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnSetDepthStencilState),
            0x110
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnSetRasterizerState),
            0x118
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnQueryEnd), 0x120);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnQueryBegin), 0x128);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnResourceCopyRegion),
            0x130
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnResourceUpdateSubresourceUP),
            0x138
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnSoSetTargets), 0x140);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnDrawAuto), 0x148);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnSetViewports), 0x150);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnSetScissorRects), 0x158);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnClearRenderTargetView),
            0x160
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnClearDepthStencilView),
            0x168
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnSetPredication), 0x170);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnQueryGetData), 0x178);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnFlush), 0x180);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnGenMips), 0x188);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnResourceCopy), 0x190);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnResourceResolveSubresource),
            0x198
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnResourceMap), 0x1a0);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnResourceUnmap), 0x1a8);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnResourceIsStagingBusy),
            0x1b0
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnRelocateDeviceFuncs),
            0x1b8
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCalcPrivateResourceSize),
            0x1c0
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCalcPrivateOpenedResourceSize),
            0x1c8
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnCreateResource), 0x1d0);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnOpenResource), 0x1d8);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnDestroyResource), 0x1e0);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCalcPrivateShaderResourceViewSize),
            0x1e8
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCreateShaderResourceView),
            0x1f0
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnDestroyShaderResourceView),
            0x1f8
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCalcPrivateRenderTargetViewSize),
            0x200
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCreateRenderTargetView),
            0x208
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnDestroyRenderTargetView),
            0x210
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCalcPrivateDepthStencilViewSize),
            0x218
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCreateDepthStencilView),
            0x220
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnDestroyDepthStencilView),
            0x228
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCalcPrivateElementLayoutSize),
            0x230
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCreateElementLayout),
            0x238
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnDestroyElementLayout),
            0x240
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCalcPrivateBlendStateSize),
            0x248
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnCreateBlendState), 0x250);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnDestroyBlendState), 0x258);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCalcPrivateDepthStencilStateSize),
            0x260
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCreateDepthStencilState),
            0x268
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnDestroyDepthStencilState),
            0x270
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCalcPrivateRasterizerStateSize),
            0x278
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCreateRasterizerState),
            0x280
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnDestroyRasterizerState),
            0x288
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCalcPrivateShaderSize),
            0x290
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCreateVertexShader),
            0x298
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCreateGeometryShader),
            0x2a0
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnCreatePixelShader), 0x2a8);
        assert_eq!(
            offset_of!(
                D3D11DdiDeviceFuncs,
                pfnCalcPrivateGeometryShaderWithStreamOutput
            ),
            0x2b0
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCreateGeometryShaderWithStreamOutput),
            0x2b8
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnDestroyShader), 0x2c0);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCalcPrivateSamplerSize),
            0x2c8
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnCreateSampler), 0x2d0);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnDestroySampler), 0x2d8);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCalcPrivateQuerySize),
            0x2e0
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnCreateQuery), 0x2e8);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnDestroyQuery), 0x2f0);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCheckFormatSupport),
            0x2f8
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCheckMultisampleQualityLevels),
            0x300
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnCheckCounterInfo), 0x308);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnCheckCounter), 0x310);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnDestroyDevice), 0x318);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnSetTextFilterSize), 0x320);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnResourceConvert), 0x328);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnResourceConvertRegion),
            0x330
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnDrawIndexedInstancedIndirect),
            0x338
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnDrawInstancedIndirect),
            0x340
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCommandListExecute),
            0x348
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnHsSetShaderResources),
            0x350
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnHsSetShader), 0x358);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnHsSetSamplers), 0x360);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnHsSetConstantBuffers),
            0x368
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnDsSetShaderResources),
            0x370
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnDsSetShader), 0x378);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnDsSetSamplers), 0x380);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnDsSetConstantBuffers),
            0x388
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnCreateHullShader), 0x390);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCreateDomainShader),
            0x398
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCheckDeferredContextHandleSizes),
            0x3a0
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCalcDeferredContextHandleSize),
            0x3a8
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCalcPrivateDeferredContextSize),
            0x3b0
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCreateDeferredContext),
            0x3b8
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnAbandonCommandList),
            0x3c0
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCalcPrivateCommandListSize),
            0x3c8
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnCreateCommandList), 0x3d0);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnDestroyCommandList),
            0x3d8
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCalcPrivateTessellationShaderSize),
            0x3e0
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnPsSetShaderWithIfaces),
            0x3e8
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnVsSetShaderWithIfaces),
            0x3f0
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnGsSetShaderWithIfaces),
            0x3f8
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnHsSetShaderWithIfaces),
            0x400
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnDsSetShaderWithIfaces),
            0x408
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCsSetShaderWithIfaces),
            0x410
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCreateComputeShader),
            0x418
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnCsSetShader), 0x420);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCsSetShaderResources),
            0x428
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnCsSetSamplers), 0x430);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCsSetConstantBuffers),
            0x438
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCalcPrivateUnorderedAccessViewSize),
            0x440
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCreateUnorderedAccessView),
            0x448
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnDestroyUnorderedAccessView),
            0x450
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnClearUnorderedAccessViewUint),
            0x458
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnClearUnorderedAccessViewFloat),
            0x460
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCsSetUnorderedAccessViews),
            0x468
        );
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnDispatch), 0x470);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnDispatchIndirect), 0x478);
        assert_eq!(offset_of!(D3D11DdiDeviceFuncs, pfnSetResourceMinLOD), 0x480);
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnCopyStructureCount),
            0x488
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnRecycleCommandList),
            0x490
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnRecycleCreateCommandList),
            0x498
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnRecycleCreateDeferredContext),
            0x4a0
        );
        assert_eq!(
            offset_of!(D3D11DdiDeviceFuncs, pfnRecycleDestroyCommandList),
            0x4a8
        );
    }
}
