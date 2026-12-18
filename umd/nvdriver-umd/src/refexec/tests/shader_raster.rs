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
        -1.0f32, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, -1.0, -1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0,
        -1.0, 1.0, 1.0, -1.0, -1.0, 0.0, 1.0,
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
    use crate::dxbc::{KIND_INPUT, KIND_OUTPUT, KIND_TEMP, OP_DP3, OP_DP4, OP_MAD, OP_MOV, OP_RET};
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
