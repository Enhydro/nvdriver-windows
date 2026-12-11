//! Read-only Windows CCD queries. The FFI layouts below mirror the public
//! DISPLAYCONFIG structures; decoding and formatting stay platform-neutral.

use crate::display::{DisplayMode, DisplaySource, DisplayTopology, PixelFormat};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CcdPathSnapshot {
    pub source_id: u32,
    pub target_id: u32,
    pub source_mode_index: u32,
    pub target_mode_index: u32,
    pub active: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CcdSourceMode {
    pub width: u32,
    pub height: u32,
    pub pixel_format: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CcdTargetMode {
    pub refresh_num: u32,
    pub refresh_den: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AdvancedColorState {
    pub supported: bool,
    pub enabled: bool,
    pub wide_color_enforced: bool,
    pub bits_per_channel: u32,
}

pub fn decode_pixel_format(format: u32) -> PixelFormat {
    PixelFormat::Other(format)
}

pub fn topology_from_snapshots(
    paths: &[CcdPathSnapshot],
    source_modes: &[Option<CcdSourceMode>],
    target_modes: &[Option<CcdTargetMode>],
    target_names: &[String],
    advanced_color: &[Option<AdvancedColorState>],
) -> DisplayTopology {
    let sources = paths
        .iter()
        .enumerate()
        .map(|(index, path)| {
            let source = source_modes
                .get(path.source_mode_index as usize)
                .copied()
                .flatten();
            let target = target_modes
                .get(path.target_mode_index as usize)
                .copied()
                .flatten();
            let color = advanced_color.get(index).copied().flatten();
            DisplaySource {
                source_id: path.source_id,
                target_id: path.target_id,
                name: target_names.get(index).cloned().unwrap_or_default(),
                active: path.active,
                mode: DisplayMode {
                    width: source.map_or(0, |mode| mode.width),
                    height: source.map_or(0, |mode| mode.height),
                    refresh_num: target.map_or(0, |mode| mode.refresh_num),
                    refresh_den: target.map_or(0, |mode| mode.refresh_den),
                    format: source.map_or(PixelFormat::Other(0), |mode| {
                        decode_pixel_format(mode.pixel_format)
                    }),
                },
                hdr_enabled: false,
                vrr_enabled: false,
                advanced_color_supported: color.map(|state| state.supported),
                advanced_color_enabled: color.map(|state| state.enabled),
                wide_color_enforced: color.map(|state| state.wide_color_enforced),
                bits_per_color_channel: color.map(|state| state.bits_per_channel),
            }
        })
        .collect();
    DisplayTopology { sources }
}

/// Path data from a single QDC_ALL_PATHS query. IDs are scoped to their LUID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScanoutPath {
    pub source_luid: u64,
    pub target_luid: u64,
    pub source_id: u32,
    pub target_id: u32,
    pub flags: u32,
    pub source_status_flags: u32,
    pub target_status_flags: u32,
    pub target_available: bool,
    pub monitor_name: Option<String>,
}

impl ScanoutPath {
    pub fn active(&self) -> bool {
        self.flags & 1 != 0 // DISPLAYCONFIG_PATH_ACTIVE
    }
}

pub type ScanoutPaths = std::collections::BTreeMap<u64, Vec<ScanoutPath>>;

/// Groups paths by output adapter, preserving CCD priority order within each group.
pub fn group_scanout_paths(paths: impl IntoIterator<Item = ScanoutPath>) -> ScanoutPaths {
    let mut adapters = ScanoutPaths::new();
    for path in paths {
        adapters.entry(path.target_luid).or_default().push(path);
    }
    adapters
}

#[cfg(windows)]
pub fn query_scanout_paths() -> Result<ScanoutPaths, String> {
    use win32::*;
    let config = query_paths(QDC_ALL_PATHS)?;
    let mut names = std::collections::BTreeMap::new();
    Ok(group_scanout_paths(config.paths.into_iter().map(|path| {
        let target_luid = path.target.adapter.bits();
        let name = names
            .entry((target_luid, path.target.id))
            .or_insert_with(|| {
                let mut target = TargetName::new(path.target.adapter, path.target.id);
                // SAFETY: target carries the correctly sized public target name payload.
                let status = unsafe { DisplayConfigGetDeviceInfo(&mut target.header) };
                let name = wide_to_string(&target.friendly_name);
                (status == 0 && !name.is_empty()).then_some(name)
            });
        ScanoutPath {
            source_luid: path.source.adapter.bits(),
            target_luid,
            source_id: path.source.id,
            target_id: path.target.id,
            flags: path.flags,
            source_status_flags: path.source.status_flags,
            target_status_flags: path.target.status_flags,
            target_available: path.target.available != 0,
            monitor_name: name.clone(),
        }
    })))
}

#[cfg(windows)]
pub fn query_topology() -> Result<DisplayTopology, String> {
    use win32::*;
    let CcdConfiguration { paths, modes } = query_configuration()?;
    let mut snapshots = Vec::with_capacity(paths.len());
    let mut source_modes = vec![None; modes.len()];
    let mut target_modes = vec![None; modes.len()];
    let mut names = Vec::with_capacity(paths.len());
    let mut color = Vec::with_capacity(paths.len());
    for path in paths {
        let source_index = path.source.mode_info_idx as usize;
        let target_index = path.target.mode_info_idx as usize;
        if let Some(mode_info) = modes.get(source_index).filter(|info| info.info_type == 1) {
            // SAFETY: info_type 1 selects the source-mode union member.
            let mode = unsafe { mode_info.mode.source };
            if let Some(slot) = source_modes.get_mut(source_index) {
                *slot = Some(CcdSourceMode {
                    width: mode.width,
                    height: mode.height,
                    pixel_format: mode.pixel_format,
                });
            }
        }
        if let Some(mode_info) = modes.get(target_index).filter(|info| info.info_type == 2) {
            // SAFETY: info_type 2 selects the target-mode union member.
            let signal = unsafe { mode_info.mode.target.signal };
            if let Some(slot) = target_modes.get_mut(target_index) {
                *slot = Some(CcdTargetMode {
                    refresh_num: signal.v_sync.num,
                    refresh_den: signal.v_sync.den,
                });
            }
        }
        let mut target_name = TargetName::new(path.target.adapter, path.target.id);
        // SAFETY: target_name has the required header and full documented payload size.
        let _ = unsafe { DisplayConfigGetDeviceInfo(&mut target_name.header) };
        names.push(wide_to_string(&target_name.friendly_name));
        let mut advanced = AdvancedColorInfo::new(path.target.adapter, path.target.id);
        // SAFETY: advanced has the public advanced-color request header and payload.
        let advanced_ok = unsafe { DisplayConfigGetDeviceInfo(&mut advanced.header) } == 0;
        color.push(advanced_ok.then_some(AdvancedColorState {
            supported: advanced.value & 1 != 0,
            enabled: advanced.value & 2 != 0,
            wide_color_enforced: advanced.value & 4 != 0,
            bits_per_channel: advanced.bits_per_channel,
        }));
        snapshots.push(CcdPathSnapshot {
            source_id: path.source.id,
            target_id: path.target.id,
            source_mode_index: source_index as u32,
            target_mode_index: target_index as u32,
            active: path.flags & 1 != 0,
        });
    }
    Ok(topology_from_snapshots(
        &snapshots,
        &source_modes,
        &target_modes,
        &names,
        &color,
    ))
}

#[cfg(windows)]
#[derive(Default)]
pub struct WinCcdApplier {
    snapshot: Option<win32::CcdConfiguration>,
}

#[cfg(windows)]
impl crate::display::CcdApplier for WinCcdApplier {
    fn capture_current(&mut self) -> Result<(), String> {
        self.snapshot = Some(win32::query_configuration()?);
        Ok(())
    }

    fn validate_plan(&mut self, plan: crate::display::DisplayModePlan) -> Result<(), String> {
        let config = win32::query_configuration()?;
        win32::ensure_requested_mode_is_current(&config, plan)?;
        win32::set_configuration(&config, true)
    }

    fn apply_plan(&mut self, plan: crate::display::DisplayModePlan) -> Result<(), String> {
        let config = self
            .snapshot
            .as_ref()
            .ok_or("display config snapshot missing")?;
        win32::ensure_requested_mode_is_current(config, plan)?;
        win32::set_configuration(config, false)
    }

    fn rollback(&mut self) -> Result<(), String> {
        if let Some(config) = self.snapshot.take() {
            win32::set_configuration(&config, false)?;
        }
        Ok(())
    }

    fn discard_snapshot(&mut self) {
        self.snapshot = None;
    }
}

#[cfg(windows)]
fn wide_to_string(value: &[u16]) -> String {
    let end = value
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(value.len());
    String::from_utf16_lossy(value.get(..end).unwrap_or_default())
}

#[cfg(windows)]
mod win32 {
    use crate::display::PixelFormat;
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct Luid {
        pub low: u32,
        pub high: i32,
    }
    impl Luid {
        pub fn bits(self) -> u64 {
            (u64::from(self.high as u32) << 32) | u64::from(self.low)
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct Rational {
        pub num: u32,
        pub den: u32,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct Point {
        pub x: i32,
        pub y: i32,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct SourceMode {
        pub width: u32,
        pub height: u32,
        pub pixel_format: u32,
        pub position: Point,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct VideoSignal {
        pub pixel_rate: u64,
        pub h_sync: Rational,
        pub v_sync: Rational,
        pub active_w: u32,
        pub active_h: u32,
        pub total_w: u32,
        pub total_h: u32,
        pub standard: u32,
        pub scanline: u32,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct TargetMode {
        pub signal: VideoSignal,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub union ModeUnion {
        pub source: SourceMode,
        pub target: TargetMode,
        pub raw: [u64; 6],
    }
    impl Default for ModeUnion {
        fn default() -> Self {
            Self { raw: [0; 6] }
        }
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct ModeInfo {
        pub info_type: u32,
        pub id: u32,
        pub adapter: Luid,
        pub mode: ModeUnion,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct PathSource {
        pub adapter: Luid,
        pub id: u32,
        pub mode_info_idx: u32,
        pub status_flags: u32,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct PathTarget {
        pub adapter: Luid,
        pub id: u32,
        pub mode_info_idx: u32,
        pub output_technology: u32,
        pub rotation: u32,
        pub scaling: u32,
        pub refresh_rate: Rational,
        pub scanline: u32,
        pub available: i32,
        pub status_flags: u32,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct PathInfo {
        pub source: PathSource,
        pub target: PathTarget,
        pub flags: u32,
    }

    #[derive(Clone)]
    pub struct CcdConfiguration {
        pub paths: Vec<PathInfo>,
        pub modes: Vec<ModeInfo>,
    }

    pub const QDC_ALL_PATHS: u32 = 0x1;

    pub fn query_configuration() -> Result<CcdConfiguration, String> {
        const QDC_ONLY_ACTIVE_PATHS: u32 = 0x2;
        query_paths(QDC_ONLY_ACTIVE_PATHS)
    }

    pub fn query_paths(flags: u32) -> Result<CcdConfiguration, String> {
        const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
        for _ in 0..3 {
            let (mut path_count, mut mode_count) = (0, 0);
            let status =
                unsafe { GetDisplayConfigBufferSizes(flags, &mut path_count, &mut mode_count) };
            if status != 0 {
                return Err(format!("GetDisplayConfigBufferSizes failed ({status})"));
            }
            if path_count == 0 {
                return Ok(CcdConfiguration {
                    paths: Vec::new(),
                    modes: Vec::new(),
                });
            }
            let mut paths = vec![PathInfo::default(); path_count as usize];
            let mut modes = vec![ModeInfo::default(); mode_count as usize];
            let status = unsafe {
                QueryDisplayConfig(
                    flags,
                    &mut path_count,
                    paths.as_mut_ptr(),
                    &mut mode_count,
                    modes.as_mut_ptr(),
                    std::ptr::null_mut(),
                )
            };
            if status == ERROR_INSUFFICIENT_BUFFER {
                continue;
            }
            if status != 0 {
                return Err(format!("QueryDisplayConfig failed ({status})"));
            }
            paths.truncate(path_count as usize);
            modes.truncate(mode_count as usize);
            return Ok(CcdConfiguration { paths, modes });
        }
        Err("display topology changed repeatedly during query".to_owned())
    }

    pub fn ensure_requested_mode_is_current(
        config: &CcdConfiguration,
        plan: crate::display::DisplayModePlan,
    ) -> Result<(), String> {
        if plan.hdr10 || plan.wide_color || plan.vrr || plan.mode.format != PixelFormat::Rgb8 {
            return Err("confirmed Windows apply is limited to an already-active SDR/32-bpp mode; HDR/WCG/VRR mode construction is not wired".to_owned());
        }
        for path in &config.paths {
            if path.flags & 1 == 0 {
                continue;
            }
            let source_idx = path.source.mode_info_idx as usize;
            let target_idx = path.target.mode_info_idx as usize;
            let (Some(source), Some(target)) =
                (config.modes.get(source_idx), config.modes.get(target_idx))
            else {
                continue;
            };
            if source.info_type != 1 || target.info_type != 2 {
                continue;
            }
            let source_mode = unsafe { source.mode.source };
            let target_mode = unsafe { target.mode.target.signal };
            if source_mode.width == plan.mode.width
                && source_mode.height == plan.mode.height
                && source_mode.pixel_format == 4
                && target_mode.v_sync.num == plan.mode.refresh_num
                && target_mode.v_sync.den == plan.mode.refresh_den
            {
                return Ok(());
            }
        }
        Err("requested mode is not the currently active 32-bpp SDR mode; CCD-supported mode selection is not wired, so no apply was attempted".to_owned())
    }

    pub fn set_configuration(config: &CcdConfiguration, validate: bool) -> Result<(), String> {
        const SDC_VALIDATE: u32 = 0x40;
        const SDC_APPLY: u32 = 0x80;
        const SDC_USE_SUPPLIED_DISPLAY_CONFIG: u32 = 0x20;
        let flags =
            (if validate { SDC_VALIDATE } else { SDC_APPLY }) | SDC_USE_SUPPLIED_DISPLAY_CONFIG;
        let status = unsafe {
            SetDisplayConfig(
                config.paths.len() as u32,
                config.paths.as_ptr(),
                config.modes.len() as u32,
                config.modes.as_ptr(),
                flags,
            )
        };
        if status == 0 {
            Ok(())
        } else {
            Err(format!(
                "SetDisplayConfig(flags={flags:#x}) failed ({status})"
            ))
        }
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct DeviceInfoHeader {
        pub info_type: u32,
        pub size: u32,
        pub adapter: Luid,
        pub id: u32,
    }
    #[repr(C)]
    pub struct TargetName {
        pub header: DeviceInfoHeader,
        pub flags: u32,
        pub output_technology: u32,
        pub manufacturer: u16,
        pub product: u16,
        pub connector_instance: u32,
        pub friendly_name: [u16; 64],
        pub device_path: [u16; 128],
    }
    impl TargetName {
        pub fn new(adapter: Luid, id: u32) -> Self {
            Self {
                header: DeviceInfoHeader {
                    info_type: 2,
                    size: std::mem::size_of::<Self>() as u32,
                    adapter,
                    id,
                },
                flags: 0,
                output_technology: 0,
                manufacturer: 0,
                product: 0,
                connector_instance: 0,
                friendly_name: [0; 64],
                device_path: [0; 128],
            }
        }
    }
    #[repr(C)]
    pub struct AdvancedColorInfo {
        pub header: DeviceInfoHeader,
        pub value: u32,
        pub color_encoding: u32,
        pub bits_per_channel: u32,
    }
    impl AdvancedColorInfo {
        pub fn new(adapter: Luid, id: u32) -> Self {
            Self {
                header: DeviceInfoHeader {
                    info_type: 9,
                    size: std::mem::size_of::<Self>() as u32,
                    adapter,
                    id,
                },
                value: 0,
                color_encoding: 0,
                bits_per_channel: 0,
            }
        }
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        pub fn GetDisplayConfigBufferSizes(flags: u32, paths: *mut u32, modes: *mut u32) -> i32;
        pub fn QueryDisplayConfig(
            flags: u32,
            paths: *mut u32,
            path_array: *mut PathInfo,
            modes: *mut u32,
            mode_array: *mut ModeInfo,
            topology_id: *mut u32,
        ) -> i32;
        pub fn DisplayConfigGetDeviceInfo(header: *mut DeviceInfoHeader) -> i32;
        pub fn SetDisplayConfig(
            path_count: u32,
            paths: *const PathInfo,
            mode_count: u32,
            modes: *const ModeInfo,
            flags: u32,
        ) -> i32;
    }
    const _: () = assert!(std::mem::size_of::<PathInfo>() == 0x48);
    const _: () = assert!(std::mem::size_of::<ModeInfo>() == 0x40);
    const _: () = assert!(std::mem::size_of::<TargetName>() == 0x1a4);
    const _: () = assert!(std::mem::size_of::<AdvancedColorInfo>() == 0x20);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_documented_pixel_format_values() {
        assert_eq!(decode_pixel_format(4), PixelFormat::Other(4));
        assert_eq!(decode_pixel_format(1), PixelFormat::Other(1));
        assert_eq!(decode_pixel_format(2), PixelFormat::Other(2));
        assert_eq!(decode_pixel_format(88), PixelFormat::Other(88));
    }

    #[test]
    fn builds_topology_from_os_neutral_snapshots() {
        let topology = topology_from_snapshots(
            &[CcdPathSnapshot {
                source_id: 1,
                target_id: 2,
                source_mode_index: 1,
                target_mode_index: 0,
                active: true,
            }],
            &[
                None,
                Some(CcdSourceMode {
                    width: 2560,
                    height: 1440,
                    pixel_format: 4,
                }),
            ],
            &[
                Some(CcdTargetMode {
                    refresh_num: 144,
                    refresh_den: 1,
                }),
                None,
            ],
            &["Test Panel".to_owned()],
            &[Some(AdvancedColorState {
                supported: true,
                enabled: true,
                wide_color_enforced: false,
                bits_per_channel: 10,
            })],
        );
        assert_eq!(topology.sources[0].name, "Test Panel");
        assert_eq!(topology.sources[0].mode.width, 2560);
        assert_eq!(topology.sources[0].mode.format, PixelFormat::Other(4));
        assert_eq!(topology.sources[0].advanced_color_enabled, Some(true));
    }
}
