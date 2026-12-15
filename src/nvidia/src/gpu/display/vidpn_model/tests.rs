//! Tests for `vidpn_model` (hand-built `[A]` vectors, no VM/H).
use super::super::edid as edid_mod;
use super::*;

fn fix_sum(block: &mut [u8]) {
    let mut sum: u32 = 0;
    let mut i = 0;
    while i < 127 {
        sum = sum.wrapping_add(block[i] as u32);
        i += 1;
    }
    block[127] = (256 - (sum & 0xff)) as u8;
}

fn base_1080p60() -> [u8; 128] {
    // [A] Hand-built 1080p60 base from the EDID 1.4 layout.
    let mut b = [0u8; 128];
    b[0..8].copy_from_slice(&edid_mod::EDID_HEADER_MAGIC);
    b[18] = 1;
    b[19] = 4;
    b[20] = 0xa5;
    b[35] = 0x21;
    b[38] = 0xd1;
    b[39] = 0xc0;
    let pclk: u16 = 14850;
    let off = 54;
    b[off] = (pclk & 0xff) as u8;
    b[off + 1] = (pclk >> 8) as u8;
    b[off + 2] = 0x80;
    b[off + 3] = 0x18;
    b[off + 4] = 0x71;
    b[off + 5] = 0x38;
    b[off + 6] = 0x2d;
    b[off + 7] = 0x40;
    b[off + 8] = 0x58;
    b[off + 9] = 0x2c;
    b[off + 10] = 0x45;
    b[off + 17] = 0x06; // VESA DTD byte 17: progressive, +hsync, +vsync
    b[126] = 1;
    fix_sum(&mut b);
    b
}

fn cta_4k60() -> [u8; 128] {
    // [A] Hand-built CTA block with native VIC 97 (3840x2160p60).
    let mut b = [0u8; 128];
    b[0] = 0x02;
    b[1] = 3;
    b[2] = 6;
    b[4] = (2 << 5) | 1;
    b[5] = 0x80 | 97;
    fix_sum(&mut b);
    b
}

fn inputs() -> RecommendInputs {
    RecommendInputs {
        topology_present: true,
        interface_present: true,
        want_source: SOURCE_ID_0,
        want_target: TARGET_ID_0,
        timing_target: TARGET_ID_0,
        timing_input_flags: 0x03,
        allow_firmware_compat: true,
        edid_present: true,
    }
}

struct StubBudget {
    max_t: usize,
    max_m: usize,
}

impl ModeBudget for StubBudget {
    fn max_source_modes(&self) -> usize {
        8
    }
    fn max_target_modes(&self) -> usize {
        self.max_t
    }
    fn max_monitor_modes(&self) -> usize {
        self.max_m
    }
}

#[test]
fn monitor_1080p60_plan() {
    let raw = base_1080p60();
    let base = edid_mod::parse_base_block(&raw).unwrap();
    let (plan, modes) =
        recommend_functional_vidpn(&Unlimited, &inputs(), Some(&base), None).unwrap();
    assert!(modes.len() >= 3);
    assert_eq!(plan.supplemental_modes, 0);
    assert_eq!((plan.preferred_w, plan.preferred_h), (1920, 1080));
    // Ordered ops: child policy first, timing echo present, path set.
    assert_eq!(
        plan.ops[0],
        Some(PlanOp::RecordChildPolicy {
            always_connected: true
        })
    );
    assert!(child_policy_always_connected());
    assert_eq!(plan.ops[1], Some(decode_timing_request(0x100, 0x03)));
}

