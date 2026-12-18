use std::fs;
use std::path::Path;

use nv_win_core::gpu::display::dp_link_model::LinkRate;
use nv_win_core::gpu::display::dp_train_sequence::{
    dp_train_sequence, LinkCaps, TrainInputs, TrainStep,
};
use nv_win_core::gpu::display::evo_core::{
    encode_core_modeset, CoreModeset, DpRate, FirstDpMode, Generation, RasterTiming, TrainedDpLink,
};
use nv_win_core::gpu::display::evo_gate_model::{action_for_gate, EvoGateAction};
use nv_win_core::gpu::display::evo_method_stream::{CORE_DWORDS, OWNER_DWORDS, WINDOW_DWORDS};
use nv_win_core::gpu::display::evo_window::{encode_window_flip_pre_blackwell, XrgbSurface};
use nv_win_core::gpu::display::first_modeset_model::{
    canonical_panel_edid, encode_rehearsal_method_stream, run_gate_ladder, run_modeset,
    ModesetConfig, ScriptedSink, StepTag, Trace,
};
use nv_win_core::hw_gate::{evaluate_gate, DenyReason, GateDecision, GateInputs};

/// Static sources scanned by the source-level checks (offline, read-only).
fn ampere_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/gsp_session/ampere.rs")
}
fn present_gate_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/dxgk/kmdod/present_gate.rs")
}
fn optin_state_rs() -> &'static str {
    source_pins::source("src/nvidia/src/optin_state.rs")
}
fn vblank_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/vblank_chain.rs")
}
const DXGK_RS: &str = include_str!("../../../../kernel-wddm/src/dxgk.rs");
fn permit_io_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/permit_io.rs")
}
fn gsp_session_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/gsp_session.rs")
}
fn ampere_s2_steps_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/gsp_session/ampere_s2_steps.rs")
}
fn ampere_s2_teardown_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/gsp_session/ampere_s2_teardown.rs")
}
fn notifier_bind_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/dxgk/notifier_bind.rs")
}
fn flip_program_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/flip_program.rs")
}
fn flip_chain_rs() -> &'static str {
    source_pins::source("src/nvidia/src/gpu/display/flip_chain_model.rs")
}
fn scanout_presenter_rs() -> &'static str {
    source_pins::source("src/nvidia/src/gpu/display/scanout_presenter.rs")
}
fn present_model_rs() -> &'static str {
    source_pins::source("src/nvidia/src/gpu/display/present_model.rs")
}

/// `NVC67D_DMA_METHOD_COUNT 27:18` / `NVC67D_DMA_METHOD_OFFSET 13:2`
/// (clc67d.h:64-65): byte offset of an incrementing method header.
fn method_of(header: u32) -> u32 {
    header & 0x3ffc
}

fn count_of(header: u32) -> u32 {
    (header >> 18) & 0x3ff
}

/// Method byte offsets of every (header, data) pair in a packet.
fn methods(words: &[u32]) -> Vec<u32> {
    words.chunks(2).map(|p| method_of(p[0])).collect()
}

fn value_of(words: &[u32], method: u32) -> Option<u32> {
    words
        .chunks(2)
        .find(|p| method_of(p[0]) == method)
        .map(|p| p[1])
}

fn rehearsal_words() -> (
    [u32; OWNER_DWORDS],
    [u32; CORE_DWORDS],
    [u32; WINDOW_DWORDS],
) {
    let cfg = ModesetConfig::panel_opted_in();
    let trained = nv_win_core::gpu::display::dp_train_sequence::TrainConfig {
        rate: LinkRate::Hbr2,
        lanes: 4,
        fec: false,
    };
    let mut owner = [0; OWNER_DWORDS];
    let mut core = [0; CORE_DWORDS];
    let mut window = [0; WINDOW_DWORDS];
    let mut edid = [0u8; 128];
    canonical_panel_edid(&mut edid);
    encode_rehearsal_method_stream(
        &cfg,
        trained,
        &edid,
        cfg.surface_gpu_va,
        &mut owner,
        &mut core,
        &mut window,
    )
    .unwrap();
    (owner, core, window)
}

fn timing_1080p60() -> RasterTiming {
    RasterTiming {
        active_width: 1920,
        active_height: 1080,
        total_width: 2200,
        total_height: 1125,
        h_sync_end: 43,
        v_sync_end: 4,
        h_blank_end: 191,
        v_blank_end: 40,
        h_blank_start: 2111,
        v_blank_start: 1120,
        pixel_clock_khz: 148_500,
    }
}

fn ampere_core(head: u8, window: u8, sor: u8) -> CoreModeset {
    CoreModeset {
        generation: Generation::Ampere,
        head,
        sor,
        sor_protocol: 8,
        display_id: 0x800,
        window,
        window_format_usage_bounds: 0x1,
        window_usage_bounds: 0x0011_0000 | 1920,
        control_or: 0x41,
        head_control: 0,
        output_scaler: 0x11,
        output_adjust_x: 0,
        output_adjust_y: 0,
        update_flags: 1,
        timing: timing_1080p60(),
    }
}

fn source_fn_body<'a>(src: &'a str, name: &str) -> &'a str {
    let pat = format!("fn {name}(");
    let start = src
        .find(&pat)
        .unwrap_or_else(|| panic!("fn {name} not found"));
    let rest = &src[start..];
    // Next sibling item at impl-method indentation ends the body.
    let end = rest[1..]
        .find("\n    fn ")
        .or_else(|| rest[1..].find("\n    /// "))
        .map_or(rest.len(), |i| i + 1);
    &rest[..end]
}

fn trace_actions(trace: &Trace) -> Vec<String> {
    (0..trace.len)
        .filter_map(|i| trace.get(i))
        .map(|s| format!("{:?}", s.action))
        .collect()
}
