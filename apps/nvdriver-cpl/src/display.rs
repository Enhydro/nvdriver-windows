use crate::backend::BackendError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MpoDiagnostic {
    pub requested_planes: usize,
    pub supported: bool,
    pub aggregate_bits_per_second: Option<u64>,
    pub frame_time_us: Option<u32>,
    pub capability_source: &'static str,
    pub error: Option<String>,
}

/// Runs the shared no_std MPO policy model with an explicitly synthetic capability profile.
pub fn validate_mpo_plan(plan: DisplayModePlan, plane_count: usize) -> MpoDiagnostic {
    use nv_win_core::gpu::display::mpo_model::{
        build_mpo_flip_plan, ColorSpace, Colorimetry, DisplayState, DisplayTiming, Eotf, FlipSync,
        HdrMetadata, MpoCaps, MpoFlipRequest, PixelFormat as MpoFormat, Plane, PlaneKind, Rect,
        Rotation, VrrRange,
    };

    let failed = |error: String| MpoDiagnostic {
        requested_planes: plane_count,
        supported: false,
        aggregate_bits_per_second: None,
        frame_time_us: None,
        capability_source: "offline_model_profile",
        error: Some(error),
    };
    if let Err(error) = plan.validate() {
        return failed(error.to_string());
    }
    if !(1..=4).contains(&plane_count) {
        return failed("requested MPO plane count must be between 1 and 4".to_owned());
    }
    let refresh_millihz = match u64::from(plan.mode.refresh_num)
        .checked_mul(1_000)
        .map(|value| value / u64::from(plan.mode.refresh_den.max(1)))
        .and_then(|value| u32::try_from(value).ok())
    {
        Some(value) if value > 0 => value,
        _ => return failed("refresh rate cannot be represented by MPO model".to_owned()),
    };
    let pixel_clock_khz = match u64::from(plan.mode.width)
        .checked_mul(u64::from(plan.mode.height))
        .and_then(|pixels| pixels.checked_mul(u64::from(refresh_millihz)))
        .map(|rate| rate / 1_000_000)
        .and_then(|value| u32::try_from(value).ok())
    {
        Some(value) if value > 0 => value,
        _ => return failed("active-pixel clock estimate overflowed".to_owned()),
    };
    let colorimetry = if plan.hdr10 {
        Colorimetry {
            color_space: ColorSpace::Bt2020,
            eotf: Eotf::Pq,
            sdr_white_level_nits: 203,
            hdr_metadata: Some(HdrMetadata {
                max_mastering_luminance_nits: 1_000,
                min_mastering_luminance_millinits: 1,
                max_content_light_level_nits: 1_000,
                max_frame_average_light_level_nits: 400,
            }),
        }
    } else {
        Colorimetry {
            color_space: ColorSpace::Bt709,
            eotf: Eotf::Sdr,
            sdr_white_level_nits: 203,
            hdr_metadata: None,
        }
    };
    let format = match plan.mode.format {
        PixelFormat::Rgb8 => MpoFormat::Xrgb8888,
        PixelFormat::Rgb10 => MpoFormat::Rgba1010102,
        PixelFormat::ScRgb16Float => MpoFormat::Rgba16Float,
        PixelFormat::Other(_) => {
            return failed("format has no clean-room MPO model mapping".to_owned())
        }
    };
    let timing = DisplayTiming {
        width: plan.mode.width,
        height: plan.mode.height,
        refresh_millihz,
        pixel_clock_khz,
    };
    let primary = Plane {
        kind: PlaneKind::Primary,
        surface_id: 1,
        source: Rect {
            x: 0,
            y: 0,
            width: timing.width,
            height: timing.height,
        },
        destination: Rect {
            x: 0,
            y: 0,
            width: timing.width,
            height: timing.height,
        },
        format,
        rotation: Rotation::Identity,
        z_order: 0,
        colorimetry,
        enabled: true,
    };
    let mut planes = Vec::with_capacity(plane_count);
    planes.push(primary);
    let mut i = 1usize;
    while i < plane_count {
        let cursor = i + 1 == plane_count;
        let width = if cursor {
            timing.width.min(64)
        } else {
            (timing.width / 2).max(1)
        };
        let height = if cursor {
            timing.height.min(64)
        } else {
            (timing.height / 2).max(1)
        };
        planes.push(Plane {
            kind: if cursor {
                PlaneKind::Cursor
            } else {
                PlaneKind::Overlay
            },
            surface_id: i as u64 + 1,
            source: Rect {
                x: 0,
                y: 0,
                width,
                height,
            },
            destination: Rect {
                x: 0,
                y: 0,
                width,
                height,
            },
            format: if cursor { MpoFormat::Argb8888 } else { format },
            rotation: Rotation::Identity,
            z_order: i as u8,
            colorimetry: if cursor {
                colorimetry_sdr()
            } else {
                colorimetry
            },
            enabled: true,
        });
        i += 1;
    }
    let caps = MpoCaps {
        max_planes: 4,
        max_upscale_num: 4,
        max_upscale_den: 1,
        max_downscale_num: 4,
        max_downscale_den: 1,
        max_pixel_clock_khz: 1_000_000,
        max_scanout_bits_per_second: 1_000_000_000_000,
        max_dirty_rects: 4,
        vrr: Some(VrrRange {
            min_refresh_millihz: 40_000,
            max_refresh_millihz: 144_000,
        }),
        allow_ordered_overlap: true,
        supported_formats: 0x3f,
        supported_rotations: 0x0f,
        hdr_supported: true,
        max_sdr_white_level_nits: 500,
    };
    if plan.vrr && !(40_000..=144_000).contains(&refresh_millihz) {
        return failed("refresh rate lies outside the offline VRR profile".to_owned());
    }
    let current = DisplayState {
        timing,
        colorimetry,
        vrr_enabled: plan.vrr,
    };
    let frame_time = if plan.vrr {
        Some(1_000_000_000u32 / refresh_millihz)
    } else {
        None
    };
    match build_mpo_flip_plan(MpoFlipRequest {
        planes: &planes,
        timing,
        caps,
        dirty_rects: &[],
        sync: FlipSync::VSync,
        current,
        next: current,
        requested_frame_time_us: frame_time,
    }) {
        Ok(result) => MpoDiagnostic {
            requested_planes: plane_count,
            supported: true,
            aggregate_bits_per_second: Some(result.support.aggregate_bits_per_second),
            frame_time_us: result.frame_time_us,
            capability_source: "offline_model_profile",
            error: None,
        },
        Err(error) => failed(format!("MPO model rejected request: {error:?}")),
    }
}

