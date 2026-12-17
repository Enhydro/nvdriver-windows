use crate::backend::{AdapterInfo, Telemetry};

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskManagerDiagnostics {
    pub source: &'static str,
    pub local_segment_capacity_bytes: u64,
    pub local_invisible_capacity_bytes: u64,
    pub shared_segment_capacity_bytes: u64,
    /// Current repo model for DXGK_DRIVERCAPS node count; not hardware detected.
    pub advertised_node_count_model: usize,
    pub node_names: Vec<&'static str>,
    pub perfdata: nv_win_core::gpu::telemetry::AdapterPerfData,
    pub node_utilization: Vec<Option<u8>>,
}

pub fn task_manager_diagnostics() -> TaskManagerDiagnostics {
    use nv_win_core::gpu::vram_vaspace_model::{PhysicalMemory, PhysicalSegmentKind};
    use nv_win_core::gpu::{
        submit_model::AMPERE_WDDM_NODES,
        telemetry::{to_adapter_perfdata, GpuTelemetrySnapshot},
    };
    const GIB: u64 = 1024 * 1024 * 1024;
    const FOUR_GIB: u64 = 4 * GIB;
    const MIB: u64 = 1024 * 1024;
    let memory = PhysicalMemory::new(0, FOUR_GIB, 256 * MIB, FOUR_GIB, FOUR_GIB);
    let local_segment_capacity_bytes = memory
        .as_ref()
        .ok()
        .and_then(|memory| memory.segment(PhysicalSegmentKind::VramVisible))
        .map_or(0, |segment| segment.size());
    let shared_segment_capacity_bytes = memory
        .as_ref()
        .ok()
        .and_then(|memory| memory.segment(PhysicalSegmentKind::SysmemGart))
        .map_or(0, |segment| segment.size());
    let local_invisible_capacity_bytes = memory
        .as_ref()
        .ok()
        .and_then(|memory| memory.segment(PhysicalSegmentKind::VramInvisible))
        .map_or(0, |segment| segment.size());
    let snapshot = GpuTelemetrySnapshot::default();
    TaskManagerDiagnostics {
        source: "synthetic_offline_model",
        local_segment_capacity_bytes,
        local_invisible_capacity_bytes,
        shared_segment_capacity_bytes,
        // Mirrors fill_driver_caps_baseline's current six-node declaration.
        advertised_node_count_model: 6,
        node_names: AMPERE_WDDM_NODES
            .iter()
            .map(|node| node.friendly_name)
            .collect(),
        perfdata: to_adapter_perfdata(&snapshot),
        node_utilization: snapshot.engine_util_percent.to_vec(),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LifecycleDiagnostic {
    pub source: &'static str,
    pub scenario: String,
    pub steps: Vec<String>,
    pub live_kmd_state: Option<String>,
}

pub fn lifecycle_diagnostic() -> LifecycleDiagnostic {
    use nv_win_core::gpu::power_lifecycle_model::{transition, LifecycleEvent, LifecycleState};
    let mut state = LifecycleState::Uninitialized;
    let mut states = vec![format!("{state:?}")];
    let events = [
        LifecycleEvent::StartDevice,
        LifecycleEvent::StartComplete,
        LifecycleEvent::SetPowerD3,
        LifecycleEvent::PowerComplete,
    ];
    for event in events {
        match transition(state, event) {
            Ok((next, _plan)) => {
                states.push(format!("{next:?}"));
                state = next;
            }
            Err(error) => {
                return LifecycleDiagnostic {
                    source: "offline_lifecycle_model",
                    scenario: format!("scenario model error: {error:?}"),
                    steps: states,
                    live_kmd_state: None,
                };
            }
        }
    }
    LifecycleDiagnostic {
        source: "offline_lifecycle_model",
        scenario: states.join(" -> "),
        steps: states,
        live_kmd_state: None,
    }
}

/// Render one throttle reason; unknown inputs are always `unavailable`
/// and are never rendered as `no`/`inactive`.
fn reason_label(knowledge: nv_win_core::gpu::thermal_monitor::ReasonKnowledge) -> &'static str {
    use nv_win_core::gpu::thermal_monitor::ReasonKnowledge;
    match knowledge {
        ReasonKnowledge::Known(true) => "active",
        ReasonKnowledge::Known(false) => "inactive",
        ReasonKnowledge::Unknown => "unavailable",
    }
}

/// Human-readable status line for the graded throttle report. Policy
/// trips are explicitly labelled POLICY; unknown live reasons render as
/// `unavailable`.
pub fn throttle_status_line(report: &nv_win_core::gpu::thermal_monitor::ThrottleReport) -> String {
    let trips = match (
        report.policy_trip_slowdown_deci_c,
        report.policy_trip_shutdown_deci_c,
    ) {
        (Some(slowdown), Some(shutdown)) => {
            format!("policy trips (POLICY, 0.1 C): slowdown={slowdown} shutdown={shutdown}")
        }
        _ => "policy trips: unavailable".to_owned(),
    };
    format!(
        "SW thermal slowdown: {}; HW thermal slowdown: {}; SW power cap: {}; HW slowdown: {}; GPU idle: {}; {trips}",
        reason_label(report.sw_thermal_slowdown),
        reason_label(report.hw_thermal_slowdown),
        reason_label(report.sw_power_cap),
        reason_label(report.hw_slowdown),
        reason_label(report.idle),
    )
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GpuStatusView {
    pub adapter_id: u32,
    pub adapter_name: String,
    pub driver_version: Option<u32>,
    pub reported_power_state_raw: Option<u8>,
    pub lifecycle: LifecycleDiagnostic,
    pub pci_location: Option<String>,
    pub temperature_c: Option<u32>,
    pub power_mw: Option<u32>,
    pub fan_percent: Option<u32>,
    pub graphics_clock_mhz: Option<u32>,
    pub memory_clock_mhz: Option<u32>,
    pub gpu_util_percent: Option<u32>,
    pub memory_util_percent: Option<u32>,
    pub encode_util_percent: Option<u32>,
    pub decode_util_percent: Option<u32>,
    pub pcie_link_speed_code: Option<u32>,
    pub pcie_link_width_lanes: Option<u32>,
    pub engine_utilization: Vec<Option<u8>>,
    pub dedicated_memory_used_mb: Option<u32>,
    pub dedicated_memory_total_mb: Option<u32>,
    pub shared_memory_used_mb: Option<u32>,
    pub offline_models: OfflineModelDiagnostics,
}

impl GpuStatusView {
    pub fn from_adapter(adapter: &AdapterInfo, telemetry: Telemetry) -> Self {
        Self::from_snapshot(adapter, &snapshot_from_telemetry(telemetry))
    }

    /// Builds a view from the adapter query plus optional telemetry. When
    /// telemetry is unavailable, every telemetry field stays unavailable instead
    /// of substituting a synthetic value.
    pub fn from_adapter_optional(adapter: &AdapterInfo, telemetry: Option<Telemetry>) -> Self {
        match telemetry {
            Some(telemetry) => Self::from_adapter(adapter, telemetry),
            None => Self::from_snapshot(
                adapter,
                &nv_win_core::gpu::telemetry::GpuTelemetrySnapshot::default(),
            ),
        }
    }

    pub fn from_snapshot(
        adapter: &AdapterInfo,
        snapshot: &nv_win_core::gpu::telemetry::GpuTelemetrySnapshot,
    ) -> Self {
        let memory = snapshot.memory;
        Self {
            adapter_id: adapter.adapter_id,
            adapter_name: adapter.name.clone(),
            driver_version: Some(adapter.driver_version),
            reported_power_state_raw: adapter.power_state,
            lifecycle: lifecycle_diagnostic(),
            pci_location: adapter
                .pci_location
                .map(|pci| format!("{:04x}:{:02x}:{:02x}", pci.domain, pci.bus, pci.device)),
            temperature_c: snapshot.temperature_deci_c.map(|deci_c| deci_c / 10),
            power_mw: snapshot.power_draw_mw,
            fan_percent: snapshot.fan_duty_percent,
            graphics_clock_mhz: snapshot.graphics_clock_khz.map(|khz| khz / 1_000),
            memory_clock_mhz: snapshot.memory_clock_khz.map(|khz| khz / 1_000),
            gpu_util_percent: snapshot.gpu_util_percent,
            memory_util_percent: snapshot.memory_util_percent,
            encode_util_percent: snapshot.encode_util_percent,
            decode_util_percent: snapshot.decode_util_percent,
            pcie_link_speed_code: snapshot.pcie_link_speed_code.map(u32::from),
            pcie_link_width_lanes: snapshot.pcie_link_width_lanes.map(u32::from),
            engine_utilization: snapshot.engine_util_percent.to_vec(),
            dedicated_memory_used_mb: memory
                .and_then(|m| m.dedicated)
                .and_then(|pool| bytes_to_mb(pool.used_bytes)),
            dedicated_memory_total_mb: memory
                .and_then(|m| m.dedicated)
                .and_then(|pool| bytes_to_mb(pool.capacity_bytes)),
            shared_memory_used_mb: memory
                .and_then(|m| m.shared)
                .and_then(|pool| bytes_to_mb(pool.used_bytes)),
            offline_models: offline_model_diagnostics(),
        }
    }

    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![
            format!("GPU: {}", self.adapter_name),
            format!("Driver version: {}", display(self.driver_version)),
            format!(
                "Backend power state (raw): {}",
                display(self.reported_power_state_raw.map(u32::from))
            ),
            format!(
                "Power lifecycle model scenario: {} (offline model example; not live adapter state)",
                self.lifecycle.scenario
            ),
            format!(
                "Live KMD lifecycle state: {}",
                self.lifecycle
                    .live_kmd_state
                    .as_deref()
                    .map_or_else(|| "unavailable (not available)".to_owned(), str::to_owned)
            ),
            format!(
                "Physical location: {}",
                self.pci_location
                    .as_deref()
                    .unwrap_or("unavailable (not available)")
            ),
            format!("Temperature: {} C", display(self.temperature_c)),
            format!("Power draw: {} mW", display(self.power_mw)),
            format!("Fan: {}%", display(self.fan_percent)),
            format!(
                "Graphics / memory clock: {} / {} MHz",
                display(self.graphics_clock_mhz),
                display(self.memory_clock_mhz)
            ),
            format!(
                "GPU / memory / encode / decode: {} / {} / {} / {}%",
                display(self.gpu_util_percent),
                display(self.memory_util_percent),
                display(self.encode_util_percent),
                display(self.decode_util_percent)
            ),
            format!(
                "PCIe link speed code / width: {} / x{}",
                display(self.pcie_link_speed_code),
                display(self.pcie_link_width_lanes)
            ),
            format!(
                "Dedicated VRAM (backend-reported) used / total: {} / {} MiB",
                display(self.dedicated_memory_used_mb),
                display(self.dedicated_memory_total_mb)
            ),
            format!(
                "Shared memory used: {} MiB",
                display(self.shared_memory_used_mb)
            ),
        ];
        lines.extend(
            self.engine_utilization
                .iter()
                .enumerate()
                .filter_map(|(node, value)| {
                    value.map(|percent| format!("Engine node {node}: {percent}%"))
                }),
        );
        lines.push(
            "Offline model diagnostics are not adapter data; use CLI policy/video/memory/bar-init for model-only output."
                .to_owned(),
        );
        lines
    }
}

fn bytes_to_mb(bytes: u64) -> Option<u32> {
    u32::try_from(bytes / (1024 * 1024)).ok()
}

fn snapshot_from_telemetry(
    telemetry: Telemetry,
) -> nv_win_core::gpu::telemetry::GpuTelemetrySnapshot {
    use nv_win_core::gpu::telemetry::{GpuTelemetrySnapshot, MemoryPoolUsage, MemoryUsage};
    const MIB: u64 = 1024 * 1024;
    let dedicated = match (telemetry.vram_used_mb, telemetry.vram_total_mb) {
        (Some(used), Some(capacity)) if used <= capacity => {
            let capacity_bytes = u64::from(capacity) * MIB;
            Some(MemoryPoolUsage {
                capacity_bytes,
                budget_bytes: capacity_bytes,
                used_bytes: u64::from(used) * MIB,
            })
        }
        _ => None,
    };
    GpuTelemetrySnapshot {
        temperature_deci_c: telemetry.temp_c.and_then(|c| c.checked_mul(10)),
        power_draw_mw: telemetry.power_mw,
        power_limit_mw: telemetry.power_limit_mw,
        fan_duty_percent: telemetry.fan_pct,
        graphics_clock_khz: telemetry
            .sm_clock_mhz
            .and_then(|mhz| mhz.checked_mul(1_000)),
        memory_clock_khz: telemetry
            .mem_clock_mhz
            .and_then(|mhz| mhz.checked_mul(1_000)),
        gpu_util_percent: telemetry.gpu_util_pct,
        memory_util_percent: telemetry.mem_util_pct,
        encode_util_percent: telemetry.enc_util_pct,
        decode_util_percent: telemetry.dec_util_pct,
        pcie_link_speed_code: telemetry
            .pcie_gen
            .and_then(|value| u8::try_from(value).ok()),
        pcie_link_width_lanes: telemetry
            .pcie_width
            .and_then(|value| u8::try_from(value).ok()),
        memory: dedicated.map(|pool| MemoryUsage {
            dedicated: Some(pool),
            shared: None,
        }),
        ..GpuTelemetrySnapshot::default()
    }
}

fn display(value: Option<u32>) -> String {
    value.map_or_else(
        || "unavailable (not available)".to_owned(),
        |n| n.to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{PciLocation, Telemetry};

    #[test]
    fn status_view_labels_available_values_and_keeps_missing_memory_unknown() {
        let adapter = AdapterInfo {
            adapter_id: 1,
            name: "GPU mock".to_owned(),
            branch: "test".to_owned(),
            driver_version: 123,
            vram_total_mb: Some(8192),
            vram_free_mb: Some(7000),
            pci_location: Some(PciLocation {
                domain: 0,
                bus: 1,
                device: 0,
            }),
            rebar_state: None,
            tcc_mode_state: None,
            power_state: None,
            nvenc_sessions_max: None,
            feature_mask: None,
            wddm_caps_mask: None,
            cuda_api_version: None,
            cuda_uva_range: None,
            p2p_caps_mask: None,
        };
        let view = GpuStatusView::from_adapter(
            &adapter,
            Telemetry {
                temp_c: Some(43),
                gpu_util_pct: Some(17),
                vram_used_mb: Some(512),
                ..Telemetry::default()
            },
        );
        let lines = view.lines();
        assert!(lines.iter().any(|line| line.contains("Temperature: 43 C")));
        assert!(lines
            .iter()
            .any(|line| line.contains("GPU / memory / encode / decode: 17 / unavailable")));
        assert!(lines
            .iter()
            .any(|line| line.contains("Shared memory used: unavailable")));
        assert!(lines
            .iter()
            .any(|line| line.contains("Power lifecycle model scenario: Uninitialized -> Starting -> RunningD0 -> TransitioningD3 -> SleepingD3")));
        assert!(lines
            .iter()
            .any(|line| line.contains("Live KMD lifecycle state: unavailable")));
    }

    #[test]
    fn status_view_consumes_the_shared_core_snapshot_without_inventing_shared_usage() {
        let adapter = AdapterInfo {
            adapter_id: 1,
            name: "GPU mock".to_owned(),
            branch: "test".to_owned(),
            driver_version: 123,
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
        };
        let snapshot = nv_win_core::gpu::telemetry::GpuTelemetrySnapshot {
            temperature_deci_c: Some(425),
            memory: Some(nv_win_core::gpu::telemetry::MemoryUsage {
                dedicated: Some(nv_win_core::gpu::telemetry::MemoryPoolUsage {
                    capacity_bytes: 8 * 1024 * 1024,
                    budget_bytes: 7 * 1024 * 1024,
                    used_bytes: 1024 * 1024,
                }),
                shared: None,
            }),
            ..Default::default()
        };
        let view = GpuStatusView::from_snapshot(&adapter, &snapshot);
        assert_eq!(view.temperature_c, Some(42));
        assert_eq!(view.dedicated_memory_used_mb, Some(1));
        assert_eq!(view.shared_memory_used_mb, None);
    }

    #[test]
    fn offline_diagnostics_are_labeled_examples_not_live_sku_values() {
        let model = offline_model_diagnostics();
        assert_eq!(model.architecture, "Ampere (model input only)");
        assert_eq!(model.ecc_state, "not queried");
        assert_eq!(model.vram_bytes, 8 * 1024 * 1024 * 1024);
        assert_eq!(model.rebar_bar1_bytes, model.vram_bytes);
        assert_eq!(model.fallback_bar1_bytes, 256 * 1024 * 1024);
        assert!(model.bar_init_step_count > 0);
    }

    #[test]
    fn throttle_status_renders_unknown_as_unavailable_never_no() {
        use nv_win_core::gpu::thermal_monitor::{ReasonKnowledge, ThrottleReport};
        let unknown = ThrottleReport {
            sw_thermal_slowdown: ReasonKnowledge::Unknown,
            hw_thermal_slowdown: ReasonKnowledge::Unknown,
            sw_power_cap: ReasonKnowledge::Unknown,
            hw_slowdown: ReasonKnowledge::Unknown,
            idle: ReasonKnowledge::Unknown,
            policy_trip_slowdown_deci_c: None,
            policy_trip_shutdown_deci_c: None,
        };
        let line = throttle_status_line(&unknown);
        assert_eq!(line.matches("unavailable").count(), 6, "{line}");
        assert!(!line.contains("inactive"), "{line}");
        assert!(!line.split_whitespace().any(|word| word == "no"), "{line}");

        let mixed = ThrottleReport {
            sw_thermal_slowdown: ReasonKnowledge::Known(true),
            hw_thermal_slowdown: ReasonKnowledge::Known(false),
            sw_power_cap: ReasonKnowledge::Unknown,
            hw_slowdown: ReasonKnowledge::Unknown,
            idle: ReasonKnowledge::Known(false),
            policy_trip_slowdown_deci_c: Some(850),
            policy_trip_shutdown_deci_c: Some(950),
        };
        let mixed_line = throttle_status_line(&mixed);
        assert!(
            mixed_line.contains("SW thermal slowdown: active"),
            "{mixed_line}"
        );
        assert!(
            mixed_line.contains("HW thermal slowdown: inactive"),
            "{mixed_line}"
        );
        assert!(
            mixed_line.contains("SW power cap: unavailable"),
            "{mixed_line}"
        );
        assert!(
            mixed_line.contains("policy trips (POLICY, 0.1 C): slowdown=850 shutdown=950"),
            "{mixed_line}"
        );

        let model = offline_model_diagnostics();
        assert!(model.throttle_status.contains("unavailable"));
        assert!(!model.throttle_status.contains("inactive"));
        let adapter = AdapterInfo {
            adapter_id: 1,
            name: "GPU mock".to_owned(),
            branch: "test".to_owned(),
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
        };
        let view = GpuStatusView::from_adapter(&adapter, Telemetry::default());
        assert!(view.lines().iter().any(|line| {
            line == "Offline model diagnostics are not adapter data; use CLI policy/video/memory/bar-init for model-only output."
        }));
    }
}
