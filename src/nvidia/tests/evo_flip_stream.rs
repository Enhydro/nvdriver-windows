use nv_win_core::gpu::display::evo_channel_model::{
    IsoCtxDma, NotifierCtxDma, DMA_ACCESS_RDWR, DMA_TARGET_VRAM,
};
use nv_win_core::gpu::display::evo_method_stream::{
    build_cursor_hotspot_stream, build_window_flip_stream, flip_stream_set_params_format,
    PresentBeginMode, WindowFlipRequest, WindowSemaphoreRelease, WindowStorage,
    CURSOR_CHANNEL_DWORDS, FLIP_CORE_DWORDS, FLIP_WINDOW_DWORDS,
};

const H: u32 = 1 << 18;

fn request(storage: WindowStorage) -> WindowFlipRequest {
    WindowFlipRequest {
        window: 0,
        width: 1920,
        height: 1080,
        iso_dma: IsoCtxDma {
            handle: 0x1234,
            target: DMA_TARGET_VRAM,
            access: DMA_ACCESS_RDWR,
            start: 0,
            limit: 0x3fff_ffff,
        },
        surface_offset: 0x20_0000,
        surface_bytes: 1920 * 1080 * 4,
        pitch_bytes: 7680,
        storage,
        present_interval: 0,
        begin_mode: PresentBeginMode::NonTearing,
        release: WindowSemaphoreRelease {
            dma: NotifierCtxDma::for_slot(0x4567, 0x4000, 0).unwrap(),
            offset_dwords: 1,
            value: 7,
        },
    }
}

#[test]
fn xrgb8888_pitch_flip_golden_vector() {
    let stream = build_window_flip_stream(&request(WindowStorage::Pitch), 0xe6).unwrap();
    let expected_core = [H | 0x218, 0, H | 0x21c, 1, H | 0x200, 1];
    let expected_window = [
        H | 0x308,
        0,
        H | 0x224,
        0x0438_0780,
        H | 0x228,
        0,
        H | 0x22c,
        0xe6,
        H | 0x230,
        120,
        H | 0x240,
        0x1234,
        H | 0x260,
        0x2000,
        H | 0x290,
        0,
        H | 0x298,
        0x0438_0780,
        H | 0x2a4,
        0x0438_0780,
        H | 0x2ec,
        1 << 16,
        H | 0x218,
        0x4567,
        H | 0x20c,
        (1 << 11) | 1,
        H | 0x214,
        7,
        H | 0x370,
        1,
        H | 0x374,
        0,
        H | 0x200,
        1,
    ];
    assert_eq!(stream.core, expected_core);
    assert_eq!(stream.window, expected_window);
    assert_eq!(stream.core.len(), FLIP_CORE_DWORDS);
    assert_eq!(stream.window.len(), FLIP_WINDOW_DWORDS);
}

#[test]
fn xrgb8888_blocklinear_flip_golden_vector() {
    let stream = build_window_flip_stream(
        &request(WindowStorage::BlockLinear {
            block_height_code: 2,
        }),
        0xe6,
    )
    .unwrap();
    let expected_window = [
        H | 0x308,
        0,
        H | 0x224,
        0x0438_0780,
        H | 0x228,
        2,
        H | 0x22c,
        0xe6,
        H | 0x230,
        120,
        H | 0x240,
        0x1234,
        H | 0x260,
        0x2000,
        H | 0x290,
        0,
        H | 0x298,
        0x0438_0780,
        H | 0x2a4,
        0x0438_0780,
        H | 0x2ec,
        1 << 16,
        H | 0x218,
        0x4567,
        H | 0x20c,
        (1 << 11) | 1,
        H | 0x214,
        7,
        H | 0x370,
        1,
        H | 0x374,
        0,
        H | 0x200,
        1,
    ];
    assert_eq!(stream.window, expected_window);
    assert_eq!(stream.core, [H | 0x218, 0, H | 0x21c, 1, H | 0x200, 1]);
}

#[test]
fn immediate_present_mode_sets_only_header_declared_interval_and_mode_fields() {
    let mut config = request(WindowStorage::Pitch);
    config.present_interval = 1;
    config.begin_mode = PresentBeginMode::Immediate;
    let stream = build_window_flip_stream(&config, 0xe6).unwrap();
    assert_eq!(stream.window[1], 0x11);
}

#[test]
fn malformed_flip_resources_fail_closed() {
    for case in 0..64u64 {
        let mut config = request(WindowStorage::Pitch);
        match case % 8 {
            0 => config.window = 32,
            1 => config.surface_offset += 1,
            2 => config.iso_dma.handle = 0,
            3 => config.surface_bytes = 1,
            4 => config.release.dma.handle = 0,
            5 => {
                config.release.offset_dwords = 1;
                config.release.dma.limit = config.release.dma.start + 3;
            }
            6 => config.pitch_bytes += (case as u32) & 63,
            _ => {
                config.storage = WindowStorage::BlockLinear {
                    block_height_code: 6,
                }
            }
        }
        assert!(
            build_window_flip_stream(&config, 0xe6).is_err(),
            "case {case}"
        );
    }
}

#[test]
fn c67a_cursor_hotspot_golden_vector() {
    let words = build_cursor_hotspot_stream(0x12, 0x34);
    assert_eq!(words, [H | 0x208, 0x0034_0012, H | 0x200, 1]);
    assert_eq!(words.len(), CURSOR_CHANNEL_DWORDS);
}

#[test]
fn flip_stream_set_params_format_extraction() {
    // [V] (e): the emitted SET_PARAMS format field is extractable
    // from the built stream (caller resolves the registration format
    // code; the seat validates this emitted word before any push).
    let stream = build_window_flip_stream(&request(WindowStorage::Pitch), 0xe6).unwrap();
    assert_eq!(flip_stream_set_params_format(&stream), Some(0xe6));
    // A stream with no SET_PARAMS header extracts None.
    let blank = nv_win_core::gpu::display::evo_method_stream::WindowFlipStream {
        core: [0; FLIP_CORE_DWORDS],
        window: [0; FLIP_WINDOW_DWORDS],
    };
    assert_eq!(flip_stream_set_params_format(&blank), None);
    // Only the low format byte is read: upper field bits in the
    // params word do not leak into the extracted code.
    let mut tweaked = stream;
    tweaked.window[7] |= 1 << 18;
    assert_eq!(flip_stream_set_params_format(&tweaked), Some(0xe6));
}
