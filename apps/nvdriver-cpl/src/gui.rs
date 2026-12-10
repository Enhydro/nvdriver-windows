use crate::backend::{AdapterInfo, GpuControlBackend, Telemetry};
use crate::display::{format_mode, DisplayTopology};
use crate::profiles::ProfileSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NavPage {
    #[default]
    SystemInfo,
    Telemetry,
    Display,
    Profiles,
    VideoAndUnlocks,
}

impl NavPage {
    pub const ALL: [Self; 5] = [
        Self::SystemInfo,
        Self::Telemetry,
        Self::Display,
        Self::Profiles,
        Self::VideoAndUnlocks,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::SystemInfo => "System Info",
            Self::Telemetry => "Live Telemetry",
            Self::Display => "Display / Color / HDR / VRR",
            Self::Profiles => "Manage 3D Settings",
            Self::VideoAndUnlocks => "Video & Unlocked Features",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GuiState {
    pub page: NavPage,
    pub adapters: Vec<AdapterInfo>,
    pub telemetry: Option<Telemetry>,
    pub topology: Option<DisplayTopology>,
    pub profiles: ProfileSet,
    pub unlocks: Vec<String>,
    pub status: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageView {
    pub title: String,
    pub lines: Vec<String>,
}

impl GuiState {
    pub fn refresh<B: GpuControlBackend + ?Sized>(&mut self, backend: &mut B) {
        match backend.enumerate_adapters() {
            Ok(adapters) => {
                self.adapters = adapters;
                if let Some(adapter) = self.adapters.first() {
                    self.telemetry = backend.telemetry(adapter.adapter_id).ok();
                    self.unlocks = backend
                        .unlock_status(adapter.adapter_id)
                        .unwrap_or_default();
                }
                match backend.display_topology() {
                    Ok(topology) => {
                        self.topology = Some(topology);
                        self.status = "Read-only data refreshed".to_owned();
                    }
                    Err(error) => {
                        self.status = format!("Adapter data refreshed; display query: {error}")
                    }
                }
            }
            Err(error) => self.status = error.to_string(),
        }
    }

    pub fn set_global_profile(&mut self, key: &str, value: &str) -> Result<(), String> {
        self.profiles
            .set_global(key, value)
            .map_err(|error| error.to_string())
    }

    pub fn set_app_profile(&mut self, exe: &str, key: &str, value: &str) -> Result<(), String> {
        self.profiles
            .set_application(exe, key, value)
            .map_err(|error| error.to_string())
    }

    pub fn render_page(&self) -> PageView {
        let lines = match self.page {
            NavPage::SystemInfo => self
                .adapters
                .iter()
                .flat_map(|adapter| {
                    let mut lines = vec![format!(
                        "{}  |  adapter {:#x}  |  {}  |  {} MiB VRAM",
                        adapter.name,
                        adapter.adapter_id,
                        adapter.branch,
                        adapter
                            .vram_total_mb
                            .map_or_else(|| "unavailable".to_owned(), |v| v.to_string())
                    )];
                    lines.push(format!(
                        "PCI: {}  |  REBAR raw state: {}  |  TCC raw state: {}  |  power state: {}",
                        adapter.pci_location.map_or_else(
                            || "unavailable".to_owned(),
                            |pci| format!("{:04x}:{:02x}:{:02x}", pci.domain, pci.bus, pci.device),
                        ),
                        optional(adapter.rebar_state),
                        adapter
                            .tcc_mode_state
                            .map_or_else(|| "unavailable".to_owned(), |v| v.to_string()),
                        adapter
                            .power_state
                            .map_or_else(|| "unavailable".to_owned(), |v| v.to_string()),
                    ));
                    lines.push(format!(
                        "NVENC queried session limit: {}",
                        optional(adapter.nvenc_sessions_max),
                    ));
                    lines
                })
                .collect(),
            NavPage::Telemetry => self
                .telemetry
                .map(render_telemetry)
                .unwrap_or_else(|| vec!["Telemetry unavailable".to_owned()]),
            NavPage::Display => self
                .topology
                .as_ref()
                .map(render_display)
                .unwrap_or_else(|| vec!["Windows CCD display query unavailable".to_owned()]),
            NavPage::Profiles => render_profiles(&self.profiles),
            NavPage::VideoAndUnlocks => self.unlocks.clone(),
        };
        PageView {
            title: self.page.title().to_owned(),
            lines,
        }
    }
}

fn render_telemetry(value: Telemetry) -> Vec<String> {
    vec![
        format!("Temperature: {} C", optional(value.temp_c)),
        format!(
            "Power: {} / {} mW",
            optional(value.power_mw),
            optional(value.power_limit_mw)
        ),
        format!("Fan: {}%", optional(value.fan_pct)),
        format!(
            "SM / memory clocks: {} / {} MHz",
            optional(value.sm_clock_mhz),
            optional(value.mem_clock_mhz)
        ),
        format!(
            "GPU / memory / encoder / decoder: {} / {} / {} / {}%",
            optional(value.gpu_util_pct),
            optional(value.mem_util_pct),
            optional(value.enc_util_pct),
            optional(value.dec_util_pct)
        ),
    ]
}

fn render_display(topology: &DisplayTopology) -> Vec<String> {
    if topology.sources.is_empty() {
        return vec!["No active display paths".to_owned()];
    }
    topology
        .sources
        .iter()
        .map(|source| {
            format!(
                "{} → {} [{}] {}{}{}  advanced color: {} ({} bpc), WCG enforced: {}",
                source.source_id,
                source.target_id,
                if source.active { "active" } else { "inactive" },
                format_mode(source.mode),
                if source.hdr_enabled { " HDR" } else { "" },
                if source.vrr_enabled { " VRR" } else { "" },
                match (
                    source.advanced_color_supported,
                    source.advanced_color_enabled
                ) {
                    (Some(supported), Some(enabled)) => format!("{} / {}", supported, enabled),
                    _ => "unavailable".to_owned(),
                },
                optional(source.bits_per_color_channel),
                source
                    .wide_color_enforced
                    .map_or_else(|| "unavailable".to_owned(), |v| v.to_string()),
            )
        })
        .collect()
}

fn render_profiles(profiles: &ProfileSet) -> Vec<String> {
    let mut lines = vec![format!("Global: {} setting(s)", profiles.global.len())];
    lines.extend(
        profiles
            .global
            .iter()
            .map(|(key, value)| format!("{key} = {value}")),
    );
    for (exe, settings) in &profiles.applications {
        lines.push(format!("{exe}: {} setting(s)", settings.len()));
        lines.extend(
            settings
                .iter()
                .map(|(key, value)| format!("  {key} = {value}")),
        );
    }
    if lines.len() == 1 {
        lines.push("No local profile settings".to_owned());
    }
    lines
}

fn optional(value: Option<u32>) -> String {
    value.map_or_else(|| "unavailable".to_owned(), |v| v.to_string())
}

#[cfg(windows)]
pub fn run_native(mut state: GuiState) -> Result<(), String> {
    win32::run(&mut state)
}

#[cfg(not(windows))]
pub fn run_native(_state: GuiState) -> Result<(), String> {
    Err("the native Win32 GUI is available only on Windows".to_owned())
}

#[cfg(windows)]
mod win32 {
    use super::{GuiState, NavPage};
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr;

    type Hwnd = *mut c_void;
    type Hinstance = *mut c_void;
    type Lresult = isize;
    type Wparam = usize;
    type Lparam = isize;
    const WM_DESTROY: u32 = 2;
    const WM_PAINT: u32 = 0x000f;
    const WM_LBUTTONDOWN: u32 = 0x0201;
    const GWLP_USERDATA: i32 = -21;

    #[repr(C)]
    struct WndClassW {
        style: u32,
        wnd_proc: Option<unsafe extern "system" fn(Hwnd, u32, Wparam, Lparam) -> Lresult>,
        cls_extra: i32,
        wnd_extra: i32,
        instance: Hinstance,
        icon: *mut c_void,
        cursor: *mut c_void,
        background: *mut c_void,
        menu_name: *const u16,
        class_name: *const u16,
    }
    #[repr(C)]
    #[derive(Default)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[repr(C)]
    struct Msg {
        hwnd: Hwnd,
        message: u32,
        wparam: Wparam,
        lparam: Lparam,
        time: u32,
        point: Point,
        private: u32,
    }
    #[repr(C)]
    struct PaintStruct {
        dc: *mut c_void,
        erase: i32,
        paint: Rect,
        restore: i32,
        inc_update: i32,
        reserved: [u8; 32],
    }
    #[repr(C)]
    #[derive(Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    pub fn run(state: &mut GuiState) -> Result<(), String> {
        let instance = unsafe { GetModuleHandleW(ptr::null()) };
        let class_name: Vec<u16> = "NvDriverControlPanel\0".encode_utf16().collect();
        let title: Vec<u16> = "nvdriver Control Panel\0".encode_utf16().collect();
        let class = WndClassW {
            style: 0,
            wnd_proc: Some(window_proc),
            cls_extra: 0,
            wnd_extra: 0,
            instance,
            icon: ptr::null_mut(),
            cursor: ptr::null_mut(),
            background: 6usize as *mut c_void,
            menu_name: ptr::null(),
            class_name: class_name.as_ptr(),
        };
        if unsafe { RegisterClassW(&class) } == 0 {
            return Err("RegisterClassW failed".to_owned());
        }
        let boxed = Box::new(state.clone());
        let param = Box::into_raw(boxed).cast::<c_void>();
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                title.as_ptr(),
                0x10cf0000,
                100,
                100,
                940,
                620,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                param,
            )
        };
        if hwnd.is_null() {
            unsafe {
                drop(Box::from_raw(param.cast::<GuiState>()));
            }
            return Err("CreateWindowExW failed".to_owned());
        }
        unsafe {
            ShowWindow(hwnd, 1);
            UpdateWindow(hwnd);
        }
        let mut message = Msg::default();
        while unsafe { GetMessageW(&mut message, ptr::null_mut(), 0, 0) } > 0 {
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        Ok(())
    }

    unsafe extern "system" fn window_proc(
        hwnd: Hwnd,
        message: u32,
        wparam: Wparam,
        lparam: Lparam,
    ) -> Lresult {
        if message == 0x0081 {
            let create = unsafe { &*(lparam as *const CreateStructW) };
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.create_params as isize);
            }
        }
        let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut GuiState };
        match message {
            WM_LBUTTONDOWN if !state_ptr.is_null() => {
                let y = ((lparam >> 16) as u16) as i32;
                let index = ((y - 30).max(0) / 52) as usize;
                if let Some(page) = NavPage::ALL.get(index) {
                    unsafe {
                        (*state_ptr).page = *page;
                        InvalidateRect(hwnd, ptr::null(), 1);
                    }
                }
                0
            }
            WM_PAINT if !state_ptr.is_null() => {
                let mut paint = PaintStruct {
                    dc: ptr::null_mut(),
                    erase: 0,
                    paint: Rect::default(),
                    restore: 0,
                    inc_update: 0,
                    reserved: [0; 32],
                };
                let dc = unsafe { BeginPaint(hwnd, &mut paint) };
                let page = unsafe { (*state_ptr).page };
                for (index, nav) in NavPage::ALL.iter().enumerate() {
                    draw_text(dc, 20, 28 + index as i32 * 52, nav.title());
                }
                draw_text(dc, 245, 28, page.title());
                let view = unsafe { (*state_ptr).render_page() };
                for (index, line) in view.lines.iter().enumerate() {
                    draw_text(dc, 245, 72 + index as i32 * 28, line);
                }
                let status = unsafe { (*state_ptr).status.clone() };
                draw_text(dc, 245, 550, &status);
                unsafe {
                    EndPaint(hwnd, &paint);
                }
                0
            }
            WM_DESTROY => {
                unsafe {
                    PostQuitMessage(0);
                }
                0
            }
            0x0082 => {
                if !state_ptr.is_null() {
                    unsafe {
                        drop(Box::from_raw(state_ptr));
                        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    }
                }
                unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
            }
            _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
        }
    }

    fn draw_text(dc: *mut c_void, x: i32, y: i32, text: &str) {
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            TextOutW(dc, x, y, wide.as_ptr(), wide.len() as i32);
        }
    }

    #[repr(C)]
    struct CreateStructW {
        create_params: *mut c_void,
        instance: Hinstance,
        menu: *mut c_void,
        parent: Hwnd,
        cy: i32,
        cx: i32,
        y: i32,
        x: i32,
        style: i32,
        name: *const u16,
        class: *const u16,
        ex_style: u32,
    }
    impl Default for Msg {
        fn default() -> Self {
            Self {
                hwnd: ptr::null_mut(),
                message: 0,
                wparam: 0,
                lparam: 0,
                time: 0,
                point: Point::default(),
                private: 0,
            }
        }
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterClassW(class: *const WndClassW) -> u16;
        fn CreateWindowExW(
            ex_style: u32,
            class: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: Hwnd,
            menu: *mut c_void,
            instance: Hinstance,
            param: *mut c_void,
        ) -> Hwnd;
        fn DefWindowProcW(hwnd: Hwnd, message: u32, wparam: Wparam, lparam: Lparam) -> Lresult;
        fn ShowWindow(hwnd: Hwnd, command: i32) -> i32;
        fn UpdateWindow(hwnd: Hwnd) -> i32;
        fn GetMessageW(message: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
        fn TranslateMessage(message: *const Msg) -> i32;
        fn DispatchMessageW(message: *const Msg) -> Lresult;
        fn BeginPaint(hwnd: Hwnd, paint: *mut PaintStruct) -> *mut c_void;
        fn EndPaint(hwnd: Hwnd, paint: *const PaintStruct) -> i32;
        fn InvalidateRect(hwnd: Hwnd, rect: *const Rect, erase: i32) -> i32;
        fn PostQuitMessage(exit_code: i32);
        fn GetWindowLongPtrW(hwnd: Hwnd, index: i32) -> isize;
        fn SetWindowLongPtrW(hwnd: Hwnd, index: i32, value: isize) -> isize;
    }
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn TextOutW(dc: *mut c_void, x: i32, y: i32, text: *const u16, length: i32) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> Hinstance;
    }
    const _: usize = size_of::<WndClassW>();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::MockBackend;

    #[test]
    fn every_navigation_page_renders_a_view() {
        let mut state = GuiState::default();
        let mut backend = MockBackend::default();
        state.refresh(&mut backend);
        for page in NavPage::ALL {
            state.page = page;
            let view = state.render_page();
            assert_eq!(view.title, page.title());
            assert!(!view.lines.is_empty());
        }
    }

    #[test]
    fn system_info_view_shows_read_only_escape_queries() {
        let mut state = GuiState::default();
        let mut backend = MockBackend::default();
        state.refresh(&mut backend);
        let view = state.render_page();
        assert!(view
            .lines
            .iter()
            .any(|line| line.contains("PCI: 0000:06:00")));
        assert!(view
            .lines
            .iter()
            .any(|line| line.contains("REBAR raw state: 1")));
        assert!(view
            .lines
            .iter()
            .any(|line| line.contains("TCC raw state: 1")));
        assert!(view
            .lines
            .iter()
            .any(|line| line.contains("NVENC queried session limit: 65535")));
    }

    #[test]
    fn profile_actions_validate_and_update_view_model() {
        let mut state = GuiState::default();
        state.set_global_profile("low_latency", "on").unwrap();
        state
            .set_app_profile("game.exe", "power", "max_performance")
            .unwrap();
        state.page = NavPage::Profiles;
        let view = state.render_page();
        assert!(view
            .lines
            .iter()
            .any(|line| line.contains("low_latency = on")));
        assert!(view.lines.iter().any(|line| line.contains("game.exe")));
        assert!(state.set_global_profile("bad key", "x").is_err());
    }
}
