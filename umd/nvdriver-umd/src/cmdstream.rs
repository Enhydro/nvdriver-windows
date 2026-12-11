//! Fixed-capacity UMD command records. No heap. Not a GPU submission.
//!
//! Encoding version 1, little-endian:
//! `NVCS` magic, `u16` version, `u16` header size (12), `u32` total length,
//! then records of `u16` type, `u16` payload length, payload.

use crate::state::{IndexBind, PipelineTracker, Scissor, VertexBind, Viewport};

pub const VERSION: u16 = 1;
pub const VERSION_V2: u16 = 2;
pub const HEADER_LEN: usize = 12;
pub const REC_TOPOLOGY: u16 = 1;
pub const REC_VIEWPORTS: u16 = 2;
pub const REC_SCISSORS: u16 = 3;
pub const REC_RENDER_TARGETS: u16 = 4;
pub const REC_CONSTANT_BUFFERS: u16 = 5;
pub const REC_SHADER_RESOURCES: u16 = 6;
pub const REC_SAMPLERS: u16 = 7;
pub const REC_VERTEX_BUFFERS: u16 = 8;
pub const REC_INDEX_BUFFER: u16 = 9;
pub const REC_DRAW: u16 = 10;
pub const REC_DRAW_INDEXED: u16 = 11;
pub const REC_PRESENT: u16 = 12;
/// Version-2 records. A version-1 decoder rejects these.
pub const REC_CLEAR_RTV: u16 = 13;
pub const REC_CLEAR_DSV: u16 = 14;
pub const REC_COPY_SUBRESOURCE: u16 = 15;
pub const REC_UPDATE_SUBRESOURCE: u16 = 16;
pub const REC_FF_VERTICES: u16 = 17;
pub const REC_DEPTH_STATE: u16 = 18;
pub const REC_BLEND_STATE: u16 = 19;
pub const REC_BIND_SRV: u16 = 20;
pub const REC_UV_VERTICES: u16 = 21;
pub const REC_INDEX_DATA: u16 = 22;
pub const REC_CULL_STATE: u16 = 23;
pub const REC_PRIM_DEPTH: u16 = 24;
pub const REC_BIND_SHADER: u16 = 25;
pub const REC_BIND_CB: u16 = 26;
pub const REC_STENCIL_STATE: u16 = 27;
pub const REC_CLEAR_STENCIL: u16 = 28;
pub const REC_SHADER_RESOURCE_SLOT: u16 = 29;
pub const REC_SAMPLER_SLOT: u16 = 30;
pub const REC_BIND_IB: u16 = 31;
/// Indexed draw that carries a topology. Wire type 32. The older record 11 stays `REC_DRAW_INDEXED`.
pub const REC_DRAW_INDEXED_TOPO: u16 = 32;
pub const REC_SCISSOR_RECT: u16 = 33;
pub const REC_BLEND_CONST: u16 = 34;
pub const REC_DRAW_INSTANCED: u16 = 35;
pub const REC_DRAW_INDEXED_INSTANCED: u16 = 36;
pub const REC_DEPTH_BIAS: u16 = 37;
pub const REC_CLEAR_RT_FLOAT: u16 = 38;
pub const REC_CLEAR_DS_FLOAT: u16 = 39;
pub const REC_RESOLVE: u16 = 40;
pub const REC_GEN_MIPS: u16 = 41;
pub const REC_DISPATCH: u16 = 42;
pub const REC_CREATE_SAMPLER: u16 = 43;
pub const REC_SET_SRV: u16 = 44;
pub const REC_MAP_UPLOAD: u16 = 45;
pub const REC_PRESENT_FLIP: u16 = 46;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamError {
    Full,
    Truncated,
    Corrupt,
    BadVersion,
    /// A version-2 record appeared in a version-1 stream, or a v1 decoder saw one.
    Unsupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Summary {
    pub viewports: u8,
    pub scissors: u8,
    pub render_targets: u8,
    pub topology: u32,
    pub draws: u32,
    pub indexed_draws: u32,
    pub presents: u32,
}

pub struct CmdStream<const N: usize> {
    len: usize,
    buf: [u8; N],
}

impl<const N: usize> CmdStream<N> {
    pub const fn new() -> Self {
        Self {
            len: 0,
            buf: [0; N],
        }
    }

    pub fn reset(&mut self) {
        self.len = 0;
    }

    pub fn bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }

    fn ensure_header(&mut self) -> Result<(), StreamError> {
        if self.len > 0 {
            return Ok(());
        }
        if N < HEADER_LEN {
            return Err(StreamError::Full);
        }
        self.buf[0..4].copy_from_slice(b"NVCS");
        self.buf[4..6].copy_from_slice(&VERSION.to_le_bytes());
        self.buf[6..8].copy_from_slice(&(HEADER_LEN as u16).to_le_bytes());
        self.buf[8..12].copy_from_slice(&(HEADER_LEN as u32).to_le_bytes());
        self.len = HEADER_LEN;
        Ok(())
    }

    fn update_total(&mut self) {
        self.buf[8..12].copy_from_slice(&(self.len as u32).to_le_bytes());
    }

    pub fn reserve(&mut self, kind: u16, payload: usize) -> Result<usize, StreamError> {
        if payload > u16::MAX as usize {
            return Err(StreamError::Corrupt);
        }
        self.ensure_header()?;
        let need = 4 + payload;
        let end = self.len.checked_add(need).ok_or(StreamError::Full)?;
        if end > N {
            return Err(StreamError::Full);
        }
        let at = self.len;
        self.buf[at..at + 2].copy_from_slice(&kind.to_le_bytes());
        self.buf[at + 2..at + 4].copy_from_slice(&(payload as u16).to_le_bytes());
        Ok(at + 4)
    }

    pub fn commit(&mut self, end: usize) {
        self.len = end;
        self.update_total();
    }

    pub fn write_at(&mut self, at: usize, bytes: &[u8]) -> Result<(), StreamError> {
        let end = at.checked_add(bytes.len()).ok_or(StreamError::Corrupt)?;
        if end > N {
            return Err(StreamError::Full);
        }
        self.buf[at..end].copy_from_slice(bytes);
        Ok(())
    }

    pub fn push(&mut self, kind: u16, payload: &[u8]) -> Result<(), StreamError> {
        let at = self.reserve(kind, payload.len())?;
        self.write_at(at, payload)?;
        self.commit(at + payload.len());
        if kind >= REC_CLEAR_RTV {
            self.buf[4..6].copy_from_slice(&VERSION_V2.to_le_bytes());
        }
        Ok(())
    }
}

