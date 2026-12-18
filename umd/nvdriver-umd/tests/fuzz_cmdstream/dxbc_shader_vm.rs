// ---------------------------------------------------------------------------
// P-Muse-9: dxbc container/shader decode + shader_vm bounded execution.
// ---------------------------------------------------------------------------

/// Hand-built minimal valid DXBC container: one SHEX chunk holding a
/// single RET instruction (`dxbc::asm::Prog` is cfg(test)-only inside
/// the crate, so integration tests build bytes directly).
fn valid_dxbc_container(version_token: u32) -> Vec<u8> {
    use nvdriver_umd64::dxbc::OP_RET;
    let shader: [u32; 3] = [version_token, 3, (1u32 << 24) | u32::from(OP_RET)];
    let shader_bytes: Vec<u8> = shader.iter().flat_map(|w| w.to_le_bytes()).collect();
    let total = 32 + 4 + 8 + shader_bytes.len();
    let mut buf = vec![0u8; total];
    buf[0..4].copy_from_slice(b"DXBC");
    buf[24..28].copy_from_slice(&(total as u32).to_le_bytes());
    buf[28..32].copy_from_slice(&1u32.to_le_bytes());
    buf[32..36].copy_from_slice(&36u32.to_le_bytes());
    buf[36..40].copy_from_slice(b"SHEX");
    buf[40..44].copy_from_slice(&(shader_bytes.len() as u32).to_le_bytes());
    buf[44..].copy_from_slice(&shader_bytes);
    buf
}

#[test]
fn fuzz_dxbc_random_truncated_and_corrupt() {
    use nvdriver_umd64::dxbc::{decode_container, decode_shader, parse_container, Inst, Stage};

    let mut rng = XorShift::new(0xE0_0010);
    let mut code = [Inst::default(); 64];
    let mut icb = [[0u32; 4]; 16];

    // Random buffers at every short length, sampled to 2048.
    for len in 0..=300usize {
        let buf = rng.buffer(len);
        let _ = parse_container(&buf);
        let _ = decode_container(&buf, &mut code, &mut icb);
        let _ = decode_shader(&buf, &mut code, &mut icb);
    }
    for _ in 0..256 {
        let len = rng.below(2049);
        let mut buf = rng.buffer(len);
        if len >= 32 && rng.below(2) == 0 {
            buf[0..4].copy_from_slice(b"DXBC");
            let total = rng.u32v();
            buf[24..28].copy_from_slice(&total.to_le_bytes());
            let count = rng.u32v();
            buf[28..32].copy_from_slice(&count.to_le_bytes());
        }
        let _ = parse_container(&buf);
        let _ = decode_container(&buf, &mut code, &mut icb);
        let _ = decode_shader(&buf, &mut code, &mut icb);
        // Tiny output buffers exercise the Full paths in decode_words.
        let mut tiny_code = [Inst::default(); 2];
        let mut tiny_icb = [[0u32; 4]; 1];
        let _ = decode_container(&buf, &mut tiny_code, &mut tiny_icb);
    }

    // Valid hand-built containers (VS 4.0 and PS 5.0, RET-only shaders):
    // full-length decode, every truncation, every single-bit flip.
    for version_token in [0x0001_0040u32, 0x0000_0050] {
        let valid_blob = valid_dxbc_container(version_token);
        let valid = &valid_blob[..];
        let n = valid.len();
        let info = decode_container(valid, &mut code, &mut icb).expect("valid container decodes");
        assert!(matches!(info.stage, Stage::Vs | Stage::Ps));
        assert!(info.instructions >= 1);
        for len in 0..=n {
            let _ = parse_container(&valid[..len]);
            let _ = decode_container(&valid[..len], &mut code, &mut icb);
            let _ = decode_shader(&valid[..len], &mut code, &mut icb);
        }
        for byte_idx in 0..n {
            for bit in [0u32, 7] {
                let mut corrupted = valid.to_vec();
                corrupted[byte_idx] ^= 1u8 << bit;
                let _ = parse_container(&corrupted);
                let _ = decode_container(&corrupted, &mut code, &mut icb);
            }
        }
    }
}

