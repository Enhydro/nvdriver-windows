use super::*;

fn caps() -> MpoCaps {
    MpoCaps {
        max_planes: 4,
        max_upscale_num: 4,
        max_upscale_den: 1,
        max_downscale_num: 4,
        max_downscale_den: 1,
        max_pixel_clock_khz: 1_000_000,
        max_scanout_bits_per_second: 100_000_000_000,
        max_dirty_rects: 4,
        vrr: Some(VrrRange {
            min_refresh_millihz: 40_000,
            max_refresh_millihz: 144_000,
        }),
        allow_ordered_overlap: true,
        supported_formats: 0x3f,
        supported_rotations: 0x0f,
        hdr_supported: true,
        max_sdr_white_level_nits: 500,
    }
}

fn timing() -> DisplayTiming {
    DisplayTiming {
        width: 1920,
        height: 1080,
        refresh_millihz: 60_000,
        pixel_clock_khz: 148_500,
    }
}

fn sdr() -> Colorimetry {
    Colorimetry {
        color_space: ColorSpace::Bt709,
        eotf: Eotf::Sdr,
        sdr_white_level_nits: 203,
        hdr_metadata: None,
    }
}

fn primary() -> Plane {
    Plane {
        kind: PlaneKind::Primary,
        surface_id: 1,
        source: Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        },
        destination: Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        },
        format: PixelFormat::Xrgb8888,
        rotation: Rotation::Identity,
        z_order: 0,
        colorimetry: sdr(),
        enabled: true,
    }
}

fn state() -> DisplayState {
    DisplayState {
        timing: timing(),
        colorimetry: sdr(),
        vrr_enabled: false,
    }
}

#[test]
fn validates_primary_and_clips_destination_to_head() {
    let mut plane = primary();
    plane.destination.x = -100;
    plane.destination.width = 2020;
    let result = check_mpo3_support(&[plane], timing(), caps()).expect("valid clipped primary");
    let clipped = result.planes[0].expect("one plane").clipped_destination;
    assert_eq!(
        clipped,
        Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080
        }
    );
}

#[test]
fn rejects_plane_count_limits_and_bad_caps() {
    assert_eq!(
        check_mpo3_support(&[], timing(), caps()),
        Err(MpoError::NoPlanes)
    );
    let mut limited = caps();
    limited.max_planes = 1;
    let planes = [
        primary(),
        Plane {
            z_order: 1,
            surface_id: 2,
            ..primary()
        },
    ];
    assert_eq!(
        check_mpo3_support(&planes, timing(), limited),
        Err(MpoError::TooManyPlanes)
    );
    let mut invalid = caps();
    invalid.max_upscale_den = 0;
    assert_eq!(
        check_mpo3_support(&[primary()], timing(), invalid),
        Err(MpoError::InvalidCaps)
    );
}

#[test]
fn validates_pixel_clock_format_rotation_and_scale() {
    let mut mode = timing();
    mode.pixel_clock_khz = 1_000_001;
    assert_eq!(
        check_mpo3_support(&[primary()], mode, caps()),
        Err(MpoError::PixelClockExceeded)
    );

    let mut unsupported = caps();
    unsupported.supported_formats = 0x3e;
    assert_eq!(
        check_mpo3_support(&[primary()], timing(), unsupported),
        Err(MpoError::UnsupportedFormat)
    );

    let mut plane = primary();
    plane.rotation = Rotation::Rotate90;
    let mut rotations = caps();
    rotations.supported_rotations = 1;
    assert_eq!(
        check_mpo3_support(&[plane], timing(), rotations),
        Err(MpoError::UnsupportedRotation)
    );

    plane = primary();
    plane.destination.width = 10_000;
    assert_eq!(
        check_mpo3_support(&[plane], timing(), caps()),
        Err(MpoError::UnsupportedScale)
    );
}

#[test]
fn rejects_bad_source_rectangles_and_fully_clipped_destinations() {
    let mut plane = primary();
    plane.source.x = -1;
    assert_eq!(
        check_mpo3_support(&[plane], timing(), caps()),
        Err(MpoError::InvalidRectangle)
    );
    assert_eq!(
        check_mpo3_support(
            &[primary()],
            DisplayTiming {
                refresh_millihz: 0,
                ..timing()
            },
            caps()
        ),
        Err(MpoError::InvalidTiming)
    );
    plane = primary();
    plane.source.width = 1921;
    assert_eq!(
        check_mpo3_support(&[plane], timing(), caps()),
        Err(MpoError::SourceOutsideSurface)
    );
    plane = primary();
    plane.destination.x = 2000;
    assert_eq!(
        check_mpo3_support(&[plane], timing(), caps()),
        Err(MpoError::DestinationClippedAway)
    );
    plane = primary();
    plane.destination.width = 0;
    assert_eq!(
        check_mpo3_support(&[plane], timing(), caps()),
        Err(MpoError::InvalidRectangle)
    );
}

