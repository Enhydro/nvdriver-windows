use crate::abi::*;
use std::panic::{catch_unwind, AssertUnwindSafe};

const DXGI_FORMAT_R8G8B8A8_UNORM: u32 = 28;
const DXGI_FORMAT_B8G8R8A8_UNORM: u32 = 87;
const FORMAT_SUPPORT_TEXTURE2D: u32 = 0x20;
const FORMAT_SUPPORT_SHADER_SAMPLE: u32 = 0x200;
const FORMAT_SUPPORT_RENDER_TARGET: u32 = 0x4000;
const FORMAT_SUPPORT_BLENDABLE: u32 = 0x8000;

unsafe extern "system" fn ddi_stub() -> usize {
    0
}

unsafe extern "system" fn ddi_unsupported() -> usize {
    E_NOTIMPL as u32 as usize
}

#[cfg(test)]
pub(crate) fn all_device_slots_present(functions: &D3D11DdiDeviceFuncs) -> bool {
    let pointers = unsafe {
        core::slice::from_raw_parts(
            (functions as *const D3D11DdiDeviceFuncs).cast::<DdiFn>(),
            150,
        )
    };
    pointers.iter().all(|pointer| !pointer.is_null())
}

fn make_device_functions() -> D3D11DdiDeviceFuncs {
    let mut functions = D3D11DdiDeviceFuncs {
        pfnDefaultConstantBufferUpdateSubresourceUP: ddi_stub as *const () as DdiFn,
        pfnVsSetConstantBuffers: ddi_stub as *const () as DdiFn,
        pfnPsSetShaderResources: ddi_stub as *const () as DdiFn,
        pfnPsSetShader: ddi_stub as *const () as DdiFn,
        pfnPsSetSamplers: ddi_stub as *const () as DdiFn,
        pfnVsSetShader: ddi_stub as *const () as DdiFn,
        pfnDrawIndexed: ddi_stub as *const () as DdiFn,
        pfnDraw: ddi_stub as *const () as DdiFn,
        pfnDynamicIABufferMapNoOverwrite: ddi_stub as *const () as DdiFn,
        pfnDynamicIABufferUnmap: ddi_stub as *const () as DdiFn,
        pfnDynamicConstantBufferMapDiscard: ddi_stub as *const () as DdiFn,
        pfnDynamicIABufferMapDiscard: ddi_stub as *const () as DdiFn,
        pfnDynamicConstantBufferUnmap: ddi_stub as *const () as DdiFn,
        pfnPsSetConstantBuffers: ddi_stub as *const () as DdiFn,
        pfnIaSetInputLayout: ddi_stub as *const () as DdiFn,
        pfnIaSetVertexBuffers: ddi_stub as *const () as DdiFn,
        pfnIaSetIndexBuffer: ddi_stub as *const () as DdiFn,
        pfnDrawIndexedInstanced: ddi_stub as *const () as DdiFn,
        pfnDrawInstanced: ddi_stub as *const () as DdiFn,
        pfnDynamicResourceMapDiscard: ddi_stub as *const () as DdiFn,
        pfnDynamicResourceUnmap: ddi_stub as *const () as DdiFn,
        pfnGsSetConstantBuffers: ddi_stub as *const () as DdiFn,
        pfnGsSetShader: ddi_stub as *const () as DdiFn,
        pfnIaSetTopology: ddi_stub as *const () as DdiFn,
        pfnStagingResourceMap: ddi_stub as *const () as DdiFn,
        pfnStagingResourceUnmap: ddi_stub as *const () as DdiFn,
        pfnVsSetShaderResources: ddi_stub as *const () as DdiFn,
        pfnVsSetSamplers: ddi_stub as *const () as DdiFn,
        pfnGsSetShaderResources: ddi_stub as *const () as DdiFn,
        pfnGsSetSamplers: ddi_stub as *const () as DdiFn,
        pfnSetRenderTargets: ddi_stub as *const () as DdiFn,
        pfnShaderResourceViewReadAfterWriteHazard: ddi_stub as *const () as DdiFn,
        pfnResourceReadAfterWriteHazard: ddi_stub as *const () as DdiFn,
        pfnSetBlendState: ddi_stub as *const () as DdiFn,
        pfnSetDepthStencilState: ddi_stub as *const () as DdiFn,
        pfnSetRasterizerState: ddi_stub as *const () as DdiFn,
        pfnQueryEnd: ddi_stub as *const () as DdiFn,
        pfnQueryBegin: ddi_stub as *const () as DdiFn,
        pfnResourceCopyRegion: ddi_stub as *const () as DdiFn,
        pfnResourceUpdateSubresourceUP: ddi_stub as *const () as DdiFn,
        pfnSoSetTargets: ddi_stub as *const () as DdiFn,
        pfnDrawAuto: ddi_stub as *const () as DdiFn,
        pfnSetViewports: ddi_stub as *const () as DdiFn,
        pfnSetScissorRects: ddi_stub as *const () as DdiFn,
        pfnClearRenderTargetView: ddi_stub as *const () as DdiFn,
        pfnClearDepthStencilView: ddi_stub as *const () as DdiFn,
        pfnSetPredication: ddi_stub as *const () as DdiFn,
        pfnQueryGetData: ddi_stub as *const () as DdiFn,
        pfnFlush: ddi_stub as *const () as DdiFn,
        pfnGenMips: ddi_stub as *const () as DdiFn,
        pfnResourceCopy: ddi_stub as *const () as DdiFn,
        pfnResourceResolveSubresource: ddi_stub as *const () as DdiFn,
        pfnResourceMap: ddi_stub as *const () as DdiFn,
        pfnResourceUnmap: ddi_stub as *const () as DdiFn,
        pfnResourceIsStagingBusy: ddi_stub as *const () as DdiFn,
        pfnRelocateDeviceFuncs: ddi_stub as *const () as DdiFn,
        pfnCalcPrivateResourceSize: ddi_stub as *const () as DdiFn,
        pfnCalcPrivateOpenedResourceSize: ddi_stub as *const () as DdiFn,
        pfnCreateResource: ddi_stub as *const () as DdiFn,
        pfnOpenResource: ddi_stub as *const () as DdiFn,
        pfnDestroyResource: ddi_stub as *const () as DdiFn,
        pfnCalcPrivateShaderResourceViewSize: ddi_stub as *const () as DdiFn,
        pfnCreateShaderResourceView: ddi_stub as *const () as DdiFn,
        pfnDestroyShaderResourceView: ddi_stub as *const () as DdiFn,
        pfnCalcPrivateRenderTargetViewSize: ddi_stub as *const () as DdiFn,
        pfnCreateRenderTargetView: ddi_stub as *const () as DdiFn,
        pfnDestroyRenderTargetView: ddi_stub as *const () as DdiFn,
        pfnCalcPrivateDepthStencilViewSize: ddi_stub as *const () as DdiFn,
        pfnCreateDepthStencilView: ddi_stub as *const () as DdiFn,
        pfnDestroyDepthStencilView: ddi_stub as *const () as DdiFn,
        pfnCalcPrivateElementLayoutSize: ddi_stub as *const () as DdiFn,
        pfnCreateElementLayout: ddi_stub as *const () as DdiFn,
        pfnDestroyElementLayout: ddi_stub as *const () as DdiFn,
        pfnCalcPrivateBlendStateSize: ddi_stub as *const () as DdiFn,
        pfnCreateBlendState: ddi_stub as *const () as DdiFn,
        pfnDestroyBlendState: ddi_stub as *const () as DdiFn,
        pfnCalcPrivateDepthStencilStateSize: ddi_stub as *const () as DdiFn,
        pfnCreateDepthStencilState: ddi_stub as *const () as DdiFn,
        pfnDestroyDepthStencilState: ddi_stub as *const () as DdiFn,
        pfnCalcPrivateRasterizerStateSize: ddi_stub as *const () as DdiFn,
        pfnCreateRasterizerState: ddi_stub as *const () as DdiFn,
        pfnDestroyRasterizerState: ddi_stub as *const () as DdiFn,
        pfnCalcPrivateShaderSize: ddi_stub as *const () as DdiFn,
        pfnCreateVertexShader: ddi_stub as *const () as DdiFn,
        pfnCreateGeometryShader: ddi_stub as *const () as DdiFn,
        pfnCreatePixelShader: ddi_stub as *const () as DdiFn,
        pfnCalcPrivateGeometryShaderWithStreamOutput: ddi_stub as *const () as DdiFn,
        pfnCreateGeometryShaderWithStreamOutput: ddi_stub as *const () as DdiFn,
        pfnDestroyShader: ddi_stub as *const () as DdiFn,
        pfnCalcPrivateSamplerSize: ddi_stub as *const () as DdiFn,
        pfnCreateSampler: ddi_stub as *const () as DdiFn,
        pfnDestroySampler: ddi_stub as *const () as DdiFn,
        pfnCalcPrivateQuerySize: ddi_stub as *const () as DdiFn,
        pfnCreateQuery: ddi_stub as *const () as DdiFn,
        pfnDestroyQuery: ddi_stub as *const () as DdiFn,
        pfnCheckFormatSupport: ddi_stub as *const () as DdiFn,
        pfnCheckMultisampleQualityLevels: ddi_stub as *const () as DdiFn,
        pfnCheckCounterInfo: ddi_stub as *const () as DdiFn,
        pfnCheckCounter: ddi_stub as *const () as DdiFn,
        pfnDestroyDevice: ddi_stub as *const () as DdiFn,
        pfnSetTextFilterSize: ddi_stub as *const () as DdiFn,
        pfnResourceConvert: ddi_stub as *const () as DdiFn,
        pfnResourceConvertRegion: ddi_stub as *const () as DdiFn,
        pfnDrawIndexedInstancedIndirect: ddi_stub as *const () as DdiFn,
        pfnDrawInstancedIndirect: ddi_stub as *const () as DdiFn,
        pfnCommandListExecute: ddi_stub as *const () as DdiFn,
        pfnHsSetShaderResources: ddi_stub as *const () as DdiFn,
        pfnHsSetShader: ddi_stub as *const () as DdiFn,
        pfnHsSetSamplers: ddi_stub as *const () as DdiFn,
        pfnHsSetConstantBuffers: ddi_stub as *const () as DdiFn,
        pfnDsSetShaderResources: ddi_stub as *const () as DdiFn,
        pfnDsSetShader: ddi_stub as *const () as DdiFn,
        pfnDsSetSamplers: ddi_stub as *const () as DdiFn,
        pfnDsSetConstantBuffers: ddi_stub as *const () as DdiFn,
        pfnCreateHullShader: ddi_stub as *const () as DdiFn,
        pfnCreateDomainShader: ddi_stub as *const () as DdiFn,
        pfnCheckDeferredContextHandleSizes: ddi_stub as *const () as DdiFn,
        pfnCalcDeferredContextHandleSize: ddi_stub as *const () as DdiFn,
        pfnCalcPrivateDeferredContextSize: ddi_stub as *const () as DdiFn,
        pfnCreateDeferredContext: ddi_stub as *const () as DdiFn,
        pfnAbandonCommandList: ddi_stub as *const () as DdiFn,
        pfnCalcPrivateCommandListSize: ddi_stub as *const () as DdiFn,
        pfnCreateCommandList: ddi_stub as *const () as DdiFn,
        pfnDestroyCommandList: ddi_stub as *const () as DdiFn,
        pfnCalcPrivateTessellationShaderSize: ddi_stub as *const () as DdiFn,
        pfnPsSetShaderWithIfaces: ddi_stub as *const () as DdiFn,
        pfnVsSetShaderWithIfaces: ddi_stub as *const () as DdiFn,
        pfnGsSetShaderWithIfaces: ddi_stub as *const () as DdiFn,
        pfnHsSetShaderWithIfaces: ddi_stub as *const () as DdiFn,
        pfnDsSetShaderWithIfaces: ddi_stub as *const () as DdiFn,
        pfnCsSetShaderWithIfaces: ddi_stub as *const () as DdiFn,
        pfnCreateComputeShader: ddi_stub as *const () as DdiFn,
        pfnCsSetShader: ddi_stub as *const () as DdiFn,
        pfnCsSetShaderResources: ddi_stub as *const () as DdiFn,
        pfnCsSetSamplers: ddi_stub as *const () as DdiFn,
        pfnCsSetConstantBuffers: ddi_stub as *const () as DdiFn,
        pfnCalcPrivateUnorderedAccessViewSize: ddi_stub as *const () as DdiFn,
        pfnCreateUnorderedAccessView: ddi_stub as *const () as DdiFn,
        pfnDestroyUnorderedAccessView: ddi_stub as *const () as DdiFn,
        pfnClearUnorderedAccessViewUint: ddi_stub as *const () as DdiFn,
        pfnClearUnorderedAccessViewFloat: ddi_stub as *const () as DdiFn,
        pfnCsSetUnorderedAccessViews: ddi_stub as *const () as DdiFn,
        pfnDispatch: ddi_stub as *const () as DdiFn,
        pfnDispatchIndirect: ddi_stub as *const () as DdiFn,
        pfnSetResourceMinLOD: ddi_stub as *const () as DdiFn,
        pfnCopyStructureCount: ddi_stub as *const () as DdiFn,
        pfnRecycleCommandList: ddi_stub as *const () as DdiFn,
        pfnRecycleCreateCommandList: ddi_stub as *const () as DdiFn,
        pfnRecycleCreateDeferredContext: ddi_stub as *const () as DdiFn,
        pfnRecycleDestroyCommandList: ddi_stub as *const () as DdiFn,
    };
    functions.pfnCheckFormatSupport = check_format_support as *const () as DdiFn;
    functions.pfnCheckMultisampleQualityLevels =
        check_multisample_quality_levels as *const () as DdiFn;
    functions.pfnDestroyDevice = destroy_device as *const () as DdiFn;
    for handler in [
        &mut functions.pfnResourceMap,
        &mut functions.pfnCreateResource,
        &mut functions.pfnOpenResource,
        &mut functions.pfnCreateShaderResourceView,
        &mut functions.pfnCreateRenderTargetView,
        &mut functions.pfnCreateDepthStencilView,
        &mut functions.pfnCreateElementLayout,
        &mut functions.pfnCreateBlendState,
        &mut functions.pfnCreateDepthStencilState,
        &mut functions.pfnCreateRasterizerState,
        &mut functions.pfnCreateVertexShader,
        &mut functions.pfnCreateGeometryShader,
        &mut functions.pfnCreatePixelShader,
        &mut functions.pfnCreateGeometryShaderWithStreamOutput,
        &mut functions.pfnCreateSampler,
        &mut functions.pfnCreateQuery,
        &mut functions.pfnCheckCounter,
        &mut functions.pfnCreateHullShader,
        &mut functions.pfnCreateDomainShader,
        &mut functions.pfnCreateDeferredContext,
        &mut functions.pfnCreateCommandList,
        &mut functions.pfnCreateComputeShader,
        &mut functions.pfnCreateUnorderedAccessView,
    ] {
        *handler = ddi_unsupported as *const () as DdiFn;
    }
    functions
}

