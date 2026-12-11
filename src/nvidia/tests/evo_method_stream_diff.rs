use nv_win_core::gpu::display::{
    evo_core::{DpRate, FirstModeError, TrainedDpLink},
    evo_method_stream::{
        encode_1080p60, updates_finished, BuildError, DpProtocol, FirstModeset, LinearXrgb,
        NotifierSlot, Route, WindowOwnership, CORE_DWORDS, OWNER_DWORDS, WINDOW_DWORDS,
    },
    evo_notifier::{arm_notifier, NotifierError},
};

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
    surface: LinearXrgb {
        context_dma: 0x1234,
        byte_offset: 0x20_0000,
        pitch_bytes: 7680,
    },
    core_notifier: NotifierSlot {
        context_dma: 0x2345,
        record_index: 2,
    },
    window_notifier: NotifierSlot {
        context_dma: 0x3456,
        record_index: 3,
    },
};

fn edid_1080p60(sync_polarity: u8) -> [u8; 128] {
    let mut edid = [0u8; 128];
    edid[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
    edid[24] = 2;
    // 148.5 MHz, 1920+280 and 1080+45, porches 88/4 and sync widths 44/5.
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

#[test]
#[rustfmt::skip]
fn golden_c67d_and_c67e_from_open_class_headers() {
    let mut owner = [u32::MAX; OWNER_DWORDS + 1];
    let mut core = [u32::MAX; CORE_DWORDS + 1];
    let mut window = [u32::MAX; WINDOW_DWORDS + 1];
    assert_eq!(
        encode_1080p60(&CONFIG, &edid_1080p60(0x1e), &mut owner, &mut core, &mut window),
        Ok(OWNER_DWORDS)
    );

    // clc67d.h:59–66,80–135,153–189,351–363. Header = count one at bit 18 + byte offset.
    assert_eq!(owner, [
        0x0004_1000, 0x0000_0000, // WINDOW_SET_CONTROL, owner head 0
        0x0004_0208, 0x0000_2345,
        0x0004_020c, 0x0000_1020, // write, record 2, notify enabled
        0x0004_0218, 0x0000_0000,
        0x0004_021c, 0x0000_0000, // ownership update has no Window interlock
        0x0004_0200, 0x0000_0001,
        u32::MAX,
    ]);

    // clc67d.h:299–564,565–744,745–763,817–844,1001–1003,1022–1071,1324–1326.
    // nvkms-evo.c:6081–6115 converts the EDID timing to sync-origin raster coordinates.
    assert_eq!(core, [
        0x0004_0300, 0x0000_0801, // SOR DP_A, head 0 owner mask
        0x0004_2020, 0x0000_0800,
        0x0004_2004, 0xfc00_0041, // complete raster CRC, 24bpp, +/+, ext packet win none
        0x0004_2078, 0x0000_0000,
        0x0004_2064, 0x0465_0898, // 2200 x 1125
        0x0004_2068, 0x0004_002b, // (43, 4)
        0x0004_206c, 0x0028_00bf, // (191, 40)
        0x0004_2070, 0x0460_083f, // (2111, 1120)
        0x0004_2218, 0x0004_0029, // trailing=4, leading=41
        0x0004_200c, 0x08d9_ee20,
        0x0004_201c, 0x0000_0000,
        0x0004_2028, 0x08d9_ee20,
        0x0004_2364, 0x0000_0000,
        0x0004_2008, 0x0000_0000,
        0x0004_2000, 0x0000_0000,
        0x0004_2240, 0x0000_0000,
        0x0004_2288, 0x0000_0000,
        0x0004_229c, 0x0000_0000,
        0x0004_2018, 0x0000_0000,
        0x0004_2014, 0x0000_0011,
        0x0004_2048, 0x0000_0000,
        0x0004_204c, 0x0438_0780,
        0x0004_205c, 0x0000_0000,
        0x0004_2058, 0x0438_0780,
        0x0004_202c, 0x0400_0400,
        0x0004_2030, 0x0000_1000,
        0x0004_1004, 0x0000_0004, // RGB_PACKED4BPP
        0x0004_100c, 0x0400_0400,
        0x0004_1010, 0x0010_0796, // 1942 max fetch, two taps
        0x0004_0208, 0x0000_2345,
        0x0004_020c, 0x0000_1020,
        0x0004_0218, 0x0000_0000,
        0x0004_021c, 0x0000_0001,
        0x0004_0200, 0x0000_0001,
        u32::MAX,
    ]);

    // clc67e.h:36–42,53–93,117–210,279–327,356–360,476–499,512–513,661–664.
    assert_eq!(window, [
        0x0004_033c, 0x0000_0000,
        0x0004_021c, 0x0000_3456,
        0x0004_0220, 0x0000_0030, // write, record 3
        0x0004_0308, 0x0000_0001, // at least one vblank, non-tearing
        0x0004_0224, 0x0438_0780,
        0x0004_0228, 0x0000_0000,
        0x0004_022c, 0x0000_00e6,
        0x0004_0230, 0x0000_0078, // pitch 7680 / 64
        0x0004_0240, 0x0000_1234,
        0x0004_0260, 0x0000_2000, // ctxdma-relative 0x200000 / 256
        0x0004_0290, 0x0000_0000,
        0x0004_0298, 0x0438_0780,
        0x0004_02a4, 0x0438_0780,
        0x0004_0400, 0x0001_0000, // FMT identity from nvkms-evo3.c:109–116
        0x0004_0404, 0x0000_0000,
        0x0004_0408, 0x0000_0000,
        0x0004_040c, 0x0000_0000,
        0x0004_0410, 0x0000_0000,
        0x0004_0414, 0x0001_0000,
        0x0004_0418, 0x0000_0000,
        0x0004_041c, 0x0000_0000,
        0x0004_0420, 0x0000_0000,
        0x0004_0424, 0x0000_0000,
        0x0004_0428, 0x0001_0000,
        0x0004_042c, 0x0000_0000,
        0x0004_02a8, 0x0000_0011,
        0x0004_059c, 0x0000_0000,
        0x0004_0444, 0x0000_0000,
        0x0004_02ec, 0x0001_0000, // bypass composition
        0x0004_0338, 0x0000_0000,
        0x0004_0218, 0x0000_0000,
        0x0004_0370, 0x0000_0001, // interlock Window with Core
        0x0004_0374, 0x0000_0001, // group includes Window 0
        0x0004_0200, 0x0000_0001,
        u32::MAX,
    ]);
}

#[test]
fn indexed_route_uses_dp_b_and_the_requested_window_bit() {
    let config = FirstModeset {
        route: Route {
            head: 2,
            sor: 3,
            window: 4,
            protocol: DpProtocol::B,
            window_ownership: WindowOwnership::AssignedToHead,
            ..CONFIG.route
        },
        surface: LinearXrgb {
            byte_offset: 0,
            ..CONFIG.surface
        },
        ..CONFIG
    };
    let mut core = [0; CORE_DWORDS];
    let mut window = [0; WINDOW_DWORDS];
    assert_eq!(
        encode_1080p60(
            &config,
            &edid_1080p60(0x18),
            &mut [],
            &mut core,
            &mut window
        ),
        Ok(0),
    );
    assert_eq!(
        &core[..6],
        &[0x40360, 0x904, 0x42820, 0x800, 0x42804, 0xfc00_004d]
    );
    assert_eq!(
        &core[52..58],
        &[0x41204, 4, 0x4120c, 0x0400_0400, 0x41210, 0x0010_0796]
    );
    assert_eq!(&core[CORE_DWORDS - 4..], &[0x4021c, 0x10, 0x40200, 1]);
    assert_eq!(&window[18..20], &[0x40260, 0]);
    assert_eq!(&window[WINDOW_DWORDS - 4..], &[0x40374, 0x10, 0x40200, 1]);
}

#[test]
fn rejected_inputs_leave_every_destination_untouched() {
    let mut owner = [0xaaaa; OWNER_DWORDS];
    let mut core = [0xbbbb; CORE_DWORDS];
    let mut window = [0xcccc; WINDOW_DWORDS];
    let mut edid = edid_1080p60(0x1e);
    let mut config = CONFIG;

    assert_eq!(
        encode_1080p60(
            &config,
            &edid,
            &mut owner,
            &mut core,
            &mut window[..WINDOW_DWORDS - 1]
        ),
        Err(BuildError::BufferTooSmall),
    );
    config.route.window = 32;
    assert_eq!(
        encode_1080p60(&config, &edid, &mut owner, &mut core, &mut window),
        Err(BuildError::InvalidRoute),
    );
    config = CONFIG;
    config.surface.byte_offset += 1;
    assert_eq!(
        encode_1080p60(&config, &edid, &mut owner, &mut core, &mut window),
        Err(BuildError::InvalidSurface),
    );
    config = CONFIG;
    config.window_notifier = config.core_notifier;
    assert_eq!(
        encode_1080p60(&config, &edid, &mut owner, &mut core, &mut window),
        Err(BuildError::InvalidNotifier),
    );
    config = CONFIG;
    config.trained_link = TrainedDpLink {
        rate: DpRate::Rbr,
        lanes: 1,
    };
    assert_eq!(
        encode_1080p60(&config, &edid, &mut owner, &mut core, &mut window),
        Err(BuildError::Mode(FirstModeError::InsufficientLink)),
    );
    edid[0] = 1;
    assert_eq!(
        encode_1080p60(&CONFIG, &edid, &mut owner, &mut core, &mut window),
        Err(BuildError::Mode(FirstModeError::InvalidEdid)),
    );
    assert_eq!(owner, [0xaaaa; OWNER_DWORDS]);
    assert_eq!(core, [0xbbbb; CORE_DWORDS]);
    assert_eq!(window, [0xcccc; WINDOW_DWORDS]);
}

#[test]
fn both_fresh_dma_records_must_report_finished() {
    let mut core = [0; 4];
    let mut window = [0; 4];
    arm_notifier(&mut core).unwrap();
    arm_notifier(&mut window).unwrap();
    assert_eq!(updates_finished(&core, &window), Ok(false));

    core[0] = 0x8000_0000;
    window[0] = 0x4000_0000;
    assert_eq!(updates_finished(&core, &window), Ok(false));

    window[0] = 0xc000_0000;
    assert_eq!(
        updates_finished(&core, &window),
        Err(NotifierError::InvalidStatus)
    );
    assert_eq!(
        updates_finished(&core, &window[..3]),
        Err(NotifierError::BufferTooShort)
    );

    window[0] = 0x8000_0000;
    assert_eq!(updates_finished(&core, &window), Ok(true));
}

#[test]
fn indexed_methods_and_interlocks_match_open_header_formulas() {
    // Compare an independent projection of the parameterized class macros.
    let mut owner = [0; OWNER_DWORDS];
    let mut core = [0; CORE_DWORDS];
    let mut window = [0; WINDOW_DWORDS];
    let edid = edid_1080p60(0x1e);
    for head in 0..4u8 {
        for sor in 0..8u8 {
            for index in 0..32u8 {
                let config = FirstModeset {
                    route: Route {
                        head,
                        sor,
                        window: index,
                        ..CONFIG.route
                    },
                    ..CONFIG
                };
                assert_eq!(
                    encode_1080p60(&config, &edid, &mut owner, &mut core, &mut window),
                    Ok(OWNER_DWORDS),
                );
                let packet = |method| (1 << 18) + method;
                let head_offset = u32::from(head) * 0x400;
                let window_offset = u32::from(index) * 0x80;
                let window_mask = 1u32 << index;
                // clc67d.h:299–316,351–364,468–483,489,504,735,185–189.
                assert_eq!(
                    &owner[..2],
                    &[packet(0x1000 + window_offset), u32::from(head)]
                );
                assert_eq!(
                    &core[..2],
                    &[packet(0x0300 + u32::from(sor) * 0x20), 0x800 | (1 << head)]
                );
                assert_eq!(core[2], packet(0x2020 + head_offset));
                assert_eq!(core[4], packet(0x2004 + head_offset));
                assert_eq!(core[52], packet(0x1004 + window_offset));
                assert_eq!(core[54], packet(0x100c + window_offset));
                assert_eq!(core[56], packet(0x1010 + window_offset));
                assert_eq!(
                    &core[CORE_DWORDS - 4..][..2],
                    &[packet(0x021c), window_mask]
                );
                // clc67e.h:324–327,356–360.
                assert_eq!(
                    &window[WINDOW_DWORDS - 6..][..4],
                    &[packet(0x0370), 1, packet(0x0374), window_mask],
                );
            }
        }
    }
}
