//! G5-7 follow-up: cross-model consistency tests for the MERGED gate-5 models.
//!
//! Evidence `[V]` offline only (no VM, no GPU). The first review
//! (`gate5_review.rs`) audited each pre-existing path against the open
//! references; this file checks the new per-ticket models (G5-2 method stream,
//! G5-3 RM sequence, G5-5 scanout surface, G5-6 rollback, KMD gate selector)
//! against EACH OTHER and against the open sources. See
//! `docs/GATE5_READINESS_REVIEW.md` ("Cross-model findings") for citations.
//!
//! - **Guards** run by default and pin facts verified correct today.
//! - **Defect tests** (`#[ignore = "G5-7 Xn ..."]`) remain disabled until
//!   their specific model fixes land. The KMD selector-namespace guard runs
//!   by default because the separate deny-only selector is now wired.

#[path = "support/source_pins.rs"]
mod source_pins;

use nv_win_core::gpu::display::dp_stream_params::{compute_dp_stream_watermark, DpStreamTiming};
use nv_win_core::gpu::display::evo_channel_model::{
    IsoCtxDma, NotifierCtxDma, DMA_ACCESS_RDWR, DMA_TARGET_VRAM,
};
use nv_win_core::gpu::display::evo_core::FirstDpMode;
use nv_win_core::gpu::display::evo_core::{DpRate, TrainedDpLink};
use nv_win_core::gpu::display::evo_ctxdma_model::{ramht_context, ramht_hash};
use nv_win_core::gpu::display::evo_gate_model::{action_for_gate, EvoGateAction};
use nv_win_core::gpu::display::evo_method_stream::{
    encode_1080p60, DpProtocol, FirstModeset, NotifierSlot, Route, WindowOwnership, CORE_DWORDS,
    WINDOW_DWORDS,
};
use nv_win_core::gpu::display::first_modeset_model::{
    run_full_ladder_e2e, E2eOutcome, E2eStage, ModesetConfig, ScriptedSink,
};
use nv_win_core::gpu::display::gate5_rm_sequence_model::{
    can_issue_at_code, plan_sequence, rollback_plan, route_sor_and_protocol, step_class,
    DfpAssignSorParams, Gate, SequenceInputs, StepClass, StepKind, SupervisorMode, TrainType,
    DFP_SIGNAL_DP, MAX_OD_PACKET, MAX_STEPS, SOR_TYPE_SINGLE,
};
use nv_win_core::gpu::display::gate5_rollback_model::{
    plan_undo, prefix_mask, ForwardStep, UndoStep,
};
use nv_win_core::gpu::display::present_model::{
    nv_params_format, program_iso_params, IsoProgram, PresentFormat,
};
use nv_win_core::gpu::vram_vaspace_model::SCANOUT_OFFSET_ALIGN;
use nv_win_core::hw_gate::{
    evaluate_gate, evaluate_gate5, DenyReason, Gate5Inputs, Gate5Stage, GateDecision, GateInputs,
};

/// `NV0073_CTRL_CMD_DP_CONFIG_STREAM` (`ctrl0073dp.h`; nouveau programs it
/// between DP training and the core update, `nvkm/engine/disp/dp.c`).
const CMD_DP_CONFIG_STREAM: u32 = 0x73_1362;