#[test]
fn checks_overlap_and_unique_z_order() {
    let mut overlay = primary();
    overlay.kind = PlaneKind::Overlay;
    overlay.surface_id = 2;
    overlay.z_order = 1;
    overlay.source = Rect {
        x: 0,
        y: 0,
        width: 400,
        height: 300,
    };
    overlay.destination = Rect {
        x: 100,
        y: 100,
        width: 400,
        height: 300,
    };
    let planes = [primary(), overlay];
    let mut strict = caps();
    strict.allow_ordered_overlap = false;
    assert_eq!(
        check_mpo3_support(&planes, timing(), strict),
        Err(MpoError::OverlappingPlanes)
    );
    assert!(check_mpo3_support(&planes, timing(), caps()).is_ok());
    overlay.z_order = 0;
    assert_eq!(
        check_mpo3_support(&[primary(), overlay], timing(), caps()),
        Err(MpoError::DuplicateZOrder)
    );
}

#[test]
fn enforces_aggregate_scanout_bandwidth() {
    let mut low = caps();
    low.max_scanout_bits_per_second = 1;
    assert_eq!(
        check_mpo3_support(&[primary()], timing(), low),
        Err(MpoError::BandwidthExceeded)
    );
}

#[test]
fn validates_sdr_hdr_and_target_adjusted_colorimetry() {
    assert!(validate_target_adjusted_colorimetry(
        TargetAdjustedColorimetry {
            colorimetry: sdr(),
            bits_per_component: 8
        },
        PixelFormat::Xrgb8888,
        caps(),
    )
    .is_ok());
    let mut bad = sdr();
    bad.hdr_metadata = Some(HdrMetadata {
        max_mastering_luminance_nits: 1000,
        min_mastering_luminance_millinits: 1,
        max_content_light_level_nits: 1000,
        max_frame_average_light_level_nits: 400,
    });
    assert_eq!(
        validate_target_adjusted_colorimetry(
            TargetAdjustedColorimetry {
                colorimetry: bad,
                bits_per_component: 8
            },
            PixelFormat::Xrgb8888,
            caps(),
        ),
        Err(MpoError::InvalidColorimetry)
    );

    let mut hdr = Colorimetry {
        color_space: ColorSpace::Bt2020,
        eotf: Eotf::Pq,
        sdr_white_level_nits: 203,
        hdr_metadata: Some(HdrMetadata {
            max_mastering_luminance_nits: 1000,
            min_mastering_luminance_millinits: 1,
            max_content_light_level_nits: 1000,
            max_frame_average_light_level_nits: 400,
        }),
    };
    assert!(validate_target_adjusted_colorimetry(
        TargetAdjustedColorimetry {
            colorimetry: hdr,
            bits_per_component: 10
        },
        PixelFormat::Rgba1010102,
        caps(),
    )
    .is_ok());
    hdr.hdr_metadata = None;
    assert_eq!(
        validate_target_adjusted_colorimetry(
            TargetAdjustedColorimetry {
                colorimetry: hdr,
                bits_per_component: 10
            },
            PixelFormat::Rgba1010102,
            caps(),
        ),
        Err(MpoError::InvalidHdrMetadata)
    );

    hdr.hdr_metadata = Some(HdrMetadata {
        max_mastering_luminance_nits: 1000,
        min_mastering_luminance_millinits: 1,
        max_content_light_level_nits: 1000,
        max_frame_average_light_level_nits: 400,
    });
    hdr.eotf = Eotf::Hlg;
    assert!(validate_target_adjusted_colorimetry(
        TargetAdjustedColorimetry {
            colorimetry: hdr,
            bits_per_component: 10
        },
        PixelFormat::Rgba1010102,
        caps(),
    )
    .is_ok());
    hdr.color_space = ColorSpace::Bt709;
    assert_eq!(
        validate_target_adjusted_colorimetry(
            TargetAdjustedColorimetry {
                colorimetry: hdr,
                bits_per_component: 10
            },
            PixelFormat::Rgba1010102,
            caps(),
        ),
        Err(MpoError::InvalidColorimetry)
    );
    assert_eq!(
        validate_target_adjusted_colorimetry(
            TargetAdjustedColorimetry {
                colorimetry: hdr,
                bits_per_component: 9
            },
            PixelFormat::Rgba1010102,
            caps(),
        ),
        Err(MpoError::InvalidColorimetry)
    );

    let mut no_hdr = caps();
    no_hdr.hdr_supported = false;
    hdr.hdr_metadata = Some(HdrMetadata {
        max_mastering_luminance_nits: 1000,
        min_mastering_luminance_millinits: 1,
        max_content_light_level_nits: 1000,
        max_frame_average_light_level_nits: 400,
    });
    assert_eq!(
        validate_target_adjusted_colorimetry(
            TargetAdjustedColorimetry {
                colorimetry: hdr,
                bits_per_component: 10
            },
            PixelFormat::Rgba1010102,
            no_hdr,
        ),
        Err(MpoError::InvalidColorimetry)
    );

    let mut bad_white = sdr();
    bad_white.sdr_white_level_nits = 501;
    assert_eq!(
        validate_target_adjusted_colorimetry(
            TargetAdjustedColorimetry {
                colorimetry: bad_white,
                bits_per_component: 8
            },
            PixelFormat::Xrgb8888,
            caps(),
        ),
        Err(MpoError::InvalidSdrWhiteLevel)
    );
}