impl<const N: usize> Default for CmdStream<N> {
    fn default() -> Self {
        Self::new()
    }
}

fn read_u16(bytes: &[u8], at: usize) -> Result<u16, StreamError> {
    let end = at.checked_add(2).ok_or(StreamError::Truncated)?;
    let raw: [u8; 2] = bytes
        .get(at..end)
        .ok_or(StreamError::Truncated)?
        .try_into()
        .map_err(|_| StreamError::Truncated)?;
    Ok(u16::from_le_bytes(raw))
}

fn read_u32(bytes: &[u8], at: usize) -> Result<u32, StreamError> {
    let end = at.checked_add(4).ok_or(StreamError::Truncated)?;
    let raw: [u8; 4] = bytes
        .get(at..end)
        .ok_or(StreamError::Truncated)?
        .try_into()
        .map_err(|_| StreamError::Truncated)?;
    Ok(u32::from_le_bytes(raw))
}

fn read_i32(bytes: &[u8], at: usize) -> Result<i32, StreamError> {
    Ok(read_u32(bytes, at)? as i32)
}

fn read_f32(bytes: &[u8], at: usize) -> Result<f32, StreamError> {
    Ok(f32::from_le_bytes(read_u32(bytes, at)?.to_le_bytes()))
}

/// Replay with a version-2 decoder. Version-1 streams still replay.
/// GPU submission is not performed.
pub fn replay(bytes: &[u8], tracker: &mut PipelineTracker) -> Result<Summary, StreamError> {
    replay_limited(bytes, tracker, VERSION_V2)
}

