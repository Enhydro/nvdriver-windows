// ---------------------------------------------------------------------------
// P-Muse-11: P1-33 NVCS 29/30 slot records + shader_vm varyings/slots.
// ---------------------------------------------------------------------------

#[test]
fn fuzz_cmdstream_p1_33_slot_records() {
    use nvdriver_umd64::cmdstream::{
        REC_CLEAR_DSV, REC_DEPTH_STATE, REC_DRAW, REC_FF_VERTICES, REC_SAMPLER_SLOT,
        REC_SHADER_RESOURCE_SLOT,
    };

    let mut rng = XorShift::new(0xE0_0030);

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

    let valid = raw_stream(&[
        (REC_SHADER_RESOURCE_SLOT, &[0, 0, 0, 0]),
        (REC_SHADER_RESOURCE_SLOT, &[3, 0, 0, 0]),
        (REC_SAMPLER_SLOT, &[0, 0, 1, 0]),
        (REC_SAMPLER_SLOT, &[3, 1, 2, 0]),
        (REC_DEPTH_STATE, &[1, 1, 8, 2]),
    ]);
    let mut tracker = PipelineTracker::new();
    replay(&valid, &mut tracker).expect("valid P1-33 stream replays");

    let execute_with_guards = |bytes: &[u8]| {
        let mut color = vec![0xAAu8; 32 * 8 + 64];
        let mut depth = vec![0xA5u8; 8 * 8 * 4 + 64];
        let mut scratch = [0f32; 12];
        {
            let mut surface = bind(8, 8, 32, Format::B8G8R8A8, &mut color).expect("bind color");
            let _ = execute(bytes, &mut surface, Some(&mut depth), &mut scratch);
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
    execute_with_guards(&valid);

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

    // Out-of-range slots / filters / addresses and truncated payloads.
    for _ in 0..256 {
        let slot = [0u8, 1, 2, 3, 4, 255][rng.below(6)];
        let srv_len = rng.below(8);
        let srv = rng.buffer(srv_len);
        let mut sampler = [0u8; 4];
        sampler[0] = slot;
        sampler[1] = [0, 1, 2, 255][rng.below(4)];
        sampler[2] = [0, 1, 2, 3, 255][rng.below(5)];
        sampler[3] = rng.byte();
        let which = rng.below(2);
        let stream = if which == 0 {
            raw_stream(&[(REC_SHADER_RESOURCE_SLOT, &srv)])
        } else {
            raw_stream(&[(REC_SAMPLER_SLOT, &sampler)])
        };
        replay_all(&stream);
    }

    // Random mixed streams with slot records + draws, executed guarded.
    for _ in 0..128 {
        let mut stream = CmdStream::<4096>::new();
        for _ in 0..rng.below(10) {
            let kind = [
                REC_SHADER_RESOURCE_SLOT,
                REC_SAMPLER_SLOT,
                REC_DEPTH_STATE,
                REC_CLEAR_DSV,
                REC_FF_VERTICES,
                REC_DRAW,
            ][rng.below(6)];
            let payload_len = match kind {
                REC_SHADER_RESOURCE_SLOT | REC_SAMPLER_SLOT => 4,
                REC_DEPTH_STATE => 4,
                REC_CLEAR_DSV => 20,
                REC_FF_VERTICES => 54,
                _ => 8,
            };
            let mut payload = rng.buffer(payload_len);
            match kind {
                REC_SHADER_RESOURCE_SLOT => payload[0] = rng.below(4) as u8,
                REC_SAMPLER_SLOT => {
                    payload[0] = rng.below(4) as u8;
                    payload[1] = rng.below(2) as u8;
                    payload[2] = rng.below(3) as u8;
                }
                REC_FF_VERTICES => payload[4..6].copy_from_slice(&6u16.to_le_bytes()),
                REC_DRAW => {
                    let count = rng.below(4) as u32;
                    let start = rng.below(4) as u32;
                    payload[0..4].copy_from_slice(&count.to_le_bytes());
                    payload[4..8].copy_from_slice(&start.to_le_bytes());
                }
                _ => {}
            }
            let _ = stream.push(kind, &payload);
        }
        let bytes = stream.bytes().to_vec();
        replay_all(&bytes);
        execute_with_guards(&bytes);
    }
}

#[test]
fn fuzz_shader_vm_varyings_and_sample_slots() {
    use nvdriver_umd64::dxbc::{
        Inst, Operand, KIND_IMM32, KIND_INPUT, KIND_OUTPUT, KIND_RESOURCE, KIND_SAMPLER, OP_LD,
        OP_MOV, OP_SAMPLE, OP_SAMPLE_B, OP_SAMPLE_L,
    };
    use nvdriver_umd64::shader_vm::{run, Files, SampleBind, Stop, VmError};

    let mut rng = XorShift::new(0xE0_0031);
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
        88.0,
    ];
    let reg = |kind: u8, rng: &mut XorShift| Operand {
        kind,
        mask: 0xF,
        swizzle: 0xE4,
        modifier: 0,
        index0: [0, 1, 2, 3, 7, 8, 1000, u32::MAX][rng.below(8)],
        index1: [0, 1, u32::MAX][rng.below(3)],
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
        let mut v = [[0.25f32 + 0.0; 4]; 8];
        for (i, lane) in v.iter_mut().enumerate() {
            *lane = [i as f32; 4];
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