pub(crate) unsafe extern "system" fn calc_private_device_size(
    _adapter: HAdapter,
    _args: *const D3D10DdiArgCalcPrivateDeviceSize,
) -> usize {
    0
}

pub(crate) unsafe extern "system" fn create_device(
    adapter: HAdapter,
    args: *mut D3D10DdiArgCreateDevice,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| unsafe {
        create_device_inner(adapter, args)
    }))
    .unwrap_or(E_FAIL)
}

unsafe fn create_device_inner(adapter: HAdapter, args: *mut D3D10DdiArgCreateDevice) -> i32 {
    let Some(args) = (unsafe { args.as_mut() }) else {
        return E_FAIL;
    };
    if args.pDeviceFuncs.is_null()
        || args.DXGIBaseDDI.pDXGIFunctions.is_null()
        || args.hDrvDevice.is_null()
    {
        return E_FAIL;
    }
    // The runtime supplies hDrvDevice as an opaque handle; this scaffold stores no per-device state.
    let _ = adapter;
    unsafe { args.pDeviceFuncs.write(make_device_functions()) };
    unsafe { crate::dxgi::fill_dxgi13(args.DXGIBaseDDI.pDXGIFunctions.cast()) };
    S_OK
}

pub(crate) unsafe extern "system" fn destroy_device(device: HDevice) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let _ = device;
    }));
}

