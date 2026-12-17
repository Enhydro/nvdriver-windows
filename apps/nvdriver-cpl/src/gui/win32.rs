//! Native Win32 window, message loop, and controls (Windows only).
//! All hardware access goes through the read-only backend trait;
//! this module only presents `GuiState`/`page_model` output.

mod controls;
mod dialog;
mod ffi;
mod jobs;
mod proc;
mod run;

pub use run::run;