/// `max_version` 1 rejects a version-2 header and any version-2 record type.
pub fn replay_limited(
    bytes: &[u8],
    tracker: &mut PipelineTracker,
    max_version: u16,
) -> Result<Summary, StreamError> {
    if bytes.is_empty() {
        return Ok(Summary {
            viewports: tracker.viewport_count(),
            scissors: tracker.scissor_count(),
            render_targets: tracker.render_target_count(),
            topology: tracker.topology(),
            draws: 0,
            indexed_draws: 0,
            presents: 0,
        });
    }
    if bytes.len() < HEADER_LEN {
        return Err(StreamError::Truncated);
    }
    if &bytes[0..4] != b"NVCS" {
        return Err(StreamError::Corrupt);
    }
    let header_version = read_u16(bytes, 4)?;
    if header_version == 0 || header_version > VERSION_V2 || header_version > max_version {
        return Err(StreamError::BadVersion);
    }
    if read_u16(bytes, 6)? as usize != HEADER_LEN {
        return Err(StreamError::Corrupt);
    }
    let total = read_u32(bytes, 8)? as usize;
    if total < HEADER_LEN || total > bytes.len() {
        return Err(StreamError::Truncated);
    }
    let mut summary = Summary {
        viewports: 0,
        scissors: 0,
        render_targets: 0,
        topology: 0,
        draws: 0,
        indexed_draws: 0,
        presents: 0,
    };
    let mut cursor = HEADER_LEN;
    while cursor < total {
        if cursor + 4 > total {
            return Err(StreamError::Truncated);
        }
        let kind = read_u16(bytes, cursor)?;
        let payload = read_u16(bytes, cursor + 2)? as usize;
        let body = cursor + 4;
        let next = body.checked_add(payload).ok_or(StreamError::Corrupt)?;
        if next > total {
            return Err(StreamError::Truncated);
        }
        apply_record(
            bytes,
            body,
            kind,
            payload,
            header_version,
            tracker,
            &mut summary,
        )?;
        cursor = next;
    }
    if cursor != total {
        return Err(StreamError::Corrupt);
    }
    summary.viewports = tracker.viewport_count();
    summary.scissors = tracker.scissor_count();
    summary.render_targets = tracker.render_target_count();
    summary.topology = tracker.topology();
    Ok(summary)
}

