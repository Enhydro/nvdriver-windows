//! Software reference executor for NVCS streams.
//!
//! Host only. The framebuffer, depth bytes, texture, vertex scratch, and index
//! scratch are caller-owned. This does not submit to a GPU. Coverage is a
//! fixed-function rasterizer: depth test, blend, point/bilinear sampling, and
//! indexed draws. **NOT-GPU-VERIFIED.**

use crate::cmdstream::{
    for_each, replay, StreamError, REC_BIND_CB, REC_BIND_IB, REC_BIND_SHADER, REC_BIND_SRV,
    REC_BLEND_CONST, REC_BLEND_STATE, REC_CLEAR_DSV, REC_CLEAR_DS_FLOAT, REC_CLEAR_RTV,
    REC_CLEAR_RT_FLOAT, REC_CLEAR_STENCIL, REC_COPY_SUBRESOURCE, REC_CREATE_SAMPLER,
    REC_CULL_STATE, REC_DEPTH_BIAS, REC_DEPTH_STATE, REC_DISPATCH, REC_DRAW, REC_DRAW_INDEXED,
    REC_DRAW_INDEXED_INSTANCED, REC_DRAW_INDEXED_TOPO, REC_DRAW_INSTANCED, REC_FF_VERTICES,
    REC_GEN_MIPS, REC_INDEX_DATA, REC_MAP_UPLOAD, REC_PRESENT_FLIP, REC_PRIM_DEPTH, REC_RESOLVE,
    REC_SAMPLER_SLOT, REC_SCISSOR_RECT, REC_SET_SRV, REC_SHADER_RESOURCE_SLOT, REC_STENCIL_STATE,
    REC_UPDATE_SUBRESOURCE, REC_UV_VERTICES,
};
use crate::state::PipelineTracker;
use crate::surface::{clear, copy_rect_same, Format, Rect, Surface, SurfaceDesc, SurfaceError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecError {
    Stream(StreamError),
    Surface(SurfaceError),
    ArenaTooSmall,
    UnsupportedFormat,
    Shader,
}

pub fn checksum(bytes: &[u8]) -> u32 {
    let mut hash = 0x811c_9dc5u32;
    for byte in bytes {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

/// Execute `bytes` into `color`. `scratch` holds the fixed-function vertex
/// block (2 floats per vertex, or 4 when a UV block is loaded). `depth`, when
/// present, receives `ClearDSV`. A depth-state record selects D16, D24S8, or
/// D32F; without one, clear still writes one byte per pixel.
pub fn execute(
    bytes: &[u8],
    color: &mut Surface<'_>,
    depth: Option<&mut [u8]>,
    scratch: &mut [f32],
) -> Result<u32, ExecError> {
    let mut indices = [0u32; 12];
    execute_scene(bytes, color, depth, None, scratch, &mut indices)
}

/// Same as [`execute`], plus a caller-owned texture and index scratch.
/// Instancing is one instance. **NOT-GPU-VERIFIED.**
pub fn execute_scene<'a>(
    bytes: &[u8],
    color: &mut Surface<'a>,
    depth: Option<&mut [u8]>,
    texture: Option<&Surface<'a>>,
    scratch: &mut [f32],
    indices: &mut [u32],
) -> Result<u32, ExecError> {
    execute_inner(bytes, color, depth, texture, scratch, indices, None)
}

/// Caller scratch for a bound DXBC vertex and pixel shader. **NOT-GPU-VERIFIED.**
pub struct ShaderMem<'a> {
    pub blob: &'a [u8],
    pub code: &'a mut [crate::dxbc::Inst],
    pub vs_out: &'a mut [[f32; 4]],
    pub icb: &'a mut [[u32; 4]],
    /// Extra render targets `o1`, `o2`, `o3`, each `width * height` pixels.
    pub mrt: &'a mut [[u8; 4]],
    pub tex: [Option<&'a Surface<'a>>; 4],
    /// Compute UAV bytes. Graphics draws leave this unused.
    pub uav: &'a mut [u8],
}

pub fn execute_shaders<'a>(
    bytes: &[u8],
    color: &mut Surface<'a>,
    depth: Option<&mut [u8]>,
    texture: Option<&Surface<'a>>,
    scratch: &mut [f32],
    indices: &mut [u32],
    shaders: &mut ShaderMem<'a>,
) -> Result<u32, ExecError> {
    execute_inner(
        bytes,
        color,
        depth,
        texture,
        scratch,
        indices,
        Some(shaders),
    )
}

fn execute_inner<'a>(
    bytes: &[u8],
    color: &mut Surface<'a>,
    mut depth: Option<&mut [u8]>,
    texture: Option<&Surface<'a>>,
    scratch: &mut [f32],
    indices: &mut [u32],
    mut shaders: Option<&mut ShaderMem<'a>>,
) -> Result<u32, ExecError> {
    let mut tracker = PipelineTracker::new();
    replay(bytes, &mut tracker).map_err(ExecError::Stream)?;
    let mut vert_count = 0u16;
    let mut stride = 2u16;
    let mut rgba = [0u8, 0, 0, 255];
    let mut pipe = Pipe::default();
    let mut index_count = 0u16;
    let mut vs_bind = StageBind::default();
    let mut ps_bind = StageBind::default();
    let mut cb_bind = [CbBind::default(); 4];
    let mut srv_on = [false; 4];
    let mut samp = [SampSlot::default(); 4];
    let mut ib_bind = IbBind::default();
    let mut cs_bind = StageBind::default();
    let mut failed: Option<ExecError> = None;
    let walked = for_each(bytes, crate::cmdstream::VERSION_V2, |kind, payload| {
        let result = match kind {
            REC_CLEAR_RTV | REC_UPDATE_SUBRESOURCE => clear_rtv(color, payload),
            REC_CLEAR_DSV => clear_dsv(
                color.width,
                color.height,
                depth.as_deref_mut(),
                payload,
                pipe.depth_fmt,
            ),
            REC_COPY_SUBRESOURCE => copy_sub(color, payload),
            REC_FF_VERTICES => load_vertices(payload, scratch, &mut rgba, 2).map(|count| {
                vert_count = count;
                stride = 2;
            }),
            REC_UV_VERTICES => load_vertices(payload, scratch, &mut rgba, 4).map(|count| {
                vert_count = count;
                stride = 4;
            }),
            REC_DEPTH_STATE => pipe.set_depth(payload),
            REC_BLEND_STATE => pipe.set_blend(payload),
            REC_BIND_SRV => pipe.set_texture(payload),
            REC_CULL_STATE => pipe.set_cull(payload),
            REC_PRIM_DEPTH => pipe.set_depth_value(payload),
            REC_INDEX_DATA => load_indices(payload, indices).map(|count| index_count = count),
            REC_BIND_SHADER => bind_shader(payload, &mut vs_bind, &mut ps_bind, &mut cs_bind),
            REC_CLEAR_RT_FLOAT => clear_rt_float(color, payload),
            REC_CLEAR_DS_FLOAT => {
                clear_ds_float(color.width, color.height, depth.as_deref_mut(), payload)
            }
            REC_RESOLVE => resolve_sub(color, payload),
            REC_GEN_MIPS => generate_mips(color, payload),
            REC_DISPATCH => dispatch_cs(payload, &cs_bind, shaders.as_deref_mut()),
            REC_CREATE_SAMPLER => create_sampler(payload, &mut samp),
            REC_SET_SRV => set_srv(payload, &mut samp, &mut srv_on),
            REC_MAP_UPLOAD => map_upload(color, payload, shaders.as_deref()),
            REC_PRESENT_FLIP => present_flip(color, payload, shaders.as_deref_mut()),
            REC_BIND_CB => bind_cb(payload, &mut cb_bind),
            REC_SHADER_RESOURCE_SLOT => bind_srv_slot(payload, &mut srv_on),
            REC_SAMPLER_SLOT => bind_sampler_slot(payload, &mut samp),
            REC_STENCIL_STATE => pipe.set_stencil(payload),
            REC_SCISSOR_RECT => pipe.set_scissor_rect(payload),
            REC_BLEND_CONST => pipe.set_blend_const(payload),
            REC_BIND_IB => bind_ib(payload, &mut ib_bind),
            REC_DEPTH_BIAS => pipe.set_depth_bias(payload),
            REC_DRAW_INSTANCED => draw_instanced(
                &tracker,
                color,
                depth.as_deref_mut(),
                texture,
                scratch,
                &mut pipe,
                vert_count,
                stride,
                rgba,
                payload,
                &vs_bind,
                &ps_bind,
                &cb_bind,
                &srv_on,
                &samp,
                shaders.as_deref_mut(),
            ),
            REC_DRAW_INDEXED_INSTANCED => draw_indexed_instanced(
                &tracker,
                color,
                depth.as_deref_mut(),
                texture,
                scratch,
                &mut pipe,
                vert_count,
                stride,
                rgba,
                payload,
                &ib_bind,
                &vs_bind,
                &ps_bind,
                &cb_bind,
                &srv_on,
                &samp,
                shaders.as_deref_mut(),
            ),
            REC_DRAW_INDEXED_TOPO => draw_indexed_topo(
                &tracker,
                color,
                depth.as_deref_mut(),
                texture,
                scratch,
                &pipe,
                vert_count,
                stride,
                rgba,
                payload,
                &ib_bind,
                &vs_bind,
                &ps_bind,
                &cb_bind,
                &srv_on,
                &samp,
                shaders.as_deref_mut(),
            ),
            REC_CLEAR_STENCIL => clear_stencil(
                color.width,
                color.height,
                depth.as_deref_mut(),
                payload,
                pipe.depth_fmt,
            ),
            REC_DRAW => dispatch_draw(
                &tracker,
                color,
                depth.as_deref_mut(),
                texture,
                scratch,
                &[],
                &pipe,
                vert_count,
                stride,
                rgba,
                payload,
                false,
                &vs_bind,
                &ps_bind,
                &cb_bind,
                &srv_on,
                &samp,
                shaders.as_deref_mut(),
            ),
            REC_DRAW_INDEXED => dispatch_draw(
                &tracker,
                color,
                depth.as_deref_mut(),
                texture,
                scratch,
                &indices[..index_count as usize],
                &pipe,
                vert_count,
                stride,
                rgba,
                payload,
                true,
                &vs_bind,
                &ps_bind,
                &cb_bind,
                &srv_on,
                &samp,
                shaders.as_deref_mut(),
            ),
            _ => Ok(()),
        };
        if let Err(err) = result {
            failed = Some(err);
            Err(StreamError::Corrupt)
        } else {
            Ok(())
        }
    });
    if let Some(err) = failed {
        return Err(err);
    }
    walked.map_err(ExecError::Stream)?;
    Ok(checksum(color.data))
}

#[derive(Clone, Copy, Default)]
struct StageBind {
    on: bool,
    off: u32,
    len: u32,
    budget: u32,
}

#[derive(Clone, Copy, Default)]
struct CbBind {
    on: bool,
    off: u32,
    len: u32,
}

#[derive(Clone, Copy)]
struct SampSlot {
    on: bool,
    filter: u8,
    address: u8,
    bias: f32,
    aniso: u8,
    border: [u8; 4],
    srgb: bool,
    mips: u8,
}

impl Default for SampSlot {
    fn default() -> Self {
        Self {
            on: false,
            filter: 0,
            address: 1,
            bias: 0.0,
            aniso: 1,
            border: [0; 4],
            srgb: false,
            mips: 1,
        }
    }
}

fn bind_srv_slot(payload: &[u8], slots: &mut [bool; 4]) -> Result<(), ExecError> {
    if payload.len() != 4 || payload[0] > 3 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    slots[usize::from(payload[0])] = true;
    Ok(())
}

fn bind_sampler_slot(payload: &[u8], slots: &mut [SampSlot; 4]) -> Result<(), ExecError> {
    if payload.len() != 4 || payload[0] > 3 || payload[1] > 1 || payload[2] > 2 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    slots[usize::from(payload[0])] = SampSlot {
        on: true,
        filter: payload[1],
        address: payload[2],
        bias: 0.0,
        aniso: 1,
        border: [0; 4],
        srgb: false,
        mips: 1,
    };
    Ok(())
}

