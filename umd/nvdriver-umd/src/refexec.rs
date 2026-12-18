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
mod tests {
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
