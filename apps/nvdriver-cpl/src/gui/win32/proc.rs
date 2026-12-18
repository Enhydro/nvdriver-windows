//! Window procedure: message dispatch to single-purpose
//! handlers for commands, timers, keyboard/mouse, paint, and
//! destruction. State lives in the boxed `GuiState` stored in
//! `GWLP_USERDATA` by the `WM_NCCREATE` (0x0081) path.

mod commands;
mod events;
mod paint;
mod window;

pub(super) use window::window_proc;