const CONFIG: FirstModeset = FirstModeset {
    route: Route {
        display_id: 0x800,
        head: 0,
        sor: 0,
        window: 0,
        protocol: DpProtocol::A,
        window_ownership: WindowOwnership::AssignedToHead,
    },
    trained_link: TrainedDpLink {
        rate: DpRate::Hbr3,
        lanes: 4,
    },
    surface: IsoProgram {
        ctx_dma: 0x1234,
        offset_units: 0x20_0000 >> 8,
        pitch_units: 7680 >> 6,
        format: 0xe6,
    },
    surface_dma: IsoCtxDma {
        handle: 0x1234,
        target: DMA_TARGET_VRAM,
        access: DMA_ACCESS_RDWR,
        start: 0,
        limit: 0xffff_ffff,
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

/// 1920x1080@60 CEA timing as one 128-byte EDID (same bytes as the G5-2
/// golden test).
fn edid_1080p60() -> [u8; 128] {
    let mut edid = [0u8; 128];
    edid[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
    edid[24] = 2;
    edid[54..72].copy_from_slice(&[
        0x02, 0x3a, 0x80, 0x18, 0x71, 0x38, 0x2d, 0x40, 88, 44, 0x45, 0, 0, 0, 0, 0, 0, 0x1e,
    ]);
    edid[127] = 0u8.wrapping_sub(edid[..127].iter().fold(0u8, |sum, n| sum.wrapping_add(*n)));
    edid
}

fn encode(config: &FirstModeset) -> Result<([u32; CORE_DWORDS], [u32; WINDOW_DWORDS]), String> {
    let mut core = [0u32; CORE_DWORDS];
    let mut window = [0u32; WINDOW_DWORDS];
    encode_1080p60(config, &edid_1080p60(), &mut [], &mut core, &mut window)
        .map_err(|e| format!("{e:?}"))?;
    Ok((core, window))
}

/// Value of the first (header, data) pair whose header addresses `method`
/// (`NVC67D/E_DMA_METHOD_OFFSET 13:2`, `clc67d.h:64-65`).
fn value_of(words: &[u32], method: u32) -> Option<u32> {
    words
        .chunks(2)
        .find(|p| p[0] & 0x3ffc == method)
        .map(|p| p[1])
}

fn rm_inputs() -> SequenceInputs {
    SequenceInputs {
        display_id: 0x800,
        supported_mask: 0x800 | 0x100,
        dfp_signal: DFP_SIGNAL_DP,
        num_heads: 4,
        num_sors: 4,
        lane_count: 4,
        link_bw: 0x1e,
        head_idx: 0,
        head_active: false,
        sor_number: 0,
        gcp_packet: [0xA5; MAX_OD_PACKET],
        avi_packet: [0x5A; MAX_OD_PACKET],
        supervisor: SupervisorMode::FullRmInternal,
        sink_power_on_before_lt: false,
        fec_requested: false,
        post_lt_adjust_supported: false,
        train_type: TrainType::Normal,
    }
}

// ---------------------------------------------------------------------------
// Guards (verified correct; must stay green).
// ---------------------------------------------------------------------------

/// `HEAD_SET_CONTROL_OUTPUT_SCALER` (0x2014) and `WINDOW_SET_CONTROL_INPUT_SCALER`
/// (0x2a8) must carry the two-tap encoding the header defines: only TAPS_2 (1)
/// and TAPS_5 (4) exist in `[2:0]` and `[6:4]` (`clc67d.h:698-704`,
/// `clc67e.h:192-198`); NVKMS writes TAPS_2/TAPS_2 for an unscaled head
/// (`nvkms-evo3.c`, `nvkms-evo4.c:780-786`). A zero word is NOT a defined tap
/// count. The first draft of this review suspected G5-2 emitted 0; it emits
/// 0x11, so this stays a guard.
#[test]
fn guard_g52_scalers_use_defined_two_tap_encoding() {
    let (core, window) = encode(&CONFIG).expect("canonical config encodes");
    assert_eq!(value_of(&core, 0x2014), Some(0x11));
    assert_eq!(value_of(&window, 0x2a8), Some(0x11));
}

/// D4/D5: the method stream carries active head and Window usage bounds,
/// and the format-bounds word sets only the C67D RGB packed-four-byte bit.
#[test]
fn guard_g52_head_and_window_usage_bounds_are_active_scanout_values() {
    let (core, _) = encode(&CONFIG).expect("canonical config encodes");
    assert_eq!(value_of(&core, 0x2030), Some(1 << 12));
    assert_eq!(value_of(&core, 0x1004), Some(1 << 2));
    assert_eq!(value_of(&core, 0x1010), Some(0x0010_0796));
}

/// The route's DP protocol (nouveau derives it from the SOR link bit,
/// `dispnv50/disp.c:1822-1850`) must reach the `SOR_SET_CONTROL` word. The
/// caller must still derive the value from the RM SOR assignment (see the
/// review's "protocol derivation" note); this only pins the encoder side.
#[test]
fn guard_g52_route_protocol_reaches_sor_control_word() {
    let (core_a, _) = encode(&CONFIG).unwrap();
    let mut b = CONFIG;
    b.route.protocol = DpProtocol::B;
    let (core_b, _) = encode(&b).unwrap();
    let sor_a = value_of(&core_a, 0x300).expect("SOR_SET_CONTROL(0)");
    let sor_b = value_of(&core_b, 0x300).expect("SOR_SET_CONTROL(0)");
    assert_ne!(sor_a, sor_b, "DP_A and DP_B must differ in SOR control");
}

/// G5-3d stream transport and G5-2 head/SOR methods must describe the same
/// EDID timing and RGB depth. Blank-symbol inputs are derived from that exact
/// raster, and the encoded head clock/raster/blank coordinates are checked
/// against it (`clc67d.h:691-695,829-840`; nouveau `disp.c:1607-1741`).
#[test]
fn g53d_dp_stream_matches_g52_head_clock_depth_and_blanking() {
    let edid = edid_1080p60();
    let mode = FirstDpMode::from_edid(&edid, CONFIG.trained_link).unwrap();
    let raster = mode.timing;
    let timing = DpStreamTiming {
        pixel_clock_hz: u64::from(raster.pixel_clock_khz) * 1000,
        surface_width: u32::from(raster.active_width),
        raster_width: u32::from(raster.total_width),
        bits_per_component: 8,
        enhanced_framing: true,
        increased_watermark: false,
    };
    let params = compute_dp_stream_watermark(&timing, 810_000_000, 4).unwrap();
    assert_eq!(timing.bits_per_component * 3, 24);
    assert_eq!(timing.raster_width - timing.surface_width, 280);
    assert_eq!(u32::from(raster.total_height - raster.active_height), 45);
    assert!(params.watermark > 0);
    assert!(params.h_blank_sym > 0);
    assert!(params.v_blank_sym > 0);

    let (core, _) = encode(&CONFIG).unwrap();
    assert_eq!(value_of(&core, 0x200c), Some(148_500_000));
    assert_eq!(value_of(&core, 0x2004).unwrap() & 0xf0, 0x40);
    assert_eq!(value_of(&core, 0x2064), Some(0x0465_0898)); // total raster 2200 x 1125
    let blank_end = value_of(&core, 0x206c).unwrap();
    let blank_start = value_of(&core, 0x2070).unwrap();
    assert_eq!(blank_end & 0xffff, u32::from(raster.h_blank_end));
    assert_eq!(blank_end >> 16, u32::from(raster.v_blank_end));
    assert_eq!(blank_start & 0xffff, u32::from(raster.h_blank_start));
    assert_eq!(blank_start >> 16, u32::from(raster.v_blank_start));
}

/// G5-2 (method stream) and G5-5 (`present_model::program_iso_params`) encode
/// the same four C67E surface words independently: `SET_CONTEXT_DMA_ISO`
/// (0x240), `SET_OFFSET` = offset >> 8 (0x260), `SET_PLANAR_STORAGE` = pitch >> 6
/// (0x230) and `SET_PARAMS` format (0x22c) (`clc67e.h`, `nvkms-evo3.c:3734-3750`).
/// They must agree word for word on every offset both accept.
#[test]
fn guard_g52_and_g55_agree_on_surface_words() {
    let mut config = CONFIG;
    config.surface.offset_units = 0x40_0000 >> 8;
    config.surface.format = nv_params_format(PresentFormat::B8G8R8A8);
    let (_, window) = encode(&config).unwrap();
    let iso = program_iso_params(0x1234, 0x40_0000, 7680, 1920, PresentFormat::B8G8R8A8).unwrap();
    assert_eq!(value_of(&window, 0x240), Some(iso.ctx_dma));
    assert_eq!(value_of(&window, 0x260), Some(iso.offset_units));
    assert_eq!(value_of(&window, 0x230), Some(iso.pitch_units));
    assert_eq!(
        value_of(&window, 0x22c),
        Some(nv_params_format(PresentFormat::B8G8R8A8))
    );
    assert_eq!(iso.format, 0xcf);
}

/// G5-3 admits NOTHING mutating below Gate5: every non-read-only, non-alloc
/// step in the happy-path plan (ASSIGN_SOR, DP_CTRL, MAIN_LINK_CTRL, OD
/// packets, monitor power) has `min_gate == Gate5`, so the `Gate4a` tier is
/// empty. This is consistent with the open-source finding that source-side
/// link training IS the RM `DP_CTRL` (nouveau `r535/disp.c:958-1032`; no source
/// TPS/drive controls exist for an AUX-only trainer). Pinned so nobody
/// "fixes" a 4a plan by lowering `DpCtrlTrain` to Gate4a without redefining
/// the gate (see the review's gate-4a section).
#[test]
fn guard_g53_gate4a_tier_has_no_mutating_step() {
    let plan = plan_sequence(&rm_inputs()).expect("good inputs plan");
    let mut mutating = 0;
    for step in &plan.steps[..plan.len] {
        if step_class(step.kind) == StepClass::Mutating {
            mutating += 1;
            assert_eq!(step.min_gate(), Gate::Gate5, "{:?}", step.kind);
        }
    }
    assert!(mutating >= 8, "plan unexpectedly short: {mutating}");
}

/// With no `GateInputs` progress, the ladder slot numbers `GATE_SLOT`(0) and
/// `GATE4A_SLOT`(4) are not both reachable on a fresh boot: slot 4 requires
/// four prior kicks (`hw_gate.rs`, `requested > completed => OutOfOrder`), so
/// a "gate 4a denied" decision at `boot_kicks == 0` is an accident of counter
/// ordering, never a policy decision. Pinned so nobody reads that deny as a
/// 4a-specific policy result.
#[test]
fn guard_hw_gate_slot4_is_out_of_order_on_fresh_boot() {
    let r = evaluate_gate(&GateInputs {
        opt_in_present: true,
        boot_kicks: 0,
        prev_boot_abrupt: false,
        ack_crash: false,
        requested_gate: 4,
    });
    assert_eq!(r.decision, GateDecision::Deny(DenyReason::OutOfOrder));
    // G5-3 numeric codes 4 and 5 are policy-ladder codes, not hw_gate slots.
    assert!(!can_issue_at_code(StepKind::DpCtrlTrain, 4));
    assert!(can_issue_at_code(StepKind::DpCtrlTrain, 5));
}

// ---------------------------------------------------------------------------
// Defect tests (fail today; un-ignore together with the fix).
// ---------------------------------------------------------------------------

/// X1: the display ROOT object `NVC670_DISPLAY` is allocated with NO params by
/// nouveau under GSP-RM (`r535_disp_init`: `nvkm_gsp_rm_alloc(..., oclass,
/// argc = 0, ...)`, `r535/disp.c:1424-1432`), by this repo's KMD
/// (`ampere.rs`: `ampere_rm_alloc_r570(.., &[])`), and by the G5-1 channel
/// model. G5-3's plan carries `num_heads`/`num_sors` as a 12-byte
/// `NVC670_ALLOCATION_PARAMETERS` payload, so the sequence model and the KMD
/// disagree on the very first RM alloc. (OQ-5 in GATE5_RM_SEQUENCE.md admits
/// the uncertainty; the open-source evidence resolves it to "empty".)
#[test]
fn x1_nvc670_root_alloc_has_empty_params() {
    let plan = plan_sequence(&rm_inputs()).expect("good inputs plan");
    let step = plan
        .steps
        .iter()
        .take(plan.len)
        .find(|s| s.kind == StepKind::AllocNvc670Display)
        .expect("plan allocates the NVC670 root");
    assert_eq!(
        (step.arg, step.arg2),
        (0, 0),
        "NVC670 root alloc must carry no params (nouveau argc=0)"
    );
}

/// X2: nouveau programs `NV0073_CTRL_CMD_DP_CONFIG_STREAM` (0x731362) after DP
/// training and before the core update (it sets the SST watermark/stream
/// params the head needs; `nvkm/engine/disp/dp.c`, `r535/disp.c`). G5-3's plan
/// has DP_CTRL + MAIN_LINK_CTRL but no step issuing 0x731362, and the G5-6
/// rollback has nothing to undo it either. Same defect family as D8 (model
/// trace) but now on the dedicated RM-sequence model.
#[test]
fn x2_g53_plan_issues_dp_config_stream_after_training() {
    let plan = plan_sequence(&rm_inputs()).expect("good inputs plan");
    let steps = &plan.steps[..plan.len];
    let cfg = steps
        .iter()
        .position(|s| s.cmd() == CMD_DP_CONFIG_STREAM)
        .expect("plan must issue DP_CONFIG_STREAM");
    let train = steps
        .iter()
        .position(|s| s.kind == StepKind::DpCtrlTrain)
        .expect("plan trains the link");
    assert!(train < cfg, "DP_CONFIG_STREAM must follow DP_CTRL training");
}

/// X9: the two rollback models must agree on where the stream-config
/// disable sits in the link tail. G5-3's happy order is
/// `DpCtrlTrain -> DpConfigStream -> MainLinkPowerUp`, so its strict
/// reverse rollback runs `RbMainLinkPowerDown` (undo of the power-up)
/// BEFORE `RbDpConfigStreamDisable`, and the stream disable before
/// `RbDpCtrlDisableLinkConfig`. G5-6's pinned undo bundles the first
/// two RM undos into `SorDpPowerDown` (releases the trained link) and
/// places that bundle at the power-up-undo slot:
/// `SorDpPowerDown -> ClearDpConfigStream -> ClearLinkConfig`. So
/// both models clear the stream config after main-link power-down —
/// but G5-6's DP_CTRL-disable half moves *earlier* than G5-3's strict
/// reverse (before the stream clear instead of after it). That is a
/// deliberate tier deviation of the same kind as the ISO frees (see
/// `docs/GATE5_ROLLBACK.md`); X9 pins the relations the models share
/// so the bundling cannot drift silently. REA over both open
/// clients found no teardown ordering to copy (nouveau r535/r570 and
/// nvkms DPLib only ever enable; `DP_CMD_DISABLE_LINK_CONFIG` is
/// never set by any open client; `bEnableOverride=0` is inert per
/// `ctrl0073dp.h`), so the bundling is kept and the hardware
/// question stays UNVERIFIED — see `docs/GATE5_ROLLBACK.md` ([A]).
#[test]
fn x9_rollback_models_agree_on_link_tail_order() {
    // G5-3 side: full-completion rollback order. (Two
    // `RbMainLinkPowerDown` entries exist — power-up undo early,
    // pre-train power-down undo last; `position` finds the former,
    // which is the one adjacent to the stream disable.)
    let happy = plan_sequence(&rm_inputs()).expect("good inputs plan");
    let mut done = [false; MAX_STEPS];
    for slot in done.iter_mut().take(happy.len) {
        *slot = true;
    }
    let rb = rollback_plan(&happy, &done);
    let rb_steps = &rb.steps[..rb.len];
    let pos = |kind: StepKind| {
        rb_steps
            .iter()
            .position(|s| s.kind == kind)
            .unwrap_or_else(|| panic!("rollback plan must contain {kind:?}"))
    };
    let clear_stream = pos(StepKind::RbDpConfigStreamDisable);
    assert!(
        pos(StepKind::RbMainLinkPowerDown) < clear_stream,
        "G5-3 rollback powers the main link down before clearing the \
         stream config"
    );
    assert!(
        clear_stream < pos(StepKind::RbDpCtrlDisableLinkConfig),
        "G5-3 rollback clears the stream config before DP_CTRL disable"
    );

    // G5-6 side: power-down bundle before the stream clear, stream
    // clear before the link-config clear.
    let plan = plan_undo(prefix_mask(ForwardStep::COUNT));
    let power_down = plan
        .index_of(UndoStep::SorDpPowerDown)
        .expect("undo plan powers the SOR/DP link down");
    let clear = plan
        .index_of(UndoStep::ClearDpConfigStream)
        .expect("undo plan clears the stream config");
    let link_cfg = plan
        .index_of(UndoStep::ClearLinkConfig)
        .expect("undo plan clears the link config");
    assert!(
        power_down < clear,
        "SorDpPowerDown (plan index {power_down}) must precede \
         ClearDpConfigStream (plan index {clear}), matching G5-3's \
         power-up-undo slot"
    );
    assert!(
        clear < link_cfg,
        "ClearDpConfigStream (plan index {clear}) must precede \
         ClearLinkConfig (plan index {link_cfg})"
    );
}

/// X3: G5-6 `ForwardStep` order does all mutating link/RM/channel work
/// (steps 0..=7: AUX power, DPCD config write, link training, root/caps
/// alloc, pushbuffer registration, EVO channel alloc, ISO resources, notifier
/// arming) BEFORE `HwGateAllow` (step 8). The rollback model therefore
/// documents a forward sequence in which `hw_gate` is consulted after the
/// riskiest mutations, the same inversion D9 reports for the first-modeset
/// model, and it contradicts G5-3's rule that every mutating step is Gate5.
#[test]
fn x3_rollback_forward_order_decides_gate_before_first_mutation() {
    let gate = ForwardStep::HwGateAllow.index();
    for step in [
        ForwardStep::AuxPowerD0,
        ForwardStep::WriteLinkConfig,
        ForwardStep::TrainLink,
        ForwardStep::AllocRootCaps,
        ForwardStep::RegisterPushBuffers,
        ForwardStep::AllocChannels,
    ] {
        assert!(
            gate < step.index(),
            "{step:?} (index {}) runs before the hw_gate decision (index {gate})",
            step.index()
        );
    }
}

/// X4: RM `DP_CTRL` needs the display-common object (and the NVC670 root) to
/// exist; G5-3 plans `AllocDisplayCommon` and `AllocNvc670Display` before
/// `DpCtrlTrain`. G5-6's forward order trains the link (step 2) BEFORE
/// allocating root/caps (step 3), so the rollback model's holdings and undo
/// order describe a sequence the RM-sequence model forbids.
#[test]
fn x4_rollback_order_allocates_rm_root_before_link_training() {
    let plan = plan_sequence(&rm_inputs()).expect("good inputs plan");
    let kinds: Vec<StepKind> = plan.steps[..plan.len].iter().map(|s| s.kind).collect();
    let alloc = kinds
        .iter()
        .position(|k| *k == StepKind::AllocNvc670Display)
        .unwrap();
    let train = kinds
        .iter()
        .position(|k| *k == StepKind::DpCtrlTrain)
        .unwrap();
    assert!(alloc < train, "G5-3 invariant (guard for this test)");
    assert!(
        ForwardStep::AllocRootCaps.index() < ForwardStep::TrainLink.index(),
        "G5-6 must allocate RM root before training"
    );
}

/// X5: both G5-2 and G5-5 require 1024-byte offsets. The method payload remains
/// in 256-byte units, so accepted offsets need four low units clear.
#[test]
fn x5_g52_and_g55_agree_on_scanout_offset_alignment() {
    assert_eq!(SCANOUT_OFFSET_ALIGN, 1024);
    for offset in [0x100u64, 0x200, 0x300] {
        let mut config = CONFIG;
        config.surface.offset_units = (offset >> 8) as u32;
        assert!(
            encode(&config).is_err(),
            "G5-2 accepted offset {offset:#x}, which G5-5 rejects"
        );
    }
    let mut ok = CONFIG;
    ok.surface.offset_units = 0x400 >> 8;
    assert!(encode(&ok).is_ok());
}

/// X6: legacy EVO digits and the future G5 stages must use separate selector
/// namespaces. Digit 4 remains the legacy bare-UPDATE action (denied by the
/// KMD hw_gate until persistence is wired); the G5 file has no executor and
/// accepts only exact tokens 1/2 for deny-only logging.
#[test]
fn x6_operator_gate_numbers_do_not_alias_across_models() {
    assert_eq!(action_for_gate(4), EvoGateAction::LegacyBareUpdate);
    assert_eq!(action_for_gate(5), EvoGateAction::DpTrainingDenied);
    assert_eq!(action_for_gate(9), EvoGateAction::LegacyExperimentDenied);
    assert!(ampere_rs().contains("nvwin_evo_gate.txt"));
    assert!(ampere_rs().contains("nvwin_g5_stage.txt"));
    assert!(ampere_rs().contains("Gate5Selector::RmOnly"));
    assert!(ampere_rs().contains("Gate5Selector::FullModeset"));
    assert!(ampere_rs().contains("struct G5MutationPermit"));
    assert!(ampere_rs().contains("fn gate5_deny_dispatch("));
    assert!(!ampere_rs().contains("ampere_gate5_dispatch"));
}

/// X7: G5-6 forward steps 0 and 1 are raw AUX power (DPCD 0x600 = D0) and a raw
/// DPCD link-config write (0x100/0x101). Under GSP-RM, nouveau's `aux_pwr` is a
/// no-op and RM `DP_CTRL` writes the sink link config itself
/// (`r535/disp.c:958-1032,1115-1135`); G5-3 plans RM calls only. A forward
/// order that starts with host AUX writes re-creates D7/R1 inside the
/// rollback model, so its undo path (`AuxPowerD3`, `ClearLinkConfig`) would
/// also hit the sink behind RM's back.
#[test]
fn x7_rollback_forward_steps_have_no_raw_aux_writes() {
    for idx in 0..ForwardStep::COUNT {
        let step = ForwardStep::from_index(idx).unwrap();
        let name = format!("{step:?}");
        assert!(
            !name.starts_with("Aux") && name != "WriteLinkConfig",
            "forward step {idx} {name} is a raw AUX/DPCD write"
        );
    }
}

/// X8: ASSIGN_SOR readback glue turns the tagged readback into
/// `Route.sor` / `Route.protocol` (nouveau: `(link & 1) ? DP_A : DP_B`).
/// Fixed by G5-3b in `gate5_rm_sequence_model::route_sor_and_protocol`.
#[test]
fn x8_assign_sor_readback_glues_to_route_sor_and_protocol() {
    // SOR2 assigned SINGLE to displayId 0x800; SOR2's DP link is 2 (B).
    let mut rb = [0u8; DfpAssignSorParams::SIZE];
    rb[40 + 16..40 + 20].copy_from_slice(&0x800u32.to_le_bytes());
    rb[40 + 20..40 + 24].copy_from_slice(&SOR_TYPE_SINGLE.to_le_bytes());
    let (sor, protocol) = route_sor_and_protocol(&rb, 0x800, &[1, 1, 2, 1])
        .expect("glue derives the route from the readback");
    assert_eq!(sor, 2);
    assert_eq!(protocol, DpProtocol::B);
    // Threaded into the G5-2 route, the encoder accepts it and the
    // protocol choice changes the emitted SOR control word.
    let mut derived = CONFIG;
    derived.route.sor = sor;
    derived.route.protocol = protocol;
    let (core, _) = encode(&derived).expect("derived route encodes");
    let mut wrong = derived;
    wrong.route.protocol = DpProtocol::A;
    let (core_wrong, _) = encode(&wrong).unwrap();
    assert_ne!(core, core_wrong);
    // Unassigned display refuses.
    assert!(route_sor_and_protocol(&rb, 0x100, &[1, 1, 2, 1]).is_err());
}

// ---------------------------------------------------------------------------
// Review 3 (main 13c029e): the merged first-modeset full-ladder e2e, N1, wiring.
// ---------------------------------------------------------------------------

/// KMD source scanned by the tripwires (offline, read-only).
fn ampere_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/gsp_session/ampere.rs")
}
fn present_gate_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/dxgk/kmdod/present_gate.rs")
}
fn optin_state_rs() -> &'static str {
    source_pins::source("src/nvidia/src/optin_state.rs")
}

