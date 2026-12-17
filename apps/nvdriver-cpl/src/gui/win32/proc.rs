//! Window procedure: message dispatch to single-purpose
//! handlers for commands, timers, keyboard/mouse, paint, and
//! destruction. State lives in the boxed `GuiState` stored in
//! `GWLP_USERDATA` by the `WM_NCCREATE` (0x0081) path.

use super::super::{GuiState, NavPage};
use super::controls::{draw_text, refresh_display_controls};
use super::ffi::*;
use super::jobs::{start_diagnostic_export, start_gui_refresh};
use std::ptr;

/// Reads a dialog edit control's text (bounded, lossy UTF-16).
fn read_dlg_text(hwnd: Hwnd, id: i32) -> String {
    let edit = unsafe { GetDlgItem(hwnd, id) };
    let length = unsafe { GetWindowTextLengthW(edit) }.clamp(0, 1024);
    let mut buffer = vec![0u16; length as usize + 1];
    let written = unsafe { GetWindowTextW(edit, buffer.as_mut_ptr(), buffer.len() as i32) };
    String::from_utf16_lossy(buffer.get(..written.max(0) as usize).unwrap_or_default())
}

pub(super) unsafe extern "system" fn window_proc(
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

/// Command ids 100-102: next adapter, refresh now, auto-refresh.
fn handle_command_top(hwnd: Hwnd, state: &mut GuiState, id: usize) {
    match id {
        100 => {
            if !state.adapters.is_empty() {
                let next = state
                    .selected_adapter_id
                    .and_then(|id| state.adapters.iter().position(|a| a.adapter_id == id))
                    .map_or(0, |i| (i + 1) % state.adapters.len());
                if let Some(adapter) = state.adapters.get(next) {
                    let adapter_id = adapter.adapter_id;
                    state.selected_adapter_id = Some(adapter_id);
                    state.status = format!("Selected adapter {adapter_id:#x}; querying in worker");
                    start_gui_refresh(hwnd, state);
                }
            }
        }
        101 => {
            start_gui_refresh(hwnd, state);
            if let Err(error) = state.display_mode_query.start(hwnd as usize) {
                state.status = error;
            }
        }
        102 => {
            state.auto_refresh = !state.auto_refresh;
            unsafe {
                if state.auto_refresh {
                    SetTimer(hwnd, 1, 1000, None);
                } else {
                    KillTimer(hwnd, 1);
                }
            }
            state.status = format!(
                "Auto-refresh {}",
                if state.auto_refresh {
                    "enabled"
                } else {
                    "disabled"
                }
            );
        }
        _ => {}
    }
}

/// Command ids 110-115 and 122: profile settings/scope/save.
fn handle_command_profiles(hwnd: Hwnd, state: &mut GuiState, id: usize) {
    match id {
        110 => {
            let next = (state.selected_profile_setting + 1) % crate::profiles::SETTING_SCHEMA.len();
            let _ = state.select_profile_setting(next);
        }
        111 => match state.cycle_profile_setting() {
            Ok(()) => state.status = "Profile value cycled locally".to_owned(),
            Err(error) => state.status = error,
        },
        112 => match state.save_profile_file(None) {
            Ok(()) => state.status = "Profile saved locally".to_owned(),
            Err(error) => state.status = error,
        },
        113 => match state.reload_profile_file(None) {
            Ok(()) => state.status = "Profile reloaded locally".to_owned(),
            Err(error) => state.status = error,
        },
        114 => match state.cycle_profile_app() {
            Ok(()) => {
                state.status = format!(
                    "Selected application profile {}",
                    state.selected_profile_app.as_deref().unwrap_or("")
                )
            }
            Err(error) => state.status = error,
        },
        115 => start_diagnostic_export(hwnd, state),
        122 => {
            state.toggle_profile_scope();
            state.status = format!("Profile scope: {:?}", state.profile_scope);
        }
        _ => {}
    }
}

/// Command ids 116-121: OS display-mode cycling/apply/combos.
fn handle_command_display(hwnd: Hwnd, state: &mut GuiState, wparam: Wparam) {
    match wparam & 0xffff {
        116 => match state.cycle_os_display_mode() {
            Ok(()) => refresh_display_controls(hwnd, state),
            Err(error) => state.status = error,
        },
        117 => {
            #[cfg(windows)]
            match state.begin_os_display_mode_apply(
                super::super::monotonic_seconds(),
                &mut crate::display_modes::WindowsModeApplyBackend,
            ) {
                Ok(()) => {
                    let prompt: Vec<u16> = "Keep this display mode? Select Yes within 15 seconds to keep it. Windows will restore the previous mode automatically when the timer expires.\0".encode_utf16().collect();
                    let title: Vec<u16> = "Confirm display mode\0".encode_utf16().collect();
                    // SAFETY: window is valid during WM_COMMAND and strings are terminated.
                    let answer = unsafe {
                        MessageBoxW(
                            hwnd,
                            prompt.as_ptr(),
                            title.as_ptr(),
                            0x0000_0024 | 0x0000_0100,
                        )
                    };
                    if answer == 6 {
                        if let Err(error) = state.confirm_os_display_mode() {
                            state.status = error;
                        }
                    } else if let Err(error) = state
                        .revert_os_display_mode(&mut crate::display_modes::WindowsModeApplyBackend)
                    {
                        state.status = error;
                    }
                }
                Err(error) => state.status = error,
            }
            #[cfg(not(windows))]
            {
                state.status = "Mode apply is only available on Windows".to_owned();
            }
        }
        118 => match state.confirm_os_display_mode() {
            Ok(()) => {}
            Err(error) => state.status = error,
        },
        119 => {
            #[cfg(windows)]
            match state.revert_os_display_mode(&mut crate::display_modes::WindowsModeApplyBackend) {
                Ok(()) => {}
                Err(error) => state.status = error,
            }
            #[cfg(not(windows))]
            {
                state.status = "Mode revert is only available on Windows".to_owned();
            }
        }
        120 if ((wparam >> 16) & 0xffff) == 1 => {
            let index = unsafe { SendMessageW(GetDlgItem(hwnd, 120), 0x0147, 0, 0) };
            if index >= 0 {
                if let Err(error) = state.select_os_display_resolution(index as usize) {
                    state.status = error;
                }
                refresh_display_controls(hwnd, state);
            }
        }
        121 if ((wparam >> 16) & 0xffff) == 1 => {
            let index = unsafe { SendMessageW(GetDlgItem(hwnd, 121), 0x0147, 0, 0) };
            if index >= 0 {
                if let Err(error) = state.select_os_display_refresh(index as usize) {
                    state.status = error;
                }
                refresh_display_controls(hwnd, state);
            }
        }
        _ => {}
    }
}

/// Command ids 124/126: profile value / per-app edit fields.
fn handle_command_edit_fields(hwnd: Hwnd, state: &mut GuiState, id: usize) {
    match id {
        124 => {
            let value = read_dlg_text(hwnd, 123);
            match state.set_selected_profile_value(&value) {
                Ok(()) => {
                    state.status = "Profile value validated and saved in memory; driver apply is NOT SUPPORTED".to_owned();
                }
                Err(error) => state.status = error,
            }
        }
        126 => {
            let executable = read_dlg_text(hwnd, 125);
            match state.select_profile_app(&executable) {
                Ok(()) => {
                    state.status = format!(
                        "Selected app profile {}",
                        state.selected_profile_app.as_deref().unwrap_or("")
                    );
                }
                Err(error) => state.status = error,
            }
        }
        _ => {}
    }
}

/// Timer ids 2 (mode-query expiry), 1 (auto-refresh), 3 (mode
/// revert poll), 4 (worker expiry). `None` falls to DefWindowProc.
fn handle_timer(hwnd: Hwnd, state_ptr: *mut GuiState, wparam: Wparam) -> Option<Lresult> {
    match wparam {
        2 => {
            let state = unsafe { &mut *state_ptr };
            state
                .display_mode_query
                .expire_after(std::time::Duration::from_secs(10));
            if state.poll_display_mode_query() {
                refresh_display_controls(hwnd, state);
                unsafe { InvalidateRect(hwnd, ptr::null(), 1) };
            }
            Some(0)
        }
        1 if unsafe { (*state_ptr).auto_refresh } => {
            let state = unsafe { &mut *state_ptr };
            start_gui_refresh(hwnd, state);
            unsafe {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            Some(0)
        }
        3 => {
            let state = unsafe { &mut *state_ptr };
            #[cfg(windows)]
            if let Err(error) = state.poll_os_display_revert(
                super::super::monotonic_seconds(),
                &mut crate::display_modes::WindowsModeApplyBackend,
            ) {
                state.status = error;
            }
            unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
            Some(0)
        }
        4 => {
            let state = unsafe { &mut *state_ptr };
            if state
                .worker_slot
                .expire_after(std::time::Duration::from_secs(15))
            {
                let _ = state.apply_worker_result();
                unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
            }
            Some(0)
        }
        _ => None,
    }
}

/// Navigation pane click: select page, reset scroll, refresh.
fn handle_lbuttondown(hwnd: Hwnd, state_ptr: *mut GuiState, lparam: Lparam) -> Lresult {
    let x = i32::from(lparam as i16);
    let y = i32::from((lparam >> 16) as i16);
    if (0..230).contains(&x) && y >= 28 {
        let index = ((y - 28) / 52) as usize;
        if let Some(page) = NavPage::ALL.get(index) {
            let state = unsafe { &mut *state_ptr };
            state.page = *page;
            state.scroll_offset = 0;
            start_gui_refresh(hwnd, state);
            unsafe { InvalidateRect(hwnd, ptr::null(), 1) };
        }
    }
    0
}

/// Keyboard navigation/scrolling for the page list.
fn handle_keydown(hwnd: Hwnd, state_ptr: *mut GuiState, wparam: Wparam) -> Lresult {
    let state = unsafe { &mut *state_ptr };
    let current = NavPage::ALL
        .iter()
        .position(|page| *page == state.page)
        .unwrap_or(0);
    let next = match wparam as u32 {
        0x26 => Some(current.saturating_sub(1)),
        0x28 => Some((current + 1).min(NavPage::ALL.len().saturating_sub(1))),
        0x0d => Some(current),
        0x21 => {
            state.scroll_offset = state.scroll_offset.saturating_sub(12);
            None
        }
        0x22 => {
            let count = state.render_page().lines.len();
            state.scroll_offset = state
                .scroll_offset
                .saturating_add(12)
                .min(count.saturating_sub(16));
            None
        }
        0x24 => {
            state.scroll_offset = 0;
            None
        }
        0x23 => {
            let count = state.render_page().lines.len();
            state.scroll_offset = count.saturating_sub(16);
            None
        }
        _ => None,
    };
    if let Some(page) = next.and_then(|index| NavPage::ALL.get(index)) {
        state.page = *page;
        state.scroll_offset = 0;
        start_gui_refresh(hwnd, state);
        unsafe { InvalidateRect(hwnd, ptr::null(), 1) };
    }
    unsafe { InvalidateRect(hwnd, ptr::null(), 1) };
    0
}

/// Mouse-wheel scrolling of the page body.
fn handle_mousewheel(hwnd: Hwnd, state_ptr: *mut GuiState, wparam: Wparam) -> Lresult {
    let state = unsafe { &mut *state_ptr };
    let delta = ((wparam >> 16) as u16) as i16;
    let count = state.render_page().lines.len();
    state.scroll_offset = if delta > 0 {
        state.scroll_offset.saturating_sub(3)
    } else {
        state
            .scroll_offset
            .saturating_add(3)
            .min(count.saturating_sub(16))
    };
    unsafe { InvalidateRect(hwnd, ptr::null(), 1) };
    0
}

/// Paints navigation titles, page lines, and the status line.
fn handle_paint(hwnd: Hwnd, state_ptr: *mut GuiState) -> Lresult {
    let mut paint = PaintStruct {
        dc: ptr::null_mut(),
        erase: 0,
        paint: Rect::default(),
        restore: 0,
        inc_update: 0,
        reserved: [0; 32],
    };
    let dc = unsafe { BeginPaint(hwnd, &mut paint) };
    let page = unsafe { (*state_ptr).page };
    for (index, nav) in NavPage::ALL.iter().enumerate() {
        draw_text(dc, 20, 28 + index as i32 * 52, nav.title());
    }
    draw_text(dc, 245, 28, page.title());
    let view = unsafe { (*state_ptr).render_page() };
    for (index, line) in view
        .lines
        .iter()
        .skip(unsafe { (*state_ptr).scroll_offset })
        .take(16)
        .enumerate()
    {
        draw_text(dc, 245, 72 + index as i32 * 28, line);
    }
    let status = unsafe { (*state_ptr).status.clone() };
    draw_text(dc, 245, 550, &status);
    unsafe {
        EndPaint(hwnd, &paint);
    }
    0
}

/// Reverts a pending mode apply, stops timers, quits.
fn handle_destroy(hwnd: Hwnd, state_ptr: *mut GuiState) -> Lresult {
    #[cfg(windows)]
    if unsafe {
        !state_ptr.is_null()
            && (*state_ptr)
                .display_mode_apply
                .seconds_remaining(super::super::monotonic_seconds())
                .is_some()
    } {
        let state = unsafe { &mut *state_ptr };
        let _ = state.revert_os_display_mode(&mut crate::display_modes::WindowsModeApplyBackend);
    }
    unsafe {
        KillTimer(hwnd, 1);
        KillTimer(hwnd, 2);
        KillTimer(hwnd, 3);
        KillTimer(hwnd, 4);
        PostQuitMessage(0);
    }
    0
}
