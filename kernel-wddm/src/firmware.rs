//! Clean-room runtime GSP firmware file reader (`ZwCreateFile` / `ZwReadFile`).
//! Firmware blobs (`gsp_ga10x.bin`, `gsp_tu10x.bin`) are loaded at runtime from the
//! local Windows DriverStore and are never bundled into this repository.

use crate::nt::{
    ExAllocatePool2, ExFreePoolWithTag, FileStandardInformation, Handle, IoStatusBlock,
    ObjectAttributes, Pvoid, RtlInitUnicodeString, UnicodeString, ZwClose, ZwCreateFile,
    ZwQueryInformationFile, ZwReadFile, ZwWriteFile, FILE_ATTRIBUTE_NORMAL,
    FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_OVERWRITE_IF, FILE_SHARE_READ,
    FILE_STANDARD_INFORMATION_CLASS, FILE_SYNCHRONOUS_IO_NONALERT, GENERIC_READ, GENERIC_WRITE,
    NVWIN_POOL_TAG, OBJ_CASE_INSENSITIVE, OBJ_KERNEL_HANDLE, POOL_FLAG_NON_PAGED,
};
use nv_win_abi::NtStatus;
use nv_win_core::gpu::chip_arch::ArchFamily;
use nv_win_core::gpu::gsp_boot::driver_store_gsp_filename;

/// Maximum single firmware blob read size (128 MiB guard).
const MAX_FIRMWARE_BYTES: usize = 128 * 1024 * 1024;

pub struct FirmwareBuffer {
    ptr: *mut u8,
    len: usize,
}

impl FirmwareBuffer {
    pub fn as_slice(&self) -> &[u8] {
        if self.ptr.is_null() || self.len == 0 {
            &[]
        } else {
            // SAFETY: ptr/len are this buffer's own pool allocation (null/empty checked immediately above); the slice length is the recorded allocation length
            unsafe { core::slice::from_raw_parts(self.ptr, self.len) }
        }
    }
}

impl Drop for FirmwareBuffer {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: ptr is this buffer's own pool allocation (null-checked immediately above), freed exactly once in Drop (ptr is nulled right after)
            unsafe { ExFreePoolWithTag(self.ptr.cast(), NVWIN_POOL_TAG) };
            self.ptr = core::ptr::null_mut();
            self.len = 0;
        }
    }
}