fn apply_record(
    bytes: &[u8],
    body: usize,
    kind: u16,
    payload: usize,
    header_version: u16,
    tracker: &mut PipelineTracker,
    summary: &mut Summary,
) -> Result<(), StreamError> {
    let fail = |status: i32| {
        if status == 0 {
            Ok(())
        } else {
            Err(StreamError::Corrupt)
        }
    };
    match kind {
        REC_TOPOLOGY => {
            if payload != 4 {
                return Err(StreamError::Corrupt);
            }
            let topology = read_u32(bytes, body)?;
            fail(tracker.set_topology(topology))?;
        }
        REC_VIEWPORTS => apply_viewports(bytes, body, payload, tracker)?,
        REC_SCISSORS => apply_scissors(bytes, body, payload, tracker)?,
        REC_RENDER_TARGETS => {
            if payload != 2 {
                return Err(StreamError::Corrupt);
            }
            let count = bytes[body] as usize;
            fail(tracker.set_render_targets(count))?;
        }
        REC_CONSTANT_BUFFERS | REC_SHADER_RESOURCES | REC_SAMPLERS => {
            if payload != 4 {
                return Err(StreamError::Corrupt);
            }
            let stage = u32::from(bytes[body]);
            let start = u32::from(bytes[body + 1]);
            let count = read_u16(bytes, body + 2)? as usize;
            let status = match kind {
                REC_CONSTANT_BUFFERS => tracker.set_constant_buffers(stage, start, count),
                REC_SHADER_RESOURCES => tracker.set_shader_resources(stage, start, count),
                _ => tracker.set_samplers(stage, start, count),
            };
            fail(status)?;
        }
        REC_VERTEX_BUFFERS => apply_vertex_buffers(bytes, body, payload, tracker)?,
        REC_INDEX_BUFFER => {
            if payload != 8 {
                return Err(StreamError::Corrupt);
            }
            let format = read_u32(bytes, body)?;
            fail(tracker.set_index_buffer(IndexBind { format }))?;
        }
        REC_DRAW => {
            if payload != 8 {
                return Err(StreamError::Corrupt);
            }
            summary.draws = summary.draws.saturating_add(1);
        }
        REC_DRAW_INDEXED => {
            if payload != 12 {
                return Err(StreamError::Corrupt);
            }
            let _ = read_i32(bytes, body + 8)?;
            summary.indexed_draws = summary.indexed_draws.saturating_add(1);
        }
        REC_PRESENT => {
            if payload != 12 {
                return Err(StreamError::Corrupt);
            }
            summary.presents = summary.presents.saturating_add(1);
        }
        REC_CLEAR_RTV | REC_UPDATE_SUBRESOURCE | REC_COPY_SUBRESOURCE => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 24 {
                return Err(StreamError::Corrupt);
            }
        }
        REC_CLEAR_DSV => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 20 {
                return Err(StreamError::Corrupt);
            }
        }
        REC_FF_VERTICES => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if !ff_vertex_payload_ok(payload) {
                return Err(StreamError::Corrupt);
            }
        }
        REC_DEPTH_STATE | REC_CULL_STATE => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 4 {
                return Err(StreamError::Corrupt);
            }
        }
        REC_BLEND_STATE | REC_BIND_SRV | REC_PRIM_DEPTH => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 8 {
                return Err(StreamError::Corrupt);
            }
        }
        REC_UV_VERTICES => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if !uv_vertex_payload_ok(payload) {
                return Err(StreamError::Corrupt);
            }
        }
        REC_INDEX_DATA => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if !index_payload_ok(bytes, body, payload) {
                return Err(StreamError::Corrupt);
            }
        }
        REC_BIND_SHADER => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 16 {
                return Err(StreamError::Corrupt);
            }
        }
        REC_BIND_CB => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 16 || bytes[body] > 3 {
                return Err(StreamError::Corrupt);
            }
            let len = read_u32(bytes, body + 8)?;
            if !len.is_multiple_of(16) {
                return Err(StreamError::Corrupt);
            }
        }
        REC_STENCIL_STATE => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 8 || !(1..=8).contains(&bytes[body + 3]) {
                return Err(StreamError::Corrupt);
            }
            if !(1..=8).contains(&bytes[body + 4])
                || !(1..=8).contains(&bytes[body + 5])
                || !(1..=8).contains(&bytes[body + 6])
            {
                return Err(StreamError::Corrupt);
            }
        }
        REC_CLEAR_STENCIL => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 20 {
                return Err(StreamError::Corrupt);
            }
        }
        REC_SHADER_RESOURCE_SLOT => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 4 || bytes[body] > 3 {
                return Err(StreamError::Corrupt);
            }
        }
        REC_SAMPLER_SLOT => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 4 || bytes[body] > 3 || bytes[body + 1] > 1 || bytes[body + 2] > 2 {
                return Err(StreamError::Corrupt);
            }
        }
        REC_BIND_IB => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 12 {
                return Err(StreamError::Corrupt);
            }
            let format = read_u16(bytes, body)?;
            let off = read_u32(bytes, body + 4)?;
            let len = read_u32(bytes, body + 8)?;
            let align = match format {
                57 => 2,
                42 => 4,
                _ => return Err(StreamError::Corrupt),
            };
            if !off.is_multiple_of(align) || !len.is_multiple_of(align) {
                return Err(StreamError::Corrupt);
            }
        }
        REC_DRAW_INDEXED_TOPO => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 16 {
                return Err(StreamError::Corrupt);
            }
            let topo = read_u32(bytes, body + 12)?;
            if !matches!(topo, 4 | 5) {
                return Err(StreamError::Corrupt);
            }
        }
        REC_SCISSOR_RECT => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 20 {
                return Err(StreamError::Corrupt);
            }
        }
        REC_BLEND_CONST => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 16 {
                return Err(StreamError::Corrupt);
            }
        }
        REC_DRAW_INSTANCED => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 16 {
                return Err(StreamError::Corrupt);
            }
            let instances = read_u32(bytes, body + 4)?;
            if instances == 0 || instances > 64 {
                return Err(StreamError::Corrupt);
            }
        }
        REC_DRAW_INDEXED_INSTANCED => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 24 {
                return Err(StreamError::Corrupt);
            }
            let instances = read_u32(bytes, body + 4)?;
            let topo = *bytes.get(body + 20).ok_or(StreamError::Truncated)?;
            if instances == 0 || instances > 64 || !matches!(topo, 4 | 5) {
                return Err(StreamError::Corrupt);
            }
        }
        REC_DEPTH_BIAS => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 12 {
                return Err(StreamError::Corrupt);
            }
            let slope = read_f32(bytes, body + 4)?;
            let clamp = read_f32(bytes, body + 8)?;
            if !slope.is_finite() || !clamp.is_finite() || !(0.0..=1.0).contains(&clamp) {
                return Err(StreamError::Corrupt);
            }
        }
        REC_CLEAR_RT_FLOAT => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 36 || read_u32(bytes, body)? > 4 {
                return Err(StreamError::Corrupt);
            }
        }
        REC_CLEAR_DS_FLOAT => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 24 {
                return Err(StreamError::Corrupt);
            }
            let flags = *bytes.get(body + 16).ok_or(StreamError::Truncated)?;
            let format = *bytes.get(body + 17).ok_or(StreamError::Truncated)?;
            let depth = read_f32(bytes, body + 20)?;
            if !matches!(flags, 1..=3)
                || !matches!(format, 1..=3)
                || (flags & 2 != 0 && format != 2)
                || !depth.is_finite()
            {
                return Err(StreamError::Corrupt);
            }
        }
        REC_RESOLVE => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 28 {
                return Err(StreamError::Corrupt);
            }
            let samples = *bytes.get(body + 24).ok_or(StreamError::Truncated)?;
            if !matches!(samples, 1 | 4) {
                return Err(StreamError::Corrupt);
            }
        }
        REC_GEN_MIPS => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 4 {
                return Err(StreamError::Corrupt);
            }
            let levels = *bytes.get(body).ok_or(StreamError::Truncated)?;
            if !(1..=4).contains(&levels) {
                return Err(StreamError::Corrupt);
            }
        }
        REC_DISPATCH => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 16 {
                return Err(StreamError::Corrupt);
            }
            let gx = read_u32(bytes, body)? as u64;
            let gy = read_u32(bytes, body + 4)? as u64;
            let gz = read_u32(bytes, body + 8)? as u64;
            let stride = read_u32(bytes, body + 12)?;
            let groups = gx.checked_mul(gy).and_then(|n| n.checked_mul(gz));
            if groups.is_none_or(|n| n > 64)
                || (stride != 0 && (stride > 1024 || !stride.is_multiple_of(4)))
            {
                return Err(StreamError::Corrupt);
            }
        }
        REC_CREATE_SAMPLER => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 16 {
                return Err(StreamError::Corrupt);
            }
            let slot = *bytes.get(body).ok_or(StreamError::Truncated)?;
            let filter = *bytes.get(body + 1).ok_or(StreamError::Truncated)?;
            let address = *bytes.get(body + 2).ok_or(StreamError::Truncated)?;
            let aniso = *bytes.get(body + 3).ok_or(StreamError::Truncated)?;
            let bias = read_f32(bytes, body + 8)?;
            if slot > 3
                || filter > 2
                || address > 3
                || !(1..=2).contains(&aniso)
                || !bias.is_finite()
                || !(-16.0..=16.0).contains(&bias)
            {
                return Err(StreamError::Corrupt);
            }
        }
        REC_SET_SRV => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 8 {
                return Err(StreamError::Corrupt);
            }
            let slot = *bytes.get(body).ok_or(StreamError::Truncated)?;
            let srgb = *bytes.get(body + 1).ok_or(StreamError::Truncated)?;
            let mips = *bytes.get(body + 2).ok_or(StreamError::Truncated)?;
            if slot > 3 || srgb > 1 || !(1..=4).contains(&mips) {
                return Err(StreamError::Corrupt);
            }
        }
        REC_MAP_UPLOAD => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 24 {
                return Err(StreamError::Corrupt);
            }
        }
        REC_PRESENT_FLIP => {
            if header_version < VERSION_V2 {
                return Err(StreamError::Unsupported);
            }
            if payload != 12 {
                return Err(StreamError::Corrupt);
            }
            let sub = read_u32(bytes, body)?;
            let sync = read_u32(bytes, body + 4)?;
            let flags = read_u32(bytes, body + 8)?;
            if sub != 0 || sync > 4 || flags != 0 {
                return Err(StreamError::Corrupt);
            }
        }
        _ => return Err(StreamError::Corrupt),
    }
    Ok(())
}

