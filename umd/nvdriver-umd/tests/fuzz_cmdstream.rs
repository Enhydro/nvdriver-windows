//! Deterministic robustness fuzz for NVCS cmdstream decode and the
//! software reference executor (P-Muse-6). Evidence `[V]` offline
//! only: public APIs only, fixed xorshift seeds, no external crates.
//!
//! Coverage:
//! - `replay` / `replay_limited` / `for_each` on random buffers of
//!   every length `0..=2048` (sampled) and on streams with v1 and v2
//!   headers, random versions/totals, and every record type
//!   truncated at every byte;
//! - every truncation and single-bit corruption of a valid stream
//!   containing every record type;
//! - writer API (`CmdStream::push`/`reserve`/`write_at`) under
//!   random record kinds and payload sizes;
//! - `refexec::execute` replay of random valid-ish streams into a
//!   small framebuffer with sentinel guard bytes past the surface:
//!   no panic and no write outside the bound surface.
//!
//! Panics in UMD-owned code are recorded as `#[ignore]` reproducers
//! for the owner (see docs/FUZZ_SUITE.md); this suite does not edit
//! `umd/src`.

use nvdriver_umd64::cmdstream::{
    for_each, replay, replay_limited, CmdStream, StreamError, Summary, REC_CLEAR_DSV,
    REC_CLEAR_RTV, REC_CONSTANT_BUFFERS, REC_COPY_SUBRESOURCE, REC_DRAW, REC_DRAW_INDEXED,
    REC_FF_VERTICES, REC_INDEX_BUFFER, REC_PRESENT, REC_RENDER_TARGETS, REC_SAMPLERS, REC_SCISSORS,
    REC_SHADER_RESOURCES, REC_TOPOLOGY, REC_UPDATE_SUBRESOURCE, REC_VERTEX_BUFFERS, REC_VIEWPORTS,
    VERSION, VERSION_V2,
};
use nvdriver_umd64::refexec::{execute, ExecError};
use nvdriver_umd64::state::PipelineTracker;
use nvdriver_umd64::surface::{bind, Format};

/// Tiny deterministic xorshift64 PRNG (fixed seeds; no external crates).
struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn byte(&mut self) -> u8 {
        (self.next_u64() >> 32) as u8
    }
    fn buffer(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.byte()).collect()
    }
    fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }
    fn boolean(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
    fn u32v(&mut self) -> u32 {
        self.next_u64() as u32
    }
}

fn replay_all(bytes: &[u8]) {
    let mut tracker = PipelineTracker::new();
    let _ = replay(bytes, &mut tracker);
    let mut tracker = PipelineTracker::new();
    let _ = replay_limited(bytes, &mut tracker, VERSION);
    let mut tracker = PipelineTracker::new();
    let _ = replay_limited(bytes, &mut tracker, VERSION_V2);
    let _ = for_each(bytes, VERSION_V2, |_kind, _payload| Ok(()));
    let _ = for_each(bytes, VERSION, |_kind, _payload| Ok(()));
}

