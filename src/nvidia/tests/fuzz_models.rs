//! Deterministic state-machine fuzz for the pure models in
//! `nv-win-core` (P-Muse-6). Evidence `[V]` offline only: fixed
//! xorshift seeds, public APIs only, no hardware, no external crates.
//!
//! Invariants asserted per model: no panic on random op sequences,
//! queue/arena bounds respected, counters monotonic where the model
//! docs say so, and deterministic replay (the same seeded sequence
//! run twice produces byte-identical encoded plans). Also covers the
//! `hw_gate` truth table exhaustively and the `evo_bringup` sequencer
//! against a fake platform with injected faults.

include!("fuzz_models/fuzz_core_models.rs");
include!("fuzz_models/fuzz_evo_bringup.rs");
include!("fuzz_models/fuzz_channel_power_engine_telemetry.rs");
include!("fuzz_models/fuzz_display_audio_sim.rs");
include!("fuzz_models/fuzz_pre_gsp_video.rs");
include!("fuzz_models/fuzz_mst_nvml_hw_queue.rs");
include!("fuzz_models/fuzz_vram_bar_cursor.rs");
include!("fuzz_models/fuzz_first_workload_irq.rs");
include!("fuzz_models/fuzz_dma_sg_iommu.rs");
include!("fuzz_models/fuzz_panel_edp_psr.rs");
include!("fuzz_models/fuzz_fence_fifo_hardware_gsp.rs");
include!("fuzz_models/fuzz_modeset_vblank_evo_aux.rs");
include!("fuzz_models/fuzz_nop_kick_sink_eval.rs");
include!("fuzz_models/fuzz_scanout_plan_ctxdma.rs");
include!("fuzz_models/fuzz_evo_differential_dp_sink.rs");
include!("fuzz_models/fuzz_hw_gate_hardening.rs");
include!("fuzz_models/fuzz_gate5_gate6_differential.rs");
include!("fuzz_models/fuzz_present_blit.rs");
include!("fuzz_models/fuzz_gate6_tdr_pcie_thermal.rs");
