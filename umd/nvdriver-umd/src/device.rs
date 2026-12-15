use crate::abi::*;
use crate::logic::{self, FormatQuery, MsaaQuery};
use std::panic::{catch_unwind, AssertUnwindSafe};

macro_rules! calc_bytes {
    ($fn_name:ident, $bytes:path) => {
        pub(crate) unsafe extern "system" fn $fn_name(
            _device: HDevice,
            _args: *const core::ffi::c_void,
        ) -> usize {
            let _ = (_device, _args);
            $bytes()
        }
    };
}

unsafe extern "system" fn ddi_stub() -> usize {
    0
}

/// `RecycleCreateCommandList` (slot 147) and `RecycleCreateDeferredContext`
/// (slot 148) return `HRESULT`; the public pages for
/// `PFND3D11DDI_RECYCLECREATECOMMANDLIST` and
/// `PFND3D11DDI_RECYCLECREATEDEFERREDCONTEXT` list only `S_OK` (created) and
/// `E_OUTOFMEMORY` (could not allocate required memory). This UMD creates no
/// command list or deferred context, so `S_OK` (the old `ddi_stub` 0) would be
/// fake success. `E_OUTOFMEMORY` is the documented failure for "cannot create".
unsafe extern "system" fn recycle_create_unsupported() -> i32 {
    E_OUTOFMEMORY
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
    functions.pfnCheckCounterInfo = check_counter_info as *const () as DdiFn;
    functions.pfnCheckCounter = check_counter as *const () as DdiFn;
    functions.pfnDestroyDevice = destroy_device as *const () as DdiFn;
    functions.pfnCalcPrivateResourceSize = calc_private_resource_size as *const () as DdiFn;
    functions.pfnCalcPrivateOpenedResourceSize =
        calc_private_opened_resource_size as *const () as DdiFn;
    functions.pfnCalcPrivateShaderResourceViewSize =
        calc_private_shader_resource_view_size as *const () as DdiFn;
    functions.pfnCalcPrivateRenderTargetViewSize =
        calc_private_render_target_view_size as *const () as DdiFn;
    functions.pfnCalcPrivateDepthStencilViewSize =
        calc_private_depth_stencil_view_size as *const () as DdiFn;
    functions.pfnCalcPrivateElementLayoutSize =
        calc_private_element_layout_size as *const () as DdiFn;
    functions.pfnCalcPrivateBlendStateSize = calc_private_blend_state_size as *const () as DdiFn;
    functions.pfnCalcPrivateDepthStencilStateSize =
        calc_private_depth_stencil_state_size as *const () as DdiFn;
    functions.pfnCalcPrivateRasterizerStateSize =
        calc_private_rasterizer_state_size as *const () as DdiFn;
    functions.pfnCalcPrivateShaderSize = calc_private_shader_size as *const () as DdiFn;
    functions.pfnCalcPrivateGeometryShaderWithStreamOutput =
        calc_private_geometry_shader_with_stream_output as *const () as DdiFn;
    functions.pfnCalcPrivateSamplerSize = calc_private_sampler_size as *const () as DdiFn;
    functions.pfnCalcPrivateQuerySize = calc_private_query_size as *const () as DdiFn;
    functions.pfnCalcPrivateDeferredContextSize =
        calc_private_deferred_context_size as *const () as DdiFn;
    functions.pfnCalcPrivateCommandListSize = calc_private_command_list_size as *const () as DdiFn;
    functions.pfnCalcPrivateTessellationShaderSize =
        calc_private_tessellation_shader_size as *const () as DdiFn;
    functions.pfnCalcPrivateUnorderedAccessViewSize =
        calc_private_unordered_access_view_size as *const () as DdiFn;
    functions.pfnCreateResource = create_resource as *const () as DdiFn;
    functions.pfnSetViewports = crate::ddi_state::set_viewports as *const () as DdiFn;
    functions.pfnSetScissorRects = crate::ddi_state::set_scissor_rects as *const () as DdiFn;
    functions.pfnSetRenderTargets = crate::ddi_state::set_render_targets as *const () as DdiFn;
    functions.pfnIaSetTopology = crate::ddi_state::set_topology as *const () as DdiFn;
    functions.pfnIaSetIndexBuffer = crate::ddi_state::set_index_buffer as *const () as DdiFn;
    functions.pfnIaSetVertexBuffers = crate::ddi_state::set_vertex_buffers as *const () as DdiFn;
    functions.pfnDraw = crate::ddi_state::draw as *const () as DdiFn;
    functions.pfnDrawIndexed = crate::ddi_state::draw_indexed as *const () as DdiFn;
    functions.pfnVsSetConstantBuffers =
        crate::ddi_state::vs_set_constant_buffers as *const () as DdiFn;
    functions.pfnHsSetConstantBuffers =
        crate::ddi_state::hs_set_constant_buffers as *const () as DdiFn;
    functions.pfnDsSetConstantBuffers =
        crate::ddi_state::ds_set_constant_buffers as *const () as DdiFn;
    functions.pfnGsSetConstantBuffers =
        crate::ddi_state::gs_set_constant_buffers as *const () as DdiFn;
    functions.pfnPsSetConstantBuffers =
        crate::ddi_state::ps_set_constant_buffers as *const () as DdiFn;
    functions.pfnCsSetConstantBuffers =
        crate::ddi_state::cs_set_constant_buffers as *const () as DdiFn;
    functions.pfnVsSetShaderResources =
        crate::ddi_state::vs_set_shader_resources as *const () as DdiFn;
    functions.pfnPsSetShaderResources =
        crate::ddi_state::ps_set_shader_resources as *const () as DdiFn;
    functions.pfnVsSetSamplers = crate::ddi_state::vs_set_samplers as *const () as DdiFn;
    functions.pfnPsSetSamplers = crate::ddi_state::ps_set_samplers as *const () as DdiFn;
    functions.pfnDestroyBlendState = crate::ddi_state::destroy_blend_state as *const () as DdiFn;
    functions.pfnDestroyDepthStencilState =
        crate::ddi_state::destroy_depth_stencil_state as *const () as DdiFn;
    functions.pfnDestroyRasterizerState =
        crate::ddi_state::destroy_rasterizer_state as *const () as DdiFn;
    functions.pfnDestroySampler = crate::ddi_state::destroy_sampler_state as *const () as DdiFn;
    functions.pfnDestroyElementLayout =
        crate::ddi_state::destroy_element_layout as *const () as DdiFn;
    functions.pfnDestroyQuery = crate::ddi_state::destroy_query_state as *const () as DdiFn;
    functions.pfnQueryEnd = crate::ddi_state::query_end as *const () as DdiFn;
    functions.pfnQueryBegin = crate::ddi_state::query_begin as *const () as DdiFn;
    functions.pfnQueryGetData = crate::ddi_state::query_get_data as *const () as DdiFn;
    functions.pfnResourceIsStagingBusy =
        crate::ddi_state::resource_is_staging_busy as *const () as DdiFn;
    functions.pfnRecycleCreateCommandList = recycle_create_unsupported as *const () as DdiFn;
    functions.pfnRecycleCreateDeferredContext = recycle_create_unsupported as *const () as DdiFn;
    // VOID creation/open slots: not implemented, but no longer silent — each
    // reports E_OUTOFMEMORY via pfnSetErrorCb (see ddi_state::create_unsupported).
    for handler in [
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
        &mut functions.pfnCreateHullShader,
        &mut functions.pfnCreateDomainShader,
        &mut functions.pfnCreateDeferredContext,
        &mut functions.pfnCreateCommandList,
        &mut functions.pfnCreateComputeShader,
        &mut functions.pfnCreateUnorderedAccessView,
    ] {
        *handler = crate::ddi_state::create_unsupported as *const () as DdiFn;
    }
    // VOID map slots: nothing is mapped and the output struct stays
    // unwritten, so report instead of silently succeeding.
    for handler in [
        &mut functions.pfnDynamicIABufferMapNoOverwrite,
        &mut functions.pfnDynamicConstantBufferMapDiscard,
        &mut functions.pfnDynamicIABufferMapDiscard,
        &mut functions.pfnDynamicResourceMapDiscard,
        &mut functions.pfnStagingResourceMap,
        &mut functions.pfnResourceMap,
    ] {
        *handler = crate::ddi_state::map_unsupported as *const () as DdiFn;
    }
    // VOID copy/clear slots: no bytes move, so report instead of dropping work.
    for handler in [
        &mut functions.pfnDefaultConstantBufferUpdateSubresourceUP,
        &mut functions.pfnResourceCopyRegion,
        &mut functions.pfnResourceUpdateSubresourceUP,
        &mut functions.pfnGenMips,
        &mut functions.pfnResourceCopy,
        &mut functions.pfnResourceResolveSubresource,
        &mut functions.pfnResourceConvert,
        &mut functions.pfnResourceConvertRegion,
        &mut functions.pfnClearRenderTargetView,
        &mut functions.pfnClearDepthStencilView,
        &mut functions.pfnClearUnorderedAccessViewUint,
        &mut functions.pfnClearUnorderedAccessViewFloat,
        &mut functions.pfnCopyStructureCount,
    ] {
        *handler = crate::ddi_state::copy_unsupported as *const () as DdiFn;
    }
    // VOID draw/dispatch slots not wired to recording: report instead of
    // silently succeeding.
    for handler in [
        &mut functions.pfnDrawIndexedInstanced,
        &mut functions.pfnDrawInstanced,
        &mut functions.pfnDrawAuto,
        &mut functions.pfnDrawIndexedInstancedIndirect,
        &mut functions.pfnDrawInstancedIndirect,
        &mut functions.pfnDispatch,
        &mut functions.pfnDispatchIndirect,
    ] {
        *handler = crate::ddi_state::draw_unsupported as *const () as DdiFn;
    }
    functions
}

