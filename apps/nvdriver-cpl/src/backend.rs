#[cfg(windows)]
use nv_win_abi::escape_params::IOCTL_NV_ADMIN_READ_KLOG;
#[cfg(windows)]
use nv_win_abi::wddm::{
    esc_id, KmdAdapterInfo, KmdCudaApiVersion, KmdCudaP2pCaps, KmdCudaUvaRange, KmdFeatureMask,
    KmdNvencCaps, KmdNvmlPowerState, KmdNvmlTelemetry, KmdNvmlUtilization, KmdPciLocation,
    KmdRebarState, KmdTccMode, KmdVramMemoryInfo, KmdWddmCaps, NvAdminEnumAdapters,
    NvAdminIoctlHeader, NvlEscapeHeader, IOCTL_NV_ADMIN_ENUM_ADAPTERS, IOCTL_NV_ADMIN_ESCAPE,
    NVL_ESC_CLIENT_SIGNATURE, NVL_ESC_SIGNATURE, NVL_ESC_STATUS_SUCCESS, NVL_ESC_VERSION_1_2,
};
#[cfg(windows)]
use nv_win_abi::Wire;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterInfo {
    pub adapter_id: u32,
    pub name: String,
    pub branch: String,
    pub driver_version: u32,
    pub vram_total_mb: Option<u32>,
    pub vram_free_mb: Option<u32>,
    pub pci_location: Option<PciLocation>,
    pub rebar_state: Option<u32>,
    pub tcc_mode_state: Option<u8>,
    pub power_state: Option<u8>,
    pub nvenc_sessions_max: Option<u32>,
    pub feature_mask: Option<u32>,
    pub wddm_caps_mask: Option<u32>,
    pub cuda_api_version: Option<u32>,
    pub cuda_uva_range: Option<CudaUvaRange>,
    pub p2p_caps_mask: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CudaUvaRange {
    pub va_start: u64,
    pub va_end: u64,
}

pub(crate) fn format_cuda_uva_range(range: Option<CudaUvaRange>) -> String {
    match range {
        Some(range) => format!(
            "CUDA UVA range (reported): {:#018x} to {:#018x}",
            range.va_start, range.va_end
        ),
        None => "CUDA UVA range (reported): unavailable".to_owned(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PciLocation {
    pub domain: u32,
    pub bus: u32,
    pub device: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Telemetry {
    pub temp_c: Option<u32>,
    pub power_mw: Option<u32>,
    pub power_limit_mw: Option<u32>,
    pub fan_pct: Option<u32>,
    pub sm_clock_mhz: Option<u32>,
    pub mem_clock_mhz: Option<u32>,
    pub vram_used_mb: Option<u32>,
    pub vram_total_mb: Option<u32>,
    pub pstate: Option<u32>,
    pub gpu_util_pct: Option<u32>,
    pub mem_util_pct: Option<u32>,
    pub enc_util_pct: Option<u32>,
    pub dec_util_pct: Option<u32>,
    pub nvenc_sessions_max: Option<u32>,
    pub pcie_gen: Option<u32>,
    pub pcie_width: Option<u32>,
    pub ecc_errors: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TuningState {
    pub power_limit_mw: u32,
    pub fan_pct: u8,
    pub sm_clock_mhz: u32,
    pub mem_clock_mhz: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TuningLimits {
    pub min_power_mw: u32,
    pub max_power_mw: u32,
    pub max_fan_pct: u8,
    pub max_sm_clock_mhz: u32,
    pub max_mem_clock_mhz: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TuningRequest {
    pub power_limit_mw: Option<u32>,
    pub fan_pct: Option<u8>,
    pub sm_clock_mhz: Option<u32>,
    pub mem_clock_mhz: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackendError(pub String);

impl std::fmt::Display for BackendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BackendError {}

pub trait GpuControlBackend {
    fn is_mock(&self) -> bool {
        false
    }
    fn enumerate_adapters(&mut self) -> Result<Vec<AdapterInfo>, BackendError>;
    fn telemetry(&mut self, adapter_id: u32) -> Result<Telemetry, BackendError>;
    fn tuning_state(&mut self, adapter_id: u32) -> Result<TuningState, BackendError>;
    fn tuning_limits(&mut self, adapter_id: u32) -> Result<TuningLimits, BackendError>;
    fn set_tuning(&mut self, adapter_id: u32, state: TuningState) -> Result<(), BackendError>;
    fn display_topology(&mut self) -> Result<crate::display::DisplayTopology, BackendError>;
    fn scanout_paths(&mut self) -> Result<crate::win_ccd::ScanoutPaths, BackendError>;
    fn read_klog(&mut self) -> Result<Vec<u8>, BackendError> {
        Err(BackendError(
            "read-only KMD klog query is unavailable".to_owned(),
        ))
    }
    fn display_backend_status(&self) -> &'static str;
    fn unlock_status(&mut self, adapter_id: u32) -> Result<Vec<String>, BackendError>;
}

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

#[cfg(windows)]
pub struct WinBackend {
    handle: Result<*mut std::ffi::c_void, BackendError>,
}

#[cfg(windows)]
impl WinBackend {
    pub fn connect() -> Result<Self, BackendError> {
        Ok(Self {
            handle: Ok(Self::open_admin()?),
        })
    }

    /// Allows independent CCD queries if NvAdminDevice is unavailable.
    pub fn for_diagnostics() -> Self {
        Self {
            handle: Self::open_admin(),
        }
    }

    fn open_admin() -> Result<*mut std::ffi::c_void, BackendError> {
        use std::os::windows::ffi::OsStrExt;
        let path: Vec<u16> = std::ffi::OsStr::new(r"\\.\NvAdminDevice")
            .encode_wide()
            .chain(Some(0))
            .collect();
        // SAFETY: `path` is NUL-terminated and remains alive for the call.
        let handle = unsafe {
            win32::create_file_w(
                path.as_ptr(),
                0xC000_0000,
                0x0000_0003,
                std::ptr::null_mut(),
                3,
                0x80,
                std::ptr::null_mut(),
            )
        };
        if handle == win32::invalid_handle() {
            return Err(BackendError(format!(
                "open \\\\.\\NvAdminDevice failed (Win32 error {})",
                // SAFETY: GetLastError has no preconditions.
                unsafe { win32::get_last_error() }
            )));
        }
        Ok(handle)
    }

    fn ioctl(&mut self, code: u32, buffer: &mut [u8]) -> Result<usize, BackendError> {
        let handle = *self.handle.as_ref().map_err(Clone::clone)?;
        let mut returned = 0u32;
        // SAFETY: buffer is valid for the synchronous in/out operation and the driver owns no pointer into it after return.
        let ok = unsafe {
            win32::device_io_control(
                handle,
                code,
                buffer.as_ptr().cast(),
                buffer.len() as u32,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(BackendError(format!(
                "DeviceIoControl({code:#010x}) failed (Win32 error {})",
                // SAFETY: GetLastError has no preconditions.
                unsafe { win32::get_last_error() }
            )));
        }
        if returned as usize > buffer.len() {
            return Err(BackendError(
                "driver returned an oversized byte count".to_owned(),
            ));
        }
        Ok(returned as usize)
    }

    fn query_escape(
        &mut self,
        adapter_id: u32,
        escape_id: u32,
        payload_size: usize,
    ) -> Result<Vec<u8>, BackendError> {
        self.query_escape_seeded(adapter_id, escape_id, &vec![0; payload_size])
    }

    fn query_escape_seeded(
        &mut self,
        adapter_id: u32,
        escape_id: u32,
        initial_payload: &[u8],
    ) -> Result<Vec<u8>, BackendError> {
        let payload_size = initial_payload.len();
        let escape_size = NvlEscapeHeader::SIZE
            .checked_add(payload_size)
            .ok_or_else(|| BackendError("escape size overflow".to_owned()))?;
        let mut packet = vec![0u8; NvAdminIoctlHeader::SIZE + escape_size];
        let ioctl_header = NvAdminIoctlHeader {
            adapter_id,
            flags: 0,
            escape_size: u32::try_from(escape_size)
                .map_err(|_| BackendError("escape exceeds 32-bit size".to_owned()))?,
        };
        ioctl_header
            .encode(&mut packet[..NvAdminIoctlHeader::SIZE])
            .map_err(|error| BackendError(format!("encode ioctl header: {error:?}")))?;
        let escape_header = NvlEscapeHeader {
            signature: NVL_ESC_SIGNATURE,
            version: NVL_ESC_VERSION_1_2,
            size: escape_size as u32,
            client_signature: NVL_ESC_CLIENT_SIGNATURE,
            escape_id,
            reserved0: [0; 3],
            context_id: 0,
            reserved1: [0; 3],
        };
        escape_header
            .encode(
                &mut packet
                    [NvAdminIoctlHeader::SIZE..NvAdminIoctlHeader::SIZE + NvlEscapeHeader::SIZE],
            )
            .map_err(|error| BackendError(format!("encode escape header: {error:?}")))?;
        let payload_start = NvAdminIoctlHeader::SIZE + NvlEscapeHeader::SIZE;
        let payload_end = payload_start
            .checked_add(payload_size)
            .ok_or_else(|| BackendError("escape payload overflow".to_owned()))?;
        packet
            .get_mut(payload_start..payload_end)
            .ok_or_else(|| BackendError("escape payload exceeds packet".to_owned()))?
            .copy_from_slice(initial_payload); // panic-audit: guarded(dst range length equals payload length)
        self.ioctl(IOCTL_NV_ADMIN_ESCAPE, &mut packet)?;
        let status_offset = NvAdminIoctlHeader::SIZE + 0x2c;
        let status_bytes = packet
            .get(status_offset..status_offset + 4)
            .ok_or_else(|| BackendError("short escape response header".to_owned()))?;
        let status = u32::from_le_bytes(
            status_bytes
                .try_into()
                .map_err(|_| BackendError("short escape response header".to_owned()))?,
        );
        if status < NVL_ESC_STATUS_SUCCESS {
            return Err(BackendError(format!(
                "escape {escape_id:#010x} returned NVL header status {status:#010x} (UNVERIFIED)"
            )));
        }
        Ok(packet[NvAdminIoctlHeader::SIZE + NvlEscapeHeader::SIZE..].to_vec())
    }
}

#[cfg(windows)]
impl Drop for WinBackend {
    fn drop(&mut self) {
        if let Ok(handle) = &self.handle {
            // SAFETY: this handle is owned by this instance and is closed once.
            unsafe { win32::close_handle(*handle) };
        }
    }
}

#[cfg(windows)]
impl GpuControlBackend for WinBackend {
    fn enumerate_adapters(&mut self) -> Result<Vec<AdapterInfo>, BackendError> {
        let mut bytes = vec![0u8; NvAdminEnumAdapters::SIZE];
        NvAdminEnumAdapters {
            mode: 1,
            adapter_count: 0,
            adapter_ids: [0; 32],
        }
        .encode(&mut bytes)
        .map_err(|error| BackendError(format!("encode adapter query: {error:?}")))?;
        self.ioctl(IOCTL_NV_ADMIN_ENUM_ADAPTERS, &mut bytes)?;
        let result = NvAdminEnumAdapters::decode(&bytes)
            .map_err(|error| BackendError(format!("decode adapter query: {error:?}")))?;
        let count = (result.adapter_count as usize).min(result.adapter_ids.len());
        let mut adapters = Vec::with_capacity(count);
        for adapter_id in result.adapter_ids.into_iter().take(count) {
            let info_bytes =
                self.query_escape(adapter_id, esc_id::KMD_ADAPTER_INFO, KmdAdapterInfo::SIZE)?;
            let info = KmdAdapterInfo::decode(&info_bytes)
                .map_err(|error| BackendError(format!("decode adapter info: {error:?}")))?;
            let vram = self
                .query_escape(
                    adapter_id,
                    esc_id::KMD_GET_VRAM_MEMORY_INFO,
                    KmdVramMemoryInfo::SIZE,
                )
                .and_then(|payload| {
                    KmdVramMemoryInfo::decode(&payload)
                        .map_err(|error| BackendError(format!("decode VRAM info: {error:?}")))
                })
                .ok();
            let pci_location = self
                .query_escape(
                    adapter_id,
                    esc_id::KMD_GET_PCI_LOCATION,
                    KmdPciLocation::SIZE,
                )
                .and_then(|payload| {
                    KmdPciLocation::decode(&payload)
                        .map_err(|error| BackendError(format!("decode PCI location: {error:?}")))
                })
                .ok()
                .map(|value| PciLocation {
                    domain: value.domain,
                    bus: value.bus,
                    device: value.device,
                });
            let rebar_state = self
                .query_escape(
                    adapter_id,
                    esc_id::KMD_QUERY_REBAR_STATE,
                    KmdRebarState::SIZE,
                )
                .and_then(|payload| {
                    KmdRebarState::decode(&payload)
                        .map_err(|error| BackendError(format!("decode REBAR state: {error:?}")))
                })
                .ok()
                .map(|value| value.state);
            let tcc_mode_state = self
                .query_escape(adapter_id, esc_id::KMD_QUERY_TCC_MODE, KmdTccMode::SIZE)
                .and_then(|payload| {
                    KmdTccMode::decode(&payload)
                        .map_err(|error| BackendError(format!("decode TCC mode: {error:?}")))
                })
                .ok()
                .map(|value| value.mode_state);
            let power_state = self
                .query_escape(
                    adapter_id,
                    esc_id::KMD_NVML_QUERY_POWER_STATE,
                    KmdNvmlPowerState::SIZE,
                )
                .and_then(|payload| {
                    KmdNvmlPowerState::decode(&payload)
                        .map_err(|error| BackendError(format!("decode power state: {error:?}")))
                })
                .ok()
                .map(|value| value.power_state);
            let nvenc_sessions_max = self
                .query_escape(adapter_id, esc_id::KMD_QUERY_NVENC_CAPS, KmdNvencCaps::SIZE)
                .and_then(|payload| {
                    KmdNvencCaps::decode(&payload)
                        .map_err(|error| BackendError(format!("decode NVENC caps: {error:?}")))
                })
                .ok()
                .map(|value| value.sessions_max);
            let feature_mask = self
                .query_escape(
                    adapter_id,
                    esc_id::KMD_QUERY_FEATURE_MASK,
                    KmdFeatureMask::SIZE,
                )
                .and_then(|payload| {
                    KmdFeatureMask::decode(&payload)
                        .map_err(|error| BackendError(format!("decode feature mask: {error:?}")))
                })
                .ok()
                .map(|value| value.mask);
            let wddm_caps_mask = self
                .query_escape(adapter_id, esc_id::KMD_QUERY_WDDM_CAPS, KmdWddmCaps::SIZE)
                .and_then(|payload| {
                    KmdWddmCaps::decode(&payload)
                        .map_err(|error| BackendError(format!("decode WDDM caps: {error:?}")))
                })
                .ok()
                .map(|value| value.caps_mask);
            let cuda_api_version = self
                .query_escape(
                    adapter_id,
                    esc_id::KMD_CUDA_GET_API_VERSION,
                    KmdCudaApiVersion::SIZE,
                )
                .and_then(|payload| {
                    KmdCudaApiVersion::decode(&payload).map_err(|error| {
                        BackendError(format!("decode CUDA API version: {error:?}"))
                    })
                })
                .ok()
                .map(|value| value.api_version);
            let cuda_uva_range = self
                .query_escape(
                    adapter_id,
                    esc_id::KMD_CUDA_QUERY_UVA_RANGE,
                    KmdCudaUvaRange::SIZE,
                )
                .ok()
                .and_then(|payload| KmdCudaUvaRange::decode(&payload).ok())
                .filter(|reply| reply.valid == 1)
                .map(|reply| CudaUvaRange {
                    va_start: reply.va_start(),
                    va_end: reply.va_end(),
                });
            // The first P2P request dword is preserved by the handler; its peer-ID semantics are
            // unverified, so the Control Panel sends zero and reports only the raw returned mask.
            let mut p2p_request = [0u8; KmdCudaP2pCaps::SIZE];
            KmdCudaP2pCaps {
                peer_gpu_id: 0,
                p2p_caps_mask: 0,
            }
            .encode(&mut p2p_request)
            .map_err(|error| BackendError(format!("encode P2P caps query: {error:?}")))?;
            let p2p_caps_mask = self
                .query_escape_seeded(adapter_id, esc_id::KMD_CUDA_GET_P2P_CAPS, &p2p_request)
                .and_then(|payload| {
                    KmdCudaP2pCaps::decode(&payload)
                        .map_err(|error| BackendError(format!("decode P2P caps: {error:?}")))
                })
                .ok()
                .map(|value| value.p2p_caps_mask);
            adapters.push(AdapterInfo {
                adapter_id,
                name: c_string(&info.adapter_name),
                branch: c_string(&info.branch_name),
                driver_version: info.driver_version_num,
                vram_total_mb: vram.map(|value| value.total_vram_kb / 1024),
                vram_free_mb: vram.map(|value| value.free_vram_kb / 1024),
                pci_location,
                rebar_state,
                tcc_mode_state,
                power_state,
                nvenc_sessions_max,
                feature_mask,
                wddm_caps_mask,
                cuda_api_version,
                cuda_uva_range,
                p2p_caps_mask,
            });
        }
        Ok(adapters)
    }

    fn telemetry(&mut self, adapter_id: u32) -> Result<Telemetry, BackendError> {
        let snapshot = self.query_escape(
            adapter_id,
            esc_id::KMD_NVML_GET_TELEMETRY,
            KmdNvmlTelemetry::SIZE,
        )?;
        let snapshot = KmdNvmlTelemetry::decode(&snapshot)
            .map_err(|error| BackendError(format!("decode telemetry: {error:?}")))?;
        let utilization = self
            .query_escape(
                adapter_id,
                esc_id::KMD_NVML_GET_UTILIZATION,
                KmdNvmlUtilization::SIZE,
            )
            .and_then(|bytes| {
                KmdNvmlUtilization::decode(&bytes)
                    .map_err(|error| BackendError(format!("decode utilization: {error:?}")))
            })
            .ok();
        let nvenc = self
            .query_escape(adapter_id, esc_id::KMD_QUERY_NVENC_CAPS, KmdNvencCaps::SIZE)
            .and_then(|payload| {
                KmdNvencCaps::decode(&payload)
                    .map_err(|error| BackendError(format!("decode NVENC caps: {error:?}")))
            })
            .ok();
        Ok(Telemetry {
            temp_c: Some(snapshot.temp_c),
            power_mw: Some(snapshot.power_mw),
            power_limit_mw: Some(snapshot.power_limit_mw),
            fan_pct: Some(snapshot.fan_pct),
            sm_clock_mhz: Some(snapshot.sm_clock_mhz),
            mem_clock_mhz: Some(snapshot.mem_clock_mhz),
            vram_used_mb: Some(snapshot.vram_used_mb),
            vram_total_mb: Some(snapshot.vram_total_mb),
            pstate: Some(snapshot.pstate),
            gpu_util_pct: utilization.map(|value| value.gpu_pct),
            mem_util_pct: utilization.map(|value| value.mem_pct),
            enc_util_pct: utilization.map(|value| value.enc_pct),
            dec_util_pct: utilization.map(|value| value.dec_pct),
            nvenc_sessions_max: nvenc
                .map(|value| value.sessions_max)
                .or_else(|| utilization.map(|value| value.nvenc_sessions_max)),
            pcie_gen: Some(snapshot.pcie_gen),
            pcie_width: Some(snapshot.pcie_width),
            ecc_errors: Some(snapshot.ecc_errors),
        })
    }

    fn tuning_state(&mut self, _adapter_id: u32) -> Result<TuningState, BackendError> {
        Err(BackendError(
            "live tuning state is not wired to a typed, reviewed query".to_owned(),
        ))
    }

    fn tuning_limits(&mut self, _adapter_id: u32) -> Result<TuningLimits, BackendError> {
        Err(BackendError(
            "live tuning limits are not available".to_owned(),
        ))
    }

    fn set_tuning(&mut self, _adapter_id: u32, _state: TuningState) -> Result<(), BackendError> {
        Err(BackendError(
            "live tuning writes are disabled: no verified setter contract".to_owned(),
        ))
    }

    fn display_backend_status(&self) -> &'static str {
        "Windows CCD query is read-only; no display configuration is changed"
    }

    fn display_topology(&mut self) -> Result<crate::display::DisplayTopology, BackendError> {
        crate::win_ccd::query_topology().map_err(BackendError)
    }

    fn scanout_paths(&mut self) -> Result<crate::win_ccd::ScanoutPaths, BackendError> {
        crate::win_ccd::query_scanout_paths().map_err(BackendError)
    }

    fn read_klog(&mut self) -> Result<Vec<u8>, BackendError> {
        let mut bytes = vec![0; nv_win_core::gpu::vm_evidence::KLOG_RING_BYTES];
        let written = self.ioctl(IOCTL_NV_ADMIN_READ_KLOG, &mut bytes)?;
        bytes.truncate(written);
        Ok(bytes)
    }

    fn unlock_status(&mut self, adapter_id: u32) -> Result<Vec<String>, BackendError> {
        let adapter = self
            .enumerate_adapters()?
            .into_iter()
            .find(|value| value.adapter_id == adapter_id)
            .ok_or_else(|| BackendError(format!("unknown adapter id {adapter_id:#x}")))?;
        let pci = adapter.pci_location.map_or_else(
            || "unavailable".to_owned(),
            |value| {
                format!(
                    "{:04x}:{:02x}:{:02x}",
                    value.domain, value.bus, value.device
                )
            },
        );
        Ok(vec![
            format!("P2P raw capability mask: {} (query request word is zero; peer-ID semantics unverified)", optional_u32(adapter.p2p_caps_mask)),
            format!("System feature mask: {} (raw)", optional_u32(adapter.feature_mask)),
            format!("WDDM capability mask: {} (raw)", optional_u32(adapter.wddm_caps_mask)),
            format!("CUDA API version: {} (raw integer)", optional_u32(adapter.cuda_api_version)),
            format!("PCI location: {pci}"),
            format!(
                "NVENC queried maximum sessions: {}",
                optional_u32(adapter.nvenc_sessions_max)
            ),
            format!(
                "Resizable BAR raw query state: {}",
                optional_u32(adapter.rebar_state)
            ),
            format!(
                "TCC raw query state: {} (read-only)",
                optional_u8(adapter.tcc_mode_state)
            ),
            format!(
                "Power raw query state: {} (read-only)",
                optional_u8(adapter.power_state)
            ),
            "Fan/power/clock writes: disabled pending verified setter contracts".to_owned(),
        ])
    }
}

#[cfg(windows)]
fn optional_u32(value: Option<u32>) -> String {
    value.map_or_else(|| "unavailable".to_owned(), |value| value.to_string())
}

#[cfg(windows)]
fn optional_u8(value: Option<u8>) -> String {
    value.map_or_else(|| "unavailable".to_owned(), |value| value.to_string())
}

#[cfg(windows)]
fn c_string(bytes: &[u8]) -> String {
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    String::from_utf8_lossy(bytes.get(..end).unwrap_or_default()).into_owned()
}

#[cfg(windows)]
mod win32 {
    use std::ffi::c_void;

    pub const fn invalid_handle() -> *mut c_void {
        -1isize as *mut c_void
    }

    unsafe extern "system" {
        #[link_name = "CreateFileW"]
        pub fn create_file_w(
            file_name: *const u16,
            desired_access: u32,
            share_mode: u32,
            security_attributes: *mut c_void,
            creation_disposition: u32,
            flags_and_attributes: u32,
            template_file: *mut c_void,
        ) -> *mut c_void;
        #[link_name = "DeviceIoControl"]
        pub fn device_io_control(
            device: *mut c_void,
            control_code: u32,
            input_buffer: *const c_void,
            input_buffer_size: u32,
            output_buffer: *mut c_void,
            output_buffer_size: u32,
            bytes_returned: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        #[link_name = "CloseHandle"]
        pub fn close_handle(object: *mut c_void) -> i32;
        #[link_name = "GetLastError"]
        pub fn get_last_error() -> u32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mock_backend_enumerates_and_reads_telemetry() {
        let mut backend = MockBackend::default();
        let adapters = backend.enumerate_adapters().unwrap();
        assert_eq!(adapters.len(), 1);
        assert_eq!(adapters[0].adapter_id, 0x0600);
        assert_eq!(adapters[0].pci_location.unwrap().bus, 6);
        assert_eq!(adapters[0].rebar_state, Some(1));
        assert_eq!(adapters[0].tcc_mode_state, Some(1));
        assert_eq!(adapters[0].power_state, Some(1));
        assert_eq!(adapters[0].nvenc_sessions_max, Some(u16::MAX as u32));
        assert_eq!(adapters[0].feature_mask, Some(0x0f));
        assert_eq!(adapters[0].wddm_caps_mask, Some(1));
        assert_eq!(adapters[0].cuda_api_version, Some(12_080));
        assert_eq!(adapters[0].p2p_caps_mask, Some(0x33));
        assert_eq!(backend.telemetry(0x0600).unwrap().temp_c, Some(42));
        assert!(backend.telemetry(9).is_err());
        let unlocks = backend.unlock_status(0x0600).unwrap();
        assert!(unlocks
            .iter()
            .any(|line| line.contains("P2P raw capability mask")));
        assert!(unlocks
            .iter()
            .any(|line| line.contains("CUDA API version: 12080")));
    }

    #[test]
    fn mock_unlock_status_unknown_adapter_is_error_not_panic() {
        let mut backend = MockBackend::default();
        assert_eq!(
            backend.unlock_status(9),
            Err(BackendError("unknown adapter id 0x9".to_owned()))
        );
        assert!(backend.unlock_status(0x0600).is_ok());
    }

    #[test]
    fn mock_tuning_write_is_scoped_to_adapter() {
        let mut backend = MockBackend::default();
        let next = TuningState {
            fan_pct: 40,
            ..backend.tuning_state(0x0600).unwrap()
        };
        backend.set_tuning(0x0600, next).unwrap();
        assert_eq!(backend.tuning_state(0x0600).unwrap().fan_pct, 40);
    }
}
