//! Host-testable D3D11 device logic.
//!
//! DDI entry points in `device` only marshal pointers. Numeric format-support bits are the
//! published API `D3D10_FORMAT_SUPPORT` values. The DDI page lists a shorter set at different
//! positions, so `FormatSupport::ddi_encoding_unverified` covers the whole mask.
//!
//! Capability rows come from
//! <https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/format-support-for-direct3d-11-0-feature-level-hardware>.
//! Only rows marked required on that page are set. Optional rows are left clear.
//! Typed-UAV and video-processor bits are omitted: their `D3D11_FORMAT_SUPPORT` positions were
//! not taken from a fetched page (**UNVERIFIED** encoding, not a claim that the capability is absent).
//! The honest-empty video-processor caps model lives in `crate::video_processor` (impl24) and its
//! pure stream validator lives in core `gpu::video_processor_model` (W6); video-processor format
//! bits stay clear here until a real execution path exists (caps-last rule).

use crate::abi::{DXGI_ERROR_UNSUPPORTED, E_INVALIDARG, S_OK};

/// API `D3D10_FORMAT_SUPPORT` bits.
/// <https://learn.microsoft.com/en-us/windows/win32/api/d3d10/ne-d3d10-d3d10_format_support>
pub const FORMAT_BUFFER: u32 = 0x1;
pub const FORMAT_IA_VERTEX_BUFFER: u32 = 0x2;
pub const FORMAT_IA_INDEX_BUFFER: u32 = 0x4;
pub const FORMAT_SO_BUFFER: u32 = 0x8;
pub const FORMAT_TEXTURE1D: u32 = 0x10;
pub const FORMAT_TEXTURE2D: u32 = 0x20;
pub const FORMAT_TEXTURE3D: u32 = 0x40;
pub const FORMAT_TEXTURECUBE: u32 = 0x80;
pub const FORMAT_SHADER_LOAD: u32 = 0x100;
pub const FORMAT_SHADER_SAMPLE: u32 = 0x200;
pub const FORMAT_SHADER_SAMPLE_COMPARISON: u32 = 0x400;
pub const FORMAT_MIP: u32 = 0x1000;
pub const FORMAT_MIP_AUTOGEN: u32 = 0x2000;
pub const FORMAT_RENDER_TARGET: u32 = 0x4000;
pub const FORMAT_BLENDABLE: u32 = 0x8000;
pub const FORMAT_DEPTH_STENCIL: u32 = 0x1_0000;
pub const FORMAT_CPU_LOCKABLE: u32 = 0x2_0000;
pub const FORMAT_MULTISAMPLE_RESOLVE: u32 = 0x4_0000;
pub const FORMAT_DISPLAY: u32 = 0x8_0000;
pub const FORMAT_CAST_WITHIN_BIT_LAYOUT: u32 = 0x10_0000;
pub const FORMAT_MULTISAMPLE_RENDERTARGET: u32 = 0x20_0000;
pub const FORMAT_MULTISAMPLE_LOAD: u32 = 0x40_0000;
pub const FORMAT_SHADER_GATHER: u32 = 0x80_0000;
pub const FORMAT_BACK_BUFFER_CAST: u32 = 0x100_0000;

/// `D3D11_BIND_FLAG` values.
/// <https://learn.microsoft.com/en-us/windows/win32/api/d3d11/ne-d3d11-d3d11_bind_flag>
pub const BIND_VERTEX_BUFFER: u32 = 0x1;
pub const BIND_INDEX_BUFFER: u32 = 0x2;
pub const BIND_CONSTANT_BUFFER: u32 = 0x4;
pub const BIND_SHADER_RESOURCE: u32 = 0x8;
pub const BIND_STREAM_OUTPUT: u32 = 0x10;
pub const BIND_RENDER_TARGET: u32 = 0x20;
pub const BIND_DEPTH_STENCIL: u32 = 0x40;
pub const BIND_UNORDERED_ACCESS: u32 = 0x80;
const BIND_KNOWN: u32 = 0xff;
const BIND_BUFFER_ONLY: u32 =
    BIND_VERTEX_BUFFER | BIND_INDEX_BUFFER | BIND_CONSTANT_BUFFER | BIND_STREAM_OUTPUT;

/// Feature level 11_0 limits.
/// <https://learn.microsoft.com/en-us/windows/win32/direct3d11/overviews-direct3d-11-resources-limits>
pub const MAX_TEXTURE_2D: u32 = 16_384;
pub const MAX_TEXTURE_3D: u32 = 2_048;
pub const MAX_TEXTURE_ARRAY: u32 = 2_048;
pub const MAX_CUBE_ARRAY: u32 = 2_046;
pub const MAX_CONSTANT_BUFFER_ELEMENTS: u32 = 4_096;
const CONSTANT_BUFFER_ELEMENT_BYTES: u32 = 16;
/// Guaranteed resource-size term on that page (`D3D11_REQ_RESOURCE_SIZE_IN_MEGABYTES_EXPRESSION_A_TERM`).
pub const MAX_GUARANTEED_RESOURCE_BYTES: u32 = 128 * 1024 * 1024;

