use super::super::super::{GuiState, NavPage};
use super::super::controls::refresh_display_controls;
use super::super::ffi::*;
use super::super::jobs::start_gui_refresh;
use std::ptr;

/// Timer ids 2 (mode-query expiry), 1 (auto-refresh), 3 (mode
/// revert poll), 4 (worker expiry). `None` falls to DefWindowProc.
pub(super) fn handle_timer(
    hwnd: Hwnd,
    state_ptr: *mut GuiState,
    wparam: Wparam,
) -> Option<Lresult> {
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
                super::super::super::monotonic_seconds(),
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
pub(super) fn handle_lbuttondown(hwnd: Hwnd, state_ptr: *mut GuiState, lparam: Lparam) -> Lresult {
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
pub(super) fn handle_keydown(hwnd: Hwnd, state_ptr: *mut GuiState, wparam: Wparam) -> Lresult {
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
pub(super) fn handle_mousewheel(hwnd: Hwnd, state_ptr: *mut GuiState, wparam: Wparam) -> Lresult {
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
