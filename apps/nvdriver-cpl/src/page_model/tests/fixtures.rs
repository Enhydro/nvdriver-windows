fn sample_adapter() -> AdapterInfo {
    AdapterInfo {
        adapter_id: 0x600,
        name: "RTX host test".to_owned(),
        branch: "test-branch".to_owned(),
        driver_version: 62147,
        vram_total_mb: Some(8192),
        vram_free_mb: Some(7000),
        pci_location: Some(PciLocation {
            domain: 0,
            bus: 6,
            device: 0,
        }),
        rebar_state: Some(1),
        tcc_mode_state: Some(1),
        power_state: Some(1),
        nvenc_sessions_max: Some(65535),
        feature_mask: Some(0x0f),
        wddm_caps_mask: Some(1),
        cuda_api_version: Some(12_080),
        cuda_uva_range: Some(CudaUvaRange {
            va_start: 0x1000,
            va_end: 0x2000,
        }),
        p2p_caps_mask: Some(0x33),
    }
}

fn empty_adapter() -> AdapterInfo {
    AdapterInfo {
        adapter_id: 1,
        name: "adapter".to_owned(),
        branch: "branch".to_owned(),
        driver_version: 1,
        vram_total_mb: None,
        vram_free_mb: None,
        pci_location: None,
        rebar_state: None,
        tcc_mode_state: None,
        power_state: None,
        nvenc_sessions_max: None,
        feature_mask: None,
        wddm_caps_mask: None,
        cuda_api_version: None,
        cuda_uva_range: None,
        p2p_caps_mask: None,
    }
}

fn sample_telemetry() -> Telemetry {
    Telemetry {
        temp_c: Some(45),
        power_mw: Some(100_000),
        power_limit_mw: Some(220_000),
        fan_pct: Some(40),
        sm_clock_mhz: Some(1_900),
        mem_clock_mhz: Some(7_000),
        vram_used_mb: Some(512),
        vram_total_mb: Some(8192),
        pstate: Some(0),
        gpu_util_pct: Some(12),
        mem_util_pct: Some(13),
        enc_util_pct: Some(0),
        dec_util_pct: Some(0),
        nvenc_sessions_max: Some(65535),
        pcie_gen: Some(4),
        pcie_width: Some(16),
        ecc_errors: Some(0),
    }
}

fn sample_topology() -> DisplayTopology {
    DisplayTopology {
        sources: vec![DisplaySource {
            source_id: 1,
            target_id: 2,
            name: "panel".to_owned(),
            active: true,
            mode: crate::display::DisplayMode {
                width: 1920,
                height: 1080,
                refresh_num: 60,
                refresh_den: 1,
                format: crate::display::PixelFormat::Rgb8,
            },
            hdr_enabled: false,
            vrr_enabled: false,
            advanced_color_supported: Some(true),
            advanced_color_enabled: Some(false),
            wide_color_enforced: Some(false),
            bits_per_color_channel: Some(8),
        }],
    }
}
