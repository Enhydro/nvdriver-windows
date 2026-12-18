#[cfg(windows)]
pub(super) fn optional_u32(value: Option<u32>) -> String {
    value.map_or_else(|| "unavailable".to_owned(), |value| value.to_string())
}

#[cfg(windows)]
pub(super) fn optional_u8(value: Option<u8>) -> String {
    value.map_or_else(|| "unavailable".to_owned(), |value| value.to_string())
}

#[cfg(windows)]
pub(super) fn c_string(bytes: &[u8]) -> String {
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    String::from_utf8_lossy(bytes.get(..end).unwrap_or_default()).into_owned()
}

use std::ffi::c_void;

pub const fn invalid_handle() -> *mut c_void {
    -1isize as *mut c_void
}

unsafe extern "system" {
    #[link_name = "CreateFileW"]
    pub fn create_file_w(
        file_name: *const u16,
        desired_access: u32,
        share_mode: u32,
        security_attributes: *mut c_void,
        creation_disposition: u32,
        flags_and_attributes: u32,
        template_file: *mut c_void,
    ) -> *mut c_void;
    #[link_name = "DeviceIoControl"]
    pub fn device_io_control(
        device: *mut c_void,
        control_code: u32,
        input_buffer: *const c_void,
        input_buffer_size: u32,
        output_buffer: *mut c_void,
        output_buffer_size: u32,
        bytes_returned: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
    #[link_name = "CloseHandle"]
    pub fn close_handle(object: *mut c_void) -> i32;
    #[link_name = "GetLastError"]
    pub fn get_last_error() -> u32;
}
