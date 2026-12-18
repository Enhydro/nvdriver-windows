use super::mode::{DisplayModePlan, PixelFormat};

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

pub(super) fn colorimetry_sdr() -> nv_win_core::gpu::display::mpo_model::Colorimetry {
    use nv_win_core::gpu::display::mpo_model::{ColorSpace, Colorimetry, Eotf};
    Colorimetry {
        color_space: ColorSpace::Bt709,
        eotf: Eotf::Sdr,
        sdr_white_level_nits: 203,
        hdr_metadata: None,
    }
}
