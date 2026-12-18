use super::blend_depth::blend_bytes;
use super::raster::{covered, fill_triangle, Paint, Vert};
use super::resources::cb_views;
use super::state::{CbBind, Pipe};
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

fn pixel(data: &[u8], x: usize, y: usize, pitch: usize) -> [u8; 4] {
    let at = y * pitch + x * 4;
    [data[at], data[at + 1], data[at + 2], data[at + 3]]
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

include!("tests/core_clear_draw.rs");
include!("tests/depth_blend_texture.rs");
include!("tests/shader_raster.rs");
include!("tests/perspective.rs");
include!("tests/indexed_instanced.rs");
include!("tests/clear_sampler.rs");
