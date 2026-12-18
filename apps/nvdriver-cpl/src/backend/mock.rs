use super::types::{
    AdapterInfo, BackendError, CudaUvaRange, GpuControlBackend, PciLocation, Telemetry,
    TuningLimits, TuningState,
};

#[derive(Clone, Debug)]
pub struct MockBackend {
    #[cfg(test)]
    pub(crate) fail_enumeration: bool,
    adapters: Vec<AdapterInfo>,
    telemetry: Telemetry,
    tuning: TuningState,
    limits: TuningLimits,
}

impl Default for MockBackend {
    fn default() -> Self {
        Self {
            #[cfg(test)]
            fail_enumeration: false,
            adapters: vec![AdapterInfo {
                adapter_id: 0x0600,
                name: "NVIDIA GeForce RTX 3070 (mock)".to_owned(),
                branch: "mock-r620".to_owned(),
                driver_version: 62147,
                vram_total_mb: Some(8192),
                vram_free_mb: Some(7420),
                pci_location: Some(PciLocation {
                    domain: 0,
                    bus: 6,
                    device: 0,
                }),
                rebar_state: Some(1),
                tcc_mode_state: Some(1),
                power_state: Some(1),
                nvenc_sessions_max: Some(u16::MAX as u32),
                feature_mask: Some(0x0f),
                wddm_caps_mask: Some(1),
                cuda_api_version: Some(12_080),
                cuda_uva_range: Some(CudaUvaRange {
                    va_start: 0x0000_0100_0000_0000,
                    va_end: 0x0000_7000_0000_0000,
                }),
                p2p_caps_mask: Some(0x33),
            }],
            telemetry: Telemetry {
                temp_c: Some(42),
                power_mw: Some(85_000),
                power_limit_mw: Some(220_000),
                fan_pct: Some(35),
                sm_clock_mhz: Some(1_800),
                mem_clock_mhz: Some(7_000),
                vram_used_mb: Some(772),
                vram_total_mb: Some(8_192),
                pstate: Some(2),
                gpu_util_pct: Some(14),
                mem_util_pct: Some(21),
                enc_util_pct: Some(0),
                dec_util_pct: Some(0),
                nvenc_sessions_max: Some(u16::MAX as u32),
                pcie_gen: None,
                pcie_width: None,
                ecc_errors: None,
            },
            tuning: TuningState {
                power_limit_mw: 220_000,
                fan_pct: 35,
                sm_clock_mhz: 1_800,
                mem_clock_mhz: 7_000,
            },
            limits: TuningLimits {
                min_power_mw: 100_000,
                max_power_mw: 250_000,
                max_fan_pct: 100,
                max_sm_clock_mhz: 2_500,
                max_mem_clock_mhz: 10_000,
            },
        }
    }
}

impl GpuControlBackend for MockBackend {
    fn is_mock(&self) -> bool {
        true
    }
    fn enumerate_adapters(&mut self) -> Result<Vec<AdapterInfo>, BackendError> {
        #[cfg(test)]
        if self.fail_enumeration {
            return Err(BackendError("NvAdmin unavailable (test)".to_owned()));
        }
        Ok(self.adapters.clone())
    }

    fn telemetry(&mut self, adapter_id: u32) -> Result<Telemetry, BackendError> {
        self.ensure_adapter(adapter_id)?;
        Ok(self.telemetry)
    }

    fn tuning_state(&mut self, adapter_id: u32) -> Result<TuningState, BackendError> {
        self.ensure_adapter(adapter_id)?;
        Ok(self.tuning)
    }

    fn tuning_limits(&mut self, adapter_id: u32) -> Result<TuningLimits, BackendError> {
        self.ensure_adapter(adapter_id)?;
        Ok(self.limits)
    }

    fn set_tuning(&mut self, adapter_id: u32, state: TuningState) -> Result<(), BackendError> {
        self.ensure_adapter(adapter_id)?;
        self.tuning = state;
        Ok(())
    }

    fn display_backend_status(&self) -> &'static str {
        "mock topology only; no Windows CCD calls are made"
    }

    fn display_topology(&mut self) -> Result<crate::display::DisplayTopology, BackendError> {
        Ok(crate::display::sample_topology())
    }

    fn scanout_paths(&mut self) -> Result<crate::win_ccd::ScanoutPaths, BackendError> {
        use crate::win_ccd::{group_scanout_paths, ScanoutPath};
        let active = ScanoutPath {
            source_luid: 1,
            target_luid: 1,
            source_id: 0,
            target_id: 0x100,
            flags: 1,
            source_status_flags: 1,
            target_status_flags: 1,
            target_available: true,
            monitor_name: Some("Mock monitor".to_owned()),
        };
        let inactive = ScanoutPath {
            source_luid: 2,
            target_luid: 2,
            flags: 0,
            source_status_flags: 0,
            target_status_flags: 0,
            target_available: false,
            monitor_name: None,
            ..active.clone()
        };
        Ok(group_scanout_paths([active, inactive]))
    }

    fn unlock_status(&mut self, adapter_id: u32) -> Result<Vec<String>, BackendError> {
        let adapter = self
            .adapters
            .iter()
            .find(|adapter| adapter.adapter_id == adapter_id)
            .ok_or_else(|| BackendError(format!("unknown adapter id {adapter_id:#x}")))?;
        let hex_or_missing = |value: Option<u32>| {
            value.map_or_else(|| "unavailable".to_owned(), |value| format!("{value:#x}"))
        };
        let state_or_missing = |value: Option<u8>| {
            value.map_or_else(|| "unavailable".to_owned(), |value| value.to_string())
        };
        let rebar_or_missing = |value: Option<u32>| {
            value.map_or_else(|| "unavailable".to_owned(), |value| value.to_string())
        };
        let decimal_or_missing = |value: Option<u32>| {
            value.map_or_else(|| "unavailable".to_owned(), |value| value.to_string())
        };
        Ok(vec![
            format!(
                "P2P raw capability mask: {} (mock fixture; request semantics unverified)",
                hex_or_missing(adapter.p2p_caps_mask)
            ),
            format!(
                "System feature mask: {} (mock fixture raw query model)",
                hex_or_missing(adapter.feature_mask)
            ),
            format!(
                "WDDM capability mask: {} (mock fixture raw query model)",
                hex_or_missing(adapter.wddm_caps_mask)
            ),
            format!(
                "CUDA API version: {} (mock fixture raw integer)",
                decimal_or_missing(adapter.cuda_api_version)
            ),
            format!(
                "Resizable BAR: mock fixture raw query state {}",
                rebar_or_missing(adapter.rebar_state)
            ),
            format!(
                "TCC: mock fixture raw query state {}",
                state_or_missing(adapter.tcc_mode_state)
            ),
            format!(
                "NVENC: mock fixture queried session limit {}",
                decimal_or_missing(adapter.nvenc_sessions_max)
            ),
            "Fan/power/clock setters: mock backend only".to_owned(),
        ])
    }
}

impl MockBackend {
    #[cfg(test)]
    pub(crate) fn set_adapters(&mut self, adapters: Vec<AdapterInfo>) {
        self.adapters = adapters;
    }

    fn ensure_adapter(&self, adapter_id: u32) -> Result<(), BackendError> {
        if self
            .adapters
            .iter()
            .any(|adapter| adapter.adapter_id == adapter_id)
        {
            Ok(())
        } else {
            Err(BackendError(format!("unknown adapter id {adapter_id:#x}")))
        }
    }
}