/// Independent transcription of nouveau's RAMHT hash and bind context
/// (`nvkm/core/ramht.c:30-41`, `r535/disp.c:150-155`, `addr = -9`) for the GA102
/// table (`ramht_size = 0x2000` -> 1024 entries -> 10 bits, `ga102.c:135,150`).
/// Valid for `chid < 16`, where nouveau's un-masked `chid << 6` stays inside the
/// table (core 0 and the first windows; cursor chids 73+ are never bound on the
/// GSP path). Guards the G5-1 `evo_ctxdma_model` mirror against drift.
#[test]
fn guard_ramht_hash_and_context_match_nouveau_reference() {
    fn reference_hash(chid: u32, handle: u32) -> u32 {
        let bits = 10;
        let (mut hash, mut h) = (0u32, handle);
        while h != 0 {
            hash ^= h & ((1 << bits) - 1);
            h >>= bits;
        }
        hash ^ (chid << (bits - 4))
    }
    for chid in [0u32, 1, 2, 3, 8, 9, 15] {
        for handle in [
            1u32,
            0x1001,
            0x1002,
            0x1234,
            0xbeef_0001,
            0xc67d_0000,
            u32::MAX,
        ] {
            assert_eq!(
                ramht_hash(chid, handle),
                reference_hash(chid, handle) as usize,
                "chid {chid} handle {handle:#x}"
            );
        }
        let client = 0xc1d0_1234u32;
        assert_eq!(
            ramht_context(chid, client, 0),
            (chid << 25) | (client & 0x3fff),
            "nouveau context word, chid {chid}"
        );
    }
}