#[test]
fn monitor_4k60_with_1080p_fallback() {
    let raw = base_1080p60();
    let base = edid_mod::parse_base_block(&raw).unwrap();
    let ext = cta_4k60();
    let cta = edid_mod::parse_cta_block(&ext).unwrap();
    let (plan, modes) =
        recommend_functional_vidpn(&Unlimited, &inputs(), Some(&base), Some(&cta)).unwrap();
    let has_4k = (0..modes.len())
        .any(|i| matches!(modes.get(i), Some(m) if m.width == 3840 && m.height == 2160));
    let has_1080 = (0..modes.len())
        .any(|i| matches!(modes.get(i), Some(m) if m.width == 1920 && m.height == 1080));
    assert!(has_4k);
    assert!(has_1080);
    assert_eq!(plan.supplemental_modes, 0);
}

#[test]
fn edidless_default_set() {
    let inp = RecommendInputs {
        edid_present: false,
        ..inputs()
    };
    let (plan, modes) = recommend_functional_vidpn(&Unlimited, &inp, None, None).unwrap();
    assert_eq!(modes.len(), DEFAULT_MODES.len());
    assert_eq!((plan.preferred_w, plan.preferred_h), (1280, 800));
}

#[test]
fn firmware_compat_added_when_missing() {
    let raw = base_1080p60();
    let base = edid_mod::parse_base_block(&raw).unwrap();
    let inp = RecommendInputs {
        allow_firmware_compat: true,
        ..inputs()
    };
    let (_, modes) = recommend_functional_vidpn(&Unlimited, &inp, Some(&base), None).unwrap();
    assert!((0..modes.len())
        .any(|i| { matches!(modes.get(i), Some(m) if m.width == 1280 && m.height == 800) }));
}

#[test]
fn corrupt_edid_falls_back_to_default() {
    let mut raw = base_1080p60();
    raw[127] = raw[127].wrapping_add(1);
    assert!(edid_mod::parse_base_block(&raw).is_err());
    // Caller passes None after parse failure -> default set.
    let inp = RecommendInputs {
        edid_present: false,
        ..inputs()
    };
    let (plan, _) = recommend_functional_vidpn(&Unlimited, &inp, None, None).unwrap();
    assert_eq!(plan.monitor_modes as usize, DEFAULT_MODES.len());
}

#[test]
fn descriptor_exhaustion_with_stub_budget() {
    let raw = base_1080p60();
    let base = edid_mod::parse_base_block(&raw).unwrap();
    let stub = StubBudget {
        max_t: 1,
        max_m: 64,
    };
    assert_eq!(
        recommend_functional_vidpn(&stub, &inputs(), Some(&base), None),
        Err(VidPnError::DescriptorExhausted)
    );
    // Null topology/interface are distinct strict-enum errors, not success.
    let no_topo = RecommendInputs {
        topology_present: false,
        ..inputs()
    };
    assert_eq!(
        recommend_functional_vidpn(&Unlimited, &no_topo, Some(&base), None),
        Err(VidPnError::NullTopology)
    );
    let no_if = RecommendInputs {
        interface_present: false,
        ..inputs()
    };
    assert_eq!(
        recommend_functional_vidpn(&Unlimited, &no_if, Some(&base), None),
        Err(VidPnError::NullInterface)
    );
    // Wrong endpoints are invalid topology.
    let bad_ep = RecommendInputs {
        want_target: 0x101,
        ..inputs()
    };
    assert_eq!(
        recommend_functional_vidpn(&Unlimited, &bad_ep, Some(&base), None),
        Err(VidPnError::InvalidTopology)
    );
}

#[test]
fn determinism_byte_identical() {
    let raw = base_1080p60();
    let base = edid_mod::parse_base_block(&raw).unwrap();
    let (p1, _) = recommend_functional_vidpn(&Unlimited, &inputs(), Some(&base), None).unwrap();
    let (p2, _) = recommend_functional_vidpn(&Unlimited, &inputs(), Some(&base), None).unwrap();
    assert_eq!(p1, p2);
    let mut b1 = [0u8; 512];
    let mut b2 = [0u8; 512];
    let n1 = encode_plan(&p1, &mut b1);
    let n2 = encode_plan(&p2, &mut b2);
    assert_eq!(n1, n2);
    assert_eq!(&b1[..n1], &b2[..n2]);
}