fn create_sampler(payload: &[u8], slots: &mut [SampSlot; 4]) -> Result<(), ExecError> {
    if payload.len() != 16 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let slot = usize::from(payload[0]);
    let bias = read_f32(payload, 8);
    if slot > 3
        || payload[1] > 2
        || payload[2] > 3
        || !(1..=2).contains(&payload[3])
        || !bias.is_finite()
        || !(-16.0..=16.0).contains(&bias)
    {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let kept = slots[slot];
    slots[slot] = SampSlot {
        on: true,
        filter: payload[1],
        address: payload[2],
        bias,
        aniso: payload[3],
        border: [payload[4], payload[5], payload[6], payload[7]],
        srgb: kept.srgb,
        mips: kept.mips,
    };
    Ok(())
}

fn set_srv(
    payload: &[u8],
    slots: &mut [SampSlot; 4],
    bound: &mut [bool; 4],
) -> Result<(), ExecError> {
    if payload.len() != 8 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let slot = usize::from(payload[0]);
    if slot > 3 || payload[1] > 1 || !(1..=4).contains(&payload[2]) {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    slots[slot].srgb = payload[1] != 0;
    slots[slot].mips = payload[2];
    bound[slot] = true;
    Ok(())
}

fn map_upload(
    color: &mut Surface<'_>,
    payload: &[u8],
    shaders: Option<&ShaderMem<'_>>,
) -> Result<(), ExecError> {
    if payload.len() != 24 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let Some(mem) = shaders else {
        return Err(ExecError::Shader);
    };
    let x = read_i32(payload, 0);
    let y = read_i32(payload, 4);
    let w = read_u32(payload, 8);
    let h = read_u32(payload, 12);
    let offset = read_u32(payload, 16) as usize;
    let length = read_u32(payload, 20) as usize;
    let bpp = color.format.bytes_per_pixel() as usize;
    let need = (w as usize)
        .checked_mul(h as usize)
        .and_then(|pixels| pixels.checked_mul(bpp))
        .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
    if length != need || x < 0 || y < 0 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let src = mem
        .blob
        .get(offset..offset.checked_add(length).ok_or(ExecError::Shader)?)
        .ok_or(ExecError::Shader)?;
    let x1 = (x as u32)
        .checked_add(w)
        .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
    let y1 = (y as u32)
        .checked_add(h)
        .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
    if x1 > color.width || y1 > color.height {
        return Err(ExecError::Surface(SurfaceError::FullyOutside));
    }
    for row in 0..h {
        for col in 0..w {
            let from = ((row as usize) * (w as usize) + col as usize) * bpp;
            let at = ((y as u32 + row) as usize) * (color.pitch_bytes as usize)
                + ((x as u32 + col) as usize) * bpp;
            let Some(dst) = color.data.get_mut(at..at + bpp) else {
                return Err(ExecError::Surface(SurfaceError::BufferTooSmall));
            };
            let Some(bytes) = src.get(from..from + bpp) else {
                return Err(ExecError::Shader);
            };
            dst.copy_from_slice(bytes);
        }
    }
    Ok(())
}

fn present_flip(
    color: &Surface<'_>,
    payload: &[u8],
    shaders: Option<&mut ShaderMem<'_>>,
) -> Result<(), ExecError> {
    if payload.len() != 12 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let sub = read_u32(payload, 0);
    let sync = read_u32(payload, 4);
    let flags = read_u32(payload, 8);
    if sub != 0 || sync > 4 || flags != 0 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let bpp = color.format.bytes_per_pixel() as usize;
    let packed = (color.width as usize)
        .checked_mul(color.height as usize)
        .and_then(|pixels| pixels.checked_mul(bpp))
        .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
    let Some(mem) = shaders else {
        return Ok(());
    };
    if mem.uav.len() < packed {
        return Ok(());
    }
    for row in 0..color.height {
        for col in 0..color.width {
            let from = (row as usize) * (color.pitch_bytes as usize) + (col as usize) * bpp;
            let to = ((row as usize) * (color.width as usize) + col as usize) * bpp;
            let Some(src) = color.data.get(from..from + bpp) else {
                return Err(ExecError::Surface(SurfaceError::BufferTooSmall));
            };
            let Some(dst) = mem.uav.get_mut(to..to + bpp) else {
                return Err(ExecError::Surface(SurfaceError::BufferTooSmall));
            };
            dst.copy_from_slice(src);
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Default)]
struct IbBind {
    on: bool,
    format: u16,
    off: u32,
    len: u32,
}

fn bind_ib(payload: &[u8], slot: &mut IbBind) -> Result<(), ExecError> {
    if payload.len() != 12 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let format = u16::from_le_bytes([payload[0], payload[1]]);
    let align = match format {
        57 => 2u32,
        42 => 4,
        _ => return Err(ExecError::Stream(StreamError::Corrupt)),
    };
    let off = read_u32(payload, 4);
    let len = read_u32(payload, 8);
    if !off.is_multiple_of(align) || !len.is_multiple_of(align) {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    *slot = IbBind {
        on: true,
        format,
        off,
        len,
    };
    Ok(())
}

fn bind_cb(payload: &[u8], slots: &mut [CbBind; 4]) -> Result<(), ExecError> {
    if payload.len() != 16 || payload[0] > 3 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let len = read_u32(payload, 8);
    if !len.is_multiple_of(16) {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let slot = usize::from(payload[0]);
    slots[slot] = CbBind {
        on: true,
        off: read_u32(payload, 4),
        len,
    };
    Ok(())
}

fn cb_views<'a>(blob: &'a [u8], slots: &[CbBind; 4]) -> Result<[&'a [u8]; 4], ExecError> {
    let mut out = [&[][..]; 4];
    for (index, slot) in slots.iter().enumerate() {
        if !slot.on {
            continue;
        }
        let start = slot.off as usize;
        let end = start
            .checked_add(slot.len as usize)
            .ok_or(ExecError::Shader)?;
        let bytes = blob.get(start..end).ok_or(ExecError::Shader)?;
        if !bytes.len().is_multiple_of(16) {
            return Err(ExecError::Shader);
        }
        out[index] = bytes;
    }
    Ok(out)
}

fn bind_shader(
    payload: &[u8],
    vs: &mut StageBind,
    ps: &mut StageBind,
    cs: &mut StageBind,
) -> Result<(), ExecError> {
    if payload.len() != 16 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let budget = u32::from(u16::from_le_bytes([payload[2], payload[3]]));
    let slot = StageBind {
        on: true,
        off: read_u32(payload, 4),
        len: read_u32(payload, 8),
        budget: if budget == 0 { 256 } else { budget },
    };
    match payload[0] {
        0 => *vs = slot,
        1 => *ps = slot,
        2 => *cs = slot,
        _ => return Err(ExecError::Stream(StreamError::Corrupt)),
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn draw_instanced<'a>(
    tracker: &PipelineTracker,
    color: &mut Surface<'a>,
    depth: Option<&mut [u8]>,
    texture: Option<&Surface<'a>>,
    scratch: &[f32],
    pipe: &mut Pipe,
    vert_count: u16,
    stride: u16,
    rgba: [u8; 4],
    payload: &[u8],
    vs_bind: &StageBind,
    ps_bind: &StageBind,
    cb_bind: &[CbBind; 4],
    srv_on: &[bool; 4],
    samp: &[SampSlot; 4],
    shaders: Option<&mut ShaderMem<'a>>,
) -> Result<(), ExecError> {
    if payload.len() != 16 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let vertices = read_u32(payload, 0);
    let instances = read_u32(payload, 4);
    let start_vertex = read_u32(payload, 8);
    let start_instance = read_u32(payload, 12);
    if instances == 0 || instances > 64 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let mut draw = [0u8; 8];
    draw[..4].copy_from_slice(&vertices.to_le_bytes());
    draw[4..].copy_from_slice(&start_vertex.to_le_bytes());
    let mut depth = depth;
    let mut shaders = shaders;
    let result = (|| {
        for index in 0..instances {
            pipe.instance_id = start_instance.checked_add(index).ok_or(ExecError::Shader)?;
            dispatch_draw(
                tracker,
                color,
                depth.as_deref_mut(),
                texture,
                scratch,
                &[],
                pipe,
                vert_count,
                stride,
                rgba,
                &draw,
                false,
                vs_bind,
                ps_bind,
                cb_bind,
                srv_on,
                samp,
                shaders.as_deref_mut(),
            )?;
        }
        Ok(())
    })();
    pipe.instance_id = 0;
    result
}

#[allow(clippy::too_many_arguments)]
fn draw_indexed_instanced<'a>(
    tracker: &PipelineTracker,
    color: &mut Surface<'a>,
    depth: Option<&mut [u8]>,
    texture: Option<&Surface<'a>>,
    scratch: &[f32],
    pipe: &mut Pipe,
    vert_count: u16,
    stride: u16,
    rgba: [u8; 4],
    payload: &[u8],
    ib: &IbBind,
    vs_bind: &StageBind,
    ps_bind: &StageBind,
    cb_bind: &[CbBind; 4],
    srv_on: &[bool; 4],
    samp: &[SampSlot; 4],
    shaders: Option<&mut ShaderMem<'a>>,
) -> Result<(), ExecError> {
    if payload.len() != 24 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let instances = read_u32(payload, 4);
    let topo = payload[20];
    if instances == 0 || instances > 64 || !matches!(topo, 4 | 5) {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let mut inner = [0u8; 16];
    inner[..4].copy_from_slice(&read_u32(payload, 0).to_le_bytes());
    inner[4..8].copy_from_slice(&read_u32(payload, 8).to_le_bytes());
    inner[8..12].copy_from_slice(&read_i32(payload, 12).to_le_bytes());
    inner[12..16].copy_from_slice(&u32::from(topo).to_le_bytes());
    let start_instance = read_u32(payload, 16);
    let mut depth = depth;
    let mut shaders = shaders;
    let result = (|| {
        for index in 0..instances {
            pipe.instance_id = start_instance.checked_add(index).ok_or(ExecError::Shader)?;
            draw_indexed_topo(
                tracker,
                color,
                depth.as_deref_mut(),
                texture,
                scratch,
                pipe,
                vert_count,
                stride,
                rgba,
                &inner,
                ib,
                vs_bind,
                ps_bind,
                cb_bind,
                srv_on,
                samp,
                shaders.as_deref_mut(),
            )?;
        }
        Ok(())
    })();
    pipe.instance_id = 0;
    result
}

#[allow(clippy::too_many_arguments)]
fn draw_indexed_topo<'a>(
    tracker: &PipelineTracker,
    color: &mut Surface<'a>,
    depth: Option<&mut [u8]>,
    texture: Option<&Surface<'a>>,
    scratch: &[f32],
    pipe: &Pipe,
    vert_count: u16,
    stride: u16,
    rgba: [u8; 4],
    payload: &[u8],
    ib: &IbBind,
    vs_bind: &StageBind,
    ps_bind: &StageBind,
    cb_bind: &[CbBind; 4],
    srv_on: &[bool; 4],
    samp: &[SampSlot; 4],
    shaders: Option<&mut ShaderMem<'a>>,
) -> Result<(), ExecError> {
    if payload.len() != 16 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    if !ib.on {
        return Err(ExecError::Shader);
    }
    let Some(mem) = shaders else {
        return Err(ExecError::Shader);
    };
    let count = read_u32(payload, 0);
    let start = read_u32(payload, 4);
    let base = read_i32(payload, 8);
    let topo = read_u32(payload, 12);
    if !matches!(topo, 4 | 5) || count > 64 {
        return Err(ExecError::Shader);
    }
    let width = if ib.format == 57 { 2usize } else { 4 };
    let index_bytes = blob_range(mem.blob, ib.off, ib.len)?;
    let mut tris = [0u32; 192];
    let mut written = 0usize;
    let mut prim = 0u32;
    while prim + 2 < count {
        let mut slots = [0u32; 3];
        for lane in 0..3 {
            let which = if topo == 5 && prim % 2 == 1 && lane < 2 {
                prim + 1 - lane
            } else {
                prim + lane
            };
            let raw = read_ib(index_bytes, width, start, which)?;
            slots[lane as usize] = vertex_slot(raw, base, vert_count)?;
        }
        let degenerate = slots[0] == slots[1] || slots[1] == slots[2] || slots[2] == slots[0];
        if !degenerate {
            if written + 3 > tris.len() {
                return Err(ExecError::Shader);
            }
            tris[written] = slots[0];
            tris[written + 1] = slots[1];
            tris[written + 2] = slots[2];
            written += 3;
        }
        prim += if topo == 5 { 1 } else { 3 };
    }
    let mut draw = [0u8; 12];
    draw[..4].copy_from_slice(&(written as u32).to_le_bytes());
    dispatch_draw(
        tracker,
        color,
        depth,
        texture,
        scratch,
        &tris[..written],
        pipe,
        vert_count,
        stride,
        rgba,
        &draw,
        true,
        vs_bind,
        ps_bind,
        cb_bind,
        srv_on,
        samp,
        Some(mem),
    )
}

fn read_ib(bytes: &[u8], width: usize, start: u32, which: u32) -> Result<u32, ExecError> {
    let index = (start as u64)
        .checked_add(which as u64)
        .ok_or(ExecError::Shader)?;
    let at = index.checked_mul(width as u64).ok_or(ExecError::Shader)?;
    let end = at.checked_add(width as u64).ok_or(ExecError::Shader)?;
    if end > bytes.len() as u64 {
        return Err(ExecError::Shader);
    }
    let at = at as usize;
    if width == 2 {
        let raw = bytes.get(at..at + 2).ok_or(ExecError::Shader)?;
        Ok(u32::from(u16::from_le_bytes([raw[0], raw[1]])))
    } else {
        Ok(read_u32(bytes, at))
    }
}

fn vertex_slot(index: u32, base: i32, vert_count: u16) -> Result<u32, ExecError> {
    let sum = (index as i64)
        .checked_add(i64::from(base))
        .ok_or(ExecError::Shader)?;
    if sum < 0 || sum >= i64::from(vert_count) {
        return Err(ExecError::Shader);
    }
    Ok(sum as u32)
}

fn blob_range(blob: &[u8], off: u32, len: u32) -> Result<&[u8], ExecError> {
    let start = off as usize;
    let end = start.checked_add(len as usize).ok_or(ExecError::Shader)?;
    blob.get(start..end).ok_or(ExecError::Shader)
}

#[allow(clippy::too_many_arguments)]
fn dispatch_draw<'a>(
    tracker: &PipelineTracker,
    color: &mut Surface<'a>,
    depth: Option<&mut [u8]>,
    texture: Option<&Surface<'a>>,
    scratch: &[f32],
    indices: &[u32],
    pipe: &Pipe,
    vert_count: u16,
    stride: u16,
    rgba: [u8; 4],
    payload: &[u8],
    indexed: bool,
    vs_bind: &StageBind,
    ps_bind: &StageBind,
    cb_bind: &[CbBind; 4],
    srv_on: &[bool; 4],
    samp: &[SampSlot; 4],
    shaders: Option<&mut ShaderMem<'a>>,
) -> Result<(), ExecError> {
    if vs_bind.on || ps_bind.on || cb_bind.iter().any(|slot| slot.on) {
        let Some(mem) = shaders else {
            return Err(ExecError::Shader);
        };
        let cb = cb_views(mem.blob, cb_bind)?;
        let ps_n = link_shaders(
            mem,
            vs_bind,
            ps_bind,
            scratch,
            vert_count,
            stride,
            cb,
            pipe.instance_id,
        )?;
        let mut textures = mem.tex;
        let mut tex_on = *srv_on;
        if !tex_on[0] {
            textures[0] = texture;
            tex_on[0] = texture.is_some();
        }
        let mut filters = [pipe.filter; 4];
        let mut addresses = [pipe.address; 4];
        let mut samp_on = [false; 4];
        for (index, slot) in samp.iter().enumerate() {
            if slot.on {
                filters[index] = slot.filter;
                addresses[index] = slot.address;
                samp_on[index] = true;
            }
        }
        if !samp_on[0] {
            samp_on[0] = true;
        }
        let view = ShaderView {
            ps: &mem.code[..ps_n],
            vs_out: mem.vs_out,
            icb: &[],
            cb,
            textures,
            filters,
            addresses,
            tex_on,
            samp_on,
            mip_bias: [samp[0].bias, samp[1].bias, samp[2].bias, samp[3].bias],
            aniso: [samp[0].aniso, samp[1].aniso, samp[2].aniso, samp[3].aniso],
            border: [
                samp[0].border,
                samp[1].border,
                samp[2].border,
                samp[3].border,
            ],
            srgb: [samp[0].srgb, samp[1].srgb, samp[2].srgb, samp[3].srgb],
            mips: [samp[0].mips, samp[1].mips, samp[2].mips, samp[3].mips],
            budget: ps_bind.budget.max(1),
        };
        return raster(
            tracker,
            color,
            depth,
            texture,
            scratch,
            indices,
            pipe,
            vert_count,
            stride,
            rgba,
            payload,
            indexed,
            Some(&view),
            mem.mrt,
        );
    }
    raster(
        tracker,
        color,
        depth,
        texture,
        scratch,
        indices,
        pipe,
        vert_count,
        stride,
        rgba,
        payload,
        indexed,
        None,
        &mut [],
    )
}

#[allow(clippy::too_many_arguments)]
fn link_shaders(
    mem: &mut ShaderMem<'_>,
    vs: &StageBind,
    ps: &StageBind,
    scratch: &[f32],
    count: u16,
    stride: u16,
    cb: [&[u8]; 4],
    instance_id: u32,
) -> Result<usize, ExecError> {
    let need = (count as usize).saturating_mul(VARYINGS);
    if mem.vs_out.len() < need {
        return Err(ExecError::ArenaTooSmall);
    }
    if vs.on {
        let bytes = blob_slice(mem.blob, vs)?;
        let info = crate::dxbc::decode_container(bytes, mem.code, mem.icb)
            .map_err(|_| ExecError::Shader)?;
        for slot in 0..count {
            run_vs(
                &mem.code[..info.instructions],
                scratch,
                stride,
                slot,
                mem.vs_out,
                vs.budget,
                cb,
                instance_id,
            )?;
        }
    } else {
        for slot in 0..count {
            store_attr(scratch, stride, slot, mem.vs_out);
        }
    }
    if ps.on {
        let bytes = blob_slice(mem.blob, ps)?;
        let info = crate::dxbc::decode_container(bytes, mem.code, mem.icb)
            .map_err(|_| ExecError::Shader)?;
        Ok(info.instructions)
    } else {
        Ok(0)
    }
}

fn blob_slice<'a>(blob: &'a [u8], bind: &StageBind) -> Result<&'a [u8], ExecError> {
    let start = bind.off as usize;
    let end = start
        .checked_add(bind.len as usize)
        .ok_or(ExecError::Shader)?;
    blob.get(start..end).ok_or(ExecError::Shader)
}

fn store_attr(scratch: &[f32], stride: u16, slot: u16, vs_out: &mut [[f32; 4]]) {
    let at = (slot as usize).saturating_mul(stride as usize);
    let mut position = [0f32, 0.0, 0.0, 1.0];
    position[0] = scratch.get(at).copied().unwrap_or(0.0);
    position[1] = scratch.get(at.saturating_add(1)).copied().unwrap_or(0.0);
    let mut uv = [0f32, 0.0, 0.0, 1.0];
    if stride >= 4 {
        uv[0] = scratch.get(at.saturating_add(2)).copied().unwrap_or(0.0);
        uv[1] = scratch.get(at.saturating_add(3)).copied().unwrap_or(0.0);
    }
    let base = (slot as usize).saturating_mul(VARYINGS);
    if let Some(row) = vs_out.get_mut(base) {
        *row = position;
    }
    if let Some(row) = vs_out.get_mut(base + 1) {
        *row = uv;
    }
}

#[allow(clippy::too_many_arguments)]
fn run_vs(
    code: &[crate::dxbc::Inst],
    scratch: &[f32],
    stride: u16,
    slot: u16,
    vs_out: &mut [[f32; 4]],
    budget: u32,
    cb: [&[u8]; 4],
    instance_id: u32,
) -> Result<(), ExecError> {
    let mut v = [[0f32; 4]; VARYINGS];
    let mut r = [[0f32; 4]; 8];
    let mut o = [[0f32; 4]; VARYINGS];
    let mut x = [[0f32; 4]; 4];
    let at = (slot as usize).saturating_mul(stride as usize);
    v[0][0] = scratch.get(at).copied().unwrap_or(0.0);
    v[0][1] = scratch.get(at.saturating_add(1)).copied().unwrap_or(0.0);
    v[0][3] = 1.0;
    if stride >= 4 {
        v[1][0] = scratch.get(at.saturating_add(2)).copied().unwrap_or(0.0);
        v[1][1] = scratch.get(at.saturating_add(3)).copied().unwrap_or(0.0);
        v[1][3] = 1.0;
    }
    v[2][0] = instance_id as f32;
    let mut files = crate::shader_vm::Files {
        r: &mut r,
        v: &mut v,
        o: &mut o,
        cb,
        icb: &[],
        x: &mut x,
    };
    let bind = crate::shader_vm::SampleBind::legacy(None, 0, 1);
    crate::shader_vm::run(code, &mut files, &bind, budget).map_err(|_| ExecError::Shader)?;
    let base = (slot as usize).saturating_mul(VARYINGS);
    for (reg, value) in o.iter().enumerate() {
        if let Some(row) = vs_out.get_mut(base + reg) {
            *row = *value;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn eval_ps(
    view: &ShaderView<'_>,
    a: Vert,
    b: Vert,
    c: Vert,
    px: f32,
    py: f32,
) -> Result<Option<PsColor>, ExecError> {
    let Some((w0, w1, w2)) = bary_w(a.xy, b.xy, c.xy, px, py) else {
        return Ok(None);
    };
    let row = |slot: u32, reg: usize| {
        view.vs_out
            .get(slot as usize * VARYINGS + reg)
            .copied()
            .unwrap_or([0.0; 4])
    };
    let aw = safe_inv(row(a.slot, 0)[3]);
    let bw = safe_inv(row(b.slot, 0)[3]);
    let cw = safe_inv(row(c.slot, 0)[3]);
    let mut v = [[0f32; 4]; VARYINGS];
    for (reg, dest) in v.iter_mut().enumerate() {
        let ar = row(a.slot, reg);
        let br = row(b.slot, reg);
        let cr = row(c.slot, reg);
        for (lane, component) in dest.iter_mut().enumerate() {
            *component = persp([w0, w1, w2], [ar[lane], br[lane], cr[lane]], [aw, bw, cw]);
        }
    }
    let mut r = [[0f32; 4]; 8];
    let mut o = [[0f32; 4]; VARYINGS];
    let mut x = [[0f32; 4]; 4];
    let mut files = crate::shader_vm::Files {
        r: &mut r,
        v: &mut v,
        o: &mut o,
        cb: view.cb,
        icb: view.icb,
        x: &mut x,
    };
    let sample_bind = crate::shader_vm::SampleBind {
        textures: view.textures,
        filters: view.filters,
        addresses: view.addresses,
        tex_bound: view.tex_on,
        samp_bound: view.samp_on,
        mip_bias: view.mip_bias,
        aniso: view.aniso,
        border: view.border,
        srgb: view.srgb,
        mips: view.mips,
        grad: [0.0; 4],
    };
    match crate::shader_vm::run(view.ps, &mut files, &sample_bind, view.budget) {
        Ok(crate::shader_vm::Stop::Discard) => Ok(None),
        Ok(crate::shader_vm::Stop::Return) => {
            let pack = |row: [f32; 4]| {
                [
                    to_byte(row[0]),
                    to_byte(row[1]),
                    to_byte(row[2]),
                    to_byte(row[3]),
                ]
            };
            Ok(Some((pack(o[0]), [pack(o[1]), pack(o[2]), pack(o[3])])))
        }
        Err(_) => Err(ExecError::Shader),
    }
}

fn safe_inv(w: f32) -> f32 {
    if w.is_finite() && w.abs() > 1.0e-8 {
        1.0 / w
    } else {
        1.0
    }
}

fn persp(w: [f32; 3], sample: [f32; 3], inv: [f32; 3]) -> f32 {
    let den = w[0] * inv[0] + w[1] * inv[1] + w[2] * inv[2];
    if !den.is_finite() || den == 0.0 {
        return 0.0;
    }
    (w[0] * inv[0] * sample[0] + w[1] * inv[1] * sample[1] + w[2] * inv[2] * sample[2]) / den
}

fn bary_w(
    a: (f32, f32),
    b: (f32, f32),
    c: (f32, f32),
    px: f32,
    py: f32,
) -> Option<(f32, f32, f32)> {
    let area = edge(a, b, c.0, c.1);
    if !area.is_finite() || area == 0.0 {
        return None;
    }
    let w0 = edge(b, c, px, py) / area;
    let w1 = edge(c, a, px, py) / area;
    let w2 = edge(a, b, px, py) / area;
    if w0.is_finite() && w1.is_finite() && w2.is_finite() {
        Some((w0, w1, w2))
    } else {
        None
    }
}

struct Pipe {
    depth_on: bool,
    depth_write: bool,
    depth_func: u8,
    depth_fmt: u8,
    blend_on: bool,
    src_factor: u8,
    dst_factor: u8,
    blend_op: u8,
    write_mask: u8,
    filter: u8,
    address: u8,
    textured: bool,
    cull: u8,
    front_ccw: bool,
    prim_z: f32,
    stencil_on: bool,
    stencil_read: u8,
    stencil_write: u8,
    stencil_func: u8,
    stencil_fail: u8,
    stencil_zfail: u8,
    stencil_pass: u8,
    stencil_ref: u8,
    scissor_on: bool,
    sc_left: i32,
    sc_top: i32,
    sc_right: i32,
    sc_bottom: i32,
    blend_const: [f32; 4],
    instance_id: u32,
    depth_bias: i32,
    depth_slope: f32,
    depth_clamp: f32,
}

impl Default for Pipe {
    fn default() -> Self {
        Self {
            depth_on: false,
            depth_write: true,
            depth_func: 8,
            depth_fmt: 0,
            blend_on: false,
            src_factor: 2,
            dst_factor: 1,
            blend_op: 1,
            write_mask: 0x0f,
            filter: 0,
            address: 1,
            textured: false,
            cull: 0,
            front_ccw: true,
            prim_z: 0.0,
            stencil_on: false,
            stencil_read: 0xff,
            stencil_write: 0xff,
            stencil_func: 8,
            stencil_fail: 1,
            stencil_zfail: 1,
            stencil_pass: 1,
            stencil_ref: 0,
            scissor_on: false,
            sc_left: 0,
            sc_top: 0,
            sc_right: 0,
            sc_bottom: 0,
            blend_const: [1.0, 1.0, 1.0, 1.0],
            instance_id: 0,
            depth_bias: 0,
            depth_slope: 0.0,
            depth_clamp: 0.0,
        }
    }
}

impl Pipe {
    fn set_depth(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 4 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        let func = payload[2];
        let fmt = payload[3];
        if payload[1] > 1 || !(1..=8).contains(&func) || !(1..=3).contains(&fmt) {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.depth_on = payload[0] != 0;
        self.depth_write = payload[1] != 0;
        self.depth_func = func;
        self.depth_fmt = fmt;
        Ok(())
    }

    fn set_blend(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 8 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        if !(1..=12).contains(&payload[1])
            || !(1..=12).contains(&payload[2])
            || !(1..=5).contains(&payload[3])
            || payload[4] > 0x0f
        {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.blend_on = payload[0] != 0;
        self.src_factor = payload[1];
        self.dst_factor = payload[2];
        self.blend_op = payload[3];
        self.write_mask = payload[4];
        Ok(())
    }

    fn set_texture(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 8 || payload[0] > 1 || payload[1] > 2 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.filter = payload[0];
        self.address = payload[1];
        self.textured = true;
        Ok(())
    }

    fn set_cull(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 4 || payload[0] > 2 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.cull = payload[0];
        self.front_ccw = payload[1] != 0;
        Ok(())
    }

    fn set_depth_value(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 8 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.prim_z = read_f32(payload, 0);
        Ok(())
    }

    fn set_depth_bias(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 12 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        let slope = read_f32(payload, 4);
        let clamp = read_f32(payload, 8);
        if !slope.is_finite() || !clamp.is_finite() || !(0.0..=1.0).contains(&clamp) {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.depth_bias = read_i32(payload, 0);
        self.depth_slope = slope;
        self.depth_clamp = clamp;
        Ok(())
    }

    fn set_stencil(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 8
            || payload[0] > 1
            || !(1..=8).contains(&payload[3])
            || !(1..=8).contains(&payload[4])
            || !(1..=8).contains(&payload[5])
            || !(1..=8).contains(&payload[6])
        {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.stencil_on = payload[0] != 0;
        self.stencil_read = payload[1];
        self.stencil_write = payload[2];
        self.stencil_func = payload[3];
        self.stencil_fail = payload[4];
        self.stencil_zfail = payload[5];
        self.stencil_pass = payload[6];
        self.stencil_ref = payload[7];
        Ok(())
    }

    fn set_scissor_rect(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 20 || payload[0] > 1 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.scissor_on = payload[0] != 0;
        self.sc_left = read_i32(payload, 4);
        self.sc_top = read_i32(payload, 8);
        self.sc_right = read_i32(payload, 12);
        self.sc_bottom = read_i32(payload, 16);
        Ok(())
    }

    fn set_blend_const(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 16 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.blend_const = [
            read_f32(payload, 0),
            read_f32(payload, 4),
            read_f32(payload, 8),
            read_f32(payload, 12),
        ];
        Ok(())
    }
}

fn clear_rt_float(color: &mut Surface<'_>, payload: &[u8]) -> Result<(), ExecError> {
    if payload.len() != 36 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let kind = read_u32(payload, 0);
    let rgba = [
        read_f32(payload, 20),
        read_f32(payload, 24),
        read_f32(payload, 28),
        read_f32(payload, 32),
    ];
    let (pixel, len, format) = encode_clear(kind, rgba)?;
    if color.format != format {
        return Err(ExecError::UnsupportedFormat);
    }
    let rect = Rect {
        x: read_i32(payload, 4),
        y: read_i32(payload, 8),
        width: read_u32(payload, 12),
        height: read_u32(payload, 16),
    };
    clear(color, rect, &pixel[..len]).map_err(ExecError::Surface)
}

fn encode_clear(kind: u32, rgba: [f32; 4]) -> Result<([u8; 4], usize, Format), ExecError> {
    let unorm = |lane: usize| unorm8(rgba[lane]);
    match kind {
        0 => Ok((
            [unorm(2), unorm(1), unorm(0), unorm(3)],
            4,
            Format::B8G8R8A8,
        )),
        1 => Ok((
            [unorm(0), unorm(1), unorm(2), unorm(3)],
            4,
            Format::R8G8B8A8,
        )),
        2 => Ok(([unorm(0), 0, 0, 0], 1, Format::R8)),
        3 => Ok((
            [
                snorm8(rgba[0]) as u8,
                snorm8(rgba[1]) as u8,
                snorm8(rgba[2]) as u8,
                snorm8(rgba[3]) as u8,
            ],
            4,
            Format::R8G8B8A8,
        )),
        4 => Ok((
            [
                unorm8(linear_to_srgb(rgba[2])),
                unorm8(linear_to_srgb(rgba[1])),
                unorm8(linear_to_srgb(rgba[0])),
                unorm(3),
            ],
            4,
            Format::B8G8R8A8,
        )),
        _ => Err(ExecError::UnsupportedFormat),
    }
}

fn round_even_positive(value: f32) -> u32 {
    if !value.is_finite() || value <= 0.0 {
        return 0;
    }
    let floor = value.floor();
    let frac = value - floor;
    let whole = floor as u32;
    if frac > 0.5 || (frac == 0.5 && !whole.is_multiple_of(2)) {
        whole.saturating_add(1)
    } else {
        whole
    }
}

fn unorm8(value: f32) -> u8 {
    if value.is_nan() || value <= 0.0 {
        return 0;
    }
    if value >= 1.0 {
        return 255;
    }
    round_even_positive(value * 255.0).min(255) as u8
}

fn snorm8(value: f32) -> i8 {
    if value.is_nan() {
        return 0;
    }
    if value <= -1.0 {
        return -127;
    }
    if value >= 1.0 {
        return 127;
    }
    let scaled = value * 127.0;
    let mag = round_even_positive(scaled.abs());
    let signed = if scaled < 0.0 {
        -(mag as i32)
    } else {
        mag as i32
    };
    signed.clamp(-127, 127) as i8
}

fn linear_to_srgb(value: f32) -> f32 {
    if value.is_nan() || value <= 0.0 {
        0.0
    } else if value >= 1.0 {
        1.0
    } else if value <= 0.003_130_8 {
        12.92 * value
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

fn clear_ds_float(
    width: u32,
    height: u32,
    depth: Option<&mut [u8]>,
    payload: &[u8],
) -> Result<(), ExecError> {
    if payload.len() != 24 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let flags = payload[16];
    let format = payload[17];
    let stencil = payload[18];
    let z = read_f32(payload, 20);
    if !matches!(flags, 1..=3)
        || !matches!(format, 1..=3)
        || (flags & 2 != 0 && format != 2)
        || !z.is_finite()
    {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let Some(depth) = depth else {
        return Ok(());
    };
    let bpp = depth_bpp(format);
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
    let need = pixels
        .checked_mul(bpp)
        .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
    if depth.len() < need {
        return Err(ExecError::Surface(SurfaceError::BufferTooSmall));
    }
    let x0 = read_i32(payload, 0).max(0) as u32;
    let y0 = read_i32(payload, 4).max(0) as u32;
    let x1 = x0.saturating_add(read_u32(payload, 8)).min(width);
    let y1 = y0.saturating_add(read_u32(payload, 12)).min(height);
    let stored = z.clamp(0.0, 1.0);
    for y in y0..y1 {
        for x in x0..x1 {
            let index = (y as usize) * (width as usize) + x as usize;
            let at = index * bpp;
            if let Some(slot) = depth.get_mut(at..at + bpp) {
                if flags & 1 != 0 {
                    encode_depth(format, slot, stored);
                }
                if flags & 2 != 0
                    && format == 2
                    && let Some(byte) = slot.get_mut(3)
                {
                    *byte = stencil;
                }
            }
        }
    }
    Ok(())
}

fn resolve_sub(color: &mut Surface<'_>, payload: &[u8]) -> Result<(), ExecError> {
    if payload.len() != 28 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let samples = payload[24];
    if !matches!(samples, 1 | 4) {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let src = Rect {
        x: read_i32(payload, 0),
        y: read_i32(payload, 4),
        width: read_u32(payload, 8),
        height: read_u32(payload, 12),
    };
    let dst_x = read_i32(payload, 16);
    let dst_y = read_i32(payload, 20);
    if samples == 1 {
        let desc = SurfaceDesc {
            width: color.width,
            height: color.height,
            pitch_bytes: color.pitch_bytes,
            format: color.format,
            byte_offset: 0,
        };
        return copy_rect_same(color.data, desc, dst_x, dst_y, desc, src)
            .map_err(ExecError::Surface);
    }
    if !src.width.is_multiple_of(2) || !src.height.is_multiple_of(2) {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let dw = src.width / 2;
    let dh = src.height / 2;
    if rects_overlap(src, dst_x, dst_y, dw, dh) {
        return Err(ExecError::Surface(SurfaceError::Overlap));
    }
    let bpp = color.format.bytes_per_pixel() as usize;
    for y in 0..dh {
        for x in 0..dw {
            let dx = dst_x.saturating_add(x as i32);
            let dy = dst_y.saturating_add(y as i32);
            if dx < 0 || dy < 0 || dx as u32 >= color.width || dy as u32 >= color.height {
                continue;
            }
            for ch in 0..bpp {
                let mut samples = [0u8; 4];
                for (index, (ox, oy)) in [(0u32, 0u32), (1, 0), (0, 1), (1, 1)].iter().enumerate() {
                    let sx = src.x.saturating_add((x * 2 + ox) as i32);
                    let sy = src.y.saturating_add((y * 2 + oy) as i32);
                    samples[index] = pixel_byte(color, sx, sy, ch).unwrap_or(0);
                }
                let at = pixel_offset(color, dx as u32, dy as u32, ch)?;
                if let Some(slot) = color.data.get_mut(at) {
                    *slot = avg4(samples);
                }
            }
        }
    }
    Ok(())
}

fn generate_mips(color: &mut Surface<'_>, payload: &[u8]) -> Result<(), ExecError> {
    if payload.len() != 4 || !(1..=4).contains(&payload[0]) {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let bpp = color.format.bytes_per_pixel() as usize;
    let row = (color.width as usize).saturating_mul(bpp);
    if color.pitch_bytes as usize != row {
        return Err(ExecError::UnsupportedFormat);
    }
    let mut width = color.width;
    let mut height = color.height;
    let mut src_off = 0usize;
    let mut dst_off = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(bpp))
        .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
    for _ in 0..payload[0] {
        if width <= 1 && height <= 1 {
            break;
        }
        let dw = (width / 2).max(1);
        let dh = (height / 2).max(1);
        let bytes = (dw as usize)
            .checked_mul(dh as usize)
            .and_then(|pixels| pixels.checked_mul(bpp))
            .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
        if dst_off
            .checked_add(bytes)
            .ok_or(ExecError::Surface(SurfaceError::Overflow))?
            > color.data.len()
        {
            return Err(ExecError::Surface(SurfaceError::BufferTooSmall));
        }
        for y in 0..dh {
            for x in 0..dw {
                for ch in 0..bpp {
                    let sample = |ox: u32, oy: u32| -> u8 {
                        let sx = (x * 2 + ox).min(width.saturating_sub(1));
                        let sy = (y * 2 + oy).min(height.saturating_sub(1));
                        let at =
                            src_off + ((sy as usize) * (width as usize) + sx as usize) * bpp + ch;
                        color.data.get(at).copied().unwrap_or(0)
                    };
                    let avg = avg4([sample(0, 0), sample(1, 0), sample(0, 1), sample(1, 1)]);
                    let at = dst_off + ((y as usize) * (dw as usize) + x as usize) * bpp + ch;
                    if let Some(slot) = color.data.get_mut(at) {
                        *slot = avg;
                    }
                }
            }
        }
        src_off = dst_off;
        dst_off = dst_off.saturating_add(bytes);
        width = dw;
        height = dh;
    }
    Ok(())
}

fn dispatch_cs(
    payload: &[u8],
    cs: &StageBind,
    shaders: Option<&mut ShaderMem<'_>>,
) -> Result<(), ExecError> {
    if payload.len() != 16 || !cs.on {
        return Err(if payload.len() != 16 {
            ExecError::Stream(StreamError::Corrupt)
        } else {
            ExecError::Shader
        });
    }
    let groups = [
        read_u32(payload, 0),
        read_u32(payload, 4),
        read_u32(payload, 8),
    ];
    let stride = read_u32(payload, 12);
    if stride != 0 && (stride > 1024 || !stride.is_multiple_of(4)) {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let group_n = (groups[0] as u64)
        .checked_mul(groups[1] as u64)
        .and_then(|n| n.checked_mul(groups[2] as u64))
        .ok_or(ExecError::Shader)?;
    if group_n > 64 {
        return Err(ExecError::Shader);
    }
    let Some(mem) = shaders else {
        return Err(ExecError::Shader);
    };
    let bytes = blob_slice(mem.blob, cs)?;
    let info =
        crate::dxbc::decode_container(bytes, mem.code, mem.icb).map_err(|_| ExecError::Shader)?;
    let dims = thread_dims(&mem.code[..info.instructions])?;
    let thread_n = (dims[0] as u64)
        .checked_mul(dims[1] as u64)
        .and_then(|n| n.checked_mul(dims[2] as u64))
        .ok_or(ExecError::Shader)?;
    if group_n.saturating_mul(thread_n) > 64 {
        return Err(ExecError::Shader);
    }
    let program = info.instructions;
    for gz in 0..groups[2] {
        for gy in 0..groups[1] {
            for gx in 0..groups[0] {
                for lz in 0..dims[2] {
                    for ly in 0..dims[1] {
                        for lx in 0..dims[0] {
                            crate::shader_vm::run_cs(
                                &mem.code[..program],
                                cs.budget,
                                mem.uav,
                                stride,
                                [lx, ly, lz],
                                [gx, gy, gz],
                            )
                            .map_err(|_| ExecError::Shader)?;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn thread_dims(code: &[crate::dxbc::Inst]) -> Result<[u32; 3], ExecError> {
    let mut dims = None;
    for inst in code {
        if inst.op == crate::dxbc::OP_DCL_THREAD_GROUP {
            dims = Some([inst.dst.index0, inst.dst.index1, inst.aux]);
        }
    }
    let dims = dims.ok_or(ExecError::Shader)?;
    if dims.contains(&0) {
        return Err(ExecError::Shader);
    }
    let product = (dims[0] as u64)
        .checked_mul(dims[1] as u64)
        .and_then(|n| n.checked_mul(dims[2] as u64))
        .ok_or(ExecError::Shader)?;
    if product > 64 {
        Err(ExecError::Shader)
    } else {
        Ok(dims)
    }
}

fn rects_overlap(src: Rect, dst_x: i32, dst_y: i32, dw: u32, dh: u32) -> bool {
    let src_r = src.x.saturating_add(src.width as i32);
    let src_b = src.y.saturating_add(src.height as i32);
    let dst_r = dst_x.saturating_add(dw as i32);
    let dst_b = dst_y.saturating_add(dh as i32);
    src.x < dst_r && dst_x < src_r && src.y < dst_b && dst_y < src_b
}

fn pixel_offset(color: &Surface<'_>, x: u32, y: u32, channel: usize) -> Result<usize, ExecError> {
    let bpp = color.format.bytes_per_pixel() as usize;
    (y as usize)
        .checked_mul(color.pitch_bytes as usize)
        .and_then(|row| row.checked_add((x as usize).saturating_mul(bpp)))
        .and_then(|base| base.checked_add(channel))
        .ok_or(ExecError::Surface(SurfaceError::Overflow))
}

fn pixel_byte(color: &Surface<'_>, x: i32, y: i32, channel: usize) -> Option<u8> {
    if x < 0 || y < 0 {
        return None;
    }
    let at = pixel_offset(color, x as u32, y as u32, channel).ok()?;
    color.data.get(at).copied()
}

fn avg4(samples: [u8; 4]) -> u8 {
    let sum = u32::from(samples[0])
        + u32::from(samples[1])
        + u32::from(samples[2])
        + u32::from(samples[3]);
    let quot = sum / 4;
    let rem = sum % 4;
    let rounded = if rem > 2 || (rem == 2 && !quot.is_multiple_of(2)) {
        quot + 1
    } else {
        quot
    };
    rounded.min(255) as u8
}

fn clear_rtv(color: &mut Surface<'_>, payload: &[u8]) -> Result<(), ExecError> {
    if payload.len() != 24 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let format = read_u32(payload, 0);
    if format_code(color.format) != format {
        return Err(ExecError::UnsupportedFormat);
    }
    let rect = Rect {
        x: read_i32(payload, 4),
        y: read_i32(payload, 8),
        width: read_u32(payload, 12),
        height: read_u32(payload, 16),
    };
    let rgba = [payload[20], payload[21], payload[22], payload[23]];
    let pixel = pack(color.format, rgba);
    clear(color, rect, &pixel).map_err(ExecError::Surface)
}

fn clear_dsv(
    width: u32,
    height: u32,
    depth: Option<&mut [u8]>,
    payload: &[u8],
    format: u8,
) -> Result<(), ExecError> {
    if payload.len() != 20 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let Some(depth) = depth else {
        return Ok(());
    };
    let bpp = depth_bpp(format);
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
    let need = pixels
        .checked_mul(bpp)
        .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
    if depth.len() < need {
        return Err(ExecError::Surface(SurfaceError::BufferTooSmall));
    }
    let x0 = read_i32(payload, 0).max(0) as u32;
    let y0 = read_i32(payload, 4).max(0) as u32;
    let w = read_u32(payload, 8);
    let h = read_u32(payload, 12);
    let value = payload[16];
    let z = (value as f32) / 255.0;
    let x1 = x0.saturating_add(w).min(width);
    let y1 = y0.saturating_add(h).min(height);
    for y in y0..y1 {
        for x in x0..x1 {
            let index = (y as usize) * (width as usize) + x as usize;
            let at = index * bpp;
            if format == 0 {
                if let Some(byte) = depth.get_mut(index) {
                    *byte = value;
                }
            } else if let Some(slot) = depth.get_mut(at..at + bpp) {
                encode_depth(format, slot, z);
            }
        }
    }
    Ok(())
}

fn copy_sub(color: &mut Surface<'_>, payload: &[u8]) -> Result<(), ExecError> {
    if payload.len() != 24 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let src = Rect {
        x: read_i32(payload, 0),
        y: read_i32(payload, 4),
        width: read_u32(payload, 8),
        height: read_u32(payload, 12),
    };
    let dst_x = read_i32(payload, 16);
    let dst_y = read_i32(payload, 20);
    let desc = SurfaceDesc {
        width: color.width,
        height: color.height,
        pitch_bytes: color.pitch_bytes,
        format: color.format,
        byte_offset: 0,
    };
    copy_rect_same(color.data, desc, dst_x, dst_y, desc, src).map_err(ExecError::Surface)
}

fn load_vertices(
    payload: &[u8],
    scratch: &mut [f32],
    rgba: &mut [u8; 4],
    floats: usize,
) -> Result<u16, ExecError> {
    if payload.len() < 6 || floats == 0 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    *rgba = [payload[0], payload[1], payload[2], payload[3]];
    let count = u16::from_le_bytes([payload[4], payload[5]]);
    let width = floats * 4;
    let need = 6 + (count as usize) * width;
    if payload.len() != need || count > 6 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    if scratch.len() < (count as usize) * floats {
        return Err(ExecError::ArenaTooSmall);
    }
    for index in 0..count as usize {
        for lane in 0..floats {
            let at = 6 + index * width + lane * 4;
            let raw = payload.get(at..at + 4).unwrap_or(&[0, 0, 0, 0]);
            let mut bytes = [0u8; 4];
            bytes.copy_from_slice(raw);
            scratch[index * floats + lane] = f32::from_le_bytes(bytes);
        }
    }
    Ok(count)
}

fn load_indices(payload: &[u8], dst: &mut [u32]) -> Result<u16, ExecError> {
    if payload.len() < 4 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let format = u16::from_le_bytes([payload[0], payload[1]]);
    let count = u16::from_le_bytes([payload[2], payload[3]]);
    let width = match format {
        57 => 2usize,
        42 => 4usize,
        _ => return Err(ExecError::Stream(StreamError::Corrupt)),
    };
    if count > 12 || payload.len() != 4 + (count as usize) * width {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    if dst.len() < count as usize {
        return Err(ExecError::ArenaTooSmall);
    }
    for (index, slot) in dst.iter_mut().enumerate().take(count as usize) {
        let at = 4 + index * width;
        *slot = if width == 2 {
            u32::from(u16::from_le_bytes([
                payload.get(at).copied().unwrap_or(0),
                payload.get(at + 1).copied().unwrap_or(0),
            ]))
        } else {
            read_u32(payload, at)
        };
    }
    Ok(count)
}

const VARYINGS: usize = 8;

type PsColor = ([u8; 4], [[u8; 4]; 3]);

#[derive(Clone, Copy)]
struct ShaderView<'a> {
    ps: &'a [crate::dxbc::Inst],
    vs_out: &'a [[f32; 4]],
    icb: &'a [[f32; 4]],
    cb: [&'a [u8]; 4],
    textures: [Option<&'a Surface<'a>>; 4],
    filters: [u8; 4],
    addresses: [u8; 4],
    tex_on: [bool; 4],
    samp_on: [bool; 4],
    mip_bias: [f32; 4],
    aniso: [u8; 4],
    border: [[u8; 4]; 4],
    srgb: [bool; 4],
    mips: [u8; 4],
    budget: u32,
}

struct Paint<'color, 'data, 'depth, 'tex, 'pipe, 'sh, 'mrt> {
    color: &'color mut Surface<'data>,
    depth: Option<&'depth mut [u8]>,
    texture: Option<&'tex Surface<'tex>>,
    pipe: &'pipe Pipe,
    scissor: Option<crate::state::Scissor>,
    rgba: [u8; 4],
    shader: Option<&'sh ShaderView<'sh>>,
    mrt: &'mrt mut [[u8; 4]],
}

#[allow(clippy::too_many_arguments)]
fn raster(
    tracker: &PipelineTracker,
    color: &mut Surface<'_>,
    depth: Option<&mut [u8]>,
    texture: Option<&Surface<'_>>,
    scratch: &[f32],
    indices: &[u32],
    pipe: &Pipe,
    vert_count: u16,
    stride: u16,
    rgba: [u8; 4],
    payload: &[u8],
    indexed: bool,
    shader: Option<&ShaderView<'_>>,
    mrt: &mut [[u8; 4]],
) -> Result<(), ExecError> {
    if !matches!(color.format, Format::B8G8R8A8 | Format::R8G8B8A8) {
        return Err(ExecError::UnsupportedFormat);
    }
    let (count, start, base) = if indexed {
        if payload.len() != 12 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        let count = read_u32(payload, 0);
        let start = read_u32(payload, 4);
        let base = read_i32(payload, 8);
        let end = (start as u64).saturating_add(count as u64);
        if end > indices.len() as u64 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        (count, start, base)
    } else {
        if payload.len() != 8 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        let count = read_u32(payload, 0);
        let start = read_u32(payload, 4);
        let end = (start as u64).saturating_add(count as u64);
        if end > u64::from(vert_count) {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        (count, start, 0)
    };
    let viewport = tracker.viewport(0).unwrap_or(crate::state::Viewport {
        x: 0.0,
        y: 0.0,
        width: color.width as f32,
        height: color.height as f32,
        min_depth: 0.0,
        max_depth: 1.0,
    });
    let mut paint = Paint {
        color,
        depth,
        texture,
        pipe,
        scissor: tracker.scissor(0),
        rgba,
        shader,
        mrt,
    };
    let outs = shader.map(|view| view.vs_out);
    let topo = tracker.topology();
    match topo {
        2 => {
            let mut i = 0u32;
            while i + 1 < count {
                if let (Some(a), Some(b)) = (
                    placed(
                        scratch, indices, vert_count, stride, start, base, i, indexed, &viewport,
                        outs,
                    ),
                    placed(
                        scratch,
                        indices,
                        vert_count,
                        stride,
                        start,
                        base,
                        i + 1,
                        indexed,
                        &viewport,
                        outs,
                    ),
                ) {
                    stroke(&mut paint, a.xy, b.xy);
                }
                i += 2;
            }
        }
        5 => {
            if count >= 3 {
                for i in 0..count - 2 {
                    emit_tri(
                        &mut paint, scratch, indices, vert_count, stride, start, base, i, indexed,
                        &viewport, outs,
                    )?;
                }
            }
        }
        _ => {
            let mut i = 0u32;
            while i + 2 < count {
                emit_tri(
                    &mut paint, scratch, indices, vert_count, stride, start, base, i, indexed,
                    &viewport, outs,
                )?;
                i += 3;
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Vert {
    xy: (f32, f32),
    uv: (f32, f32),
    slot: u32,
}

#[allow(clippy::too_many_arguments)]
fn placed(
    scratch: &[f32],
    indices: &[u32],
    vert_count: u16,
    stride: u16,
    start: u32,
    base: i32,
    slot: u32,
    indexed: bool,
    viewport: &crate::state::Viewport,
    outs: Option<&[[f32; 4]]>,
) -> Option<Vert> {
    let index = if indexed {
        let raw = *indices.get((start as usize).saturating_add(slot as usize))?;
        let shifted = (raw as i64).checked_add(base as i64)?;
        if shifted < 0 {
            return None;
        }
        shifted as u32
    } else {
        start.saturating_add(slot)
    };
    if index >= u32::from(vert_count) {
        return None;
    }
    let floats = stride as usize;
    let at = (index as usize).checked_mul(floats)?;
    let x = *scratch.get(at)?;
    let y = *scratch.get(at.saturating_add(1))?;
    let u = if floats >= 4 {
        scratch.get(at.saturating_add(2)).copied().unwrap_or(0.0)
    } else {
        0.0
    };
    let v = if floats >= 4 {
        scratch.get(at.saturating_add(3)).copied().unwrap_or(0.0)
    } else {
        0.0
    };
    let (sx, sy) = if let Some(table) = outs {
        let row = table.get(index as usize * VARYINGS)?;
        (row[0], row[1])
    } else {
        (x, y)
    };
    let xy = screen(sx, sy, viewport)?;
    Some(Vert {
        xy,
        uv: (u, v),
        slot: index,
    })
}

#[allow(clippy::too_many_arguments)]
fn emit_tri(
    paint: &mut Paint<'_, '_, '_, '_, '_, '_, '_>,
    scratch: &[f32],
    indices: &[u32],
    vert_count: u16,
    stride: u16,
    start: u32,
    base: i32,
    slot: u32,
    indexed: bool,
    viewport: &crate::state::Viewport,
    outs: Option<&[[f32; 4]]>,
) -> Result<(), ExecError> {
    let Some(a) = placed(
        scratch, indices, vert_count, stride, start, base, slot, indexed, viewport, outs,
    ) else {
        return Ok(());
    };
    let Some(b) = placed(
        scratch,
        indices,
        vert_count,
        stride,
        start,
        base,
        slot + 1,
        indexed,
        viewport,
        outs,
    ) else {
        return Ok(());
    };
    let Some(c) = placed(
        scratch,
        indices,
        vert_count,
        stride,
        start,
        base,
        slot + 2,
        indexed,
        viewport,
        outs,
    ) else {
        return Ok(());
    };
    if !facing_ok(a.xy, b.xy, c.xy, paint.pipe) {
        return Ok(());
    }
    fill_triangle(paint, a, b, c)
}

fn screen(ndc_x: f32, ndc_y: f32, viewport: &crate::state::Viewport) -> Option<(f32, f32)> {
    if !ndc_x.is_finite() || !ndc_y.is_finite() {
        return None;
    }
    let x = viewport.x + (ndc_x + 1.0) * 0.5 * viewport.width;
    let y = viewport.y + (1.0 - ndc_y) * 0.5 * viewport.height;
    if x.is_finite() && y.is_finite() {
        Some((x, y))
    } else {
        None
    }
}

fn facing_ok(a: (f32, f32), b: (f32, f32), c: (f32, f32), pipe: &Pipe) -> bool {
    let area = edge(a, b, c.0, c.1);
    if !area.is_finite() || area == 0.0 {
        return false;
    }
    let positive = area > 0.0;
    let front = if pipe.front_ccw { positive } else { !positive };
    match pipe.cull {
        1 => front,
        2 => !front,
        _ => true,
    }
}

fn fill_triangle(
    paint: &mut Paint<'_, '_, '_, '_, '_, '_, '_>,
    a: Vert,
    b: Vert,
    c: Vert,
) -> Result<(), ExecError> {
    let width = paint.color.width;
    let height = paint.color.height;
    for y in 0..height {
        for x in 0..width {
            if let Some(rect) = paint.scissor
                && ((x as i32) < rect.left
                    || (y as i32) < rect.top
                    || (x as i32) >= rect.right
                    || (y as i32) >= rect.bottom)
            {
                continue;
            }
            if !fixed_scissor_allows(paint.pipe, x, y, width, height) {
                continue;
            }
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            if !covered(a.xy, b.xy, c.xy, px, py) {
                continue;
            }
            let uv = bary_uv(a, b, c, px, py);
            if let Some(view) = paint.shader {
                if view.ps.is_empty() {
                    shade(paint, x, y, uv);
                    continue;
                }
                match eval_ps(view, a, b, c, px, py)? {
                    None => continue,
                    Some((rgba, extra)) => {
                        shade_rgba(paint, x, y, rgba);
                        store_mrt(
                            paint.mrt,
                            paint.color.width,
                            paint.color.height,
                            x,
                            y,
                            extra,
                        );
                    }
                }
            } else {
                shade(paint, x, y, uv);
            }
        }
    }
    Ok(())
}

fn stroke(paint: &mut Paint<'_, '_, '_, '_, '_, '_, '_>, a: (f32, f32), b: (f32, f32)) {
    if !a.0.is_finite() || !a.1.is_finite() || !b.0.is_finite() || !b.1.is_finite() {
        return;
    }
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    if !dx.is_finite() || !dy.is_finite() {
        return;
    }
    let span = dx.abs().max(dy.abs());
    let limit = paint
        .color
        .width
        .saturating_add(paint.color.height)
        .saturating_add(1);
    let steps = if span.is_finite() {
        let rounded = span.ceil();
        if rounded.is_finite() && rounded > 0.0 {
            (rounded as u32).min(limit).max(1)
        } else {
            1
        }
    } else {
        1
    };
    for i in 0..=steps {
        let t = (i as f32) / (steps as f32);
        let x = a.0 + dx * t;
        let y = a.1 + dy * t;
        if !x.is_finite() || !y.is_finite() {
            continue;
        }
        let px = x.floor();
        let py = y.floor();
        if !px.is_finite() || !py.is_finite() || px < 0.0 || py < 0.0 {
            continue;
        }
        let ix = px as u32;
        let iy = py as u32;
        if ix >= paint.color.width || iy >= paint.color.height {
            continue;
        }
        if rejected_by_scissor(paint.scissor, ix, iy)
            || !fixed_scissor_allows(paint.pipe, ix, iy, paint.color.width, paint.color.height)
        {
            continue;
        }
        shade(paint, ix, iy, None);
    }
}

fn rejected_by_scissor(scissor: Option<crate::state::Scissor>, x: u32, y: u32) -> bool {
    let Some(rect) = scissor else {
        return false;
    };
    (x as i32) < rect.left
        || (y as i32) < rect.top
        || (x as i32) >= rect.right
        || (y as i32) >= rect.bottom
}

fn shade(paint: &mut Paint<'_, '_, '_, '_, '_, '_, '_>, x: u32, y: u32, uv: Option<(f32, f32)>) {
    let src = if paint.pipe.textured {
        match (paint.texture, uv) {
            (Some(tex), Some((u, v))) => sample(tex, u, v, paint.pipe.filter, paint.pipe.address),
            _ => [0, 0, 0, 0],
        }
    } else {
        paint.rgba
    };
    shade_rgba(paint, x, y, src);
}

fn shade_rgba(paint: &mut Paint<'_, '_, '_, '_, '_, '_, '_>, x: u32, y: u32, src: [u8; 4]) {
    if !coverage_pass(
        paint.depth.as_deref_mut(),
        paint.color.width,
        x,
        y,
        paint.pipe,
    ) {
        return;
    }
    let bpp = paint.color.format.bytes_per_pixel() as usize;
    let pitch = paint.color.pitch_bytes as usize;
    let offset = (y as usize) * pitch + (x as usize) * bpp;
    let Some(dst) = paint.color.data.get_mut(offset..offset + bpp) else {
        return;
    };
    let current = unpack(paint.color.format, dst);
    let blended = blend_bytes(src, current, paint.pipe);
    let packed = pack(paint.color.format, blended);
    let Some(dst) = paint.color.data.get_mut(offset..offset + bpp) else {
        return;
    };
    if packed.len() >= bpp {
        dst.copy_from_slice(&packed[..bpp]);
    }
}

fn covered(a: (f32, f32), b: (f32, f32), c: (f32, f32), px: f32, py: f32) -> bool {
    if !px.is_finite() || !py.is_finite() {
        return false;
    }
    let e0 = edge(a, b, px, py);
    let e1 = edge(b, c, px, py);
    let e2 = edge(c, a, px, py);
    if !e0.is_finite() || !e1.is_finite() || !e2.is_finite() {
        return false;
    }
    let area = edge(a, b, c.0, c.1);
    if !area.is_finite() || area == 0.0 {
        return false;
    }
    let positive = area > 0.0;
    edge_in(e0, a, b, positive) && edge_in(e1, b, c, positive) && edge_in(e2, c, a, positive)
}

fn edge_in(value: f32, start: (f32, f32), end: (f32, f32), positive: bool) -> bool {
    let inside = if positive { value > 0.0 } else { value < 0.0 };
    inside || (value == 0.0 && top_left(start, end))
}

/// Y-down. A left edge walks downward. A top edge is horizontal and walks left.
fn top_left(start: (f32, f32), end: (f32, f32)) -> bool {
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    dy > 0.0 || (dy == 0.0 && dx < 0.0)
}

fn edge(p: (f32, f32), q: (f32, f32), px: f32, py: f32) -> f32 {
    (q.0 - p.0) * (py - p.1) - (q.1 - p.1) * (px - p.0)
}

fn bary_uv(a: Vert, b: Vert, c: Vert, px: f32, py: f32) -> Option<(f32, f32)> {
    let area = edge(a.xy, b.xy, c.xy.0, c.xy.1);
    if !area.is_finite() || area == 0.0 {
        return None;
    }
    let w0 = edge(b.xy, c.xy, px, py) / area;
    let w1 = edge(c.xy, a.xy, px, py) / area;
    let w2 = edge(a.xy, b.xy, px, py) / area;
    if !w0.is_finite() || !w1.is_finite() || !w2.is_finite() {
        return None;
    }
    Some((
        w0 * a.uv.0 + w1 * b.uv.0 + w2 * c.uv.0,
        w0 * a.uv.1 + w1 * b.uv.1 + w2 * c.uv.1,
    ))
}

fn depth_bpp(format: u8) -> usize {
    match format {
        1 => 2,
        2 | 3 => 4,
        _ => 1,
    }
}

fn encode_depth(format: u8, slot: &mut [u8], z: f32) {
    if !z.is_finite() {
        return;
    }
    let z = z.clamp(0.0, 1.0);
    match format {
        1 => {
            let q = (z * 65535.0).round() as u16;
            if let Some(dst) = slot.get_mut(..2) {
                dst.copy_from_slice(&q.to_le_bytes());
            }
        }
        2 => {
            let q = ((z * 16777215.0).round() as u32) & 0x00ff_ffff;
            let stencil = u32::from(slot.get(3).copied().unwrap_or(0));
            let packed = q | (stencil << 24);
            if let Some(dst) = slot.get_mut(..4) {
                dst.copy_from_slice(&packed.to_le_bytes());
            }
        }
        3 => {
            if let Some(dst) = slot.get_mut(..4) {
                dst.copy_from_slice(&z.to_le_bytes());
            }
        }
        _ => {}
    }
}

fn decode_depth(format: u8, slot: &[u8]) -> f32 {
    match format {
        1 => {
            let raw = u16::from_le_bytes([
                slot.first().copied().unwrap_or(0),
                slot.get(1).copied().unwrap_or(0),
            ]);
            f32::from(raw) / 65535.0
        }
        2 => (read_u32(slot, 0) & 0x00ff_ffff) as f32 / 16777215.0,
        3 => read_f32(slot, 0),
        _ => 0.0,
    }
}

fn store_mrt(mrt: &mut [[u8; 4]], width: u32, height: u32, x: u32, y: u32, extra: [[u8; 4]; 3]) {
    let pixels = (width as usize).saturating_mul(height as usize);
    let index = (y as usize)
        .saturating_mul(width as usize)
        .saturating_add(x as usize);
    for (target, pixel) in extra.iter().enumerate() {
        let at = index.saturating_add(target.saturating_mul(pixels));
        if let Some(slot) = mrt.get_mut(at) {
            *slot = *pixel;
        }
    }
}

fn clear_stencil(
    width: u32,
    height: u32,
    depth: Option<&mut [u8]>,
    payload: &[u8],
    format: u8,
) -> Result<(), ExecError> {
    if payload.len() != 20 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    if format != 2 {
        return Ok(());
    }
    let Some(depth) = depth else {
        return Ok(());
    };
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
    let need = pixels
        .checked_mul(4)
        .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
    if depth.len() < need {
        return Err(ExecError::Surface(SurfaceError::BufferTooSmall));
    }
    let x0 = read_i32(payload, 0).max(0) as u32;
    let y0 = read_i32(payload, 4).max(0) as u32;
    let x1 = x0.saturating_add(read_u32(payload, 8)).min(width);
    let y1 = y0.saturating_add(read_u32(payload, 12)).min(height);
    let value = payload[16];
    for y in y0..y1 {
        for x in x0..x1 {
            let index = (y as usize) * (width as usize) + (x as usize);
            let at = index * 4 + 3;
            if let Some(byte) = depth.get_mut(at) {
                *byte = value;
            }
        }
    }
    Ok(())
}

fn coverage_pass(depth: Option<&mut [u8]>, width: u32, x: u32, y: u32, pipe: &Pipe) -> bool {
    if !(pipe.stencil_on && pipe.depth_fmt == 2) {
        return depth_pass(depth, width, x, y, pipe);
    }
    let Some(buf) = depth else {
        return false;
    };
    let index = (y as usize)
        .saturating_mul(width as usize)
        .saturating_add(x as usize);
    let at = index.saturating_mul(4);
    let Some(slot) = buf.get_mut(at..at + 4) else {
        return false;
    };
    let old_s = slot.get(3).copied().unwrap_or(0);
    let masked_ref = pipe.stencil_ref & pipe.stencil_read;
    let masked_s = old_s & pipe.stencil_read;
    if !cmp_mask(pipe.stencil_func, masked_ref, masked_s) {
        write_stencil(
            slot,
            old_s,
            pipe.stencil_fail,
            pipe.stencil_ref,
            pipe.stencil_write,
        );
        return false;
    }
    let depth_ok = if pipe.depth_on {
        if let Some(z) = depth_sample(pipe) {
            let old = decode_depth(pipe.depth_fmt, slot);
            let pass = cmp_depth(pipe.depth_func, z, old);
            if pass && pipe.depth_write {
                encode_depth(pipe.depth_fmt, slot, z);
            }
            pass
        } else {
            false
        }
    } else {
        true
    };
    let op = if depth_ok {
        pipe.stencil_pass
    } else {
        pipe.stencil_zfail
    };
    let current = slot.get(3).copied().unwrap_or(old_s);
    write_stencil(slot, current, op, pipe.stencil_ref, pipe.stencil_write);
    depth_ok
}

fn write_stencil(slot: &mut [u8], old: u8, op: u8, reference: u8, write_mask: u8) {
    let computed = match op {
        2 => 0,
        3 => reference,
        4 => old.saturating_add(1),
        5 => old.saturating_sub(1),
        6 => !old,
        7 => old.wrapping_add(1),
        8 => old.wrapping_sub(1),
        _ => old,
    };
    let merged = (old & !write_mask) | (computed & write_mask);
    if let Some(byte) = slot.get_mut(3) {
        *byte = merged;
    }
}

fn cmp_mask(func: u8, new: u8, old: u8) -> bool {
    match func {
        1 => false,
        2 => new < old,
        3 => new == old,
        4 => new <= old,
        5 => new > old,
        6 => new != old,
        7 => new >= old,
        8 => true,
        _ => false,
    }
}

fn depth_pass(depth: Option<&mut [u8]>, width: u32, x: u32, y: u32, pipe: &Pipe) -> bool {
    if !pipe.depth_on {
        return true;
    }
    let Some(z) = depth_sample(pipe) else {
        return false;
    };
    let Some(buf) = depth else {
        return false;
    };
    let bpp = depth_bpp(pipe.depth_fmt);
    let index = (y as usize)
        .saturating_mul(width as usize)
        .saturating_add(x as usize);
    let at = index.saturating_mul(bpp);
    let Some(slot) = buf.get_mut(at..at + bpp) else {
        return false;
    };
    let old = decode_depth(pipe.depth_fmt, slot);
    let pass = cmp_depth(pipe.depth_func, z, old);
    if pass && pipe.depth_write {
        encode_depth(pipe.depth_fmt, slot, z);
    }
    pass
}

fn depth_sample(pipe: &Pipe) -> Option<f32> {
    if !pipe.prim_z.is_finite() {
        return None;
    }
    let units = (pipe.depth_bias as f32) * (1.0 / 16_777_216.0);
    let slope = if pipe.depth_slope.is_finite() {
        pipe.depth_slope
    } else {
        0.0
    };
    let mut offset = units + slope;
    if !offset.is_finite() {
        return None;
    }
    let limit = if pipe.depth_clamp.is_finite() {
        pipe.depth_clamp.clamp(0.0, 1.0)
    } else {
        0.0
    };
    offset = offset.clamp(-limit, limit);
    let z = pipe.prim_z + offset;
    if z.is_finite() {
        Some(z.clamp(0.0, 1.0))
    } else {
        None
    }
}

fn cmp_depth(func: u8, new: f32, old: f32) -> bool {
    if !old.is_finite() {
        return func == 8;
    }
    match func {
        1 => false,
        2 => new < old,
        3 => new == old,
        4 => new <= old,
        5 => new > old,
        6 => new != old,
        7 => new >= old,
        8 => true,
        _ => false,
    }
}

fn blend_bytes(src: [u8; 4], dst: [u8; 4], pipe: &Pipe) -> [u8; 4] {
    let mixed = if pipe.blend_on {
        let s = to_unit(src);
        let d = to_unit(dst);
        let mut out = [0u8; 4];
        for ch in 0..4 {
            let fs = factor(pipe.src_factor, ch, s, d, pipe.blend_const);
            let fd = factor(pipe.dst_factor, ch, s, d, pipe.blend_const);
            let value = match pipe.blend_op {
                2 => fs * s[ch] - fd * d[ch],
                3 => fd * d[ch] - fs * s[ch],
                4 => s[ch].min(d[ch]),
                5 => s[ch].max(d[ch]),
                _ => fs * s[ch] + fd * d[ch],
            };
            out[ch] = to_byte(value);
        }
        out
    } else {
        src
    };
    apply_mask(mixed, dst, pipe.write_mask)
}

fn to_unit(px: [u8; 4]) -> [f32; 4] {
    [
        f32::from(px[0]) / 255.0,
        f32::from(px[1]) / 255.0,
        f32::from(px[2]) / 255.0,
        f32::from(px[3]) / 255.0,
    ]
}

fn to_byte(v: f32) -> u8 {
    if !v.is_finite() {
        return 0;
    }
    let rounded = (v.clamp(0.0, 1.0) * 255.0).round();
    if rounded <= 0.0 {
        0
    } else if rounded >= 255.0 {
        255
    } else {
        rounded as u8
    }
}

fn factor(kind: u8, ch: usize, src: [f32; 4], dst: [f32; 4], blend: [f32; 4]) -> f32 {
    let finite = |value: f32| {
        if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    match kind {
        1 => 0.0,
        2 => 1.0,
        3 => src[ch],
        4 => 1.0 - src[ch],
        5 => src[3],
        6 => 1.0 - src[3],
        7 => dst[3],
        8 => 1.0 - dst[3],
        9 => dst[ch],
        10 => 1.0 - dst[ch],
        11 => finite(blend[ch]),
        12 => 1.0 - finite(blend[ch]),
        _ => 1.0,
    }
}

fn fixed_scissor_allows(pipe: &Pipe, x: u32, y: u32, width: u32, height: u32) -> bool {
    if !pipe.scissor_on {
        return true;
    }
    let left = pipe.sc_left.max(0);
    let top = pipe.sc_top.max(0);
    let right = pipe.sc_right.min(width as i32);
    let bottom = pipe.sc_bottom.min(height as i32);
    (x as i32) >= left && (x as i32) < right && (y as i32) >= top && (y as i32) < bottom
}

fn apply_mask(src: [u8; 4], dst: [u8; 4], mask: u8) -> [u8; 4] {
    let mut out = dst;
    for ch in 0..4 {
        if mask & (1 << ch) != 0 {
            out[ch] = src[ch];
        }
    }
    out
}

#[derive(Clone, Copy)]
pub(crate) struct SampleQuery {
    pub u: f32,
    pub v: f32,
    pub dudx: f32,
    pub dvdx: f32,
    pub dudy: f32,
    pub dvdy: f32,
    pub filter: u8,
    pub address: u8,
    pub bias: f32,
    pub explicit: Option<f32>,
    pub aniso: u8,
    pub border: [u8; 4],
    pub srgb: bool,
    pub mips: u8,
}

pub(crate) fn texture_lod(
    dudx: f32,
    dvdx: f32,
    dudy: f32,
    dvdy: f32,
    w: u32,
    h: u32,
    aniso: bool,
) -> f32 {
    let axis = |du: f32, dv: f32| {
        let x = du * w as f32;
        let y = dv * h as f32;
        let rho = (x * x + y * y).sqrt();
        if rho.is_finite() {
            rho
        } else {
            0.0
        }
    };
    let rho_x = axis(dudx, dvdx);
    let rho_y = axis(dudy, dvdy);
    let rho = if aniso {
        rho_x.min(rho_y)
    } else {
        rho_x.max(rho_y)
    };
    if rho <= 1.0 || !rho.is_finite() {
        0.0
    } else {
        rho.log2()
    }
}

pub(crate) fn sample_ref(tex: &Surface<'_>, query: SampleQuery) -> [f32; 4] {
    if tex.width == 0 || tex.height == 0 || !query.u.is_finite() || !query.v.is_finite() {
        return [0.0; 4];
    }
    let aniso = query.filter == 2 && query.aniso >= 2;
    let mut lod = query.explicit.unwrap_or_else(|| {
        texture_lod(
            query.dudx, query.dvdx, query.dudy, query.dvdy, tex.width, tex.height, aniso,
        )
    });
    if query.explicit.is_none() {
        lod += if query.bias.is_finite() {
            query.bias
        } else {
            0.0
        };
    }
    if !lod.is_finite() || lod < 0.0 {
        lod = 0.0;
    }
    let levels = u32::from(query.mips.clamp(1, 4));
    let level = (lod.floor() as u32).min(levels.saturating_sub(1));
    if level == 0 && query.filter <= 1 && query.address <= 2 && !query.srgb && !aniso {
        return to_unit(sample(tex, query.u, query.v, query.filter, query.address));
    }
    let Some((width, height, origin)) = mip_origin(tex, level) else {
        return [0.0; 4];
    };
    let filter = if query.filter == 0 { 0 } else { 1 };
    let first = filtered_mip(tex, origin, width, height, query, filter);
    if aniso {
        let (du, dv) = aniso_offset(query, tex.width, tex.height);
        let shifted = SampleQuery {
            u: query.u + du,
            v: query.v + dv,
            ..query
        };
        let second = filtered_mip(tex, origin, width, height, shifted, filter);
        let mut mixed = [0f32; 4];
        for lane in 0..4 {
            mixed[lane] = (first[lane] + second[lane]) * 0.5;
        }
        mixed
    } else {
        first
    }
}

fn aniso_offset(query: SampleQuery, width: u32, height: u32) -> (f32, f32) {
    let rx = (query.dudx * width as f32).abs();
    let ry = (query.dvdy * height as f32).abs();
    if rx >= ry && width > 0 {
        (0.5 / width as f32, 0.0)
    } else if height > 0 {
        (0.0, 0.5 / height as f32)
    } else {
        (0.0, 0.0)
    }
}

fn mip_origin(tex: &Surface<'_>, level: u32) -> Option<(u32, u32, usize)> {
    let bpp = tex.format.bytes_per_pixel() as usize;
    if level == 0 {
        return Some((tex.width, tex.height, 0));
    }
    if tex.pitch_bytes != tex.width.saturating_mul(tex.format.bytes_per_pixel()) {
        return None;
    }
    let mut width = tex.width;
    let mut height = tex.height;
    let mut origin = 0usize;
    for _ in 0..level {
        let bytes = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(bpp)?;
        origin = origin.checked_add(bytes)?;
        width = (width / 2).max(1);
        height = (height / 2).max(1);
    }
    Some((width, height, origin))
}

fn filtered_mip(
    tex: &Surface<'_>,
    origin: usize,
    width: u32,
    height: u32,
    query: SampleQuery,
    filter: u8,
) -> [f32; 4] {
    if filter == 0 {
        if query.address == 3
            && (query.u < 0.0 || query.v < 0.0 || query.u >= 1.0 || query.v >= 1.0)
        {
            return decode_texel(query.border, false);
        }
        let x = map_texel(
            query.u,
            width,
            if query.address == 3 { 1 } else { query.address },
        );
        let y = map_texel(
            query.v,
            height,
            if query.address == 3 { 1 } else { query.address },
        );
        return decode_texel(read_mip(tex, origin, width, x, y), query.srgb);
    }
    let x = map_cont(
        query.u,
        width,
        if query.address == 3 { 1 } else { query.address },
    ) - 0.5;
    let y = map_cont(
        query.v,
        height,
        if query.address == 3 { 1 } else { query.address },
    ) - 0.5;
    if !x.is_finite() || !y.is_finite() {
        return [0.0; 4];
    }
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let fx = (x - x0 as f32).clamp(0.0, 1.0);
    let fy = (y - y0 as f32).clamp(0.0, 1.0);
    let tap = |ix: i32, iy: i32| {
        decode_texel(
            read_address(
                tex,
                origin,
                width,
                height,
                ix,
                iy,
                query.address,
                query.border,
            ),
            query.srgb,
        )
    };
    let c00 = tap(x0, y0);
    let c10 = tap(x0.saturating_add(1), y0);
    let c01 = tap(x0, y0.saturating_add(1));
    let c11 = tap(x0.saturating_add(1), y0.saturating_add(1));
    let mut out = [0f32; 4];
    for ch in 0..4 {
        let top = c00[ch] * (1.0 - fx) + c10[ch] * fx;
        let bot = c01[ch] * (1.0 - fx) + c11[ch] * fx;
        out[ch] = top * (1.0 - fy) + bot * fy;
    }
    out
}

fn decode_texel(px: [u8; 4], srgb: bool) -> [f32; 4] {
    let unit = to_unit(px);
    if srgb {
        [
            srgb_to_linear(unit[0]),
            srgb_to_linear(unit[1]),
            srgb_to_linear(unit[2]),
            unit[3],
        ]
    } else {
        unit
    }
}

fn srgb_to_linear(value: f32) -> f32 {
    if !value.is_finite() || value <= 0.0 {
        return 0.0;
    }
    if value >= 1.0 {
        return 1.0;
    }
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn read_mip(tex: &Surface<'_>, origin: usize, width: u32, x: u32, y: u32) -> [u8; 4] {
    let bpp = tex.format.bytes_per_pixel() as usize;
    let at = origin
        .saturating_add(
            (y as usize)
                .saturating_mul(width as usize)
                .saturating_mul(bpp),
        )
        .saturating_add((x as usize).saturating_mul(bpp));
    let mut raw = [0u8; 4];
    if let Some(src) = tex.data.get(at..at + bpp) {
        let n = bpp.min(4);
        raw[..n].copy_from_slice(&src[..n]);
    }
    unpack(tex.format, &raw)
}

#[allow(clippy::too_many_arguments)]
fn read_address(
    tex: &Surface<'_>,
    origin: usize,
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    address: u8,
    border: [u8; 4],
) -> [u8; 4] {
    if address == 3 && (x < 0 || y < 0 || x as u32 >= width || y as u32 >= height) {
        return border;
    }
    let mode = if address == 3 { 1 } else { address };
    read_mip(
        tex,
        origin,
        width,
        index_mode(x, width, mode),
        index_mode(y, height, mode),
    )
}

pub(crate) fn sample(tex: &Surface<'_>, u: f32, v: f32, filter: u8, address: u8) -> [u8; 4] {
    if tex.width == 0 || tex.height == 0 || !u.is_finite() || !v.is_finite() {
        return [0, 0, 0, 0];
    }
    if filter == 0 {
        return fetch(
            tex,
            map_texel(u, tex.width, address),
            map_texel(v, tex.height, address),
        );
    }
    let x = map_cont(u, tex.width, address) - 0.5;
    let y = map_cont(v, tex.height, address) - 0.5;
    if !x.is_finite() || !y.is_finite() {
        return [0, 0, 0, 0];
    }
    let x0 = x.floor();
    let y0 = y.floor();
    let fx = (x - x0).clamp(0.0, 1.0);
    let fy = (y - y0).clamp(0.0, 1.0);
    let c00 = to_unit(fetch_mode(tex, x0 as i32, y0 as i32, address));
    let c10 = to_unit(fetch_mode(
        tex,
        (x0 as i32).saturating_add(1),
        y0 as i32,
        address,
    ));
    let c01 = to_unit(fetch_mode(
        tex,
        x0 as i32,
        (y0 as i32).saturating_add(1),
        address,
    ));
    let c11 = to_unit(fetch_mode(
        tex,
        (x0 as i32).saturating_add(1),
        (y0 as i32).saturating_add(1),
        address,
    ));
    let mut out = [0u8; 4];
    for ch in 0..4 {
        let top = c00[ch] * (1.0 - fx) + c10[ch] * fx;
        let bot = c01[ch] * (1.0 - fx) + c11[ch] * fx;
        out[ch] = to_byte(top * (1.0 - fy) + bot * fy);
    }
    out
}

fn map_texel(t: f32, size: u32, mode: u8) -> u32 {
    if size == 0 || !t.is_finite() {
        return 0;
    }
    let coord = map_cont(t, size, mode);
    let mut i = coord.floor() as i32;
    if !coord.is_finite() {
        return 0;
    }
    if coord >= size as f32 {
        i = size as i32 - 1;
    }
    index_mode(i, size, mode)
}

fn map_cont(t: f32, size: u32, mode: u8) -> f32 {
    let s = size as f32;
    match mode {
        0 => wrap01(t) * s,
        2 => mirror01(t) * s,
        _ => t.clamp(0.0, 1.0) * s,
    }
}

fn wrap01(t: f32) -> f32 {
    let x = t.rem_euclid(1.0);
    if x.is_finite() && (0.0..1.0).contains(&x) {
        x
    } else {
        0.0
    }
}

fn mirror01(t: f32) -> f32 {
    let m = t.rem_euclid(2.0);
    if !m.is_finite() {
        return 0.0;
    }
    let x = if m <= 1.0 { m } else { 2.0 - m };
    if x >= 1.0 {
        0.0
    } else {
        x
    }
}

pub(crate) fn fetch(tex: &Surface<'_>, x: u32, y: u32) -> [u8; 4] {
    let bpp = tex.format.bytes_per_pixel() as usize;
    let at = (y as usize) * (tex.pitch_bytes as usize) + (x as usize) * bpp;
    let mut raw = [0u8; 4];
    if let Some(src) = tex.data.get(at..at + bpp) {
        let n = bpp.min(4);
        raw[..n].copy_from_slice(&src[..n]);
    }
    unpack(tex.format, &raw)
}

fn fetch_mode(tex: &Surface<'_>, x: i32, y: i32, mode: u8) -> [u8; 4] {
    fetch(
        tex,
        index_mode(x, tex.width, mode),
        index_mode(y, tex.height, mode),
    )
}

fn index_mode(i: i32, size: u32, mode: u8) -> u32 {
    if size == 0 || size > i32::MAX as u32 {
        return 0;
    }
    let n = size as i32;
    match mode {
        0 => {
            let mut m = i % n;
            if m < 0 {
                m += n;
            }
            m as u32
        }
        2 => {
            let period = n.saturating_mul(2).max(1);
            let mut m = i % period;
            if m < 0 {
                m += period;
            }
            if m >= n {
                (period - 1 - m) as u32
            } else {
                m as u32
            }
        }
        _ => i.clamp(0, n - 1) as u32,
    }
}

fn unpack(format: Format, px: &[u8]) -> [u8; 4] {
    let b0 = px.first().copied().unwrap_or(0);
    let b1 = px.get(1).copied().unwrap_or(0);
    let b2 = px.get(2).copied().unwrap_or(0);
    let b3 = px.get(3).copied().unwrap_or(255);
    match format {
        Format::B8G8R8A8 => [b2, b1, b0, b3],
        _ => [b0, b1, b2, b3],
    }
}

fn pack(format: Format, rgba: [u8; 4]) -> [u8; 4] {
    match format {
        Format::B8G8R8A8 => [rgba[2], rgba[1], rgba[0], rgba[3]],
        _ => rgba,
    }
}

fn format_code(format: Format) -> u32 {
    match format {
        Format::B8G8R8A8 => 0,
        Format::R8G8B8A8 => 1,
        _ => 0xff,
    }
}

fn read_u32(bytes: &[u8], at: usize) -> u32 {
    let mut raw = [0u8; 4];
    if let Some(src) = bytes.get(at..at + 4) {
        raw.copy_from_slice(src);
    }
    u32::from_le_bytes(raw)
}

fn read_i32(bytes: &[u8], at: usize) -> i32 {
    read_u32(bytes, at) as i32
}

fn read_f32(bytes: &[u8], at: usize) -> f32 {
    f32::from_le_bytes(read_u32(bytes, at).to_le_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmdstream::{replay_limited, CmdStream, StreamError, VERSION_V2};
    use crate::surface::bind;

    fn fullscreen_pair() -> [f32; 12] {
        [
            -1.0, 1.0, 1.0, 1.0, -1.0, -1.0, 1.0, 1.0, 1.0, -1.0, -1.0, -1.0,
        ]
    }

    fn push_clear(stream: &mut CmdStream<512>, format: u32, rgba: [u8; 4], w: u32, h: u32) {
        let mut payload = [0u8; 24];
        payload[0..4].copy_from_slice(&format.to_le_bytes());
        payload[12..16].copy_from_slice(&w.to_le_bytes());
        payload[16..20].copy_from_slice(&h.to_le_bytes());
        payload[20..24].copy_from_slice(&rgba);
        stream.push(REC_CLEAR_RTV, &payload).unwrap();
    }

    fn push_viewport(stream: &mut CmdStream<512>, x: f32, y: f32, w: f32, h: f32) {
        let mut payload = [0u8; 26];
        payload[0..2].copy_from_slice(&1u16.to_le_bytes());
        payload[2..6].copy_from_slice(&x.to_le_bytes());
        payload[6..10].copy_from_slice(&y.to_le_bytes());
        payload[10..14].copy_from_slice(&w.to_le_bytes());
        payload[14..18].copy_from_slice(&h.to_le_bytes());
        payload[22..26].copy_from_slice(&1f32.to_le_bytes());
        stream
            .push(crate::cmdstream::REC_VIEWPORTS, &payload)
            .unwrap();
    }

    fn push_tris(stream: &mut CmdStream<512>, rgba: [u8; 4]) {
        let xy = fullscreen_pair();
        let mut payload = [0u8; 6 + 48];
        payload[0..4].copy_from_slice(&rgba);
        payload[4..6].copy_from_slice(&6u16.to_le_bytes());
        for (index, value) in xy.iter().enumerate() {
            let at = 6 + index * 4;
            payload[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        stream.push(REC_FF_VERTICES, &payload).unwrap();
        let mut draw = [0u8; 8];
        draw[0..4].copy_from_slice(&6u32.to_le_bytes());
        stream.push(crate::cmdstream::REC_DRAW, &draw).unwrap();
    }

    fn pixel(data: &[u8], x: usize, y: usize, pitch: usize) -> [u8; 4] {
        let at = y * pitch + x * 4;
        [data[at], data[at + 1], data[at + 2], data[at + 3]]
    }

    #[test]
    fn clear_and_triangle_pair_match_probe_pixels() {
        for (format, code, cleared, drawn) in [
            (Format::B8G8R8A8, 0, [0, 0, 255, 255], [0, 0, 255, 255]),
            (Format::R8G8B8A8, 1, [255, 0, 0, 255], [255, 0, 0, 255]),
        ] {
            let mut raw = [0u8; 16];
            let mut surface = bind(2, 2, 8, format, &mut raw).unwrap();
            let mut stream = CmdStream::<512>::new();
            push_clear(&mut stream, code, [255, 0, 0, 255], 2, 2);
            let mut scratch = [0f32; 12];
            let sum = execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
            assert_eq!(pixel(surface.data, 0, 0, 8), cleared);
            assert_eq!(pixel(surface.data, 1, 1, 8), cleared);
            assert_eq!(sum, checksum(surface.data));

            let mut raw = [0u8; 16];
            let mut surface = bind(2, 2, 8, format, &mut raw).unwrap();
            let mut stream = CmdStream::<512>::new();
            push_clear(&mut stream, code, [0, 0, 255, 255], 2, 2);
            push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
            push_tris(&mut stream, [255, 0, 0, 255]);
            execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
            assert_eq!(pixel(surface.data, 0, 0, 8), drawn);
            assert_eq!(pixel(surface.data, 1, 1, 8), drawn);
        }
    }

    #[test]
    fn scissor_and_viewport_leave_the_other_column_clear() {
        let mut scratch = [0f32; 12];
        let mut raw = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut raw).unwrap();
        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        let mut scissors = [0u8; 18];
        scissors[0..2].copy_from_slice(&1u16.to_le_bytes());
        scissors[2..6].copy_from_slice(&1i32.to_le_bytes());
        scissors[10..14].copy_from_slice(&2i32.to_le_bytes());
        scissors[14..18].copy_from_slice(&2i32.to_le_bytes());
        stream
            .push(crate::cmdstream::REC_SCISSORS, &scissors)
            .unwrap();
        push_tris(&mut stream, [255, 0, 0, 255]);
        execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [0, 0, 255, 255]);
        assert_eq!(pixel(surface.data, 1, 0, 8), [255, 0, 0, 255]);

        let mut raw = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::B8G8R8A8, &mut raw).unwrap();
        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, 0, [0, 0, 255, 255], 2, 2);
        push_viewport(&mut stream, 1.0, 0.0, 1.0, 2.0);
        push_tris(&mut stream, [255, 0, 0, 255]);
        execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [255, 0, 0, 255]);
        assert_eq!(pixel(surface.data, 1, 1, 8), [0, 0, 255, 255]);
    }

    #[test]
    fn v1_decoder_rejects_v2_header_and_v2_types() {
        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, 0, [1, 2, 3, 4], 1, 1);
        assert_eq!(
            u16::from_le_bytes(stream.bytes()[4..6].try_into().unwrap()),
            VERSION_V2
        );
        assert_eq!(
            replay_limited(stream.bytes(), &mut PipelineTracker::new(), 1),
            Err(StreamError::BadVersion)
        );
        replay_limited(stream.bytes(), &mut PipelineTracker::new(), VERSION_V2).unwrap();

        let mut v1 = CmdStream::<64>::new();
        v1.push(crate::cmdstream::REC_TOPOLOGY, &4u32.to_le_bytes())
            .unwrap();
        let mut stuffed = [0u8; 64];
        let n = v1.bytes().len();
        stuffed[..n].copy_from_slice(v1.bytes());
        stuffed[n..n + 2].copy_from_slice(&REC_CLEAR_RTV.to_le_bytes());
        stuffed[n + 2..n + 4].copy_from_slice(&24u16.to_le_bytes());
        let total = (n + 4 + 24) as u32;
        stuffed[8..12].copy_from_slice(&total.to_le_bytes());
        assert_eq!(
            replay_limited(&stuffed[..total as usize], &mut PipelineTracker::new(), 1),
            Err(StreamError::Unsupported)
        );

        let mut newer = [0u8; 64];
        newer[..n].copy_from_slice(v1.bytes());
        newer[n..n + 2].copy_from_slice(&crate::cmdstream::REC_UV_VERTICES.to_le_bytes());
        newer[n + 2..n + 4].copy_from_slice(&6u16.to_le_bytes());
        let total = (n + 4 + 6) as u32;
        newer[8..12].copy_from_slice(&total.to_le_bytes());
        assert_eq!(
            replay_limited(&newer[..total as usize], &mut PipelineTracker::new(), 1),
            Err(StreamError::Unsupported)
        );
    }

    fn push_bytes(stream: &mut CmdStream<512>, kind: u16, payload: &[u8]) {
        stream.push(kind, payload).unwrap();
    }

    fn draw_list(stream: &mut CmdStream<512>, rgba: [u8; 4], xy: &[f32]) {
        let count = (xy.len() / 2) as u16;
        let mut payload = [0u8; 6 + 48];
        payload[0..4].copy_from_slice(&rgba);
        payload[4..6].copy_from_slice(&count.to_le_bytes());
        for (index, value) in xy.iter().enumerate() {
            let at = 6 + index * 4;
            payload[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        push_bytes(stream, REC_FF_VERTICES, &payload[..6 + xy.len() * 4]);
        let mut draw = [0u8; 8];
        draw[0..4].copy_from_slice(&(count as u32).to_le_bytes());
        push_bytes(stream, crate::cmdstream::REC_DRAW, &draw);
    }

    #[test]
    fn depth_test_keeps_the_nearer_pixel() {
        let cases = [(1u8, 2usize), (2, 4), (3, 4)];
        for (format, bpp) in cases {
            let mut color = [0u8; 16];
            let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut color).unwrap();
            let mut depth = [0u8; 16];
            let mut stream = CmdStream::<512>::new();
            push_bytes(
                &mut stream,
                crate::cmdstream::REC_DEPTH_STATE,
                &[1, 1, 2, format],
            );
            let mut clear = [0u8; 20];
            clear[8..12].copy_from_slice(&2u32.to_le_bytes());
            clear[12..16].copy_from_slice(&2u32.to_le_bytes());
            clear[16] = 255;
            push_bytes(&mut stream, REC_CLEAR_DSV, &clear);
            push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
            let mut z = [0u8; 8];
            z[..4].copy_from_slice(&0.25f32.to_le_bytes());
            push_bytes(&mut stream, crate::cmdstream::REC_PRIM_DEPTH, &z);
            push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
            draw_list(&mut stream, [255, 0, 0, 255], &fullscreen_pair());
            z[..4].copy_from_slice(&0.75f32.to_le_bytes());
            push_bytes(&mut stream, crate::cmdstream::REC_PRIM_DEPTH, &z);
            draw_list(&mut stream, [0, 255, 0, 255], &fullscreen_pair());
            let mut scratch = [0f32; 12];
            execute(stream.bytes(), &mut surface, Some(&mut depth), &mut scratch).unwrap();
            assert_eq!(pixel(surface.data, 0, 0, 8), [255, 0, 0, 255]);
            let stored = match format {
                1 => u32::from(u16::from_le_bytes([depth[0], depth[1]])),
                2 => u32::from_le_bytes(depth[..4].try_into().unwrap()) & 0x00ff_ffff,
                _ => u32::from_le_bytes(depth[..4].try_into().unwrap()),
            };
            let expect = if format == 1 {
                16384
            } else if format == 2 {
                4_194_304
            } else {
                0.25f32.to_bits()
            };
            assert_eq!(stored, expect, "format {format} bpp {bpp}");
        }
    }

    #[test]
    fn depth_write_mask_leaves_the_old_depth() {
        let mut color = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut color).unwrap();
        let mut depth = [0u8; 8];
        let mut stream = CmdStream::<512>::new();
        push_bytes(
            &mut stream,
            crate::cmdstream::REC_DEPTH_STATE,
            &[1, 0, 2, 1],
        );
        let mut clear = [0u8; 20];
        clear[8..12].copy_from_slice(&2u32.to_le_bytes());
        clear[12..16].copy_from_slice(&2u32.to_le_bytes());
        clear[16] = 255;
        push_bytes(&mut stream, REC_CLEAR_DSV, &clear);
        push_clear(&mut stream, 1, [0, 0, 0, 255], 2, 2);
        let mut z = [0u8; 8];
        z[..4].copy_from_slice(&0.25f32.to_le_bytes());
        push_bytes(&mut stream, crate::cmdstream::REC_PRIM_DEPTH, &z);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        draw_list(&mut stream, [255, 0, 0, 255], &fullscreen_pair());
        let mut scratch = [0f32; 12];
        execute(stream.bytes(), &mut surface, Some(&mut depth), &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [255, 0, 0, 255]);
        assert_eq!(u16::from_le_bytes([depth[0], depth[1]]), 65535);
    }

    #[test]
    fn blend_factors_match_golden_pixels() {
        let samples = [
            (
                1u8,
                2u8,
                1u8,
                1u8,
                0x0fu8,
                [255, 0, 0, 255],
                [255, 0, 0, 255],
            ),
            (1, 5, 6, 1, 0x0f, [255, 0, 0, 128], [128, 0, 127, 191]),
            (1, 2, 2, 4, 0x0f, [255, 0, 0, 255], [0, 0, 0, 255]),
            (1, 2, 2, 5, 0x0f, [255, 0, 0, 255], [255, 0, 255, 255]),
            (1, 2, 2, 2, 0x0f, [255, 0, 0, 255], [255, 0, 0, 0]),
            (1, 2, 2, 3, 0x0f, [255, 0, 0, 255], [0, 0, 255, 0]),
            (0, 2, 1, 1, 0x01, [0, 255, 0, 255], [0, 0, 0, 255]),
        ];
        for (enable, src, dst, op, mask, rgba, expect) in samples {
            let mut color = [0u8; 16];
            let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut color).unwrap();
            let mut stream = CmdStream::<512>::new();
            let mut blend = [0u8; 8];
            blend[0] = enable;
            blend[1] = src;
            blend[2] = dst;
            blend[3] = op;
            blend[4] = mask;
            push_bytes(&mut stream, crate::cmdstream::REC_BLEND_STATE, &blend);
            let clear = if mask == 0x01 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            };
            push_clear(&mut stream, 1, clear, 2, 2);
            push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
            draw_list(&mut stream, rgba, &fullscreen_pair());
            let mut scratch = [0f32; 12];
            execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
            assert_eq!(pixel(surface.data, 0, 0, 8), expect);
            let pipe = Pipe {
                blend_on: enable != 0,
                src_factor: src,
                dst_factor: dst,
                blend_op: op,
                write_mask: mask,
                ..Pipe::default()
            };
            assert_eq!(blend_bytes(rgba, clear, &pipe), expect);
        }
    }

    #[test]
    fn textured_quad_point_and_bilinear_address_modes() {
        let mut texels = [0u8; 16];
        texels[0..4].copy_from_slice(&[255, 0, 0, 255]);
        texels[4..8].copy_from_slice(&[0, 255, 0, 255]);
        texels[8..12].copy_from_slice(&[0, 0, 255, 255]);
        texels[12..16].copy_from_slice(&[255, 255, 255, 255]);
        let texture = bind(2, 2, 8, Format::R8G8B8A8, &mut texels).unwrap();
        assert_eq!(sample(&texture, 0.5, 0.5, 1, 1), [128, 128, 128, 255]);
        assert_eq!(sample(&texture, 1.25, 0.25, 0, 0), [255, 0, 0, 255]);
        assert_eq!(sample(&texture, -0.25, 0.25, 0, 0), [0, 255, 0, 255]);
        assert_eq!(sample(&texture, -1.0, 2.0, 0, 1), [0, 0, 255, 255]);
        assert_eq!(sample(&texture, 1.25, 0.25, 0, 2), [0, 255, 0, 255]);

        let mut color = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut color).unwrap();
        let mut stream = CmdStream::<512>::new();
        push_bytes(
            &mut stream,
            crate::cmdstream::REC_BIND_SRV,
            &[0, 1, 0, 0, 0, 0, 0, 0],
        );
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        let xyuv: [f32; 24] = [
            -1.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, -1.0, -1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0,
            -1.0, 1.0, 1.0, -1.0, -1.0, 0.0, 1.0,
        ];
        let mut payload = [0u8; 6 + 96];
        payload[0..4].copy_from_slice(&[255, 255, 255, 255]);
        payload[4..6].copy_from_slice(&6u16.to_le_bytes());
        for (index, value) in xyuv.iter().enumerate() {
            let at = 6 + index * 4;
            payload[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        push_bytes(
            &mut stream,
            crate::cmdstream::REC_UV_VERTICES,
            &payload[..6 + 96],
        );
        let mut draw = [0u8; 8];
        draw[0..4].copy_from_slice(&6u32.to_le_bytes());
        push_bytes(&mut stream, crate::cmdstream::REC_DRAW, &draw);
        let mut scratch = [0f32; 24];
        let mut indices = [0u32; 12];
        execute_scene(
            stream.bytes(),
            &mut surface,
            None,
            Some(&texture),
            &mut scratch,
            &mut indices,
        )
        .unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [255, 0, 0, 255]);
        assert_eq!(pixel(surface.data, 1, 1, 8), [255, 255, 255, 255]);
    }

    #[test]
    fn indexed_list_strip_and_line_cover_the_right_pixels() {
        let tri: [f32; 6] = [-1.0, 1.0, 1.0, 1.0, -1.0, -1.0];
        for format in [57u16, 42u16] {
            let mut color = [0u8; 16];
            let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut color).unwrap();
            let mut stream = CmdStream::<512>::new();
            push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
            push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
            push_bytes(
                &mut stream,
                crate::cmdstream::REC_TOPOLOGY,
                &4u32.to_le_bytes(),
            );
            let count = (tri.len() / 2) as u16;
            let mut verts = [0u8; 6 + 24];
            verts[0..4].copy_from_slice(&[255, 0, 0, 255]);
            verts[4..6].copy_from_slice(&count.to_le_bytes());
            for (index, value) in tri.iter().enumerate() {
                let at = 6 + index * 4;
                verts[at..at + 4].copy_from_slice(&value.to_le_bytes());
            }
            push_bytes(&mut stream, REC_FF_VERTICES, &verts[..6 + tri.len() * 4]);
            let mut index = [0u8; 4 + 12];
            index[0..2].copy_from_slice(&format.to_le_bytes());
            index[2..4].copy_from_slice(&3u16.to_le_bytes());
            if format == 57 {
                for slot in 0..3u16 {
                    index[4 + slot as usize * 2..6 + slot as usize * 2]
                        .copy_from_slice(&slot.to_le_bytes());
                }
                push_bytes(&mut stream, crate::cmdstream::REC_INDEX_DATA, &index[..10]);
            } else {
                for slot in 0..3u32 {
                    index[4 + slot as usize * 4..8 + slot as usize * 4]
                        .copy_from_slice(&slot.to_le_bytes());
                }
                push_bytes(&mut stream, crate::cmdstream::REC_INDEX_DATA, &index[..16]);
            }
            let mut draw = [0u8; 12];
            draw[0..4].copy_from_slice(&3u32.to_le_bytes());
            push_bytes(&mut stream, crate::cmdstream::REC_DRAW_INDEXED, &draw);
            let mut scratch = [0f32; 12];
            execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
            assert_eq!(pixel(surface.data, 0, 0, 8), [255, 0, 0, 255]);
            assert_eq!(pixel(surface.data, 1, 1, 8), [0, 0, 255, 255]);
        }

        let mut color = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut color).unwrap();
        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        push_bytes(
            &mut stream,
            crate::cmdstream::REC_TOPOLOGY,
            &5u32.to_le_bytes(),
        );
        draw_list(
            &mut stream,
            [255, 0, 0, 255],
            &[-1.0, 1.0, 1.0, 1.0, -1.0, -1.0, 1.0, -1.0],
        );
        let mut scratch = [0f32; 12];
        execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [255, 0, 0, 255]);
        assert_eq!(pixel(surface.data, 1, 1, 8), [255, 0, 0, 255]);

        let mut color = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut color).unwrap();
        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        push_bytes(
            &mut stream,
            crate::cmdstream::REC_TOPOLOGY,
            &2u32.to_le_bytes(),
        );
        draw_list(&mut stream, [255, 0, 0, 255], &[-1.0, 0.5, 1.0, 0.5]);
        execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [255, 0, 0, 255]);
        assert_eq!(pixel(surface.data, 1, 0, 8), [255, 0, 0, 255]);
        assert_eq!(pixel(surface.data, 0, 1, 8), [0, 0, 255, 255]);
    }

    #[test]
    fn backface_cull_and_top_left_are_stable() {
        let front: [f32; 6] = [-1.0, 1.0, 1.0, 1.0, -1.0, -1.0];
        let back: [f32; 6] = [-1.0, 1.0, -1.0, -1.0, 1.0, 1.0];
        for (verts, drawn) in [(front.as_slice(), true), (back.as_slice(), false)] {
            let mut color = [0u8; 16];
            let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut color).unwrap();
            let mut stream = CmdStream::<512>::new();
            push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
            push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
            push_bytes(&mut stream, crate::cmdstream::REC_CULL_STATE, &[1, 1, 0, 0]);
            draw_list(&mut stream, [255, 0, 0, 255], verts);
            let mut scratch = [0f32; 12];
            execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
            let expect = if drawn {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            };
            assert_eq!(pixel(surface.data, 0, 0, 8), expect);
        }
        assert!(covered((0.5, 0.0), (0.5, 2.0), (2.0, 0.0), 0.5, 0.5));
        assert!(!covered((0.5, 2.0), (0.5, 0.0), (2.0, 2.0), 0.5, 0.5));
        assert!(covered((2.0, 0.5), (0.0, 0.5), (0.0, 2.0), 0.5, 0.5));
        assert!(!covered((0.0, 0.5), (2.0, 0.5), (2.0, 2.0), 0.5, 0.5));
    }

    #[test]
    fn random_triangles_stay_inside_the_framebuffer() {
        let mut raw = [0xA5u8; 80];
        {
            let mut surface = bind(4, 4, 16, Format::R8G8B8A8, &mut raw).unwrap();
            let pipe = Pipe::default();
            let mut paint = Paint {
                color: &mut surface,
                depth: None,
                texture: None,
                pipe: &pipe,
                scissor: None,
                rgba: [9, 8, 7, 255],
                shader: None,
                mrt: &mut [],
            };
            let mut state = 0x1234_5678u32;
            for n in 0..10_000u32 {
                let next = |state: &mut u32| {
                    *state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                    if n.is_multiple_of(64) {
                        f32::INFINITY
                    } else if n % 64 == 1 {
                        f32::NAN
                    } else {
                        f32::from_bits(*state)
                    }
                };
                let a = Vert {
                    xy: (next(&mut state), next(&mut state)),
                    uv: (0.0, 0.0),
                    slot: 0,
                };
                let b = Vert {
                    xy: (next(&mut state), next(&mut state)),
                    uv: (0.0, 0.0),
                    slot: 0,
                };
                let c = Vert {
                    xy: (next(&mut state), next(&mut state)),
                    uv: (0.0, 0.0),
                    slot: 0,
                };
                let _ = fill_triangle(&mut paint, a, b, c);
            }
        }
        assert!(raw[64..].iter().all(|byte| *byte == 0xA5));
    }

    fn bind_shader(stream: &mut CmdStream<512>, stage: u8, budget: u16, off: u32, len: u32) {
        let mut payload = [0u8; 16];
        payload[0] = stage;
        payload[2..4].copy_from_slice(&budget.to_le_bytes());
        payload[4..8].copy_from_slice(&off.to_le_bytes());
        payload[8..12].copy_from_slice(&len.to_le_bytes());
        stream
            .push(crate::cmdstream::REC_BIND_SHADER, &payload)
            .unwrap();
    }

    fn shader_pair(vs: &mut crate::dxbc::asm::Prog, ps: &mut crate::dxbc::asm::Prog) -> [u8; 768] {
        let mut blob = [0u8; 768];
        let vs_n = vs.container(&mut blob);
        let mut ps_buf = [0u8; 384];
        let ps_n = ps.container(&mut ps_buf);
        blob[vs_n..vs_n + ps_n].copy_from_slice(&ps_buf[..ps_n]);
        blob
    }

    fn paint_shader(
        stream: &CmdStream<512>,
        blob: &[u8],
        texture: Option<&crate::surface::Surface<'_>>,
        mrt: &mut [[u8; 4]],
    ) -> Result<[u8; 16], ExecError> {
        let mut raw = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut raw).unwrap();
        let mut code = [crate::dxbc::Inst::default(); 64];
        let mut vs_out = [[0f32; 4]; 64];
        let mut icb = [[0u32; 4]; 2];
        let mut scratch = [0f32; 24];
        let mut indices = [0u32; 4];
        let mut mem = ShaderMem {
            blob,
            code: &mut code,
            vs_out: &mut vs_out,
            icb: &mut icb,
            mrt,
            tex: [None, None, None, None],
            uav: &mut [],
        };
        execute_shaders(
            stream.bytes(),
            &mut surface,
            None,
            texture,
            &mut scratch,
            &mut indices,
            &mut mem,
        )?;
        Ok(raw)
    }

    #[test]
    fn shaders_color_gradient_texture_discard_and_budget() {
        use crate::dxbc::asm::Prog;
        use crate::dxbc::{
            KIND_INPUT, KIND_OUTPUT, KIND_RESOURCE, KIND_SAMPLER, KIND_TEMP, OP_ADD, OP_DISCARD,
            OP_ENDLOOP, OP_IADD, OP_LOOP, OP_MOV, OP_MUL, OP_RET, OP_SAMPLE,
        };
        let mut vs = Prog::vs40();
        vs.dcl_in(0);
        vs.dcl_out(0);
        let start = vs.begin(OP_MOV as u32);
        vs.dst(KIND_OUTPUT as u32, 0);
        vs.src(KIND_INPUT as u32, 0);
        vs.end(start);
        let start = vs.begin(OP_RET as u32);
        vs.end(start);
        let mut ps = Prog::ps40();
        ps.dcl_out(0);
        let start = ps.begin(OP_MOV as u32);
        ps.dst(KIND_OUTPUT as u32, 0);
        ps.imm_f([1.0, 0.0, 0.0, 1.0]);
        ps.end(start);
        let start = ps.begin(OP_RET as u32);
        ps.end(start);
        let blob = shader_pair(&mut vs, &mut ps);
        let vs_n = {
            let mut tmp = [0u8; 384];
            vs.container(&mut tmp)
        };
        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        bind_shader(&mut stream, 0, 64, 0, vs_n as u32);
        bind_shader(&mut stream, 1, 64, vs_n as u32, (blob.len() - vs_n) as u32);
        draw_list(&mut stream, [0, 0, 0, 0], &fullscreen_pair());
        let raw = paint_shader(&stream, &blob, None, &mut []).unwrap();
        assert_eq!(pixel(&raw, 0, 0, 8), [255, 0, 0, 255]);

        let mut vs = Prog::vs40();
        vs.dcl_in(0);
        vs.dcl_out(0);
        vs.dcl_out(1);
        let start = vs.begin(OP_MOV as u32);
        vs.dst(KIND_OUTPUT as u32, 0);
        vs.src(KIND_INPUT as u32, 0);
        vs.end(start);
        let start = vs.begin(OP_MOV as u32);
        vs.dst(KIND_OUTPUT as u32, 1);
        vs.src(KIND_INPUT as u32, 0);
        vs.end(start);
        let start = vs.begin(OP_RET as u32);
        vs.end(start);
        let mut ps = Prog::ps40();
        ps.dcl_temps(1);
        ps.dcl_ps(1);
        ps.dcl_out(0);
        let start = ps.begin(OP_MUL as u32);
        ps.dst(KIND_TEMP as u32, 0);
        ps.src(KIND_INPUT as u32, 1);
        ps.imm_f([0.5, 0.5, 0.5, 0.5]);
        ps.end(start);
        let start = ps.begin(OP_ADD as u32);
        ps.dst(KIND_OUTPUT as u32, 0);
        ps.src(KIND_TEMP as u32, 0);
        ps.imm_f([0.5, 0.5, 0.5, 0.5]);
        ps.end(start);
        let start = ps.begin(OP_RET as u32);
        ps.end(start);
        let blob = shader_pair(&mut vs, &mut ps);
        let vs_n = {
            let mut tmp = [0u8; 384];
            vs.container(&mut tmp)
        };
        let mut stream = CmdStream::<512>::new();
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        bind_shader(&mut stream, 0, 64, 0, vs_n as u32);
        bind_shader(&mut stream, 1, 64, vs_n as u32, (blob.len() - vs_n) as u32);
        draw_list(&mut stream, [0, 0, 0, 0], &fullscreen_pair());
        let raw = paint_shader(&stream, &blob, None, &mut []).unwrap();
        assert_eq!(pixel(&raw, 0, 0, 8), [64, 191, 128, 255]);

        let mut vs = Prog::vs40();
        vs.dcl_in(0);
        vs.dcl_in(1);
        vs.dcl_out(0);
        vs.dcl_out(1);
        let start = vs.begin(OP_MOV as u32);
        vs.dst(KIND_OUTPUT as u32, 0);
        vs.src(KIND_INPUT as u32, 0);
        vs.end(start);
        let start = vs.begin(OP_MOV as u32);
        vs.dst(KIND_OUTPUT as u32, 1);
        vs.src(KIND_INPUT as u32, 1);
        vs.end(start);
        let start = vs.begin(OP_RET as u32);
        vs.end(start);
        let mut ps = Prog::ps40();
        ps.dcl_tex();
        ps.dcl_samp();
        ps.dcl_ps(1);
        ps.dcl_out(0);
        let start = ps.begin(OP_SAMPLE as u32);
        ps.dst(KIND_OUTPUT as u32, 0);
        ps.src_swizzle(KIND_INPUT as u32, 1, 0x04);
        ps.reg0(KIND_RESOURCE as u32, 0);
        ps.reg0(KIND_SAMPLER as u32, 0);
        ps.end(start);
        let start = ps.begin(OP_RET as u32);
        ps.end(start);
        let blob = shader_pair(&mut vs, &mut ps);
        let vs_n = {
            let mut tmp = [0u8; 384];
            vs.container(&mut tmp)
        };
        let mut texels = [0u8; 16];
        texels[0..4].copy_from_slice(&[255, 0, 0, 255]);
        texels[4..8].copy_from_slice(&[0, 255, 0, 255]);
        texels[8..12].copy_from_slice(&[0, 0, 255, 255]);
        texels[12..16].copy_from_slice(&[255, 255, 255, 255]);
        let texture = bind(2, 2, 8, Format::R8G8B8A8, &mut texels).unwrap();
        let xyuv = [
            -1.0f32, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, -1.0, -1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0,
            1.0, -1.0, 1.0, 1.0, -1.0, -1.0, 0.0, 1.0,
        ];
        let mut stream = CmdStream::<512>::new();
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        bind_shader(&mut stream, 0, 64, 0, vs_n as u32);
        bind_shader(&mut stream, 1, 64, vs_n as u32, (blob.len() - vs_n) as u32);
        let mut payload = [0u8; 6 + 96];
        payload[3] = 255;
        payload[4..6].copy_from_slice(&6u16.to_le_bytes());
        for (index, value) in xyuv.iter().enumerate() {
            let at = 6 + index * 4;
            payload[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        stream.push(REC_UV_VERTICES, &payload[..6 + 96]).unwrap();
        let mut draw = [0u8; 8];
        draw[..4].copy_from_slice(&6u32.to_le_bytes());
        stream.push(crate::cmdstream::REC_DRAW, &draw).unwrap();
        let raw = paint_shader(&stream, &blob, Some(&texture), &mut []).unwrap();
        assert_eq!(pixel(&raw, 0, 0, 8), [255, 0, 0, 255]);
        assert_eq!(pixel(&raw, 1, 1, 8), [255, 255, 255, 255]);

        let mut vs = Prog::vs40();
        vs.dcl_in(0);
        vs.dcl_out(0);
        let start = vs.begin(OP_MOV as u32);
        vs.dst(KIND_OUTPUT as u32, 0);
        vs.src(KIND_INPUT as u32, 0);
        vs.end(start);
        let start = vs.begin(OP_RET as u32);
        vs.end(start);
        let mut ps = Prog::ps40();
        ps.dcl_out(0);
        let start = ps.begin_nz(OP_DISCARD as u32);
        ps.imm_f([1.0, 0.0, 0.0, 1.0]);
        ps.end(start);
        let start = ps.begin(OP_MOV as u32);
        ps.dst(KIND_OUTPUT as u32, 0);
        ps.imm_f([1.0, 0.0, 0.0, 1.0]);
        ps.end(start);
        let start = ps.begin(OP_RET as u32);
        ps.end(start);
        let blob = shader_pair(&mut vs, &mut ps);
        let vs_n = {
            let mut tmp = [0u8; 384];
            vs.container(&mut tmp)
        };
        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        bind_shader(&mut stream, 0, 64, 0, vs_n as u32);
        bind_shader(&mut stream, 1, 64, vs_n as u32, (blob.len() - vs_n) as u32);
        draw_list(&mut stream, [255, 0, 0, 255], &fullscreen_pair());
        let raw = paint_shader(&stream, &blob, None, &mut []).unwrap();
        assert_eq!(pixel(&raw, 0, 0, 8), [0, 0, 255, 255]);

        let mut ps = Prog::ps40();
        ps.dcl_temps(1);
        let start = ps.begin(OP_LOOP as u32);
        ps.end(start);
        let start = ps.begin(OP_IADD as u32);
        ps.dst(KIND_TEMP as u32, 0);
        ps.src(KIND_TEMP as u32, 0);
        ps.imm_u([1, 0, 0, 0]);
        ps.end(start);
        let start = ps.begin(OP_ENDLOOP as u32);
        ps.end(start);
        let blob = shader_pair(&mut vs, &mut ps);
        let vs_n = {
            let mut tmp = [0u8; 384];
            vs.container(&mut tmp)
        };
        let mut stream = CmdStream::<512>::new();
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        bind_shader(&mut stream, 0, 32, 0, vs_n as u32);
        bind_shader(&mut stream, 1, 8, vs_n as u32, (blob.len() - vs_n) as u32);
        draw_list(&mut stream, [0, 0, 0, 0], &fullscreen_pair());
        assert_eq!(
            paint_shader(&stream, &blob, None, &mut []),
            Err(ExecError::Shader)
        );
    }

    fn put_f32(blob: &mut [u8], at: usize, value: [f32; 4]) {
        for (lane, component) in value.iter().enumerate() {
            let offset = at + lane * 4;
            blob[offset..offset + 4].copy_from_slice(&component.to_le_bytes());
        }
    }

    #[test]
    fn matrix_lighting_and_stencil_match_golden_pixels() {
        use crate::dxbc::asm::Prog;
        use crate::dxbc::{
            KIND_INPUT, KIND_OUTPUT, KIND_TEMP, OP_DP3, OP_DP4, OP_MAD, OP_MOV, OP_RET,
        };
        let mut vs = Prog::vs40();
        vs.dcl_in(0);
        vs.dcl_out(0);
        vs.dcl_cb_slot(0);
        for (lane, mask) in [0x1u32, 0x2, 0x4, 0x8].into_iter().enumerate() {
            let start = vs.begin(OP_DP4 as u32);
            vs.dst_mask(KIND_OUTPUT as u32, 0, mask);
            vs.src(KIND_INPUT as u32, 0);
            vs.src_cb(0, lane as u32);
            vs.end(start);
        }
        let start = vs.begin(OP_RET as u32);
        vs.end(start);
        let mut ps = Prog::ps40();
        ps.dcl_temps(1);
        ps.dcl_out(0);
        ps.dcl_out(1);
        ps.dcl_cb_slot(1);
        let start = ps.begin(OP_DP3 as u32);
        ps.dst(KIND_TEMP as u32, 0);
        ps.imm_f([0.0, 0.0, 1.0, 0.0]);
        ps.src_cb(1, 0);
        ps.end(start);
        let start = ps.begin(OP_MAD as u32);
        ps.dst(KIND_OUTPUT as u32, 0);
        ps.src_swizzle(KIND_TEMP as u32, 0, 0);
        ps.src_cb(1, 1);
        ps.src_cb(1, 2);
        ps.end(start);
        let start = ps.begin(OP_MOV as u32);
        ps.dst(KIND_OUTPUT as u32, 1);
        ps.src(KIND_OUTPUT as u32, 0);
        ps.end(start);
        let start = ps.begin(OP_RET as u32);
        ps.end(start);
        let mut blob = shader_pair(&mut vs, &mut ps);
        let vs_n = {
            let mut tmp = [0u8; 384];
            vs.container(&mut tmp)
        };
        let ps_n = {
            let mut tmp = [0u8; 384];
            ps.container(&mut tmp)
        };
        let cb0 = vs_n + ps_n;
        let cb1 = cb0 + 64;
        put_f32(&mut blob, cb0, [1.0, 0.0, 0.0, -1.0]);
        put_f32(&mut blob, cb0 + 16, [0.0, -1.0, 0.0, 1.0]);
        put_f32(&mut blob, cb0 + 32, [0.0, 0.0, 1.0, 0.0]);
        put_f32(&mut blob, cb0 + 48, [0.0, 0.0, 0.0, 1.0]);
        put_f32(&mut blob, cb1, [0.0, 0.0, 1.0, 0.0]);
        put_f32(&mut blob, cb1 + 16, [1.0, 0.0, 0.0, 0.0]);
        put_f32(&mut blob, cb1 + 32, [0.0, 0.0, 1.0, 1.0]);
        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        bind_shader(&mut stream, 0, 64, 0, vs_n as u32);
        bind_shader(&mut stream, 1, 64, vs_n as u32, ps_n as u32);
        let mut cb = [0u8; 16];
        cb[4..8].copy_from_slice(&(cb0 as u32).to_le_bytes());
        cb[8..12].copy_from_slice(&64u32.to_le_bytes());
        stream.push(REC_BIND_CB, &cb).unwrap();
        cb[0] = 1;
        cb[4..8].copy_from_slice(&(cb1 as u32).to_le_bytes());
        cb[8..12].copy_from_slice(&48u32.to_le_bytes());
        stream.push(REC_BIND_CB, &cb).unwrap();
        draw_list(&mut stream, [0, 0, 0, 0], &[0.0, 0.0, 2.0, 0.0, 0.0, 2.0]);
        let mut mrt = [[0u8; 4]; 4];
        let raw = paint_shader(&stream, &blob, None, &mut mrt).unwrap();
        assert_eq!(pixel(&raw, 0, 0, 8), [255, 0, 255, 255]);
        assert_eq!(pixel(&raw, 1, 1, 8), [0, 0, 255, 255]);
        assert_eq!(mrt[0], [255, 0, 255, 255]);
    }

    #[test]
    fn stencil_rejects_then_accepts_without_writing_past_the_buffer() {
        let mut color = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut color).unwrap();
        let mut depth = [0xA5u8; 24];
        let mut stream = CmdStream::<512>::new();
        push_bytes(
            &mut stream,
            crate::cmdstream::REC_DEPTH_STATE,
            &[1, 1, 8, 2],
        );
        push_bytes(
            &mut stream,
            REC_STENCIL_STATE,
            &[1, 0xff, 0xff, 3, 1, 1, 3, 1],
        );
        let mut clear = [0u8; 20];
        clear[8..12].copy_from_slice(&2u32.to_le_bytes());
        clear[12..16].copy_from_slice(&2u32.to_le_bytes());
        clear[16] = 255;
        push_bytes(&mut stream, REC_CLEAR_DSV, &clear);
        clear[16] = 0;
        push_bytes(&mut stream, REC_CLEAR_STENCIL, &clear);
        push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        draw_list(&mut stream, [255, 0, 0, 255], &fullscreen_pair());
        let mut scratch = [0f32; 12];
        execute(stream.bytes(), &mut surface, Some(&mut depth), &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [0, 0, 255, 255]);
        assert!(depth[16..].iter().all(|byte| *byte == 0xA5));

        let mut stream = CmdStream::<512>::new();
        push_bytes(
            &mut stream,
            crate::cmdstream::REC_DEPTH_STATE,
            &[1, 1, 8, 2],
        );
        push_bytes(
            &mut stream,
            REC_STENCIL_STATE,
            &[1, 0x0f, 0x0f, 8, 1, 1, 3, 0x3c],
        );
        clear[16] = 0;
        push_bytes(&mut stream, REC_CLEAR_STENCIL, &clear);
        push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        draw_list(&mut stream, [255, 0, 0, 255], &fullscreen_pair());
        execute(stream.bytes(), &mut surface, Some(&mut depth), &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [255, 0, 0, 255]);
        assert_eq!(depth[3], 0x0c);
        assert!(depth[16..].iter().all(|byte| *byte == 0xA5));
    }

    #[test]
    fn bad_constant_buffer_records_do_not_panic() {
        let mut state = 0x51u32;
        for _ in 0..100 {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let mut payload = [0u8; 16];
            payload[0] = (state % 8) as u8;
            payload[8..12].copy_from_slice(&(state & 31).to_le_bytes());
            let mut stream = CmdStream::<64>::new();
            let _ = stream.push(REC_BIND_CB, &payload);
            let _ = replay(stream.bytes(), &mut PipelineTracker::new());
        }
        let blob = [0u8; 8];
        let short = [
            CbBind {
                on: true,
                off: 0,
                len: 8,
            },
            CbBind::default(),
            CbBind::default(),
            CbBind::default(),
        ];
        assert!(cb_views(&blob, &short).is_err());
        let missing = [
            CbBind {
                on: true,
                off: 0,
                len: 16,
            },
            CbBind::default(),
            CbBind::default(),
            CbBind::default(),
        ];
        assert!(cb_views(&blob, &missing).is_err());
    }

    #[test]
    fn perspective_dual_texture_and_blended_stencil_depth() {
        use crate::dxbc::asm::Prog;
        use crate::dxbc::{
            KIND_INPUT, KIND_OUTPUT, KIND_TEMP, OP_MAD, OP_MOV, OP_MUL, OP_RET, OP_SAMPLE,
        };
        let mut vs = Prog::vs40();
        vs.dcl_in(0);
        vs.dcl_in(1);
        vs.dcl_out(0);
        vs.dcl_out(1);
        vs.dcl_out(2);
        let start = vs.begin(OP_MOV as u32);
        vs.dst_mask(KIND_OUTPUT as u32, 0, 0x3);
        vs.src(KIND_INPUT as u32, 0);
        vs.end(start);
        let start = vs.begin(OP_MOV as u32);
        vs.dst_mask(KIND_OUTPUT as u32, 0, 0x8);
        vs.src_swizzle(KIND_INPUT as u32, 1, 0x55);
        vs.end(start);
        let start = vs.begin(OP_MOV as u32);
        vs.dst(KIND_OUTPUT as u32, 1);
        vs.src_swizzle(KIND_INPUT as u32, 1, 0x00);
        vs.end(start);
        let start = vs.begin(OP_MAD as u32);
        vs.dst(KIND_OUTPUT as u32, 2);
        vs.src_swizzle(KIND_INPUT as u32, 1, 0x00);
        vs.imm_f([-1.0, -1.0, -1.0, -1.0]);
        vs.imm_f([1.0, 1.0, 1.0, 1.0]);
        vs.end(start);
        let start = vs.begin(OP_RET as u32);
        vs.end(start);
        let mut ps = Prog::ps40();
        ps.dcl_out(0);
        ps.dcl_ps(1);
        ps.dcl_ps(2);
        let start = ps.begin(OP_MOV as u32);
        ps.dst_mask(KIND_OUTPUT as u32, 0, 0x1);
        ps.src(KIND_INPUT as u32, 1);
        ps.end(start);
        let start = ps.begin(OP_MOV as u32);
        ps.dst_mask(KIND_OUTPUT as u32, 0, 0x2);
        ps.src(KIND_INPUT as u32, 2);
        ps.end(start);
        let start = ps.begin(OP_MOV as u32);
        ps.dst_mask(KIND_OUTPUT as u32, 0, 0xc);
        ps.imm_f([0.0, 0.0, 0.0, 1.0]);
        ps.end(start);
        let start = ps.begin(OP_RET as u32);
        ps.end(start);
        let blob = shader_pair(&mut vs, &mut ps);
        let vs_n = {
            let mut tmp = [0u8; 512];
            vs.container(&mut tmp)
        };
        let ps_n = {
            let mut tmp = [0u8; 512];
            ps.container(&mut tmp)
        };
        let xyuv = [
            -1.0f32, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0, -1.0, -1.0, 0.0, 3.0,
        ];
        let mut stream = CmdStream::<512>::new();
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        bind_shader(&mut stream, 0, 64, 0, vs_n as u32);
        bind_shader(&mut stream, 1, 64, vs_n as u32, ps_n as u32);
        let mut payload = [0u8; 6 + 48];
        payload[3] = 255;
        payload[4..6].copy_from_slice(&3u16.to_le_bytes());
        for (index, value) in xyuv.iter().enumerate() {
            let at = 6 + index * 4;
            payload[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        stream.push(REC_UV_VERTICES, &payload[..6 + 48]).unwrap();
        let mut draw = [0u8; 8];
        draw[..4].copy_from_slice(&3u32.to_le_bytes());
        stream.push(crate::cmdstream::REC_DRAW, &draw).unwrap();
        let raw = paint_shader(&stream, &blob, None, &mut []).unwrap();
        assert_eq!(pixel(&raw, 0, 0, 8), [153, 102, 0, 255]);

        let mut t0 = [
            255u8, 255, 0, 255, 255, 255, 0, 255, 255, 255, 0, 255, 255, 255, 0, 255,
        ];
        let mut t1 = [
            255u8, 0, 255, 255, 255, 0, 255, 255, 255, 0, 255, 255, 255, 0, 255, 255,
        ];
        let surf0 = bind(2, 2, 8, Format::R8G8B8A8, &mut t0).unwrap();
        let surf1 = bind(2, 2, 8, Format::R8G8B8A8, &mut t1).unwrap();
        let mut ps = Prog::ps40();
        ps.dcl_temps(2);
        ps.dcl_tex();
        ps.dcl_samp();
        ps.dcl_out(0);
        let start = ps.begin(OP_SAMPLE as u32);
        ps.dst(KIND_TEMP as u32, 0);
        ps.imm_f([0.5, 0.5, 0.0, 0.0]);
        ps.reg0(crate::dxbc::KIND_RESOURCE as u32, 0);
        ps.reg0(crate::dxbc::KIND_SAMPLER as u32, 0);
        ps.end(start);
        let start = ps.begin(OP_SAMPLE as u32);
        ps.dst(KIND_TEMP as u32, 1);
        ps.imm_f([0.5, 0.5, 0.0, 0.0]);
        ps.reg0(crate::dxbc::KIND_RESOURCE as u32, 1);
        ps.reg0(crate::dxbc::KIND_SAMPLER as u32, 1);
        ps.end(start);
        let start = ps.begin(OP_MUL as u32);
        ps.dst(KIND_OUTPUT as u32, 0);
        ps.src(KIND_TEMP as u32, 0);
        ps.src(KIND_TEMP as u32, 1);
        ps.end(start);
        let start = ps.begin(OP_RET as u32);
        ps.end(start);
        let mut vs = Prog::vs40();
        vs.dcl_in(0);
        vs.dcl_out(0);
        let start = vs.begin(OP_MOV as u32);
        vs.dst(KIND_OUTPUT as u32, 0);
        vs.src(KIND_INPUT as u32, 0);
        vs.end(start);
        let start = vs.begin(OP_RET as u32);
        vs.end(start);
        let blob = shader_pair(&mut vs, &mut ps);
        let vs_n = {
            let mut tmp = [0u8; 256];
            vs.container(&mut tmp)
        };
        let ps_n = {
            let mut tmp = [0u8; 512];
            ps.container(&mut tmp)
        };
        let mut stream = CmdStream::<512>::new();
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        bind_shader(&mut stream, 0, 32, 0, vs_n as u32);
        bind_shader(&mut stream, 1, 64, vs_n as u32, ps_n as u32);
        stream
            .push(REC_SHADER_RESOURCE_SLOT, &[0, 0, 0, 0])
            .unwrap();
        stream
            .push(REC_SHADER_RESOURCE_SLOT, &[1, 0, 0, 0])
            .unwrap();
        stream.push(REC_SAMPLER_SLOT, &[0, 0, 1, 0]).unwrap();
        stream.push(REC_SAMPLER_SLOT, &[1, 0, 1, 0]).unwrap();
        draw_list(&mut stream, [0, 0, 0, 0], &fullscreen_pair());
        let mut color = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut color).unwrap();
        let mut code = [crate::dxbc::Inst::default(); 64];
        let mut outs = [[0f32; 4]; 64];
        let mut icb = [[0u32; 4]; 2];
        let mut scratch = [0f32; 24];
        let mut indices = [0u32; 4];
        let mut mrt = [[0u8; 4]; 1];
        let mut mem = ShaderMem {
            blob: &blob,
            code: &mut code,
            vs_out: &mut outs,
            icb: &mut icb,
            mrt: &mut mrt,
            tex: [Some(&surf0), Some(&surf1), None, None],
            uav: &mut [],
        };
        execute_shaders(
            stream.bytes(),
            &mut surface,
            None,
            None,
            &mut scratch,
            &mut indices,
            &mut mem,
        )
        .unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [255, 0, 0, 255]);

        let mut color = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::B8G8R8A8, &mut color).unwrap();
        let mut depth = [0u8; 16];
        let mut stream = CmdStream::<512>::new();
        push_bytes(
            &mut stream,
            crate::cmdstream::REC_DEPTH_STATE,
            &[1, 1, 2, 2],
        );
        push_bytes(
            &mut stream,
            REC_STENCIL_STATE,
            &[1, 0xff, 0xff, 3, 1, 1, 1, 1],
        );
        let mut blend = [0u8; 8];
        blend[0] = 1;
        blend[1] = 5;
        blend[2] = 6;
        blend[3] = 1;
        blend[4] = 0x0f;
        push_bytes(&mut stream, crate::cmdstream::REC_BLEND_STATE, &blend);
        let mut clear = [0u8; 20];
        clear[8..12].copy_from_slice(&2u32.to_le_bytes());
        clear[12..16].copy_from_slice(&2u32.to_le_bytes());
        clear[16] = 255;
        push_bytes(&mut stream, REC_CLEAR_DSV, &clear);
        clear[16] = 1;
        push_bytes(&mut stream, REC_CLEAR_STENCIL, &clear);
        push_clear(&mut stream, 0, [0, 0, 255, 255], 2, 2);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        let mut z = [0u8; 8];
        z[..4].copy_from_slice(&0.25f32.to_le_bytes());
        push_bytes(&mut stream, crate::cmdstream::REC_PRIM_DEPTH, &z);
        draw_list(&mut stream, [255, 0, 0, 128], &fullscreen_pair());
        let mut scratch = [0f32; 12];
        execute(stream.bytes(), &mut surface, Some(&mut depth), &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [127, 0, 128, 191]);
        assert_eq!(depth[3], 1);
        assert_eq!(
            u32::from_le_bytes([depth[0], depth[1], depth[2], 0]),
            4_194_304
        );

        let mut state = 7u32;
        for _ in 0..50 {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            let payload = [(state % 6) as u8, state as u8, 9, 0];
            let mut stream = CmdStream::<64>::new();
            let _ = stream.push(REC_SHADER_RESOURCE_SLOT, &payload[..(state % 5) as usize]);
            let _ = stream.push(REC_SAMPLER_SLOT, &payload);
            let _ = replay(stream.bytes(), &mut PipelineTracker::new());
        }
    }

    fn run_with_blob(stream: &CmdStream<512>, blob: &[u8]) -> Result<[u8; 16], ExecError> {
        let mut raw = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut raw).unwrap();
        let mut code = [crate::dxbc::Inst::default(); 4];
        let mut vs_out = [[0f32; 4]; 64];
        let mut icb = [[0u32; 4]; 1];
        let mut scratch = [0f32; 16];
        let mut indices = [0u32; 4];
        let mut mrt = [[0u8; 4]; 1];
        let mut mem = ShaderMem {
            blob,
            code: &mut code,
            vs_out: &mut vs_out,
            icb: &mut icb,
            mrt: &mut mrt,
            tex: [None, None, None, None],
            uav: &mut [],
        };
        execute_shaders(
            stream.bytes(),
            &mut surface,
            None,
            None,
            &mut scratch,
            &mut indices,
            &mut mem,
        )?;
        Ok(raw)
    }

    fn push_positions(stream: &mut CmdStream<512>, xy: &[f32]) {
        let count = (xy.len() / 2) as u16;
        let mut payload = [0u8; 6 + 64];
        payload[0] = 255;
        payload[3] = 255;
        payload[4..6].copy_from_slice(&count.to_le_bytes());
        for (index, value) in xy.iter().enumerate() {
            let at = 6 + index * 4;
            payload[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        stream
            .push(REC_FF_VERTICES, &payload[..6 + xy.len() * 4])
            .unwrap();
    }

    #[test]
    fn indexed_strip_scissor_and_blend_constant() {
        let mut ib = [0u8; 16];
        for (index, value) in [0u16, 1, 2, 3].into_iter().enumerate() {
            ib[index * 2..index * 2 + 2].copy_from_slice(&value.to_le_bytes());
        }
        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        push_bytes(&mut stream, crate::cmdstream::REC_CULL_STATE, &[1, 1, 0, 0]);
        push_positions(&mut stream, &[-1.0, 1.0, 1.0, 1.0, -1.0, -1.0, 1.0, -1.0]);
        let mut ib_rec = [0u8; 12];
        ib_rec[..2].copy_from_slice(&57u16.to_le_bytes());
        ib_rec[8..12].copy_from_slice(&8u32.to_le_bytes());
        stream.push(REC_BIND_IB, &ib_rec).unwrap();
        let mut draw = [0u8; 16];
        draw[..4].copy_from_slice(&4u32.to_le_bytes());
        draw[12..16].copy_from_slice(&5u32.to_le_bytes());
        stream.push(REC_DRAW_INDEXED_TOPO, &draw).unwrap();
        let raw = run_with_blob(&stream, &ib).unwrap();
        assert_eq!(pixel(&raw, 0, 0, 8), [255, 0, 0, 255]);
        assert_eq!(pixel(&raw, 1, 1, 8), [255, 0, 0, 255]);

        draw[12..16].copy_from_slice(&4u32.to_le_bytes());
        draw[..4].copy_from_slice(&3u32.to_le_bytes());
        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        push_positions(&mut stream, &[-1.0, 1.0, 1.0, 1.0, -1.0, -1.0]);
        stream.push(REC_BIND_IB, &ib_rec).unwrap();
        stream.push(REC_DRAW_INDEXED_TOPO, &draw).unwrap();
        let raw = run_with_blob(&stream, &ib).unwrap();
        assert_eq!(pixel(&raw, 0, 0, 8), [255, 0, 0, 255]);
        assert_eq!(pixel(&raw, 1, 1, 8), [0, 0, 255, 255]);

        let mut bad = [0u8; 8];
        bad[4..6].copy_from_slice(&9u16.to_le_bytes());
        let mut stream = CmdStream::<512>::new();
        push_positions(&mut stream, &[-1.0, 1.0, 1.0, 1.0, -1.0, -1.0]);
        stream.push(REC_BIND_IB, &ib_rec).unwrap();
        stream.push(REC_DRAW_INDEXED_TOPO, &draw).unwrap();
        assert_eq!(run_with_blob(&stream, &bad), Err(ExecError::Shader));

        draw[8..12].copy_from_slice(&(-1i32).to_le_bytes());
        let mut stream = CmdStream::<512>::new();
        push_positions(&mut stream, &[-1.0, 1.0, 1.0, 1.0, -1.0, -1.0]);
        stream.push(REC_BIND_IB, &ib_rec).unwrap();
        stream.push(REC_DRAW_INDEXED_TOPO, &draw).unwrap();
        assert_eq!(run_with_blob(&stream, &ib), Err(ExecError::Shader));

        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        let mut scissor = [0u8; 20];
        scissor[0] = 1;
        scissor[4..8].copy_from_slice(&2i32.to_le_bytes());
        scissor[12..16].copy_from_slice(&1i32.to_le_bytes());
        scissor[16..20].copy_from_slice(&2i32.to_le_bytes());
        stream.push(REC_SCISSOR_RECT, &scissor).unwrap();
        draw_list(&mut stream, [255, 0, 0, 255], &fullscreen_pair());
        let mut raw = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut raw).unwrap();
        let mut scratch = [0f32; 12];
        execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [0, 0, 255, 255]);
        assert_eq!(pixel(surface.data, 1, 0, 8), [0, 0, 255, 255]);

        scissor[4..8].copy_from_slice(&1i32.to_le_bytes());
        scissor[12..16].copy_from_slice(&2i32.to_le_bytes());
        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        stream.push(REC_SCISSOR_RECT, &scissor).unwrap();
        draw_list(&mut stream, [255, 0, 0, 255], &fullscreen_pair());
        execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [0, 0, 255, 255]);
        assert_eq!(pixel(surface.data, 1, 0, 8), [255, 0, 0, 255]);

        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        let mut blend = [0u8; 8];
        blend[0] = 1;
        blend[1] = 11;
        blend[2] = 1;
        blend[3] = 1;
        blend[4] = 0x0f;
        push_bytes(&mut stream, crate::cmdstream::REC_BLEND_STATE, &blend);
        let mut factor = [0u8; 16];
        factor[4..8].copy_from_slice(&1f32.to_le_bytes());
        factor[12..16].copy_from_slice(&1f32.to_le_bytes());
        stream.push(REC_BLEND_CONST, &factor).unwrap();
        draw_list(&mut stream, [255, 255, 255, 255], &fullscreen_pair());
        execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [0, 255, 0, 255]);

        for lane in 0..4 {
            factor[lane * 4..lane * 4 + 4].copy_from_slice(&f32::NAN.to_le_bytes());
        }
        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, 1, [0, 0, 0, 0], 2, 2);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        push_bytes(&mut stream, crate::cmdstream::REC_BLEND_STATE, &blend);
        stream.push(REC_BLEND_CONST, &factor).unwrap();
        draw_list(&mut stream, [255, 255, 255, 255], &fullscreen_pair());
        execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [0, 0, 0, 0]);

        let mut misaligned = [0u8; 12];
        misaligned[..2].copy_from_slice(&57u16.to_le_bytes());
        misaligned[8..12].copy_from_slice(&3u32.to_le_bytes());
        let mut stream = CmdStream::<64>::new();
        assert!(stream.push(REC_BIND_IB, &misaligned).is_ok());
        assert!(replay(stream.bytes(), &mut PipelineTracker::new()).is_err());
    }

    fn translating_shaders() -> ([u8; 768], u32) {
        use crate::dxbc::asm::Prog;
        use crate::dxbc::{KIND_INPUT, KIND_OUTPUT, OP_ADD, OP_MOV, OP_RET};
        let mut vs = Prog::vs40();
        vs.dcl_in(0);
        vs.dcl_in(2);
        vs.dcl_out(0);
        vs.dcl_out(1);
        let start = vs.begin(OP_ADD as u32);
        vs.dst(KIND_OUTPUT as u32, 0);
        vs.src(KIND_INPUT as u32, 0);
        vs.src(KIND_INPUT as u32, 2);
        vs.end(start);
        let start = vs.begin(OP_MOV as u32);
        vs.dst(KIND_OUTPUT as u32, 1);
        vs.imm_f([1.0, 0.0, 0.0, 1.0]);
        vs.end(start);
        let start = vs.begin(OP_MOV as u32);
        vs.dst_mask(KIND_OUTPUT as u32, 1, 0x2);
        vs.src_swizzle(KIND_INPUT as u32, 2, 0);
        vs.end(start);
        let start = vs.begin(OP_RET as u32);
        vs.end(start);
        let mut ps = Prog::ps40();
        ps.dcl_ps(1);
        ps.dcl_out(0);
        let start = ps.begin(OP_MOV as u32);
        ps.dst(KIND_OUTPUT as u32, 0);
        ps.src(KIND_INPUT as u32, 1);
        ps.end(start);
        let start = ps.begin(OP_RET as u32);
        ps.end(start);
        let blob = shader_pair(&mut vs, &mut ps);
        let vs_n = {
            let mut tmp = [0u8; 384];
            vs.container(&mut tmp) as u32
        };
        (blob, vs_n)
    }

    #[test]
    fn instanced_quads_and_depth_bias() {
        let (blob, vs_n) = translating_shaders();
        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        bind_shader(&mut stream, 0, 64, 0, vs_n);
        bind_shader(
            &mut stream,
            1,
            64,
            vs_n,
            (blob.len() - vs_n as usize) as u32,
        );
        push_positions(&mut stream, &[-1.0, 1.0, 0.0, 1.0, -1.0, 0.0]);
        let mut draw = [0u8; 16];
        draw[..4].copy_from_slice(&3u32.to_le_bytes());
        draw[4..8].copy_from_slice(&2u32.to_le_bytes());
        stream.push(REC_DRAW_INSTANCED, &draw).unwrap();
        let raw = paint_shader(&stream, &blob, None, &mut []).unwrap();
        assert_eq!(pixel(&raw, 0, 0, 8), [255, 0, 0, 255]);
        assert_eq!(pixel(&raw, 1, 0, 8), [255, 255, 0, 255]);
        assert_eq!(pixel(&raw, 0, 1, 8), [0, 0, 255, 255]);
        assert_eq!(pixel(&raw, 1, 1, 8), [0, 0, 255, 255]);

        let mut indexed = blob;
        indexed[512..514].copy_from_slice(&0u16.to_le_bytes());
        indexed[514..516].copy_from_slice(&1u16.to_le_bytes());
        indexed[516..518].copy_from_slice(&2u16.to_le_bytes());
        let mut ib = [0u8; 12];
        ib[..2].copy_from_slice(&57u16.to_le_bytes());
        ib[4..8].copy_from_slice(&512u32.to_le_bytes());
        ib[8..12].copy_from_slice(&6u32.to_le_bytes());
        let mut topo = [0u8; 24];
        topo[..4].copy_from_slice(&3u32.to_le_bytes());
        topo[4..8].copy_from_slice(&2u32.to_le_bytes());
        topo[20] = 4;
        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        bind_shader(&mut stream, 0, 64, 0, vs_n);
        bind_shader(
            &mut stream,
            1,
            64,
            vs_n,
            (blob.len() - vs_n as usize) as u32,
        );
        push_positions(&mut stream, &[-1.0, 1.0, 0.0, 1.0, -1.0, 0.0]);
        stream.push(REC_BIND_IB, &ib).unwrap();
        stream.push(REC_DRAW_INDEXED_INSTANCED, &topo).unwrap();
        let raw = paint_shader(&stream, &indexed, None, &mut []).unwrap();
        assert_eq!(pixel(&raw, 0, 0, 8), [255, 0, 0, 255]);
        assert_eq!(pixel(&raw, 1, 0, 8), [255, 255, 0, 255]);

        topo[12..16].copy_from_slice(&(-1i32).to_le_bytes());
        let mut stream = CmdStream::<512>::new();
        push_positions(&mut stream, &[-1.0, 1.0, 0.0, 1.0, -1.0, 0.0]);
        stream.push(REC_BIND_IB, &ib).unwrap();
        stream.push(REC_DRAW_INDEXED_INSTANCED, &topo).unwrap();
        assert_eq!(
            paint_shader(&stream, &indexed, None, &mut []),
            Err(ExecError::Shader)
        );

        draw[4..8].copy_from_slice(&0u32.to_le_bytes());
        let mut stream = CmdStream::<64>::new();
        assert!(stream.push(REC_DRAW_INSTANCED, &draw).is_ok());
        assert!(replay(stream.bytes(), &mut PipelineTracker::new()).is_err());
        draw[4..8].copy_from_slice(&65u32.to_le_bytes());
        let mut stream = CmdStream::<64>::new();
        assert!(stream.push(REC_DRAW_INSTANCED, &draw).is_ok());
        assert!(replay(stream.bytes(), &mut PipelineTracker::new()).is_err());
        topo[4..8].copy_from_slice(&2u32.to_le_bytes());
        topo[12..16].copy_from_slice(&0i32.to_le_bytes());
        topo[20] = 9;
        let mut stream = CmdStream::<64>::new();
        assert!(stream.push(REC_DRAW_INDEXED_INSTANCED, &topo).is_ok());
        assert!(replay(stream.bytes(), &mut PipelineTracker::new()).is_err());

        let mut color = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut color).unwrap();
        let mut depth = [0u8; 16];
        let mut stream = CmdStream::<512>::new();
        push_bytes(
            &mut stream,
            crate::cmdstream::REC_DEPTH_STATE,
            &[1, 1, 2, 1],
        );
        let mut clear = [0u8; 20];
        clear[8..12].copy_from_slice(&2u32.to_le_bytes());
        clear[12..16].copy_from_slice(&2u32.to_le_bytes());
        clear[16] = 255;
        push_bytes(&mut stream, REC_CLEAR_DSV, &clear);
        push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
        let mut z = [0u8; 8];
        z[..4].copy_from_slice(&0.5f32.to_le_bytes());
        push_bytes(&mut stream, crate::cmdstream::REC_PRIM_DEPTH, &z);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        draw_list(&mut stream, [255, 0, 0, 255], &fullscreen_pair());
        draw_list(&mut stream, [0, 255, 0, 255], &fullscreen_pair());
        let mut bias = [0u8; 12];
        bias[4..8].copy_from_slice(&(-0.25f32).to_le_bytes());
        bias[8..12].copy_from_slice(&1f32.to_le_bytes());
        stream.push(REC_DEPTH_BIAS, &bias).unwrap();
        draw_list(&mut stream, [0, 255, 0, 255], &fullscreen_pair());
        let mut scratch = [0f32; 12];
        execute(stream.bytes(), &mut surface, Some(&mut depth), &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [0, 255, 0, 255]);

        bias[4..8].copy_from_slice(&f32::NAN.to_le_bytes());
        let mut stream = CmdStream::<64>::new();
        assert!(stream.push(REC_DEPTH_BIAS, &bias).is_ok());
        assert!(replay(stream.bytes(), &mut PipelineTracker::new()).is_err());
    }

    #[test]
    fn float_clear_resolve_mips_and_dispatch() {
        use crate::dxbc::asm::Prog;
        use crate::dxbc::{
            KIND_INPUT, KIND_TEMP, KIND_UAV, OP_ATOMIC_IADD, OP_DCL_THREAD_GROUP, OP_ISHL, OP_RET,
            OP_STORE_RAW, OP_SYNC,
        };
        let mut raw = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut raw).unwrap();
        let mut stream = CmdStream::<512>::new();
        let mut payload = [0u8; 36];
        payload[0..4].copy_from_slice(&1u32.to_le_bytes());
        payload[12..16].copy_from_slice(&1u32.to_le_bytes());
        payload[16..20].copy_from_slice(&1u32.to_le_bytes());
        payload[20..24].copy_from_slice(&(2.5f32 / 255.0).to_le_bytes());
        payload[24..28].copy_from_slice(&(1.5f32 / 255.0).to_le_bytes());
        payload[28..32].copy_from_slice(&(0.5f32 / 255.0).to_le_bytes());
        payload[32..36].copy_from_slice(&1f32.to_le_bytes());
        stream.push(REC_CLEAR_RT_FLOAT, &payload).unwrap();
        let mut scratch = [0f32; 4];
        execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [2, 2, 0, 255]);
        assert_eq!(pixel(surface.data, 1, 0, 8), [0, 0, 0, 0]);

        payload[0..4].copy_from_slice(&3u32.to_le_bytes());
        payload[20..24].copy_from_slice(&1f32.to_le_bytes());
        payload[24..28].copy_from_slice(&(-1f32).to_le_bytes());
        payload[28..32].copy_from_slice(&(2.5f32 / 127.0).to_le_bytes());
        payload[32..36].copy_from_slice(&0f32.to_le_bytes());
        let mut stream = CmdStream::<128>::new();
        stream.push(REC_CLEAR_RT_FLOAT, &payload).unwrap();
        execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [127, 129, 2, 0]);

        let mut bgra = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::B8G8R8A8, &mut bgra).unwrap();
        payload[0..4].copy_from_slice(&4u32.to_le_bytes());
        payload[20..24].copy_from_slice(&0.5f32.to_le_bytes());
        payload[24..28].copy_from_slice(&0f32.to_le_bytes());
        payload[28..32].copy_from_slice(&1f32.to_le_bytes());
        payload[32..36].copy_from_slice(&1f32.to_le_bytes());
        let mut stream = CmdStream::<128>::new();
        stream.push(REC_CLEAR_RT_FLOAT, &payload).unwrap();
        execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [255, 0, 188, 255]);

        let mut depth = [0u8; 8];
        let mut ds = [0u8; 24];
        ds[8..12].copy_from_slice(&1u32.to_le_bytes());
        ds[12..16].copy_from_slice(&1u32.to_le_bytes());
        ds[16] = 1;
        ds[17] = 1;
        ds[20..24].copy_from_slice(&0.25f32.to_le_bytes());
        let mut stream = CmdStream::<128>::new();
        stream.push(REC_CLEAR_DS_FLOAT, &ds).unwrap();
        execute(stream.bytes(), &mut surface, Some(&mut depth), &mut scratch).unwrap();
        assert_eq!(u16::from_le_bytes([depth[0], depth[1]]), 16384);
        ds[16] = 3;
        ds[17] = 2;
        ds[18] = 0xab;
        ds[20..24].copy_from_slice(&0f32.to_le_bytes());
        let mut depth = [0u8; 16];
        let mut stream = CmdStream::<128>::new();
        stream.push(REC_CLEAR_DS_FLOAT, &ds).unwrap();
        execute(stream.bytes(), &mut surface, Some(&mut depth), &mut scratch).unwrap();
        assert_eq!(
            u32::from_le_bytes(depth[..4].try_into().unwrap()) & 0x00ff_ffff,
            0
        );
        assert_eq!(depth[3], 0xab);

        let mut image = [0u8; 32];
        image[0] = 0;
        image[3] = 0;
        image[4] = 1;
        image[7] = 255;
        image[16] = 1;
        image[19] = 255;
        image[20] = 1;
        image[23] = 255;
        let mut surface = bind(4, 2, 16, Format::R8G8B8A8, &mut image).unwrap();
        let mut resolve = [0u8; 28];
        resolve[8..12].copy_from_slice(&2u32.to_le_bytes());
        resolve[12..16].copy_from_slice(&2u32.to_le_bytes());
        resolve[16..20].copy_from_slice(&2i32.to_le_bytes());
        resolve[24] = 4;
        let mut stream = CmdStream::<128>::new();
        stream.push(REC_RESOLVE, &resolve).unwrap();
        execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 2, 0, 16), [1, 0, 0, 191]);

        let mut mip = [0u8; 32];
        mip[0] = 4;
        mip[4] = 4;
        mip[8] = 4;
        mip[12] = 8;
        let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut mip).unwrap();
        let mut stream = CmdStream::<64>::new();
        stream.push(REC_GEN_MIPS, &[1, 0, 0, 0]).unwrap();
        execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
        assert_eq!(mip[16], 5);

        let mut cs = Prog::cs50();
        cs.dcl_temps(1);
        let start = cs.begin(OP_DCL_THREAD_GROUP as u32);
        cs.push(2);
        cs.push(1);
        cs.push(1);
        cs.end(start);
        let start = cs.begin(OP_ISHL as u32);
        cs.dst(KIND_TEMP as u32, 0);
        cs.src(KIND_INPUT as u32, 0);
        cs.imm_u([2, 0, 0, 0]);
        cs.end(start);
        let start = cs.begin(OP_STORE_RAW as u32);
        cs.dst_mask(KIND_UAV as u32, 0, 1);
        cs.src(KIND_TEMP as u32, 0);
        cs.src(KIND_INPUT as u32, 0);
        cs.end(start);
        let start = cs.begin(OP_SYNC as u32);
        cs.or_op(start, 0x800);
        cs.end(start);
        let start = cs.begin(OP_ATOMIC_IADD as u32);
        cs.dst(KIND_UAV as u32, 0);
        cs.imm_u([8, 0, 0, 0]);
        cs.imm_u([1, 0, 0, 0]);
        cs.end(start);
        let start = cs.begin(OP_RET as u32);
        cs.end(start);
        let mut blob = [0u8; 512];
        let n = cs.container(&mut blob) as u32;
        let mut stream = CmdStream::<512>::new();
        bind_shader(&mut stream, 2, 32, 0, n);
        let mut dispatch = [0u8; 16];
        dispatch[0..4].copy_from_slice(&1u32.to_le_bytes());
        dispatch[4..8].copy_from_slice(&1u32.to_le_bytes());
        dispatch[8..12].copy_from_slice(&1u32.to_le_bytes());
        stream.push(REC_DISPATCH, &dispatch).unwrap();
        let mut uav = [0u8; 16];
        let mut code = [crate::dxbc::Inst::default(); 16];
        let mut vs_out = [[0f32; 4]; 8];
        let mut icb = [[0u32; 4]; 1];
        let mut mrt = [[0u8; 4]; 1];
        let mut color = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut color).unwrap();
        let mut mem = ShaderMem {
            blob: &blob,
            code: &mut code,
            vs_out: &mut vs_out,
            icb: &mut icb,
            mrt: &mut mrt,
            tex: [None, None, None, None],
            uav: &mut uav,
        };
        execute_shaders(
            stream.bytes(),
            &mut surface,
            None,
            None,
            &mut scratch,
            &mut [0u32; 4],
            &mut mem,
        )
        .unwrap();
        assert_eq!(u32::from_le_bytes(uav[0..4].try_into().unwrap()), 0);
        assert_eq!(u32::from_le_bytes(uav[4..8].try_into().unwrap()), 1);
        assert_eq!(u32::from_le_bytes(uav[8..12].try_into().unwrap()), 2);

        dispatch[0..4].copy_from_slice(&65u32.to_le_bytes());
        let mut stream = CmdStream::<64>::new();
        assert!(stream.push(REC_DISPATCH, &dispatch).is_ok());
        assert!(replay(stream.bytes(), &mut PipelineTracker::new()).is_err());
        ds[20..24].copy_from_slice(&f32::NAN.to_le_bytes());
        let mut stream = CmdStream::<64>::new();
        assert!(stream.push(REC_CLEAR_DS_FLOAT, &ds).is_ok());
        assert!(replay(stream.bytes(), &mut PipelineTracker::new()).is_err());
    }

    fn ppm_p6(rgba: &[u8], width: u32, height: u32, pitch: u32) -> Vec<u8> {
        let mut out = format!("P6\n{width} {height}\n255\n").into_bytes();
        let bpp = 4usize;
        for y in 0..height {
            for x in 0..width {
                let at = (y as usize) * (pitch as usize) + (x as usize) * bpp;
                out.extend_from_slice(&rgba[at..at + 3]);
            }
        }
        out
    }

    #[test]
    fn sampler_lod_present_and_upload() {
        let mut texels = [0u8; 20];
        texels[0..4].copy_from_slice(&[255, 0, 0, 255]);
        texels[4..8].copy_from_slice(&[0, 255, 0, 255]);
        texels[8..12].copy_from_slice(&[0, 0, 255, 255]);
        texels[12..16].copy_from_slice(&[255, 255, 255, 255]);
        texels[16..20].copy_from_slice(&[255, 255, 0, 255]);
        let tex = bind(2, 2, 8, Format::R8G8B8A8, &mut texels).unwrap();
        let base = SampleQuery {
            u: 0.25,
            v: 0.25,
            dudx: 0.0,
            dvdx: 0.0,
            dudy: 0.0,
            dvdy: 0.0,
            filter: 0,
            address: 1,
            bias: 0.0,
            explicit: None,
            aniso: 1,
            border: [9, 8, 7, 255],
            srgb: false,
            mips: 1,
        };
        let point = sample_ref(&tex, base);
        assert_eq!(point, [1.0, 0.0, 0.0, 1.0]);
        let linear = sample_ref(
            &tex,
            SampleQuery {
                u: 0.5,
                v: 0.5,
                filter: 1,
                ..base
            },
        );
        assert_eq!(
            [
                (linear[0] * 255.0).round() as u8,
                (linear[1] * 255.0).round() as u8,
                (linear[2] * 255.0).round() as u8,
                (linear[3] * 255.0).round() as u8,
            ],
            [128, 128, 128, 255]
        );
        let border = sample_ref(
            &tex,
            SampleQuery {
                u: -0.25,
                address: 3,
                ..base
            },
        );
        assert_eq!(border, [9.0 / 255.0, 8.0 / 255.0, 7.0 / 255.0, 1.0]);
        assert_eq!(texture_lod(1.0, 0.0, 0.0, 1.0, 2, 2, false), 1.0);
        let mip = sample_ref(
            &tex,
            SampleQuery {
                dudx: 1.0,
                dvdy: 1.0,
                mips: 2,
                ..base
            },
        );
        assert_eq!(mip, [1.0, 1.0, 0.0, 1.0]);
        let mut wide = [0u8; 16];
        wide[0..4].copy_from_slice(&[0, 0, 0, 255]);
        wide[4..8].copy_from_slice(&[255, 0, 0, 255]);
        let wide_tex = bind(4, 1, 16, Format::R8G8B8A8, &mut wide).unwrap();
        let aniso = sample_ref(
            &wide_tex,
            SampleQuery {
                u: 0.125,
                v: 0.5,
                dudx: 1.0,
                dvdy: 0.25,
                filter: 2,
                aniso: 2,
                mips: 1,
                ..base
            },
        );
        assert!((aniso[0] - 0.25).abs() < 1e-5);
        let mut srgb_px = [188u8, 0, 255, 255];
        let srgb_tex = bind(1, 1, 4, Format::R8G8B8A8, &mut srgb_px).unwrap();
        let decoded = sample_ref(
            &srgb_tex,
            SampleQuery {
                u: 0.0,
                v: 0.0,
                srgb: true,
                ..base
            },
        );
        assert_eq!(decoded[1], 0.0);
        assert_eq!(decoded[2], 1.0);
        assert_eq!(decoded[3], 1.0);
        assert!(decoded[0] > 0.5 && decoded[0] < 0.51);

        let mut color = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut color).unwrap();
        let blob = [
            255u8, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255,
        ];
        let mut upload = [0u8; 24];
        upload[8..12].copy_from_slice(&2u32.to_le_bytes());
        upload[12..16].copy_from_slice(&2u32.to_le_bytes());
        upload[20..24].copy_from_slice(&16u32.to_le_bytes());
        let mut present = [0u8; 12];
        present[4..8].copy_from_slice(&1u32.to_le_bytes());
        let mut stream = CmdStream::<128>::new();
        stream.push(REC_MAP_UPLOAD, &upload).unwrap();
        stream.push(REC_PRESENT_FLIP, &present).unwrap();
        let mut uav = [0u8; 16];
        let mut code = [crate::dxbc::Inst::default(); 4];
        let mut vs_out = [[0f32; 4]; 4];
        let mut icb = [[0u32; 4]; 1];
        let mut mrt = [[0u8; 4]; 1];
        let mut scratch = [0f32; 4];
        let mut mem = ShaderMem {
            blob: &blob,
            code: &mut code,
            vs_out: &mut vs_out,
            icb: &mut icb,
            mrt: &mut mrt,
            tex: [None, None, None, None],
            uav: &mut uav,
        };
        let sum = execute_shaders(
            stream.bytes(),
            &mut surface,
            None,
            None,
            &mut scratch,
            &mut [0u32; 4],
            &mut mem,
        )
        .unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [255, 0, 0, 255]);
        assert_eq!(uav, blob);
        assert_eq!(sum, checksum(&color));
        let ppm = ppm_p6(&color, 2, 2, 8);
        assert_eq!(&ppm[..11], b"P6\n2 2\n255\n");
        assert_eq!(checksum(&ppm), 0x4d23_a0b7);
        present[4] = 5;
        let mut stream = CmdStream::<64>::new();
        assert!(stream.push(REC_PRESENT_FLIP, &present).is_ok());
        assert!(replay(stream.bytes(), &mut PipelineTracker::new()).is_err());
    }
}
