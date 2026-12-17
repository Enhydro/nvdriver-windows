//! Native Win32 window, message loop, and controls (Windows only).
//! All hardware access goes through the read-only backend trait;
//! this module only presents `GuiState`/`page_model` output.

use super::{GuiRefreshData, GuiState, GuiWorkerResult, NavPage};
use crate::backend::{GpuControlBackend, MockBackend, WinBackend};

fn with_backend<T>(mock: bool, action: impl FnOnce(&mut dyn GpuControlBackend) -> T) -> T {
    if mock {
        action(&mut MockBackend::default())
    } else {
        action(&mut WinBackend::for_diagnostics())
    }
}

fn start_gui_refresh(hwnd: Hwnd, state: &mut GuiState) {
    let Some(generation) = state.worker_slot.begin() else {
        return;
    };
    let slot = state.worker_slot.clone();
    let mut working = state.clone();
    let mock = state.mock_backend;
    let hwnd_value = hwnd as usize;
    let spawn = std::thread::Builder::new()
        .name("nvdriver-cpl-readonly-refresh".to_owned())
        .spawn(move || {
            with_backend(mock, |backend| working.refresh(backend));
            let data = GuiRefreshData::from_state(&working);
            if slot.complete(generation, GuiWorkerResult::Refresh(Box::new(data))) {
                // SAFETY: the window is represented as an integer across the worker boundary;
                // no pointer is sent in the message.
                unsafe { PostMessageW(hwnd_value as Hwnd, WM_GUI_JOB_COMPLETE, 0, 0) };
            }
        });
    if let Err(error) = spawn {
        state.worker_slot.complete(
            generation,
            GuiWorkerResult::Failure(format!("start read-only query worker: {error}")),
        );
        unsafe { PostMessageW(hwnd, WM_GUI_JOB_COMPLETE, 0, 0) };
    }
}

fn start_diagnostic_export(hwnd: Hwnd, state: &mut GuiState) {
    let Some(generation) = state.worker_slot.begin() else {
        state.status = "A read-only query is already running".to_owned();
        return;
    };
    let slot = state.worker_slot.clone();
    let mock = state.mock_backend;
    let profiles = state.profiles.clone();
    let excerpt = state.klog_excerpt.clone();
    let path = std::path::PathBuf::from("nvdriver-cpl-diagnostics.json");
    let hwnd_value = hwnd as usize;
    let spawn = std::thread::Builder::new()
        .name("nvdriver-cpl-diagnostic-export".to_owned())
        .spawn(move || {
            let result = with_backend(mock, |backend| {
                let mut bundle = crate::diagnostics::collect(backend, &profiles);
                let encoded = excerpt
                    .iter()
                    .map(|line| crate::json::quote(line))
                    .collect::<Vec<_>>()
                    .join(",");
                if let Some(position) = bundle.rfind('}') {
                    bundle.insert_str(
                        position,
                        &format!(",\"klog_excerpt\":[{encoded}],\"klog_excerpt_source\":\"KMD read-only ring query; may be overwritten\""),
                    );
                }
                std::fs::write(&path, bundle)
                    .map_err(|error| format!("write {}: {error}", path.display()))?;
                Ok(path)
            });
            if slot.complete(generation, GuiWorkerResult::Export(result)) {
                // SAFETY: the window is represented as an integer across the worker boundary;
                // no pointer is sent in the message.
                unsafe { PostMessageW(hwnd_value as Hwnd, WM_GUI_JOB_COMPLETE, 0, 0) };
            }
        });
    if let Err(error) = spawn {
        state.worker_slot.complete(
            generation,
            GuiWorkerResult::Failure(format!("start diagnostic export worker: {error}")),
        );
        unsafe { PostMessageW(hwnd, WM_GUI_JOB_COMPLETE, 0, 0) };
    }
}
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

