// ---------------------------------------------------------------------------
// P-Muse-12: NVCS 31..34 + shader_vm varyings/slots (P1-34).
// ---------------------------------------------------------------------------

#[test]
fn fuzz_cmdstream_p1_34_records() {
    use nvdriver_umd64::cmdstream::{
        REC_BIND_IB, REC_BLEND_CONST, REC_CLEAR_RTV, REC_DRAW_INDEXED_TOPO, REC_FF_VERTICES,
        REC_SCISSOR_RECT, REC_VIEWPORTS,
    };
    use nvdriver_umd64::dxbc::Inst;
    use nvdriver_umd64::refexec::{execute_shaders, ShaderMem};

    let mut rng = XorShift::new(0xE0_0040);

    fn raw_stream(records: &[(u16, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"NVCS");
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&12u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        for &(kind, payload) in records {
            out.extend_from_slice(&kind.to_le_bytes());
            out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
            out.extend_from_slice(payload);
        }
        let total = out.len() as u32;
        out[8..12].copy_from_slice(&total.to_le_bytes());
        out
    }

    fn ib_record(format: u16, off: u32, len: u32) -> [u8; 12] {
        let mut payload = [0u8; 12];
        payload[0..2].copy_from_slice(&format.to_le_bytes());
        payload[4..8].copy_from_slice(&off.to_le_bytes());
        payload[8..12].copy_from_slice(&len.to_le_bytes());
        payload
    }
    fn topo_record(count: u32, start: u32, base: i32, topo: u32) -> [u8; 16] {
        let mut payload = [0u8; 16];
        payload[0..4].copy_from_slice(&count.to_le_bytes());
        payload[4..8].copy_from_slice(&start.to_le_bytes());
        payload[8..12].copy_from_slice(&base.to_le_bytes());
        payload[12..16].copy_from_slice(&topo.to_le_bytes());
        payload
    }

    let valid = raw_stream(&[
        (REC_BIND_IB, &ib_record(42, 0, 12)),
        (REC_DRAW_INDEXED_TOPO, &topo_record(3, 0, 0, 4)),
        (
            REC_SCISSOR_RECT,
            &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 8, 0, 0, 0, 8, 0, 0, 0],
        ),
        (REC_BLEND_CONST, &[0u8; 16]),
    ]);
    let mut tracker = PipelineTracker::new();
    replay(&valid, &mut tracker).expect("valid P1-34 stream replays");

    let execute_guarded = |bytes: &[u8], blob: &[u8]| {
        let mut color = vec![0xAAu8; 32 * 8 + 64];
        let mut depth = vec![0xA5u8; 8 * 8 * 4 + 64];
        let mut code = [Inst::default(); 16];
        let mut vs_out = [[0f32; 4]; 64];
        let mut icb = [[0u32; 4]; 2];
        let mut mrt = [[0u8; 4]; 64];
        let mut scratch = [0f32; 12];
        let mut indices = [0u32; 16];
        {
            let mut surface = bind(8, 8, 32, Format::B8G8R8A8, &mut color).expect("bind color");
            let mut mem = ShaderMem {
                blob,
                code: &mut code,
                vs_out: &mut vs_out,
                icb: &mut icb,
                mrt: &mut mrt,
                tex: [None, None, None, None],
                uav: &mut [],
            };
            let _ = execute_shaders(
                bytes,
                &mut surface,
                Some(&mut depth),
                None,
                &mut scratch,
                &mut indices,
                &mut mem,
            );
        }
        assert!(
            color[32 * 8..].iter().all(|&b| b == 0xAA),
            "color guard corrupted"
        );
        assert!(
            depth[8 * 8 * 4..].iter().all(|&b| b == 0xA5),
            "depth guard corrupted"
        );
    };
    let blob: Vec<u8> = (0..256).map(|i| i as u8).collect();
    execute_guarded(&valid, &blob);

    // Every truncation + single-bit flips through both decoders/executors.
    for len in 0..=valid.len() {
        replay_all(&valid[..len]);
    }
    for byte_idx in 0..valid.len() {
        for bit in [0u32, 7] {
            let mut corrupted = valid.clone();
            corrupted[byte_idx] ^= 1u8 << bit;
            replay_all(&corrupted);
        }
    }

    // Hostile field combinations per record kind.
    for _ in 0..256 {
        let format = [0u16, 41, 42, 43, 57, 58, u16::MAX][rng.below(7)];
        let off = [0u32, 1, 2, 4, 4096, u32::MAX - 4][rng.below(6)];
        let len = [0u32, 1, 2, 4, 12, 16, u32::MAX][rng.below(7)];
        let ib = ib_record(format, off, len);
        let topo = topo_record(
            [0, 1, 3, 64, 65, u32::MAX][rng.below(6)],
            [0, 1, u32::MAX][rng.below(3)],
            [0, -1, 1, i32::MIN, i32::MAX][rng.below(5)],
            [0, 3, 4, 5, 6, u32::MAX][rng.below(6)],
        );
        let mut scissor = [0u8; 20];
        scissor[0] = rng.byte();
        let left = [0i32, -1000, 8, i32::MAX][rng.below(4)];
        let top = [0i32, -1000, 8, i32::MIN][rng.below(4)];
        let right = [0i32, 8, -1, i32::MAX][rng.below(4)];
        let bottom = [0i32, 8, -1, i32::MIN][rng.below(4)];
        scissor[4..8].copy_from_slice(&left.to_le_bytes());
        scissor[8..12].copy_from_slice(&top.to_le_bytes());
        scissor[12..16].copy_from_slice(&right.to_le_bytes());
        scissor[16..20].copy_from_slice(&bottom.to_le_bytes());
        let mut blend = [0u8; 16];
        let specials = [
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            0.0,
            -0.0,
            1e30,
            -1e30,
            0.5,
        ];
        for i in 0..4 {
            let v = specials[rng.below(specials.len())];
            blend[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        let which = rng.below(4);
        let stream = match which {
            0 => raw_stream(&[(REC_BIND_IB, &ib)]),
            1 => raw_stream(&[
                (REC_BIND_IB, &ib_record(42, 0, 12)),
                (REC_DRAW_INDEXED_TOPO, &topo),
            ]),
            2 => raw_stream(&[(REC_SCISSOR_RECT, &scissor)]),
            _ => raw_stream(&[(REC_BLEND_CONST, &blend)]),
        };
        replay_all(&stream);
        execute_guarded(&stream, &blob);
    }

    // Random mixed streams incl. draws through guarded execution.
    for _ in 0..128 {
        let mut stream = CmdStream::<4096>::new();
        for _ in 0..rng.below(10) {
            let kind = [
                REC_BIND_IB,
                REC_DRAW_INDEXED_TOPO,
                REC_SCISSOR_RECT,
                REC_BLEND_CONST,
                REC_CLEAR_RTV,
                REC_VIEWPORTS,
                REC_FF_VERTICES,
            ][rng.below(7)];
            let payload_len = match kind {
                REC_BIND_IB => 12,
                REC_DRAW_INDEXED_TOPO => 16,
                REC_SCISSOR_RECT => 20,
                REC_BLEND_CONST => 16,
                REC_CLEAR_RTV => 24,
                REC_FF_VERTICES => 54,
                _ => 26,
            };
            let mut payload = rng.buffer(payload_len);
            match kind {
                REC_BIND_IB => {
                    let format = [42u16, 57][rng.below(2)];
                    payload[0..2].copy_from_slice(&format.to_le_bytes());
                    let off = (rng.below(64) as u32) * 4;
                    payload[4..8].copy_from_slice(&off.to_le_bytes());
                    let len = (rng.below(64) as u32) * 4;
                    payload[8..12].copy_from_slice(&len.to_le_bytes());
                }
                REC_DRAW_INDEXED_TOPO => {
                    let count = rng.below(70) as u32;
                    let start = rng.below(8) as u32;
                    let base = rng.below(5) as i32 - 2;
                    let topo = [4u32, 5][rng.below(2)];
                    payload = topo_record(count, start, base, topo).to_vec();
                }
                REC_SCISSOR_RECT => {
                    payload[0] = rng.byte();
                    let left = rng.below(16) as i32;
                    let top = rng.below(16) as i32;
                    payload[4..8].copy_from_slice(&left.to_le_bytes());
                    payload[8..12].copy_from_slice(&top.to_le_bytes());
                    let right = left + rng.below(16) as i32;
                    let bottom = top + rng.below(16) as i32;
                    payload[12..16].copy_from_slice(&right.to_le_bytes());
                    payload[16..20].copy_from_slice(&bottom.to_le_bytes());
                }
                REC_FF_VERTICES => payload[4..6].copy_from_slice(&6u16.to_le_bytes()),
                REC_VIEWPORTS => {
                    payload[0..2].copy_from_slice(&1u16.to_le_bytes());
                    payload[10..14].copy_from_slice(&8f32.to_le_bytes());
                    payload[14..18].copy_from_slice(&8f32.to_le_bytes());
                }
                _ => {}
            }
            let _ = stream.push(kind, &payload);
        }
        let bytes = stream.bytes().to_vec();
        replay_all(&bytes);
        execute_guarded(&bytes, &blob);
    }
}

#[test]
fn fuzz_shader_vm_varyings_and_sample_slots_p1_34() {
    use nvdriver_umd64::dxbc::{
        Inst, Operand, KIND_IMM32, KIND_INPUT, KIND_OUTPUT, KIND_RESOURCE, KIND_SAMPLER, OP_LD,
        OP_MOV, OP_SAMPLE, OP_SAMPLE_B, OP_SAMPLE_L,
    };
    use nvdriver_umd64::shader_vm::{run, Files, SampleBind, Stop, VmError};

    let mut rng = XorShift::new(0xE0_0041);
    let specials = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        0.0,
        -0.0,
        -1.0,
        1e-42f32,
        1e30f32,
        0.5,
        1.0,
        2.0,
    ];
    let reg = |kind: u8, rng: &mut XorShift| Operand {
        kind,
        mask: 0xF,
        swizzle: 0xE4,
        modifier: 0,
        index0: [0, 1, 2, 3, 7, 8, u32::MAX][rng.below(7)],
        index1: [0, 1, 3, u32::MAX][rng.below(4)],
        imm: [0; 4],
        flags: 0,
    };
    let imm_op = |rng: &mut XorShift| Operand {
        kind: KIND_IMM32,
        mask: 0xF,
        swizzle: 0xE4,
        modifier: 0,
        index0: 0,
        index1: 0,
        imm: [
            specials[rng.below(specials.len())].to_bits(),
            specials[rng.below(specials.len())].to_bits(),
            specials[rng.below(specials.len())].to_bits(),
            specials[rng.below(specials.len())].to_bits(),
        ],
        flags: 0,
    };

    for _ in 0..512 {
        let op = [OP_MOV, OP_SAMPLE, OP_SAMPLE_L, OP_SAMPLE_B, OP_LD][rng.below(5)];
        let mut inst = Inst {
            op,
            saturate: rng.boolean(),
            test_nz: false,
            aux: 0,
            dst: reg(KIND_OUTPUT, &mut rng),
            dst_lo: Operand::default(),
            src: [Operand::default(); 4],
            src_n: 0,
        };
        match op {
            OP_MOV => {
                inst.src[0] = if rng.below(2) == 0 {
                    reg(KIND_INPUT, &mut rng)
                } else {
                    imm_op(&mut rng)
                };
                inst.src_n = 1;
            }
            OP_LD => {
                inst.src[0] = imm_op(&mut rng);
                inst.src[1] = reg(KIND_RESOURCE, &mut rng);
                inst.src_n = 2;
            }
            _ => {
                inst.src[0] = imm_op(&mut rng);
                inst.src[1] = reg(KIND_RESOURCE, &mut rng);
                inst.src[2] = reg(KIND_SAMPLER, &mut rng);
                inst.src[3] = imm_op(&mut rng);
                inst.src_n = if op == OP_SAMPLE_B { 4 } else { 3 };
            }
        }
        let program = [inst];
        let mut r = [[0f32; 4]; 4];
        let mut v = [[0f32; 4]; 8];
        for (i, lane) in v.iter_mut().enumerate() {
            *lane = [i as f32, i as f32 + 0.25, 0.5, 1.0];
        }
        let mut o = [[0f32; 4]; 8];
        let mut x = [[0f32; 4]; 4];
        let mut texture_backing = vec![0x80u8; 8 * 8 * 4];
        let texture = bind(8, 8, 32, Format::B8G8R8A8, &mut texture_backing).ok();
        let mut textures: [Option<&nvdriver_umd64::surface::Surface<'_>>; 4] = [None; 4];
        let mut tex_bound = [false; 4];
        let mut samp_bound = [false; 4];
        for slot in 0..4 {
            if rng.below(2) == 0 {
                textures[slot] = texture.as_ref();
                tex_bound[slot] = rng.boolean();
            }
            samp_bound[slot] = rng.boolean();
        }
        let bind = SampleBind {
            textures,
            filters: [rng.byte(), rng.byte(), rng.byte(), rng.byte()],
            addresses: [rng.byte(), rng.byte(), rng.byte(), rng.byte()],
            tex_bound,
            samp_bound,
            mip_bias: [0.0; 4],
            aniso: [1; 4],
            border: [[0; 4]; 4],
            srgb: [false; 4],
            mips: [1; 4],
            grad: [0.0; 4],
        };
        let mut files = Files {
            r: &mut r,
            v: &mut v,
            o: &mut o,
            cb: [&[]; 4],
            icb: &[],
            x: &mut x,
        };
        let budget = [0u32, 1, 2, 100, u32::MAX][rng.below(5)];
        match run(&program, &mut files, &bind, budget) {
            Ok(Stop::Return) | Ok(Stop::Discard) => {}
            Err(VmError::Budget) => assert!(budget <= 1),
            Err(VmError::Unsupported) | Err(VmError::Bounds) => {}
        }
    }

    // Spot check: mov v3 -> o3 copies all lanes.
    let mut inst = Inst {
        op: OP_MOV,
        dst: Operand {
            kind: KIND_OUTPUT,
            mask: 0xF,
            index0: 3,
            ..Operand::default()
        },
        src_n: 1,
        ..Inst::default()
    };
    inst.src[0] = Operand {
        kind: KIND_INPUT,
        mask: 0xF,
        index0: 3,
        ..Operand::default()
    };
    let mut r = [[0f32; 4]; 2];
    let mut v = [[0f32; 4]; 8];
    v[3] = [3.0, 3.25, 3.5, 3.75];
    let mut o = [[0f32; 4]; 8];
    let mut x = [[0f32; 4]; 2];
    let mut files = Files {
        r: &mut r,
        v: &mut v,
        o: &mut o,
        cb: [&[]; 4],
        icb: &[],
        x: &mut x,
    };
    let bind = SampleBind::legacy(None, 0, 0);
    let result = run(&[inst], &mut files, &bind, 4);
    assert_eq!(result, Ok(Stop::Return));
    assert_eq!(o[3], [3.0, 3.25, 3.5, 3.75]);
}
