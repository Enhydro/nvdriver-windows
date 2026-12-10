use crate::abi::{D3D10DdiArgOpenAdapter, E_FAIL};
use core::ffi::{c_char, c_void};
use core::sync::atomic::{AtomicPtr, Ordering};
use std::panic::{catch_unwind, AssertUnwindSafe};

const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
static WARP_MODULE: AtomicPtr<c_void> = AtomicPtr::new(core::ptr::null_mut());

type OpenAdapterFn = unsafe extern "system" fn(*mut D3D10DdiArgOpenAdapter) -> i32;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
}

pub(crate) unsafe fn open_adapter(args: *mut D3D10DdiArgOpenAdapter) -> i32 {
    catch_unwind(AssertUnwindSafe(|| unsafe { open_adapter_inner(args) })).unwrap_or(E_FAIL)
}

unsafe fn open_adapter_inner(args: *mut D3D10DdiArgOpenAdapter) -> i32 {
    let mut module = WARP_MODULE.load(Ordering::Acquire);
    if module.is_null() {
        const DLL_NAME: [u16; 15] = [
            b'd' as u16,
            b'3' as u16,
            b'd' as u16,
            b'1' as u16,
            b'0' as u16,
            b'w' as u16,
            b'a' as u16,
            b'r' as u16,
            b'p' as u16,
            b'.' as u16,
            b'd' as u16,
            b'l' as u16,
            b'l' as u16,
            0,
            0,
        ];
        module = unsafe {
            LoadLibraryExW(
                DLL_NAME.as_ptr(),
                core::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        if module.is_null() {
            return E_FAIL;
        }
        WARP_MODULE.store(module, Ordering::Release);
    }
    let symbol = unsafe { GetProcAddress(module, c"OpenAdapter10_2".as_ptr()) };
    if symbol.is_null() {
        return E_FAIL;
    }
    // SAFETY: the symbol name is the documented WARP D3D11 UMD entrypoint with this ABI.
    let open: OpenAdapterFn = unsafe { core::mem::transmute(symbol) };
    unsafe { open(args) }
}
