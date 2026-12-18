use super::super::super::{GuiState, NavPage};
use super::super::controls::draw_text;
use super::super::ffi::*;
use std::ptr;

/// Paints navigation titles, page lines, and the status line.
pub(super) fn handle_paint(hwnd: Hwnd, state_ptr: *mut GuiState) -> Lresult {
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
pub(super) fn handle_destroy(hwnd: Hwnd, state_ptr: *mut GuiState) -> Lresult {
    #[cfg(windows)]
    if unsafe {
        !state_ptr.is_null()
            && (*state_ptr)
                .display_mode_apply
                .seconds_remaining(super::super::super::monotonic_seconds())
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
