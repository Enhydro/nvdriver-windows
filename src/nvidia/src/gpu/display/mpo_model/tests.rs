use super::*;
use crate::gpu::video_processor_model::EvoScaleBounds;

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
fn flip_duration_edges_zero_general_and_vrr() {
    // Range 40..144 Hz: shortest = floor(10^10 / 144_000) = 69_444
    // (100-ns units), longest = 10^10 / 40_000 = 250_000 exactly.
    let range = VrrRange {
        min_refresh_millihz: 40_000,
        max_refresh_millihz: 144_000,
    };
    // Zero is rejected by the explicit-duration validator (it is the
    // Learn "default mode rate" sentinel); classify maps it instead.
    assert_eq!(
        validate_flip_duration_100ns(0, None),
        Err(MpoError::InvalidFrameTime)
    );
    assert_eq!(
        validate_flip_duration_100ns(0, Some(range)),
        Err(MpoError::InvalidFrameTime)
    );
    assert_eq!(
        classify_flip_duration_100ns(0, None),
        Ok(FlipDuration::DefaultRate)
    );
    assert_eq!(
        classify_flip_duration_100ns(0, Some(range)),
        Ok(FlipDuration::DefaultRate)
    );
    // VRR-range bounds (only applied because a range was supplied).
    assert_eq!(validate_flip_duration_100ns(69_444, Some(range)), Ok(6_945));
    assert_eq!(
        validate_flip_duration_100ns(69_443, Some(range)),
        Err(MpoError::FlipDurationOutOfRange)
    );
    assert_eq!(
        validate_flip_duration_100ns(250_000, Some(range)),
        Ok(25_000)
    );
    assert_eq!(
        validate_flip_duration_100ns(250_001, Some(range)),
        Err(MpoError::FlipDurationOutOfRange)
    );
    assert_eq!(
        validate_flip_duration_100ns(1, Some(range)),
        Err(MpoError::FlipDurationOutOfRange)
    );
    // General (non-VRR) flips: no range supplied, so the same values
    // are accepted — Duration is not a VRR-only signal [A].
    assert_eq!(validate_flip_duration_100ns(1, None), Ok(1));
    assert_eq!(validate_flip_duration_100ns(166_667, None), Ok(16_667));
    assert_eq!(
        validate_flip_duration_100ns(166_667, Some(range)),
        Ok(16_667)
    );
    assert_eq!(
        classify_flip_duration_100ns(166_667, None),
        Ok(FlipDuration::ExplicitUs(16_667))
    );
    // Method form delegates to the free function with its own range.
    assert_eq!(range.validate_flip_duration_100ns(69_444), Ok(6_945));
    assert_eq!(
        range.validate_flip_duration_100ns(250_001),
        Err(MpoError::FlipDurationOutOfRange)
    );
    // Overflow: microsecond conversion must never wrap into acceptance.
    assert_eq!(
        validate_flip_duration_100ns(u64::MAX, None),
        Err(MpoError::DurationOverflow)
    );
    assert_eq!(
        validate_flip_duration_100ns(u64::MAX - 5, None),
        Err(MpoError::DurationOverflow)
    );
    assert_eq!(
        validate_flip_duration_100ns(42_949_672_950, None),
        Ok(u32::MAX)
    );
    assert_eq!(
        validate_flip_duration_100ns(42_949_672_951, None),
        Err(MpoError::DurationOverflow)
    );
    // Invalid ranges are rejected (after zero/overflow) when supplied.
    for bad in [
        VrrRange {
            min_refresh_millihz: 0,
            max_refresh_millihz: 100_000,
        },
        VrrRange {
            min_refresh_millihz: 200_000,
            max_refresh_millihz: 100_000,
        },
        VrrRange {
            min_refresh_millihz: 1,
            max_refresh_millihz: 540_001,
        },
    ] {
        assert_eq!(
            validate_flip_duration_100ns(100_000, Some(bad)),
            Err(MpoError::InvalidVrrRange)
        );
    }
}

