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
    let flags = (if validate { SDC_VALIDATE } else { SDC_APPLY }) | SDC_USE_SUPPLIED_DISPLAY_CONFIG;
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
