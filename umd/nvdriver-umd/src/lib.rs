#![allow(non_snake_case)]

//! Clean-room D3D11 UMD ABI and adapter bootstrap scaffold.
//!
//! The function tables are populated for ABI/lifecycle experimentation. Most rendering and
//! resource operations deliberately return `E_NOTIMPL` or perform no state work; this DLL is
//! not yet a usable renderer. The optional WARP delegation feature is the runtime experiment.

pub mod abi;
pub mod cmdstream;
mod ddi_state;
pub mod dxbc;
pub mod logic;
pub mod refexec;
pub mod shader_vm;
pub mod state;
pub mod surface;
pub mod video_processor;
// With `warp-delegate` on Windows the baseline adapter/device tables are bypassed by `OpenAdapter10_2`
// (WARP's own tables are returned), so their items are intentionally unreferenced in that build.
#[cfg_attr(all(windows, feature = "warp-delegate"), allow(dead_code))]
mod adapter;
#[cfg_attr(all(windows, feature = "warp-delegate"), allow(dead_code))]
mod device;
#[cfg_attr(all(windows, feature = "warp-delegate"), allow(dead_code))]
mod dxgi;

#[cfg(all(windows, feature = "warp-delegate"))]
mod warp_delegate;

use abi::D3D10DdiArgOpenAdapter;

/// The sole standard D3D11 UMD export.
///
/// # Safety
/// `args` must point to a writable `D3D10DDIARG_OPENADAPTER` supplied by the D3D runtime,
/// and every non-null pointer it contains must remain valid for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn OpenAdapter10_2(args: *mut D3D10DdiArgOpenAdapter) -> i32 {
    #[cfg(all(windows, feature = "warp-delegate"))]
    unsafe {
        warp_delegate::open_adapter(args)
    }
    #[cfg(not(all(windows, feature = "warp-delegate")))]
    unsafe {
        adapter::open_adapter(args)
    }
}

// Exercises the baseline tables; under Windows + `warp-delegate` `OpenAdapter10_2` loads the real WARP DLL instead.
#[cfg(all(test, not(all(windows, feature = "warp-delegate"))))]
mod tests {
    use super::*;
    use crate::abi::{D3D10DdiArgCalcPrivateDeviceSize, D3D10_2DdiAdapterFuncs};
    use core::ffi::c_void;