type Hwnd = *mut c_void;
type Hinstance = *mut c_void;
type Lresult = isize;
type Wparam = usize;
type Lparam = isize;
const WM_DESTROY: u32 = 2;
const WM_PAINT: u32 = 0x000f;
const WM_COMMAND: u32 = 0x0111;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_TIMER: u32 = 0x0113;
const WM_KEYDOWN: u32 = 0x0100;
const WM_MOUSEWHEEL: u32 = 0x020a;
const WM_SETTINGCHANGE: u32 = 0x001a;
const WM_THEMECHANGED: u32 = 0x031a;
const WM_DISPLAY_MODE_COMPLETE: u32 = crate::display_modes::WM_DISPLAY_MODE_COMPLETE;
const WM_GUI_JOB_COMPLETE: u32 = 0x8000 + 42;
const GWLP_USERDATA: i32 = -21;

#[repr(C)]
struct WndClassW {
    style: u32,
    wnd_proc: Option<unsafe extern "system" fn(Hwnd, u32, Wparam, Lparam) -> Lresult>,
    cls_extra: i32,
    wnd_extra: i32,
    instance: Hinstance,
    icon: *mut c_void,
    cursor: *mut c_void,
    background: *mut c_void,
    menu_name: *const u16,
    class_name: *const u16,
}
#[repr(C)]
#[derive(Default)]
struct Point {
    x: i32,
    y: i32,
}
#[repr(C)]
struct Msg {
    hwnd: Hwnd,
    message: u32,
    wparam: Wparam,
    lparam: Lparam,
    time: u32,
    point: Point,
    private: u32,
}
#[repr(C)]
struct PaintStruct {
    dc: *mut c_void,
    erase: i32,
    paint: Rect,
    restore: i32,
    inc_update: i32,
    reserved: [u8; 32],
}
#[repr(C)]
#[derive(Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