fn apply_viewports(
    bytes: &[u8],
    body: usize,
    payload: usize,
    tracker: &mut PipelineTracker,
) -> Result<(), StreamError> {
    if payload < 2 {
        return Err(StreamError::Corrupt);
    }
    let count = read_u16(bytes, body)? as usize;
    if payload != 2 + count * 24 || count > 16 {
        return Err(StreamError::Corrupt);
    }
    for index in 0..count {
        let at = body + 2 + index * 24;
        let viewport = Viewport {
            x: read_f32(bytes, at)?,
            y: read_f32(bytes, at + 4)?,
            width: read_f32(bytes, at + 8)?,
            height: read_f32(bytes, at + 12)?,
            min_depth: read_f32(bytes, at + 16)?,
            max_depth: read_f32(bytes, at + 20)?,
        };
        if tracker.set_viewport_n(index, viewport, count) != 0 {
            return Err(StreamError::Corrupt);
        }
    }
    if count == 0 {
        tracker.set_viewports(&[]).stream()?;
    }
    Ok(())
}

fn apply_scissors(
    bytes: &[u8],
    body: usize,
    payload: usize,
    tracker: &mut PipelineTracker,
) -> Result<(), StreamError> {
    if payload < 2 {
        return Err(StreamError::Corrupt);
    }
    let count = read_u16(bytes, body)? as usize;
    if payload != 2 + count * 16 || count > 16 {
        return Err(StreamError::Corrupt);
    }
    for index in 0..count {
        let at = body + 2 + index * 16;
        let scissor = Scissor {
            left: read_i32(bytes, at)?,
            top: read_i32(bytes, at + 4)?,
            right: read_i32(bytes, at + 8)?,
            bottom: read_i32(bytes, at + 12)?,
        };
        if tracker.set_scissor_n(index, scissor, count) != 0 {
            return Err(StreamError::Corrupt);
        }
    }
    if count == 0 {
        tracker.set_scissors(0).stream()?;
    }
    Ok(())
}