#[test]
fn validates_vrr_bounds_and_clamps_frame_times() {
    let range = VrrRange {
        min_refresh_millihz: 40_000,
        max_refresh_millihz: 144_000,
    };
    assert_eq!(range.clamp_frame_time_us(1), Ok(6_945));
    assert_eq!(range.clamp_frame_time_us(50_000), Ok(25_000));
    assert_eq!(
        range.clamp_frame_time_us(0),
        Err(MpoError::InvalidFrameTime)
    );
    assert_eq!(
        VrrRange {
            min_refresh_millihz: 0,
            max_refresh_millihz: 100_000
        }
        .validate(),
        Err(MpoError::InvalidVrrRange)
    );
    assert_eq!(
        VrrRange {
            min_refresh_millihz: 200_000,
            max_refresh_millihz: 100_000
        }
        .validate(),
        Err(MpoError::InvalidVrrRange)
    );
    assert_eq!(
        VrrRange {
            min_refresh_millihz: 1,
            max_refresh_millihz: 540_001
        }
        .validate(),
        Err(MpoError::InvalidVrrRange)
    );
}

#[test]
fn plans_dirty_rects_sync_modeset_and_vrr() {
    let mut dirty = [Rect {
        x: 1,
        y: 2,
        width: 10,
        height: 12,
    }; 5];
    let plan = build_mpo_flip_plan(MpoFlipRequest {
        planes: &[primary()],
        timing: timing(),
        caps: caps(),
        dirty_rects: &dirty[..1],
        sync: FlipSync::VSync,
        current: state(),
        next: state(),
        requested_frame_time_us: Some(50_000),
    })
    .expect("valid flip");
    assert_eq!(plan.frame_time_us, Some(25_000));
    assert_eq!(plan.transition, Transition::Seamless);
    assert_eq!(plan.dirty_rects.len, 1);

    dirty[0].width = 0;
    assert_eq!(
        build_mpo_flip_plan(MpoFlipRequest {
            planes: &[primary()],
            timing: timing(),
            caps: caps(),
            dirty_rects: &dirty[..1],
            sync: FlipSync::VSync,
            current: state(),
            next: state(),
            requested_frame_time_us: None,
        }),
        Err(MpoError::InvalidRectangle)
    );
    let too_many = [Rect {
        x: 0,
        y: 0,
        width: 1,
        height: 1,
    }; 5];
    assert_eq!(
        build_mpo_flip_plan(MpoFlipRequest {
            planes: &[primary()],
            timing: timing(),
            caps: caps(),
            dirty_rects: &too_many,
            sync: FlipSync::VSync,
            current: state(),
            next: state(),
            requested_frame_time_us: None,
        }),
        Err(MpoError::TooManyDirtyRects)
    );
    assert_eq!(
        build_mpo_flip_plan(MpoFlipRequest {
            planes: &[primary()],
            timing: timing(),
            caps: caps(),
            dirty_rects: &[],
            sync: FlipSync::Immediate,
            current: state(),
            next: DisplayState {
                vrr_enabled: true,
                ..state()
            },
            requested_frame_time_us: None,
        }),
        Err(MpoError::ModesetRequired)
    );

    let mut no_vrr = caps();
    no_vrr.vrr = None;
    assert_eq!(
        build_mpo_flip_plan(MpoFlipRequest {
            planes: &[primary()],
            timing: timing(),
            caps: no_vrr,
            dirty_rects: &[],
            sync: FlipSync::VSync,
            current: state(),
            next: state(),
            requested_frame_time_us: Some(16_000),
        }),
        Err(MpoError::InvalidVrrRange)
    );
}

