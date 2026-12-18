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
