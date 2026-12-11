//! One-shot diagnostic VBIOS ROM dump to `\SystemRoot\Temp\nvwin_vbios_<boot42 as 8 hex digits>.rom`.
//!
//! Reads the PROM window through `nv_win_core::gpu::vbios_rom` (offline-tested only; NOT run on hardware).
//! Uses `FILE_CREATE`, so a dump file that already exists is left untouched.
//! Stack: one 256-byte chunk buffer and a 128-byte UTF-16 path buffer (frame well under 1,024 bytes).
//! The file is created first, so a repeat start (file exists) never touches the GPU.

use crate::klog;
use crate::nt::{
    Handle, IoStatusBlock, ObjectAttributes, RtlInitUnicodeString, UnicodeString, ZwClose,
    ZwCreateFile, ZwWriteFile, FILE_ATTRIBUTE_NORMAL, FILE_CREATE, FILE_NON_DIRECTORY_FILE,
    FILE_SHARE_READ, FILE_SYNCHRONOUS_IO_NONALERT, GENERIC_WRITE, OBJ_CASE_INSENSITIVE,
    OBJ_KERNEL_HANDLE,
};
use crate::sync::SpinLock;
use nv_win_core::gpu::vbios_rom::{self, RomError};
use nv_win_core::gpu::MmioAccess;

/// Upper bound on the dumped ROM length in bytes.
const DUMP_LIMIT: u32 = 0x0010_0000;
const CHUNK: usize = 256;
const PATH_PREFIX: &[u8] = b"\\SystemRoot\\Temp\\nvwin_vbios_";
const PATH_SUFFIX: &[u8] = b".rom";

/// Maps a PROM open error to `(code, detail)` for the klog line.
fn open_error_code(e: RomError) -> (u64, u64) {
    match e {
        RomError::NoRom => (1, 0),
        RomError::UnsupportedIfr(v) => (0x100 | u64::from(v), 0),
        RomError::BadRomDirectory => (2, 0),
        RomError::BadOffset(off) => (3, u64::from(off)),
        RomError::OutOfWindow => (4, 0),
    }
}

/// Dumps the VBIOS ROM once to `\SystemRoot\Temp\nvwin_vbios_<boot42>.rom`.
///
/// IRQL: PASSIVE_LEVEL only (ZwCreateFile / ZwWriteFile / ZwClose). Returns immediately at
/// DISPATCH_LEVEL or above. Restores the ROM shadow bit before returning.
///
/// # Safety
/// `mmio` must be a valid BAR0 mapping for the adapter being started.
#[inline(never)]
/// # Safety
/// mmio must be the live BAR0 mapping; boot42 selects the ROM signature variant to scan for.
pub unsafe fn dump_vbios<M: MmioAccess>(mmio: &mut M, boot42: u32) {
    if SpinLock::at_or_above_dpc() {
        return;
    }

    // UTF-16LE "\SystemRoot\Temp\nvwin_vbios_XXXXXXXX.rom", NUL-terminated.
    let mut path = [0u16; 64];
    let mut n = 0usize;
    for &b in PATH_PREFIX {
        path[n] = u16::from(b);
        n += 1;
    }
    for i in 0..8u32 {
        let shift = (7 - i) * 4;
        let nib = (boot42 >> shift) & 0xf;
        let c = if nib < 10 {
            b'0' + nib as u8
        } else {
            b'A' + (nib as u8 - 10)
        };
        path[n] = u16::from(c);
        n += 1;
    }
    for &b in PATH_SUFFIX {
        path[n] = u16::from(b);
        n += 1;
    }

    let mut ustr = UnicodeString::empty();
    // SAFETY: path is null-terminated by construction above (PATH_SUFFIX appended) and ustr is stack storage initialized here
    unsafe { RtlInitUnicodeString(&mut ustr, path.as_ptr()) };
    let mut oa = ObjectAttributes {
        length: core::mem::size_of::<ObjectAttributes>() as u32,
        root_directory: core::ptr::null_mut(),
        object_name: &mut ustr,
        attributes: OBJ_CASE_INSENSITIVE | OBJ_KERNEL_HANDLE,
        security_descriptor: core::ptr::null_mut(),
        security_quality_of_service: core::ptr::null_mut(),
    };
    let mut handle: Handle = core::ptr::null_mut();
    let mut iosb = IoStatusBlock::default();
    // SAFETY: entered only after dump_vbios validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
    let st = unsafe {
        ZwCreateFile(
            &mut handle,
            GENERIC_WRITE,
            &mut oa,
            &mut iosb,
            core::ptr::null(),
            FILE_ATTRIBUTE_NORMAL,
            FILE_SHARE_READ,
            FILE_CREATE,
            FILE_SYNCHRONOUS_IO_NONALERT | FILE_NON_DIRECTORY_FILE,
            core::ptr::null_mut(),
            0,
        )
    };
    if st < 0 || handle.is_null() {
        // Usually STATUS_OBJECT_NAME_COLLISION: already dumped. The GPU has not been touched.
        klog::record(b"VbiosDmp", 0xF, u64::from(st as u32), 0, 0);
        return;
    }

    // Only now touch the GPU (PROM open may clear the ROM-shadow config bit; `finish` restores it).
    // On failure the empty file stays: delete it to retry.
    let prom = match vbios_rom::open(mmio) {
        Ok(p) => p,
        Err(e) => {
            let (code, detail) = open_error_code(e);
            klog::record(b"VbiosDmp", 0xE, code, detail, 0);
            // SAFETY: handle was opened above and is closed exactly once on this path
            unsafe { ZwClose(handle) };
            return;
        }
    };

    let limit = core::cmp::min(DUMP_LIMIT, vbios_rom::max_len(&prom)) & !3;
    let mut buf = [0u8; CHUNK];
    let mut off: u32 = 0;
    let mut written: u64 = 0;
    let mut first: u32 = 0;
    // 0 = complete, 1 = PROM read error, 2 = write error.
    let mut stop: u64 = 0;

    while off < limit {
        let len = core::cmp::min(CHUNK as u32, limit - off) as usize;
        let mut i = 0usize;
        while i < len {
            match vbios_rom::read_dword(&*mmio, &prom, off + i as u32) {
                Ok(v) => {
                    if off == 0 && i == 0 {
                        first = v;
                    }
                    buf[i..i + 4].copy_from_slice(&v.to_le_bytes());
                }
                Err(_) => {
                    stop = 1;
                    break;
                }
            }
            i += 4;
        }
        if stop != 0 {
            break;
        }

        let byte_off: i64 = i64::from(off);
        // SAFETY: entered only after dump_vbios validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
        let wst = unsafe {
            ZwWriteFile(
                handle,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                &mut iosb,
                buf.as_mut_ptr() as *mut core::ffi::c_void,
                len as u32,
                &byte_off,
                core::ptr::null(),
            )
        };
        if wst < 0 {
            stop = 2;
            break;
        }
        written += len as u64;
        off += len as u32;
    }

    // SAFETY: handle was opened above and is closed exactly once on this path
    unsafe { ZwClose(handle) };
    vbios_rom::finish(mmio, &prom);
    klog::record(b"VbiosDmp", written, u64::from(first), u64::from(off), stop);
}
