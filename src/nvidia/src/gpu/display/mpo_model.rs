//! Heap-free logical validation and planning for WDDM MPO3 and display color features.
//!
//! This is a policy model only. It does not encode WDK structures, enum values, or statuses;
//! the KMD must translate the typed result using its measured WDK ABI. See `docs/MPO_MODEL.md`.

use crate::gpu::video_processor_model::EvoScaleBounds;

/// Maximum planes represented by the fixed-size model. Hardware support is supplied by caps.
pub const MAX_MPO_PLANES: usize = 4;
/// Fixed dirty-rectangle capacity per flip plan.
pub const MAX_DIRTY_RECTS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    Xrgb8888,
    Argb8888,
    Rgba1010102,
    Rgba16Float,
    Nv12,
    P010,
}

impl PixelFormat {
    const fn bits_per_pixel(self) -> u32 {
        match self {
            Self::Xrgb8888 | Self::Argb8888 => 32,
            Self::Rgba1010102 => 32,
            Self::Rgba16Float => 64,
            Self::Nv12 => 12,
            Self::P010 => 24,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rotation {
    Identity,
    Rotate90,
    Rotate180,
    Rotate270,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorSpace {
    Bt709,
    Bt2020,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eotf {
    Sdr,
    Pq,
    Hlg,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaneKind {
    Primary,
    Overlay,
    Cursor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HdrMetadata {
    pub max_mastering_luminance_nits: u32,
    pub min_mastering_luminance_millinits: u32,
    pub max_content_light_level_nits: u16,
    pub max_frame_average_light_level_nits: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colorimetry {
    pub color_space: ColorSpace,
    pub eotf: Eotf,
    pub sdr_white_level_nits: u16,
    pub hdr_metadata: Option<HdrMetadata>,
}

/// Values requested for the target-adjusted colorimetry path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetAdjustedColorimetry {
    pub colorimetry: Colorimetry,
    pub bits_per_component: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plane {
    pub kind: PlaneKind,
    pub surface_id: u64,
    pub source: Rect,
    pub destination: Rect,
    pub format: PixelFormat,
    pub rotation: Rotation,
    pub z_order: u8,
    pub colorimetry: Colorimetry,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VrrRange {
    pub min_refresh_millihz: u32,
    pub max_refresh_millihz: u32,
}

impl VrrRange {
    pub const fn validate(self) -> Result<Self, MpoError> {
        if self.min_refresh_millihz == 0
            || self.max_refresh_millihz < self.min_refresh_millihz
            || self.max_refresh_millihz > 540_000
        {
            return Err(MpoError::InvalidVrrRange);
        }
        Ok(self)
    }

    /// Clamp a frame duration in microseconds to this range's legal interval.
    pub fn clamp_frame_time_us(self, frame_time_us: u32) -> Result<u32, MpoError> {
        self.validate()?;
        if frame_time_us == 0 {
            return Err(MpoError::InvalidFrameTime);
        }
        let shortest = div_ceil(1_000_000_000, self.max_refresh_millihz)?;
        let longest = div_ceil(1_000_000_000, self.min_refresh_millihz)?;
        Ok(frame_time_us.clamp(shortest, longest))
    }

    /// Validate an explicit flip `Duration` against this VRR range.
    ///
    /// This is the range-applying form: call it only when the flip
    /// targets a VRR-enabled path with a sink-derived range. Use
    /// [`validate_flip_duration_100ns`] with `None` for a general
    /// (fixed-refresh) flip, where no VRR range applies.
    pub fn validate_flip_duration_100ns(self, duration_100ns: u64) -> Result<u32, MpoError> {
        validate_flip_duration_100ns(duration_100ns, Some(self))
    }
}

/// 100-ns units per microsecond (the `Duration` unit below).
pub const FLIP_DURATION_100NS_PER_US: u64 = 10;
/// 100-ns units per second.
const FLIP_DURATION_100NS_PER_SEC: u64 = 10_000_000_000;

/// A flip `Duration` after the general-flip classification of
/// [`classify_flip_duration_100ns`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlipDuration {
    /// `Duration == 0`: the default mode rate (Learn:
    /// `DXGKARG_SETVIDPNSOURCEADDRESSWITHMULTIPLANEOVERLAY3.Duration`).
    DefaultRate,
    /// Explicit duration, validated and converted to microseconds
    /// (ceiling division, so the result never understates the request).
    ExplicitUs(u32),
}

fn flip_duration_us_checked(duration_100ns: u64) -> Result<u32, MpoError> {
    if duration_100ns == 0 {
        return Err(MpoError::InvalidFrameTime);
    }
    let frame_time_us = duration_100ns
        .checked_add(FLIP_DURATION_100NS_PER_US - 1)
        .ok_or(MpoError::DurationOverflow)?
        / FLIP_DURATION_100NS_PER_US;
    u32::try_from(frame_time_us).map_err(|_| MpoError::DurationOverflow)
}

/// Validate an explicit flip `Duration` and convert it to microseconds.
///
/// `Duration` is the general flip-timing member of
/// `DXGKARG_SETVIDPNSOURCEADDRESSWITHMULTIPLANEOVERLAY3` (Microsoft
/// Learn, `d3dkmddi.h`): the time in 100-ns units between this flip
/// and the next vblank. It is *not* VRR-only — the OS supplies it for
/// ordinary fixed-refresh flips too — so this validator does not
/// blanket-reject nonzero values: it rejects `0` (the "default mode
/// rate" sentinel; use [`classify_flip_duration_100ns`] to map `0`
/// instead), duration values whose microsecond conversion overflows
/// `u32`, and — only when `vrr_range` is `Some`, i.e. the caller has
/// determined this flip targets a VRR-enabled path with a sink-derived
/// range — values outside that range. `None` means no VRR range
/// applies and any nonzero, non-overflowing duration is accepted.
/// Check order is zero, overflow, range validity, range bounds.
/// Panic-free for every `u64` input.
///
/// The KMD widens the wire `UINT Duration` to `u64` before calling; a
/// wire value can therefore never trip the overflow arm, which exists
/// for the model's own callers and property tests.
pub fn validate_flip_duration_100ns(
    duration_100ns: u64,
    vrr_range: Option<VrrRange>,
) -> Result<u32, MpoError> {
    let frame_time_us = flip_duration_us_checked(duration_100ns)?;
    if let Some(range) = vrr_range {
        range.validate()?;
        // Exact range check in 100-ns units. `validate` bounds the
        // millihz fields (min >= 1, max <= 540_000), so neither
        // division can hit zero and the additions cannot overflow.
        let shortest_100ns = FLIP_DURATION_100NS_PER_SEC / u64::from(range.max_refresh_millihz);
        let longest_100ns = FLIP_DURATION_100NS_PER_SEC
            .checked_add(u64::from(range.min_refresh_millihz) - 1)
            .ok_or(MpoError::DurationOverflow)?
            / u64::from(range.min_refresh_millihz);
        if duration_100ns < shortest_100ns || duration_100ns > longest_100ns {
            return Err(MpoError::FlipDurationOutOfRange);
        }
    }
    Ok(frame_time_us)
}

/// Classify a flip `Duration`: `0` maps to [`FlipDuration::DefaultRate`]
/// per Learn; any nonzero value is validated by
/// [`validate_flip_duration_100ns`] (with the same `vrr_range` rule:
/// apply the VRR range only for a VRR-enabled target path).
pub fn classify_flip_duration_100ns(
    duration_100ns: u64,
    vrr_range: Option<VrrRange>,
) -> Result<FlipDuration, MpoError> {
    if duration_100ns == 0 {
        Ok(FlipDuration::DefaultRate)
    } else {
        Ok(FlipDuration::ExplicitUs(validate_flip_duration_100ns(
            duration_100ns,
            vrr_range,
        )?))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayTiming {
    pub width: u32,
    pub height: u32,
    pub refresh_millihz: u32,
    pub pixel_clock_khz: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MpoCaps {
    pub max_planes: u8,
    pub max_upscale_num: u8,
    pub max_upscale_den: u8,
    pub max_downscale_num: u8,
    pub max_downscale_den: u8,
    pub max_pixel_clock_khz: u32,
    /// Aggregate scanout budget in bits per second; set from measured hardware/link limits.
    pub max_scanout_bits_per_second: u64,
    pub max_dirty_rects: u8,
    pub vrr: Option<VrrRange>,
    pub allow_ordered_overlap: bool,
    pub supported_formats: u16,
    pub supported_rotations: u8,
    pub hdr_supported: bool,
    pub max_sdr_white_level_nits: u16,
}

impl MpoCaps {
    /// Honest deny-all caps: no capability, plane, format, rotation, VRR,
    /// or measured scale bound is advertised (today's state).
    pub const ZERO: Self = Self {
        max_planes: 0,
        max_upscale_num: 0,
        max_upscale_den: 0,
        max_downscale_num: 0,
        max_downscale_den: 0,
        max_pixel_clock_khz: 0,
        max_scanout_bits_per_second: 0,
        max_dirty_rects: 0,
        vrr: None,
        allow_ordered_overlap: false,
        supported_formats: 0,
        supported_rotations: 0,
        hdr_supported: false,
        max_sdr_white_level_nits: 0,
    };

    pub const fn supports_format(self, format: PixelFormat) -> bool {
        let bit = match format {
            PixelFormat::Xrgb8888 => 1 << 0,
            PixelFormat::Argb8888 => 1 << 1,
            PixelFormat::Rgba1010102 => 1 << 2,
            PixelFormat::Rgba16Float => 1 << 3,
            PixelFormat::Nv12 => 1 << 4,
            PixelFormat::P010 => 1 << 5,
        };
        self.supported_formats & bit != 0
    }

    pub const fn supports_rotation(self, rotation: Rotation) -> bool {
        let bit = match rotation {
            Rotation::Identity => 1 << 0,
            Rotation::Rotate90 => 1 << 1,
            Rotation::Rotate180 => 1 << 2,
            Rotation::Rotate270 => 1 << 3,
        };
        self.supported_rotations & bit != 0
    }
}

/// Derive MPO scale caps from measured EVO scale bounds (F8 / W7 of
/// `impl-spec-video.md`).
///
/// `None` (unmeasured, OPEN plan-Q5) yields [`MpoCaps::ZERO`], today's
/// deny-all answer. `Some(bounds)` propagates only the four scale fields
/// onto `MpoCaps::ZERO`; any zero or out-of-`u8` bound fails closed to
/// `ZERO`. Policy constants (such as the tests' 4:1) are never used.
pub fn derive_mpo_scale_caps(measured: Option<EvoScaleBounds>) -> MpoCaps {
    let Some(bounds) = measured else {
        return MpoCaps::ZERO;
    };
    let fits = |v: u32| v != 0 && v <= u32::from(u8::MAX);
    if !fits(bounds.max_upscale_num)
        || !fits(bounds.max_upscale_den)
        || !fits(bounds.max_downscale_num)
        || !fits(bounds.max_downscale_den)
    {
        return MpoCaps::ZERO;
    }
    MpoCaps {
        max_upscale_num: bounds.max_upscale_num as u8,
        max_upscale_den: bounds.max_upscale_den as u8,
        max_downscale_num: bounds.max_downscale_num as u8,
        max_downscale_den: bounds.max_downscale_den as u8,
        ..MpoCaps::ZERO
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MpoError {
    NoPlanes,
    MissingPrimary,
    MultiplePrimary,
    TooManyPlanes,
    InvalidCaps,
    InvalidTiming,
    PixelClockExceeded,
    UnsupportedFormat,
    UnsupportedRotation,
    InvalidRectangle,
    SourceOutsideSurface,
    UnsupportedScale,
    DestinationClippedAway,
    OverlappingPlanes,
    DuplicateZOrder,
    BandwidthExceeded,
    InvalidColorimetry,
    InvalidHdrMetadata,
    InvalidSdrWhiteLevel,
    InvalidVrrRange,
    InvalidFrameTime,
    DurationOverflow,
    FlipDurationOutOfRange,
    TooManyDirtyRects,
    ModesetRequired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ValidatedPlane {
    pub plane: Plane,
    pub clipped_destination: Rect,
    pub required_bits_per_second: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MpoSupport {
    pub planes: [Option<ValidatedPlane>; MAX_MPO_PLANES],
    pub plane_count: usize,
    pub aggregate_bits_per_second: u64,
}

pub fn check_mpo3_support(
    planes: &[Plane],
    timing: DisplayTiming,
    caps: MpoCaps,
) -> Result<MpoSupport, MpoError> {
    validate_caps(caps)?;
    if planes.is_empty() {
        return Err(MpoError::NoPlanes);
    }
    if planes.len() > MAX_MPO_PLANES || planes.len() > usize::from(caps.max_planes) {
        return Err(MpoError::TooManyPlanes);
    }
    if timing.width == 0 || timing.height == 0 || timing.refresh_millihz == 0 {
        return Err(MpoError::InvalidTiming);
    }
    if timing.pixel_clock_khz == 0 || timing.pixel_clock_khz > caps.max_pixel_clock_khz {
        return Err(MpoError::PixelClockExceeded);
    }

    let mut result = MpoSupport {
        planes: [None; MAX_MPO_PLANES],
        plane_count: planes.len(),
        aggregate_bits_per_second: 0,
    };
    let mut primary_count = 0usize;
    let mut i = 0usize;
    while i < planes.len() {
        let plane = match planes.get(i) {
            Some(value) => *value,
            None => return Err(MpoError::InvalidRectangle),
        };
        if !plane.enabled {
            return Err(MpoError::InvalidRectangle);
        }
        if plane.kind == PlaneKind::Primary {
            primary_count += 1;
        }
        validate_plane(plane, timing, caps)?;
        let clipped = clip_destination(plane.destination, timing.width, timing.height)?;
        let required = scanout_bandwidth(plane, clipped, timing.refresh_millihz)?;
        result.aggregate_bits_per_second = result
            .aggregate_bits_per_second
            .checked_add(required)
            .ok_or(MpoError::BandwidthExceeded)?;
        if result.aggregate_bits_per_second > caps.max_scanout_bits_per_second {
            return Err(MpoError::BandwidthExceeded);
        }
        let slot = result.planes.get_mut(i).ok_or(MpoError::TooManyPlanes)?;
        *slot = Some(ValidatedPlane {
            plane,
            clipped_destination: clipped,
            required_bits_per_second: required,
        });
        i += 1;
    }
    if primary_count == 0 {
        return Err(MpoError::MissingPrimary);
    }
    if primary_count > 1 {
        return Err(MpoError::MultiplePrimary);
    }

    let mut a = 0usize;
    while a < planes.len() {
        let pa = match planes.get(a) {
            Some(value) => *value,
            None => return Err(MpoError::InvalidRectangle),
        };
        let mut b = a + 1;
        while b < planes.len() {
            let pb = match planes.get(b) {
                Some(value) => *value,
                None => return Err(MpoError::InvalidRectangle),
            };
            if pa.z_order == pb.z_order {
                return Err(MpoError::DuplicateZOrder);
            }
            let va = result
                .planes
                .get(a)
                .and_then(|v| *v)
                .ok_or(MpoError::InvalidRectangle)?;
            let vb = result
                .planes
                .get(b)
                .and_then(|v| *v)
                .ok_or(MpoError::InvalidRectangle)?;
            if rectangles_overlap(va.clipped_destination, vb.clipped_destination)
                && !caps.allow_ordered_overlap
            {
                return Err(MpoError::OverlappingPlanes);
            }
            b += 1;
        }
        a += 1;
    }
    Ok(result)
}

/// Pure decision behind a future `DxgkDdiCheckMultiPlaneOverlaySupport3`
/// handler (MPO/HDR/VRR wiring spec §4 and §7-C2, `[A]`).
///
/// This is the C2 *pure* part only: no kernel slot is registered and no WDK
/// argument is read here. The decision is deny-all and total — every logical
/// request, valid or malformed, maps to `supported == false` with zeroed
/// return info. `check_mpo3_support` above is deliberately *not* consulted:
/// it answers whether a plane set is internally valid, not whether this
/// driver supports MPO3 today (it does not; `present_model::query_hw_caps`
/// reports `supports_mpo3 == false`). A future kernel handler translates
/// this decision to the documented `STATUS_SUCCESS` + `Supported = FALSE`
/// form `[D]`; that translation, and the measured-layout work it needs,
/// are a separate later step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckMpo3Decision {
    /// Maps to the CheckMPO3 `Supported` out-field: `false` for every
    /// configuration until the spec's C8 allowlist commit.
    pub supported: bool,
    /// Maps to zeroed `ReturnInfo`: per-plane return-info contents are
    /// UNVERIFIED (spec OQ-8), so no plane or attribute is singled out.
    pub return_info_zeroed: bool,
}

/// The single deny-all decision every CheckMPO3 query receives today.
pub const CHECK_MPO3_DENY_ALL: CheckMpo3Decision = CheckMpo3Decision {
    supported: false,
    return_info_zeroed: true,
};

/// Returns [`CHECK_MPO3_DENY_ALL`] for every input, including requests
/// that `check_mpo3_support` would accept.
///
/// The parameters mirror `check_mpo3_support` so a future C8 promotion
/// changes this body, not its call shape. They are intentionally unused:
/// a caller must not decode WDK plane arrays in order to ask this
/// question today, and no input — empty, oversized, overlapping, HDR,
/// or paired with invalid timing/caps — can turn the answer affirmative.
pub fn check_mpo3_deny_all(
    _planes: &[Plane],
    _timing: DisplayTiming,
    _caps: MpoCaps,
) -> CheckMpo3Decision {
    CHECK_MPO3_DENY_ALL
}

fn validate_caps(caps: MpoCaps) -> Result<(), MpoError> {
    if caps.max_planes == 0
        || caps.max_planes as usize > MAX_MPO_PLANES
        || caps.max_upscale_num == 0
        || caps.max_upscale_den == 0
        || caps.max_downscale_num == 0
        || caps.max_downscale_den == 0
        || caps.max_pixel_clock_khz == 0
        || caps.max_scanout_bits_per_second == 0
        || caps.max_dirty_rects as usize > MAX_DIRTY_RECTS
        || caps.supported_formats == 0
        || caps.supported_rotations == 0
    {
        return Err(MpoError::InvalidCaps);
    }
    if let Some(vrr) = caps.vrr {
        vrr.validate()?;
    }
    Ok(())
}

fn validate_plane(plane: Plane, timing: DisplayTiming, caps: MpoCaps) -> Result<(), MpoError> {
    if plane.surface_id == 0
        || plane.source.width == 0
        || plane.source.height == 0
        || plane.destination.width == 0
        || plane.destination.height == 0
        || plane.source.x < 0
        || plane.source.y < 0
    {
        return Err(MpoError::InvalidRectangle);
    }
    let source_right = (plane.source.x as u64)
        .checked_add(u64::from(plane.source.width))
        .ok_or(MpoError::InvalidRectangle)?;
    let source_bottom = (plane.source.y as u64)
        .checked_add(u64::from(plane.source.height))
        .ok_or(MpoError::InvalidRectangle)?;
    if source_right > u64::from(timing.width) || source_bottom > u64::from(timing.height) {
        return Err(MpoError::SourceOutsideSurface);
    }
    if !caps.supports_format(plane.format) {
        return Err(MpoError::UnsupportedFormat);
    }
    if !caps.supports_rotation(plane.rotation) {
        return Err(MpoError::UnsupportedRotation);
    }
    validate_colorimetry(plane.colorimetry, plane.format, caps)?;

    let (src_w, src_h) = match plane.rotation {
        Rotation::Rotate90 | Rotation::Rotate270 => (plane.source.height, plane.source.width),
        Rotation::Identity | Rotation::Rotate180 => (plane.source.width, plane.source.height),
    };
    validate_scale(src_w, plane.destination.width, caps)?;
    validate_scale(src_h, plane.destination.height, caps)?;
    Ok(())
}

fn validate_scale(src: u32, dst: u32, caps: MpoCaps) -> Result<(), MpoError> {
    let src = u64::from(src);
    let dst = u64::from(dst);
    let upscale_left = dst
        .checked_mul(u64::from(caps.max_upscale_den))
        .ok_or(MpoError::UnsupportedScale)?;
    let upscale_right = src
        .checked_mul(u64::from(caps.max_upscale_num))
        .ok_or(MpoError::UnsupportedScale)?;
    let downscale_left = src
        .checked_mul(u64::from(caps.max_downscale_den))
        .ok_or(MpoError::UnsupportedScale)?;
    let downscale_right = dst
        .checked_mul(u64::from(caps.max_downscale_num))
        .ok_or(MpoError::UnsupportedScale)?;
    if upscale_left > upscale_right || downscale_left > downscale_right {
        return Err(MpoError::UnsupportedScale);
    }
    Ok(())
}

fn clip_destination(rect: Rect, width: u32, height: u32) -> Result<Rect, MpoError> {
    if rect.width == 0 || rect.height == 0 {
        return Err(MpoError::InvalidRectangle);
    }
    let left = i64::from(rect.x).max(0);
    let top = i64::from(rect.y).max(0);
    let right = i64::from(rect.x)
        .checked_add(i64::from(rect.width))
        .ok_or(MpoError::InvalidRectangle)?
        .min(i64::from(width));
    let bottom = i64::from(rect.y)
        .checked_add(i64::from(rect.height))
        .ok_or(MpoError::InvalidRectangle)?
        .min(i64::from(height));
    if right <= left || bottom <= top {
        return Err(MpoError::DestinationClippedAway);
    }
    Ok(Rect {
        x: i32::try_from(left).map_err(|_| MpoError::InvalidRectangle)?,
        y: i32::try_from(top).map_err(|_| MpoError::InvalidRectangle)?,
        width: u32::try_from(right - left).map_err(|_| MpoError::InvalidRectangle)?,
        height: u32::try_from(bottom - top).map_err(|_| MpoError::InvalidRectangle)?,
    })
}

fn rectangles_overlap(a: Rect, b: Rect) -> bool {
    let ar = i64::from(a.x) + i64::from(a.width);
    let ab = i64::from(a.y) + i64::from(a.height);
    let br = i64::from(b.x) + i64::from(b.width);
    let bb = i64::from(b.y) + i64::from(b.height);
    i64::from(a.x) < br && i64::from(b.x) < ar && i64::from(a.y) < bb && i64::from(b.y) < ab
}

fn scanout_bandwidth(plane: Plane, clipped: Rect, refresh_millihz: u32) -> Result<u64, MpoError> {
    let pixels = u64::from(clipped.width)
        .checked_mul(u64::from(clipped.height))
        .ok_or(MpoError::BandwidthExceeded)?;
    pixels
        .checked_mul(u64::from(refresh_millihz))
        .and_then(|v| v.checked_mul(u64::from(plane.format.bits_per_pixel())))
        .map(|v| v / 1_000)
        .ok_or(MpoError::BandwidthExceeded)
}

fn validate_colorimetry(
    color: Colorimetry,
    format: PixelFormat,
    caps: MpoCaps,
) -> Result<(), MpoError> {
    if color.sdr_white_level_nits == 0 || color.sdr_white_level_nits > caps.max_sdr_white_level_nits
    {
        return Err(MpoError::InvalidSdrWhiteLevel);
    }
    match color.eotf {
        Eotf::Sdr => {
            if color.hdr_metadata.is_some() {
                return Err(MpoError::InvalidColorimetry);
            }
        }
        Eotf::Pq | Eotf::Hlg => {
            if !caps.hdr_supported
                || color.color_space != ColorSpace::Bt2020
                || !matches!(
                    format,
                    PixelFormat::Rgba1010102 | PixelFormat::Rgba16Float | PixelFormat::P010
                )
            {
                return Err(MpoError::InvalidColorimetry);
            }
            let metadata = color.hdr_metadata.ok_or(MpoError::InvalidHdrMetadata)?;
            if metadata.max_mastering_luminance_nits == 0
                || metadata.min_mastering_luminance_millinits
                    >= metadata.max_mastering_luminance_nits.saturating_mul(1_000)
                || metadata.max_content_light_level_nits == 0
                || metadata.max_frame_average_light_level_nits == 0
                || metadata.max_frame_average_light_level_nits
                    > metadata.max_content_light_level_nits
            {
                return Err(MpoError::InvalidHdrMetadata);
            }
        }
    }
    Ok(())
}

/// Validates a typed target-adjusted colorimetry request without assigning WDK enum/status values.
pub fn validate_target_adjusted_colorimetry(
    request: TargetAdjustedColorimetry,
    format: PixelFormat,
    caps: MpoCaps,
) -> Result<(), MpoError> {
    if !matches!(request.bits_per_component, 8 | 10 | 12 | 16) {
        return Err(MpoError::InvalidColorimetry);
    }
    validate_colorimetry(request.colorimetry, format, caps)
}

fn div_ceil(numerator: u32, denominator: u32) -> Result<u32, MpoError> {
    if denominator == 0 {
        return Err(MpoError::InvalidVrrRange);
    }
    numerator
        .checked_add(denominator - 1)
        .map(|n| n / denominator)
        .ok_or(MpoError::InvalidVrrRange)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlipSync {
    VSync,
    Immediate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirtyRects {
    pub rects: [Option<Rect>; MAX_DIRTY_RECTS],
    pub len: usize,
}

impl DirtyRects {
    pub const fn empty() -> Self {
        Self {
            rects: [None; MAX_DIRTY_RECTS],
            len: 0,
        }
    }

    pub fn push(&mut self, rect: Rect, max_count: u8) -> Result<(), MpoError> {
        if self.len >= MAX_DIRTY_RECTS || self.len >= usize::from(max_count) {
            return Err(MpoError::TooManyDirtyRects);
        }
        let slot = self
            .rects
            .get_mut(self.len)
            .ok_or(MpoError::TooManyDirtyRects)?;
        *slot = Some(rect);
        self.len += 1;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayState {
    pub timing: DisplayTiming,
    pub colorimetry: Colorimetry,
    pub vrr_enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transition {
    Seamless,
    ModesetRequired,
}

pub fn classify_transition(current: DisplayState, next: DisplayState) -> Transition {
    if current.timing.width == next.timing.width
        && current.timing.height == next.timing.height
        && current.timing.refresh_millihz == next.timing.refresh_millihz
        && current.timing.pixel_clock_khz == next.timing.pixel_clock_khz
        && current.colorimetry == next.colorimetry
        && current.vrr_enabled == next.vrr_enabled
    {
        Transition::Seamless
    } else {
        Transition::ModesetRequired
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MpoFlipPlan {
    pub support: MpoSupport,
    pub dirty_rects: DirtyRects,
    pub sync: FlipSync,
    pub transition: Transition,
    pub frame_time_us: Option<u32>,
}

pub struct MpoFlipRequest<'a> {
    pub planes: &'a [Plane],
    pub timing: DisplayTiming,
    pub caps: MpoCaps,
    pub dirty_rects: &'a [Rect],
    pub sync: FlipSync,
    pub current: DisplayState,
    pub next: DisplayState,
    pub requested_frame_time_us: Option<u32>,
}

pub fn build_mpo_flip_plan(request: MpoFlipRequest<'_>) -> Result<MpoFlipPlan, MpoError> {
    let MpoFlipRequest {
        planes,
        timing,
        caps,
        dirty_rects,
        sync,
        current,
        next,
        requested_frame_time_us,
    } = request;
    let support = check_mpo3_support(planes, timing, caps)?;
    let mut dirty = DirtyRects::empty();
    for rect in dirty_rects {
        if rect.width == 0 || rect.height == 0 {
            return Err(MpoError::InvalidRectangle);
        }
        dirty.push(
            clip_destination(*rect, timing.width, timing.height)?,
            caps.max_dirty_rects,
        )?;
    }
    let frame_time_us = match (caps.vrr, requested_frame_time_us) {
        (Some(range), Some(value)) => Some(range.clamp_frame_time_us(value)?),
        (None, Some(_)) => return Err(MpoError::InvalidVrrRange),
        (_, None) => None,
    };
    let transition = classify_transition(current, next);
    if transition == Transition::ModesetRequired && sync == FlipSync::Immediate {
        return Err(MpoError::ModesetRequired);
    }
    Ok(MpoFlipPlan {
        support,
        dirty_rects: dirty,
        sync,
        transition,
        frame_time_us,
    })
}

#[cfg(test)]
#[path = "mpo_model/tests.rs"]
mod tests;
