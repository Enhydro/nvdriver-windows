//! `nvdriver_wddm.sys` — 100% pure `#![no_std]` Rust Windows WDDM kernel-mode miniport driver.
//!
//! Windows counterpart to `nvdriver/kernel-open/`, with zero C/C++ driver code.
#![no_std]

pub mod admin;
pub mod display_state;
pub mod dma;
pub mod dxgk;
pub mod firmware;
pub mod flip_program;
pub mod g5b_executor;
pub mod g5b_publish;
pub mod ga10x_frts;
pub mod gate5_rm_codecs;
pub mod gsp_session;
pub mod hw_exec;
mod intrinsics;
pub mod klog;
pub mod nt;
pub mod pci;
pub mod permit_io;
pub mod sync;
pub mod vbios_dump;
pub mod vblank_chain;

use core::panic::PanicInfo;
use dxgk::initialize_miniport_driver;
use nt::{DriverObject, KeBugCheckEx, NtStatusRaw, UnicodeString, NVWIN_PANIC_BUGCHECK};

/// Kernel driver entry point (`IMAGE_SUBSYSTEM_NATIVE`, `/ENTRY:DriverEntry`).
#[unsafe(no_mangle)]
extern "system" fn DriverEntry(
    driver_object: *mut DriverObject,
    registry_path: *const UnicodeString,
) -> NtStatusRaw {
    // SAFETY: the OS loader passes valid DriverObject/registry pointers at DriverEntry; see the entry-point contract
    unsafe { initialize_miniport_driver(driver_object, registry_path) }.raw()
}

#[panic_handler]
fn kernel_panic(info: &PanicInfo<'_>) -> ! {
    let line = info.location().map_or(0usize, |l| l.line() as usize);
    // SAFETY: bugcheck is the terminal panic action; arguments are compile-time constants except the panic line number
    unsafe { KeBugCheckEx(NVWIN_PANIC_BUGCHECK, line, 0, 0, 0) }
}
