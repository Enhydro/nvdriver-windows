//! Win32 FFI types, constants, and `user32`/`gdi32`/`kernel32`
//! declarations used by the native GUI (Windows only; public
//! Microsoft Win32 API documentation, no vendor headers).

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

pub(super) type Hwnd = *mut c_void;
pub(super) type Hinstance = *mut c_void;
pub(super) type Lresult = isize;
pub(super) type Wparam = usize;
pub(super) type Lparam = isize;
pub(super) const WM_DESTROY: u32 = 2;
pub(super) const WM_PAINT: u32 = 0x000f;
pub(super) const WM_COMMAND: u32 = 0x0111;
pub(super) const WM_LBUTTONDOWN: u32 = 0x0201;
pub(super) const WM_TIMER: u32 = 0x0113;
pub(super) const WM_KEYDOWN: u32 = 0x0100;
pub(super) const WM_MOUSEWHEEL: u32 = 0x020a;
pub(super) const WM_SETTINGCHANGE: u32 = 0x001a;
pub(super) const WM_THEMECHANGED: u32 = 0x031a;
pub(super) const WM_DISPLAY_MODE_COMPLETE: u32 = crate::display_modes::WM_DISPLAY_MODE_COMPLETE;
pub(super) const WM_GUI_JOB_COMPLETE: u32 = 0x8000 + 42;
pub(super) const GWLP_USERDATA: i32 = -21;

#[repr(C)]
pub(super) struct WndClassW {
    pub(super) style: u32,
    pub(super) wnd_proc: Option<unsafe extern "system" fn(Hwnd, u32, Wparam, Lparam) -> Lresult>,
    pub(super) cls_extra: i32,
    pub(super) wnd_extra: i32,
    pub(super) instance: Hinstance,
    pub(super) icon: *mut c_void,
    pub(super) cursor: *mut c_void,
    pub(super) background: *mut c_void,
    pub(super) menu_name: *const u16,
    pub(super) class_name: *const u16,
}
#[repr(C)]
#[derive(Default)]
pub(super) struct Point {
    pub(super) x: i32,
    pub(super) y: i32,
}
#[repr(C)]
pub(super) struct Msg {
    pub(super) hwnd: Hwnd,
    pub(super) message: u32,
    pub(super) wparam: Wparam,
    pub(super) lparam: Lparam,
    pub(super) time: u32,
    pub(super) point: Point,
    pub(super) private: u32,
}
#[repr(C)]
pub(super) struct PaintStruct {
    pub(super) dc: *mut c_void,
    pub(super) erase: i32,
    pub(super) paint: Rect,
    pub(super) restore: i32,
    pub(super) inc_update: i32,
    pub(super) reserved: [u8; 32],
}
#[repr(C)]
#[derive(Default)]
pub(super) struct Rect {
    pub(super) left: i32,
    pub(super) top: i32,
    pub(super) right: i32,
    pub(super) bottom: i32,
}

#[repr(C)]
pub(super) struct CreateStructW {
    pub(super) create_params: *mut c_void,
    pub(super) instance: Hinstance,
    pub(super) menu: *mut c_void,
    pub(super) parent: Hwnd,
    pub(super) cy: i32,
    pub(super) cx: i32,
    pub(super) y: i32,
    pub(super) x: i32,
    pub(super) style: i32,
    pub(super) name: *const u16,
    pub(super) class: *const u16,
    pub(super) ex_style: u32,
}

#[repr(C)]
pub(super) struct OpenFileNameW {
    pub(super) struct_size: u32,
    pub(super) owner: Hwnd,
    pub(super) instance: Hinstance,
    pub(super) filter: *const u16,
    pub(super) custom_filter: *mut u16,
    pub(super) max_custom_filter: u32,
    pub(super) filter_index: u32,
    pub(super) file: *mut u16,
    pub(super) max_file: u32,
    pub(super) file_title: *mut u16,
    pub(super) max_file_title: u32,
    pub(super) initial_dir: *const u16,
    pub(super) title: *const u16,
    pub(super) flags: u32,
    pub(super) file_offset: u16,
    pub(super) file_extension: u16,
    pub(super) def_ext: *const u16,
    pub(super) cust_data: isize,
    pub(super) hook: Option<unsafe extern "system" fn(Hwnd, u32, Wparam, Lparam) -> Lresult>,
    pub(super) template_name: *const u16,
    pub(super) pv_reserved: *mut c_void,
    pub(super) dw_reserved: u32,
    pub(super) flags_ex: u32,
}