/// Tripwire: `kernel-wddm` is byte-for-byte unchanged by G5-1..G5-9 (`git diff
/// 86baf4a..13c029e -- kernel-wddm` is empty). Every KMD-side finding (D1, D2,
/// K1-K4, N1's hard-coded `INST_VRAM`) is therefore still open and none of the
/// merged models is wired. When the dispatcher from
/// `docs/GATE5_KERNEL_WIRING_DESIGN.md` lands this test fails on purpose:
/// re-run the G5-7 review against the wired code, then delete this test.
#[test]
fn tripwire_kmd_has_no_gate5_dispatcher_yet() {
    assert!(
        !ampere_rs().contains("ampere_gate5_dispatch"),
        "a gate-5 dispatcher landed in ampere.rs: re-review (GATE5_READINESS_REVIEW.md) and delete this tripwire"
    );
}

/// N1 (KMD half): the display instance memory handed to `WRITE_INST_MEM` is still
/// a hard-coded VRAM block (`INST_VRAM = 0x0200_0000`) that nothing reserves
/// and VidMm can allocate over. G5-1's `DisplayInstMem::reserve` exists but
/// is not called from the KMD.
#[test]
#[ignore = "G5-7 N1: KMD still hard-codes INST_VRAM = 0x0200_0000 for WRITE_INST_MEM"]
fn n1_kmd_display_inst_mem_is_a_reserved_block_not_a_constant() {
    assert!(
        !ampere_rs().contains("INST_VRAM: u64 = 0x0200_0000"),
        "WRITE_INST_MEM base is a hard-coded constant"
    );
}