pub(crate) unsafe extern "system" fn calc_private_device_size(
    _adapter: HAdapter,
    _args: *const D3D10DdiArgCalcPrivateDeviceSize,
) -> usize {
    logic::device_private_bytes()
}

calc_bytes!(calc_private_resource_size, logic::resource_private_bytes);
calc_bytes!(
    calc_private_opened_resource_size,
    logic::opened_resource_private_bytes
);
calc_bytes!(
    calc_private_shader_resource_view_size,
    logic::shader_resource_view_private_bytes
);
calc_bytes!(
    calc_private_render_target_view_size,
    logic::render_target_view_private_bytes
);
calc_bytes!(
    calc_private_depth_stencil_view_size,
    logic::depth_stencil_view_private_bytes
);
calc_bytes!(
    calc_private_element_layout_size,
    logic::element_layout_private_bytes
);
calc_bytes!(
    calc_private_blend_state_size,
    logic::blend_state_private_bytes
);
calc_bytes!(
    calc_private_depth_stencil_state_size,
    logic::depth_stencil_state_private_bytes
);
calc_bytes!(
    calc_private_rasterizer_state_size,
    logic::rasterizer_state_private_bytes
);
calc_bytes!(calc_private_shader_size, logic::shader_private_bytes);
calc_bytes!(
    calc_private_geometry_shader_with_stream_output,
    logic::geometry_shader_stream_out_private_bytes
);
calc_bytes!(calc_private_sampler_size, logic::sampler_private_bytes);
calc_bytes!(calc_private_query_size, logic::query_private_bytes);
calc_bytes!(
    calc_private_deferred_context_size,
    logic::deferred_context_private_bytes
);
calc_bytes!(
    calc_private_command_list_size,
    logic::command_list_private_bytes
);
calc_bytes!(
    calc_private_tessellation_shader_size,
    logic::tessellation_shader_private_bytes
);
calc_bytes!(
    calc_private_unordered_access_view_size,
    logic::unordered_access_view_private_bytes
);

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
    let _ = adapter;
    // Store the runtime callback table + core-layer handle so VOID DDI slots
    // can report failures via pfnSetErrorCb (slot 0 read at call time).
    if crate::ddi_state::register_with_callbacks(
        args.hDrvDevice,
        args.pUMCallbacks,
        args.hRTCoreLayer,
    ) != S_OK
    {
        return E_FAIL;
    }
    unsafe { args.pDeviceFuncs.write(make_device_functions()) };
    unsafe { crate::dxgi::fill_dxgi13(args.DXGIBaseDDI.pDXGIFunctions.cast()) };
    S_OK
}

