use super::super::super::GuiState;
use super::super::controls::refresh_display_controls;
use super::super::ffi::*;
use super::super::jobs::{start_diagnostic_export, start_gui_refresh};

/// Reads a dialog edit control's text (bounded, lossy UTF-16).
pub(super) fn read_dlg_text(hwnd: Hwnd, id: i32) -> String {
    let edit = unsafe { GetDlgItem(hwnd, id) };
    let length = unsafe { GetWindowTextLengthW(edit) }.clamp(0, 1024);
    let mut buffer = vec![0u16; length as usize + 1];
    let written = unsafe { GetWindowTextW(edit, buffer.as_mut_ptr(), buffer.len() as i32) };
    String::from_utf16_lossy(buffer.get(..written.max(0) as usize).unwrap_or_default())
}

/// Command ids 100-102: next adapter, refresh now, auto-refresh.
pub(super) fn handle_command_top(hwnd: Hwnd, state: &mut GuiState, id: usize) {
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
pub(super) fn handle_command_profiles(hwnd: Hwnd, state: &mut GuiState, id: usize) {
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
pub(super) fn handle_command_display(hwnd: Hwnd, state: &mut GuiState, wparam: Wparam) {
    match wparam & 0xffff {
        116 => match state.cycle_os_display_mode() {
            Ok(()) => refresh_display_controls(hwnd, state),
            Err(error) => state.status = error,
        },
        117 => {
            #[cfg(windows)]
            match state.begin_os_display_mode_apply(
                super::super::super::monotonic_seconds(),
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
pub(super) fn handle_command_edit_fields(hwnd: Hwnd, state: &mut GuiState, id: usize) {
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
