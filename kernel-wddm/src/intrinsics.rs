//! Minimal `#![no_std]` kernel memory intrinsics (`memcpy`, `memmove`, `memset`, `memcmp`).
//!
//! Matches `nvdriver`'s rule of zero external `memcpy`/`memset`/`memmove` CRT imports.
//! Volatile byte operations prevent LLVM from folding these bodies back into recursive calls.

use core::ffi::c_void;

#[unsafe(no_mangle)]
unsafe extern "C" fn memcpy(dst: *mut c_void, src: *const c_void, n: usize) -> *mut c_void {
    let dst_b = dst.cast::<u8>();
    let src_b = src.cast::<u8>();
    let mut i = 0;
    while i < n {
        // SAFETY: index stays within the caller-provided n-byte buffers per the C intrinsic contract
        unsafe {
            let b = core::ptr::read_volatile(src_b.add(i));
            core::ptr::write_volatile(dst_b.add(i), b);
        }
        i += 1;
    }
    dst
}

#[unsafe(no_mangle)]
unsafe extern "C" fn memmove(dst: *mut c_void, src: *const c_void, n: usize) -> *mut c_void {
    let dst_b = dst.cast::<u8>();
    let src_b = src.cast::<u8>();
    if (dst_b as usize) <= (src_b as usize) {
        let mut i = 0;
        while i < n {
            // SAFETY: index stays within the caller-provided n-byte buffers per the C intrinsic contract
            unsafe {
                let b = core::ptr::read_volatile(src_b.add(i));
                core::ptr::write_volatile(dst_b.add(i), b);
            }
            i += 1;
        }
    } else {
        let mut i = n;
        while i > 0 {
            i -= 1;
            // SAFETY: index stays within the caller-provided n-byte buffers per the C intrinsic contract
            unsafe {
                let b = core::ptr::read_volatile(src_b.add(i));
                core::ptr::write_volatile(dst_b.add(i), b);
            }
        }
    }
    dst
}

#[unsafe(no_mangle)]
unsafe extern "C" fn memset(dst: *mut c_void, val: i32, n: usize) -> *mut c_void {
    let dst_b = dst.cast::<u8>();
    let byte = val as u8;
    let mut i = 0;
    while i < n {
        // SAFETY: index stays within the caller-provided n-byte buffers per the C intrinsic contract
        unsafe {
            core::ptr::write_volatile(dst_b.add(i), byte);
        }
        i += 1;
    }
    dst
}

#[unsafe(no_mangle)]
unsafe extern "C" fn memcmp(a: *const c_void, b: *const c_void, n: usize) -> i32 {
    let a_b = a.cast::<u8>();
    let b_b = b.cast::<u8>();
    let mut i = 0;
    while i < n {
        // SAFETY: index stays within the caller-provided n-byte buffers per the C intrinsic contract
        let x = unsafe { core::ptr::read_volatile(a_b.add(i)) };
        // SAFETY: index stays within the caller-provided n-byte buffers per the C intrinsic contract
        let y = unsafe { core::ptr::read_volatile(b_b.add(i)) };
        if x != y {
            return i32::from(x) - i32::from(y);
        }
        i += 1;
    }
    0
}
