//! GA104 C67D/C67E method batches for one 1080p60 SST RGB scanout.
//! See docs/EVO_METHOD_STREAM.md for the submission contract and open prerequisites.
#![forbid(unsafe_code)]

use super::{
    evo_channel_model::{
        IsoCtxDma, DMA_ACCESS_RDWR, DMA_TARGET_VRAM, NVC67D_SET_CONTEXT_DMA_NOTIFIER,
        NVC67D_SET_NOTIFIER_CONTROL, NVC67E_SET_CONTEXT_DMA_ISO, NVC67E_SET_CONTEXT_DMA_NOTIFIER,
        NVC67E_SET_NOTIFIER_CONTROL, NVC67E_SET_OFFSET,
    },
    evo_core::{self, FirstDpMode, FirstModeError, Generation, TrainedDpLink},
    evo_notifier::{self, NotifierClass, NotifierError, NotifierStatus},
    evo_window,
    present_model::{IsoProgram, PresentFormat},
    MAX_DISPLAY_HEADS,
};

pub use super::evo_notifier::NotifierSlot;

// Indexed methods below are instance-0 byte offsets.
const HEAD_STRIDE: u32 = 0x400; // clc67d.h:489
const SOR_STRIDE: u32 = 0x20; // clc67d.h:299
const WINDOW_STRIDE: u32 = 0x80; // clc67d.h:351

const NVC67D_UPDATE: u32 = 0x0200; // clc67d.h:80–93
const NVC67D_SOR_SET_CONTROL: u32 = 0x0300; // clc67d.h:299–325
const NVC67D_SOR_SET_CONTROL_PROTOCOL_DP_A: u32 = 8; // clc67d.h:315
const NVC67D_SOR_SET_CONTROL_PROTOCOL_DP_B: u32 = 9; // clc67d.h:316
const NVC67D_WINDOW_SET_CONTROL: u32 = 0x1000; // clc67d.h:351–363
const NVC67D_WINDOW_SET_WINDOW_FORMAT_USAGE_BOUNDS: u32 = 0x1004; // clc67d.h:364–415
const NVC67D_WINDOW_SET_MAX_INPUT_SCALE_FACTOR: u32 = 0x100c; // clc67d.h:468–470
const NVC67D_WINDOW_SET_WINDOW_USAGE_BOUNDS: u32 = 0x1010; // clc67d.h:471–487
const NVC67D_HEAD_SET_PROCAMP: u32 = 0x2000; // clc67d.h:489–503
const NVC67D_HEAD_SET_CONTROL_OUTPUT_RESOURCE: u32 = 0x2004; // clc67d.h:504–564
const NVC67D_HEAD_SET_CONTROL: u32 = 0x2008; // clc67d.h:565–690
const NVC67D_HEAD_SET_PIXEL_CLOCK_FREQUENCY: u32 = 0x200c; // clc67d.h:691–695
const NVC67D_HEAD_SET_CONTROL_OUTPUT_SCALER: u32 = 0x2014; // clc67d.h:698–704
const NVC67D_HEAD_SET_DITHER_CONTROL: u32 = 0x2018; // clc67d.h:705–724
const NVC67D_HEAD_SET_PIXEL_CLOCK_CONFIGURATION: u32 = 0x201c; // clc67d.h:725–734
const NVC67D_HEAD_SET_PIXEL_CLOCK_FREQUENCY_MAX: u32 = 0x2028; // clc67d.h:737–741
const NVC67D_HEAD_SET_MAX_OUTPUT_SCALE_FACTOR: u32 = 0x202c; // clc67d.h:742–744
const NVC67D_HEAD_SET_HEAD_USAGE_BOUNDS: u32 = 0x2030; // clc67d.h:745–763
const NVC67D_HEAD_SET_VIEWPORT_POINT_IN: u32 = 0x2048; // clc67d.h:817–819
const NVC67D_HEAD_SET_VIEWPORT_SIZE_IN: u32 = 0x204c; // clc67d.h:820–822
const NVC67D_HEAD_SET_VIEWPORT_SIZE_OUT: u32 = 0x2058; // clc67d.h:823–825
const NVC67D_HEAD_SET_VIEWPORT_POINT_OUT_ADJUST: u32 = 0x205c; // clc67d.h:826–828
const NVC67D_HEAD_SET_RASTER_SIZE: u32 = 0x2064; // clc67d.h:829–831
const NVC67D_HEAD_SET_RASTER_SYNC_END: u32 = 0x2068; // clc67d.h:832–834
const NVC67D_HEAD_SET_RASTER_BLANK_END: u32 = 0x206c; // clc67d.h:835–837
const NVC67D_HEAD_SET_RASTER_BLANK_START: u32 = 0x2070; // clc67d.h:838–840
const NVC67D_HEAD_SET_OVERSCAN_COLOR: u32 = 0x2078; // clc67d.h:841–844
const NVC67D_HEAD_SET_MIN_FRAME_IDLE: u32 = 0x2218; // clc67d.h:1001–1003
const NVC67D_HEAD_SET_OCSC0CONTROL: u32 = 0x2240; // clc67d.h:1022–1025
const NVC67D_HEAD_SET_CONTEXT_DMA_OLUT: u32 = 0x2288; // clc67d.h:1064–1065
const NVC67D_HEAD_SET_OCSC1CONTROL: u32 = 0x229c; // clc67d.h:1068–1071
const NVC67D_HEAD_SET_RASTER_HBLANK_DELAY: u32 = 0x2364; // clc67d.h:1324–1326

// clc67d.h:735–736 has two indices. SST uses the first display-ID slot.
const NVC67D_HEAD_SET_DISPLAY_ID: u32 = 0x2020;