#[test]
fn transition_requires_modeset_when_timing_color_or_vrr_changes() {
    let base = state();
    assert_eq!(classify_transition(base, base), Transition::Seamless);
    assert_eq!(
        classify_transition(
            base,
            DisplayState {
                timing: DisplayTiming {
                    width: 1280,
                    ..base.timing
                },
                ..base
            }
        ),
        Transition::ModesetRequired
    );
    assert_eq!(
        classify_transition(
            base,
            DisplayState {
                colorimetry: Colorimetry {
                    eotf: Eotf::Pq,
                    color_space: ColorSpace::Bt2020,
                    hdr_metadata: Some(HdrMetadata {
                        max_mastering_luminance_nits: 1000,
                        min_mastering_luminance_millinits: 1,
                        max_content_light_level_nits: 1000,
                        max_frame_average_light_level_nits: 400,
                    }),
                    ..sdr()
                },
                ..base
            }
        ),
        Transition::ModesetRequired
    );
    assert_eq!(
        classify_transition(
            base,
            DisplayState {
                vrr_enabled: true,
                ..base
            }
        ),
        Transition::ModesetRequired
    );
}

#[test]
fn requires_exactly_one_primary_plane() {
    let mut overlay = primary();
    overlay.kind = PlaneKind::Overlay;
    overlay.surface_id = 2;
    assert_eq!(
        check_mpo3_support(&[overlay], timing(), caps()),
        Err(MpoError::MissingPrimary)
    );
    let second = Plane {
        surface_id: 2,
        z_order: 1,
        ..primary()
    };
    assert_eq!(
        check_mpo3_support(&[primary(), second], timing(), caps()),
        Err(MpoError::MultiplePrimary)
    );
}

/// C2 pure part (MPO/HDR/VRR wiring spec §4/§7-C2): the deny-all CheckMPO3
/// decision refuses even a configuration `check_mpo3_support` accepts.
/// Assertions are against literals, not `CHECK_MPO3_DENY_ALL`, so flipping
/// the production constant cannot make this test vacuously pass.
#[test]
fn check_mpo3_deny_all_denies_even_valid_single_primary() {
    assert!(check_mpo3_support(&[primary()], timing(), caps()).is_ok());
    let decision = check_mpo3_deny_all(&[primary()], timing(), caps());
    assert!(!decision.supported);
    assert!(decision.return_info_zeroed);
    let deny_all = CHECK_MPO3_DENY_ALL;
    assert!(!deny_all.supported);
    assert!(deny_all.return_info_zeroed);
}

/// C2 pure part: deny-all is total over malformed and HDR-shaped inputs —
/// empty, oversized, overlapping/duplicate-z, PQ/HDR, and invalid
/// timing/caps requests all receive the same literal refusal. No input
/// may raise `supported`, and no probing side-effect exists to observe.
#[test]
fn check_mpo3_deny_all_denies_every_input_shape() {
    let mut overlay = primary();
    overlay.kind = PlaneKind::Overlay;
    overlay.surface_id = 2;
    overlay.z_order = 1;

    let mut hdr = primary();
    hdr.format = PixelFormat::Rgba1010102;
    hdr.colorimetry = Colorimetry {
        color_space: ColorSpace::Bt2020,
        eotf: Eotf::Pq,
        sdr_white_level_nits: 203,
        hdr_metadata: Some(HdrMetadata {
            max_mastering_luminance_nits: 1000,
            min_mastering_luminance_millinits: 1,
            max_content_light_level_nits: 1000,
            max_frame_average_light_level_nits: 400,
        }),
    };

    let empty: [Plane; 0] = [];
    let oversized = [primary(), overlay, overlay, overlay, overlay];
    let pair = [primary(), overlay];
    let hdr_only = [hdr];
    let single = [primary()];
    let zero_timing = DisplayTiming {
        width: 0,
        height: 0,
        refresh_millihz: 0,
        pixel_clock_khz: 0,
    };
    let zero_caps = MpoCaps {
        max_planes: 0,
        ..caps()
    };
    let cases = [
        (&empty[..], timing(), caps()),
        (&oversized[..], timing(), caps()),
        (&pair[..], timing(), caps()),
        (&hdr_only[..], timing(), caps()),
        (&single[..], zero_timing, caps()),
        (&single[..], timing(), zero_caps),
    ];
    for (planes, mode, plane_caps) in cases {
        let decision = check_mpo3_deny_all(planes, mode, plane_caps);
        assert!(!decision.supported);
        assert!(decision.return_info_zeroed);
    }
}