/// Y1: the merged G5-6b forward order puts the `hw_gate` decision first (index
/// 0), but the new first-modeset full-ladder e2e (`run_full_ladder_e2e`) still
/// evaluates `hw_gate` AFTER the RM/EVO/scanout stages and records the mutating
/// prefix (root alloc, SOR assign, sink power, DP train, push-buffer
/// registration, channel alloc, ISO resources, notifier arm) before it. With
/// no opt-in the model's own rollback report lists those eight steps as
/// completed, i.e. the model rehearses "mutate, then discover the gate said
/// no". This is D9 reproduced on the path that replaced the legacy rehearsal.
#[test]
fn y1_e2e_without_opt_in_completes_no_mutating_step() {
    let cfg = ModesetConfig::panel_default();
    assert!(!cfg.opt_in_present);
    let rep = run_full_ladder_e2e(&cfg, &ScriptedSink::success(), None);
    assert!(matches!(rep.outcome, E2eOutcome::Failed { .. }));
    let mask = rep.rollback.as_ref().map_or(0, |r| r.completed_mask);
    assert_eq!(
        mask, 0,
        "mutating prefix before the gate denied: {mask:#06x}"
    );
}

/// Y2: for every injected stage, any non-empty completed prefix must contain
/// `HwGateAllow` (bit 0, the G5-6b forward order). The e2e instead builds the
/// prefix with the legacy `AuxPowerD0`/`WriteLinkConfig`/`TrainLink` aliases,
/// which now name `SinkPowerD0`/`AssignSor`/`DpCtrlTrain`, so the AUX-only
/// probe stage is recorded as RM sink-power and SOR-assignment steps and the
/// resulting masks are not prefixes of the forward order (the gate bit is
/// never set before the mutations).
#[test]
fn y2_e2e_failure_prefixes_follow_the_g56b_forward_order() {
    for stage in [
        E2eStage::RmTrain,
        E2eStage::MethodEncode,
        E2eStage::ScanoutBind,
        E2eStage::HwVblank,
        E2eStage::FlipLatch,
    ] {
        let rep = run_full_ladder_e2e(
            &ModesetConfig::panel_opted_in(),
            &ScriptedSink::success(),
            Some(stage),
        );
        let mask = rep.rollback.as_ref().map_or(0, |r| r.completed_mask);
        assert!(
            mask == 0 || mask & ForwardStep::HwGateAllow.bit() != 0,
            "stage {stage:?}: prefix {mask:#06x} lacks the gate bit"
        );
    }
}

