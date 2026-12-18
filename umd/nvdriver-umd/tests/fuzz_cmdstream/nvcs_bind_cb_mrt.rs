// ---------------------------------------------------------------------------
// P-Muse-10: NVCS 26..28 (bind-cb / stencil) + shader_vm cb/MRT/transcendentals.
// ---------------------------------------------------------------------------

#[test]
fn fuzz_cmdstream_p1_32_records() {
    use nvdriver_umd64::cmdstream::{
        REC_BIND_CB, REC_BIND_SHADER, REC_CLEAR_DSV, REC_CLEAR_RTV, REC_CLEAR_STENCIL,
        REC_DEPTH_STATE, REC_DRAW, REC_FF_VERTICES, REC_STENCIL_STATE, REC_VIEWPORTS,
    };

    let mut rng = XorShift::new(0xE0_0020);

    // Hand-rolled stream builder (push() validates payloads, so invalid
    // lengths/slots need raw record bytes after a v2 header).
    fn raw_stream(records: &[(u16, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"NVCS");
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&12u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // total patched below
        for &(kind, payload) in records {
            out.extend_from_slice(&kind.to_le_bytes());
            out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
            out.extend_from_slice(payload);
        }
        let total = out.len() as u32;
        out[8..12].copy_from_slice(&total.to_le_bytes());
        out
    }

    // Valid bind/stencil/clear records + depth state (format 2 = D24S8).
    fn valid_p1_32_stream() -> Vec<u8> {
        let mut cb = [0u8; 16];
        cb[0] = 0;
        cb[4..8].copy_from_slice(&16u32.to_le_bytes());
        let mut clear = [0u8; 20];
        clear[8..12].copy_from_slice(&2u32.to_le_bytes());
        clear[12..16].copy_from_slice(&2u32.to_le_bytes());
        clear[16] = 0x3C;
        raw_stream(&[
            (REC_BIND_CB, &cb),
            (REC_STENCIL_STATE, &[1, 0x0F, 0x0F, 8, 1, 1, 3, 0x3C]),
            (REC_DEPTH_STATE, &[1, 1, 8, 2]),
            (REC_CLEAR_STENCIL, &clear),
            (REC_CLEAR_DSV, &clear),
        ])
    }

    let valid = valid_p1_32_stream();
    let mut tracker = PipelineTracker::new();
    replay(&valid, &mut tracker).expect("valid P1-32 stream replays");

    // Execute the valid stream against guarded color + D24S8 buffers.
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
            "color guard bytes corrupted"
        );
        assert!(
            depth[8 * 8 * 4..].iter().all(|&b| b == 0xA5),
            "depth/stencil guard bytes corrupted"
        );
    };
    execute_with_guards(&valid);

    // Every truncation + single-bit flips through replay and execute.
    for len in 0..=valid.len() {
        replay_all(&valid[..len]);
    }
    execute_with_guards(&valid[..valid.len() / 2]);
    for byte_idx in 0..valid.len() {
        for bit in [0u32, 7] {
            let mut corrupted = valid.clone();
            corrupted[byte_idx] ^= 1u8 << bit;
            replay_all(&corrupted);
        }
    }

    // Invalid-slot / unaligned-len / truncated-payload records via raw streams.
    for _ in 0..256 {
        let slot = [0u8, 1, 2, 3, 4, 255][rng.below(6)];
        let cb_len = [0u32, 8, 16, 17, 32, u32::MAX - 8][rng.below(6)];
        let mut cb = [0u8; 16];
        cb[0] = slot;
        cb[4..8].copy_from_slice(&(rng.u32v()).to_le_bytes());
        cb[8..12].copy_from_slice(&cb_len.to_le_bytes());
        let mut stencil = [0u8; 8];
        for byte in stencil.iter_mut() {
            *byte = rng.byte();
        }
        let clear_len = rng.below(24);
        let clear = rng.buffer(clear_len);
        let which = rng.below(3);
        let records: &[(u16, &[u8])] = match which {
            0 => &[(REC_BIND_CB, &cb)],
            1 => &[(REC_STENCIL_STATE, &stencil)],
            _ => &[(REC_CLEAR_STENCIL, &clear)],
        };
        let stream = raw_stream(records);
        replay_all(&stream);
    }

    // Random streams mixing P1-32 records with draws: execute must never
    // panic or write past the guarded buffers.
    for _ in 0..128 {
        let mut stream = CmdStream::<4096>::new();
        for _ in 0..rng.below(10) {
            let kind = [
                REC_BIND_CB,
                REC_STENCIL_STATE,
                REC_CLEAR_STENCIL,
                REC_DEPTH_STATE,
                REC_CLEAR_DSV,
                REC_CLEAR_RTV,
                REC_VIEWPORTS,
                REC_FF_VERTICES,
                REC_DRAW,
                REC_BIND_SHADER,
            ][rng.below(10)];
            let payload_len = match kind {
                REC_BIND_CB | REC_BIND_SHADER => 16,
                REC_STENCIL_STATE => 8,
                REC_CLEAR_STENCIL | REC_CLEAR_DSV => 20,
                REC_CLEAR_RTV => 24,
                REC_DEPTH_STATE => 4,
                REC_FF_VERTICES => 54,
                REC_DRAW => 8,
                REC_VIEWPORTS => 26,
                _ => 24,
            };
            let mut payload = rng.buffer(payload_len);
            match kind {
                REC_BIND_CB => {
                    payload[0] = rng.below(4) as u8;
                    let len = 16u32 * rng.below(4) as u32;
                    payload[8..12].copy_from_slice(&len.to_le_bytes());
                }
                REC_STENCIL_STATE => {
                    payload[0] = rng.byte();
                    for byte in payload[3..7].iter_mut() {
                        *byte = 1 + rng.below(8) as u8;
                    }
                }
                REC_CLEAR_STENCIL | REC_CLEAR_DSV => {
                    let w = rng.below(300) as u32;
                    let h = rng.below(300) as u32;
                    payload[8..12].copy_from_slice(&w.to_le_bytes());
                    payload[12..16].copy_from_slice(&h.to_le_bytes());
                }
                REC_FF_VERTICES => {
                    payload[4..6].copy_from_slice(&6u16.to_le_bytes());
                }
                REC_DRAW => {
                    let count = rng.below(4) as u32;
                    let start = rng.below(4) as u32;
                    payload[0..4].copy_from_slice(&count.to_le_bytes());
                    payload[4..8].copy_from_slice(&start.to_le_bytes());
                }
                REC_BIND_SHADER => {
                    payload[0] = rng.below(2) as u8;
                    let off = rng.below(64) as u32;
                    payload[4..8].copy_from_slice(&off.to_le_bytes());
                    payload[8..12].copy_from_slice(&256u32.to_le_bytes());
                }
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
        execute_with_guards(&bytes);
    }
}

#[test]
fn fuzz_shader_vm_cb_mrt_and_transcendentals() {
    use nvdriver_umd64::dxbc::{
        Inst, Operand, KIND_CB, KIND_IMM32, KIND_OUTPUT, KIND_TEMP, OP_EXP, OP_LOG, OP_MOV,
        OP_SAMPLE_B, OP_SINCOS,
    };
    use nvdriver_umd64::shader_vm::{run, Files, SampleBind, Stop, VmError};

    let mut rng = XorShift::new(0xE0_0021);
    let specials = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        0.0,
        -0.0,
        -1.0,
        1e-42f32,
        1e30f32,
        -1e30f32,
        0.5,
        1.0,
        2.0,
        88.0,
        1e4,
    ];
    let imm_operand = |rng: &mut XorShift| Operand {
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
    let reg_operand = |kind: u8, rng: &mut XorShift| Operand {
        kind,
        mask: 0xF,
        swizzle: 0xE4,
        modifier: 0,
        index0: [0, 1, 2, 3, 4, 1000, u32::MAX][rng.below(7)],
        index1: [0, 1, 3, u32::MAX][rng.below(4)],
        imm: [0; 4],
        flags: 0,
    };

    for _ in 0..512 {
        let op = [OP_EXP, OP_LOG, OP_SINCOS, OP_SAMPLE_B, OP_MOV][rng.below(5)];
        let dst_kind = [KIND_OUTPUT, KIND_TEMP][rng.below(2)];
        let inst = Inst {
            op,
            saturate: rng.boolean(),
            test_nz: false,
            aux: 0,
            dst: reg_operand(dst_kind, &mut rng),
            dst_lo: reg_operand(dst_kind, &mut rng),
            src: {
                let mut src = [Operand::default(); 4];
                src[0] = if rng.below(2) == 0 {
                    imm_operand(&mut rng)
                } else {
                    reg_operand(KIND_CB, &mut rng)
                };
                src[1] = reg_operand(KIND_CB, &mut rng);
                src[2] = imm_operand(&mut rng);
                src[3] = imm_operand(&mut rng);
                src
            },
            src_n: match op {
                x if x == OP_SAMPLE_B => 4,
                x if x == OP_SINCOS => 1,
                _ => 1,
            },
        };
        let program = [inst];
        let mut r = [[0f32; 4]; 4];
        let mut v = [[0.5f32; 4]; 4];
        let mut o = [[0f32; 4]; 4];
        let mut x = [[0f32; 4]; 4];
        // cb0..cb3 byte slots with random lengths (incl. empty/truncated).
        let mut cb_storage: Vec<Vec<u8>> = Vec::new();
        for _ in 0..4 {
            let len = rng.below(80);
            cb_storage.push(rng.buffer(len));
        }
        let cb_refs: [&[u8]; 4] = [
            &cb_storage[0],
            &cb_storage[1],
            &cb_storage[2],
            &cb_storage[3],
        ];
        let icb_storage = [[1.5f32; 4]; 2];
        let mut files = Files {
            r: &mut r,
            v: &mut v,
            o: &mut o,
            cb: cb_refs,
            icb: &icb_storage,
            x: &mut x,
        };
        let mut backing = vec![0x80u8; 8 * 8 * 4];
        let texture = bind(8, 8, 32, Format::B8G8R8A8, &mut backing).ok();
        let bind = SampleBind::legacy(texture.as_ref(), rng.byte(), rng.byte());
        let budget = [0u32, 1, 2, 100, u32::MAX][rng.below(5)];
        match run(&program, &mut files, &bind, budget) {
            Ok(Stop::Return) | Ok(Stop::Discard) => {}
            Err(VmError::Budget) => assert!(budget <= 1),
            Err(VmError::Unsupported) | Err(VmError::Bounds) => {}
        }
    }

    // Spot values: exp(0)=1, log2(1)=0 via imm operands into o0.
    let run_one = |op: u16, imm: f32| -> [f32; 4] {
        let mut inst = Inst {
            op,
            dst: Operand {
                kind: KIND_OUTPUT,
                mask: 0xF,
                index0: 0,
                ..Operand::default()
            },
            dst_lo: Operand {
                kind: KIND_OUTPUT,
                mask: 0xF,
                index0: 1,
                ..Operand::default()
            },
            ..Inst::default()
        };
        inst.src[0] = Operand {
            kind: KIND_IMM32,
            imm: [imm.to_bits(); 4],
            ..Operand::default()
        };
        inst.src_n = 1;
        let mut r = [[0f32; 4]; 2];
        let mut v = [[0f32; 4]; 2];
        let mut o = [[0f32; 4]; 4];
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
        let _ = run(&[inst], &mut files, &bind, 4);
        o[0]
    };
    assert_eq!(run_one(OP_EXP, 0.0), [1.0; 4]);
    assert_eq!(run_one(OP_LOG, 1.0), [0.0; 4]);
    assert_eq!(run_one(OP_SINCOS, 0.0), [0.0; 4]);
}