    #[test]
    fn adapter_device_mock_lifecycle_populates_all_tables() {
        let mut functions = D3D10_2DdiAdapterFuncs {
            pfnCalcPrivateDeviceSize: None,
            pfnCreateDevice: None,
            pfnCloseAdapter: None,
            pfnGetSupportedVersions: None,
            pfnGetCaps: None,
        };
        let mut args = D3D10DdiArgOpenAdapter {
            hRTAdapter: core::ptr::dangling_mut::<c_void>(),
            hAdapter: core::ptr::null_mut(),
            Interface: 0x000B000A,
            Version: 0x000B000A,
            pAdapterCallbacks: core::ptr::null(),
            pAdapterFuncs_2: &mut functions,
        };
        assert_eq!(unsafe { OpenAdapter10_2(&mut args) }, abi::S_OK);
        assert!(!args.hAdapter.is_null());
        let supported = functions.pfnGetSupportedVersions.unwrap();
        let mut count = 3u32;
        let mut versions = [0u64; 3];
        assert_eq!(
            unsafe { supported(args.hAdapter, &mut count, versions.as_mut_ptr()) },
            abi::S_OK
        );
        assert_eq!(count, 3);
        assert_eq!(
            versions,
            [
                abi::D3D11_0_DDI_SUPPORTED,
                abi::D3D10_1_DDI_SUPPORTED,
                abi::D3D10_0_DDI_SUPPORTED
            ]
        );

        let get_caps = functions.pfnGetCaps.unwrap();
        let mut cap_out = 0u32;
        for (ty, expected) in [(128, 0), (129, 0), (130, 7)] {
            let cap = abi::D3D10_2DdiArgGetCaps {
                Type: ty,
                _padding: 0,
                pInfo: core::ptr::null(),
                pData: (&mut cap_out as *mut u32).cast(),
                DataSize: 4,
            };
            assert_eq!(unsafe { get_caps(args.hAdapter, &cap) }, abi::S_OK);
            assert_eq!(cap_out, expected);
        }
        let unknown = abi::D3D10_2DdiArgGetCaps {
            Type: 999,
            _padding: 0,
            pInfo: core::ptr::null(),
            pData: (&mut cap_out as *mut u32).cast(),
            DataSize: 4,
        };
        assert_eq!(
            unsafe { get_caps(args.hAdapter, &unknown) },
            abi::DXGI_ERROR_UNSUPPORTED
        );

        let calc = functions.pfnCalcPrivateDeviceSize.unwrap();
        let calc_args = D3D10DdiArgCalcPrivateDeviceSize {
            Interface: 0x000B000A,
            Version: 0x000B000A,
            Flags: 0,
        };
        assert_eq!(
            unsafe { calc(args.hAdapter, &calc_args) },
            logic::device_private_bytes()
        );
        assert_eq!(logic::device_private_bytes() % 16, 0);

        let mut dev_funcs = core::mem::MaybeUninit::<abi::D3D11DdiDeviceFuncs>::uninit();
        let mut dxgi_funcs: [abi::DdiFn; 18] = [core::ptr::null(); 18];
        let device_handle = core::ptr::dangling_mut::<c_void>();
        let mut create = abi::D3D10DdiArgCreateDevice {
            hRTDevice: core::ptr::dangling_mut::<c_void>(),
            Interface: 0x000B000A,
            Version: 0x000B000A,
            pKTCallbacks: core::ptr::null(),
            pDeviceFuncs: dev_funcs.as_mut_ptr(),
            hDrvDevice: device_handle,
            DXGIBaseDDI: abi::DxgiDdiBaseArgs {
                pDXGIBaseCallbacks: core::ptr::null(),
                pDXGIFunctions: dxgi_funcs.as_mut_ptr().cast(),
            },
            hRTCoreLayer: core::ptr::null_mut(),
            pUMCallbacks: core::ptr::null(),
            Flags: 0,
            ppfnRetrieveSubObject: core::ptr::null_mut(),
        };
        let create_device = functions.pfnCreateDevice.unwrap();
        assert_eq!(
            unsafe { create_device(args.hAdapter, &mut create) },
            abi::S_OK
        );
        assert!(!device_handle.is_null());
        let device_table = unsafe { dev_funcs.assume_init() };
        assert!(device::all_device_slots_present(&device_table));
        assert!(dxgi_funcs.iter().all(|pointer| !pointer.is_null()));
        for format in [28, 87, 91] {
            assert_eq!(
                unsafe { device::check_format_support(device_handle, format, &mut cap_out) },
                abi::S_OK
            );
            assert_ne!(cap_out & logic::FORMAT_TEXTURE2D, 0);
            assert_ne!(cap_out & logic::FORMAT_RENDER_TARGET, 0);
            assert_ne!(cap_out & logic::FORMAT_DISPLAY, 0);
        }
        assert_eq!(
            unsafe { device::check_format_support(device_handle, 2, &mut cap_out) },
            abi::DXGI_ERROR_UNSUPPORTED
        );
        assert_eq!(
            unsafe { device::check_format_support(device_handle, 999, &mut cap_out) },
            abi::E_FAIL
        );
        assert_eq!(
            unsafe { device::calc_private_resource_size(device_handle, core::ptr::null()) },
            logic::resource_private_bytes()
        );
        unsafe { device::destroy_device(device_handle) };
        unsafe { functions.pfnCloseAdapter.unwrap()(args.hAdapter) };
    }

    #[test]
    fn panic_guards_actually_catch() {
        // Regression guard for the panic=unwind profile: FFI entry
        // points wrap their bodies in catch_unwind and return E_FAIL
        // on Err. Under panic = "abort" this probe would abort the
        // test binary instead of being observed as Err here.
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            panic!("injected probe panic");
        }));
        assert!(caught.is_err());
    }
}