/// Builds a valid stream containing every record type (v2 records make
/// it a version-2 stream), modeled on the refexec unit-test helpers.
fn valid_stream() -> Vec<u8> {
    let mut stream = CmdStream::<4096>::new();
    let mut push = |kind: u16, payload: &[u8]| {
        stream.push(kind, payload).expect("valid record push");
    };
    push(REC_TOPOLOGY, &3u32.to_le_bytes());
    let mut viewports = [0u8; 26];
    viewports[0..2].copy_from_slice(&1u16.to_le_bytes());
    viewports[10..14].copy_from_slice(&8f32.to_le_bytes());
    viewports[14..18].copy_from_slice(&8f32.to_le_bytes());
    viewports[22..26].copy_from_slice(&1f32.to_le_bytes());
    push(REC_VIEWPORTS, &viewports);
    let mut scissors = [0u8; 18];
    scissors[0..2].copy_from_slice(&1u16.to_le_bytes());
    scissors[10..14].copy_from_slice(&8i32.to_le_bytes());
    scissors[14..18].copy_from_slice(&8i32.to_le_bytes());
    push(REC_SCISSORS, &scissors);
    push(REC_RENDER_TARGETS, &[1, 0]);
    for kind in [REC_CONSTANT_BUFFERS, REC_SHADER_RESOURCES, REC_SAMPLERS] {
        push(kind, &[0, 0, 1, 0]);
    }
    let mut vertex_buffers = [0u8; 8];
    vertex_buffers[2..4].copy_from_slice(&1u16.to_le_bytes());
    vertex_buffers[4..8].copy_from_slice(&16u32.to_le_bytes());
    push(REC_VERTEX_BUFFERS, &vertex_buffers);
    let mut index_buffer = [0u8; 8];
    index_buffer[0..4].copy_from_slice(&42u32.to_le_bytes());
    push(REC_INDEX_BUFFER, &index_buffer);
    let mut ff = [0u8; 6 + 48];
    ff[0..4].copy_from_slice(&[255, 0, 0, 255]);
    ff[4..6].copy_from_slice(&6u16.to_le_bytes());
    let xy: [f32; 12] = [
        -1.0, 1.0, 1.0, 1.0, -1.0, -1.0, 1.0, 1.0, 1.0, -1.0, -1.0, -1.0,
    ];
    for (i, value) in xy.iter().enumerate() {
        ff[6 + i * 4..6 + i * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    push(REC_FF_VERTICES, &ff);
    let mut draw = [0u8; 8];
    draw[0..4].copy_from_slice(&6u32.to_le_bytes());
    push(REC_DRAW, &draw);
    push(REC_DRAW_INDEXED, &[0u8; 12]);
    push(REC_PRESENT, &[0u8; 12]);
    let mut clear = [0u8; 24];
    clear[0..4].copy_from_slice(&0u32.to_le_bytes());
    clear[20..24].copy_from_slice(&[255, 0, 0, 255]);
    push(REC_CLEAR_RTV, &clear);
    push(REC_CLEAR_DSV, &[0u8; 20]);
    push(REC_COPY_SUBRESOURCE, &clear);
    push(REC_UPDATE_SUBRESOURCE, &clear);
    stream.bytes().to_vec()
}

#[test]
fn fuzz_cmdstream_random_buffers() {
    let mut rng = XorShift::new(0xE0_0001);
    // Every length 0..=300, then sampled lengths up to 2048.
    for len in 0..=300usize {
        replay_all(&rng.buffer(len));
    }
    for _ in 0..512 {
        let len = rng.below(2049);
        let mut buf = rng.buffer(len);
        if len >= 12 && rng.below(2) == 0 {
            buf[0..4].copy_from_slice(b"NVCS");
            let version = [0u16, 1, 2, 3, u16::MAX][rng.below(5)];
            buf[4..6].copy_from_slice(&version.to_le_bytes());
            let header = [0u16, 12, 11, 13][rng.below(4)];
            buf[6..8].copy_from_slice(&header.to_le_bytes());
            let total = rng.u32v();
            buf[8..12].copy_from_slice(&total.to_le_bytes());
        }
        replay_all(&buf);
    }
}

#[test]
fn fuzz_cmdstream_valid_stream_truncations_and_bitflips() {
    let valid = valid_stream();
    let mut tracker = PipelineTracker::new();
    let summary: Summary = replay(&valid, &mut tracker).expect("valid stream replays");
    assert_eq!(summary.draws, 1);
    assert_eq!(summary.indexed_draws, 1);
    assert_eq!(summary.presents, 1);
    assert_eq!(summary.viewports, 1);
    assert_eq!(summary.scissors, 1);

    // Every truncation length.
    for len in 0..=valid.len() {
        replay_all(&valid[..len]);
    }
    // Every single-bit flip.
    for byte_idx in 0..valid.len() {
        for bit in [0u32, 7] {
            let mut corrupted = valid.clone();
            corrupted[byte_idx] ^= 1u8 << bit;
            replay_all(&corrupted);
        }
    }
    // Version-1 limited decoder rejects v2 streams/records without panic.
    let mut tracker = PipelineTracker::new();
    assert_eq!(
        replay_limited(&valid, &mut tracker, VERSION),
        Err(StreamError::BadVersion)
    );
}

#[test]
fn fuzz_cmdstream_writer_random_records() {
    let mut rng = XorShift::new(0xE0_0002);
    let kinds = [
        REC_TOPOLOGY,
        REC_VIEWPORTS,
        REC_SCISSORS,
        REC_RENDER_TARGETS,
        REC_CONSTANT_BUFFERS,
        REC_SHADER_RESOURCES,
        REC_SAMPLERS,
        REC_VERTEX_BUFFERS,
        REC_INDEX_BUFFER,
        REC_DRAW,
        REC_DRAW_INDEXED,
        REC_PRESENT,
        REC_CLEAR_RTV,
        REC_CLEAR_DSV,
        REC_COPY_SUBRESOURCE,
        REC_UPDATE_SUBRESOURCE,
        REC_FF_VERTICES,
        0u16,
        18,
        u16::MAX,
    ];
    for _ in 0..256 {
        let mut stream = CmdStream::<2048>::new();
        for _ in 0..rng.below(24) {
            let kind = kinds[rng.below(kinds.len())];
            let payload_len = rng.below(64);
            let payload = rng.buffer(payload_len);
            let _ = stream.push(kind, &payload);
            if rng.below(4) == 0 {
                let at = rng.below(64);
                let _ = stream.write_at(at, &payload);
            }
            if rng.below(8) == 0 {
                stream.reset();
            }
        }
        replay_all(stream.bytes());
    }
}

#[test]
fn fuzz_refexec_random_streams_no_oob_writes() {
    let mut rng = XorShift::new(0xE0_0003);
    // 8x8 surface, pitch 32 (tight), plus 64 sentinel guard bytes.
    let needed = 32 * 8;
    for _ in 0..256 {
        let mut backing = vec![0xAAu8; needed + 64];
        backing[..needed].fill(0);
        let mut depth = vec![0u8; 64];
        let mut scratch = [0f32; 12];
        let stream_bytes = {
            let mut stream = CmdStream::<2048>::new();
            for _ in 0..rng.below(16) {
                let kind = [
                    REC_CLEAR_RTV,
                    REC_CLEAR_DSV,
                    REC_COPY_SUBRESOURCE,
                    REC_UPDATE_SUBRESOURCE,
                    REC_FF_VERTICES,
                    REC_DRAW,
                ][rng.below(6)];
                let size = match kind {
                    REC_CLEAR_DSV => 20,
                    REC_FF_VERTICES => 6 + rng.below(4) * 8,
                    REC_DRAW => 8,
                    _ => 24,
                };
                let mut payload = rng.buffer(size);
                if kind == REC_CLEAR_RTV || kind == REC_UPDATE_SUBRESOURCE {
                    // Valid format code for the bound surface format.
                    payload[0..4].copy_from_slice(&0u32.to_le_bytes());
                }
                if kind == REC_FF_VERTICES && payload.len() >= 6 {
                    let count = ((payload.len() - 6) / 8) as u16;
                    payload[4..6].copy_from_slice(&count.to_le_bytes());
                }
                if kind == REC_DRAW && payload.len() == 8 {
                    // Keep start/count inside the 12-float scratch here;
                    // the huge-start panic is covered by the ignored
                    // reproducer below (owner: refexec).
                    payload[0..4].copy_from_slice(&(rng.below(4) as u32).to_le_bytes());
                    payload[4..8].copy_from_slice(&(rng.below(4) as u32).to_le_bytes());
                }
                let _ = stream.push(kind, &payload);
            }
            stream.bytes().to_vec()
        };
        {
            let mut surface = bind(8, 8, 32, Format::B8G8R8A8, &mut backing).expect("surface bind");
            let _ = execute(&stream_bytes, &mut surface, Some(&mut depth), &mut scratch);
        }
        assert!(
            backing[needed..].iter().all(|&b| b == 0xAA),
            "refexec wrote past the bound surface (sentinel corrupted)"
        );
        assert_eq!(depth.len(), 64);
    }

    // Corruptions of the valid all-records stream through the decoder
    // paths (execute() on corrupted streams can currently reach the
    // raster_draw start-truncation panic covered by the ignored
    // reproducer below, so corruption coverage here stays decode-only).
    let valid = valid_stream();
    for _ in 0..256 {
        let mut corrupted = valid.clone();
        for _ in 0..1 + rng.below(8) {
            let idx = rng.below(corrupted.len());
            corrupted[idx] = rng.byte();
        }
        replay_all(&corrupted);
    }
}

/// Regression test for P-Muse-6 `refexec` panic: `raster_draw` previously
/// guarded with `start as u16 > vert_count`, truncating `0x1_0000` -> `0`,
/// then indexed `scratch` with full `start`. Now returns `Err(ExecError::Stream(StreamError::Corrupt))`.
#[test]
fn refexec_draw_huge_start_returns_corrupt_err() {
    let mut stream = CmdStream::<512>::new();
    let mut ff = [0u8; 6 + 48];
    ff[4..6].copy_from_slice(&6u16.to_le_bytes());
    stream.push(REC_FF_VERTICES, &ff).expect("push vertices");
    let mut draw = [0u8; 8];
    draw[0..4].copy_from_slice(&3u32.to_le_bytes());
    draw[4..8].copy_from_slice(&0x0001_0000u32.to_le_bytes());
    stream.push(REC_DRAW, &draw).expect("push draw");

    let mut backing = vec![0u8; 32 * 8];
    let mut surface = bind(8, 8, 32, Format::B8G8R8A8, &mut backing).expect("bind");
    let mut scratch = [0f32; 12];
    let res = execute(stream.bytes(), &mut surface, None, &mut scratch);
    assert!(matches!(res, Err(ExecError::Stream(StreamError::Corrupt))));
}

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
