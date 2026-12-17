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

#[test]
fn flip_stream_validates_windows_dimensions_storage_and_resources() {
    let pitch = build_window_flip_stream(&flip_request(WindowStorage::Pitch)).unwrap();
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

    let block = build_window_flip_stream(&flip_request(WindowStorage::BlockLinear {
        block_height_code: 2,
    }))
    .unwrap();
    assert_eq!(block.window[4], H | 0x228);
    assert_eq!(block.window[5], 2);

    for case in 0..23u8 {
        let mut request = flip_request(WindowStorage::Pitch);
        let expected_ok = match case {
            0 => {
                request.window = 32;
                false
            }
            1 => {
                request.width = 0;
                false
            }
            2 => {
                request.height = 0;
                false
            }
            3 => {
                request.width = 0x8000;
                false
            }
            4 => {
                request.height = 0x8000;
                false
            }
            5 => {
                request.present_interval = 0x10;
                false
            }
            6 => {
                request.iso_dma.handle = 0;
                false
            }
            7 => {
                request.iso_dma.target = 0;
                false
            }
            8 => {
                request.iso_dma.access = 0;
                false
            }
            9 => {
                request.iso_dma.start = request.iso_dma.limit + 1;
                false
            }
            10 => {
                request.surface_offset += 1;
                false
            }
            11 => {
                request.iso_dma.start = 0x1000;
                request.surface_offset = 0;
                false
            }
            12 => {
                request.surface_bytes = 1;
                false
            }
            13 => {
                request.pitch_bytes = 1919 * 4;
                false
            }
            14 => {
                request.pitch_bytes = 7680 + 1;
                false
            }
            15 => {
                request.pitch_bytes = 7680 + 64;
                false
            }
            16 => {
                request.release.dma.handle = 0;
                false
            }
            17 => {
                request.release.dma.target = 0;
                false
            }
            18 => {
                request.release.dma.access = 0;
                false
            }
            19 => {
                request.release.dma.start = request.release.dma.limit + 1;
                false
            }
            20 => {
                request.release.offset_dwords = 0xff;
                request.release.dma.limit = request.release.dma.start;
                false
            }
            21 => {
                request.storage = WindowStorage::BlockLinear {
                    block_height_code: 6,
                };
                false
            }
            _ => {
                request.storage = WindowStorage::BlockLinear {
                    block_height_code: 5,
                };
                true
            }
        };
        assert_eq!(
            build_window_flip_stream(&request).is_ok(),
            expected_ok,
            "case {case}"
        );
    }
}

#[test]
fn encode_1080p60_validates_inputs_and_leaves_outputs_untouched_on_error() {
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

    let mut owner = [0xaaaa_aaaa; OWNER_DWORDS];
    let mut core = [0x5555_5555; CORE_DWORDS];
    let mut window = [0xcccc_cccc; WINDOW_DWORDS];
    let mut config = CONFIG;
    assert_eq!(
        encode_1080p60(
            &config,
            &edid,
            &mut owner,
            &mut core,
            &mut window[..WINDOW_DWORDS - 1],
        ),
        Err(BuildError::BufferTooSmall)
    );
    config.route.window = 32;
    assert_eq!(
        encode_1080p60(&config, &edid, &mut owner, &mut core, &mut window),
        Err(BuildError::InvalidRoute)
    );
    config = CONFIG;
    config.route.display_id = 0x801;
    assert_eq!(
        encode_1080p60(&config, &edid, &mut owner, &mut core, &mut window),
        Err(BuildError::InvalidRoute)
    );
    config = CONFIG;
    config.route.sor = 8;
    assert_eq!(
        encode_1080p60(&config, &edid, &mut owner, &mut core, &mut window),
        Err(BuildError::InvalidRoute)
    );
    config = CONFIG;
    config.window_notifier = config.core_notifier;
    assert_eq!(
        encode_1080p60(&config, &edid, &mut owner, &mut core, &mut window),
        Err(BuildError::InvalidNotifier)
    );
    config = CONFIG;
    config.surface.offset_units += 1;
    assert_eq!(
        encode_1080p60(&config, &edid, &mut owner, &mut core, &mut window),
        Err(BuildError::InvalidSurface)
    );
    config = CONFIG;
    config.surface_dma.access = 0;
    assert_eq!(
        encode_1080p60(&config, &edid, &mut owner, &mut core, &mut window),
        Err(BuildError::InvalidSurface)
    );
    config = CONFIG;
    config.trained_link = TrainedDpLink {
        rate: DpRate::Rbr,
        lanes: 1,
    };
    assert_eq!(
        encode_1080p60(&config, &edid, &mut owner, &mut core, &mut window),
        Err(BuildError::Mode(FirstModeError::InsufficientLink))
    );

    let mut bad_edid = edid;
    bad_edid[0] = 1;
    assert_eq!(
        encode_1080p60(&CONFIG, &bad_edid, &mut owner, &mut core, &mut window),
        Err(BuildError::Mode(FirstModeError::InvalidEdid))
    );

    let assigned = FirstModeset {
        route: Route {
            window_ownership: WindowOwnership::AssignedToHead,
            ..CONFIG.route
        },
        ..CONFIG
    };
    assert_eq!(
        encode_1080p60(&assigned, &edid, &mut [], &mut core, &mut window,),
        Ok(0)
    );
    assert_eq!(owner, [0xaaaa_aaaa; OWNER_DWORDS]);
}

#[test]
fn runtime_request_validates_handle_map_and_returns_owner_sequence() {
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