/// Highest `DXGI_FORMAT` value covered by the FL 11_0 format page through `BC7_UNORM_SRGB`.
/// Values above this are treated as not existing. Later enumerators (video, sampler feedback)
/// are **UNVERIFIED** and currently take the same path.
const LAST_NUMBERED_FORMAT: u32 = 99;

const SAMPLED_COLOR: u32 = FORMAT_SHADER_LOAD
    | FORMAT_SHADER_SAMPLE
    | FORMAT_SHADER_GATHER
    | FORMAT_MIP
    | FORMAT_CPU_LOCKABLE
    | FORMAT_CAST_WITHIN_BIT_LAYOUT;
const COLOR_TARGET: u32 = FORMAT_RENDER_TARGET
    | FORMAT_BLENDABLE
    | FORMAT_MIP_AUTOGEN
    | FORMAT_MULTISAMPLE_RESOLVE
    | FORMAT_MULTISAMPLE_RENDERTARGET
    | FORMAT_MULTISAMPLE_LOAD;
const TEX_ALL: u32 = FORMAT_TEXTURE1D | FORMAT_TEXTURE2D | FORMAT_TEXTURE3D | FORMAT_TEXTURECUBE;

/// Buffer + all texture kinds + sampled color target + display + back-buffer cast.
const RGBA_DISPLAY: u32 = FORMAT_BUFFER
    | FORMAT_IA_VERTEX_BUFFER
    | TEX_ALL
    | SAMPLED_COLOR
    | COLOR_TARGET
    | FORMAT_DISPLAY
    | FORMAT_BACK_BUFFER_CAST;
/// sRGB display formats cannot be buffers.
const RGBA_DISPLAY_SRGB: u32 = RGBA_DISPLAY & !(FORMAT_BUFFER | FORMAT_IA_VERTEX_BUFFER);
/// `R16G16B16A16_FLOAT`: display, no back-buffer cast.
const FLOAT16_DISPLAY: u32 = RGBA_DISPLAY & !FORMAT_BACK_BUFFER_CAST;
/// `R8` / `R8G8`: renderable, not a scan-out format.
const SAMPLED_RT_NO_DISPLAY: u32 =
    (RGBA_DISPLAY & !(FORMAT_DISPLAY | FORMAT_BACK_BUFFER_CAST)) | FORMAT_BUFFER;
const R32_FLOAT: u32 = FORMAT_BUFFER
    | FORMAT_IA_VERTEX_BUFFER
    | FORMAT_SO_BUFFER
    | TEX_ALL
    | SAMPLED_COLOR
    | FORMAT_SHADER_SAMPLE_COMPARISON
    | COLOR_TARGET;
const DEPTH: u32 = FORMAT_TEXTURE1D
    | FORMAT_TEXTURE2D
    | FORMAT_TEXTURECUBE
    | FORMAT_MIP
    | FORMAT_DEPTH_STENCIL
    | FORMAT_CPU_LOCKABLE
    | FORMAT_MULTISAMPLE_RENDERTARGET
    | FORMAT_CAST_WITHIN_BIT_LAYOUT;
const BC: u32 = FORMAT_TEXTURE2D | FORMAT_TEXTURE3D | FORMAT_TEXTURECUBE | SAMPLED_COLOR;

#[repr(C, align(16))]
struct DevicePrivate {
    _interface: u32,
    _version: u32,
    _flags: u32,
    _pad: u32,
}

#[repr(C, align(16))]
struct ResourcePrivate {
    _format: u32,
    _kind: u32,
    _width: u32,
    _height: u32,
    _depth_or_array: u32,
    _mip_levels: u32,
    _bind_flags: u32,
    _sample_count: u32,
}

#[repr(C, align(16))]
struct ViewPrivate {
    _format: u32,
    _kind: u32,
    _pad: u64,
}

#[repr(C, align(16))]
struct ShaderPrivate {
    _bytecode_bytes: u32,
    _kind: u32,
    _pad: u64,
}

#[repr(C, align(16))]
struct StreamOutShaderPrivate {
    _shader: ShaderPrivate,
    _rasterized_stream: u32,
    _pad: [u32; 3],
}

#[repr(C, align(16))]
struct StatePrivate {
    _kind: u32,
    _pad: [u32; 3],
}

