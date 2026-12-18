use super::diagnostics::{offline_model_diagnostics, OfflineModelDiagnostics};
use crate::backend::{AdapterInfo, Telemetry};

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
pub(super) fn reason_label(
    knowledge: nv_win_core::gpu::thermal_monitor::ReasonKnowledge,
) -> &'static str {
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

pub(super) fn bytes_to_mb(bytes: u64) -> Option<u32> {
    u32::try_from(bytes / (1024 * 1024)).ok()
}

pub(super) fn snapshot_from_telemetry(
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

pub(super) fn display(value: Option<u32>) -> String {
    value.map_or_else(
        || "unavailable (not available)".to_owned(),
        |n| n.to_string(),
    )
}
