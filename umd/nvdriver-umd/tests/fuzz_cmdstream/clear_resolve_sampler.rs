#[test]
fn fuzz_clear_resolve_mips_and_dispatch() {
    use nvdriver_umd64::cmdstream::{
        REC_CLEAR_DS_FLOAT, REC_CLEAR_RT_FLOAT, REC_DISPATCH, REC_GEN_MIPS, REC_RESOLVE,
    };
    use nvdriver_umd64::refexec::{execute_shaders, ShaderMem};
    let mut stream = CmdStream::<512>::new();
    let mut clear = [0u8; 36];
    clear[0..4].copy_from_slice(&1u32.to_le_bytes());
    clear[12..16].copy_from_slice(&2u32.to_le_bytes());
    clear[16..20].copy_from_slice(&2u32.to_le_bytes());
    clear[32..36].copy_from_slice(&1f32.to_le_bytes());
    stream.push(REC_CLEAR_RT_FLOAT, &clear).unwrap();
    let mut depth = [0u8; 24];
    depth[8..12].copy_from_slice(&2u32.to_le_bytes());
    depth[12..16].copy_from_slice(&2u32.to_le_bytes());
    depth[16] = 1;
    depth[17] = 1;
    depth[20..24].copy_from_slice(&1f32.to_le_bytes());
    stream.push(REC_CLEAR_DS_FLOAT, &depth).unwrap();
    let mut resolve = [0u8; 28];
    resolve[8..12].copy_from_slice(&2u32.to_le_bytes());
    resolve[12..16].copy_from_slice(&2u32.to_le_bytes());
    resolve[16..20].copy_from_slice(&2i32.to_le_bytes());
    resolve[24] = 1;
    stream.push(REC_RESOLVE, &resolve).unwrap();
    let mut dispatch = [0u8; 16];
    dispatch[..12].copy_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]);
    stream.push(REC_DISPATCH, &dispatch).unwrap();
    let mut mips = CmdStream::<32>::new();
    mips.push(REC_GEN_MIPS, &[1, 0, 0, 0]).unwrap();
    replay_all(mips.bytes());
    let valid = stream.bytes().to_vec();
    replay_all(&valid);
    for len in 0..=valid.len() {
        replay_all(&valid[..len]);
    }
    let mut rng = XorShift::new(0xE0_0036);
    for _ in 0..128 {
        let mut corrupted = valid.clone();
        let at = rng.below(corrupted.len());
        corrupted[at] ^= 1 << (rng.below(8) as u32);
        replay_all(&corrupted);
        let mut color = vec![0xAAu8; 8 * 32 + 64];
        let mut z = vec![0xA5u8; 8 * 8 * 4 + 64];
        let mut code = [nvdriver_umd64::dxbc::Inst::default(); 8];
        let mut vs_out = [[0f32; 4]; 8];
        let mut icb = [[0u32; 4]; 1];
        let mut mrt = [[0u8; 4]; 1];
        let mut scratch = [0f32; 4];
        let mut indices = [0u32; 4];
        let mut uav = [0u8; 16];
        {
            let mut surface = bind(8, 8, 32, Format::R8G8B8A8, &mut color).unwrap();
            let mut mem = ShaderMem {
                blob: &[],
                code: &mut code,
                vs_out: &mut vs_out,
                icb: &mut icb,
                mrt: &mut mrt,
                tex: [None, None, None, None],
                uav: &mut uav,
            };
            let _ = execute_shaders(
                &corrupted,
                &mut surface,
                Some(&mut z),
                None,
                &mut scratch,
                &mut indices,
                &mut mem,
            );
        }
        assert!(color[8 * 32..].iter().all(|byte| *byte == 0xAA));
        assert!(z[8 * 8 * 4..].iter().all(|byte| *byte == 0xA5));
    }
}

#[test]
fn fuzz_sampler_upload_and_present() {
    use nvdriver_umd64::cmdstream::{
        REC_CREATE_SAMPLER, REC_MAP_UPLOAD, REC_PRESENT_FLIP, REC_SET_SRV,
    };
    use nvdriver_umd64::refexec::{execute_shaders, ShaderMem};
    let mut stream = CmdStream::<256>::new();
    let mut sampler = [0u8; 16];
    sampler[1] = 1;
    sampler[2] = 3;
    sampler[3] = 2;
    stream.push(REC_CREATE_SAMPLER, &sampler).unwrap();
    let mut srv = [0u8; 8];
    srv[2] = 1;
    srv[4..6].copy_from_slice(&2u16.to_le_bytes());
    srv[6..8].copy_from_slice(&2u16.to_le_bytes());
    stream.push(REC_SET_SRV, &srv).unwrap();
    let mut upload = [0u8; 24];
    upload[8..12].copy_from_slice(&1u32.to_le_bytes());
    upload[12..16].copy_from_slice(&1u32.to_le_bytes());
    upload[20..24].copy_from_slice(&4u32.to_le_bytes());
    stream.push(REC_MAP_UPLOAD, &upload).unwrap();
    let mut present = [0u8; 12];
    present[4..8].copy_from_slice(&1u32.to_le_bytes());
    stream.push(REC_PRESENT_FLIP, &present).unwrap();
    let valid = stream.bytes().to_vec();
    replay_all(&valid);
    for len in 0..=valid.len() {
        replay_all(&valid[..len]);
    }
    let mut rng = XorShift::new(0xE0_0037);
    for _ in 0..64 {
        let mut corrupted = valid.clone();
        let at = rng.below(corrupted.len());
        corrupted[at] ^= 1 << (rng.below(8) as u32);
        replay_all(&corrupted);
        let mut color = vec![0xAAu8; 8 * 32 + 64];
        let mut code = [nvdriver_umd64::dxbc::Inst::default(); 4];
        let mut vs_out = [[0f32; 4]; 4];
        let mut icb = [[0u32; 4]; 1];
        let mut mrt = [[0u8; 4]; 1];
        let mut scratch = [0f32; 4];
        let mut indices = [0u32; 4];
        let mut uav = [0u8; 32];
        let blob = [7u8; 16];
        {
            let mut surface = bind(8, 8, 32, Format::R8G8B8A8, &mut color).unwrap();
            let mut mem = ShaderMem {
                blob: &blob,
                code: &mut code,
                vs_out: &mut vs_out,
                icb: &mut icb,
                mrt: &mut mrt,
                tex: [None, None, None, None],
                uav: &mut uav,
            };
            let _ = execute_shaders(
                &corrupted,
                &mut surface,
                None,
                None,
                &mut scratch,
                &mut indices,
                &mut mem,
            );
        }
        assert!(color[8 * 32..].iter().all(|byte| *byte == 0xAA));
    }
}
