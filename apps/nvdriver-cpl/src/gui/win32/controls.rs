//! Native GUI control helpers: text drawing and the display
//! resolution/refresh combo-box population.

use super::super::GuiState;
use super::ffi::*;
use std::ffi::c_void;

pub(super) fn draw_text(dc: *mut c_void, x: i32, y: i32, text: &str) {
    let wide: Vec<u16> = text.encode_utf16().collect();
    unsafe {
        SetTextColor(dc, GetSysColor(8));
        SetBkMode(dc, 1);
        TextOutW(dc, x, y, wide.as_ptr(), wide.len() as i32);
    }
}

pub(super) fn refresh_display_controls(hwnd: Hwnd, state: &GuiState) {
    let resolutions = state
        .os_display_modes
        .as_ref()
        .map(super::super::os_resolutions)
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
                super::super::os_mode_choices(catalog)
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

pub(super) fn set_combo_items(hwnd: Hwnd, id: usize, items: &[String], selected: usize) {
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