#[test]
fn topology_gate_rules() {
    assert_eq!(
        topology_support(true, 0, 0, 0x100),
        Ok(TopologyVerdict::Supported)
    );
    assert_eq!(
        topology_support(true, 1, 0, 0x100),
        Ok(TopologyVerdict::Supported)
    );
    assert_eq!(
        topology_support(true, 1, 0, 0x101),
        Ok(TopologyVerdict::InvalidTopology)
    );
    assert_eq!(
        topology_support(true, 2, 0, 0x100),
        Ok(TopologyVerdict::InvalidTopology)
    );
    assert_eq!(
        topology_support(false, 0, 0, 0x100),
        Err(VidPnError::NullTopology)
    );
}

#[test]
fn hw_capability_word_derivation() {
    // [V] G6-9: word 0 = all transforms pipeline-hardware-direct
    // (this adapter's honest steady state); each emulated bit maps
    // to exactly its documented position; Reserved input bits can
    // never leak into the word (Reserved must be 0 [D]).
    assert_eq!(vidpn_hw_capability_word(0), 0);
    assert_eq!(
        vidpn_hw_capability_word(nv_win_abi::wddm_args::VIDPN_HW_CAP_DRIVER_ROTATION),
        1 << 0
    );
    assert_eq!(
        vidpn_hw_capability_word(nv_win_abi::wddm_args::VIDPN_HW_CAP_DRIVER_SCALING),
        1 << 1
    );
    assert_eq!(
        vidpn_hw_capability_word(nv_win_abi::wddm_args::VIDPN_HW_CAP_DRIVER_CLONING),
        1 << 2
    );
    assert_eq!(
        vidpn_hw_capability_word(nv_win_abi::wddm_args::VIDPN_HW_CAP_DRIVER_COLOR_CONVERT),
        1 << 3
    );
    assert_eq!(
        vidpn_hw_capability_word(nv_win_abi::wddm_args::VIDPN_HW_CAP_DRIVER_LINKED_ADAPTER_OUTPUT),
        1 << 4
    );
    assert_eq!(
        vidpn_hw_capability_word(nv_win_abi::wddm_args::VIDPN_HW_CAP_DRIVER_REMOTE_DISPLAY),
        1 << 5
    );
    assert_eq!(vidpn_hw_capability_word(u32::MAX), 0x3f);
    assert_eq!(vidpn_hw_capability_word(0xFFFF_FFC0), 0);
}

#[test]
fn recommend_error_ordering() {
    // [A] Fix (2)+(1) precedence: NullTopology before NullInterface
    // before InvalidTopology, all before any budget/mode work.
    let raw = base_1080p60();
    let base = edid_mod::parse_base_block(&raw).unwrap();
    let both_null = RecommendInputs {
        topology_present: false,
        interface_present: false,
        want_target: 0x999,
        ..inputs()
    };
    assert_eq!(
        recommend_functional_vidpn(&Unlimited, &both_null, Some(&base), None),
        Err(VidPnError::NullTopology)
    );
    let null_if_bad_ep = RecommendInputs {
        interface_present: false,
        want_target: 0x999,
        ..inputs()
    };
    assert_eq!(
        recommend_functional_vidpn(&Unlimited, &null_if_bad_ep, Some(&base), None),
        Err(VidPnError::NullInterface)
    );
    // Bad endpoints win over a zero budget (topology checked first).
    let bad_ep = RecommendInputs {
        want_source: 1,
        ..inputs()
    };
    let zero = StubBudget { max_t: 0, max_m: 0 };
    assert_eq!(
        recommend_functional_vidpn(&zero, &bad_ep, Some(&base), None),
        Err(VidPnError::InvalidTopology)
    );
}

