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
