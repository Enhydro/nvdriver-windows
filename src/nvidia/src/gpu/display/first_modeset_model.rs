//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` offline rehearsal of the
//! first real-panel modeset (gate 5): one deterministic composition of the
//! existing display models for displayId `0x800` (DP-A), an HBR3-capable
//! sink, an EDID-native 1920x1080@60 mode, an untrained link, and no active
//! head after reset.
//!
//! Pipeline, in the exact order the KMD lead mirrors against guest klog:
//! `head_readback` decode (`SYSTEM_GET_ACTIVE` / connect state / OR+DFP
//! info) -> `edid` + `mode_list` (pick 1920x1080@60) -> `rm_display_ctrl`
//! codecs + `dp_train_sequence` planner executed against an in-model
//! scripted DPCD sink -> deny-by-default `hw_gate` -> G5-2
//! `evo_method_stream::encode_1080p60` owner/Core/Window method arrays ->
//! `present_model` latch. No step performs
//! I/O; every step lands in a bounded [`Trace`] tagged read-only, mutating,
//! decision, or rollback, with the expected readback in `expected`, so the
//! trace is byte-comparable against a guest run.
//!
//! Fail-closed rules: the EVO UPDATE pair is never planned until training
//! reads back trained *and* aligned (`ExpectTrained`), the trained payload
//! covers the mode, and `hw_gate::evaluate_gate` allows the kick. Any
//! abort appends reverse-order rollback steps (EVO teardown, then AUX
//! power D3, then link-config clear) for exactly the mutating prefix that
//! ran. Evidence: `[A]` static composition only; tests `[V]` offline.

mod types;
pub use types::*;

mod config;
pub use config::*;

mod trace;
pub use trace::*;

mod sink;
pub use sink::*;

mod report;
pub use report::*;

mod run_modeset;
pub use run_modeset::*;

mod method_stream;
pub use method_stream::*;

mod gate_ladder;
pub use gate_ladder::*;

mod e2e_types;
pub use e2e_types::*;

mod e2e_run;
pub use e2e_run::*;

#[cfg(test)]
use crate::gpu::display::dp_train_sequence::TrainConfig;

#[cfg(test)]
use crate::gpu::display::edid;

#[cfg(test)]
use crate::gpu::display::evo_core::DpRate;

#[cfg(test)]
use crate::gpu::display::evo_core::FirstDpMode;

#[cfg(test)]
use crate::gpu::display::evo_core::Generation;

#[cfg(test)]
use crate::gpu::display::evo_core::TrainedDpLink;

#[cfg(test)]
use crate::gpu::display::mode_list;

#[cfg(test)]
use crate::gpu::display::scanout_plan::ScanoutArch;

#[cfg(test)]
use crate::gpu::display::evo_method_stream;

#[cfg(test)]
use crate::gpu::display::gate5_rm_sequence_model;

#[cfg(test)]
use crate::gpu::display::gate5_rollback_model;

#[cfg(test)]
use crate::gpu::display::gate5_rollback_model::ForwardStep;

#[cfg(test)]
use crate::hw_gate;

#[cfg(test)]
use crate::hw_gate::GateDecision;

#[cfg(test)]
use method_stream::method_dwords_digest;

#[cfg(test)]
#[path = "first_modeset_model/tests.rs"]
mod tests;
