//! Fixed 4 KiB NonPaged kernel-mode ring/linear diagnostic log readable via
//! `\\.\NvAdminDevice` (`IOCTL_NV_ADMIN_READ_KLOG = 0x08DE_00F0`).
//!
//! Zero heap allocation, zero SIMD, minimal stack frame — lets live bring-up inspect
//! every `DriverEntry` / `StartDevice` / `QueryAdapterInfo` / `QueryChildRelations` /
//! `GetNodeMetadata` / `StopDevice` event directly from user mode without requiring KDNET.

use crate::sync::SpinLock;

pub const IOCTL_NV_ADMIN_READ_KLOG: u32 = 0x08DE_00F0;
pub const IOCTL_NV_ADMIN_CLEAR_KLOG: u32 = 0x08DE_00F4;

const KLOG_CAP: usize = 16384;

struct KlogBuf {
    head: usize,
    total: usize,
    data: [u8; KLOG_CAP],
}

static KLOG_LOCK: SpinLock = SpinLock::uninit();
static mut KLOG: KlogBuf = KlogBuf {
    head: 0,
    total: 0,
    data: [0; KLOG_CAP],
};

/// # Safety
/// called once at DriverEntry/adapter init before any other klog use; initializes the static KLOG_LOCK.
pub unsafe fn init() {
    // SAFETY: called once from init() before any other klog use
    unsafe { KLOG_LOCK.init() };
    clear();
}

/// Resets the kernel diagnostic log buffer so targeted live traces start clean.
#[inline(never)]
pub fn clear() {
    // SAFETY: lock was initialized at init/AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
    let _g = unsafe { KLOG_LOCK.lock_raise_to_dpc() };
    // SAFETY: KLOG is this driver's static ring state; the KLOG_LOCK guard immediately above makes this store exclusive
    unsafe {
        KLOG.head = 0;
        KLOG.total = 0;
    }
}

fn push_bytes_locked(buf: &mut KlogBuf, s: &[u8]) {
    for &b in s {
        buf.data[buf.head] = b;
        buf.head = (buf.head + 1) % KLOG_CAP;
        buf.total = buf.total.saturating_add(1);
    }
}

fn push_hex_u64_locked(buf: &mut KlogBuf, val: u64, digits: usize) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut tmp = [0u8; 18];
    tmp[0] = b'0';
    tmp[1] = b'x';
    let d = digits.clamp(1, 16);
    for i in 0..d {
        let shift = (d - 1 - i) * 4;
        tmp[2 + i] = HEX[((val >> shift) & 0xf) as usize];
    }
    push_bytes_locked(buf, &tmp[..2 + d]);
}

/// Appends one tagged event line: `<tag> a=0x... b=0x... c=0x... d=0x...\n`.
#[inline(never)]
pub fn record(tag: &[u8], a: u64, b: u64, c: u64, d: u64) {
    // High-frequency display-apply tags are capped so rare records (present, paging ops) survive the small ring.
    const NOISY: [&[u8]; 13] = [
        b"CtrlInt2",
        b"KdVsCtl",
        b"KdIsSup",
        b"IsSupVPn",
        b"KdEnum",
        b"EnumCofn",
        b"KdSet",
        b"QryConnC",
        b"ForeignEs",
        b"ForeignAl",
        b"DdiOpenAl",
        b"DdiCrAlloc",
        b"SetVis",
    ];
    static NOISY_CNT: [core::sync::atomic::AtomicU32; 13] =
        [const { core::sync::atomic::AtomicU32::new(0) }; 13];
    let mut i = 0;
    while i < NOISY.len() {
        if tag == NOISY[i] {
            if NOISY_CNT[i].fetch_add(1, core::sync::atomic::Ordering::Relaxed) >= 10 {
                return;
            }
            break;
        }
        i += 1;
    }
    // SAFETY: lock was initialized at init/AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
    let _g = unsafe { KLOG_LOCK.lock_raise_to_dpc() };
    // SAFETY: KLOG is this driver's static ring state; access is under the KLOG_LOCK guard acquired immediately above
    let buf = unsafe { &mut *core::ptr::addr_of_mut!(KLOG) };
    push_bytes_locked(buf, tag);
    push_bytes_locked(buf, b" a=");
    push_hex_u64_locked(buf, a, 8);
    push_bytes_locked(buf, b" b=");
    push_hex_u64_locked(buf, b, 8);
    push_bytes_locked(buf, b" c=");
    push_hex_u64_locked(buf, c, 8);
    push_bytes_locked(buf, b" d=");
    push_hex_u64_locked(buf, d, 8);
    push_bytes_locked(buf, b"\n");
}

/// Appends a 64-bit pair line: `<tag> x=0x................ y=0x................\n`.
#[inline(never)]
pub fn record_u64x2(tag: &[u8], x: u64, y: u64) {
    // SAFETY: lock was initialized at init/AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
    let _g = unsafe { KLOG_LOCK.lock_raise_to_dpc() };
    // SAFETY: KLOG is this driver's static ring state; access is under the KLOG_LOCK guard acquired immediately above
    let buf = unsafe { &mut *core::ptr::addr_of_mut!(KLOG) };
    push_bytes_locked(buf, tag);
    push_bytes_locked(buf, b" x=");
    push_hex_u64_locked(buf, x, 16);
    push_bytes_locked(buf, b" y=");
    push_hex_u64_locked(buf, y, 16);
    push_bytes_locked(buf, b"\n");
}

