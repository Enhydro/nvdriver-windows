//! User-confirmed save-dialog path selection for GUI diagnostics export.
//!
//! Uses the public Win32 common save dialog with an overwrite prompt so the
//! export destination is chosen by the user and never defaults to a fixed
//! relative file in the process working directory.

use super::ffi::*;
use std::path::PathBuf;
use std::ptr;

const OFN_OVERWRITEPROMPT: u32 = 0x0000_0002;
const OFN_NOCHANGEDIR: u32 = 0x0000_0008;
const OFN_PATHMUSTEXIST: u32 = 0x0000_0800;
const OFN_EXPLORER: u32 = 0x0008_0000;

/// Show the save dialog; `None` means the user cancelled.
pub(super) fn choose_diagnostic_export_path(hwnd: Hwnd) -> Option<PathBuf> {
    let default_name = "nvdriver-cpl-diagnostics.json";
    let mut file_buffer = vec![0u16; 1024];
    let name: Vec<u16> = default_name.encode_utf16().collect();
    if let Some(dst) = file_buffer.get_mut(..name.len()) {
        for (slot, unit) in dst.iter_mut().zip(&name) {
            *slot = *unit;
        }
    }
    let filter: Vec<u16> = "JSON diagnostics (*.json)\0*.json\0All files (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title: Vec<u16> = "Export redacted diagnostics bundle\0"
        .encode_utf16()
        .collect();
    let default_extension: Vec<u16> = "json\0".encode_utf16().collect();
    let mut dialog = OpenFileNameW {
        struct_size: std::mem::size_of::<OpenFileNameW>() as u32,
        owner: hwnd,
        instance: ptr::null_mut(),
        filter: filter.as_ptr(),
        custom_filter: ptr::null_mut(),
        max_custom_filter: 0,
        filter_index: 1,
        file: file_buffer.as_mut_ptr(),
        max_file: file_buffer.len() as u32,
        file_title: ptr::null_mut(),
        max_file_title: 0,
        initial_dir: ptr::null(),
        title: title.as_ptr(),
        flags: OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | OFN_EXPLORER,
        file_offset: 0,
        file_extension: 0,
        def_ext: default_extension.as_ptr(),
        cust_data: 0,
        hook: None,
        template_name: ptr::null(),
        pv_reserved: ptr::null_mut(),
        dw_reserved: 0,
        flags_ex: 0,
    };
    // SAFETY: the dialog structure and all referenced UTF-16 buffers live
    // for the duration of the call; hwnd is valid during WM_COMMAND.
    let result = unsafe { GetSaveFileNameW(&mut dialog) };
    if result == 0 {
        return None;
    }
    let end = file_buffer.iter().position(|&unit| unit == 0).unwrap_or(0);
    if end == 0 {
        return None;
    }
    Some(PathBuf::from(String::from_utf16_lossy(
        file_buffer.get(..end).unwrap_or(&[]),
    )))
}