const NVC67E_UPDATE: u32 = 0x0200; // clc67e.h:53–58,91–93
const NVC67E_SET_CONTEXT_DMA_SEMAPHORE: u32 = 0x0218; // clc67e.h:117–118
const NVC67E_SET_SEMAPHORE_CONTROL: u32 = 0x020c; // clc67e.h:98–112
const NVC67E_SET_SEMAPHORE_RELEASE: u32 = 0x0214; // clc67e.h:115–116
const NVC67E_SET_SIZE: u32 = 0x0224; // clc67e.h:126–128
const NVC67E_SET_STORAGE: u32 = 0x0228; // clc67e.h:129–136
const NVC67E_SET_PARAMS: u32 = 0x022c; // clc67e.h:137–174
const NVC67E_SET_PLANAR_STORAGE: u32 = 0x0230; // clc67e.h:175–176
const NVC67E_SET_POINT_IN: u32 = 0x0290; // clc67e.h:183–185
const NVC67E_SET_SIZE_IN: u32 = 0x0298; // clc67e.h:186–188
const NVC67E_SET_SIZE_OUT: u32 = 0x02a4; // clc67e.h:189–191
const NVC67E_SET_CONTROL_INPUT_SCALER: u32 = 0x02a8; // clc67e.h:192–198
const NVC67E_SET_COMPOSITION_CONTROL: u32 = 0x02ec; // clc67e.h:202–210
const NVC67E_SET_PRESENT_CONTROL: u32 = 0x0308; // clc67e.h:279–290
const NVC67E_SET_INTERLOCK_FLAGS: u32 = 0x0370; // clc67e.h:324–327
const NVC67E_SET_WINDOW_INTERLOCK_FLAGS: u32 = 0x0374; // clc67e.h:356–376
const NVC67E_SET_PRESENT_CONTROL_BEGIN_MODE_NON_TEARING: u32 = 0;
const NVC67E_SET_PRESENT_CONTROL_BEGIN_MODE_IMMEDIATE: u32 = 1;
const NVC67E_SET_COMPOSITION_CONTROL_BYPASS_ENABLE: u32 = 1;
const NVC67E_SET_STORAGE_BLOCK_HEIGHT_NVD_BLOCK_HEIGHT_ONE_GOB: u32 = 0;
const NVC67E_SET_SEMAPHORE_CONTROL_SKIP_ACQ_TRUE: u32 = 1;
const NVC67E_SET_SEMAPHORE_CONTROL_REL_MODE_WRITE: u32 = 0;
const NVC67E_UPDATE_RELEASE_ELV_TRUE: u32 = 1;
const NVC67D_SET_INTERLOCK_FLAGS: u32 = 0x0218; // clc67d.h:153
const NVC67D_SET_WINDOW_INTERLOCK_FLAGS: u32 = 0x021c; // clc67d.h:185
const NVC67D_UPDATE_RELEASE_ELV_TRUE: u32 = 1;
const NVC67A_UPDATE: u32 = 0x0200; // clc67a.h:46
const NVC67A_UPDATE_RELEASE_ELV_TRUE: u32 = 1;
const NVC67A_SET_CURSOR_HOT_SPOT_POINT_OUT: u32 = 0x0208; // clc67a.h:108

// (MSB, LSB) pairs are mechanically checked against the exact header fields.
const NVC67E_SET_PRESENT_CONTROL_MIN_PRESENT_INTERVAL_FIELD: (u8, u8) = (3, 0); // header-field: NVC67E_SET_PRESENT_CONTROL_MIN_PRESENT_INTERVAL
const NVC67E_SET_PRESENT_CONTROL_BEGIN_MODE_FIELD: (u8, u8) = (6, 4); // header-field: NVC67E_SET_PRESENT_CONTROL_BEGIN_MODE
const NVC67E_SET_PRESENT_CONTROL_TIMESTAMP_MODE_FIELD: (u8, u8) = (8, 8); // header-field: NVC67E_SET_PRESENT_CONTROL_TIMESTAMP_MODE
const NVC67E_SET_PARAMS_CLAMP_BEFORE_BLEND_FIELD: (u8, u8) = (18, 18); // header-field: NVC67E_SET_PARAMS_CLAMP_BEFORE_BLEND
const NVC67E_SET_PARAMS_SWAP_UV_FIELD: (u8, u8) = (19, 19); // header-field: NVC67E_SET_PARAMS_SWAP_UV
const NVC67E_SET_PARAMS_FMT_ROUNDING_MODE_FIELD: (u8, u8) = (22, 22); // header-field: NVC67E_SET_PARAMS_FMT_ROUNDING_MODE
const NVC67E_SET_SIZE_WIDTH_FIELD: (u8, u8) = (15, 0); // header-field: NVC67E_SET_SIZE_WIDTH
const NVC67E_SET_SIZE_HEIGHT_FIELD: (u8, u8) = (31, 16); // header-field: NVC67E_SET_SIZE_HEIGHT
const NVC67E_SET_SIZE_IN_WIDTH_FIELD: (u8, u8) = (15, 0); // header-field: NVC67E_SET_SIZE_IN_WIDTH
const NVC67E_SET_SIZE_IN_HEIGHT_FIELD: (u8, u8) = (31, 16); // header-field: NVC67E_SET_SIZE_IN_HEIGHT
const NVC67E_SET_SIZE_OUT_WIDTH_FIELD: (u8, u8) = (15, 0); // header-field: NVC67E_SET_SIZE_OUT_WIDTH
const NVC67E_SET_SIZE_OUT_HEIGHT_FIELD: (u8, u8) = (31, 16); // header-field: NVC67E_SET_SIZE_OUT_HEIGHT
const NVC67E_SET_STORAGE_BLOCK_HEIGHT_FIELD: (u8, u8) = (3, 0); // header-field: NVC67E_SET_STORAGE_BLOCK_HEIGHT
const NVC67E_SET_PARAMS_FORMAT_FIELD: (u8, u8) = (7, 0); // header-field: NVC67E_SET_PARAMS_FORMAT
const NVC67E_SET_PLANAR_STORAGE_PITCH_FIELD: (u8, u8) = (12, 0); // header-field: NVC67E_SET_PLANAR_STORAGE_PITCH
const NVC67E_SET_COMPOSITION_CONTROL_BYPASS_FIELD: (u8, u8) = (16, 16); // header-field: NVC67E_SET_COMPOSITION_CONTROL_BYPASS
const NVC67E_SET_SEMAPHORE_CONTROL_OFFSET_FIELD: (u8, u8) = (7, 0); // header-field: NVC67E_SET_SEMAPHORE_CONTROL_OFFSET
const NVC67E_SET_SEMAPHORE_CONTROL_SKIP_ACQ_FIELD: (u8, u8) = (11, 11); // header-field: NVC67E_SET_SEMAPHORE_CONTROL_SKIP_ACQ
const NVC67E_SET_SEMAPHORE_CONTROL_REL_MODE_FIELD: (u8, u8) = (14, 14); // header-field: NVC67E_SET_SEMAPHORE_CONTROL_REL_MODE
const NVC67E_SET_INTERLOCK_FLAGS_INTERLOCK_WITH_CORE_FIELD: (u8, u8) = (0, 0); // header-field: NVC67E_SET_INTERLOCK_FLAGS_INTERLOCK_WITH_CORE
const NVC67D_SET_WINDOW_INTERLOCK_FLAGS_INTERLOCK_WITH_WINDOW0_FIELD: (u8, u8) = (0, 0); // header-field: NVC67D_SET_WINDOW_INTERLOCK_FLAGS_INTERLOCK_WITH_WINDOW0
const NVC67D_UPDATE_RELEASE_ELV_FIELD: (u8, u8) = (0, 0); // header-field: NVC67D_UPDATE_RELEASE_ELV
const NVC67E_UPDATE_RELEASE_ELV_FIELD: (u8, u8) = (0, 0); // header-field: NVC67E_UPDATE_RELEASE_ELV
const NVC67A_UPDATE_RELEASE_ELV_FIELD: (u8, u8) = (0, 0); // header-field: NVC67A_UPDATE_RELEASE_ELV
const NVC67A_SET_CURSOR_HOT_SPOT_POINT_OUT_X_FIELD: (u8, u8) = (15, 0); // header-field: NVC67A_SET_CURSOR_HOT_SPOT_POINT_OUT_X
const NVC67A_SET_CURSOR_HOT_SPOT_POINT_OUT_Y_FIELD: (u8, u8) = (31, 16); // header-field: NVC67A_SET_CURSOR_HOT_SPOT_POINT_OUT_Y
const NVC67E_SET_CONTEXT_DMA_ACQ_SEMAPHORE: u32 = 0x0338; // clc67e.h:304–305
const NVC67E_SET_SCAN_DIRECTION: u32 = 0x033c; // clc67e.h:306–315
const NVC67E_SET_FMT_COEFFICIENT_C00: u32 = 0x0400; // clc67e.h:476–499
const NVC67E_SET_CONTEXT_DMA_ILUT: u32 = 0x0444; // clc67e.h:512–513
const NVC67E_SET_CSC11CONTROL: u32 = 0x059c; // clc67e.h:661–664