#[test]
fn topology_support_full_table() {
    // [A] Fix (1): null topology is an error at every path count;
    // empty and single 0->0x100 are supported; anything else is not.
    let mut paths = 0usize;
    while paths <= 3 {
        assert_eq!(
            topology_support(false, paths, SOURCE_ID_0, TARGET_ID_0),
            Err(VidPnError::NullTopology),
            "paths {paths}"
        );
        paths += 1;
    }
    assert_eq!(
        topology_support(true, 0, 9, 9),
        Ok(TopologyVerdict::Supported)
    );
    assert_eq!(
        topology_support(true, 1, SOURCE_ID_0, TARGET_ID_0),
        Ok(TopologyVerdict::Supported)
    );
    for (s, t) in [(1, TARGET_ID_0), (SOURCE_ID_0, 0x101), (1, 0x101)] {
        assert_eq!(
            topology_support(true, 1, s, t),
            Ok(TopologyVerdict::InvalidTopology),
            "{s}->{t:#x}"
        );
    }
    for paths in [2usize, 3, usize::MAX] {
        assert_eq!(
            topology_support(true, paths, SOURCE_ID_0, TARGET_ID_0),
            Ok(TopologyVerdict::InvalidTopology)
        );
    }
}

#[test]
fn budget_boundaries_fail_closed() {
    // [A] Doc rule: a budget that cannot hold the full mode list fails
    // closed (DescriptorExhausted), never a truncated success. The
    // exact-fit budget succeeds for both target and monitor sets.
    let raw = base_1080p60();
    let base = edid_mod::parse_base_block(&raw).unwrap();
    let (_, modes) = recommend_functional_vidpn(&Unlimited, &inputs(), Some(&base), None).unwrap();
    let n = modes.len();
    assert!(n >= 2);
    let exact = StubBudget { max_t: n, max_m: n };
    let (plan, _) = recommend_functional_vidpn(&exact, &inputs(), Some(&base), None).unwrap();
    assert_eq!(plan.target_modes, n as u8);
    assert_eq!(plan.monitor_modes, n as u8);
    for (max_t, max_m) in [(n - 1, n), (n, n - 1), (0, n), (n, 0), (0, 0)] {
        let stub = StubBudget { max_t, max_m };
        assert_eq!(
            recommend_functional_vidpn(&stub, &inputs(), Some(&base), None),
            Err(VidPnError::DescriptorExhausted),
            "budget t={max_t} m={max_m} of {n}"
        );
    }
}

#[test]
fn firmware_compat_toggle() {
    // [A] Fix (3): the synthetic 1280x800 mode is injected only when
    // allowed; the EDID-less default set always carries it preferred.
    let raw = base_1080p60();
    let base = edid_mod::parse_base_block(&raw).unwrap();
    let has_compat = |modes: &ModeList| {
        (0..modes.len())
            .any(|i| matches!(modes.get(i), Some(m) if m.width == 1280 && m.height == 800))
    };
    let off = RecommendInputs {
        allow_firmware_compat: false,
        ..inputs()
    };
    let (_, modes_off) = recommend_functional_vidpn(&Unlimited, &off, Some(&base), None).unwrap();
    assert!(!has_compat(&modes_off));
    let on = RecommendInputs {
        allow_firmware_compat: true,
        ..inputs()
    };
    let (_, modes_on) = recommend_functional_vidpn(&Unlimited, &on, Some(&base), None).unwrap();
    assert!(has_compat(&modes_on));
    // Default set includes 1280x800 regardless of the toggle.
    let dflt = RecommendInputs {
        edid_present: false,
        allow_firmware_compat: false,
        ..inputs()
    };
    let (plan, modes_d) = recommend_functional_vidpn(&Unlimited, &dflt, None, None).unwrap();
    assert!(has_compat(&modes_d));
    assert_eq!((plan.preferred_w, plan.preferred_h), (1280, 800));
}

