//! Background read-only refresh/export workers for the native
//! GUI. Workers communicate results back by window message; no
//! raw pointers cross the thread boundary (window as integer).

use super::super::{GuiRefreshData, GuiState, GuiWorkerResult};
use super::ffi::*;
use crate::backend::{GpuControlBackend, MockBackend, WinBackend};

fn with_backend<T>(mock: bool, action: impl FnOnce(&mut dyn GpuControlBackend) -> T) -> T {
    if mock {
        action(&mut MockBackend::default())
    } else {
        action(&mut WinBackend::for_diagnostics())
    }
}

pub(super) fn start_gui_refresh(hwnd: Hwnd, state: &mut GuiState) {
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

pub(super) fn start_diagnostic_export(hwnd: Hwnd, state: &mut GuiState) {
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
