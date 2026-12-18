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
