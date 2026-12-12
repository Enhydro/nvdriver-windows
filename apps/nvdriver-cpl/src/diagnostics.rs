//! Clean-room read-only diagnostics collection.

use crate::backend::{AdapterInfo, BackendError, GpuControlBackend};
use crate::display::{DisplayMode, DisplayTopology};
use crate::profiles::ProfileSet;
use crate::win_ccd::ScanoutPaths;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanoutReport {
    pub adapters: Vec<AdapterInfo>,
    pub paths: Option<ScanoutPaths>,
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EdidStatusSummary {
    pub source: &'static str,
    pub manufacturer: Option<String>,
    pub monitor_name: Option<String>,
    pub product_code: Option<u16>,
    pub serial: Option<u32>,
    pub extension_count: Option<u8>,
    pub base_mode_count: Option<usize>,
    pub preferred_mode: Option<DisplayMode>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DisplayStatusReport {
    pub expected_display_id: u32,
    pub scanout: ScanoutReport,
    pub active_modes: Vec<crate::display::DisplaySource>,
    pub edid: Option<EdidStatusSummary>,
    pub edid_error: Option<String>,
    pub evidence: Option<nv_win_core::gpu::vm_evidence::VmEvidenceReport>,
}

impl DisplayStatusReport {
    pub fn new(
        scanout: ScanoutReport,
        topology: Option<DisplayTopology>,
        evidence: Option<nv_win_core::gpu::vm_evidence::VmEvidenceReport>,
        edid: Option<EdidStatusSummary>,
        edid_error: Option<String>,
    ) -> Self {
        Self {
            expected_display_id: 0x800,
            scanout,
            active_modes: topology
                .unwrap_or_default()
                .sources
                .into_iter()
                .filter(|source| source.active)
                .collect(),
            edid,
            edid_error,
            evidence,
        }
    }

    pub fn lines(&self) -> Vec<String> {
        let evidence = self.evidence.as_ref();
        let display_id = evidence.and_then(|report| report.active_display_id);
        let head = evidence.and_then(|report| {
            report
                .heads
                .iter()
                .take(report.head_len)
                .filter(|item| item.display_id == display_id)
                .max_by_key(|item| item.phase.unwrap_or(0))
        });
        let mut lines = vec![format!(
            "Display status (expected displayId {:#x}; source: read-only CCD + optional guest klog)",
            self.expected_display_id
        )];
        lines.push(format!(
            "  KMD active displayId: {}",
            display_id.map_or_else(|| "UNKNOWN".to_owned(), |id| format!("{id:#x}"))
        ));
        if let Some(paths) = &self.scanout.paths {
            for (luid, entries) in paths {
                for path in entries {
                    lines.push(format!(
                        "  CCD target {:#x}/{}: {} ({})",
                        luid,
                        path.target_id,
                        path.monitor_name
                            .as_deref()
                            .unwrap_or("monitor name UNKNOWN"),
                        if path.active() { "active" } else { "inactive" }
                    ));
                }
            }
        } else {
            lines.push("  CCD paths: UNKNOWN (query unavailable)".to_owned());
        }
        for mode in &self.active_modes {
            lines.push(format!(
                "  Active CCD mode target {}: {}x{} @ {}/{} Hz (pixel format {})",
                mode.target_id,
                mode.mode.width,
                mode.mode.height,
                mode.mode.refresh_num,
                mode.mode.refresh_den,
                pixel_format_name(mode.mode.format)
            ));
        }
        if self.active_modes.is_empty() {
            lines.push("  Active mode: UNKNOWN (no active CCD source mode)".to_owned());
        }
        match &self.edid {
            Some(edid) => lines.push(format!(
                "  EDID file summary: manufacturer={} monitor={} product={} serial={} extensions={} base modes={} preferred={}",
                edid.manufacturer.as_deref().unwrap_or("UNKNOWN"),
                edid.monitor_name.as_deref().unwrap_or("UNKNOWN"),
                edid.product_code.map_or_else(|| "UNKNOWN".to_owned(), |v| format!("{v:#06x}")),
                edid.serial.map_or_else(|| "UNKNOWN".to_owned(), |v| v.to_string()),
                edid.extension_count.map_or_else(|| "UNKNOWN".to_owned(), |v| v.to_string()),
                edid.base_mode_count.map_or_else(|| "UNKNOWN".to_owned(), |v| v.to_string()),
                edid.preferred_mode.map_or_else(|| "UNKNOWN".to_owned(), |mode| format!("{}x{}@{}Hz", mode.width, mode.height, mode.refresh_num / mode.refresh_den.max(1)))
            )),
            None => lines.push(format!("  EDID file summary: UNKNOWN{}", self.edid_error.as_deref().map_or_else(String::new, |error| format!(" ({error})")))),
        }
        if let Some(report) = evidence {
            lines.push(format!(
                "  Guest klog EDID: probes={} validation_records={} checksum_valid={} checksum_sum={} (bytes not retained)",
                report.edid.probe_records,
                report.edid.validation_records,
                report.edid.checksum_valid.map_or_else(|| "UNKNOWN".to_owned(), |v| v.to_string()),
                report.edid.checksum_sum.map_or_else(|| "UNKNOWN".to_owned(), |v| format!("{v:#x}")),
            ));
            lines.push(format!(
                "  Scanout gate reached: {} (current state-machine phase UNKNOWN)",
                report
                    .gate_reached
                    .map_or_else(|| "UNKNOWN".to_owned(), |gate| gate.to_string())
            ));
            lines.push(format!(
                "  DP link readback: bandwidth_code={} lanes={} trained_state=UNKNOWN",
                head.and_then(|item| item.link_bandwidth)
                    .map_or_else(|| "UNKNOWN".to_owned(), |value| format!("{value:#x}")),
                head.and_then(|item| item.link_lanes)
                    .map_or_else(|| "UNKNOWN".to_owned(), |value| value.to_string()),
            ));
            lines.push(format!(
                "  Hardware vblank counter: {}; last hardware vblank timestamp: UNKNOWN",
                head.and_then(|item| item.vblank_counter)
                    .map_or_else(|| "UNKNOWN".to_owned(), |value| value.to_string())
            ));
            lines.push(
                "  Flip tokens issued/retired: UNKNOWN (no token counters in retained klog ABI)"
                    .to_owned(),
            );
            lines.push(format!(
                "  TDR reset records: {}; TDR plan records: {}; AppHang count: UNKNOWN (not a KMD klog event)",
                tag_count(report, "TdrRst").map_or_else(|| "UNKNOWN".to_owned(), |value| value.to_string()),
                tag_count(report, "TdrPlan").map_or_else(|| "UNKNOWN".to_owned(), |value| value.to_string()),
            ));
            lines.push(format!(
                "  Klog evidence: parsed={} malformed={} ring_saturated={} wraparound_suspected={}",
                report.parsed_records,
                report.malformed_records,
                report.ring_saturated,
                report.wraparound_suspected
            ));
        } else {
            lines.push(
                "  Guest klog evidence: not supplied; runtime state fields are UNKNOWN".to_owned(),
            );
            lines.push(
                "  DP link, scanout phase, vblank, flip tokens, AppHang, and TDR: UNKNOWN"
                    .to_owned(),
            );
        }
        lines.extend(self.scanout.errors.iter().cloned());
        lines
    }
}

fn pixel_format_name(format: crate::display::PixelFormat) -> String {
    match format {
        crate::display::PixelFormat::Rgb8 => "Rgb8".to_owned(),
        crate::display::PixelFormat::Rgb10 => "Rgb10".to_owned(),
        crate::display::PixelFormat::ScRgb16Float => "ScRgb16Float".to_owned(),
        crate::display::PixelFormat::Other(raw) => format!("unknown({raw:#x})"),
    }
}

fn tag_count(report: &nv_win_core::gpu::vm_evidence::VmEvidenceReport, name: &str) -> Option<u32> {
    report
        .tags
        .iter()
        .take(report.tag_len)
        .find(|tag| tag.name() == name)
        .map(|tag| tag.count)
}

pub fn summarize_edid(bytes: &[u8]) -> Result<EdidStatusSummary, String> {
    use nv_win_core::gpu::display::edid::{
        monitor_name, parse_base_block, preferred_dtd, EDID_BLOCK_LEN,
    };
    use nv_win_core::gpu::display::mode_list::build_from_edid;

    let base_bytes = bytes
        .get(..EDID_BLOCK_LEN)
        .ok_or_else(|| "EDID is shorter than one base block".to_owned())?;
    let base =
        parse_base_block(base_bytes).map_err(|error| format!("EDID base block: {error:?}"))?;
    let name = monitor_name(&base)
        .map(|raw| {
            String::from_utf8_lossy(&raw)
                .trim_matches(|ch: char| ch.is_ascii_whitespace() || ch == '\0')
                .to_owned()
        })
        .filter(|name| !name.is_empty());
    let preferred = preferred_dtd(&base).map(|timing| {
        let refresh_hz = timing
            .hactive
            .checked_add(timing.hblank)
            .and_then(|h_total| {
                timing
                    .vactive
                    .checked_add(timing.vblank)
                    .and_then(|v_total| h_total.checked_mul(v_total))
            })
            .filter(|pixels| *pixels != 0)
            .and_then(|pixels| {
                timing
                    .pixel_clock_khz
                    .checked_mul(1_000)
                    .map(|clock| clock / pixels)
            })
            .unwrap_or(0);
        DisplayMode {
            width: timing.hactive,
            height: timing.vactive,
            refresh_num: refresh_hz,
            refresh_den: 1,
            // EDID DTD does not specify a framebuffer pixel format.
            format: crate::display::PixelFormat::Other(0),
        }
    });
    let modes = build_from_edid(&base, None);
    Ok(EdidStatusSummary {
        source: "provided_edid_file",
        manufacturer: Some(String::from_utf8_lossy(&base.vendor.manuf_chars).into_owned()),
        monitor_name: name,
        product_code: Some(base.vendor.product_code),
        serial: Some(base.vendor.serial),
        extension_count: Some(base.extension_count),
        base_mode_count: Some(modes.len()),
        preferred_mode: preferred,
    })
}

impl ScanoutReport {
    pub fn collect(backend: &mut dyn GpuControlBackend) -> Self {
        let mut errors = Vec::new();
        let adapters = optional(
            "NvAdmin adapters",
            backend.enumerate_adapters(),
            &mut errors,
        )
        .unwrap_or_default();
        let paths = optional("CCD all paths", backend.scanout_paths(), &mut errors);
        Self {
            adapters,
            paths,
            errors,
        }
    }

    pub fn lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        lines.extend(self.adapters.iter().map(|adapter| {
            format!(
                "NvAdmin {:#x}: {} (driver {}, branch {})",
                adapter.adapter_id, adapter.name, adapter.driver_version, adapter.branch
            )
        }));
        if self.adapters.is_empty() {
            lines.push("No NvAdmin adapters reported".to_owned());
        }
        if let Some(adapters) = &self.paths {
            if adapters.is_empty() {
                lines.push("CCD reported no paths".to_owned());
            }
            for (luid, paths) in adapters {
                let active = paths.iter().filter(|path| path.active()).count();
                lines.push(format!(
                    "CCD {luid:#018x}: {active} active, {} inactive",
                    paths.len() - active
                ));
                lines.extend(paths.iter().map(|path| {
                    format!(
                        "  {:#018x}/{} → {} {} | {} | flags {:#x}/{:#x}/{:#x}",
                        path.source_luid,
                        path.source_id,
                        path.target_id,
                        path.monitor_name.as_deref().unwrap_or(""),
                        if path.target_available {
                            "available"
                        } else {
                            "unavailable"
                        },
                        path.flags,
                        path.source_status_flags,
                        path.target_status_flags,
                    )
                }));
            }
        }
        lines.extend(self.errors.iter().cloned());
        lines
    }
}

fn optional<T>(
    label: &str,
    result: Result<T, BackendError>,
    errors: &mut Vec<String>,
) -> Option<T> {
    result
        .map_err(|error| errors.push(format!("{label}: {error}")))
        .ok()
}

pub fn collect(backend: &mut dyn GpuControlBackend, profiles: &ProfileSet) -> String {
    let mut scanout = ScanoutReport::collect(backend);
    let mut readings = Vec::with_capacity(scanout.adapters.len());
    let mut unlocks = Vec::with_capacity(scanout.adapters.len());
    for adapter in &scanout.adapters {
        let id = adapter.adapter_id;
        readings.push((
            id,
            optional(
                &format!("telemetry for adapter {id:#x}"),
                backend.telemetry(id),
                &mut scanout.errors,
            ),
        ));
        unlocks.push((
            id,
            optional(
                &format!("unlocks for adapter {id:#x}"),
                backend.unlock_status(id),
                &mut scanout.errors,
            ),
        ));
    }
    let topology = optional(
        "display topology",
        backend.display_topology(),
        &mut scanout.errors,
    );
    crate::json::diagnostic_bundle(&scanout, &readings, &unlocks, topology.as_ref(), profiles)
}
