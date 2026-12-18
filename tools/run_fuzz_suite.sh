#!/usr/bin/env bash
# Deterministic decoder/model fuzz suites (P-Muse-5, P-Muse-6).
# Runs the release-mode integration suites under one hard 600 s bound.
# Offline only; never run with sudo.
set -euo pipefail

cd "$(dirname "$0")/.."

echo "fuzz suites: fuzz_wire escape_diff fuzz_decoders fuzz_models fuzz_frame_stats fuzz_frame_latency fuzz_hw_flip_queue fuzz_hw_queue_present fuzz_hw_queue_ddi fuzz_present_queue fuzz_tearing fuzz_vm_evidence fuzz_vblank_chain flip_fold_seqlock fuzz_coverage_closers fuzz_stop_budget fuzz_evo_gate_model fuzz_flip_mutation_pins fuzz_flip_completion fuzz_proof_readiness fuzz_gate5_inputs fuzz_flip_chain_drains fuzz_display_gaps fuzz_dwm_session fuzz_evo_publish_ack fuzz_first_modeset fuzz_flip_chain fuzz_flip_vblank_integration fuzz_gate56_models fuzz_gate5_journal fuzz_gate5_rm_sequence fuzz_gate5_rollback fuzz_gate6_rehearsal fuzz_rm_link_transport fuzz_gmmu_root_install fuzz_gmmu_v1 fuzz_isr_handoff fuzz_notifier_bind fuzz_modeset_matrix fuzz_mode_change_model fuzz_scanout_register_model fuzz_edid_cta_modes fuzz_custom_timing_vrr fuzz_vrr_range_formats fuzz_scanout_teardown_model fuzz_refused_into fuzz_presenter_lifecycle fuzz_gsp_rpc_codecs fuzz_rm_umd_wire fuzz_display_codec_gaps fuzz_hdr_models fuzz_ecc_report fuzz_tdr_verdict fuzz_telemetry_snapshot_codec tdr_recovery_fuzz fuzz_rebar_model evo_method_stream_diff scanout_power_e2e_diff fuzz_cmdstream fuzz_surface_scene fuzz_umd_logic_validators fuzz_honest_caps fuzz_dma_adapter fuzz_video_processor_model (umd)"
timeout 600 bash -c '
  cargo test --release -p nv-win-abi --test fuzz_wire --test escape_diff --test fuzz_rm_umd_wire \
    -p nv-win-core --test fuzz_decoders --test fuzz_models --test fuzz_honest_caps --test fuzz_dma_adapter --test fuzz_frame_stats --test fuzz_frame_latency --test fuzz_hw_flip_queue --test fuzz_hw_queue_present --test fuzz_hw_queue_ddi --test fuzz_present_queue --test fuzz_tearing --test fuzz_vm_evidence \
    --test fuzz_vblank_chain --test flip_fold_seqlock \
    --test fuzz_coverage_closers --test fuzz_stop_budget --test fuzz_evo_gate_model \
    --test fuzz_flip_mutation_pins \
    --test fuzz_flip_completion --test fuzz_proof_readiness \
    --test fuzz_gate5_inputs --test fuzz_flip_chain_drains \
    --test fuzz_display_gaps --test fuzz_dwm_session --test fuzz_evo_publish_ack \
    --test fuzz_first_modeset --test fuzz_flip_chain --test fuzz_flip_vblank_integration \
    --test fuzz_gate56_models --test fuzz_gate5_journal --test fuzz_gate5_rm_sequence \
    --test fuzz_gate5_rollback --test fuzz_gate6_rehearsal --test fuzz_rm_link_transport --test fuzz_gmmu_root_install --test fuzz_gmmu_v1 \
    --test fuzz_isr_handoff --test fuzz_notifier_bind --test fuzz_modeset_matrix \
    --test fuzz_mode_change_model --test fuzz_scanout_register_model --test fuzz_scanout_teardown_model \
    --test fuzz_edid_cta_modes --test fuzz_custom_timing_vrr --test fuzz_vrr_range_formats --test fuzz_hdr_models \
    --test fuzz_refused_into --test fuzz_presenter_lifecycle --test fuzz_gsp_rpc_codecs --test fuzz_display_codec_gaps \
    --test fuzz_ecc_report --test fuzz_tdr_verdict --test fuzz_telemetry_snapshot_codec --test tdr_recovery_fuzz \
    --test fuzz_rebar_model \
    --test evo_method_stream_diff --test scanout_power_e2e_diff && \
  cargo test --release --manifest-path umd/nvdriver-umd/Cargo.toml --test fuzz_cmdstream --test fuzz_surface_scene --test fuzz_umd_logic_validators --test fuzz_video_processor_model
'