pub fn run(state: &mut GuiState) -> Result<(), String> {
    let instance = unsafe { GetModuleHandleW(ptr::null()) };
    let class_name: Vec<u16> = "NvDriverControlPanel\0".encode_utf16().collect();
    let title: Vec<u16> = "nvdriver Control Panel\0".encode_utf16().collect();
    let class = WndClassW {
        style: 0,
        wnd_proc: Some(window_proc),
        cls_extra: 0,
        wnd_extra: 0,
        instance,
        icon: ptr::null_mut(),
        cursor: ptr::null_mut(),
        background: 6usize as *mut c_void,
        menu_name: ptr::null(),
        class_name: class_name.as_ptr(),
    };
    if unsafe { RegisterClassW(&class) } == 0 {
        return Err("RegisterClassW failed".to_owned());
    }
    let boxed = Box::new(state.clone());
    let param = Box::into_raw(boxed).cast::<c_void>();
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            0x10cf0000,
            100,
            100,
            940,
            750,
            ptr::null_mut(),
            ptr::null_mut(),
            instance,
            param,
        )
    };
    if hwnd.is_null() {
        unsafe {
            drop(Box::from_raw(param.cast::<GuiState>()));
        }
        return Err("CreateWindowExW failed".to_owned());
    }
    let state_window = unsafe { &mut *param.cast::<GuiState>() };
    if let Err(error) = state_window.display_mode_query.start(hwnd as usize) {
        state_window.status = error;
    }
    start_gui_refresh(hwnd, state_window);
    for (id, label, x) in [
        (100usize, "Next Adapter", 18),
        (101, "Refresh Now", 150),
        (102, "Auto-Refresh (1s)", 282),
        (110, "Next Setting", 445),
        (111, "Cycle Value", 577),
        (112, "Save", 709),
        (113, "Reload", 797),
    ] {
        let class: Vec<u16> = "BUTTON\0".encode_utf16().collect();
        let text: Vec<u16> = format!("{label}\0").encode_utf16().collect();
        unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                text.as_ptr(),
                0x5000_0000,
                x,
                565,
                124,
                30,
                hwnd,
                id as *mut c_void,
                instance,
                ptr::null_mut(),
            );
        }
    }
    for (label, x, width) in [("Profile scope", 18, 124), ("Profile value", 150, 300)] {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let text: Vec<u16> = format!("{label}\0").encode_utf16().collect();
        unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                text.as_ptr(),
                0x5000_0000,
                x,
                618,
                width,
                18,
                hwnd,
                ptr::null_mut(),
                instance,
                ptr::null_mut(),
            );
        }
    }
    let edit_class: Vec<u16> = "EDIT\0".encode_utf16().collect();
    unsafe {
        CreateWindowExW(
            0x0000_0008,
            edit_class.as_ptr(),
            ptr::null(),
            0x5001_0000,
            150,
            638,
            300,
            27,
            hwnd,
            123usize as *mut c_void,
            instance,
            ptr::null_mut(),
        );
    }
    let button_class: Vec<u16> = "BUTTON\0".encode_utf16().collect();
    let set_value_label: Vec<u16> = "Set Value\0".encode_utf16().collect();
    unsafe {
        CreateWindowExW(
            0,
            button_class.as_ptr(),
            set_value_label.as_ptr(),
            0x5000_0000,
            460,
            638,
            112,
            30,
            hwnd,
            124usize as *mut c_void,
            instance,
            ptr::null_mut(),
        );
    }
    let scope_label: Vec<u16> = "Switch Scope\0".encode_utf16().collect();
    unsafe {
        CreateWindowExW(
            0,
            button_class.as_ptr(),
            scope_label.as_ptr(),
            0x5000_0000,
            18,
            638,
            124,
            30,
            hwnd,
            122usize as *mut c_void,
            instance,
            ptr::null_mut(),
        );
    }
    let app_label: Vec<u16> = "Per-app executable (for example game.exe)\0"
        .encode_utf16()
        .collect();
    let static_class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    unsafe {
        CreateWindowExW(
            0,
            static_class.as_ptr(),
            app_label.as_ptr(),
            0x5000_0000,
            150,
            672,
            300,
            18,
            hwnd,
            ptr::null_mut(),
            instance,
            ptr::null_mut(),
        );
    }
    let app_edit_class: Vec<u16> = "EDIT\0".encode_utf16().collect();
    unsafe {
        CreateWindowExW(
            0x0000_0008,
            app_edit_class.as_ptr(),
            ptr::null(),
            0x5001_0000,
            150,
            692,
            300,
            27,
            hwnd,
            125usize as *mut c_void,
            instance,
            ptr::null_mut(),
        );
    }
    let app_button_label: Vec<u16> = "Select App\0".encode_utf16().collect();
    unsafe {
        CreateWindowExW(
            0,
            button_class.as_ptr(),
            app_button_label.as_ptr(),
            0x5000_0000,
            460,
            692,
            112,
            30,
            hwnd,
            126usize as *mut c_void,
            instance,
            ptr::null_mut(),
        );
    }
    for (id, label, x) in [(114usize, "Next App", 18), (115, "Export Diagnostics", 150)] {
        let class: Vec<u16> = "BUTTON\0".encode_utf16().collect();
        let text: Vec<u16> = format!("{label}\0").encode_utf16().collect();
        unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                text.as_ptr(),
                0x5000_0000,
                x,
                602,
                132,
                30,
                hwnd,
                id as *mut c_void,
                instance,
                ptr::null_mut(),
            );
        }
    }
    for (id, label, x) in [
        (116usize, "Next OS Mode", 300),
        (117, "Apply Mode", 430),
        (118, "Keep Mode", 560),
        (119, "Revert Mode", 690),
    ] {
        let class: Vec<u16> = "BUTTON\0".encode_utf16().collect();
        let text: Vec<u16> = format!("{label}\0").encode_utf16().collect();
        unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                text.as_ptr(),
                0x5000_0000,
                x,
                602,
                124,
                30,
                hwnd,
                id as *mut c_void,
                instance,
                ptr::null_mut(),
            );
        }
    }
    for (label, x) in [("Resolution", 245), ("Refresh rate (Hz)", 485)] {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let text: Vec<u16> = format!("{label}\0").encode_utf16().collect();
        unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                text.as_ptr(),
                0x5000_0000,
                x,
                42,
                220,
                20,
                hwnd,
                ptr::null_mut(),
                instance,
                ptr::null_mut(),
            );
        }
    }
    for (id, x) in [(120usize, 245), (121, 485)] {
        let class: Vec<u16> = "COMBOBOX\0".encode_utf16().collect();
        unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                ptr::null(),
                0x5000_0003 | 0x0020_0000,
                x,
                64,
                220,
                180,
                hwnd,
                id as *mut c_void,
                instance,
                ptr::null_mut(),
            );
        }
    }
    refresh_display_controls(hwnd, state_window);
    unsafe {
        ShowWindow(hwnd, 1);
        UpdateWindow(hwnd);
        SetFocus(hwnd);
        SetTimer(hwnd, 2, 1000, None);
        SetTimer(hwnd, 3, 1000, None);
        SetTimer(hwnd, 4, 1000, None);
        if state.auto_refresh {
            SetTimer(hwnd, 1, 1000, None);
        }
    }
    let mut message = Msg::default();
    while unsafe { GetMessageW(&mut message, ptr::null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

unsafe extern "system" fn window_proc(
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
                100 => {
                    if !state.adapters.is_empty() {
                        let next = state
                            .selected_adapter_id
                            .and_then(|id| state.adapters.iter().position(|a| a.adapter_id == id))
                            .map_or(0, |i| (i + 1) % state.adapters.len());
                        if let Some(adapter) = state.adapters.get(next) {
                            let adapter_id = adapter.adapter_id;
                            state.selected_adapter_id = Some(adapter_id);
                            state.status =
                                format!("Selected adapter {adapter_id:#x}; querying in worker");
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
                110 => {
                    let next = (state.selected_profile_setting + 1)
                        % crate::profiles::SETTING_SCHEMA.len();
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
                116 => match state.cycle_os_display_mode() {
                    Ok(()) => refresh_display_controls(hwnd, state),
                    Err(error) => state.status = error,
                },
                117 => {
                    #[cfg(windows)]
                    match state.begin_os_display_mode_apply(
                        super::monotonic_seconds(),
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
                            } else if let Err(error) = state.revert_os_display_mode(
                                &mut crate::display_modes::WindowsModeApplyBackend,
                            ) {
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
                    match state
                        .revert_os_display_mode(&mut crate::display_modes::WindowsModeApplyBackend)
                    {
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
                122 => {
                    state.toggle_profile_scope();
                    state.status = format!("Profile scope: {:?}", state.profile_scope);
                }
                124 => {
                    let edit = unsafe { GetDlgItem(hwnd, 123) };
                    let length = unsafe { GetWindowTextLengthW(edit) }.clamp(0, 1024);
                    let mut buffer = vec![0u16; length as usize + 1];
                    let written =
                        unsafe { GetWindowTextW(edit, buffer.as_mut_ptr(), buffer.len() as i32) };
                    let value = String::from_utf16_lossy(
                        buffer.get(..written.max(0) as usize).unwrap_or_default(),
                    );
                    match state.set_selected_profile_value(&value) {
                        Ok(()) => {
                            state.status = "Profile value validated and saved in memory; driver apply is NOT SUPPORTED".to_owned();
                        }
                        Err(error) => state.status = error,
                    }
                }
                126 => {
                    let edit = unsafe { GetDlgItem(hwnd, 125) };
                    let length = unsafe { GetWindowTextLengthW(edit) }.clamp(0, 1024);
                    let mut buffer = vec![0u16; length as usize + 1];
                    let written =
                        unsafe { GetWindowTextW(edit, buffer.as_mut_ptr(), buffer.len() as i32) };
                    let executable = String::from_utf16_lossy(
                        buffer.get(..written.max(0) as usize).unwrap_or_default(),
                    );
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
        WM_TIMER if !state_ptr.is_null() && wparam == 2 => {
            let state = unsafe { &mut *state_ptr };
            state
                .display_mode_query
                .expire_after(std::time::Duration::from_secs(10));
            if state.poll_display_mode_query() {
                refresh_display_controls(hwnd, state);
                unsafe { InvalidateRect(hwnd, ptr::null(), 1) };
            }
            0
        }
        WM_TIMER if !state_ptr.is_null() && wparam == 1 && unsafe { (*state_ptr).auto_refresh } => {
            let state = unsafe { &mut *state_ptr };
            start_gui_refresh(hwnd, state);
            unsafe {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_TIMER if !state_ptr.is_null() && wparam == 3 => {
            let state = unsafe { &mut *state_ptr };
            #[cfg(windows)]
            if let Err(error) = state.poll_os_display_revert(
                super::monotonic_seconds(),
                &mut crate::display_modes::WindowsModeApplyBackend,
            ) {
                state.status = error;
            }
            unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
            0
        }
        WM_TIMER if !state_ptr.is_null() && wparam == 4 => {
            let state = unsafe { &mut *state_ptr };
            if state
                .worker_slot
                .expire_after(std::time::Duration::from_secs(15))
            {
                let _ = state.apply_worker_result();
                unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
            }
            0
        }
        WM_LBUTTONDOWN if !state_ptr.is_null() => {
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
        WM_KEYDOWN if !state_ptr.is_null() => {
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
            if let Some(index) = next {
                if let Some(page) = NavPage::ALL.get(index) {
                    state.page = *page;
                    state.scroll_offset = 0;
                    start_gui_refresh(hwnd, state);
                    unsafe { InvalidateRect(hwnd, ptr::null(), 1) };
                }
            }
            unsafe { InvalidateRect(hwnd, ptr::null(), 1) };
            0
        }
        WM_MOUSEWHEEL if !state_ptr.is_null() => {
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
        WM_SETTINGCHANGE | WM_THEMECHANGED => {
            unsafe { InvalidateRect(hwnd, ptr::null(), 1) };
            0
        }
        WM_PAINT if !state_ptr.is_null() => {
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
        WM_DESTROY => {
            #[cfg(windows)]
            if unsafe {
                !state_ptr.is_null()
                    && (*state_ptr)
                        .display_mode_apply
                        .seconds_remaining(super::monotonic_seconds())
                        .is_some()
            } {
                let state = unsafe { &mut *state_ptr };
                let _ = state
                    .revert_os_display_mode(&mut crate::display_modes::WindowsModeApplyBackend);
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

fn draw_text(dc: *mut c_void, x: i32, y: i32, text: &str) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        SetTextColor(dc, GetSysColor(8));
        SetBkMode(dc, 1);
        TextOutW(dc, x, y, wide.as_ptr(), wide.len() as i32);
    }
}

fn refresh_display_controls(hwnd: Hwnd, state: &GuiState) {
    let resolutions = state
        .os_display_modes
        .as_ref()
        .map(super::os_resolutions)
        .unwrap_or_default();
    let resolution_labels = resolutions
        .iter()
        .map(|(width, height)| format!("{width} x {height}"))
        .collect::<Vec<_>>();
    set_combo_items(
        hwnd,
        120,
        &resolution_labels,
        state.selected_display_resolution_index,
    );

    let refresh_labels = state
        .os_display_modes
        .as_ref()
        .and_then(|catalog| {
            let resolution = resolutions.get(state.selected_display_resolution_index)?;
            Some(
                super::os_mode_choices(catalog)
                    .into_iter()
                    .filter(|(_, mode)| (mode.width, mode.height) == *resolution)
                    .map(|(_, mode)| {
                        let rate = if mode.refresh_hz == 0 {
                            "OS default/unspecified".to_owned()
                        } else {
                            format!("{} Hz", mode.refresh_hz)
                        };
                        format!(
                            "{rate} — {} bpp, orientation {}",
                            mode.bits_per_pixel, mode.orientation
                        )
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .unwrap_or_default();
    set_combo_items(
        hwnd,
        121,
        &refresh_labels,
        state.selected_display_refresh_index,
    );
}

fn set_combo_items(hwnd: Hwnd, id: usize, items: &[String], selected: usize) {
    let combo = unsafe { GetDlgItem(hwnd, id as i32) };
    if combo.is_null() {
        return;
    }
    unsafe { SendMessageW(combo, 0x014b, 0, 0) };
    for item in items {
        let wide: Vec<u16> = item.encode_utf16().chain([0]).collect();
        unsafe { SendMessageW(combo, 0x0143, 0, wide.as_ptr() as isize) };
    }
    if selected < items.len() {
        unsafe { SendMessageW(combo, 0x014e, selected, 0) };
    }
}

#[repr(C)]
struct CreateStructW {
    create_params: *mut c_void,
    instance: Hinstance,
    menu: *mut c_void,
    parent: Hwnd,
    cy: i32,
    cx: i32,
    y: i32,
    x: i32,
    style: i32,
    name: *const u16,
    class: *const u16,
    ex_style: u32,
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
    fn RegisterClassW(class: *const WndClassW) -> u16;
    fn CreateWindowExW(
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
    fn DefWindowProcW(hwnd: Hwnd, message: u32, wparam: Wparam, lparam: Lparam) -> Lresult;
    fn ShowWindow(hwnd: Hwnd, command: i32) -> i32;
    fn UpdateWindow(hwnd: Hwnd) -> i32;
    fn SetFocus(hwnd: Hwnd) -> Hwnd;
    fn MessageBoxW(hwnd: Hwnd, text: *const u16, caption: *const u16, kind: u32) -> i32;
    fn GetDlgItem(hwnd: Hwnd, id: i32) -> Hwnd;
    fn SendMessageW(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> Lresult;
    fn PostMessageW(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> i32;
    fn GetWindowTextLengthW(hwnd: Hwnd) -> i32;
    fn GetWindowTextW(hwnd: Hwnd, text: *mut u16, max_count: i32) -> i32;
    fn GetSysColor(index: i32) -> u32;
    fn GetMessageW(message: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
    fn TranslateMessage(message: *const Msg) -> i32;
    fn DispatchMessageW(message: *const Msg) -> Lresult;
    fn BeginPaint(hwnd: Hwnd, paint: *mut PaintStruct) -> *mut c_void;
    fn EndPaint(hwnd: Hwnd, paint: *const PaintStruct) -> i32;
    fn InvalidateRect(hwnd: Hwnd, rect: *const Rect, erase: i32) -> i32;
    fn SetTimer(
        hwnd: Hwnd,
        id: usize,
        elapse: u32,
        callback: Option<unsafe extern "system" fn(Hwnd, u32, usize, u32)>,
    ) -> usize;
    fn KillTimer(hwnd: Hwnd, id: usize) -> i32;
    fn PostQuitMessage(exit_code: i32);
    fn GetWindowLongPtrW(hwnd: Hwnd, index: i32) -> isize;
    fn SetWindowLongPtrW(hwnd: Hwnd, index: i32, value: isize) -> isize;
}
#[link(name = "gdi32")]
unsafe extern "system" {
    fn TextOutW(dc: *mut c_void, x: i32, y: i32, text: *const u16, length: i32) -> i32;
    fn SetTextColor(dc: *mut c_void, color: u32) -> u32;
    fn SetBkMode(dc: *mut c_void, mode: i32) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Hinstance;
}
const _: usize = size_of::<WndClassW>();