fn apply_vertex_buffers(
    bytes: &[u8],
    body: usize,
    payload: usize,
    tracker: &mut PipelineTracker,
) -> Result<(), StreamError> {
    if payload < 4 {
        return Err(StreamError::Corrupt);
    }
    let start = read_u16(bytes, body)? as u32;
    let count = read_u16(bytes, body + 2)? as usize;
    if payload != 4 + count * 4 || count > 32 {
        return Err(StreamError::Corrupt);
    }
    let mut binds = [VertexBind { stride: 0 }; 32];
    for (index, bind) in binds.iter_mut().enumerate().take(count) {
        bind.stride = read_u32(bytes, body + 4 + index * 4)?;
    }
    if tracker.set_vertex_buffers(start, &binds[..count]) != 0 {
        return Err(StreamError::Corrupt);
    }
    Ok(())
}

fn uv_vertex_payload_ok(payload: usize) -> bool {
    if payload < 6 {
        return false;
    }
    let count = (payload - 6) / 16;
    (payload - 6).is_multiple_of(16) && count <= 6
}

fn index_payload_ok(bytes: &[u8], body: usize, payload: usize) -> bool {
    if payload < 4 {
        return false;
    }
    let format = u16::from_le_bytes([bytes[body], bytes[body + 1]]);
    let count = u16::from_le_bytes([bytes[body + 2], bytes[body + 3]]) as usize;
    let width = match format {
        57 => 2,
        42 => 4,
        _ => return false,
    };
    count <= 12 && payload == 4 + count * width
}

fn ff_vertex_payload_ok(payload: usize) -> bool {
    if payload < 6 {
        return false;
    }
    let count = (payload - 6) / 8;
    (payload - 6).is_multiple_of(8) && count <= 6
}