pub fn device_private_bytes() -> usize {
    core::mem::size_of::<DevicePrivate>()
}
pub fn resource_private_bytes() -> usize {
    core::mem::size_of::<ResourcePrivate>()
}
pub fn opened_resource_private_bytes() -> usize {
    resource_private_bytes()
}
pub fn shader_resource_view_private_bytes() -> usize {
    core::mem::size_of::<ViewPrivate>()
}
pub fn render_target_view_private_bytes() -> usize {
    core::mem::size_of::<ViewPrivate>()
}
pub fn depth_stencil_view_private_bytes() -> usize {
    core::mem::size_of::<ViewPrivate>()
}
pub fn unordered_access_view_private_bytes() -> usize {
    core::mem::size_of::<ViewPrivate>()
}
pub fn element_layout_private_bytes() -> usize {
    core::mem::size_of::<StatePrivate>()
}
pub fn blend_state_private_bytes() -> usize {
    core::mem::size_of::<StatePrivate>()
}
pub fn depth_stencil_state_private_bytes() -> usize {
    core::mem::size_of::<StatePrivate>()
}
pub fn rasterizer_state_private_bytes() -> usize {
    core::mem::size_of::<StatePrivate>()
}
pub fn sampler_private_bytes() -> usize {
    core::mem::size_of::<StatePrivate>()
}
pub fn query_private_bytes() -> usize {
    core::mem::size_of::<StatePrivate>()
}
pub fn shader_private_bytes() -> usize {
    core::mem::size_of::<ShaderPrivate>()
}
pub fn tessellation_shader_private_bytes() -> usize {
    shader_private_bytes()
}
pub fn geometry_shader_stream_out_private_bytes() -> usize {
    core::mem::size_of::<StreamOutShaderPrivate>()
}
pub fn deferred_context_private_bytes() -> usize {
    core::mem::size_of::<StatePrivate>()
}
pub fn command_list_private_bytes() -> usize {
    core::mem::size_of::<StatePrivate>()
}

