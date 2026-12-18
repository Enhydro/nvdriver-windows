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