#[test]
fn flip_duration_vrr_head_state_adapter() {
    use crate::gpu::display::vrr_gsync::VrrHeadState;
    use nv_win_abi::NvStatus;

    let mut head = VrrHeadState::new();
    // Never configured: not a VRR-enabled target, no default fallback.
    assert_eq!(
        head.validate_flip_duration_100ns(166_667),
        Err(MpoError::InvalidVrrRange)
    );
    assert_eq!(head.configure(0, 144, None), NvStatus::INVALID_ARGUMENT);
    assert_eq!(
        head.validate_flip_duration_100ns(166_667),
        Err(MpoError::InvalidVrrRange)
    );
    assert_eq!(head.configure(40, 144, None), NvStatus::OK);
    assert_eq!(head.validate_flip_duration_100ns(69_444), Ok(6_945));
    assert_eq!(
        head.validate_flip_duration_100ns(250_001),
        Err(MpoError::FlipDurationOutOfRange)
    );
    assert_eq!(
        head.validate_flip_duration_100ns(0),
        Err(MpoError::InvalidFrameTime)
    );
}

/// Deterministic xorshift64 (no RNG crate; `no_std` core).
struct XorShift64(u64);

impl XorShift64 {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }
}

#[test]
fn flip_duration_property_never_panics_and_matches_oracle() {
    // Independent oracle, recomputed with u128/rational arithmetic:
    // zero -> InvalidFrameTime; ceil-to-us overflows u32 ->
    // DurationOverflow; supplied range invalid -> InvalidVrrRange;
    // supplied range bounds are floor(10^10/max) ..= ceil(10^10/min)
    // in 100-ns units; no range -> no bounds check.
    let mut rng = XorShift64(0x9E37_79B9_7F4A_7C15);
    for _ in 0..20_000 {
        let min_millihz = 1 + rng.below(200_000);
        let max_millihz = min_millihz + rng.below(540_001 - min_millihz);
        let valid_range = VrrRange {
            min_refresh_millihz: u32::try_from(min_millihz).expect("bounded"),
            max_refresh_millihz: u32::try_from(max_millihz).expect("bounded"),
        };
        let range = match rng.below(4) {
            0 => None,
            1 => Some(valid_range),
            2 => Some(VrrRange {
                min_refresh_millihz: u32::try_from(rng.below(600_000)).expect("bounded"),
                max_refresh_millihz: u32::try_from(rng.below(600_000)).expect("bounded"),
            }),
            _ => Some(VrrRange {
                min_refresh_millihz: 40_000,
                max_refresh_millihz: 144_000,
            }),
        };
        let duration_100ns = match rng.below(6) {
            0 => rng.below(400_000),
            1 => {
                let lo = 10_000_000_000u64 / u64::from(valid_range.max_refresh_millihz);
                let hi = (10_000_000_000u64 + u64::from(valid_range.min_refresh_millihz) - 1)
                    / u64::from(valid_range.min_refresh_millihz);
                let base = if rng.below(2) == 0 { lo } else { hi };
                base.saturating_add(rng.below(7))
                    .saturating_sub(rng.below(7))
            }
            2 => 42_949_672_950u64
                .saturating_add(rng.below(21))
                .saturating_sub(rng.below(21)),
            3 => rng.next_u64(),
            4 => u64::MAX - rng.below(20),
            _ => rng.below(20),
        };
        let ceil_us = u128::from(duration_100ns).div_ceil(10);
        let expected: Result<u32, MpoError> = if duration_100ns == 0 {
            Err(MpoError::InvalidFrameTime)
        } else if ceil_us > u128::from(u32::MAX) {
            Err(MpoError::DurationOverflow)
        } else {
            match range {
                None => Ok(u32::try_from(ceil_us).expect("fits")),
                Some(r) => {
                    if r.min_refresh_millihz == 0
                        || r.max_refresh_millihz < r.min_refresh_millihz
                        || r.max_refresh_millihz > 540_000
                    {
                        Err(MpoError::InvalidVrrRange)
                    } else {
                        let lo = 10_000_000_000u64 / u64::from(r.max_refresh_millihz);
                        let hi = (10_000_000_000u64 + u64::from(r.min_refresh_millihz) - 1)
                            / u64::from(r.min_refresh_millihz);
                        if duration_100ns < lo || duration_100ns > hi {
                            Err(MpoError::FlipDurationOutOfRange)
                        } else {
                            Ok(u32::try_from(ceil_us).expect("fits"))
                        }
                    }
                }
            }
        };
        let got = validate_flip_duration_100ns(duration_100ns, range);
        assert_eq!(got, expected, "duration={duration_100ns} range={range:?}");
        if let Ok(us) = got {
            // Ceiling conversion never understates the request.
            assert!(u64::from(us) * 10 >= duration_100ns);
            assert!(duration_100ns > (u64::from(us) - 1) * 10);
        }
        let classified = classify_flip_duration_100ns(duration_100ns, range);
        if duration_100ns == 0 {
            assert_eq!(classified, Ok(FlipDuration::DefaultRate));
        } else {
            assert_eq!(classified, expected.map(FlipDuration::ExplicitUs));
        }
    }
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

#[test]
fn derive_mpo_scale_caps_none_is_deny_all_zero() {
    let derived = derive_mpo_scale_caps(None);
    assert_eq!(derived, MpoCaps::ZERO);
    assert_eq!(derived.max_planes, 0);
    assert_eq!(derived.max_upscale_num, 0);
    assert_eq!(derived.max_upscale_den, 0);
    assert_eq!(derived.max_downscale_num, 0);
    assert_eq!(derived.max_downscale_den, 0);
    assert_eq!(derived.max_pixel_clock_khz, 0);
    assert_eq!(derived.max_scanout_bits_per_second, 0);
    assert_eq!(derived.max_dirty_rects, 0);
    assert_eq!(derived.vrr, None);
    assert!(!derived.allow_ordered_overlap);
    assert_eq!(derived.supported_formats, 0);
    assert_eq!(derived.supported_rotations, 0);
    assert!(!derived.hdr_supported);
    assert_eq!(derived.max_sdr_white_level_nits, 0);
    // Deny-all caps remain invalid for check_mpo3_support: no allow path.
    assert_eq!(validate_caps(derived), Err(MpoError::InvalidCaps));
    assert_eq!(
        check_mpo3_deny_all(&[primary()], timing(), caps()),
        CHECK_MPO3_DENY_ALL
    );
}

#[test]
fn derive_mpo_scale_caps_propagates_only_measured_scale_fields() {
    let measured = EvoScaleBounds {
        max_upscale_num: 2,
        max_upscale_den: 1,
        max_downscale_num: 4,
        max_downscale_den: 1,
    };
    let derived = derive_mpo_scale_caps(Some(measured));
    assert_eq!(
        derived,
        MpoCaps {
            max_upscale_num: 2,
            max_upscale_den: 1,
            max_downscale_num: 4,
            max_downscale_den: 1,
            ..MpoCaps::ZERO
        }
    );
    // Boundary u8::MAX is accepted; any zero or >u8::MAX fails closed.
    let max_u8 = EvoScaleBounds {
        max_upscale_num: 255,
        max_upscale_den: 255,
        max_downscale_num: 255,
        max_downscale_den: 255,
    };
    assert_eq!(
        derive_mpo_scale_caps(Some(max_u8)),
        MpoCaps {
            max_upscale_num: 255,
            max_upscale_den: 255,
            max_downscale_num: 255,
            max_downscale_den: 255,
            ..MpoCaps::ZERO
        }
    );
    let zero_den_up = EvoScaleBounds {
        max_upscale_den: 0,
        ..measured
    };
    assert_eq!(derive_mpo_scale_caps(Some(zero_den_up)), MpoCaps::ZERO);
    let zero_den_down = EvoScaleBounds {
        max_downscale_den: 0,
        ..measured
    };
    assert_eq!(derive_mpo_scale_caps(Some(zero_den_down)), MpoCaps::ZERO);
    let zero_num = EvoScaleBounds {
        max_upscale_num: 0,
        ..measured
    };
    assert_eq!(derive_mpo_scale_caps(Some(zero_num)), MpoCaps::ZERO);
    let too_big = EvoScaleBounds {
        max_upscale_num: 256,
        ..measured
    };
    assert_eq!(derive_mpo_scale_caps(Some(too_big)), MpoCaps::ZERO);
}