/// Y3 (D6 on the new path): `head = 0x100` is silently retargeted to head 0 by
/// `u8::try_from(cfg.head).unwrap_or(0)` in the e2e (twice), so the model
/// completes a modeset for a head that does not exist.
#[test]
fn y3_e2e_invalid_head_fails_closed() {
    let mut cfg = ModesetConfig::panel_opted_in();
    cfg.head = 0x100;
    let rep = run_full_ladder_e2e(&cfg, &ScriptedSink::success(), None);
    assert!(matches!(rep.outcome, E2eOutcome::Failed { .. }));
}

/// Y4: `run_full_ladder_e2e` decodes the freshly ENCODED Core/Window method
/// words with `evo_method_stream::updates_finished`, which is documented to take
/// the NOTIFIER snapshots written by the final UPDATE slots. A method stream is
/// not a notifier, so the happy path reports `updates_finished == Some(false)`
/// ("a channel still has a pending update") and still completes the flip. The
/// completion proof the design requires (notifier FINISHED before head arm)
/// is therefore not exercised by the model.
#[test]
fn y4_e2e_complete_requires_updates_finished() {
    let rep = run_full_ladder_e2e(
        &ModesetConfig::panel_opted_in(),
        &ScriptedSink::success(),
        None,
    );
    assert_eq!(rep.outcome, E2eOutcome::Complete);
    assert_eq!(rep.updates_finished, Some(true));
}