pub(crate) unsafe extern "system" fn destroy_device(device: HDevice) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        crate::ddi_state::unregister(device);
    }));
}

pub(crate) unsafe extern "system" fn check_counter_info(
    _device: HDevice,
    info: *mut logic::CounterInfo,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
        if !info.is_null() {
            info.write_unaligned(logic::counter_info());
        }
    }));
}

pub(crate) unsafe extern "system" fn check_counter(_device: HDevice) -> i32 {
    logic::check_counter_hresult()
}

/// Parse `D3D11DDIARG_CREATERESOURCE` and validate the fields that live in that struct.
/// A passing header still returns `E_NOTIMPL`: this entry does not create a resource.
/// The real prototype is VOID, so every outcome is also reported through
/// `pfnSetErrorCb`: validation failures report their own HRESULT, and a valid
/// but unimplemented creation reports `DXGI_ERROR_UNSUPPORTED` (the public
/// `PFND3D11DDI_CREATERESOURCE` page names it as an allowed `SetErrorCb` code
/// alongside `E_OUTOFMEMORY`/`D3DDDIERR_DEVICEREMOVED`). Creation is the
/// documented-code exception to the intended-critical `E_NOTIMPL` policy for
/// map/copy/draw — see `SET_ERROR_*` in `ddi_state.rs` and the policy table
/// in `docs/UMD_STATE_TRACKER.md`.
pub(crate) unsafe extern "system" fn create_resource(
    device: HDevice,
    args: *const D3D11DdiArgCreateResource,
    _resource: *mut core::ffi::c_void,
    _runtime_resource: *mut core::ffi::c_void,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(args) = (unsafe { args.as_ref() }) else {
            crate::ddi_state::report_error(device, E_INVALIDARG);
            return E_INVALIDARG;
        };
        let status = logic::validate_create_resource_header(&logic::CreateResourceHeader {
            dimension: args.ResourceDimension,
            format: args.Format,
            bind_flags: args.BindFlags,
            mip_levels: args.MipLevels,
            array_size: args.ArraySize,
            sample_count: args.SampleDesc.Count,
            mip_info_present: !args.pMipInfoList.is_null(),
        });
        if status != S_OK {
            crate::ddi_state::report_error(device, status);
            return status;
        }
        crate::ddi_state::report_error(device, DXGI_ERROR_UNSUPPORTED);
        E_NOTIMPL
    }))
    .unwrap_or(E_FAIL)
}

