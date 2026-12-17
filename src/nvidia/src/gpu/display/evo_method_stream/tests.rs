//! Focused behavioral tests for the EVO method-stream builders (`[V]` offline).

use super::*;
use crate::gpu::display::evo_channel_model::{
    channel_handle, IsoCtxDma, NotifierCtxDma, DMA_ACCESS_RDWR, DMA_TARGET_VRAM,
    NVC67D_CORE_CHANNEL_DMA, NVC67E_WINDOW_CHANNEL_DMA,
};
use crate::gpu::display::evo_core::{DpRate, FirstModeError, TrainedDpLink};
use crate::gpu::display::evo_ctxdma_model::Gate5HandleMap;
use crate::gpu::display::evo_notifier::{arm_notifier, NotifierError, NOTIFIER_DWORDS};
use crate::gpu::display::evo_update_sequence::{Step, SupervisorBackend};
use crate::gpu::display::present_model::{program_iso_params, IsoProgram, PresentFormat};

const H: u32 = 1 << 18;

const CONFIG: FirstModeset = FirstModeset {
    route: Route {
        display_id: 0x800,
        head: 0,
        sor: 0,
        window: 0,
        protocol: DpProtocol::A,
        window_ownership: WindowOwnership::Unassigned,
    },
    trained_link: TrainedDpLink {
        rate: DpRate::Hbr3,
        lanes: 4,
    },
    surface: IsoProgram {
        ctx_dma: 0x1234,
        offset_units: 0x2000,
        pitch_units: 120,
        format: 0xe6,
    },
    surface_dma: IsoCtxDma {
        handle: 0x1234,
        target: DMA_TARGET_VRAM,
        access: DMA_ACCESS_RDWR,
        start: 0,
        limit: 0x3fff_ffff,
    },
    core_notifier: NotifierSlot {
        dma: NotifierCtxDma {
            handle: 0x2345,
            target: DMA_TARGET_VRAM,
            access: DMA_ACCESS_RDWR,
            start: 0x4000,
            limit: 0x4fff,
        },
        record_index: 2,
    },
    window_notifier: NotifierSlot {
        dma: NotifierCtxDma {
            handle: 0x3456,
            target: DMA_TARGET_VRAM,
            access: DMA_ACCESS_RDWR,
            start: 0x5000,
            limit: 0x5fff,
        },
        record_index: 3,
    },
};