/// Y5: G5-3b provides `route_sor_and_protocol` (X8 glue: ASSIGN_SOR readback ->
/// `route.sor` + DP protocol, nouveau `(link & 1) ? DP_A : DP_B`), but the
/// e2e builds its `Route` from `cfg.sor` and a hard-coded `DpProtocol::A`, so
/// the modelled route never depends on the RM assignment. A real assignment to
/// another SOR or to link B would be encoded against the wrong OR.
#[test]
fn y5_e2e_route_comes_from_assign_sor_readback() {
    let first_modeset_rs = source_pins::source("src/nvidia/src/gpu/display/first_modeset_model.rs");
    let e2e = &first_modeset_rs[first_modeset_rs
        .find("pub fn run_full_ladder_e2e_with_edid")
        .expect("e2e present")..];
    assert!(
        e2e.contains("route_sor_and_protocol"),
        "e2e never derives the route from the ASSIGN_SOR readback"
    );
}

/// Y6: `DP_CONFIG_STREAM` carries `waterMark`, `hBlankSym` and `vBlankSym`, which
/// the SST stream needs for a valid transfer-unit schedule. Nouveau computes
/// them from the mode, link and bpp (`dispnv50/disp.c:1607-1700`,
/// `nv50_sor_dp_watermark_sst` and the symbol math after it) and passes them to
/// `r535_dp_sst`. G5-3's `DpConfigStreamParams::sst_default` leaves all three at
/// 0 (its OQ-12 "caller timing values") and no function anywhere in
/// `src/nvidia/src` computes them, so the planned `DpConfigStream` step cannot
/// currently be issued with valid values: a zero watermark is the
/// "no signal / underflow" failure the step exists to prevent.
#[test]
fn y6_some_model_computes_dp_config_stream_watermark_and_symbols() {
    fn walk(dir: &std::path::Path, hits: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, hits);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                for line in text.lines() {
                    let l = line.to_ascii_lowercase();
                    if l.contains("fn ") && (l.contains("watermark") || l.contains("blank_sym")) {
                        hits.push(format!("{}: {}", path.display(), line.trim()));
                    }
                }
            }
        }
    }
    let mut hits = Vec::new();
    walk(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut hits,
    );
    assert!(
        !hits.is_empty(),
        "no watermark/blank-symbol computation exists"
    );
}

// ---------------------------------------------------------------------------
// Review 4 (main 97c6c70): KMD safety batch, G5-3d calculator, permit slots.
// ---------------------------------------------------------------------------

fn stream_timing_1080p60() -> DpStreamTiming {
    DpStreamTiming {
        pixel_clock_hz: 148_500_000,
        surface_width: 1920,
        raster_width: 2200,
        bits_per_component: 8,
        enhanced_framing: true,
        increased_watermark: false,
    }
}

/// Z2 oracle: the nouveau arithmetic transcribed independently with u64 math
/// (`nv50_sor_dp_watermark_sst`, `dispnv50/disp.c:1607-1741`), taking nouveau's own
/// input unit: `outp->dp.link_bw` in **kB/s of payload per lane** (the rate
/// table is `{810000, 540000, 270000, 162000}`, `nouveau_dp.c:130-150`), so
/// `minRate = link_bw * 1000` = 540_000_000 for HBR2.
fn nouveau_stream(link_bw_kbps: u64, lanes: u64) -> (u32, u32, u32) {
    let (pclk, depth, surface, raster, pf) = (148_500_000u64, 24u64, 1920u64, 2200u64, 100_000u64);
    let min_rate = link_bw_kbps * 1000;
    let ratio = pclk * depth * pf / (8 * min_rate * lanes);
    let wm_f = ratio * 64 * (pf - ratio) / pf;
    let mut wm = 2 + (2 * (depth * pf / (8 * lanes)) + wm_f) / pf;
    wm = wm.max(20);
    let blanking = 3 * 8 * lanes + 3 * 8 * lanes + 3 * 8 * 4; // EF on
    let nblc = blanking * pf / (8 * lanes);
    let min_hblank = nblc * pclk / min_rate / pf + 12;
    let hbs = ((raster - surface - min_hblank) * min_rate / pclk) as i64
        - 1
        - 3
        - match lanes {
            1 => 9,
            2 => 6,
            _ => 3,
        };
    let vbs = ((surface - 40) * min_rate / pclk) as i64
        - 1
        - match lanes {
            1 => 39,
            2 => 21,
            _ => 12,
        };
    (wm as u32, hbs.max(0) as u32, vbs.max(0) as u32)
}

/// Z2 guard: with nouveau's unit (`minRate` = payload bytes/s per lane, 5.4e8 for
/// HBR2) the G5-3d calculator is a faithful port of the C arithmetic.
#[test]
fn guard_dp_stream_calculator_matches_nouveau_with_nouveau_units() {
    for (link_bw_kbps, lanes) in [(540_000u64, 1u64), (540_000, 4), (810_000, 4), (270_000, 4)] {
        let want = nouveau_stream(link_bw_kbps, lanes);
        let got = compute_dp_stream_watermark(
            &stream_timing_1080p60(),
            link_bw_kbps * 1000,
            lanes as u32,
        )
        .expect("1080p60 fits");
        assert_eq!(
            (got.watermark, got.h_blank_sym, got.v_blank_sym),
            want,
            "link_bw {link_bw_kbps} kB/s x{lanes}"
        );
    }
    // Hand check, HBR2 x1: 264 blank px * 3.636 sym/px - 13 = 947; vblank 6796.
    assert_eq!(nouveau_stream(540_000, 1), (20, 947, 6796));
}

