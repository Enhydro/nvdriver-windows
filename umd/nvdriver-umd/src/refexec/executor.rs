use super::blend_depth::clear_stencil;
use super::draw::{dispatch_draw, draw_indexed_instanced, draw_indexed_topo, draw_instanced};
use super::resources::{
    bind_cb, bind_ib, bind_sampler_slot, bind_shader, bind_srv_slot, create_sampler, map_upload,
    present_flip, set_srv,
};
use super::shader::dispatch_cs;
use super::state::{CbBind, IbBind, Pipe, SampSlot, StageBind};
use super::surface_ops::{
    clear_ds_float, clear_dsv, clear_rt_float, clear_rtv, copy_sub, generate_mips, load_indices,
    load_vertices, resolve_sub,
};
use super::*;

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

pub(super) fn execute_inner<'a>(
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