/// Reads an arbitrary DriverStore firmware file identified by NT path (`\SystemRoot\...` or `\??\...`).
/// # Safety
/// nt_path is a caller-initialized UnicodeString naming the NT path to read; PASSIVE_LEVEL file IO.
pub unsafe fn load_firmware_file(nt_path: &mut UnicodeString) -> Result<FirmwareBuffer, NtStatus> {
    let mut handle: Handle = core::ptr::null_mut();
    let mut iosb = IoStatusBlock::default();
    let mut oa = ObjectAttributes {
        length: core::mem::size_of::<ObjectAttributes>() as u32,
        root_directory: core::ptr::null_mut(),
        object_name: nt_path as *mut UnicodeString,
        attributes: OBJ_CASE_INSENSITIVE | OBJ_KERNEL_HANDLE,
        security_descriptor: core::ptr::null_mut(),
        security_quality_of_service: core::ptr::null_mut(),
    };

    // SAFETY: oa/handle/iosb were initialized immediately above (caller UnicodeString validity per the fn contract); the returned status/handle are checked immediately after
    let st = unsafe {
        ZwCreateFile(
            &mut handle,
            GENERIC_READ,
            &mut oa,
            &mut iosb,
            core::ptr::null(),
            FILE_ATTRIBUTE_NORMAL,
            FILE_SHARE_READ,
            FILE_OPEN,
            FILE_SYNCHRONOUS_IO_NONALERT | FILE_NON_DIRECTORY_FILE,
            core::ptr::null_mut(),
            0,
        )
    };
    if st < 0 {
        return Err(NtStatus(st));
    }

    let mut std_info = FileStandardInformation {
        allocation_size: 0,
        end_of_file: 0,
        number_of_links: 0,
        delete_pending: 0,
        directory: 0,
        _pad: [0; 2],
    };
    // SAFETY: handle comes from the just-succeeded ZwCreateFile immediately above; std_info is stack storage queried with its exact struct size
    let qst = unsafe {
        ZwQueryInformationFile(
            handle,
            &mut iosb,
            (&mut std_info as *mut FileStandardInformation).cast::<core::ffi::c_void>(),
            core::mem::size_of::<FileStandardInformation>() as u32,
            FILE_STANDARD_INFORMATION_CLASS,
        )
    };
    if qst < 0 || std_info.end_of_file <= 0 || (std_info.end_of_file as usize) > MAX_FIRMWARE_BYTES
    {
        // SAFETY: handle comes from the just-succeeded ZwCreateFile above (checked), closed exactly once here
        unsafe { ZwClose(handle) };
        return Err(if qst < 0 {
            NtStatus(qst)
        } else {
            NtStatus::INVALID_PARAMETER
        });
    }

    let total_len = std_info.end_of_file as usize;
    // SAFETY: total_len is the checked end_of_file (<= MAX_FIRMWARE_BYTES enforced immediately above); the result is null-checked immediately below
    let buf: Pvoid = unsafe { ExAllocatePool2(POOL_FLAG_NON_PAGED, total_len, NVWIN_POOL_TAG) };
    if buf.is_null() {
        // SAFETY: handle comes from the just-succeeded ZwCreateFile above (checked), closed exactly once here
        unsafe { ZwClose(handle) };
        return Err(NtStatus::INSUFFICIENT_RESOURCES);
    }

    let offset: i64 = 0;
    // SAFETY: handle is live from ZwCreateFile above and buf is sized total_len; iosb is stack storage
    let rst = unsafe {
        ZwReadFile(
            handle,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            &mut iosb,
            buf,
            total_len as u32,
            &offset,
            core::ptr::null(),
        )
    };
    // SAFETY: handle comes from the just-succeeded ZwCreateFile above (checked), closed exactly once here
    unsafe { ZwClose(handle) };
    if rst < 0 {
        // SAFETY: buf is the pool block allocated immediately above (null-checked), freed exactly once on this failure path
        unsafe { ExFreePoolWithTag(buf, NVWIN_POOL_TAG) };
        return Err(NtStatus(rst));
    }

    Ok(FirmwareBuffer {
        ptr: buf.cast::<u8>(),
        len: iosb.information.min(total_len),
    })
}

/// Loads `\SystemRoot\System32\drivers\<name>` (ASCII, at most 64 bytes) into a pool buffer. PASSIVE_LEVEL.
#[inline(never)]
/// # Safety
/// name is an ASCII DriverStore file name (<= 64 bytes, checked inside); PASSIVE_LEVEL file IO.
pub unsafe fn load_driver_store_named(name: &[u8]) -> Result<FirmwareBuffer, NtStatus> {
    const PREFIX: &[u8] = b"\\SystemRoot\\System32\\drivers\\";
    let mut path = [0u16; 128];
    if PREFIX.len() + name.len() + 1 > path.len() || name.len() > 64 {
        return Err(NtStatus::NOT_SUPPORTED);
    }
    let mut n = 0usize;
    for &b in PREFIX.iter().chain(name.iter()) {
        path[n] = u16::from(b);
        n += 1;
    }
    let mut us = UnicodeString::empty();
    // SAFETY: path is the zero-initialized stack buffer filled and length-checked immediately above, null-terminated by construction
    unsafe { RtlInitUnicodeString(&mut us, path.as_ptr()) };
    // SAFETY: per load_firmware_file's contract; the UnicodeString was initialized immediately above from the validated path
    unsafe { load_firmware_file(&mut us) }
}