/// Z2: G5-3d's pinned "hand-verified" vectors pass the **line rate in bits/s**
/// (`5_400_000_000` for HBR2) as `link_rate_hz_per_lane`, i.e. 10x nouveau's
/// `minRate`. The results (`9732` hBlankSym, `68323` vBlankSym) are physically
/// impossible: horizontal blanking is 280 px = 1018 link symbols per lane at
/// HBR2, and a line is only ~6981 symbols. The API field name does not state
/// the unit, so the first consumer that passes the DPCD line rate programs a
/// symbol count ten times too large into `DP_CONFIG_STREAM`. The calculator
/// must either take nouveau's unit explicitly (kB/s or a DPCD rate code) or
/// refuse values that exceed the blanking interval.
#[test]
fn z2_dp_stream_symbols_never_exceed_the_blanking_interval() {
    // Symbols available per lane in the horizontal blanking interval at HBR2.
    let h_blank_symbols_available = (2200u64 - 1920) * 540_000_000 / 148_500_000;
    assert_eq!(h_blank_symbols_available, 1018);
    // The unit the calculator's own tests treat as "HBR2".
    let got = compute_dp_stream_watermark(&stream_timing_1080p60(), 5_400_000_000, 1);
    match got {
        Err(_) => {}
        Ok(p) => assert!(
            u64::from(p.h_blank_sym) <= h_blank_symbols_available,
            "hBlankSym {} exceeds the {} symbols available in HBlank",
            p.h_blank_sym,
            h_blank_symbols_available
        ),
    }
}

/// Guard (G-ACC-3, replaces the stale Z1 defect test): the gate-5 stage
/// policy is independent of the legacy `evaluate_gate`/`boot_kicks` counter,
/// enforces exact 5a→5b ordering, and the KMD permit consults it. Stage 1
/// (`RmOnly`) can be allowed on a fresh boot when the opt-in and lock apply;
/// the old Z1 mapping (`RmOnly => requested_gate 1` against `boot_kicks 0`)
/// is gone.
#[test]
fn guard_gate5_stage_policy_is_independent_and_ordered() {
    let base = Gate5Inputs {
        opt_in_present: true,
        lock_clear: true,
        previous_boot_abrupt: false,
        crash_acknowledged: false,
        completed_stage: 0,
        attempted_this_load: false,
        requested_stage: Gate5Stage::RmOnly,
    };

    // 5a (RmOnly) is the first allowed stage on a fresh boot. The legacy
    // boot_kicks counter is not an input to this predicate.
    assert_eq!(evaluate_gate5(&base), GateDecision::Allow);
    assert_eq!(Gate5Stage::RmOnly.code(), 1);
    assert_eq!(Gate5Stage::FullModeset.code(), 2);

    // 5b cannot skip 5a; after 5a it is allowed.
    assert_eq!(
        evaluate_gate5(&Gate5Inputs {
            requested_stage: Gate5Stage::FullModeset,
            ..base
        }),
        GateDecision::Deny(DenyReason::OutOfOrder)
    );
    assert_eq!(
        evaluate_gate5(&Gate5Inputs {
            completed_stage: 1,
            requested_stage: Gate5Stage::FullModeset,
            ..base
        }),
        GateDecision::Allow
    );
    // Regression 5b -> 5a is out of order.
    assert_eq!(
        evaluate_gate5(&Gate5Inputs {
            completed_stage: 2,
            requested_stage: Gate5Stage::RmOnly,
            ..base
        }),
        GateDecision::Deny(DenyReason::OutOfOrder)
    );

    // Fail-closed inputs.
    assert_eq!(
        evaluate_gate5(&Gate5Inputs {
            opt_in_present: false,
            ..base
        }),
        GateDecision::Deny(DenyReason::NoOptIn)
    );
    assert_eq!(
        evaluate_gate5(&Gate5Inputs {
            lock_clear: false,
            ..base
        }),
        GateDecision::Deny(DenyReason::NeedAckCrash)
    );
    assert_eq!(
        evaluate_gate5(&Gate5Inputs {
            previous_boot_abrupt: true,
            ..base
        }),
        GateDecision::Deny(DenyReason::NeedAckCrash)
    );
    assert_eq!(
        evaluate_gate5(&Gate5Inputs {
            attempted_this_load: true,
            ..base
        }),
        GateDecision::Deny(DenyReason::OutOfOrder)
    );
    assert_eq!(
        evaluate_gate5(&Gate5Inputs {
            completed_stage: u8::MAX,
            requested_stage: Gate5Stage::FullModeset,
            ..base
        }),
        GateDecision::Deny(DenyReason::CounterSaturated)
    );

    // KMD join: the permit delegates to the stage predicate, not the legacy
    // boot_kicks predicate. (The selector -> 1/2 strings elsewhere in the KMD
    // are the `G5Deny` klog stage codes, not the permit mapping.) Since the
    // KMD adoption stack (768f394), delegation is single-predicate: ampere
    // maps RmOnly->StaticScanout (6a) / FullModeset->FlipChain (6b) and
    // consults PresentGate, which calls evaluate_gate6 — the core policy
    // asserted directly above remains the authority.
    assert!(ampere_rs().contains("Gate5Selector::RmOnly => Gate6Stage::StaticScanout"));
    assert!(ampere_rs().contains("Gate5Selector::FullModeset => Gate6Stage::FlipChain"));
    assert!(ampere_rs().contains("present_gate.consult_gate6(requested_stage)"));
    // FLIP-B6 one-owner reshape: PresentGate delegates to its single owned
    // OptInState, whose consult calls the gate-6 predicate.
    assert!(present_gate_rs().contains("self.optin.consult_gate6(requested)"));
    assert!(present_gate_rs().contains("optin: OptInState::new()"));
    assert!(optin_state_rs().contains("evaluate_gate6(&Gate6Inputs"));
}