fn edid_1080p60(sync_polarity: u8) -> [u8; 128] {
    let mut edid = [0u8; 128];
    edid[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
    edid[24] = 2;
    edid[54..72].copy_from_slice(&[
        0x02,
        0x3a,
        0x80,
        0x18,
        0x71,
        0x38,
        0x2d,
        0x40,
        88,
        44,
        0x45,
        0,
        0,
        0,
        0,
        0,
        0,
        sync_polarity,
    ]);
    edid[127] = 0u8.wrapping_sub(edid[..127].iter().fold(0u8, |sum, n| sum.wrapping_add(*n)));
    edid
}

fn flip_request(storage: WindowStorage) -> WindowFlipRequest {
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

fn valid_runtime_request(edid: &[u8; 128]) -> RuntimeRequest<'_> {
    let link = TrainedDpLink {
        rate: DpRate::Hbr3,
        lanes: 4,
    };
    let iso = IsoCtxDma {
        handle: 0x1234,
        target: DMA_TARGET_VRAM,
        access: DMA_ACCESS_RDWR,
        start: 0,
        limit: 0xffff_ffff,
    };
    let handles = Gate5HandleMap {
        core_channel: channel_handle(NVC67D_CORE_CHANNEL_DMA, 0),
        window_channel: channel_handle(NVC67E_WINDOW_CHANNEL_DMA, 0),
        window_instance: 0,
        core_sync: NotifierCtxDma::for_slot(0x2345, 0x4000, 0).unwrap(),
        core_record: 2,
        window_sync: NotifierCtxDma::for_slot(0x3456, 0x5000, 0).unwrap(),
        window_record: 3,
        iso,
    };
    RuntimeRequest {
        edid,
        mode: FirstDpMode::from_edid(edid, link).unwrap(),
        route: Route {
            display_id: 0x800,
            head: 0,
            sor: 0,
            window: 0,
            protocol: DpProtocol::A,
            window_ownership: WindowOwnership::Unassigned,
        },
        trained_link: link,
        surface: program_iso_params(iso.handle, 0x20_0000, 7680, 1920, PresentFormat::X8R8G8B8)
            .unwrap(),
        handle_map: handles,
    }
}

#[test]
fn cursor_hotspot_stream_packs_xy_bits_and_update_release() {
    assert_eq!(
        build_cursor_hotspot_stream(0x123, 0x456),
        [H | 0x0208, 0x0456_0123, H | 0x0200, 1,]
    );
    assert_eq!(CURSOR_CHANNEL_DWORDS, 4);
}

#[test]
fn clear_core_notifier_emits_two_zero_valued_method_pairs() {
    assert_eq!(clear_core_notifier(), [H | 0x0208, 0, H | 0x020c, 0]);
}

fn flip_ok(corrupt: impl FnOnce(&mut WindowFlipRequest)) -> bool {
    let mut request = flip_request(WindowStorage::Pitch);
    corrupt(&mut request);
    build_window_flip_stream(&request, 0xe6).is_ok()
}

#[test]
fn flip_stream_builds_pitch_and_block_linear_streams() {
    let pitch = build_window_flip_stream(&flip_request(WindowStorage::Pitch), 0xe6).unwrap();
    assert_eq!(pitch.core.len(), FLIP_CORE_DWORDS);
    assert_eq!(pitch.window.len(), FLIP_WINDOW_DWORDS);
    assert_eq!(flip_stream_set_params_format(&pitch), Some(0xe6));
    assert_eq!(
        flip_stream_set_params_format(&WindowFlipStream {
            core: [0; FLIP_CORE_DWORDS],
            window: [0; FLIP_WINDOW_DWORDS],
        }),
        None
    );
    let block = build_window_flip_stream(
        &flip_request(WindowStorage::BlockLinear {
            block_height_code: 2,
        }),
        0xe6,
    )
    .unwrap();
    assert_eq!(block.window[4], H | 0x228);
    assert_eq!(block.window[5], 2);
}

#[test]
fn flip_stream_rejects_bad_window_dimensions_and_interval() {
    assert!(!flip_ok(|r| r.window = 32));
    assert!(!flip_ok(|r| r.width = 0));
    assert!(!flip_ok(|r| r.height = 0));
    assert!(!flip_ok(|r| r.width = 0x8000));
    assert!(!flip_ok(|r| r.height = 0x8000));
    assert!(!flip_ok(|r| r.present_interval = 0x10));
}

#[test]
fn flip_stream_rejects_bad_iso_dma_and_surface_bounds() {
    assert!(!flip_ok(|r| r.iso_dma.handle = 0));
    assert!(!flip_ok(|r| r.iso_dma.target = 0));
    assert!(!flip_ok(|r| r.iso_dma.access = 0));
    assert!(!flip_ok(|r| r.iso_dma.start = r.iso_dma.limit + 1));
    assert!(!flip_ok(|r| r.surface_offset += 1));
    assert!(!flip_ok(|r| {
        r.iso_dma.start = 0x1000;
        r.surface_offset = 0;
    }));
    assert!(!flip_ok(|r| r.surface_bytes = 1));
}

#[test]
fn flip_stream_rejects_bad_pitch_bytes() {
    assert!(!flip_ok(|r| r.pitch_bytes = 1919 * 4));
    assert!(!flip_ok(|r| r.pitch_bytes = 7680 + 1));
    assert!(!flip_ok(|r| r.pitch_bytes = 7680 + 64));
}

#[test]
fn flip_stream_rejects_bad_release_dma() {
    assert!(!flip_ok(|r| r.release.dma.handle = 0));
    assert!(!flip_ok(|r| r.release.dma.target = 0));
    assert!(!flip_ok(|r| r.release.dma.access = 0));
    assert!(!flip_ok(|r| r.release.dma.start = r.release.dma.limit + 1));
    assert!(!flip_ok(|r| {
        r.release.offset_dwords = 0xff;
        r.release.dma.limit = r.release.dma.start;
    }));
}

#[test]
fn flip_stream_validates_block_height_code() {
    let bad = flip_request(WindowStorage::BlockLinear {
        block_height_code: 6,
    });
    assert!(!build_window_flip_stream(&bad, 0xe6).is_ok());
    let good = flip_request(WindowStorage::BlockLinear {
        block_height_code: 5,
    });
    assert!(build_window_flip_stream(&good, 0xe6).is_ok());
}

fn encode_with_fresh_buffers(config: &FirstModeset, edid: &[u8; 128]) -> Result<usize, BuildError> {
    let mut owner = [0xaaaa_aaaa; OWNER_DWORDS];
    let mut core = [0x5555_5555; CORE_DWORDS];
    let mut window = [0xcccc_cccc; WINDOW_DWORDS];
    encode_1080p60(config, edid, &mut owner, &mut core, &mut window)
}

#[test]
fn encode_1080p60_writes_owner_sequence_on_success() {
    let edid = edid_1080p60(0x1e);
    let mut owner = [0xaaaa_aaaa; OWNER_DWORDS];
    let mut core = [0x5555_5555; CORE_DWORDS];
    let mut window = [0xcccc_cccc; WINDOW_DWORDS];
    assert_eq!(
        encode_1080p60(&CONFIG, &edid, &mut owner, &mut core, &mut window),
        Ok(OWNER_DWORDS)
    );
    assert_eq!(&owner[..2], &[H | 0x1000, 0]);
    assert_eq!(owner.len(), OWNER_DWORDS);
    assert_eq!(core.len(), CORE_DWORDS);
    assert_eq!(window.len(), WINDOW_DWORDS);
}

#[test]
fn encode_1080p60_rejects_short_buffer_and_bad_routes() {
    let edid = edid_1080p60(0x1e);
    let mut owner = [0xaaaa_aaaa; OWNER_DWORDS];
    let mut core = [0x5555_5555; CORE_DWORDS];
    let mut window = [0xcccc_cccc; WINDOW_DWORDS];
    assert_eq!(
        encode_1080p60(
            &CONFIG,
            &edid,
            &mut owner,
            &mut core,
            &mut window[..WINDOW_DWORDS - 1],
        ),
        Err(BuildError::BufferTooSmall)
    );
    let mut config = CONFIG;
    config.route.window = 32;
    assert_eq!(
        encode_with_fresh_buffers(&config, &edid),
        Err(BuildError::InvalidRoute)
    );
    config = CONFIG;
    config.route.display_id = 0x801;
    assert_eq!(
        encode_with_fresh_buffers(&config, &edid),
        Err(BuildError::InvalidRoute)
    );
    config = CONFIG;
    config.route.sor = 8;
    assert_eq!(
        encode_with_fresh_buffers(&config, &edid),
        Err(BuildError::InvalidRoute)
    );
}

#[test]
fn encode_1080p60_rejects_bad_notifier_surface_and_link() {
    let edid = edid_1080p60(0x1e);
    let mut config = CONFIG;
    config.window_notifier = config.core_notifier;
    assert_eq!(
        encode_with_fresh_buffers(&config, &edid),
        Err(BuildError::InvalidNotifier)
    );
    config = CONFIG;
    config.surface.offset_units += 1;
    assert_eq!(
        encode_with_fresh_buffers(&config, &edid),
        Err(BuildError::InvalidSurface)
    );
    config = CONFIG;
    config.surface_dma.access = 0;
    assert_eq!(
        encode_with_fresh_buffers(&config, &edid),
        Err(BuildError::InvalidSurface)
    );
    config = CONFIG;
    config.trained_link = TrainedDpLink {
        rate: DpRate::Rbr,
        lanes: 1,
    };
    assert_eq!(
        encode_with_fresh_buffers(&config, &edid),
        Err(BuildError::Mode(FirstModeError::InsufficientLink))
    );
}

#[test]
fn encode_1080p60_rejects_bad_edid_and_skips_assigned_owner() {
    let edid = edid_1080p60(0x1e);
    let mut bad_edid = edid;
    bad_edid[0] = 1;
    assert_eq!(
        encode_with_fresh_buffers(&CONFIG, &bad_edid),
        Err(BuildError::Mode(FirstModeError::InvalidEdid))
    );
    let owner = [0xaaaa_aaaa_u32; OWNER_DWORDS];
    let mut core = [0x5555_5555; CORE_DWORDS];
    let mut window = [0xcccc_cccc; WINDOW_DWORDS];
    let assigned = FirstModeset {
        route: Route {
            window_ownership: WindowOwnership::AssignedToHead,
            ..CONFIG.route
        },
        ..CONFIG
    };
    assert_eq!(
        encode_1080p60(&assigned, &edid, &mut [], &mut core, &mut window),
        Ok(0)
    );
    assert_eq!(owner, [0xaaaa_aaaa_u32; OWNER_DWORDS]);
}

#[test]
fn runtime_request_returns_owner_sequence_on_success() {
    let edid = edid_1080p60(0x1e);
    let request = valid_runtime_request(&edid);
    let mut owner = [0xa5a5_a5a5; OWNER_DWORDS];
    let mut core = [0xa5a5_a5a5; CORE_DWORDS];
    let mut window = [0xa5a5_a5a5; WINDOW_DWORDS];
    let plan = encode_runtime_request(
        &request,
        SupervisorBackend::RmInternal,
        &mut owner,
        &mut core,
        &mut window,
    )
    .unwrap();
    assert_eq!(plan.owner_dwords, OWNER_DWORDS);
    assert_eq!(plan.updates.step(), Step::ArmOwnershipNotifier);
    assert_ne!(owner, [0xa5a5_a5a5; OWNER_DWORDS]);
    assert_ne!(core, [0xa5a5_a5a5; CORE_DWORDS]);
    assert_ne!(window, [0xa5a5_a5a5; WINDOW_DWORDS]);
}

#[test]
fn runtime_request_rejects_corrupt_handle_map_and_preserves_outputs() {
    let edid = edid_1080p60(0x1e);
    for case in 0..8u32 {
        let mut request = valid_runtime_request(&edid);
        match case {
            0 => request.handle_map.core_channel ^= 1,
            1 => request.handle_map.window_channel ^= 1,
            2 => request.handle_map.core_sync.handle = 0,
            3 => request.handle_map.window_sync.handle = 0,
            4 => request.handle_map.iso.handle = 0,
            5 => request.handle_map.window_instance = 1,
            6 => request.route.head = 8,
            _ => request.surface.ctx_dma ^= 1,
        }
        let mut owner = [0x5a5a_5a5a; OWNER_DWORDS];
        let mut core = [0x5a5a_5a5a; CORE_DWORDS];
        let mut window = [0x5a5a_5a5a; WINDOW_DWORDS];
        assert!(
            encode_runtime_request(
                &request,
                SupervisorBackend::RmInternal,
                &mut owner,
                &mut core,
                &mut window,
            )
            .is_err(),
            "case {case}"
        );
        assert_eq!(owner, [0x5a5a_5a5a; OWNER_DWORDS]);
        assert_eq!(core, [0x5a5a_5a5a; CORE_DWORDS]);
        assert_eq!(window, [0x5a5a_5a5a; WINDOW_DWORDS]);
    }
}

#[test]
fn updates_finished_requires_both_records_finished() {
    let mut core = [0u32; NOTIFIER_DWORDS];
    let mut window = [0u32; NOTIFIER_DWORDS];
    arm_notifier(&mut core).unwrap();
    arm_notifier(&mut window).unwrap();
    assert_eq!(updates_finished(&core, &window), Ok(false));

    core[0] = 0x8000_0000;
    window[0] = 0x4000_0000;
    assert_eq!(updates_finished(&core, &window), Ok(false));

    window[0] = 0x8000_0000;
    assert_eq!(updates_finished(&core, &window), Ok(true));
    assert_eq!(
        updates_finished(&core, &window[..3]),
        Err(NotifierError::BufferTooShort)
    );

    window[0] = 0xc000_0000;
    assert_eq!(
        updates_finished(&core, &window),
        Err(NotifierError::InvalidStatus)
    );
}

#[test]
fn program_iso_params_enforces_alignment_pitch_and_handle() {
    assert!(program_iso_params(0x1234, 0x20_0000, 7680, 1920, PresentFormat::X8R8G8B8).is_ok());
    assert!(program_iso_params(0x1234, 0x20_0001, 7680, 1920, PresentFormat::X8R8G8B8).is_err());
    assert!(program_iso_params(0x1234, 0x20_0000, 7681, 1920, PresentFormat::X8R8G8B8).is_err());
    assert!(program_iso_params(0, 0x20_0000, 7680, 1920, PresentFormat::X8R8G8B8).is_err());
}