#[test]
fn plan_op_order_and_counts() {
    // [A] Doc order: child policy, timing echo, topology check, source
    // set, target set, monitor set, path, visibility, no-supplemental.
    let raw = base_1080p60();
    let base = edid_mod::parse_base_block(&raw).unwrap();
    let (plan, modes) =
        recommend_functional_vidpn(&Unlimited, &inputs(), Some(&base), None).unwrap();
    assert_eq!(plan.len, 14);
    assert_eq!(
        plan.ops[0],
        Some(PlanOp::RecordChildPolicy {
            always_connected: true
        })
    );
    assert_eq!(plan.ops[1], Some(decode_timing_request(0x100, 0x03)));
    assert_eq!(
        plan.ops[2],
        Some(PlanOp::CheckTopology {
            source_id: 0,
            target_id: 0x100
        })
    );
    assert_eq!(
        plan.ops[3],
        Some(PlanOp::CreateSourceModeSet { source_id: 0 })
    );
    assert_eq!(plan.ops[4], Some(PlanOp::AddSourceModes { count: 1 }));
    assert_eq!(plan.ops[5], Some(PlanOp::PinSourceMode { index: 0 }));
    assert_eq!(
        plan.ops[6],
        Some(PlanOp::CreateTargetModeSet { target_id: 0x100 })
    );
    assert_eq!(
        plan.ops[7],
        Some(PlanOp::AddTargetModes {
            count: modes.len() as u8
        })
    );
    assert_eq!(plan.ops[8], Some(PlanOp::PinTargetMode { index: 0 }));
    assert_eq!(
        plan.ops[9],
        Some(PlanOp::CreateMonitorModeSet { target_id: 0x100 })
    );
    assert_eq!(
        plan.ops[10],
        Some(PlanOp::AddMonitorModes {
            count: modes.len() as u8
        })
    );
    assert_eq!(
        plan.ops[11],
        Some(PlanOp::SetPath {
            source_id: 0,
            target_id: 0x100
        })
    );
    assert_eq!(plan.ops[12], Some(PlanOp::SetVisibility { visible: true }));
    assert_eq!(plan.ops[13], Some(PlanOp::RecordNoSupplemental));
    assert_eq!(plan.supplemental_modes, 0);
    assert_eq!(plan.target_modes, modes.len() as u8);
    assert_eq!(plan.monitor_modes, modes.len() as u8);
    // Preferred is the first DTD (1920x1080) per the doc pinning rule.
    assert_eq!(
        (plan.preferred_w, plan.preferred_h),
        (
            modes.preferred().unwrap().width,
            modes.preferred().unwrap().height
        )
    );
}

#[test]
fn timing_echo_is_opaque() {
    // [A] Fix (5): input flags travel opaquely, extremes included.
    assert_eq!(
        decode_timing_request(0x100, u32::MAX),
        PlanOp::RecordTimingRequest {
            target_id: 0x100,
            input_flags: u32::MAX
        }
    );
    let raw = base_1080p60();
    let base = edid_mod::parse_base_block(&raw).unwrap();
    let inp = RecommendInputs {
        timing_input_flags: 0xdead_beef,
        ..inputs()
    };
    let (plan, _) = recommend_functional_vidpn(&Unlimited, &inp, Some(&base), None).unwrap();
    assert_eq!(
        plan.ops[1],
        Some(PlanOp::RecordTimingRequest {
            target_id: 0x100,
            input_flags: 0xdead_beef
        })
    );
}

#[test]
fn plan_push_overflow_boundary() {
    let mut plan = VidPnPlan::empty();
    let mut n = 0;
    while n < MAX_PLAN_OPS {
        plan.push(PlanOp::RecordNoSupplemental).unwrap();
        n += 1;
    }
    assert_eq!(plan.len, MAX_PLAN_OPS);
    assert_eq!(
        plan.push(PlanOp::RecordNoSupplemental),
        Err(VidPnError::DescriptorExhausted)
    );
    assert_eq!(plan.len, MAX_PLAN_OPS);
}
