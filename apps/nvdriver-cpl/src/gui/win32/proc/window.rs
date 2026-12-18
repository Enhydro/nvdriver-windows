use super::super::super::GuiState;
use super::super::controls::refresh_display_controls;
use super::super::ffi::*;
use super::super::jobs::start_gui_refresh;
use super::commands::{
    handle_command_display, handle_command_edit_fields, handle_command_profiles, handle_command_top,
};
use super::events::{handle_keydown, handle_lbuttondown, handle_mousewheel, handle_timer};
use super::paint::{handle_destroy, handle_paint};
use std::ptr;

pub(in crate::gui::win32) unsafe extern "system" fn window_proc(
    hwnd: Hwnd,
    message: u32,
    wparam: Wparam,
    lparam: Lparam,
) -> Lresult {
    if message == 0x0081 {
        let create = unsafe { &*(lparam as *const CreateStructW) };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.create_params as isize);
        }
    }
    let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut GuiState };
    match message {
        WM_COMMAND if !state_ptr.is_null() => {
            let state = unsafe { &mut *state_ptr };
            match wparam & 0xffff {
                100..=102 => handle_command_top(hwnd, state, wparam & 0xffff),
                110..=115 | 122 => handle_command_profiles(hwnd, state, wparam & 0xffff),
                116..=121 => handle_command_display(hwnd, state, wparam),
                124 | 126 => handle_command_edit_fields(hwnd, state, wparam & 0xffff),
                _ => {}
            }
            unsafe {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_DISPLAY_MODE_COMPLETE if !state_ptr.is_null() => {
            let state = unsafe { &mut *state_ptr };
            if state.poll_display_mode_query() {
                refresh_display_controls(hwnd, state);
                unsafe { InvalidateRect(hwnd, ptr::null(), 1) };
            }
            0
        }
        WM_GUI_JOB_COMPLETE if !state_ptr.is_null() => {
            let state = unsafe { &mut *state_ptr };
            let retry = state.apply_worker_result();
            if retry {
                start_gui_refresh(hwnd, state);
            }
            unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
            0
        }
        WM_TIMER if !state_ptr.is_null() => match handle_timer(hwnd, state_ptr, wparam) {
            Some(result) => result,
            None => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
        },
        WM_LBUTTONDOWN if !state_ptr.is_null() => handle_lbuttondown(hwnd, state_ptr, lparam),
        WM_KEYDOWN if !state_ptr.is_null() => handle_keydown(hwnd, state_ptr, wparam),
        WM_MOUSEWHEEL if !state_ptr.is_null() => handle_mousewheel(hwnd, state_ptr, wparam),
        WM_SETTINGCHANGE | WM_THEMECHANGED => {
            unsafe { InvalidateRect(hwnd, ptr::null(), 1) };
            0
        }
        WM_PAINT if !state_ptr.is_null() => handle_paint(hwnd, state_ptr),
        WM_DESTROY => handle_destroy(hwnd, state_ptr),
        0x0082 => {
            if !state_ptr.is_null() {
                unsafe {
                    drop(Box::from_raw(state_ptr));
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
            }
            unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}