const CORE_MODE_METHODS: usize = 29;
const WINDOW_IMAGE_METHODS: usize = 13;
const WINDOW_FMT_METHODS: usize = 12;
const WINDOW_CONTROL_METHODS: usize = 6;
const UPDATE_DWORDS: usize = 6;
const CORE_NOTIFIED_UPDATE_DWORDS: usize = 4 + UPDATE_DWORDS;
pub const OWNER_DWORDS: usize = 2 + CORE_NOTIFIED_UPDATE_DWORDS;
pub const CORE_DWORDS: usize = CORE_MODE_METHODS * 2 + CORE_NOTIFIED_UPDATE_DWORDS;
pub const WINDOW_DWORDS: usize =
    (WINDOW_IMAGE_METHODS + WINDOW_FMT_METHODS + WINDOW_CONTROL_METHODS) * 2 + UPDATE_DWORDS;

pub const FLIP_CORE_DWORDS: usize = 6;
pub const FLIP_WINDOW_DWORDS: usize = 34;
pub const CURSOR_CHANNEL_DWORDS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentBeginMode {
    NonTearing,
    Immediate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowStorage {
    Pitch,
    BlockLinear { block_height_code: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowSemaphoreRelease {
    /// Allocated and bound semaphore context DMA; range is inclusive.
    pub dma: super::evo_channel_model::NotifierCtxDma,
    /// Offset in 32-bit words, matching the open NVKMS semaphore path.
    pub offset_dwords: u8,
    pub value: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowFlipRequest {
    pub window: u8,
    pub width: u16,
    pub height: u16,
    pub iso_dma: IsoCtxDma,
    pub surface_offset: u64,
    pub surface_bytes: u64,
    pub pitch_bytes: u32,
    pub storage: WindowStorage,
    pub present_interval: u8,
    pub begin_mode: PresentBeginMode,
    pub release: WindowSemaphoreRelease,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowFlipStream {
    /// Submit with the window batch as one interlocked pair, without waiting between PUTs.
    pub core: [u32; FLIP_CORE_DWORDS],
    pub window: [u32; FLIP_WINDOW_DWORDS],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlipBuildError {
    InvalidWindow,
    InvalidDimensions,
    InvalidSurface,
    InvalidStorage,
    InvalidSemaphore,
    BufferTooSmall,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DpProtocol {
    A,
    B,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowOwnership {
    /// The caller read back OWNER_NONE and established that the destination head is inactive.
    Unassigned,
    /// The caller read back the same owner as the requested destination.
    AssignedToHead,
}

/// Class-field indices require a matching RM route and allocated channel instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Route {
    pub display_id: u32,
    pub head: u8,
    pub sor: u8,
    pub window: u8,
    pub protocol: DpProtocol,
    pub window_ownership: WindowOwnership,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FirstModeset {
    pub route: Route,
    pub trained_link: TrainedDpLink,
    /// Ready, resident 1920×1080 X8R8G8B8 or WDDM B8G8R8A8 surface.
    pub surface: IsoProgram,
    /// The allocated ISO context-DMA descriptor from the channel model.
    pub surface_dma: IsoCtxDma,
    pub core_notifier: NotifierSlot,
    pub window_notifier: NotifierSlot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildError {
    Mode(FirstModeError),
    InvalidRoute,
    InvalidNotifier,
    InvalidSurface,
    BufferTooSmall,
}

/// Encodes batches into their fixed prefixes and returns the ownership-batch length.
///
/// With `Unassigned`, submit the ownership batch and wait for its Core notifier
/// and owner readback before publishing the interlocked pair. Submit the final
/// Core and Window batches without waiting between them. Re-arm the Core slot
/// for each use and arm the Window slot before publication.
///
/// The caller owns all routing, hardware capabilities, DMA bounds/lifetimes,
/// initial channel state, and the preconditions in docs/EVO_METHOD_STREAM.md.
pub fn encode_1080p60(
    config: &FirstModeset,
    edid: &[u8],
    owner: &mut [u32],
    core: &mut [u32],
    window: &mut [u32],
) -> Result<usize, BuildError> {
    let mode = FirstDpMode::from_edid(edid, config.trained_link).map_err(BuildError::Mode)?;
    // The C67D minimum frame-idle method requires at least two leading lines.
    if mode.timing.v_sync_end >= mode.timing.v_blank_end {
        return Err(BuildError::Mode(FirstModeError::UnsupportedTiming));
    }

    let route = config.route;
    if route.display_id.count_ones() != 1
        || usize::from(route.head) >= MAX_DISPLAY_HEADS
        || route.sor >= 8
    {
        return Err(BuildError::InvalidRoute);
    }
    let window_interlock =
        evo_window::interlock(false, Some(route.window)).ok_or(BuildError::InvalidRoute)?;
    if !valid_notifier_binding(config.core_notifier)
        || !valid_notifier_binding(config.window_notifier)
        || config.core_notifier == config.window_notifier
    {
        return Err(BuildError::InvalidNotifier);
    }
    let valid_format = config
        .surface
        .matches_surface(mode.timing.active_width, PresentFormat::X8R8G8B8)
        || config
            .surface
            .matches_surface(mode.timing.active_width, PresentFormat::B8G8R8A8);
    if !valid_format
        || config.surface.ctx_dma != config.surface_dma.handle
        || config.surface_dma.handle == 0
        || config.surface_dma.target != DMA_TARGET_VRAM
        || config.surface_dma.access != DMA_ACCESS_RDWR
        || !surface_fits_dma(
            config.surface,
            config.surface_dma,
            mode.timing.active_height,
        )
    {
        return Err(BuildError::InvalidSurface);
    }

    let owner_words = match route.window_ownership {
        WindowOwnership::Unassigned => OWNER_DWORDS,
        WindowOwnership::AssignedToHead => 0,
    };
    let owner = owner
        .get_mut(..owner_words)
        .ok_or(BuildError::BufferTooSmall)?;
    let core = core
        .first_chunk_mut::<CORE_DWORDS>()
        .ok_or(BuildError::BufferTooSmall)?;
    let window = window
        .first_chunk_mut::<WINDOW_DWORDS>()
        .ok_or(BuildError::BufferTooSmall)?;

    if let Some(owner) = owner.first_chunk_mut::<OWNER_DWORDS>() {
        encode_owner(config, owner);
    }
    encode_core(config, mode, core);
    encode_window(config, mode, window_interlock, window);
    Ok(owner_words)
}

/// Validate one flip request's resources before any packet word is built
/// (pure, fail-closed). Split from the encoder so the format code is a
/// separate resolved input and no format constant is hardcoded here.
fn validate_window_flip_request(request: &WindowFlipRequest) -> Result<u32, FlipBuildError> {
    if request.window >= 32 {
        return Err(FlipBuildError::InvalidWindow);
    }
    if request.width == 0
        || request.height == 0
        || request.width > 0x7fff
        || request.height > 0x7fff
        || request.present_interval > 0xf
    {
        return Err(FlipBuildError::InvalidDimensions);
    }
    let Some(minimum_bytes) = u64::from(request.pitch_bytes).checked_mul(u64::from(request.height))
    else {
        return Err(FlipBuildError::InvalidSurface);
    };
    let Some(surface_last) = request
        .surface_bytes
        .checked_sub(1)
        .and_then(|bytes| request.surface_offset.checked_add(bytes))
    else {
        return Err(FlipBuildError::InvalidSurface);
    };
    if request.iso_dma.handle == 0
        || request.iso_dma.target != DMA_TARGET_VRAM
        || request.iso_dma.access != DMA_ACCESS_RDWR
        || request.iso_dma.start > request.iso_dma.limit
        || request.surface_offset & 0xff != 0
        || request.surface_offset < request.iso_dma.start
        || surface_last > request.iso_dma.limit
        || (request.surface_offset >> 8) > u64::from(u32::MAX)
        || request.surface_bytes < minimum_bytes
        || request.pitch_bytes < u32::from(request.width) * 4
        || request.pitch_bytes & 0x3f != 0
    {
        return Err(FlipBuildError::InvalidSurface);
    }
    let pitch_units = request.pitch_bytes >> 6;
    if pitch_units == 0 || pitch_units > 0x1fff {
        return Err(FlipBuildError::InvalidSurface);
    }
    match request.storage {
        WindowStorage::Pitch => {}
        WindowStorage::BlockLinear { block_height_code } if block_height_code <= 5 => {}
        WindowStorage::BlockLinear { .. } => return Err(FlipBuildError::InvalidStorage),
    }
    let release = request.release;
    let Some(semaphore_offset) = u64::from(release.offset_dwords).checked_mul(4) else {
        return Err(FlipBuildError::InvalidSemaphore);
    };
    let Some(semaphore_start) = release.dma.start.checked_add(semaphore_offset) else {
        return Err(FlipBuildError::InvalidSemaphore);
    };
    let Some(semaphore_end) = semaphore_start.checked_add(3) else {
        return Err(FlipBuildError::InvalidSemaphore);
    };
    if release.dma.handle == 0
        || release.dma.target != DMA_TARGET_VRAM
        || release.dma.access != DMA_ACCESS_RDWR
        || release.dma.start > release.dma.limit
        || semaphore_end > release.dma.limit
    {
        return Err(FlipBuildError::InvalidSemaphore);
    }
    Ok(pitch_units)
}

/// Build a byte-exact C67E plane flip and matching Core/Window UPDATE pair.
/// `format_code` is the registration-derived `SET_PARAMS_FORMAT_*` code
/// (`present_model::nv_params_format`: B8G8R8A8 -> 0xCF, X8R8G8B8 -> 0xE6;
/// `clc67e.h:138-152`, `nvkms-evo3.c:3766-3792`). The C67E update interlocks
/// with Core; the Core update's window mask names this plane. Caller
/// publishes both channel PUTs without waiting between them.
pub fn build_window_flip_stream(
    request: &WindowFlipRequest,
    format_code: u32,
) -> Result<WindowFlipStream, FlipBuildError> {
    if format_code > 0xff {
        return Err(FlipBuildError::InvalidSurface);
    }
    encode_window_flip_stream(request, validate_window_flip_request(request)?, format_code)
}

/// Encode the validated request to the interlocked C67E/C67D pair.
fn encode_window_flip_stream(
    request: &WindowFlipRequest,
    pitch_units: u32,
    format_code: u32,
) -> Result<WindowFlipStream, FlipBuildError> {
    let block_height = match request.storage {
        WindowStorage::Pitch => NVC67E_SET_STORAGE_BLOCK_HEIGHT_NVD_BLOCK_HEIGHT_ONE_GOB,
        WindowStorage::BlockLinear { block_height_code } => u32::from(block_height_code),
    };
    let release = request.release;
    let begin_mode = match request.begin_mode {
        PresentBeginMode::NonTearing => NVC67E_SET_PRESENT_CONTROL_BEGIN_MODE_NON_TEARING,
        PresentBeginMode::Immediate => NVC67E_SET_PRESENT_CONTROL_BEGIN_MODE_IMMEDIATE,
    };
    let present_control = field_value(
        u32::from(request.present_interval),
        NVC67E_SET_PRESENT_CONTROL_MIN_PRESENT_INTERVAL_FIELD,
    ) | field_value(begin_mode, NVC67E_SET_PRESENT_CONTROL_BEGIN_MODE_FIELD)
        | field_value(0, NVC67E_SET_PRESENT_CONTROL_TIMESTAMP_MODE_FIELD);
    let size = field_value(u32::from(request.width), NVC67E_SET_SIZE_WIDTH_FIELD)
        | field_value(u32::from(request.height), NVC67E_SET_SIZE_HEIGHT_FIELD);
    let size_in = field_value(u32::from(request.width), NVC67E_SET_SIZE_IN_WIDTH_FIELD)
        | field_value(u32::from(request.height), NVC67E_SET_SIZE_IN_HEIGHT_FIELD);
    let size_out = field_value(u32::from(request.width), NVC67E_SET_SIZE_OUT_WIDTH_FIELD)
        | field_value(u32::from(request.height), NVC67E_SET_SIZE_OUT_HEIGHT_FIELD);
    let params = field_value(format_code, NVC67E_SET_PARAMS_FORMAT_FIELD)
        | field_value(0, NVC67E_SET_PARAMS_CLAMP_BEFORE_BLEND_FIELD)
        | field_value(0, NVC67E_SET_PARAMS_SWAP_UV_FIELD)
        | field_value(0, NVC67E_SET_PARAMS_FMT_ROUNDING_MODE_FIELD);
    let mut window = [0u32; FLIP_WINDOW_DWORDS];
    let methods = [
        (NVC67E_SET_PRESENT_CONTROL, present_control),
        (NVC67E_SET_SIZE, size),
        (
            NVC67E_SET_STORAGE,
            field_value(block_height, NVC67E_SET_STORAGE_BLOCK_HEIGHT_FIELD),
        ),
        (NVC67E_SET_PARAMS, params),
        (
            NVC67E_SET_PLANAR_STORAGE,
            field_value(pitch_units, NVC67E_SET_PLANAR_STORAGE_PITCH_FIELD),
        ),
        (NVC67E_SET_CONTEXT_DMA_ISO, request.iso_dma.handle),
        (NVC67E_SET_OFFSET, (request.surface_offset >> 8) as u32),
        (NVC67E_SET_POINT_IN, 0),
        (NVC67E_SET_SIZE_IN, size_in),
        (NVC67E_SET_SIZE_OUT, size_out),
        (
            NVC67E_SET_COMPOSITION_CONTROL,
            field_value(
                NVC67E_SET_COMPOSITION_CONTROL_BYPASS_ENABLE,
                NVC67E_SET_COMPOSITION_CONTROL_BYPASS_FIELD,
            ),
        ),
        (NVC67E_SET_CONTEXT_DMA_SEMAPHORE, release.dma.handle),
        (
            NVC67E_SET_SEMAPHORE_CONTROL,
            field_value(
                u32::from(release.offset_dwords),
                NVC67E_SET_SEMAPHORE_CONTROL_OFFSET_FIELD,
            ) | field_value(
                NVC67E_SET_SEMAPHORE_CONTROL_SKIP_ACQ_TRUE,
                NVC67E_SET_SEMAPHORE_CONTROL_SKIP_ACQ_FIELD,
            ) | field_value(
                NVC67E_SET_SEMAPHORE_CONTROL_REL_MODE_WRITE,
                NVC67E_SET_SEMAPHORE_CONTROL_REL_MODE_FIELD,
            ),
        ),
        (NVC67E_SET_SEMAPHORE_RELEASE, release.value),
        (
            NVC67E_SET_INTERLOCK_FLAGS,
            field_value(1, NVC67E_SET_INTERLOCK_FLAGS_INTERLOCK_WITH_CORE_FIELD),
        ), // clc67e.h:325
        (NVC67E_SET_WINDOW_INTERLOCK_FLAGS, 0),
        (
            NVC67E_UPDATE,
            field_value(
                NVC67E_UPDATE_RELEASE_ELV_TRUE,
                NVC67E_UPDATE_RELEASE_ELV_FIELD,
            ),
        ),
    ];
    write_methods(&mut window, methods);

    let mut core = [0u32; FLIP_CORE_DWORDS];
    write_methods(
        &mut core,
        [
            (NVC67D_SET_INTERLOCK_FLAGS, 0),
            (
                NVC67D_SET_WINDOW_INTERLOCK_FLAGS,
                field_value(
                    1,
                    (
                        NVC67D_SET_WINDOW_INTERLOCK_FLAGS_INTERLOCK_WITH_WINDOW0_FIELD.0
                            + request.window,
                        NVC67D_SET_WINDOW_INTERLOCK_FLAGS_INTERLOCK_WITH_WINDOW0_FIELD.1
                            + request.window,
                    ),
                ),
            ),
            (
                NVC67D_UPDATE,
                field_value(
                    NVC67D_UPDATE_RELEASE_ELV_TRUE,
                    NVC67D_UPDATE_RELEASE_ELV_FIELD,
                ),
            ),
        ],
    );
    Ok(WindowFlipStream { core, window })
}

/// Build the C67A per-head cursor-channel hotspot update documented by the
/// open header and Nouveau's C37A cursor implementation. Cursor image address,
/// format, and size are programmed by the C67D head methods separately.
pub fn build_cursor_hotspot_stream(x: u16, y: u16) -> [u32; CURSOR_CHANNEL_DWORDS] {
    [
        evo_core::header(NVC67A_SET_CURSOR_HOT_SPOT_POINT_OUT),
        field_value(u32::from(x), NVC67A_SET_CURSOR_HOT_SPOT_POINT_OUT_X_FIELD)
            | field_value(u32::from(y), NVC67A_SET_CURSOR_HOT_SPOT_POINT_OUT_Y_FIELD),
        evo_core::header(NVC67A_UPDATE),
        field_value(
            NVC67A_UPDATE_RELEASE_ELV_TRUE,
            NVC67A_UPDATE_RELEASE_ELV_FIELD,
        ),
    ]
}

/// Caller-supplied runtime inputs that have crossed the RM/allocator boundary.
/// The handle map must describe descriptors actually bound in display RAMHT;
/// this API never allocates or fabricates those resources.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimeRequest<'a> {
    pub edid: &'a [u8],
    pub mode: FirstDpMode,
    pub route: Route,
    pub trained_link: TrainedDpLink,
    pub surface: IsoProgram,
    pub handle_map: super::evo_ctxdma_model::Gate5HandleMap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeRequestError {
    Mode(FirstModeError),
    ModeMismatch,
    HandleMap(super::evo_ctxdma_model::HandleMapError),
    RouteMismatch,
    Encode(BuildError),
}

/// Output metadata for an encoded request and its caller-driven UPDATE
/// completion sequencer. Method buffers remain caller-owned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimePlan {
    pub owner_dwords: usize,
    pub updates: super::evo_update_sequence::UpdateSequence,
}

/// Validate real resource descriptors, encode the method stream, and create
/// the UPDATE sequencer from the same route ownership. On any error the output
/// slices remain untouched.
pub fn encode_runtime_request(
    request: &RuntimeRequest<'_>,
    supervisor: super::evo_update_sequence::SupervisorBackend,
    owner: &mut [u32],
    core: &mut [u32],
    window: &mut [u32],
) -> Result<RuntimePlan, RuntimeRequestError> {
    let selected = FirstDpMode::from_edid(request.edid, request.trained_link)
        .map_err(RuntimeRequestError::Mode)?;
    if selected != request.mode {
        return Err(RuntimeRequestError::ModeMismatch);
    }
    super::evo_ctxdma_model::verify_gate5_handle_map(&request.handle_map)
        .map_err(RuntimeRequestError::HandleMap)?;
    if request.route.window as u32 != request.handle_map.window_instance
        || request.surface.ctx_dma != request.handle_map.iso.handle
    {
        return Err(RuntimeRequestError::RouteMismatch);
    }

    let config = FirstModeset {
        route: request.route,
        trained_link: request.trained_link,
        surface: request.surface,
        surface_dma: request.handle_map.iso,
        core_notifier: NotifierSlot {
            dma: request.handle_map.core_sync,
            record_index: request.handle_map.core_record,
        },
        window_notifier: NotifierSlot {
            dma: request.handle_map.window_sync,
            record_index: request.handle_map.window_record,
        },
    };
    let owner_dwords = encode_1080p60(&config, request.edid, owner, core, window)
        .map_err(RuntimeRequestError::Encode)?;
    Ok(RuntimePlan {
        owner_dwords,
        updates: super::evo_update_sequence::UpdateSequence::new(
            request.route.window_ownership,
            supervisor,
        ),
    })
}

fn valid_notifier_binding(slot: NotifierSlot) -> bool {
    let dma = slot.dma;
    let Some(offset) = u64::from(slot.record_index).checked_mul(16) else {
        return false;
    };
    let Some(record_start) = dma.start.checked_add(offset) else {
        return false;
    };
    let Some(record_end) = record_start.checked_add(15) else {
        return false;
    };
    dma.handle != 0
        && dma.target == DMA_TARGET_VRAM
        && dma.access == DMA_ACCESS_RDWR
        && record_start >= dma.start
        && record_end <= dma.limit
}

fn surface_fits_dma(surface: IsoProgram, dma: IsoCtxDma, height: u16) -> bool {
    let Some(offset) = u64::from(surface.offset_units).checked_mul(256) else {
        return false;
    };
    let Some(pitch) = u64::from(surface.pitch_units).checked_mul(64) else {
        return false;
    };
    let Some(bytes) = pitch.checked_mul(u64::from(height)) else {
        return false;
    };
    let Some(start) = dma.start.checked_add(offset) else {
        return false;
    };
    let Some(end) = start.checked_add(bytes.saturating_sub(1)) else {
        return false;
    };
    bytes != 0 && start >= dma.start && end <= dma.limit
}

fn encode_owner(config: &FirstModeset, out: &mut [u32; OWNER_DWORDS]) {
    let route = config.route;
    let (body, update) = out.split_at_mut(2);
    write_methods(
        body,
        [(
            NVC67D_WINDOW_SET_CONTROL + WINDOW_STRIDE * u32::from(route.window),
            u32::from(route.head),
        )],
    );
    core_update(update, config.core_notifier, 0);
}

fn encode_core(config: &FirstModeset, mode: FirstDpMode, out: &mut [u32; CORE_DWORDS]) {
    let t = mode.timing;
    let route = config.route;
    let head = u32::from(route.head);
    let sor = u32::from(route.sor);
    let window = u32::from(route.window);
    let head_method = |base| base + HEAD_STRIDE * head;
    let window_method = |base| base + WINDOW_STRIDE * window;
    let protocol = match route.protocol {
        DpProtocol::A => NVC67D_SOR_SET_CONTROL_PROTOCOL_DP_A,
        DpProtocol::B => NVC67D_SOR_SET_CONTROL_PROTOCOL_DP_B,
    };
    // clc67d.h:505–564, complete raster CRC, 24bpp RGB, no external packet window.
    let control_or = 1
        | (u32::from(mode.hsync_negative) << 2)
        | (u32::from(mode.vsync_negative) << 3)
        | (4 << 4)
        | (0x3f << 26);
    let pclk_hz = t.pixel_clock_khz * 1000;
    let size = xy(t.active_width, t.active_height);
    let leading = t.v_blank_end + 1;
    let trailing = t.total_height - leading - t.active_height;
    // nvkms-types.h:258; nvkms-evo3.h:298–315 (1:1 and Ampere fetch margin).
    let unity_scale = xy(1 << 10, 1 << 10);
    let max_fetch = u32::from(t.active_width) + 14 + 8;

    let (body, update) = out.split_at_mut(CORE_MODE_METHODS * 2);
    write_methods::<CORE_MODE_METHODS>(
        body,
        [
            (
                NVC67D_SOR_SET_CONTROL + SOR_STRIDE * sor,
                (protocol << 8) | (1 << head),
            ),
            (head_method(NVC67D_HEAD_SET_DISPLAY_ID), route.display_id),
            (
                head_method(NVC67D_HEAD_SET_CONTROL_OUTPUT_RESOURCE),
                control_or,
            ),
            (head_method(NVC67D_HEAD_SET_OVERSCAN_COLOR), 0),
            (
                head_method(NVC67D_HEAD_SET_RASTER_SIZE),
                xy(t.total_width, t.total_height),
            ),
            (
                head_method(NVC67D_HEAD_SET_RASTER_SYNC_END),
                xy(t.h_sync_end, t.v_sync_end),
            ),
            (
                head_method(NVC67D_HEAD_SET_RASTER_BLANK_END),
                xy(t.h_blank_end, t.v_blank_end),
            ),
            (
                head_method(NVC67D_HEAD_SET_RASTER_BLANK_START),
                xy(t.h_blank_start, t.v_blank_start),
            ),
            (
                head_method(NVC67D_HEAD_SET_MIN_FRAME_IDLE),
                xy(leading, trailing),
            ),
            (head_method(NVC67D_HEAD_SET_PIXEL_CLOCK_FREQUENCY), pclk_hz),
            (head_method(NVC67D_HEAD_SET_PIXEL_CLOCK_CONFIGURATION), 0),
            (
                head_method(NVC67D_HEAD_SET_PIXEL_CLOCK_FREQUENCY_MAX),
                pclk_hz,
            ),
            (head_method(NVC67D_HEAD_SET_RASTER_HBLANK_DELAY), 0),
            (head_method(NVC67D_HEAD_SET_CONTROL), 0),
            (head_method(NVC67D_HEAD_SET_PROCAMP), 0),
            (head_method(NVC67D_HEAD_SET_OCSC0CONTROL), 0),
            (head_method(NVC67D_HEAD_SET_CONTEXT_DMA_OLUT), 0),
            (head_method(NVC67D_HEAD_SET_OCSC1CONTROL), 0),
            (head_method(NVC67D_HEAD_SET_DITHER_CONTROL), 0),
            (head_method(NVC67D_HEAD_SET_CONTROL_OUTPUT_SCALER), 0x11),
            (head_method(NVC67D_HEAD_SET_VIEWPORT_POINT_IN), 0),
            (head_method(NVC67D_HEAD_SET_VIEWPORT_SIZE_IN), size),
            (head_method(NVC67D_HEAD_SET_VIEWPORT_POINT_OUT_ADJUST), 0),
            (head_method(NVC67D_HEAD_SET_VIEWPORT_SIZE_OUT), size),
            (
                head_method(NVC67D_HEAD_SET_MAX_OUTPUT_SCALE_FACTOR),
                unity_scale,
            ),
            (head_method(NVC67D_HEAD_SET_HEAD_USAGE_BOUNDS), 1 << 12),
            (
                window_method(NVC67D_WINDOW_SET_WINDOW_FORMAT_USAGE_BOUNDS),
                1 << 2,
            ),
            (
                window_method(NVC67D_WINDOW_SET_MAX_INPUT_SCALE_FACTOR),
                unity_scale,
            ),
            (
                window_method(NVC67D_WINDOW_SET_WINDOW_USAGE_BOUNDS),
                (1 << 20) | max_fetch,
            ),
        ],
    );
    core_update(update, config.core_notifier, 1 << window);
}

fn core_update(out: &mut [u32], slot: NotifierSlot, window_mask: u32) {
    let (notify, update) = out.split_at_mut(4);
    write_methods(
        notify,
        [
            (NVC67D_SET_CONTEXT_DMA_NOTIFIER, slot.dma.handle),
            (NVC67D_SET_NOTIFIER_CONTROL, core_notifier_control(slot)),
        ],
    );
    let (masks, tail) = update.split_at_mut(4);
    write_interlock(masks, evo_core::interlock(Generation::Ampere, window_mask));
    write_methods(
        tail,
        [(NVC67D_UPDATE, evo_core::release_elv(Generation::Ampere))],
    );
}

fn encode_window(
    config: &FirstModeset,
    mode: FirstDpMode,
    interlock: [u32; 4],
    out: &mut [u32; WINDOW_DWORDS],
) {
    let size = xy(mode.timing.active_width, mode.timing.active_height);
    let surface = config.surface;
    let notifier = config.window_notifier;
    let (image, rest) = out.split_at_mut(WINDOW_IMAGE_METHODS * 2);
    write_methods::<WINDOW_IMAGE_METHODS>(
        image,
        [
            (NVC67E_SET_SCAN_DIRECTION, 0),
            (NVC67E_SET_CONTEXT_DMA_NOTIFIER, notifier.dma.handle),
            (
                NVC67E_SET_NOTIFIER_CONTROL,
                u32::from(notifier.record_index) << 4,
            ),
            (NVC67E_SET_PRESENT_CONTROL, 1),
            (NVC67E_SET_SIZE, size),
            (NVC67E_SET_STORAGE, 0),
            (NVC67E_SET_PARAMS, surface.format),
            (NVC67E_SET_PLANAR_STORAGE, surface.pitch_units),
            (NVC67E_SET_CONTEXT_DMA_ISO, surface.ctx_dma),
            (NVC67E_SET_OFFSET, surface.offset_units),
            (NVC67E_SET_POINT_IN, 0),
            (NVC67E_SET_SIZE_IN, size),
            (NVC67E_SET_SIZE_OUT, size),
        ],
    );
    let (fmt, rest) = rest.split_at_mut(WINDOW_FMT_METHODS * 2);
    // nvkms-evo3.c:109–116,1322–1347. Identity 3×4 S5.16 FMT.
    for (index, pair) in fmt.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let coefficient = u32::from(matches!(index, 0 | 5 | 10)) << 16;
        write_methods(
            pair,
            [(
                NVC67E_SET_FMT_COEFFICIENT_C00 + index as u32 * 4,
                coefficient,
            )],
        );
    }

    let (controls, update) = rest.split_at_mut(WINDOW_CONTROL_METHODS * 2);
    write_methods::<WINDOW_CONTROL_METHODS>(
        controls,
        [
            (NVC67E_SET_CONTROL_INPUT_SCALER, 0x11),
            (NVC67E_SET_CSC11CONTROL, 0),
            (NVC67E_SET_CONTEXT_DMA_ILUT, 0),
            (NVC67E_SET_COMPOSITION_CONTROL, 1 << 16),
            (NVC67E_SET_CONTEXT_DMA_ACQ_SEMAPHORE, 0),
            (NVC67E_SET_CONTEXT_DMA_SEMAPHORE, 0),
        ],
    );
    let (masks, tail) = update.split_at_mut(4);
    write_interlock(masks, interlock);
    write_methods(tail, [(NVC67E_UPDATE, evo_window::release_elv(false))]);
}

fn xy(x: u16, y: u16) -> u32 {
    u32::from(x) | (u32::from(y) << 16)
}

const fn field_value(value: u32, range: (u8, u8)) -> u32 {
    let (msb, lsb) = range;
    (value << lsb) & ((u32::MAX >> (31 - (msb - lsb))) << lsb)
}

fn core_notifier_control(slot: NotifierSlot) -> u32 {
    // clc67d.h:128–135. NVKMS sync requests WRITE_AWAKEN (bit 0).
    // Offset at 11:4 and NOTIFY_ENABLE at bit 12.
    (1 << 12) | (u32::from(slot.record_index) << 4) | 1
}

/// Core-only notifier cleanup methods. Publish with a raw kickoff after
/// the synchronous Core completion, without appending another UPDATE.
pub const fn clear_core_notifier() -> [u32; 4] {
    [
        evo_core::header(NVC67D_SET_CONTEXT_DMA_NOTIFIER),
        0,
        evo_core::header(NVC67D_SET_NOTIFIER_CONTROL),
        0,
    ]
}

fn write_methods<const N: usize>(out: &mut [u32], methods: [(u32, u32); N]) {
    for (pair, (method, value)) in out.as_chunks_mut::<2>().0.iter_mut().zip(methods) {
        *pair = [evo_core::header(method), value];
    }
}

fn write_interlock(out: &mut [u32], words: [u32; 4]) {
    for (slot, word) in out.iter_mut().zip(words) {
        *slot = word;
    }
}

/// Extract the emitted `SET_PARAMS_FORMAT_*` code from a built flip
/// stream: scans the window batch's (header, value) pairs for the
/// `SET_PARAMS` header and returns the format field (bits 7:0) of
/// its value word. `None` when no SET_PARAMS pair is present. The
/// C4 seat validates this emitted word against the registration
/// format (via `nv_params_format`) before any push (item (e)).
pub fn flip_stream_set_params_format(stream: &WindowFlipStream) -> Option<u32> {
    for [header, value] in stream.window.as_chunks::<2>().0.iter() {
        if *header == evo_core::header(NVC67E_SET_PARAMS) {
            // FORMAT_FIELD is (7, 0): the code occupies bits 7:0.
            return Some(value & 0xff);
        }
    }
    None
}

/// Decode synchronized snapshots from the freshly armed final UPDATE slots.
/// A false result means at least one channel still has a pending update.
pub fn updates_finished(core: &[u32], window: &[u32]) -> Result<bool, NotifierError> {
    let core = evo_notifier::decode_notifier(NotifierClass::C67dCore, core)?;
    let window = evo_notifier::decode_notifier(NotifierClass::C67eWindow, window)?;
    Ok(core.status == NotifierStatus::Finished && window.status == NotifierStatus::Finished)
}

#[cfg(test)]
#[path = "evo_method_stream/tests.rs"]
mod tests;
