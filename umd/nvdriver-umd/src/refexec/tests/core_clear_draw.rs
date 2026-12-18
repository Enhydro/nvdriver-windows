fn push_tris(stream: &mut CmdStream<512>, rgba: [u8; 4]) {
    let xy = fullscreen_pair();
    let mut payload = [0u8; 6 + 48];
    payload[0..4].copy_from_slice(&rgba);
    payload[4..6].copy_from_slice(&6u16.to_le_bytes());
    for (index, value) in xy.iter().enumerate() {
        let at = 6 + index * 4;
        payload[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    stream.push(REC_FF_VERTICES, &payload).unwrap();
    let mut draw = [0u8; 8];
    draw[0..4].copy_from_slice(&6u32.to_le_bytes());
    stream.push(crate::cmdstream::REC_DRAW, &draw).unwrap();
}

#[test]
fn clear_and_triangle_pair_match_probe_pixels() {
    for (format, code, cleared, drawn) in [
        (Format::B8G8R8A8, 0, [0, 0, 255, 255], [0, 0, 255, 255]),
        (Format::R8G8B8A8, 1, [255, 0, 0, 255], [255, 0, 0, 255]),
    ] {
        let mut raw = [0u8; 16];
        let mut surface = bind(2, 2, 8, format, &mut raw).unwrap();
        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, code, [255, 0, 0, 255], 2, 2);
        let mut scratch = [0f32; 12];
        let sum = execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), cleared);
        assert_eq!(pixel(surface.data, 1, 1, 8), cleared);
        assert_eq!(sum, checksum(surface.data));

        let mut raw = [0u8; 16];
        let mut surface = bind(2, 2, 8, format, &mut raw).unwrap();
        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, code, [0, 0, 255, 255], 2, 2);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        push_tris(&mut stream, [255, 0, 0, 255]);
        execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), drawn);
        assert_eq!(pixel(surface.data, 1, 1, 8), drawn);
    }
}

#[test]
fn scissor_and_viewport_leave_the_other_column_clear() {
    let mut scratch = [0f32; 12];
    let mut raw = [0u8; 16];
    let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut raw).unwrap();
    let mut stream = CmdStream::<512>::new();
    push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
    push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
    let mut scissors = [0u8; 18];
    scissors[0..2].copy_from_slice(&1u16.to_le_bytes());
    scissors[2..6].copy_from_slice(&1i32.to_le_bytes());
    scissors[10..14].copy_from_slice(&2i32.to_le_bytes());
    scissors[14..18].copy_from_slice(&2i32.to_le_bytes());
    stream
        .push(crate::cmdstream::REC_SCISSORS, &scissors)
        .unwrap();
    push_tris(&mut stream, [255, 0, 0, 255]);
    execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
    assert_eq!(pixel(surface.data, 0, 0, 8), [0, 0, 255, 255]);
    assert_eq!(pixel(surface.data, 1, 0, 8), [255, 0, 0, 255]);

    let mut raw = [0u8; 16];
    let mut surface = bind(2, 2, 8, Format::B8G8R8A8, &mut raw).unwrap();
    let mut stream = CmdStream::<512>::new();
    push_clear(&mut stream, 0, [0, 0, 255, 255], 2, 2);
    push_viewport(&mut stream, 1.0, 0.0, 1.0, 2.0);
    push_tris(&mut stream, [255, 0, 0, 255]);
    execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
    assert_eq!(pixel(surface.data, 0, 0, 8), [255, 0, 0, 255]);
    assert_eq!(pixel(surface.data, 1, 1, 8), [0, 0, 255, 255]);
}

#[test]
fn v1_decoder_rejects_v2_header_and_v2_types() {
    let mut stream = CmdStream::<512>::new();
    push_clear(&mut stream, 0, [1, 2, 3, 4], 1, 1);
    assert_eq!(
        u16::from_le_bytes(stream.bytes()[4..6].try_into().unwrap()),
        VERSION_V2
    );
    assert_eq!(
        replay_limited(stream.bytes(), &mut PipelineTracker::new(), 1),
        Err(StreamError::BadVersion)
    );
    replay_limited(stream.bytes(), &mut PipelineTracker::new(), VERSION_V2).unwrap();

    let mut v1 = CmdStream::<64>::new();
    v1.push(crate::cmdstream::REC_TOPOLOGY, &4u32.to_le_bytes())
        .unwrap();
    let mut stuffed = [0u8; 64];
    let n = v1.bytes().len();
    stuffed[..n].copy_from_slice(v1.bytes());
    stuffed[n..n + 2].copy_from_slice(&REC_CLEAR_RTV.to_le_bytes());
    stuffed[n + 2..n + 4].copy_from_slice(&24u16.to_le_bytes());
    let total = (n + 4 + 24) as u32;
    stuffed[8..12].copy_from_slice(&total.to_le_bytes());
    assert_eq!(
        replay_limited(&stuffed[..total as usize], &mut PipelineTracker::new(), 1),
        Err(StreamError::Unsupported)
    );

    let mut newer = [0u8; 64];
    newer[..n].copy_from_slice(v1.bytes());
    newer[n..n + 2].copy_from_slice(&crate::cmdstream::REC_UV_VERTICES.to_le_bytes());
    newer[n + 2..n + 4].copy_from_slice(&6u16.to_le_bytes());
    let total = (n + 4 + 6) as u32;
    newer[8..12].copy_from_slice(&total.to_le_bytes());
    assert_eq!(
        replay_limited(&newer[..total as usize], &mut PipelineTracker::new(), 1),
        Err(StreamError::Unsupported)
    );
}