/// Visit each record. `max_version` 1 rejects a version-2 header and version-2 types.
pub fn for_each(
    bytes: &[u8],
    max_version: u16,
    mut visit: impl FnMut(u16, &[u8]) -> Result<(), StreamError>,
) -> Result<u16, StreamError> {
    if bytes.is_empty() {
        return Ok(0);
    }
    if bytes.len() < HEADER_LEN {
        return Err(StreamError::Truncated);
    }
    if &bytes[0..4] != b"NVCS" {
        return Err(StreamError::Corrupt);
    }
    let header_version = read_u16(bytes, 4)?;
    if header_version == 0 || header_version > VERSION_V2 || header_version > max_version {
        return Err(StreamError::BadVersion);
    }
    if read_u16(bytes, 6)? as usize != HEADER_LEN {
        return Err(StreamError::Corrupt);
    }
    let total = read_u32(bytes, 8)? as usize;
    if total < HEADER_LEN || total > bytes.len() {
        return Err(StreamError::Truncated);
    }
    let mut cursor = HEADER_LEN;
    while cursor < total {
        if cursor + 4 > total {
            return Err(StreamError::Truncated);
        }
        let kind = read_u16(bytes, cursor)?;
        let payload_len = read_u16(bytes, cursor + 2)? as usize;
        let body = cursor + 4;
        let next = body.checked_add(payload_len).ok_or(StreamError::Corrupt)?;
        if next > total {
            return Err(StreamError::Truncated);
        }
        if kind >= REC_CLEAR_RTV && header_version < VERSION_V2 {
            return Err(StreamError::Unsupported);
        }
        visit(kind, &bytes[body..next])?;
        cursor = next;
    }
    if cursor != total {
        return Err(StreamError::Corrupt);
    }
    Ok(header_version)
}

trait StatusToStream {
    fn stream(self) -> Result<(), StreamError>;
}

impl StatusToStream for i32 {
    fn stream(self) -> Result<(), StreamError> {
        if self == 0 {
            Ok(())
        } else {
            Err(StreamError::Corrupt)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vp() -> Viewport {
        Viewport {
            x: 1.0,
            y: 2.0,
            width: 3.0,
            height: 4.0,
            min_depth: 0.0,
            max_depth: 1.0,
        }
    }

    #[test]
    fn round_trip_replay_matches_a_fresh_tracker() {
        let mut encoded = CmdStream::<512>::new();
        let mut direct = PipelineTracker::new();
        direct.set_topology(4).stream().unwrap();
        encoded.push(REC_TOPOLOGY, &4u32.to_le_bytes()).unwrap();
        direct.set_viewport_n(0, vp(), 1).stream().unwrap();
        let mut payload = [0u8; 26];
        payload[0..2].copy_from_slice(&1u16.to_le_bytes());
        payload[2..6].copy_from_slice(&1f32.to_le_bytes());
        payload[6..10].copy_from_slice(&2f32.to_le_bytes());
        payload[10..14].copy_from_slice(&3f32.to_le_bytes());
        payload[14..18].copy_from_slice(&4f32.to_le_bytes());
        payload[22..26].copy_from_slice(&1f32.to_le_bytes());
        encoded.push(REC_VIEWPORTS, &payload).unwrap();
        encoded
            .push(REC_DRAW, &{
                let mut raw = [0u8; 8];
                raw[0..4].copy_from_slice(&3u32.to_le_bytes());
                raw
            })
            .unwrap();
        let mut replayed = PipelineTracker::new();
        let summary = replay(encoded.bytes(), &mut replayed).unwrap();
        assert_eq!(replayed.topology(), direct.topology());
        assert_eq!(replayed.viewport_count(), direct.viewport_count());
        assert_eq!(replayed.viewport(0), direct.viewport(0));
        assert_eq!(summary.draws, 1);
        assert_eq!(summary.topology, 4);
    }

    #[test]
    fn full_truncated_and_corrupt_streams_fail() {
        let mut tiny = CmdStream::<24>::new();
        tiny.push(REC_TOPOLOGY, &1u32.to_le_bytes()).unwrap();
        assert_eq!(tiny.push(REC_DRAW, &[0u8; 8]), Err(StreamError::Full));
        let bytes = tiny.bytes();
        assert_eq!(
            replay(&bytes[..bytes.len() - 1], &mut PipelineTracker::new()),
            Err(StreamError::Truncated)
        );
        let mut corrupt = [0u8; 24];
        corrupt[..bytes.len()].copy_from_slice(bytes);
        corrupt[0] = b'X';
        assert_eq!(
            replay(&corrupt[..bytes.len()], &mut PipelineTracker::new()),
            Err(StreamError::Corrupt)
        );
        let mut bad_ver = [0u8; 16];
        bad_ver[..4].copy_from_slice(b"NVCS");
        bad_ver[4..6].copy_from_slice(&99u16.to_le_bytes());
        bad_ver[6..8].copy_from_slice(&12u16.to_le_bytes());
        bad_ver[8..12].copy_from_slice(&12u32.to_le_bytes());
        assert_eq!(
            replay(&bad_ver[..12], &mut PipelineTracker::new()),
            Err(StreamError::BadVersion)
        );
    }
}
