pub(super) fn offline_model_text(command: &str) -> String {
    let model = crate::gpu_status::offline_model_diagnostics();
    match command {
        "policy" => format!(
            "Synthetic offline policy ({})\n  Throttle mask: {:#x}\n  Model power limit: {} mW\n  ECC: {} (no live ECC query)\n  Per-SKU values verified: no\n",
            model.architecture,
            model.throttle_mask,
            model.policy_power_limit_mw.map_or_else(|| "unavailable".to_owned(), |value| value.to_string()),
            model.ecc_state
        ),
        "video" => format!(
            "Synthetic offline video capabilities ({})\n  NVENC / NVDEC / OFA engines: {} / {} / {}\n  NVENC session model: {}\n  Unlock parity is not queried live; per-SKU values verified: no\n",
            model.architecture, model.nvenc_count, model.nvdec_count, model.ofa_count, model.nvenc_sessions_max
        ),
        "memory" => format!(
            "Synthetic offline memory layout ({})\n  VRAM sample: {} MiB\n  ReBAR BAR1 sample: {} MiB\n  256 MiB fallback BAR1 sample: {} MiB\n  These are model inputs, not adapter measurements.\n",
            model.architecture, model.vram_bytes / (1024 * 1024), model.rebar_bar1_bytes / (1024 * 1024), model.fallback_bar1_bytes / (1024 * 1024)
        ),
        _ => format!(
            "Synthetic offline BAR/init plan ({})\n  Cold-boot plan steps: {}\n  Hardware actions executed: no\n",
            model.architecture, model.bar_init_step_count
        ),
    }
}