fn colorimetry_sdr() -> nv_win_core::gpu::display::mpo_model::Colorimetry {
    use nv_win_core::gpu::display::mpo_model::{ColorSpace, Colorimetry, Eotf};
    Colorimetry {
        color_space: ColorSpace::Bt709,
        eotf: Eotf::Sdr,
        sdr_white_level_nits: 203,
        hdr_metadata: None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayAudioSummary {
    pub source: &'static str,
    pub cea_revision: Option<u8>,
    pub vic: Option<u8>,
    pub sad_count: usize,
    pub avi_infoframe: Option<Vec<u8>>,
    pub audio_infoframe: Option<Vec<u8>>,
    pub eld: nv_win_core::gpu::display::hdmi_audio_model::EldSummary,
}

pub fn format_audio_summary(summary: &DisplayAudioSummary) -> String {
    format!(
        "Audio diagnostics source: {}\nCEA revision: {}  VIC: {}  SAD count: {}\nAVI InfoFrame bytes: {}\nAudio InfoFrame bytes: {}\nELD: version {} length {} SADs {} speaker bitmap {:#08x}\n",
        summary.source,
        summary.cea_revision.map_or_else(|| "unavailable".to_owned(), |v| v.to_string()),
        summary.vic.map_or_else(|| "unavailable".to_owned(), |v| v.to_string()),
        summary.sad_count,
        summary.avi_infoframe.as_ref().map_or_else(|| "unavailable".to_owned(), |bytes| format!("{} bytes", bytes.len())),
        summary.audio_infoframe.as_ref().map_or_else(|| "unavailable".to_owned(), |bytes| format!("{} bytes", bytes.len())),
        summary.eld.version,
        summary.eld.len,
        summary.eld.sad_count,
        summary.eld.speaker_bitmap24,
    )
}

/// Summarizes a supplied readback EDID, or a clearly labeled deterministic mock fixture.
pub fn display_audio_summary(edid: Option<&[u8]>) -> Result<DisplayAudioSummary, String> {
    use nv_win_core::gpu::display::{edid as edid_model, hdmi_audio_model as audio};
    let fixture_sad = audio::ShortAudioDesc {
        format_code: 1,
        max_channels: 2,
        freq_bitmap: 0x07,
        detail: 0x07,
    };
    let mut sads = [fixture_sad; audio::ELD_MAX_SADS];
    let (source, cea_revision, vic, sad_count) = match edid {
        None => ("mock_fixture", Some(3), Some(16), 1usize),
        Some(bytes) => {
            let base = edid_model::parse_base_block(bytes)
                .map_err(|error| format!("invalid EDID base block: {error:?}"))?;
            if bytes.len() < edid_model::EDID_BLOCK_LEN * (1 + usize::from(base.extension_count)) {
                return Err("EDID buffer is shorter than its declared extensions".to_owned());
            }
            let mut revision = None;
            let mut vic = None;
            let mut sad_count = 0usize;
            let mut block_index = 0usize;
            while block_index < usize::from(base.extension_count) {
                let start = (block_index + 1)
                    .checked_mul(edid_model::EDID_BLOCK_LEN)
                    .ok_or_else(|| "EDID extension offset overflow".to_owned())?;
                let end = start
                    .checked_add(edid_model::EDID_BLOCK_LEN)
                    .ok_or_else(|| "EDID extension end overflow".to_owned())?;
                let block = bytes
                    .get(start..end)
                    .ok_or_else(|| "truncated EDID extension".to_owned())?;
                if block.first().copied() == Some(edid_model::CTA_TAG) {
                    let parsed = edid_model::parse_cta_block(block)
                        .map_err(|error| format!("invalid CTA extension: {error:?}"))?;
                    revision = Some(parsed.revision);
                    vic = parsed.vics.first().copied().filter(|value| *value != 0);
                    let data_end = usize::from(block.get(2).copied().unwrap_or(0));
                    let mut offset = 4usize;
                    while offset < data_end {
                        let header = block
                            .get(offset)
                            .copied()
                            .ok_or_else(|| "truncated CTA data block".to_owned())?;
                        let tag = header >> 5;
                        let len = usize::from(header & 0x1f);
                        let payload_start = offset
                            .checked_add(1)
                            .ok_or_else(|| "CTA offset overflow".to_owned())?;
                        let payload_end = payload_start
                            .checked_add(len)
                            .ok_or_else(|| "CTA payload overflow".to_owned())?;
                        let payload = block
                            .get(payload_start..payload_end)
                            .ok_or_else(|| "CTA payload exceeds block".to_owned())?;
                        if tag == 1 {
                            let output = sads
                                .get_mut(sad_count..)
                                .ok_or_else(|| "SAD cursor exceeds model capacity".to_owned())?;
                            let used = audio::parse_sads(payload, output);
                            sad_count = sad_count
                                .checked_add(used)
                                .ok_or_else(|| "SAD count overflow".to_owned())?;
                            if sad_count > audio::ELD_MAX_SADS {
                                return Err(
                                    "CTA audio descriptors exceed model capacity".to_owned()
                                );
                            }
                        }
                        offset = payload_end;
                    }
                }
                block_index += 1;
            }
            ("supplied_edid", revision, vic, sad_count)
        }
    };
    let selected_sads = sads
        .get(..sad_count)
        .ok_or_else(|| "SAD list is outside model capacity".to_owned())?;
    let mut eld_buffer = audio::EldBuffer {
        bytes: [0; audio::ELD_BUFFER_SIZE],
        len: 0,
    };
    audio::encode_eld(
        &audio::EldInputs {
            cea_edid_ver: cea_revision.unwrap_or(0),
            connector: audio::EldConnector::Hdmi,
            support_hdcp: false,
            support_ai: false,
            speaker_bitmap24: 0,
            sad_count,
        },
        selected_sads,
        &[],
        &mut eld_buffer,
    )
    .map_err(|error| format!("ELD model rejected input: {error:?}"))?;
    let eld = audio::decode_eld_summary(
        eld_buffer
            .bytes
            .get(..eld_buffer.len)
            .ok_or_else(|| "ELD length exceeds buffer".to_owned())?,
    )
    .map_err(|error| format!("ELD summary rejected output: {error:?}"))?;
    let avi_infoframe = vic
        .and_then(|vic| {
            audio::encode_avi(&audio::AviParams {
                vic,
                ycbcr420: false,
                colorspace: audio::AviColorspace::Rgb,
                aspect_16_9: true,
                full_range: false,
                colorimetry_709: true,
                pixel_repeat: 0,
            })
            .ok()
        })
        .map(|packet| packet.bytes.iter().take(packet.len).copied().collect());
    let audio_infoframe = selected_sads.first().and_then(|sad| {
        let coding = match sad.format_code {
            1 => audio::AudioCoding::Pcm,
            2 => audio::AudioCoding::Ac3,
            3 => audio::AudioCoding::Mpeg1,
            4 => audio::AudioCoding::Mp3,
            5 => audio::AudioCoding::Mpeg2,
            6 => audio::AudioCoding::Aac,
            7 => audio::AudioCoding::Dts,
            _ => return None,
        };
        let sample_freq_code = [
            (0x04, 3),
            (0x02, 2),
            (0x01, 1),
            (0x10, 5),
            (0x08, 4),
            (0x20, 6),
            (0x40, 7),
        ]
        .iter()
        .find_map(|(mask, code)| (sad.freq_bitmap & mask != 0).then_some(*code))?;
        let sample_size_code = if sad.is_lpcm() {
            if sad.detail & 0x04 != 0 {
                3
            } else if sad.detail & 0x02 != 0 {
                2
            } else if sad.detail & 0x01 != 0 {
                1
            } else {
                0
            }
        } else {
            0
        };
        audio::encode_audio(&audio::AudioParams {
            channels: sad.max_channels,
            coding,
            sample_freq_code,
            sample_size_code,
            channel_allocation: 0,
        })
        .ok()
        .map(|packet| packet.bytes.iter().take(packet.len).copied().collect())
    });
    Ok(DisplayAudioSummary {
        source,
        cea_revision,
        vic,
        sad_count,
        avi_infoframe,
        audio_infoframe,
        eld,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    Rgb8,
    Rgb10,
    ScRgb16Float,
    Other(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayMode {
    pub width: u32,
    pub height: u32,
    pub refresh_num: u32,
    pub refresh_den: u32,
    pub format: PixelFormat,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplaySource {
    pub source_id: u32,
    pub target_id: u32,
    pub name: String,
    pub active: bool,
    pub mode: DisplayMode,
    pub hdr_enabled: bool,
    pub vrr_enabled: bool,
    pub advanced_color_supported: Option<bool>,
    pub advanced_color_enabled: Option<bool>,
    pub wide_color_enforced: Option<bool>,
    pub bits_per_color_channel: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DisplayTopology {
    pub sources: Vec<DisplaySource>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayModePlan {
    pub mode: DisplayMode,
    pub hdr10: bool,
    pub wide_color: bool,
    pub vrr: bool,
}

pub trait CcdApplier {
    fn capture_current(&mut self) -> Result<(), String>;
    fn validate_plan(&mut self, plan: DisplayModePlan) -> Result<(), String>;
    fn apply_plan(&mut self, plan: DisplayModePlan) -> Result<(), String>;
    fn rollback(&mut self) -> Result<(), String>;
    fn discard_snapshot(&mut self);
}

pub struct DisplayApplyGuard<'a, A: CcdApplier + ?Sized> {
    applier: &'a mut A,
    active: bool,
}

impl<'a, A: CcdApplier + ?Sized> DisplayApplyGuard<'a, A> {
    pub fn validate_only(applier: &mut A, plan: DisplayModePlan) -> Result<(), String> {
        plan.validate().map_err(|error| error.to_string())?;
        applier.capture_current()?;
        let validation = applier.validate_plan(plan);
        applier.discard_snapshot();
        validation?;
        Ok(())
    }

    pub fn begin(applier: &'a mut A, plan: DisplayModePlan) -> Result<Self, String> {
        plan.validate().map_err(|error| error.to_string())?;
        applier.capture_current()?;
        if let Err(error) = applier.validate_plan(plan) {
            applier.discard_snapshot();
            return Err(error);
        }
        if let Err(error) = applier.apply_plan(plan) {
            let restore = applier.rollback();
            return Err(restore.err().map_or(error.clone(), |restore| {
                format!("{error}; rollback failed: {restore}")
            }));
        }
        Ok(Self {
            applier,
            active: true,
        })
    }

    pub fn rollback(mut self) -> Result<(), String> {
        self.active = false;
        self.applier.rollback()
    }

    pub fn commit(mut self) {
        self.active = false;
    }
}

impl<A: CcdApplier + ?Sized> Drop for DisplayApplyGuard<'_, A> {
    fn drop(&mut self) {
        if self.active {
            let _ = self.applier.rollback();
        }
    }
}

#[derive(Clone, Debug)]
pub struct MockCcdApplier {
    pub topology: DisplayTopology,
    previous: Option<DisplayTopology>,
    pub applied_count: usize,
    pub fail_after_apply: bool,
}

impl Default for MockCcdApplier {
    fn default() -> Self {
        Self {
            topology: sample_topology(),
            previous: None,
            applied_count: 0,
            fail_after_apply: false,
        }
    }
}

impl CcdApplier for MockCcdApplier {
    fn capture_current(&mut self) -> Result<(), String> {
        self.previous = Some(self.topology.clone());
        Ok(())
    }
    fn validate_plan(&mut self, plan: DisplayModePlan) -> Result<(), String> {
        plan.validate().map_err(|error| error.to_string())?;
        self.topology.validate().map_err(|error| error.to_string())
    }
    fn apply_plan(&mut self, plan: DisplayModePlan) -> Result<(), String> {
        let source = self
            .topology
            .sources
            .iter_mut()
            .find(|source| source.active)
            .ok_or("no active display path")?;
        source.mode = plan.mode;
        source.hdr_enabled = plan.hdr10;
        source.vrr_enabled = plan.vrr;
        self.applied_count += 1;
        if self.fail_after_apply {
            return Err("mock partial apply failure".to_owned());
        }
        Ok(())
    }
    fn rollback(&mut self) -> Result<(), String> {
        if let Some(previous) = self.previous.take() {
            self.topology = previous;
        }
        Ok(())
    }
    fn discard_snapshot(&mut self) {
        self.previous = None;
    }
}

impl DisplayModePlan {
    pub fn validate(self) -> Result<(), DisplayValidationError> {
        validate_mode(self.mode)?;
        if self.hdr10 && self.mode.format != PixelFormat::Rgb10 {
            return Err(DisplayValidationError(
                "HDR10 plans require an RGB10 mode".to_owned(),
            ));
        }
        Ok(())
    }
}

pub fn parse_mode_plan(
    spec: &str,
    color: Option<&str>,
    vrr: Option<&str>,
) -> Result<DisplayModePlan, DisplayValidationError> {
    let (resolution, hz) = spec
        .split_once('@')
        .ok_or_else(|| DisplayValidationError("expected WIDTHxHEIGHT@HZ".to_owned()))?;
    let (width, height) = resolution
        .split_once('x')
        .ok_or_else(|| DisplayValidationError("expected WIDTHxHEIGHT@HZ".to_owned()))?;
    let width = width
        .parse::<u32>()
        .map_err(|_| DisplayValidationError("invalid mode width".to_owned()))?;
    let height = height
        .parse::<u32>()
        .map_err(|_| DisplayValidationError("invalid mode height".to_owned()))?;
    let refresh = hz
        .parse::<u32>()
        .map_err(|_| DisplayValidationError("refresh must be an integer Hz value".to_owned()))?;
    let (format, hdr10, wide_color) = match color.unwrap_or("sdr") {
        "sdr" => (PixelFormat::Rgb8, false, false),
        "hdr10" => (PixelFormat::Rgb10, true, true),
        "wcg" => (PixelFormat::ScRgb16Float, false, true),
        _ => {
            return Err(DisplayValidationError(
                "color must be sdr, hdr10, or wcg".to_owned(),
            ))
        }
    };
    let vrr = match vrr.unwrap_or("off") {
        "on" | "vrr=on" => true,
        "off" | "vrr=off" => false,
        _ => {
            return Err(DisplayValidationError(
                "VRR option must be vrr=on or vrr=off".to_owned(),
            ))
        }
    };
    let plan = DisplayModePlan {
        mode: DisplayMode {
            width,
            height,
            refresh_num: refresh,
            refresh_den: 1,
            format,
        },
        hdr10,
        wide_color,
        vrr,
    };
    plan.validate()?;
    Ok(plan)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayValidationError(pub String);

impl std::fmt::Display for DisplayValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DisplayValidationError {}

impl DisplayTopology {
    pub fn validate(&self) -> Result<(), DisplayValidationError> {
        let mut paths = std::collections::BTreeSet::new();
        let mut active_targets = std::collections::BTreeSet::new();
        for source in &self.sources {
            if !paths.insert((source.source_id, source.target_id)) {
                return Err(DisplayValidationError(format!(
                    "duplicate source/target path {} -> {}",
                    source.source_id, source.target_id
                )));
            }
            if source.active && !active_targets.insert(source.target_id) {
                return Err(DisplayValidationError(format!(
                    "active target {} is bound more than once",
                    source.target_id
                )));
            }
            validate_mode(source.mode)?;
            if source.hdr_enabled
                && !matches!(
                    source.mode.format,
                    PixelFormat::Rgb10 | PixelFormat::ScRgb16Float
                )
            {
                return Err(DisplayValidationError(format!(
                    "source {} enables HDR without a 10-bit or scRGB mode",
                    source.source_id
                )));
            }
            if source.vrr_enabled && source.mode.refresh_num == 0 {
                return Err(DisplayValidationError(format!(
                    "source {} enables VRR without a refresh rate",
                    source.source_id
                )));
            }
        }
        Ok(())
    }
}

pub fn validate_mode(mode: DisplayMode) -> Result<(), DisplayValidationError> {
    if !(320..=16_384).contains(&mode.width) || !(200..=16_384).contains(&mode.height) {
        return Err(DisplayValidationError(
            "mode dimensions are outside safe bounds".to_owned(),
        ));
    }
    if mode.refresh_num == 0 || mode.refresh_den == 0 {
        return Err(DisplayValidationError(
            "refresh rate numerator and denominator must be nonzero".to_owned(),
        ));
    }
    let refresh_millihz = u64::from(mode.refresh_num)
        .checked_mul(1000)
        .ok_or_else(|| DisplayValidationError("refresh rate overflow".to_owned()))?
        / u64::from(mode.refresh_den);
    if !(10_000..=1_000_000).contains(&refresh_millihz) {
        return Err(DisplayValidationError(
            "refresh rate is outside 10–1000 Hz".to_owned(),
        ));
    }
    Ok(())
}

pub fn sample_topology() -> DisplayTopology {
    DisplayTopology {
        sources: vec![DisplaySource {
            source_id: 0,
            target_id: 256,
            name: "Mock DisplayPort monitor".to_owned(),
            active: true,
            mode: DisplayMode {
                width: 1920,
                height: 1080,
                refresh_num: 60,
                refresh_den: 1,
                format: PixelFormat::Rgb8,
            },
            hdr_enabled: false,
            vrr_enabled: false,
            advanced_color_supported: None,
            advanced_color_enabled: None,
            wide_color_enforced: None,
            bits_per_color_channel: None,
        }],
    }
}

pub fn format_mode(mode: DisplayMode) -> String {
    let hz_milli = u64::from(mode.refresh_num) * 1000 / u64::from(mode.refresh_den.max(1));
    format!(
        "{}x{} @ {}.{:03} Hz {:?}",
        mode.width,
        mode.height,
        hz_milli / 1000,
        hz_milli % 1000,
        mode.format
    )
}

pub fn unavailable_ccd_error(status: &'static str) -> BackendError {
    BackendError(status.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edid_with_cta_audio() -> [u8; 256] {
        let mut edid = [0u8; 256];
        let header = [0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00];
        if let Some(slot) = edid.get_mut(..8) {
            slot.copy_from_slice(&header);
        }
        if let Some(slot) = edid.get_mut(18) {
            *slot = 1;
        }
        if let Some(slot) = edid.get_mut(19) {
            *slot = 4;
        }
        if let Some(slot) = edid.get_mut(126) {
            *slot = 1;
        }
        let base_sum = edid
            .get(..127)
            .map(|bytes| bytes.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
        if let (Some(sum), Some(checksum)) = (base_sum, edid.get_mut(127)) {
            *checksum = 0u8.wrapping_sub(sum);
        }
        if let Some(block) = edid.get_mut(128..256) {
            if let Some(byte) = block.get_mut(0) {
                *byte = 0x02;
            }
            if let Some(byte) = block.get_mut(1) {
                *byte = 0x03;
            }
            if let Some(byte) = block.get_mut(2) {
                *byte = 10;
            }
            if let Some(byte) = block.get_mut(4) {
                *byte = 0x23;
            }
            if let Some(byte) = block.get_mut(5) {
                *byte = 0x09;
            }
            if let Some(byte) = block.get_mut(6) {
                *byte = 0x07;
            }
            if let Some(byte) = block.get_mut(7) {
                *byte = 0x07;
            }
            if let Some(byte) = block.get_mut(8) {
                *byte = 0x41;
            }
            if let Some(byte) = block.get_mut(9) {
                *byte = 16;
            }
            let sum = block
                .get(..127)
                .map(|bytes| bytes.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
            if let (Some(sum), Some(checksum)) = (sum, block.get_mut(127)) {
                *checksum = 0u8.wrapping_sub(sum);
            }
        }
        edid
    }

    #[test]
    fn validates_sample_mode_and_topology() {
        let topology = sample_topology();
        topology.validate().unwrap();
        assert_eq!(
            format_mode(topology.sources[0].mode),
            "1920x1080 @ 60.000 Hz Rgb8"
        );
    }

    #[test]
    fn rejects_invalid_refresh_and_hdr_format() {
        let mut topology = sample_topology();
        topology.sources[0].mode.refresh_den = 0;
        assert!(topology.validate().is_err());
        topology.sources[0].mode.refresh_den = 1;
        topology.sources[0].hdr_enabled = true;
        assert!(topology.validate().is_err());
        topology.sources[0].mode.format = PixelFormat::ScRgb16Float;
        topology.validate().unwrap();
    }

    #[test]
    fn rejects_duplicate_active_targets() {
        let mut topology = sample_topology();
        let mut second = topology.sources[0].clone();
        second.source_id = 1;
        topology.sources.push(second);
        assert!(topology.validate().is_err());
    }

    #[test]
    fn permits_clone_paths_that_share_a_source() {
        let mut topology = sample_topology();
        let mut second = topology.sources[0].clone();
        second.target_id = 257;
        topology.sources.push(second);
        assert!(topology.validate().is_ok());
    }

    #[test]
    fn validates_mode_plans_without_applying_them() {
        let plan = parse_mode_plan("3840x2160@120", Some("hdr10"), Some("vrr=on")).unwrap();
        assert!(plan.hdr10 && plan.vrr);
        assert!(parse_mode_plan("1920x1080@60", Some("sdr"), Some("vrr=off")).is_ok());
        assert!(parse_mode_plan("1920x1080@60", Some("hdr10"), Some("vrr=maybe")).is_err());
        assert!(parse_mode_plan("10x10@60", None, None).is_err());
    }

    #[test]
    fn mpo_check_uses_shared_model_and_marks_its_caps_as_offline_policy() {
        let plan = parse_mode_plan("1920x1080@60", None, Some("vrr=on")).unwrap();
        let result = validate_mpo_plan(plan, 3);
        assert!(result.supported);
        assert_eq!(result.requested_planes, 3);
        assert_eq!(result.capability_source, "offline_model_profile");
        assert!(result.aggregate_bits_per_second.is_some());
        assert!(result.frame_time_us.is_some());
        assert!(!validate_mpo_plan(plan, 5).supported);

        let hdr = parse_mode_plan("3840x2160@120", Some("hdr10"), None).unwrap();
        assert!(validate_mpo_plan(hdr, 1).supported);
        let out_of_range_vrr = parse_mode_plan("1920x1080@165", None, Some("vrr=on")).unwrap();
        assert!(!validate_mpo_plan(out_of_range_vrr, 1).supported);
    }

    #[test]
    fn audio_diagnostics_encode_fixture_and_parse_supplied_edid() {
        let fixture = display_audio_summary(None).unwrap();
        assert_eq!(fixture.source, "mock_fixture");
        assert_eq!(fixture.sad_count, 1);
        assert!(fixture.avi_infoframe.is_some());
        assert!(fixture.audio_infoframe.is_some());
        assert_eq!(fixture.eld.sad_count, 1);

        let edid = edid_with_cta_audio();
        let parsed = display_audio_summary(Some(&edid)).unwrap();
        assert_eq!(parsed.source, "supplied_edid");
        assert_eq!(parsed.vic, Some(16));
        assert_eq!(parsed.sad_count, 1);
        assert!(parsed.audio_infoframe.is_some());

        let mut invalid = edid;
        if let Some(byte) = invalid.get_mut(127) {
            *byte ^= 1;
        }
        assert!(display_audio_summary(Some(&invalid)).is_err());
    }

    #[test]
    fn apply_guard_defaults_to_validation_and_rolls_back_uncommitted_changes() {
        let plan = parse_mode_plan("2560x1440@144", None, None).unwrap();
        let mut applier = MockCcdApplier::default();
        let original = applier.topology.clone();
        DisplayApplyGuard::validate_only(&mut applier, plan).unwrap();
        assert_eq!(applier.topology, original);
        assert_eq!(applier.applied_count, 0);
        {
            let guard = DisplayApplyGuard::begin(&mut applier, plan).unwrap();
            assert_eq!(guard.applier.topology.sources[0].mode.width, 2560);
        }
        assert_eq!(applier.topology, original);
    }

    #[test]
    fn apply_guard_can_commit_and_restores_after_partial_failure() {
        let plan = parse_mode_plan("1280x720@60", None, None).unwrap();
        let mut applier = MockCcdApplier::default();
        DisplayApplyGuard::begin(&mut applier, plan)
            .unwrap()
            .commit();
        assert_eq!(applier.topology.sources[0].mode.width, 1280);
        let before_failure = applier.topology.clone();
        applier.fail_after_apply = true;
        assert!(DisplayApplyGuard::begin(
            &mut applier,
            parse_mode_plan("1600x900@60", None, None).unwrap()
        )
        .is_err());
        assert_eq!(applier.topology, before_failure);
    }
}