pub fn private_object_bytes() -> [usize; 18] {
    [
        device_private_bytes(),
        resource_private_bytes(),
        opened_resource_private_bytes(),
        shader_resource_view_private_bytes(),
        render_target_view_private_bytes(),
        depth_stencil_view_private_bytes(),
        unordered_access_view_private_bytes(),
        element_layout_private_bytes(),
        blend_state_private_bytes(),
        depth_stencil_state_private_bytes(),
        rasterizer_state_private_bytes(),
        sampler_private_bytes(),
        query_private_bytes(),
        shader_private_bytes(),
        tessellation_shader_private_bytes(),
        geometry_shader_stream_out_private_bytes(),
        deferred_context_private_bytes(),
        command_list_private_bytes(),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FormatSupport {
    pub mask: u32,
    /// Every bit in `mask`. The DDI `CheckFormatSupport` page numbers those capabilities
    /// differently (`SHADER_SAMPLE = 0x1`, and it has no texture or display bit).
    /// <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3d10umddi/nc-d3d10umddi-pfnd3d10ddi_checkformatsupport>
    pub ddi_encoding_unverified: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormatQuery {
    Supported(FormatSupport),
    /// The number is inside `1..=99` and this UMD does not advertise it.
    /// That is not a claim that feature level 11_0 forbids the format.
    Unsupported,
    DoesNotExist,
}

pub fn query_format(format: u32) -> FormatQuery {
    if format == 0 || format > LAST_NUMBERED_FORMAT {
        return FormatQuery::DoesNotExist;
    }
    match required_mask(format) {
        Some(mask) => FormatQuery::Supported(FormatSupport {
            mask,
            ddi_encoding_unverified: mask,
        }),
        None => FormatQuery::Unsupported,
    }
}

fn required_mask(format: u32) -> Option<u32> {
    Some(match format {
        28 | 87 | 24 => RGBA_DISPLAY,
        29 | 91 => RGBA_DISPLAY_SRGB,
        10 => FLOAT16_DISPLAY,
        49 | 61 => SAMPLED_RT_NO_DISPLAY,
        41 => R32_FLOAT,
        40 | 45 => DEPTH,
        71 | 72 | 74 | 75 | 77 | 78 | 80 | 81 | 83 | 84 | 95 | 96 | 98 | 99 => BC,
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MsaaQuery {
    Levels(u32),
    FormatDoesNotExist,
}

/// Sample-count rules from the public `CheckMultisampleQualityLevels` page: count 1 always
/// yields 1; 0 or greater than 32 yields 0; a count the device does not support with
/// multisampling yields 0. <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3d10umddi/nc-d3d10umddi-pfnd3d10ddi_checkmultisamplequalitylevels>
///
/// Counts above 1 yield 0 here even for render-target formats: this UMD creates no
/// resources at all (`CreateResource` returns `E_NOTIMPL`), so it cannot instantiate any
/// multisampled resource. Advertising a quality level at 4x/8x would claim MSAA the
/// driver does not have. The earlier FL 11_0 required-row answers (4x/8x → 1) were
/// exactly that overclaim and are withdrawn.
pub fn multisample_quality_levels(format: u32, sample_count: u32) -> MsaaQuery {
    if format == 0 || format > LAST_NUMBERED_FORMAT {
        return MsaaQuery::FormatDoesNotExist;
    }
    if sample_count == 1 {
        return MsaaQuery::Levels(1);
    }
    MsaaQuery::Levels(0)
}

/// Published field order of `D3D10DDI_COUNTER_INFO`. The byte layout is **UNVERIFIED**
/// (not in the clang record dump in `docs/UMD_D3D11_CONTRACT.md` section 6).
/// `num_detectable_parallel_units = 0` is **UNVERIFIED**; it means this UMD advertises no counter units.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CounterInfo {
    pub last_device_dependent_counter: u32,
    pub num_simultaneous_counters: u32,
    pub num_detectable_parallel_units: u8,
}

pub fn counter_info() -> CounterInfo {
    CounterInfo {
        last_device_dependent_counter: 0,
        num_simultaneous_counters: 0,
        num_detectable_parallel_units: 0,
    }
}

/// No device-dependent counters. `CheckCounter` may return unsupported.
/// <https://learn.microsoft.com/en-us/windows-hardware/drivers/display/handling-errors>
pub fn check_counter_hresult() -> i32 {
    DXGI_ERROR_UNSUPPORTED
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceDimension {
    Buffer,
    Texture1D,
    Texture2D,
    Texture3D,
    TextureCube,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceDesc {
    pub dimension: ResourceDimension,
    pub format: u32,
    pub width: u32,
    pub height: u32,
    pub depth_or_array: u32,
    pub mip_levels: u32,
    pub bind_flags: u32,
    pub sample_count: u32,
}

/// Validate a resource description.
///
/// `E_INVALIDARG` is an illegal shape: zero size, past the feature-level limit, a bad mip count,
/// sample count 0 or above 32, or bind flags that cannot combine.
/// `DXGI_ERROR_UNSUPPORTED` is a legal shape whose format does not have the required capability.
///
/// Dimensions: <https://learn.microsoft.com/en-us/windows/win32/direct3d11/overviews-direct3d-11-resources-limits>
/// and <https://learn.microsoft.com/en-us/windows/win32/api/d3d11/ns-d3d11-d3d11_texture2d_desc>
/// (`MipLevels` 0 means a full chain; multisampled textures use one mip).
///
/// `CreateResource` remarks say the runtime already rejects illegal combinations and that the
/// driver may report `DXGI_DDI_ERR_UNSUPPORTED`. Returning `E_INVALIDARG` from the driver for a
/// shape the runtime should have rejected is **UNVERIFIED** as a DDI status (the remarks call
/// other driver errors critical). The split below matches the API categories the ticket asks for.
/// <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3d10umddi/nc-d3d10umddi-pfnd3d11ddi_createresource>
/// Published `D3D10DDIRESOURCE_TYPE` values. The P1-26 probe did not print the enum,
/// so these numbers are **UNVERIFIED** against that run.
/// <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3d10umddi/ne-d3d10umddi-d3d10ddiresource_type>
pub const DDI_RESOURCE_BUFFER: u32 = 1;
pub const DDI_RESOURCE_TEXTURE1D: u32 = 2;
pub const DDI_RESOURCE_TEXTURE2D: u32 = 3;
pub const DDI_RESOURCE_TEXTURE3D: u32 = 4;
pub const DDI_RESOURCE_TEXTURECUBE: u32 = 5;

/// Bits 0..6 of `D3D10_DDI_RESOURCE_BIND_FLAG` match `D3D11_BIND_FLAG` through depth-stencil.
/// Bit `0x80` is the published `D3D10_DDI_BIND_PRESENT`, which is API UAV's bit.
/// Neither value was printed by the probe.
pub const DDI_BIND_PIPELINE_MASK: u32 = 0x7f;
pub const DDI_BIND_PRESENT: u32 = 0x80;

/// Fields of `D3D11DDIARG_CREATERESOURCE` that this UMD can read.
/// Texel width and height live in `D3D10DDI_MIPINFO`, which was not measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreateResourceHeader {
    pub dimension: u32,
    pub format: u32,
    pub bind_flags: u32,
    pub mip_levels: u32,
    pub array_size: u32,
    pub sample_count: u32,
    pub mip_info_present: bool,
}

/// Validate a parsed create-resource header, then the caller still has to create the object.
///
/// `pMipInfoList == null` is `E_INVALIDARG`. Texel dimensions are not in the measured struct,
/// so format, bind, sample count, and array shape are checked as if the texture were the
/// largest legal size for its dimension. A 1x1 texture with a long mip chain is therefore
/// not rejected. That gap is **UNVERIFIED** until `D3D10DDI_MIPINFO` is measured.
/// Buffer byte width is likewise unknown; a 256-byte stand-in is used, so an oversized
/// buffer is not rejected. `DDI_BIND_PRESENT` is stripped before the API bind check.
pub fn validate_create_resource_header(header: &CreateResourceHeader) -> i32 {
    if !header.mip_info_present {
        return E_INVALIDARG;
    }
    if header.dimension == DDI_RESOURCE_TEXTURE3D && header.array_size != 1 {
        return E_INVALIDARG;
    }
    if header.dimension == DDI_RESOURCE_BUFFER && header.array_size != 1 {
        return E_INVALIDARG;
    }
    let (dimension, width, height, depth) = match header.dimension {
        DDI_RESOURCE_BUFFER => (ResourceDimension::Buffer, 256, 1, 1),
        DDI_RESOURCE_TEXTURE1D => (
            ResourceDimension::Texture1D,
            MAX_TEXTURE_2D,
            1,
            header.array_size,
        ),
        DDI_RESOURCE_TEXTURE2D => (
            ResourceDimension::Texture2D,
            MAX_TEXTURE_2D,
            MAX_TEXTURE_2D,
            header.array_size,
        ),
        DDI_RESOURCE_TEXTURE3D => (
            ResourceDimension::Texture3D,
            MAX_TEXTURE_3D,
            MAX_TEXTURE_3D,
            MAX_TEXTURE_3D,
        ),
        DDI_RESOURCE_TEXTURECUBE => (
            ResourceDimension::TextureCube,
            MAX_TEXTURE_2D,
            MAX_TEXTURE_2D,
            header.array_size,
        ),
        _ => return E_INVALIDARG,
    };
    let mip_levels = if header.dimension == DDI_RESOURCE_BUFFER && header.mip_levels == 0 {
        1
    } else {
        header.mip_levels
    };
    validate_resource(&ResourceDesc {
        dimension,
        format: header.format,
        width,
        height,
        depth_or_array: depth,
        mip_levels,
        bind_flags: header.bind_flags & DDI_BIND_PIPELINE_MASK,
        sample_count: header.sample_count,
    })
}

pub fn validate_resource(desc: &ResourceDesc) -> i32 {
    if let Err(status) = check_shape(desc) {
        return status;
    }
    if desc.format == 0 {
        return if constant_buffer_only(desc) {
            S_OK
        } else {
            E_INVALIDARG
        };
    }
    if desc.format > LAST_NUMBERED_FORMAT {
        return E_INVALIDARG;
    }
    let Some(mask) = required_mask(desc.format) else {
        return DXGI_ERROR_UNSUPPORTED;
    };
    if let Err(status) = check_capabilities(desc, mask) {
        return status;
    }
    S_OK
}

fn constant_buffer_only(desc: &ResourceDesc) -> bool {
    desc.dimension == ResourceDimension::Buffer && desc.bind_flags == BIND_CONSTANT_BUFFER
}

fn check_shape(desc: &ResourceDesc) -> Result<(), i32> {
    if desc.bind_flags & !BIND_KNOWN != 0 {
        return Err(E_INVALIDARG);
    }
    if desc.bind_flags & BIND_RENDER_TARGET != 0 && desc.bind_flags & BIND_DEPTH_STENCIL != 0 {
        return Err(E_INVALIDARG);
    }
    if desc.sample_count == 0 || desc.sample_count > 32 {
        return Err(E_INVALIDARG);
    }
    match desc.dimension {
        ResourceDimension::Buffer => check_buffer_shape(desc),
        ResourceDimension::Texture1D => check_texture_1d_shape(desc),
        ResourceDimension::Texture2D => check_texture_2d_shape(desc),
        ResourceDimension::Texture3D => check_texture_3d_shape(desc),
        ResourceDimension::TextureCube => check_cube_shape(desc),
    }
}

fn check_buffer_shape(desc: &ResourceDesc) -> Result<(), i32> {
    if desc.bind_flags & (BIND_RENDER_TARGET | BIND_DEPTH_STENCIL) != 0 {
        return Err(E_INVALIDARG);
    }
    if desc.height != 1
        || desc.depth_or_array != 1
        || desc.mip_levels != 1
        || desc.sample_count != 1
    {
        return Err(E_INVALIDARG);
    }
    if desc.width == 0 || desc.width > MAX_GUARANTEED_RESOURCE_BYTES {
        return Err(E_INVALIDARG);
    }
    if desc.bind_flags & BIND_CONSTANT_BUFFER != 0 {
        let elements = desc.width / CONSTANT_BUFFER_ELEMENT_BYTES;
        if !desc.width.is_multiple_of(CONSTANT_BUFFER_ELEMENT_BYTES)
            || elements == 0
            || elements > MAX_CONSTANT_BUFFER_ELEMENTS
        {
            return Err(E_INVALIDARG);
        }
    }
    Ok(())
}

fn check_texture_1d_shape(desc: &ResourceDesc) -> Result<(), i32> {
    reject_buffer_binds(desc.bind_flags)?;
    if desc.sample_count != 1 || desc.height != 1 {
        return Err(E_INVALIDARG);
    }
    check_axis(desc.width, MAX_TEXTURE_2D)?;
    check_axis(desc.depth_or_array, MAX_TEXTURE_ARRAY)?;
    check_mips(desc, desc.width)
}

fn check_texture_2d_shape(desc: &ResourceDesc) -> Result<(), i32> {
    reject_buffer_binds(desc.bind_flags)?;
    check_axis(desc.width, MAX_TEXTURE_2D)?;
    check_axis(desc.height, MAX_TEXTURE_2D)?;
    check_axis(desc.depth_or_array, MAX_TEXTURE_ARRAY)?;
    let mips = resolved_mips(desc.mip_levels, desc.width.max(desc.height))?;
    if desc.sample_count > 1 && mips != 1 {
        return Err(E_INVALIDARG);
    }
    Ok(())
}

fn check_texture_3d_shape(desc: &ResourceDesc) -> Result<(), i32> {
    reject_buffer_binds(desc.bind_flags)?;
    if desc.sample_count != 1 {
        return Err(E_INVALIDARG);
    }
    check_axis(desc.width, MAX_TEXTURE_3D)?;
    check_axis(desc.height, MAX_TEXTURE_3D)?;
    check_axis(desc.depth_or_array, MAX_TEXTURE_3D)?;
    check_mips(desc, desc.width.max(desc.height).max(desc.depth_or_array))
}

fn check_cube_shape(desc: &ResourceDesc) -> Result<(), i32> {
    reject_buffer_binds(desc.bind_flags)?;
    // Multisampled cube maps are not a `D3D11_TEXTURE2D_DESC` cube case this layer accepts.
    // **UNVERIFIED** against a runtime trace.
    if desc.sample_count != 1 || desc.width != desc.height {
        return Err(E_INVALIDARG);
    }
    check_axis(desc.width, MAX_TEXTURE_2D)?;
    if desc.depth_or_array == 0
        || !desc.depth_or_array.is_multiple_of(6)
        || desc.depth_or_array > MAX_CUBE_ARRAY
    {
        return Err(E_INVALIDARG);
    }
    check_mips(desc, desc.width)
}

fn reject_buffer_binds(bind_flags: u32) -> Result<(), i32> {
    if bind_flags & BIND_BUFFER_ONLY != 0 {
        Err(E_INVALIDARG)
    } else {
        Ok(())
    }
}

fn check_axis(value: u32, max: u32) -> Result<(), i32> {
    if value == 0 || value > max {
        Err(E_INVALIDARG)
    } else {
        Ok(())
    }
}

fn check_mips(desc: &ResourceDesc, max_dim: u32) -> Result<(), i32> {
    resolved_mips(desc.mip_levels, max_dim).map(|_| ())
}

fn resolved_mips(requested: u32, max_dim: u32) -> Result<u32, i32> {
    let full = full_mip_count(max_dim);
    let mips = if requested == 0 { full } else { requested };
    if mips == 0 || mips > full {
        Err(E_INVALIDARG)
    } else {
        Ok(mips)
    }
}

fn full_mip_count(max_dim: u32) -> u32 {
    u32::BITS - max_dim.leading_zeros()
}

fn check_capabilities(desc: &ResourceDesc, mask: u32) -> Result<(), i32> {
    let dimension_bit = match desc.dimension {
        ResourceDimension::Buffer => FORMAT_BUFFER,
        ResourceDimension::Texture1D => FORMAT_TEXTURE1D,
        ResourceDimension::Texture2D => FORMAT_TEXTURE2D,
        ResourceDimension::Texture3D => FORMAT_TEXTURE3D,
        ResourceDimension::TextureCube => FORMAT_TEXTURECUBE,
    };
    if mask & dimension_bit == 0 {
        return Err(DXGI_ERROR_UNSUPPORTED);
    }
    if desc.bind_flags & BIND_VERTEX_BUFFER != 0 && mask & FORMAT_IA_VERTEX_BUFFER == 0 {
        return Err(DXGI_ERROR_UNSUPPORTED);
    }
    if desc.bind_flags & BIND_INDEX_BUFFER != 0 && mask & FORMAT_IA_INDEX_BUFFER == 0 {
        return Err(DXGI_ERROR_UNSUPPORTED);
    }
    if desc.bind_flags & BIND_STREAM_OUTPUT != 0 && mask & FORMAT_SO_BUFFER == 0 {
        return Err(DXGI_ERROR_UNSUPPORTED);
    }
    if desc.bind_flags & BIND_SHADER_RESOURCE != 0
        && mask & (FORMAT_SHADER_LOAD | FORMAT_SHADER_SAMPLE) == 0
    {
        return Err(DXGI_ERROR_UNSUPPORTED);
    }
    if desc.bind_flags & BIND_RENDER_TARGET != 0 && mask & FORMAT_RENDER_TARGET == 0 {
        return Err(DXGI_ERROR_UNSUPPORTED);
    }
    if desc.bind_flags & BIND_DEPTH_STENCIL != 0 && mask & FORMAT_DEPTH_STENCIL == 0 {
        return Err(DXGI_ERROR_UNSUPPORTED);
    }
    if desc.bind_flags & BIND_UNORDERED_ACCESS != 0 {
        return Err(DXGI_ERROR_UNSUPPORTED);
    }
    if desc.sample_count > 1 {
        match multisample_quality_levels(desc.format, desc.sample_count) {
            MsaaQuery::Levels(0) | MsaaQuery::FormatDoesNotExist => {
                return Err(DXGI_ERROR_UNSUPPORTED);
            }
            MsaaQuery::Levels(_) => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_sizes_are_nonzero_and_16_byte_aligned() {
        for bytes in private_object_bytes() {
            assert_ne!(bytes, 0);
            assert_eq!(bytes % 16, 0);
        }
        assert!(geometry_shader_stream_out_private_bytes() > shader_private_bytes());
        assert_eq!(opened_resource_private_bytes(), resource_private_bytes());
    }

    #[test]
    fn display_formats_carry_required_rows_and_mark_ddi_bits_unverified() {
        let bgra = match query_format(87) {
            FormatQuery::Supported(caps) => caps,
            other => panic!("expected support, got {other:?}"),
        };
        assert_eq!(bgra.ddi_encoding_unverified, bgra.mask);
        for bit in [
            FORMAT_TEXTURE2D,
            FORMAT_RENDER_TARGET,
            FORMAT_BLENDABLE,
            FORMAT_DISPLAY,
            FORMAT_BACK_BUFFER_CAST,
            FORMAT_MULTISAMPLE_RENDERTARGET,
        ] {
            assert_ne!(bgra.mask & bit, 0);
        }
        let srgb = match query_format(91) {
            FormatQuery::Supported(caps) => caps,
            other => panic!("expected support, got {other:?}"),
        };
        assert_eq!(srgb.mask & FORMAT_BUFFER, 0);
        assert_ne!(srgb.mask & FORMAT_DISPLAY, 0);
        let depth = match query_format(40) {
            FormatQuery::Supported(caps) => caps,
            other => panic!("expected support, got {other:?}"),
        };
        assert_ne!(depth.mask & FORMAT_DEPTH_STENCIL, 0);
        assert_eq!(
            depth.mask & (FORMAT_RENDER_TARGET | FORMAT_SHADER_SAMPLE | FORMAT_DISPLAY),
            0
        );
        let bc7 = match query_format(98) {
            FormatQuery::Supported(caps) => caps,
            other => panic!("expected support, got {other:?}"),
        };
        assert_ne!(bc7.mask & FORMAT_TEXTURE2D, 0);
        assert_eq!(
            bc7.mask & (FORMAT_TEXTURE1D | FORMAT_RENDER_TARGET | FORMAT_DISPLAY),
            0
        );
        let r8 = match query_format(61) {
            FormatQuery::Supported(caps) => caps,
            other => panic!("expected support, got {other:?}"),
        };
        assert_eq!(r8.mask & FORMAT_DISPLAY, 0);
        assert_ne!(r8.mask & FORMAT_RENDER_TARGET, 0);
    }

    #[test]
    fn unknown_format_numbers_are_split_from_unadvertised_formats() {
        assert_eq!(query_format(0), FormatQuery::DoesNotExist);
        assert_eq!(query_format(999), FormatQuery::DoesNotExist);
        assert_eq!(query_format(2), FormatQuery::Unsupported);
    }

    #[test]
    fn multisample_follows_sample_count_rules() {
        assert_eq!(multisample_quality_levels(87, 1), MsaaQuery::Levels(1));
        // No MSAA is advertised at any count above 1: this UMD cannot create a
        // multisampled resource, so 4x/8x must not report a quality level.
        assert_eq!(multisample_quality_levels(87, 4), MsaaQuery::Levels(0));
        assert_eq!(multisample_quality_levels(87, 8), MsaaQuery::Levels(0));
        assert_eq!(multisample_quality_levels(87, 2), MsaaQuery::Levels(0));
        assert_eq!(multisample_quality_levels(87, 0), MsaaQuery::Levels(0));
        assert_eq!(multisample_quality_levels(87, 33), MsaaQuery::Levels(0));
        assert_eq!(multisample_quality_levels(71, 1), MsaaQuery::Levels(1));
        assert_eq!(multisample_quality_levels(71, 4), MsaaQuery::Levels(0));
        assert_eq!(multisample_quality_levels(40, 8), MsaaQuery::Levels(0));
        assert_eq!(
            multisample_quality_levels(999, 1),
            MsaaQuery::FormatDoesNotExist
        );
    }

    #[test]
    fn counters_advertise_none() {
        assert_eq!(
            counter_info(),
            CounterInfo {
                last_device_dependent_counter: 0,
                num_simultaneous_counters: 0,
                num_detectable_parallel_units: 0,
            }
        );
        assert_eq!(core::mem::size_of::<CounterInfo>(), 12);
        assert_eq!(
            core::mem::offset_of!(CounterInfo, num_detectable_parallel_units),
            8
        );
        assert_eq!(check_counter_hresult(), DXGI_ERROR_UNSUPPORTED);
    }

    fn tex2d(
        format: u32,
        width: u32,
        height: u32,
        bind: u32,
        samples: u32,
        mips: u32,
    ) -> ResourceDesc {
        ResourceDesc {
            dimension: ResourceDimension::Texture2D,
            format,
            width,
            height,
            depth_or_array: 1,
            mip_levels: mips,
            bind_flags: bind,
            sample_count: samples,
        }
    }

    #[test]
    fn swapchain_buffer_and_rejections() {
        assert_eq!(
            validate_resource(&tex2d(
                87,
                1920,
                1080,
                BIND_RENDER_TARGET | BIND_SHADER_RESOURCE,
                1,
                1
            )),
            S_OK
        );
        assert_eq!(
            validate_resource(&tex2d(87, 0, 1080, BIND_RENDER_TARGET, 1, 1)),
            E_INVALIDARG
        );
        assert_eq!(
            validate_resource(&tex2d(87, 16_385, 16, BIND_RENDER_TARGET, 1, 1)),
            E_INVALIDARG
        );
        assert_eq!(
            validate_resource(&tex2d(
                87,
                256,
                256,
                BIND_RENDER_TARGET | BIND_DEPTH_STENCIL,
                1,
                1
            )),
            E_INVALIDARG
        );
        assert_eq!(
            validate_resource(&tex2d(87, 256, 256, BIND_RENDER_TARGET, 1, 0)),
            S_OK
        );
        assert_eq!(
            validate_resource(&tex2d(87, 256, 256, BIND_RENDER_TARGET, 1, 99)),
            E_INVALIDARG
        );
        // A 4x MSAA shape is legal, but this UMD advertises no MSAA quality
        // levels (it creates no resources), so validation must refuse it.
        assert_eq!(
            validate_resource(&tex2d(87, 64, 64, BIND_RENDER_TARGET, 4, 1)),
            DXGI_ERROR_UNSUPPORTED
        );
        assert_eq!(
            validate_resource(&tex2d(87, 64, 64, BIND_RENDER_TARGET, 4, 2)),
            E_INVALIDARG
        );
        assert_eq!(
            validate_resource(&tex2d(87, 64, 64, BIND_RENDER_TARGET, 2, 1)),
            DXGI_ERROR_UNSUPPORTED
        );
        assert_eq!(
            validate_resource(&tex2d(71, 64, 64, BIND_SHADER_RESOURCE, 1, 1)),
            S_OK
        );
        assert_eq!(
            validate_resource(&tex2d(71, 64, 64, BIND_RENDER_TARGET, 1, 1)),
            DXGI_ERROR_UNSUPPORTED
        );
        assert_eq!(
            validate_resource(&tex2d(40, 64, 64, BIND_DEPTH_STENCIL, 1, 1)),
            S_OK
        );
        assert_eq!(
            validate_resource(&tex2d(40, 64, 64, BIND_RENDER_TARGET, 1, 1)),
            DXGI_ERROR_UNSUPPORTED
        );
        assert_eq!(
            validate_resource(&tex2d(40, 64, 64, BIND_SHADER_RESOURCE, 1, 1)),
            DXGI_ERROR_UNSUPPORTED
        );
        assert_eq!(
            validate_resource(&tex2d(2, 64, 64, BIND_RENDER_TARGET, 1, 1)),
            DXGI_ERROR_UNSUPPORTED
        );
        assert_eq!(
            validate_resource(&tex2d(999, 64, 64, BIND_RENDER_TARGET, 1, 1)),
            E_INVALIDARG
        );
    }

    #[test]
    fn compressed_one_d_and_cube_rules() {
        let bc_1d = ResourceDesc {
            dimension: ResourceDimension::Texture1D,
            format: 71,
            width: 64,
            height: 1,
            depth_or_array: 1,
            mip_levels: 1,
            bind_flags: BIND_SHADER_RESOURCE,
            sample_count: 1,
        };
        assert_eq!(validate_resource(&bc_1d), DXGI_ERROR_UNSUPPORTED);
        let cube = ResourceDesc {
            dimension: ResourceDimension::TextureCube,
            format: 28,
            width: 512,
            height: 512,
            depth_or_array: 6,
            mip_levels: 1,
            bind_flags: BIND_SHADER_RESOURCE,
            sample_count: 1,
        };
        assert_eq!(validate_resource(&cube), S_OK);
        let bad_cube = ResourceDesc {
            height: 256,
            ..cube
        };
        assert_eq!(validate_resource(&bad_cube), E_INVALIDARG);
        let cb = ResourceDesc {
            dimension: ResourceDimension::Buffer,
            format: 0,
            width: 256,
            height: 1,
            depth_or_array: 1,
            mip_levels: 1,
            bind_flags: BIND_CONSTANT_BUFFER,
            sample_count: 1,
        };
        assert_eq!(validate_resource(&cb), S_OK);
        assert_eq!(
            validate_resource(&ResourceDesc { width: 20, ..cb }),
            E_INVALIDARG
        );
        assert_eq!(
            validate_resource(&tex2d(87, 64, 64, BIND_CONSTANT_BUFFER, 1, 1)),
            E_INVALIDARG
        );
    }

    #[test]
    fn create_header_checks_in_struct_fields_and_ignores_present_bit() {
        let ok = CreateResourceHeader {
            dimension: DDI_RESOURCE_TEXTURE2D,
            format: 87,
            bind_flags: BIND_RENDER_TARGET | BIND_SHADER_RESOURCE | DDI_BIND_PRESENT,
            mip_levels: 1,
            array_size: 1,
            sample_count: 1,
            mip_info_present: true,
        };
        assert_eq!(validate_create_resource_header(&ok), S_OK);
        assert_eq!(
            validate_create_resource_header(&CreateResourceHeader {
                mip_info_present: false,
                ..ok
            }),
            E_INVALIDARG
        );
        assert_eq!(
            validate_create_resource_header(&CreateResourceHeader { format: 999, ..ok }),
            E_INVALIDARG
        );
        assert_eq!(
            validate_create_resource_header(&CreateResourceHeader { format: 2, ..ok }),
            DXGI_ERROR_UNSUPPORTED
        );
        assert_eq!(
            validate_create_resource_header(&CreateResourceHeader {
                bind_flags: BIND_RENDER_TARGET | BIND_DEPTH_STENCIL,
                ..ok
            }),
            E_INVALIDARG
        );
        assert_eq!(
            validate_create_resource_header(&CreateResourceHeader {
                sample_count: 0,
                ..ok
            }),
            E_INVALIDARG
        );
        assert_eq!(
            validate_create_resource_header(&CreateResourceHeader { dimension: 0, ..ok }),
            E_INVALIDARG
        );
    }
}
