//! Host-testable D3D11 state objects and the bound pipeline tracker.
//!
//! Argument-struct layouts are not measured yet, so the DDI create/set entry
//! points are not parsed here. See `docs/UMD_STATE_TRACKER.md`.

use crate::abi::{E_INVALIDARG, E_OUTOFMEMORY, S_OK};
use crate::logic::{
    blend_state_private_bytes, depth_stencil_state_private_bytes, element_layout_private_bytes,
    query_private_bytes, rasterizer_state_private_bytes, sampler_private_bytes,
};

pub const CB_SLOTS: usize = 14;
pub const SRV_SLOTS: usize = 128;
pub const SAMPLER_SLOTS: usize = 16;
pub const RT_SLOTS: usize = 8;
pub const VIEWPORT_SLOTS: usize = 16;
pub const VB_SLOTS: usize = 32;
pub const MAX_ELEMENTS: usize = 32;
pub const VIEWPORT_BOUNDS_MAX: f32 = 32_767.0;
pub const MAX_VB_STRIDE: u32 = 2_048;
const STORE_CAP: usize = 32;
const KIND_BLEND: u32 = 1;
const KIND_DEPTH: u32 = 2;
const KIND_RASTER: u32 = 3;
const KIND_SAMPLER: u32 = 4;
const KIND_LAYOUT: u32 = 5;
const KIND_QUERY: u32 = 6;
const APPEND_ALIGNED: u32 = 0xffff_ffff;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlendTarget {
    pub enable: bool,
    pub src: u32,
    pub dst: u32,
    pub op: u32,
    pub src_alpha: u32,
    pub dst_alpha: u32,
    pub op_alpha: u32,
    pub write_mask: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlendDesc {
    pub alpha_to_coverage: bool,
    pub independent: bool,
    pub targets: [BlendTarget; RT_SLOTS],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StencilOpDesc {
    pub fail: u32,
    pub depth_fail: u32,
    pub pass: u32,
    pub func: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DepthDesc {
    pub depth_enable: bool,
    pub depth_write_mask: u32,
    pub depth_func: u32,
    pub stencil_enable: bool,
    pub stencil_read_mask: u8,
    pub stencil_write_mask: u8,
    pub front: StencilOpDesc,
    pub back: StencilOpDesc,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RasterizerDesc {
    pub fill_mode: u32,
    pub cull_mode: u32,
    pub front_ccw: bool,
    pub depth_bias: i32,
    pub depth_bias_clamp: f32,
    pub slope_scaled_depth_bias: f32,
    pub depth_clip: bool,
    pub scissor: bool,
    pub multisample: bool,
    pub antialiased_line: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SamplerDesc {
    pub filter: u32,
    pub address_u: u32,
    pub address_v: u32,
    pub address_w: u32,
    pub mip_lod_bias: f32,
    pub max_anisotropy: u32,
    pub comparison: u32,
    pub min_lod: f32,
    pub max_lod: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputElement {
    pub semantic: [u8; 16],
    pub semantic_len: u8,
    pub format: u32,
    pub slot: u32,
    pub aligned_byte_offset: u32,
    pub slot_class: u32,
    pub step_rate: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueryDesc {
    pub query: u32,
    pub misc_flags: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub min_depth: f32,
    pub max_depth: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scissor {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VertexBind {
    pub stride: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndexBind {
    pub format: u32,
}

fn fnv_byte(hash: u64, byte: u8) -> u64 {
    hash.wrapping_mul(0x1000_0000_01b3) ^ u64::from(byte)
}

fn fnv_u32(mut hash: u64, value: u32) -> u64 {
    for byte in value.to_le_bytes() {
        hash = fnv_byte(hash, byte);
    }
    hash
}

fn fnv_bool(hash: u64, value: bool) -> u64 {
    fnv_byte(hash, u8::from(value))
}

fn valid_blend_factor(value: u32) -> bool {
    (1..=19).contains(&value)
}

fn valid_blend_op(value: u32) -> bool {
    (1..=5).contains(&value)
}

fn valid_target(target: &BlendTarget) -> bool {
    valid_blend_factor(target.src)
        && valid_blend_factor(target.dst)
        && valid_blend_factor(target.src_alpha)
        && valid_blend_factor(target.dst_alpha)
        && valid_blend_op(target.op)
        && valid_blend_op(target.op_alpha)
        && target.write_mask <= 0x0f
}

pub fn validate_blend(desc: &BlendDesc) -> i32 {
    let last = if desc.independent { RT_SLOTS } else { 1 };
    if desc.targets[..last].iter().all(valid_target) {
        S_OK
    } else {
        E_INVALIDARG
    }
}

fn valid_cmp(value: u32) -> bool {
    (1..=8).contains(&value)
}

fn valid_stencil(op: &StencilOpDesc) -> bool {
    (1..=8).contains(&op.fail)
        && (1..=8).contains(&op.depth_fail)
        && (1..=8).contains(&op.pass)
        && valid_cmp(op.func)
}

pub fn validate_depth(desc: &DepthDesc) -> i32 {
    if matches!(desc.depth_write_mask, 0 | 1)
        && valid_cmp(desc.depth_func)
        && valid_stencil(&desc.front)
        && valid_stencil(&desc.back)
    {
        S_OK
    } else {
        E_INVALIDARG
    }
}

pub fn validate_rasterizer(desc: &RasterizerDesc) -> i32 {
    if (2..=3).contains(&desc.fill_mode)
        && (1..=3).contains(&desc.cull_mode)
        && desc.depth_bias_clamp.is_finite()
        && desc.slope_scaled_depth_bias.is_finite()
    {
        S_OK
    } else {
        E_INVALIDARG
    }
}

pub fn validate_sampler(desc: &SamplerDesc) -> i32 {
    let anisotropic = matches!(desc.filter, 0x55 | 0xd5);
    let anisotropy_ok = !anisotropic || (1..=16).contains(&desc.max_anisotropy);
    if desc.filter <= 0x1ff
        && (1..=5).contains(&desc.address_u)
        && (1..=5).contains(&desc.address_v)
        && (1..=5).contains(&desc.address_w)
        && valid_cmp(desc.comparison)
        && desc.mip_lod_bias.is_finite()
        && desc.min_lod.is_finite()
        && desc.max_lod.is_finite()
        && desc.min_lod <= desc.max_lod
        && anisotropy_ok
    {
        S_OK
    } else {
        E_INVALIDARG
    }
}

pub fn validate_elements(elements: &[InputElement]) -> i32 {
    if elements.len() > MAX_ELEMENTS {
        return E_INVALIDARG;
    }
    for element in elements {
        let len = element.semantic_len as usize;
        if len == 0 || len > element.semantic.len() {
            return E_INVALIDARG;
        }
        if element.slot >= VB_SLOTS as u32 || element.format == 0 {
            return E_INVALIDARG;
        }
        if element.slot_class > 1 {
            return E_INVALIDARG;
        }
        if element.slot_class == 0 && element.step_rate != 0 {
            return E_INVALIDARG;
        }
        if element.aligned_byte_offset != APPEND_ALIGNED && element.aligned_byte_offset > 2048 {
            return E_INVALIDARG;
        }
    }
    S_OK
}

pub fn validate_query(desc: &QueryDesc) -> i32 {
    if desc.query <= 15 && matches!(desc.misc_flags, 0 | 1) {
        S_OK
    } else {
        E_INVALIDARG
    }
}

fn hash_blend(desc: &BlendDesc) -> u64 {
    let mut hash = fnv_bool(0xcbf2_9ce4_8422_2325, desc.alpha_to_coverage);
    hash = fnv_bool(hash, desc.independent);
    let last = if desc.independent { RT_SLOTS } else { 1 };
    for target in &desc.targets[..last] {
        hash = fnv_bool(hash, target.enable);
        hash = fnv_u32(hash, target.src);
        hash = fnv_u32(hash, target.dst);
        hash = fnv_u32(hash, target.op);
        hash = fnv_u32(hash, target.src_alpha);
        hash = fnv_u32(hash, target.dst_alpha);
        hash = fnv_u32(hash, target.op_alpha);
        hash = fnv_byte(hash, target.write_mask);
    }
    hash
}

fn hash_depth(desc: &DepthDesc) -> u64 {
    let mut hash = fnv_bool(0xcbf2_9ce4_8422_2325, desc.depth_enable);
    hash = fnv_u32(hash, desc.depth_write_mask);
    hash = fnv_u32(hash, desc.depth_func);
    hash = fnv_bool(hash, desc.stencil_enable);
    hash = fnv_byte(hash, desc.stencil_read_mask);
    hash = fnv_byte(hash, desc.stencil_write_mask);
    for face in [desc.front, desc.back] {
        hash = fnv_u32(hash, face.fail);
        hash = fnv_u32(hash, face.depth_fail);
        hash = fnv_u32(hash, face.pass);
        hash = fnv_u32(hash, face.func);
    }
    hash
}

fn hash_rasterizer(desc: &RasterizerDesc) -> u64 {
    let mut hash = fnv_u32(0xcbf2_9ce4_8422_2325, desc.fill_mode);
    hash = fnv_u32(hash, desc.cull_mode);
    hash = fnv_bool(hash, desc.front_ccw);
    hash = fnv_u32(hash, desc.depth_bias as u32);
    hash = fnv_u32(hash, desc.depth_bias_clamp.to_bits());
    hash = fnv_u32(hash, desc.slope_scaled_depth_bias.to_bits());
    hash = fnv_bool(hash, desc.depth_clip);
    hash = fnv_bool(hash, desc.scissor);
    hash = fnv_bool(hash, desc.multisample);
    fnv_bool(hash, desc.antialiased_line)
}

fn hash_sampler(desc: &SamplerDesc) -> u64 {
    let mut hash = fnv_u32(0xcbf2_9ce4_8422_2325, desc.filter);
    hash = fnv_u32(hash, desc.address_u);
    hash = fnv_u32(hash, desc.address_v);
    hash = fnv_u32(hash, desc.address_w);
    hash = fnv_u32(hash, desc.mip_lod_bias.to_bits());
    hash = fnv_u32(hash, desc.max_anisotropy);
    hash = fnv_u32(hash, desc.comparison);
    hash = fnv_u32(hash, desc.min_lod.to_bits());
    fnv_u32(hash, desc.max_lod.to_bits())
}

fn hash_elements(elements: &[InputElement]) -> u64 {
    let mut hash = fnv_u32(0xcbf2_9ce4_8422_2325, elements.len() as u32);
    for element in elements {
        hash = fnv_u32(hash, u32::from(element.semantic_len));
        hash = fnv_u32(hash, element.format);
        hash = fnv_u32(hash, element.slot);
        hash = fnv_u32(hash, element.aligned_byte_offset);
        hash = fnv_u32(hash, element.slot_class);
        hash = fnv_u32(hash, element.step_rate);
        for byte in &element.semantic[..element.semantic_len as usize] {
            hash = fnv_byte(hash, *byte);
        }
    }
    hash
}

fn hash_query(desc: &QueryDesc) -> u64 {
    fnv_u32(fnv_u32(0xcbf2_9ce4_8422_2325, desc.query), desc.misc_flags)
}

#[derive(Clone, Copy)]
struct Record {
    live: bool,
    kind: u32,
    hash: u64,
    /// Async-query completion latch. Set by `query_end`, cleared by
    /// `query_begin` and `alloc`. Only `KIND_QUERY` records use it.
    ready: bool,
}

pub struct ObjectStore {
    records: [Record; STORE_CAP],
}

impl ObjectStore {
    pub const fn new() -> Self {
        Self {
            records: [Record {
                live: false,
                kind: 0,
                hash: 0,
                ready: false,
            }; STORE_CAP],
        }
    }

    fn alloc(&mut self, kind: u32, hash: u64, private: &mut [u8]) -> i32 {
        if private.len() != 16 {
            return E_INVALIDARG;
        }
        let Some(index) = self.records.iter().position(|slot| !slot.live) else {
            return E_OUTOFMEMORY;
        };
        self.records[index] = Record {
            live: true,
            kind,
            hash,
            ready: false,
        };
        let id = (index as u32) + 1;
        private[0..4].copy_from_slice(&id.to_le_bytes());
        private[4..8].copy_from_slice(&kind.to_le_bytes());
        private[8..16].copy_from_slice(&hash.to_le_bytes());
        S_OK
    }

    pub fn destroy(&mut self, private: &mut [u8], kind: u32) -> i32 {
        if private.len() != 16 {
            return E_INVALIDARG;
        }
        let id = u32::from_le_bytes(private[0..4].try_into().unwrap_or([0; 4]));
        let stored_kind = u32::from_le_bytes(private[4..8].try_into().unwrap_or([0; 4]));
        if id == 0 || stored_kind != kind || id as usize > STORE_CAP {
            return E_INVALIDARG;
        }
        let index = (id as usize) - 1;
        if !self.records[index].live || self.records[index].kind != kind {
            return E_INVALIDARG;
        }
        self.records[index].live = false;
        private.fill(0);
        S_OK
    }

    pub fn reset(&mut self) {
        for record in &mut self.records {
            record.live = false;
            record.kind = 0;
            record.hash = 0;
            record.ready = false;
        }
    }

    /// Query latch transitions. `private` is the 16-byte blob written by
    /// `alloc`; only live `KIND_QUERY` records whose stored hash still
    /// matches may change state. Everything else fails closed.
    fn query_record(&mut self, private: &[u8]) -> Result<&mut Record, i32> {
        if private.len() != 16 {
            return Err(E_INVALIDARG);
        }
        let id = u32::from_le_bytes(private[0..4].try_into().unwrap_or([0; 4]));
        let stored_kind = u32::from_le_bytes(private[4..8].try_into().unwrap_or([0; 4]));
        if id == 0 || stored_kind != KIND_QUERY || id as usize > STORE_CAP {
            return Err(E_INVALIDARG);
        }
        let blob = u64::from_le_bytes(private[8..16].try_into().unwrap_or([0; 8]));
        let record = &mut self.records[(id as usize) - 1];
        if !record.live || record.kind != KIND_QUERY || blob != record.hash {
            return Err(E_INVALIDARG);
        }
        Ok(record)
    }

    /// Arms a query: data becomes unavailable until `query_end`.
    pub fn query_begin(&mut self, private: &[u8]) -> i32 {
        match self.query_record(private) {
            Ok(record) => {
                record.ready = false;
                S_OK
            }
            Err(status) => status,
        }
    }

    /// Completes a query: `query_poll` reports ready afterwards.
    pub fn query_end(&mut self, private: &[u8]) -> i32 {
        match self.query_record(private) {
            Ok(record) => {
                record.ready = true;
                S_OK
            }
            Err(status) => status,
        }
    }

    /// Latch read for `GetData`. Returns `None` for unknown, freed, or
    /// hash-mismatched blobs (fail closed); otherwise the ready bit.
    pub fn query_ready(&self, private: &[u8]) -> Option<bool> {
        if private.len() != 16 {
            return None;
        }
        let id = u32::from_le_bytes(private[0..4].try_into().ok()?);
        if id == 0 || id as usize > STORE_CAP {
            return None;
        }
        let stored_kind = u32::from_le_bytes(private[4..8].try_into().ok()?);
        let blob = u64::from_le_bytes(private[8..16].try_into().ok()?);
        let record = self.records[(id as usize) - 1];
        if !record.live
            || record.kind != KIND_QUERY
            || stored_kind != KIND_QUERY
            || blob != record.hash
        {
            return None;
        }
        Some(record.ready)
    }

    pub fn hash_of(&self, private: &[u8]) -> Option<u64> {
        if private.len() != 16 {
            return None;
        }
        let id = u32::from_le_bytes(private[0..4].try_into().ok()?);
        if id == 0 || id as usize > STORE_CAP {
            return None;
        }
        let record = self.records[(id as usize) - 1];
        let blob = u64::from_le_bytes(private[8..16].try_into().ok()?);
        if !record.live || blob != record.hash {
            return None;
        }
        Some(record.hash)
    }
}

impl Default for ObjectStore {
    fn default() -> Self {
        Self::new()
    }
}

pub fn create_blend(store: &mut ObjectStore, desc: &BlendDesc, private: &mut [u8]) -> i32 {
    if private.len() != blend_state_private_bytes() || validate_blend(desc) != S_OK {
        return E_INVALIDARG;
    }
    store.alloc(KIND_BLEND, hash_blend(desc), private)
}

pub fn create_depth(store: &mut ObjectStore, desc: &DepthDesc, private: &mut [u8]) -> i32 {
    if private.len() != depth_stencil_state_private_bytes() || validate_depth(desc) != S_OK {
        return E_INVALIDARG;
    }
    store.alloc(KIND_DEPTH, hash_depth(desc), private)
}

pub fn create_rasterizer(
    store: &mut ObjectStore,
    desc: &RasterizerDesc,
    private: &mut [u8],
) -> i32 {
    if private.len() != rasterizer_state_private_bytes() || validate_rasterizer(desc) != S_OK {
        return E_INVALIDARG;
    }
    store.alloc(KIND_RASTER, hash_rasterizer(desc), private)
}

pub fn create_sampler(store: &mut ObjectStore, desc: &SamplerDesc, private: &mut [u8]) -> i32 {
    if private.len() != sampler_private_bytes() || validate_sampler(desc) != S_OK {
        return E_INVALIDARG;
    }
    store.alloc(KIND_SAMPLER, hash_sampler(desc), private)
}

pub fn create_layout(
    store: &mut ObjectStore,
    elements: &[InputElement],
    private: &mut [u8],
) -> i32 {
    if validate_elements(elements) != S_OK {
        return E_INVALIDARG;
    }
    if private.len() != element_layout_private_bytes() {
        return E_INVALIDARG;
    }
    store.alloc(KIND_LAYOUT, hash_elements(elements), private)
}

pub fn destroy_blend(store: &mut ObjectStore, private: &mut [u8]) -> i32 {
    store.destroy(private, KIND_BLEND)
}
pub fn destroy_depth(store: &mut ObjectStore, private: &mut [u8]) -> i32 {
    store.destroy(private, KIND_DEPTH)
}
pub fn destroy_rasterizer(store: &mut ObjectStore, private: &mut [u8]) -> i32 {
    store.destroy(private, KIND_RASTER)
}
pub fn destroy_sampler(store: &mut ObjectStore, private: &mut [u8]) -> i32 {
    store.destroy(private, KIND_SAMPLER)
}
pub fn destroy_layout(store: &mut ObjectStore, private: &mut [u8]) -> i32 {
    store.destroy(private, KIND_LAYOUT)
}
pub fn destroy_query(store: &mut ObjectStore, private: &mut [u8]) -> i32 {
    store.destroy(private, KIND_QUERY)
}

pub fn create_query(store: &mut ObjectStore, desc: &QueryDesc, private: &mut [u8]) -> i32 {
    if private.len() != query_private_bytes() || validate_query(desc) != S_OK {
        return E_INVALIDARG;
    }
    store.alloc(KIND_QUERY, hash_query(desc), private)
}

fn range_ok(start: u32, count: usize, cap: usize) -> bool {
    let start = start as usize;
    start <= cap && count <= cap - start
}

fn stage_ok(stage: u32) -> bool {
    stage < 6
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PipelineTracker {
    viewport_count: u8,
    viewports: [Viewport; VIEWPORT_SLOTS],
    scissor_count: u8,
    scissors: [Scissor; VIEWPORT_SLOTS],
    rt_count: u8,
    topology: u32,
    index_format: u32,
    cb: [[Option<u64>; CB_SLOTS]; 6],
}

impl PipelineTracker {
    pub const fn new() -> Self {
        Self {
            viewport_count: 0,
            viewports: [Viewport {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
                min_depth: 0.0,
                max_depth: 1.0,
            }; VIEWPORT_SLOTS],
            scissor_count: 0,
            scissors: [Scissor {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            }; VIEWPORT_SLOTS],
            rt_count: 0,
            topology: 0,
            index_format: 0,
            cb: [[None; CB_SLOTS]; 6],
        }
    }

    pub fn topology(&self) -> u32 {
        self.topology
    }

    pub fn set_viewports(&mut self, viewports: &[Viewport]) -> i32 {
        if viewports.len() > VIEWPORT_SLOTS {
            return E_INVALIDARG;
        }
        for viewport in viewports {
            if !viewport_ok(viewport) {
                return E_INVALIDARG;
            }
        }
        for (slot, viewport) in self.viewports.iter_mut().zip(viewports.iter()) {
            *slot = *viewport;
        }
        self.viewport_count = viewports.len() as u8;
        S_OK
    }

    pub fn viewport_count(&self) -> u8 {
        self.viewport_count
    }

    pub fn viewport(&self, index: usize) -> Option<Viewport> {
        self.viewports
            .get(index)
            .copied()
            .filter(|_| index < self.viewport_count as usize)
    }

    /// Write one viewport without building the whole array on the stack.
    pub fn set_viewport_n(&mut self, index: usize, viewport: Viewport, total: usize) -> i32 {
        if total > VIEWPORT_SLOTS || index >= total || !viewport_ok(&viewport) {
            return E_INVALIDARG;
        }
        self.viewports[index] = viewport;
        self.viewport_count = total as u8;
        S_OK
    }

    pub fn set_scissors(&mut self, count: usize) -> i32 {
        if count > VIEWPORT_SLOTS {
            return E_INVALIDARG;
        }
        self.scissor_count = count as u8;
        S_OK
    }

    pub fn scissor_count(&self) -> u8 {
        self.scissor_count
    }

    pub fn set_scissor_n(&mut self, index: usize, scissor: Scissor, total: usize) -> i32 {
        if total > VIEWPORT_SLOTS || index >= total {
            return E_INVALIDARG;
        }
        self.scissors[index] = scissor;
        self.scissor_count = total as u8;
        S_OK
    }

    pub fn scissor(&self, index: usize) -> Option<Scissor> {
        self.scissors
            .get(index)
            .copied()
            .filter(|_| index < self.scissor_count as usize)
    }

    pub fn set_render_targets(&mut self, count: usize) -> i32 {
        if count > RT_SLOTS {
            return E_INVALIDARG;
        }
        self.rt_count = count as u8;
        S_OK
    }

    pub fn render_target_count(&self) -> u8 {
        self.rt_count
    }

    pub fn set_topology(&mut self, topology: u32) -> i32 {
        let ok = matches!(topology, 1..=5 | 10..=13 | 33..=64);
        if ok {
            self.topology = topology;
            S_OK
        } else {
            E_INVALIDARG
        }
    }

    pub fn set_constant_buffers(&mut self, stage: u32, start: u32, count: usize) -> i32 {
        if !stage_ok(stage) || !range_ok(start, count, CB_SLOTS) {
            return E_INVALIDARG;
        }
        for slot in start..start + count as u32 {
            self.cb[stage as usize][slot as usize] = Some(1);
        }
        S_OK
    }

    pub fn constant_buffer(&self, stage: u32, slot: u32) -> Result<Option<u64>, i32> {
        if !stage_ok(stage) || slot as usize >= CB_SLOTS {
            return Err(E_INVALIDARG);
        }
        Ok(self.cb[stage as usize][slot as usize])
    }

    pub fn set_shader_resources(&mut self, stage: u32, start: u32, count: usize) -> i32 {
        if !stage_ok(stage) || !range_ok(start, count, SRV_SLOTS) {
            return E_INVALIDARG;
        }
        S_OK
    }

    pub fn set_samplers(&mut self, stage: u32, start: u32, count: usize) -> i32 {
        if !stage_ok(stage) || !range_ok(start, count, SAMPLER_SLOTS) {
            E_INVALIDARG
        } else {
            S_OK
        }
    }

    pub fn set_vertex_buffers(&mut self, start: u32, binds: &[VertexBind]) -> i32 {
        if !range_ok(start, binds.len(), VB_SLOTS) {
            return E_INVALIDARG;
        }
        if binds
            .iter()
            .any(|bind| bind.stride == 0 || bind.stride > MAX_VB_STRIDE)
        {
            return E_INVALIDARG;
        }
        S_OK
    }

    pub fn set_index_buffer(&mut self, bind: IndexBind) -> i32 {
        if matches!(bind.format, 42 | 57) {
            self.index_format = bind.format;
            S_OK
        } else {
            E_INVALIDARG
        }
    }

    pub fn index_format(&self) -> u32 {
        self.index_format
    }

    pub fn clear(&mut self) {
        self.viewport_count = 0;
        self.scissor_count = 0;
        self.rt_count = 0;
        self.topology = 0;
        self.index_format = 0;
        for stage in &mut self.cb {
            for slot in stage.iter_mut() {
                *slot = None;
            }
        }
    }
}

impl Default for PipelineTracker {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) fn viewport_ok(viewport: &Viewport) -> bool {
    let values = [
        viewport.x,
        viewport.y,
        viewport.width,
        viewport.height,
        viewport.min_depth,
        viewport.max_depth,
    ];
    if values.iter().any(|value| !value.is_finite()) {
        return false;
    }
    if viewport.width < 0.0 || viewport.height < 0.0 {
        return false;
    }
    if viewport.x + viewport.width > VIEWPORT_BOUNDS_MAX
        || viewport.y + viewport.height > VIEWPORT_BOUNDS_MAX
    {
        return false;
    }
    (0.0..=1.0).contains(&viewport.min_depth)
        && (0.0..=1.0).contains(&viewport.max_depth)
        && viewport.min_depth <= viewport.max_depth
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> BlendTarget {
        BlendTarget {
            enable: true,
            src: 2,
            dst: 1,
            op: 1,
            src_alpha: 2,
            dst_alpha: 1,
            op_alpha: 1,
            write_mask: 0x0f,
        }
    }

    fn blend() -> BlendDesc {
        BlendDesc {
            alpha_to_coverage: false,
            independent: false,
            targets: [target(); RT_SLOTS],
        }
    }

    fn depth() -> DepthDesc {
        let face = StencilOpDesc {
            fail: 1,
            depth_fail: 1,
            pass: 1,
            func: 8,
        };
        DepthDesc {
            depth_enable: true,
            depth_write_mask: 1,
            depth_func: 4,
            stencil_enable: false,
            stencil_read_mask: 0xff,
            stencil_write_mask: 0xff,
            front: face,
            back: face,
        }
    }

    fn raster() -> RasterizerDesc {
        RasterizerDesc {
            fill_mode: 3,
            cull_mode: 3,
            front_ccw: false,
            depth_bias: 0,
            depth_bias_clamp: 0.0,
            slope_scaled_depth_bias: 0.0,
            depth_clip: true,
            scissor: false,
            multisample: false,
            antialiased_line: false,
        }
    }

    fn sampler() -> SamplerDesc {
        SamplerDesc {
            filter: 0x15,
            address_u: 1,
            address_v: 1,
            address_w: 1,
            mip_lod_bias: 0.0,
            max_anisotropy: 1,
            comparison: 1,
            min_lod: 0.0,
            max_lod: 3.4e38,
        }
    }

    #[test]
    fn blend_depth_raster_sampler_query_round_trip_and_hash() {
        let mut store = ObjectStore::new();
        let mut a = [0u8; 16];
        let mut b = [0u8; 16];
        assert_eq!(create_blend(&mut store, &blend(), &mut a), S_OK);
        assert_eq!(create_blend(&mut store, &blend(), &mut b), S_OK);
        assert_ne!(u32::from_le_bytes(a[0..4].try_into().unwrap()), 0);
        assert_ne!(a[0..4], b[0..4]);
        assert_eq!(store.hash_of(&a), store.hash_of(&b));
        let mut bad = blend();
        bad.targets[0].write_mask = 0x10;
        assert_eq!(create_blend(&mut store, &bad, &mut a), E_INVALIDARG);
        assert_eq!(create_depth(&mut store, &depth(), &mut a), S_OK);
        assert_eq!(create_rasterizer(&mut store, &raster(), &mut a), S_OK);
        assert_eq!(create_sampler(&mut store, &sampler(), &mut a), S_OK);
        assert_eq!(
            create_query(
                &mut store,
                &QueryDesc {
                    query: 0,
                    misc_flags: 1,
                },
                &mut b
            ),
            S_OK
        );
        assert_eq!(
            create_query(
                &mut store,
                &QueryDesc {
                    query: 16,
                    misc_flags: 0,
                },
                &mut b
            ),
            E_INVALIDARG
        );
        assert_eq!(store.destroy(&mut a, KIND_SAMPLER), S_OK);
        assert_eq!(store.destroy(&mut a, KIND_SAMPLER), E_INVALIDARG);
    }

    #[test]
    fn element_layout_limits_and_sampler_anisotropy() {
        assert_eq!(validate_elements(&[]), S_OK);
        let mut element = InputElement {
            semantic: *b"POSITION\0\0\0\0\0\0\0\0",
            semantic_len: 8,
            format: 28,
            slot: 31,
            aligned_byte_offset: APPEND_ALIGNED,
            slot_class: 0,
            step_rate: 0,
        };
        assert_eq!(validate_elements(&[element]), S_OK);
        element.slot = 32;
        assert_eq!(validate_elements(&[element]), E_INVALIDARG);
        element.slot = 0;
        element.step_rate = 1;
        assert_eq!(validate_elements(&[element]), E_INVALIDARG);
        element.step_rate = 0;
        let too_many = [element; 33];
        assert_eq!(validate_elements(&too_many), E_INVALIDARG);
        let mut bad = sampler();
        bad.filter = 0x55;
        bad.max_anisotropy = 0;
        assert_eq!(validate_sampler(&bad), E_INVALIDARG);
        bad.max_anisotropy = 16;
        assert_eq!(validate_sampler(&bad), S_OK);
        bad.min_lod = 2.0;
        bad.max_lod = 1.0;
        assert_eq!(validate_sampler(&bad), E_INVALIDARG);
    }

    fn vp(width: f32) -> Viewport {
        Viewport {
            x: 0.0,
            y: 0.0,
            width,
            height: 1.0,
            min_depth: 0.0,
            max_depth: 1.0,
        }
    }

    #[test]
    fn pipeline_slot_boundaries() {
        let mut pipe = PipelineTracker::new();
        let sixteen = [vp(1.0); 16];
        assert_eq!(pipe.set_viewports(&sixteen), S_OK);
        assert_eq!(pipe.viewport_count(), 16);
        assert_eq!(pipe.set_viewports(&[vp(1.0); 17]), E_INVALIDARG);
        assert_eq!(pipe.set_viewports(&[vp(-1.0)]), E_INVALIDARG);
        assert_eq!(pipe.set_scissors(16), S_OK);
        assert_eq!(pipe.set_scissors(17), E_INVALIDARG);
        assert_eq!(pipe.set_render_targets(8), S_OK);
        assert_eq!(pipe.set_render_targets(9), E_INVALIDARG);
        assert_eq!(pipe.set_constant_buffers(0, 13, 1), S_OK);
        assert_eq!(pipe.constant_buffer(0, 13), Ok(Some(1)));
        assert_eq!(pipe.set_constant_buffers(0, 13, 2), E_INVALIDARG);
        assert_eq!(pipe.set_constant_buffers(6, 0, 1), E_INVALIDARG);
        assert_eq!(pipe.set_shader_resources(1, 127, 1), S_OK);
        assert_eq!(pipe.set_shader_resources(1, 0, 129), E_INVALIDARG);
        assert_eq!(pipe.set_samplers(2, 15, 1), S_OK);
        assert_eq!(pipe.set_samplers(2, 15, 2), E_INVALIDARG);
        assert_eq!(
            pipe.set_vertex_buffers(31, &[VertexBind { stride: 16 }]),
            S_OK
        );
        assert_eq!(
            pipe.set_vertex_buffers(31, &[VertexBind { stride: 16 }, VertexBind { stride: 16 }]),
            E_INVALIDARG
        );
        assert_eq!(
            pipe.set_vertex_buffers(0, &[VertexBind { stride: 2049 }]),
            E_INVALIDARG
        );
        assert_eq!(pipe.set_index_buffer(IndexBind { format: 57 }), S_OK);
        assert_eq!(
            pipe.set_index_buffer(IndexBind { format: 28 }),
            E_INVALIDARG
        );
        assert_eq!(pipe.set_topology(4), S_OK);
        assert_eq!(pipe.topology(), 4);
        assert_eq!(pipe.set_topology(0), E_INVALIDARG);
    }
}