#[test]
fn fuzz_shader_vm_random_programs_bounded_budget() {
    use nvdriver_umd64::dxbc::{
        decode_container, Inst, Operand, KIND_CB, KIND_IMM32, KIND_INPUT, KIND_NULL, KIND_OUTPUT,
        KIND_TEMP, OP_ADD, OP_MAD, OP_MOV, OP_RET,
    };
    use nvdriver_umd64::shader_vm::{run, Files, SampleBind, Stop, VmError};

    let mut rng = XorShift::new(0xE0_0011);
    let kinds = [
        KIND_TEMP,
        KIND_INPUT,
        KIND_OUTPUT,
        KIND_IMM32,
        KIND_CB,
        KIND_NULL,
        5,
        99,
    ];
    let ops = [
        OP_MOV,
        OP_ADD,
        OP_MAD,
        OP_RET,
        0,
        1,
        2,
        40,
        95,
        104,
        u16::MAX,
    ];

    let random_operand = |rng: &mut XorShift| Operand {
        kind: kinds[rng.below(kinds.len())],
        mask: rng.byte(),
        swizzle: rng.byte(),
        modifier: rng.byte(),
        index0: [0, 1, 3, 1000, u32::MAX][rng.below(5)],
        index1: [0, 1, u32::MAX][rng.below(3)],
        imm: [rng.u32v(), rng.u32v(), rng.u32v(), rng.u32v()],
        flags: if rng.below(8) == 0 { 2 } else { 0 },
    };

    for _ in 0..256 {
        let program_len = rng.below(17);
        let mut program: Vec<Inst> = (0..program_len)
            .map(|_| Inst {
                op: ops[rng.below(ops.len())],
                saturate: rng.boolean(),
                test_nz: rng.boolean(),
                aux: rng.u32v(),
                dst: random_operand(&mut rng),
                dst_lo: Operand::default(),
                src: [
                    random_operand(&mut rng),
                    random_operand(&mut rng),
                    random_operand(&mut rng),
                    random_operand(&mut rng),
                ],
                src_n: rng.below(7) as u8,
            })
            .collect();
        if rng.boolean()
            && let Some(last) = program.last_mut()
        {
            last.op = OP_RET;
        }
        let mut r = [[0f32; 4]; 8];
        let mut v = [[0.5f32; 4]; 4];
        let mut o = [[0f32; 4]; 4];
        let mut x = [[0f32; 4]; 4];
        let mut cb0_bytes = [0u8; 64];
        let (chunks, _) = cb0_bytes.as_chunks_mut::<4>();
        for (idx, chunk) in chunks.iter_mut().enumerate() {
            *chunk = (1.0f32 + idx as f32).to_le_bytes();
        }
        let icb_storage = [[2.0f32; 4]; 2];
        let cb0_len = rng.below(5) * 16;
        let icb = &icb_storage[..rng.below(3)];
        let mut files = Files {
            r: &mut r,
            v: &mut v,
            o: &mut o,
            cb: [&cb0_bytes[..cb0_len], &[], &[], &[]],
            icb,
            x: &mut x,
        };
        let bind = SampleBind::legacy(None, rng.byte(), rng.byte());
        let budget = [0u32, 1, 4, 1000, u32::MAX][rng.below(5)];
        match run(&program, &mut files, &bind, budget) {
            Ok(Stop::Return) | Ok(Stop::Discard) => {}
            Err(VmError::Budget) => assert!(budget <= program.len() as u32),
            Err(VmError::Unsupported) | Err(VmError::Bounds) => {}
        }
    }

    // Programs decoded from a valid container execute within budget.
    let blob = valid_dxbc_container(0x0001_0040);
    let n = blob.len();
    let mut code = [Inst::default(); 32];
    let mut icb = [[0u32; 4]; 4];
    let info = decode_container(&blob[..n], &mut code, &mut icb).expect("valid decode");
    let program = &code[..info.instructions];
    for budget in [0u32, 1, 2, 3, 1000, u32::MAX] {
        let mut r = [[0f32; 4]; 4];
        let mut v = [[0.25f32; 4]; 4];
        let mut o = [[0f32; 4]; 4];
        let mut x = [[0f32; 4]; 4];
        let mut files = Files {
            r: &mut r,
            v: &mut v,
            o: &mut o,
            cb: [&[]; 4],
            icb: &[],
            x: &mut x,
        };
        let bind = SampleBind::legacy(None, 0, 0);
        let result = run(program, &mut files, &bind, budget);
        if budget == 0 {
            assert_eq!(result, Err(VmError::Budget));
        } else if budget >= program.len() as u32 {
            assert!(
                matches!(result, Ok(Stop::Return)),
                "budget {budget}: {result:?}"
            );
        }
    }
}
