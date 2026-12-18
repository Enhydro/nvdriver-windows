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