pub(crate) unsafe extern "system" fn check_format_support(
    _device: HDevice,
    format: u32,
    support: *mut u32,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| unsafe {
        if support.is_null() {
            return E_INVALIDARG;
        }
        match logic::query_format(format) {
            FormatQuery::Supported(caps) => {
                support.write_unaligned(caps.mask);
                S_OK
            }
            FormatQuery::Unsupported => DXGI_ERROR_UNSUPPORTED,
            FormatQuery::DoesNotExist => E_FAIL,
        }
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
            return E_INVALIDARG;
        }
        match logic::multisample_quality_levels(format, sample_count) {
            MsaaQuery::Levels(levels) => {
                quality_levels.write_unaligned(levels);
                S_OK
            }
            MsaaQuery::FormatDoesNotExist => {
                quality_levels.write_unaligned(0);
                E_INVALIDARG
            }
        }
    }))
    .unwrap_or(E_FAIL)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::{
        BIND_RENDER_TARGET, BIND_SHADER_RESOURCE, DDI_BIND_PRESENT, DDI_RESOURCE_TEXTURE2D,
    };

    fn swapchain_args() -> D3D11DdiArgCreateResource {
        D3D11DdiArgCreateResource {
            pMipInfoList: core::ptr::dangling(),
            pInitialDataUP: core::ptr::null(),
            ResourceDimension: DDI_RESOURCE_TEXTURE2D,
            Usage: 0,
            BindFlags: BIND_RENDER_TARGET | BIND_SHADER_RESOURCE | DDI_BIND_PRESENT,
            MapFlags: 0,
            MiscFlags: 0,
            Format: 87,
            SampleDesc: DxgiSampleDesc {
                Count: 1,
                Quality: 0,
            },
            MipLevels: 1,
            ArraySize: 1,
            pPrimaryDesc: core::ptr::null_mut(),
            ByteStride: 0,
            DecoderBufferType: 0,
            TextureLayout: 0,
        }
    }

    #[test]
    fn recycle_create_slots_fail_honestly_instead_of_fake_s_ok() {
        // Documented returns are only S_OK/E_OUTOFMEMORY; nothing is created,
        // so both slots must report the documented failure, never S_OK (0).
        assert_eq!(unsafe { recycle_create_unsupported() }, E_OUTOFMEMORY);
        assert_ne!(unsafe { recycle_create_unsupported() }, S_OK);
        let functions = make_device_functions();
        assert_eq!(
            functions.pfnRecycleCreateCommandList,
            recycle_create_unsupported as *const () as DdiFn
        );
        assert_eq!(
            functions.pfnRecycleCreateDeferredContext,
            recycle_create_unsupported as *const () as DdiFn
        );
        assert_ne!(
            functions.pfnRecycleCreateCommandList,
            ddi_stub as *const () as DdiFn
        );
        assert_ne!(
            functions.pfnRecycleCreateDeferredContext,
            ddi_stub as *const () as DdiFn
        );
    }

    #[test]
    fn creation_slots_point_at_reporting_stub() {
        // Every VOID creation/open slot must report via pfnSetErrorCb
        // (create_unsupported), not silently succeed via ddi_stub or the
        // eax-only ddi_unsupported.
        let functions = make_device_functions();
        let reporting = crate::ddi_state::create_unsupported as *const () as DdiFn;
        for slot in [
            functions.pfnOpenResource,
            functions.pfnCreateShaderResourceView,
            functions.pfnCreateRenderTargetView,
            functions.pfnCreateDepthStencilView,
            functions.pfnCreateElementLayout,
            functions.pfnCreateBlendState,
            functions.pfnCreateDepthStencilState,
            functions.pfnCreateRasterizerState,
            functions.pfnCreateVertexShader,
            functions.pfnCreateGeometryShader,
            functions.pfnCreatePixelShader,
            functions.pfnCreateGeometryShaderWithStreamOutput,
            functions.pfnCreateSampler,
            functions.pfnCreateQuery,
            functions.pfnCreateHullShader,
            functions.pfnCreateDomainShader,
            functions.pfnCreateDeferredContext,
            functions.pfnCreateCommandList,
            functions.pfnCreateComputeShader,
            functions.pfnCreateUnorderedAccessView,
        ] {
            assert_eq!(slot, reporting);
            assert_ne!(slot, ddi_stub as *const () as DdiFn);
        }
    }

    #[test]
    fn create_resource_parses_measured_struct_then_returns_not_implemented() {
        let args = swapchain_args();
        assert_eq!(
            unsafe {
                create_resource(
                    core::ptr::null_mut(),
                    &args,
                    core::ptr::null_mut(),
                    core::ptr::null_mut(),
                )
            },
            E_NOTIMPL
        );
        assert_eq!(
            unsafe {
                create_resource(
                    core::ptr::null_mut(),
                    core::ptr::null(),
                    core::ptr::null_mut(),
                    core::ptr::null_mut(),
                )
            },
            E_INVALIDARG
        );
        let mut bad = args;
        bad.Format = 2;
        assert_eq!(
            unsafe {
                create_resource(
                    core::ptr::null_mut(),
                    &bad,
                    core::ptr::null_mut(),
                    core::ptr::null_mut(),
                )
            },
            DXGI_ERROR_UNSUPPORTED
        );
    }

    #[test]
    fn map_copy_draw_slots_point_at_reporting_stubs() {
        let functions = make_device_functions();
        let map = crate::ddi_state::map_unsupported as *const () as DdiFn;
        let copy = crate::ddi_state::copy_unsupported as *const () as DdiFn;
        let draw = crate::ddi_state::draw_unsupported as *const () as DdiFn;
        for slot in [
            functions.pfnDynamicIABufferMapNoOverwrite,
            functions.pfnDynamicConstantBufferMapDiscard,
            functions.pfnDynamicIABufferMapDiscard,
            functions.pfnDynamicResourceMapDiscard,
            functions.pfnStagingResourceMap,
            functions.pfnResourceMap,
        ] {
            assert_eq!(slot, map);
        }
        for slot in [
            functions.pfnDefaultConstantBufferUpdateSubresourceUP,
            functions.pfnResourceCopyRegion,
            functions.pfnResourceUpdateSubresourceUP,
            functions.pfnGenMips,
            functions.pfnResourceCopy,
            functions.pfnResourceResolveSubresource,
            functions.pfnResourceConvert,
            functions.pfnResourceConvertRegion,
            functions.pfnClearRenderTargetView,
            functions.pfnClearDepthStencilView,
            functions.pfnClearUnorderedAccessViewUint,
            functions.pfnClearUnorderedAccessViewFloat,
            functions.pfnCopyStructureCount,
        ] {
            assert_eq!(slot, copy);
        }
        for slot in [
            functions.pfnDrawIndexedInstanced,
            functions.pfnDrawInstanced,
            functions.pfnDrawAuto,
            functions.pfnDrawIndexedInstancedIndirect,
            functions.pfnDrawInstancedIndirect,
            functions.pfnDispatch,
            functions.pfnDispatchIndirect,
        ] {
            assert_eq!(slot, draw);
        }
    }

    static CR_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static CR_LAST_HR: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

    unsafe extern "system" fn recording_cr(_core: HCoreLayer, hr: i32) {
        use std::sync::atomic::Ordering;
        CR_CALLS.fetch_add(1, Ordering::SeqCst);
        CR_LAST_HR.store(hr, Ordering::SeqCst);
    }

    #[test]
    fn create_resource_reports_through_set_error_cb() {
        use std::sync::atomic::Ordering;
        // Mutant guard: dropping the report_error call in create_resource
        // leaves CR_CALLS at 0 and turns this test RED.
        CR_CALLS.store(0, Ordering::SeqCst);
        CR_LAST_HR.store(0, Ordering::SeqCst);
        let mut memory = [0u8; 16];
        let device = memory.as_mut_ptr().cast();
        let mut core_memory = [0u8; 16];
        let core = core_memory.as_mut_ptr().cast();
        let callbacks = D3D11DdiCoreLayerCallbacks {
            pfnSetErrorCb: Some(recording_cr),
        };
        // Registry slots are shared with parallel tests: retry briefly.
        let mut status = E_FAIL;
        for _ in 0..10_000 {
            status = crate::ddi_state::register_with_callbacks(device, &callbacks, core);
            if status == S_OK {
                break;
            }
            std::thread::yield_now();
        }
        assert_eq!(status, S_OK);

        let args = swapchain_args();
        assert_eq!(
            unsafe { create_resource(device, &args, core::ptr::null_mut(), core::ptr::null_mut()) },
            E_NOTIMPL
        );
        assert_eq!(CR_CALLS.load(Ordering::SeqCst), 1);
        assert_eq!(CR_LAST_HR.load(Ordering::SeqCst), DXGI_ERROR_UNSUPPORTED);

        let mut bad = args;
        bad.Format = 999;
        assert_eq!(
            unsafe { create_resource(device, &bad, core::ptr::null_mut(), core::ptr::null_mut()) },
            E_INVALIDARG
        );
        assert_eq!(CR_CALLS.load(Ordering::SeqCst), 2);
        assert_eq!(CR_LAST_HR.load(Ordering::SeqCst), E_INVALIDARG);
        crate::ddi_state::unregister(device);
    }
}