/// Appends a tagged printable ASCII string line: `<tag> <text>\n`.
#[inline(never)]
pub fn record_str(tag: &[u8], text: &[u8]) {
    // SAFETY: lock was initialized at init/AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
    let _g = unsafe { KLOG_LOCK.lock_raise_to_dpc() };
    // SAFETY: KLOG is this driver's static ring state; access is under the KLOG_LOCK guard acquired immediately above
    let buf = unsafe { &mut *core::ptr::addr_of_mut!(KLOG) };
    push_bytes_locked(buf, tag);
    push_bytes_locked(buf, b" ");
    let mut len = 0usize;
    while len < text.len() && len < 160 && text[len] != 0 {
        len += 1;
    }
    push_bytes_locked(buf, &text[..len]);
    push_bytes_locked(buf, b"\n");
}

/// Copies the most recent kernel log bytes (oldest-to-newest) into `out`, returning bytes written.
#[inline(never)]
pub fn read_into(out: &mut [u8]) -> usize {
    // SAFETY: lock was initialized at init/AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
    let _g = unsafe { KLOG_LOCK.lock_raise_to_dpc() };
    // SAFETY: KLOG is this driver's static ring state; access is under the KLOG_LOCK guard acquired immediately above
    let buf = unsafe { &*core::ptr::addr_of!(KLOG) };
    let used = buf.total.min(KLOG_CAP);
    let n = used.min(out.len());
    if n == 0 {
        return 0;
    }
    let start = if buf.total <= KLOG_CAP {
        used - n
    } else {
        (buf.head + KLOG_CAP - n) % KLOG_CAP
    };
    let first = (KLOG_CAP - start).min(n);
    out[..first].copy_from_slice(&buf.data[start..start + first]);
    if first < n {
        out[first..n].copy_from_slice(&buf.data[..n - first]);
    }
    n
}

/// Flushes the current kernel log to `\SystemRoot\Temp\nvwin_klog.txt` (must be called at PASSIVE_LEVEL).
#[inline(never)]
/// # Safety
/// called at teardown/completion milestones; flushes the initialized klog ring to the dump file; PASSIVE_LEVEL.
pub unsafe fn flush_to_file() {
    static PATH: [u16; 32] = utf16_path(b"\\SystemRoot\\Temp\\nvwin_klog.txt");
    // SAFETY: per flush_to_path's contract; PATH is a null-terminated constant in this module
    unsafe { flush_to_path(PATH.as_ptr()) };
}

/// Flushes the current kernel log to `\SystemRoot\Temp\nvwin_evo_klog.txt`: a separate file so the
/// scanout-gate records survive the later ring-overwriting `nvwin_klog.txt` flushes (PASSIVE_LEVEL only).
#[inline(never)]
/// # Safety
/// called at Evo gate milestones; flushes the initialized klog ring to the Evo dump file; PASSIVE_LEVEL.
pub unsafe fn flush_to_evo_file() {
    static PATH: [u16; 36] = utf16_path(b"\\SystemRoot\\Temp\\nvwin_evo_klog.txt");
    // SAFETY: per flush_to_path's contract; PATH is a null-terminated constant in this module
    unsafe { flush_to_path(PATH.as_ptr()) };
}

/// NUL-terminated UTF-16 form of an ASCII path (`N` = len + 1).
const fn utf16_path<const N: usize>(ascii: &[u8]) -> [u16; N] {
    let mut out = [0u16; N];
    let mut i = 0;
    while i < ascii.len() {
        out[i] = ascii[i] as u16;
        i += 1;
    }
    out
}

#[inline(never)]
/// # Safety
/// path is a null-terminated constant wide string (validated by the flush_to_* callers above); PASSIVE_LEVEL file IO.
unsafe fn flush_to_path(path: *const u16) {
    use crate::nt::{
        Handle, IoStatusBlock, ObjectAttributes, RtlInitUnicodeString, UnicodeString, ZwClose,
        ZwCreateFile, ZwWriteFile, FILE_ATTRIBUTE_NORMAL, FILE_NON_DIRECTORY_FILE,
        FILE_OVERWRITE_IF, FILE_SHARE_READ, FILE_SYNCHRONOUS_IO_NONALERT, GENERIC_WRITE,
        OBJ_CASE_INSENSITIVE, OBJ_KERNEL_HANDLE,
    };

    if crate::sync::SpinLock::at_or_above_dpc() {
        return;
    }

    let mut ustr = UnicodeString::empty();
    // SAFETY: path is a null-terminated constant wide string passed by the flush_to_* callers above
    unsafe { RtlInitUnicodeString(&mut ustr, path) };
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
        return;
    }

    let (ptr, len) = {
        // SAFETY: lock was initialized at init/AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _g = unsafe { KLOG_LOCK.lock_raise_to_dpc() };
        // SAFETY: KLOG is this driver's static ring state; access is under the KLOG_LOCK guard acquired immediately above
        let buf = unsafe { &*core::ptr::addr_of!(KLOG) };
        (buf.data.as_ptr(), buf.total.min(KLOG_CAP))
    };
    if len > 0 {
        let offset: i64 = 0;
        // SAFETY: ptr/len come from the locked KLOG snapshot immediately above (len <= KLOG_CAP); handle is from the just-succeeded ZwCreateFile
        let _ = unsafe {
            ZwWriteFile(
                handle,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                &mut iosb,
                ptr as *mut core::ffi::c_void,
                len as u32,
                &offset,
                core::ptr::null(),
            )
        };
    }
    // SAFETY: handle comes from the just-succeeded ZwCreateFile above (checked), closed exactly once here
    unsafe { ZwClose(handle) };
}
