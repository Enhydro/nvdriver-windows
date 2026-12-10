use crate::abi::*;
use core::ffi::c_void;
use core::sync::atomic::{AtomicUsize, Ordering};
use std::panic::{catch_unwind, AssertUnwindSafe};

static NEXT_ADAPTER_HANDLE: AtomicUsize = AtomicUsize::new(1);

static ADAPTER_FUNCS: D3D10_2DdiAdapterFuncs = D3D10_2DdiAdapterFuncs {
    pfnCalcPrivateDeviceSize: Some(crate::device::calc_private_device_size),
    pfnCreateDevice: Some(crate::device::create_device),
    pfnCloseAdapter: Some(close_adapter),
    pfnGetSupportedVersions: Some(get_supported_versions),
    pfnGetCaps: Some(get_caps),
};

pub(crate) unsafe fn open_adapter(args: *mut D3D10DdiArgOpenAdapter) -> i32 {
    catch_unwind(AssertUnwindSafe(|| unsafe { open_adapter_inner(args) })).unwrap_or(E_FAIL)
}

unsafe fn open_adapter_inner(args: *mut D3D10DdiArgOpenAdapter) -> i32 {
    let Some(args) = (unsafe { args.as_mut() }) else {
        return E_FAIL;
    };
    if args.pAdapterFuncs_2.is_null() {
        return E_FAIL;
    }
    let _ = args.hRTAdapter;
    let handle = NEXT_ADAPTER_HANDLE.fetch_add(1, Ordering::Relaxed).max(1);
    args.hAdapter = handle as *mut c_void;
    unsafe { args.pAdapterFuncs_2.write(ADAPTER_FUNCS) };
    S_OK
}

unsafe extern "system" fn close_adapter(adapter: HAdapter) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let _ = adapter;
    }));
}

unsafe extern "system" fn get_supported_versions(
    _adapter: HAdapter,
    entry_count: *mut u32,
    versions: *mut u64,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| unsafe {
        if entry_count.is_null() {
            return E_FAIL;
        }
        let capacity = entry_count.read_unaligned() as usize;
        let supported = [
            D3D11_0_DDI_SUPPORTED,
            D3D10_1_DDI_SUPPORTED,
            D3D10_0_DDI_SUPPORTED,
        ];
        if versions.is_null() {
            entry_count.write_unaligned(supported.len() as u32);
            return S_OK;
        }
        if capacity < supported.len() {
            entry_count.write_unaligned(supported.len() as u32);
            return E_OUTOFMEMORY;
        }
        let count = supported.len();
        for (index, version) in supported.iter().take(count).enumerate() {
            versions.add(index).write_unaligned(*version);
        }
        entry_count.write_unaligned(count as u32);
        S_OK
    }))
    .unwrap_or(E_FAIL)
}

unsafe extern "system" fn get_caps(_adapter: HAdapter, args: *const D3D10_2DdiArgGetCaps) -> i32 {
    catch_unwind(AssertUnwindSafe(|| unsafe {
        let Some(args) = args.as_ref() else {
            return E_FAIL;
        };
        if args.pData.is_null() || args.DataSize < core::mem::size_of::<u32>() {
            return E_FAIL;
        }
        let value = match args.Type {
            D3D11DDICAPS_THREADING => 0,
            D3D11DDICAPS_SHADER => 0,
            // FL 10_0, 10_1, and 11_0 are represented by bits 0, 1, and 2.
            D3D11DDICAPS_3DPIPELINESUPPORT => 0b111,
            _ => return DXGI_ERROR_UNSUPPORTED,
        };
        args.pData.cast::<u32>().write_unaligned(value);
        S_OK
    }))
    .unwrap_or(E_FAIL)
}
