//! Native window creation and the Win32 message loop.

use super::super::GuiState;
use super::controls::refresh_display_controls;
use super::ffi::*;
use super::jobs::start_gui_refresh;
use super::proc::window_proc;
use std::ffi::c_void;
use std::ptr;

/// Registers the main window class; returns its wide name.
fn register_main_class(instance: Hinstance) -> Result<Vec<u16>, String> {
    let class_name: Vec<u16> = "NvDriverControlPanel\0".encode_utf16().collect();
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
    Ok(class_name)
}

/// Creates the main window around the boxed GUI state.
fn create_main_window(
    instance: Hinstance,
    class_name: &[u16],
    title: &[u16],
    param: *mut c_void,
) -> Result<Hwnd, String> {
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
    Ok(hwnd)
}

/// Top toolbar buttons (adapter/refresh/profile actions).
fn create_toolbar_controls(hwnd: Hwnd, instance: Hinstance) {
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
}

/// Profile scope/value static labels and the value edit row.
fn create_profile_controls(hwnd: Hwnd, instance: Hinstance) {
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
}

/// Per-application executable edit row and Select App button.
fn create_app_controls(hwnd: Hwnd, instance: Hinstance) {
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
    let button_class: Vec<u16> = "BUTTON\0".encode_utf16().collect();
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
}

/// App/export buttons and OS display-mode buttons.
fn create_secondary_controls(hwnd: Hwnd, instance: Hinstance) {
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
}

/// Resolution/refresh labels and combo boxes.
fn create_mode_controls(hwnd: Hwnd, instance: Hinstance) {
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
}

/// Populates display controls, shows the window, starts timers.
fn show_window_and_start_timers(hwnd: Hwnd, state: &GuiState) {
    refresh_display_controls(hwnd, state);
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
}

/// Runs the blocking Win32 message loop until quit.
fn run_message_loop() {
    let mut message = Msg::default();
    while unsafe { GetMessageW(&mut message, ptr::null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

pub fn run(state: &mut GuiState) -> Result<(), String> {
    let instance = unsafe { GetModuleHandleW(ptr::null()) };
    let class_name = register_main_class(instance)?;
    let title: Vec<u16> = "nvdriver Control Panel\0".encode_utf16().collect();
    let boxed = Box::new(state.clone());
    let param = Box::into_raw(boxed).cast::<c_void>();
    let hwnd = create_main_window(instance, &class_name, &title, param)?;
    let state_window = unsafe { &mut *param.cast::<GuiState>() };
    if let Err(error) = state_window.display_mode_query.start(hwnd as usize) {
        state_window.status = error;
    }
    start_gui_refresh(hwnd, state_window);
    create_toolbar_controls(hwnd, instance);
    create_profile_controls(hwnd, instance);
    create_app_controls(hwnd, instance);
    create_secondary_controls(hwnd, instance);
    create_mode_controls(hwnd, instance);
    show_window_and_start_timers(hwnd, state_window);
    run_message_loop();
    Ok(())
}
