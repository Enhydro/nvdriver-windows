use super::status::throttle_status_line;
use nv_win_core::gpu::chip_arch::ArchFamily;

/// Deterministic, synthetic model outputs. These are never a claim about the
/// physical adapter selected by the CPL; the live query path is reported
/// separately in `GpuStatusView`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfflineModelDiagnostics {
    pub architecture: &'static str,
    pub throttle_mask: u64,
    /// Graded status-line text; unknown reasons render as `unavailable`.
    pub throttle_status: String,
    pub policy_power_limit_mw: Option<u32>,
    pub ecc_state: &'static str,
    pub nvenc_count: u8,
    pub nvdec_count: u8,
    pub ofa_count: u8,
    pub nvenc_sessions_max: u32,
    pub unlock_parity: &'static str,
    pub vram_bytes: u64,
    pub rebar_bar1_bytes: u64,
    pub fallback_bar1_bytes: u64,
    pub bar_init_step_count: usize,
}

impl Default for OfflineModelDiagnostics {
    fn default() -> Self {
        Self {
            architecture: "unavailable",
            throttle_mask: 0,
            throttle_status: "unavailable".to_owned(),
            policy_power_limit_mw: None,
            ecc_state: "not queried",
            nvenc_count: 0,
            nvdec_count: 0,
            ofa_count: 0,
            nvenc_sessions_max: 0,
            unlock_parity: "unavailable",
            vram_bytes: 0,
            rebar_bar1_bytes: 0,
            fallback_bar1_bytes: 0,
            bar_init_step_count: 0,
        }
    }
}

pub fn offline_model_diagnostics() -> OfflineModelDiagnostics {
    use nv_win_core::gpu::bar_engine_init_model::{plan_cold_boot, BarInitPlan};
    use nv_win_core::gpu::nvml_policy_model::{policy_for, report_from_snapshot};
    use nv_win_core::gpu::telemetry::GpuTelemetrySnapshot;
    use nv_win_core::gpu::thermal_monitor::ThrottleReport;
    use nv_win_core::gpu::video_engine_model::{caps_for, max_sessions, VideoEngineKind};
    use nv_win_core::gpu::vram_vaspace_model::{PhysicalMemory, PhysicalSegmentKind};

    // Deliberately illustrative capacity inputs, not an RTX SKU probe.
    const GIB: u64 = 1024 * 1024 * 1024;
    const MIB: u64 = 1024 * 1024;
    const SAMPLE_VRAM: u64 = 8 * GIB;
    const FALLBACK_BAR1: u64 = 256 * MIB;
    let architecture = ArchFamily::Ampere;
    let snapshot = GpuTelemetrySnapshot::default();
    let report = report_from_snapshot(architecture, &snapshot, false, false);
    let throttle_report =
        ThrottleReport::from_policy_and_snapshot(&policy_for(architecture), &snapshot);
    let throttle_mask = throttle_report.active_mask();
    let throttle_status = throttle_status_line(&throttle_report);
    let caps = caps_for(architecture);
    let memory = PhysicalMemory::new(SAMPLE_VRAM, SAMPLE_VRAM, SAMPLE_VRAM, 0, 4 * GIB);
    let rebar_bar1_bytes = memory
        .as_ref()
        .ok()
        .and_then(|memory| memory.segment(PhysicalSegmentKind::VramVisible))
        .map_or(0, |segment| segment.size());
    let fallback = PhysicalMemory::new(SAMPLE_VRAM, SAMPLE_VRAM, FALLBACK_BAR1, 0, 4 * GIB);
    let fallback_bar1_bytes = fallback
        .as_ref()
        .ok()
        .and_then(|memory| memory.segment(PhysicalSegmentKind::VramVisible))
        .map_or(0, |segment| segment.size());
    let mut plan = BarInitPlan::empty();
    let _ = plan_cold_boot(architecture, &[], &mut plan);
    OfflineModelDiagnostics {
        architecture: "Ampere (model input only)",
        throttle_mask,
        throttle_status,
        policy_power_limit_mw: report.effective_power_limit_mw,
        ecc_state: "not queried",
        nvenc_count: caps.nvenc_count,
        nvdec_count: caps.nvdec_count,
        ofa_count: caps.ofa_count,
        nvenc_sessions_max: max_sessions(architecture, VideoEngineKind::Encode),
        unlock_parity: "model capability only; no live unlock state",
        vram_bytes: SAMPLE_VRAM,
        rebar_bar1_bytes,
        fallback_bar1_bytes,
        bar_init_step_count: plan.as_slice().len(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayModelDiagnostics {
    pub source: &'static str,
    pub edid_valid: bool,
    pub mode_count: usize,
    pub preferred_mode: Option<(u32, u32, u32)>,
    pub child_plan_ops: usize,
    pub vidpn_single_path_supported: bool,
    pub dp_link_candidate: Option<(&'static str, u8)>,
    pub head_readback_known: bool,
}

pub fn display_model_diagnostics() -> DisplayModelDiagnostics {
    use nv_win_core::gpu::display::{
        child_model::{self, ConnectorInput, DiscoveryInputs},
        dcb::build_default_4k_edid,
        dp_link_model::{choose_link, LinkRate},
        edid::{parse_base_block, EDID_BLOCK_LEN},
        head_readback::EvoHeadEvidence,
        mode_list::build_from_edid,
        vidpn_model::{topology_support, TopologyVerdict, SOURCE_ID_0, TARGET_ID_0},
    };

    let mut edid_bytes = [0u8; EDID_BLOCK_LEN];
    build_default_4k_edid(&mut edid_bytes);
    let parsed = parse_base_block(&edid_bytes);
    let (edid_valid, mode_count, preferred_mode) = match parsed {
        Ok(base) => {
            let modes = build_from_edid(&base, None);
            let preferred = modes
                .preferred()
                .map(|mode| (mode.width, mode.height, mode.refresh_hz));
            (true, modes.len(), preferred)
        }
        Err(_) => (false, 0, None),
    };

    let mut child_inputs = DiscoveryInputs::empty();
    child_inputs.count = 1;
    if let Some(slot) = child_inputs.connectors.get_mut(0) {
        *slot = Some(ConnectorInput {
            index: 0,
            polled: true,
            present: true,
            edid_blocks: 1,
            edid_tag: 1,
        });
    }
    let child_plan_ops = child_model::plan_discovery(&child_inputs).map_or(0, |(plan, _)| plan.len);
    let vidpn_single_path_supported = matches!(
        topology_support(true, 1, SOURCE_ID_0, TARGET_ID_0),
        Ok(TopologyVerdict::Supported)
    );
    let dp_link_candidate = choose_link(148_500, 24, LinkRate::Hbr3, 4).map(|(rate, lanes)| {
        let rate_name = match rate {
            LinkRate::Rbr => "RBR",
            LinkRate::Hbr => "HBR",
            LinkRate::Hbr2 => "HBR2",
            LinkRate::Hbr3 => "HBR3",
        };
        (rate_name, lanes)
    });
    let head = EvoHeadEvidence::unknown(0);
    let mut head_line = [0u8; 128];
    let _written = head.to_klog(&mut head_line);
    DisplayModelDiagnostics {
        source: "synthetic_offline_model",
        edid_valid,
        mode_count,
        preferred_mode,
        child_plan_ops,
        vidpn_single_path_supported,
        dp_link_candidate,
        head_readback_known: false,
    }
}