impl Default for Msg {
    fn default() -> Self {
        Self {
            hwnd: ptr::null_mut(),
            message: 0,
            wparam: 0,
            lparam: 0,
            time: 0,
            point: Point::default(),
            private: 0,
        }
    }
}

#[link(name = "user32")]
unsafe extern "system" {
    pub(super) fn RegisterClassW(class: *const WndClassW) -> u16;
    pub(super) fn CreateWindowExW(
        ex_style: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Hwnd,
        menu: *mut c_void,
        instance: Hinstance,
        param: *mut c_void,
    ) -> Hwnd;
    pub(super) fn DefWindowProcW(
        hwnd: Hwnd,
        message: u32,
        wparam: Wparam,
        lparam: Lparam,
    ) -> Lresult;
    pub(super) fn ShowWindow(hwnd: Hwnd, command: i32) -> i32;
    pub(super) fn UpdateWindow(hwnd: Hwnd) -> i32;
    pub(super) fn SetFocus(hwnd: Hwnd) -> Hwnd;
    pub(super) fn MessageBoxW(hwnd: Hwnd, text: *const u16, caption: *const u16, kind: u32) -> i32;
    pub(super) fn GetDlgItem(hwnd: Hwnd, id: i32) -> Hwnd;
    pub(super) fn SendMessageW(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> Lresult;
    pub(super) fn PostMessageW(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> i32;
    pub(super) fn GetWindowTextLengthW(hwnd: Hwnd) -> i32;
    pub(super) fn GetWindowTextW(hwnd: Hwnd, text: *mut u16, max_count: i32) -> i32;
    pub(super) fn GetSysColor(index: i32) -> u32;
    pub(super) fn GetMessageW(message: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
    pub(super) fn TranslateMessage(message: *const Msg) -> i32;
    pub(super) fn DispatchMessageW(message: *const Msg) -> Lresult;
    pub(super) fn BeginPaint(hwnd: Hwnd, paint: *mut PaintStruct) -> *mut c_void;
    pub(super) fn EndPaint(hwnd: Hwnd, paint: *const PaintStruct) -> i32;
    pub(super) fn InvalidateRect(hwnd: Hwnd, rect: *const Rect, erase: i32) -> i32;
    pub(super) fn SetTimer(
        hwnd: Hwnd,
        id: usize,
        elapse: u32,
        callback: Option<unsafe extern "system" fn(Hwnd, u32, usize, u32)>,
    ) -> usize;
    pub(super) fn KillTimer(hwnd: Hwnd, id: usize) -> i32;
    pub(super) fn PostQuitMessage(exit_code: i32);
    pub(super) fn GetWindowLongPtrW(hwnd: Hwnd, index: i32) -> isize;
    pub(super) fn SetWindowLongPtrW(hwnd: Hwnd, index: i32, value: isize) -> isize;
}
#[link(name = "gdi32")]
unsafe extern "system" {
    pub(super) fn TextOutW(dc: *mut c_void, x: i32, y: i32, text: *const u16, length: i32) -> i32;
    pub(super) fn SetTextColor(dc: *mut c_void, color: u32) -> u32;
    pub(super) fn SetBkMode(dc: *mut c_void, mode: i32) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    pub(super) fn GetModuleHandleW(name: *const u16) -> Hinstance;
}
const _: usize = size_of::<WndClassW>();

#[link(name = "comdlg32")]
unsafe extern "system" {
    pub(super) fn GetSaveFileNameW(dialog: *mut OpenFileNameW) -> i32;
}