/// Creates or overwrites `\SystemRoot\System32\drivers\<name>` (ASCII, at most 64 bytes) with `data` (at most 64
/// bytes) and returns whether the write completed. Used for the persisted display-kick safety lock. PASSIVE_LEVEL.
#[inline(never)]
/// # Safety
/// name/data are validated inside (<= 64 bytes each); PASSIVE_LEVEL file IO.
pub unsafe fn store_driver_file_named(name: &[u8], data: &[u8]) -> bool {
    const PREFIX: &[u8] = b"\\SystemRoot\\System32\\drivers\\";
    let mut path = [0u16; 128];
    if PREFIX.len() + name.len() + 1 > path.len() || name.len() > 64 || data.len() > 64 {
        return false;
    }
    let mut n = 0usize;
    for &b in PREFIX.iter().chain(name.iter()) {
        path[n] = u16::from(b);
        n += 1;
    }
    let mut us = UnicodeString::empty();
    // SAFETY: path is the zero-initialized stack buffer filled and length-checked immediately above, null-terminated by construction
    unsafe { RtlInitUnicodeString(&mut us, path.as_ptr()) };
    let mut oa = ObjectAttributes {
        length: core::mem::size_of::<ObjectAttributes>() as u32,
        root_directory: core::ptr::null_mut(),
        object_name: &mut us,
        attributes: OBJ_CASE_INSENSITIVE | OBJ_KERNEL_HANDLE,
        security_descriptor: core::ptr::null_mut(),
        security_quality_of_service: core::ptr::null_mut(),
    };
    let mut handle: Handle = core::ptr::null_mut();
    let mut iosb = IoStatusBlock::default();
    // SAFETY: oa/handle/iosb were initialized immediately above (caller UnicodeString validity per the fn contract); the returned status/handle are checked immediately after
    let st = unsafe {
        ZwCreateFile(
            &mut handle,
            GENERIC_WRITE,
            &mut oa,
            &mut iosb,
            core::ptr::null(),
            FILE_ATTRIBUTE_NORMAL,
            FILE_SHARE_READ,
            FILE_OVERWRITE_IF,
            FILE_SYNCHRONOUS_IO_NONALERT | FILE_NON_DIRECTORY_FILE,
            core::ptr::null_mut(),
            0,
        )
    };
    if st < 0 || handle.is_null() {
        return false;
    }
    let offset: i64 = 0;
    // SAFETY: handle comes from the just-succeeded ZwCreateFile above; data length was checked <= 64 at entry
    let wst = unsafe {
        ZwWriteFile(
            handle,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            &mut iosb,
            data.as_ptr() as Pvoid,
            data.len() as u32,
            &offset,
            core::ptr::null(),
        )
    };
    // SAFETY: handle comes from the just-succeeded ZwCreateFile above (checked), closed exactly once here
    unsafe { ZwClose(handle) };
    wst >= 0
}