pub(crate) unsafe extern "system" fn check_format_support(
    _device: HDevice,
    format: u32,
    support: *mut u32,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| unsafe {
        if support.is_null() {
            return E_FAIL;
        }
        let value = match format {
            DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_R8G8B8A8_UNORM => {
                FORMAT_SUPPORT_TEXTURE2D
                    | FORMAT_SUPPORT_SHADER_SAMPLE
                    | FORMAT_SUPPORT_RENDER_TARGET
                    | FORMAT_SUPPORT_BLENDABLE
            }
            _ => return DXGI_ERROR_UNSUPPORTED,
        };
        support.write_unaligned(value);
        S_OK
    }))
    .unwrap_or(E_FAIL)
}

pub(crate) unsafe extern "system" fn check_multisample_quality_levels(
    _device: HDevice,
    format: u32,
    sample_count: u32,
    quality_levels: *mut u32,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| unsafe {
        if quality_levels.is_null() {
            return E_FAIL;
        }
        if !matches!(
            format,
            DXGI_FORMAT_B8G8R8A8_UNORM | DXGI_FORMAT_R8G8B8A8_UNORM
        ) {
            quality_levels.write_unaligned(0);
            return DXGI_ERROR_UNSUPPORTED;
        }
        quality_levels.write_unaligned(u32::from(sample_count == 1));
        S_OK
    }))
    .unwrap_or(E_FAIL)
}
