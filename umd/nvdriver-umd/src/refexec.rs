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

mod blend_depth;
mod draw;
mod error;
mod executor;
mod raster;
mod resources;
mod sampling;
mod shader;
mod state;
mod surface_ops;

pub use error::ExecError;
pub use executor::{checksum, execute, execute_scene, execute_shaders, ShaderMem};

#[allow(unused_imports)]
pub(crate) use sampling::texture_lod;
pub(crate) use sampling::{fetch, sample, sample_ref, SampleQuery};

#[cfg(test)]
mod tests;