/// Loads the DriverStore GSP firmware image (`gsp_ga10x.bin` or `gsp_tu10x.bin`) for `family`
/// from `\SystemRoot\System32\drivers\<filename>`. Returns `Err(STATUS_NOT_SUPPORTED)` for
/// Pre-GSP GPUs (`Maxwell..Volta`).
#[inline(never)]
/// # Safety
/// family is the probed architecture; Pre-GSP families return NOT_SUPPORTED inside.
pub unsafe fn load_driver_store_gsp(family: ArchFamily) -> Result<FirmwareBuffer, NtStatus> {
    const GA10X_PATH: [u16; 44] = [
        b'\\' as u16,
        b'S' as u16,
        b'y' as u16,
        b's' as u16,
        b't' as u16,
        b'e' as u16,
        b'm' as u16,
        b'R' as u16,
        b'o' as u16,
        b'o' as u16,
        b't' as u16,
        b'\\' as u16,
        b'S' as u16,
        b'y' as u16,
        b's' as u16,
        b't' as u16,
        b'e' as u16,
        b'm' as u16,
        b'3' as u16,
        b'2' as u16,
        b'\\' as u16,
        b'd' as u16,
        b'r' as u16,
        b'i' as u16,
        b'v' as u16,
        b'e' as u16,
        b'r' as u16,
        b's' as u16,
        b'\\' as u16,
        b'g' as u16,
        b's' as u16,
        b'p' as u16,
        b'_' as u16,
        b'g' as u16,
        b'a' as u16,
        b'1' as u16,
        b'0' as u16,
        b'x' as u16,
        b'.' as u16,
        b'b' as u16,
        b'i' as u16,
        b'n' as u16,
        0,
        0,
    ];
    const TU10X_PATH: [u16; 44] = [
        b'\\' as u16,
        b'S' as u16,
        b'y' as u16,
        b's' as u16,
        b't' as u16,
        b'e' as u16,
        b'm' as u16,
        b'R' as u16,
        b'o' as u16,
        b'o' as u16,
        b't' as u16,
        b'\\' as u16,
        b'S' as u16,
        b'y' as u16,
        b's' as u16,
        b't' as u16,
        b'e' as u16,
        b'm' as u16,
        b'3' as u16,
        b'2' as u16,
        b'\\' as u16,
        b'd' as u16,
        b'r' as u16,
        b'i' as u16,
        b'v' as u16,
        b'e' as u16,
        b'r' as u16,
        b's' as u16,
        b'\\' as u16,
        b'g' as u16,
        b's' as u16,
        b'p' as u16,
        b'_' as u16,
        b't' as u16,
        b'u' as u16,
        b'1' as u16,
        b'0' as u16,
        b'x' as u16,
        b'.' as u16,
        b'b' as u16,
        b'i' as u16,
        b'n' as u16,
        0,
        0,
    ];

    let ptr = match driver_store_gsp_filename(family) {
        Some("gsp_ga10x.bin") => GA10X_PATH.as_ptr(),
        Some("gsp_tu10x.bin") => TU10X_PATH.as_ptr(),
        _ => return Err(NtStatus::NOT_SUPPORTED),
    };
    let mut name = UnicodeString::empty();
    // SAFETY: name is stack storage and the path pointer is a null-terminated constant array in this module
    unsafe { RtlInitUnicodeString(&mut name, ptr) };
    // SAFETY: per load_firmware_file's contract; the UnicodeString was initialized immediately above from the validated path
    unsafe { load_firmware_file(&mut name) }
}

/// Loads the staged GB20x ELF32 GSP-FMC container (`\SystemRoot\System32\drivers\fmc_gb202.bin`).
#[inline(never)]
/// # Safety
/// no preconditions beyond PASSIVE_LEVEL; the constant FMC path is used.
pub unsafe fn load_driver_store_fmc_gb202() -> Result<FirmwareBuffer, NtStatus> {
    const FMC_PATH: [u16; 44] = [
        b'\\' as u16,
        b'S' as u16,
        b'y' as u16,
        b's' as u16,
        b't' as u16,
        b'e' as u16,
        b'm' as u16,
        b'R' as u16,
        b'o' as u16,
        b'o' as u16,
        b't' as u16,
        b'\\' as u16,
        b'S' as u16,
        b'y' as u16,
        b's' as u16,
        b't' as u16,
        b'e' as u16,
        b'm' as u16,
        b'3' as u16,
        b'2' as u16,
        b'\\' as u16,
        b'd' as u16,
        b'r' as u16,
        b'i' as u16,
        b'v' as u16,
        b'e' as u16,
        b'r' as u16,
        b's' as u16,
        b'\\' as u16,
        b'f' as u16,
        b'm' as u16,
        b'c' as u16,
        b'_' as u16,
        b'g' as u16,
        b'b' as u16,
        b'2' as u16,
        b'0' as u16,
        b'2' as u16,
        b'.' as u16,
        b'b' as u16,
        b'i' as u16,
        b'n' as u16,
        0,
        0,
    ];
    let mut name = UnicodeString::empty();
    // SAFETY: name is stack storage and the path pointer is a null-terminated constant array in this module
    unsafe { RtlInitUnicodeString(&mut name, FMC_PATH.as_ptr()) };
    // SAFETY: per load_firmware_file's contract; the UnicodeString was initialized immediately above from the validated path
    unsafe { load_firmware_file(&mut name) }
}

/// Loads the staged GB20x RISC-V bootloader (`\SystemRoot\System32\drivers\bootloader_gb202.bin`).
#[inline(never)]
/// # Safety
/// no preconditions beyond PASSIVE_LEVEL; the constant bootloader path is used.
pub unsafe fn load_driver_store_bootloader_gb202() -> Result<FirmwareBuffer, NtStatus> {
    const BL_PATH: [u16; 52] = [
        b'\\' as u16,
        b'S' as u16,
        b'y' as u16,
        b's' as u16,
        b't' as u16,
        b'e' as u16,
        b'm' as u16,
        b'R' as u16,
        b'o' as u16,
        b'o' as u16,
        b't' as u16,
        b'\\' as u16,
        b'S' as u16,
        b'y' as u16,
        b's' as u16,
        b't' as u16,
        b'e' as u16,
        b'm' as u16,
        b'3' as u16,
        b'2' as u16,
        b'\\' as u16,
        b'd' as u16,
        b'r' as u16,
        b'i' as u16,
        b'v' as u16,
        b'e' as u16,
        b'r' as u16,
        b's' as u16,
        b'\\' as u16,
        b'b' as u16,
        b'o' as u16,
        b'o' as u16,
        b't' as u16,
        b'l' as u16,
        b'o' as u16,
        b'a' as u16,
        b'd' as u16,
        b'e' as u16,
        b'r' as u16,
        b'_' as u16,
        b'g' as u16,
        b'b' as u16,
        b'2' as u16,
        b'0' as u16,
        b'2' as u16,
        b'.' as u16,
        b'b' as u16,
        b'i' as u16,
        b'n' as u16,
        0,
        0,
        0,
    ];
    let mut name = UnicodeString::empty();
    // SAFETY: name is stack storage and the path pointer is a null-terminated constant array in this module
    unsafe { RtlInitUnicodeString(&mut name, BL_PATH.as_ptr()) };
    // SAFETY: per load_firmware_file's contract; the UnicodeString was initialized immediately above from the validated path
    unsafe { load_firmware_file(&mut name) }
}

/// Loads the staged R620 secondary falcon microcode archive (`\SystemRoot\System32\drivers\ucodes_ga10x.bin`).
#[inline(never)]
/// # Safety
/// no preconditions beyond PASSIVE_LEVEL; the constant ucodes path is used.
pub unsafe fn load_driver_store_ucodes_ga10x() -> Result<FirmwareBuffer, NtStatus> {
    const UCODES_PATH: [u16; 48] = [
        b'\\' as u16,
        b'S' as u16,
        b'y' as u16,
        b's' as u16,
        b't' as u16,
        b'e' as u16,
        b'm' as u16,
        b'R' as u16,
        b'o' as u16,
        b'o' as u16,
        b't' as u16,
        b'\\' as u16,
        b'S' as u16,
        b'y' as u16,
        b's' as u16,
        b't' as u16,
        b'e' as u16,
        b'm' as u16,
        b'3' as u16,
        b'2' as u16,
        b'\\' as u16,
        b'd' as u16,
        b'r' as u16,
        b'i' as u16,
        b'v' as u16,
        b'e' as u16,
        b'r' as u16,
        b's' as u16,
        b'\\' as u16,
        b'u' as u16,
        b'c' as u16,
        b'o' as u16,
        b'd' as u16,
        b'e' as u16,
        b's' as u16,
        b'_' as u16,
        b'g' as u16,
        b'a' as u16,
        b'1' as u16,
        b'0' as u16,
        b'x' as u16,
        b'.' as u16,
        b'b' as u16,
        b'i' as u16,
        b'n' as u16,
        0,
        0,
        0,
    ];
    let mut name = UnicodeString::empty();
    // SAFETY: name is stack storage and the path pointer is a null-terminated constant array in this module
    unsafe { RtlInitUnicodeString(&mut name, UCODES_PATH.as_ptr()) };
    // SAFETY: per load_firmware_file's contract; the UnicodeString was initialized immediately above from the validated path
    unsafe { load_firmware_file(&mut name) }
}
