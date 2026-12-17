//! G5-7 adversarial gate-5 readiness review: offline regression tests.
//!
//! Evidence `[V]` offline only (no VM, no GPU). Every expected value cites the
//! open reference it came from (`open-gpu-kernel-modules` 620.85 headers,
//! nouveau, NVKMS); see `docs/GATE5_READINESS_REVIEW.md` for the full finding
//! list and file:line citations on both sides.
//!
//! Two kinds of test live here:
//! - **Guards** (run by default): pin facts the review verified as correct
//!   today, so a later edit cannot silently regress them.
//! - **Defect tests** (`#[ignore = "G5-7 Dn ..."]`): encode the behaviour the
//!   open references require and remain disabled until their specific fixes
//!   land. Safety fixes completed in the kernel wiring suite run by default.

use std::fs;
use std::path::Path;

use nv_win_core::gpu::display::dp_link_model::LinkRate;
use nv_win_core::gpu::display::dp_train_sequence::{
    dp_train_sequence, LinkCaps, TrainInputs, TrainStep,
};
use nv_win_core::gpu::display::evo_core::{
    encode_core_modeset, CoreModeset, DpRate, FirstDpMode, Generation, RasterTiming, TrainedDpLink,
};
use nv_win_core::gpu::display::evo_gate_model::{action_for_gate, EvoGateAction};
use nv_win_core::gpu::display::evo_method_stream::{CORE_DWORDS, OWNER_DWORDS, WINDOW_DWORDS};
use nv_win_core::gpu::display::evo_window::{encode_window_flip_pre_blackwell, XrgbSurface};
use nv_win_core::gpu::display::first_modeset_model::{
    canonical_panel_edid, encode_rehearsal_method_stream, run_gate_ladder, run_modeset,
    ModesetConfig, ScriptedSink, StepTag, Trace,
};
use nv_win_core::hw_gate::{evaluate_gate, DenyReason, GateDecision, GateInputs};

/// Static sources scanned by the source-level checks (offline, read-only).
const AMPERE_RS: &str = include_str!("../../../kernel-wddm/src/gsp_session/ampere.rs");
const PRESENT_GATE_RS: &str = include_str!("../../../kernel-wddm/src/dxgk/kmdod/present_gate.rs");
const OPTIN_STATE_RS: &str = include_str!("../src/optin_state.rs");
const VBLANK_RS: &str = include_str!("../../../kernel-wddm/src/vblank_chain.rs");
const DXGK_RS: &str = include_str!("../../../kernel-wddm/src/dxgk.rs");
const PERMIT_IO_RS: &str = include_str!("../../../kernel-wddm/src/permit_io.rs");
const GSP_SESSION_RS: &str = include_str!("../../../kernel-wddm/src/gsp_session.rs");
const AMPERE_S2_STEPS_RS: &str =
    include_str!("../../../kernel-wddm/src/gsp_session/ampere_s2_steps.rs");
const AMPERE_S2_TEARDOWN_RS: &str =
    include_str!("../../../kernel-wddm/src/gsp_session/ampere_s2_teardown.rs");
const NOTIFIER_BIND_RS: &str = include_str!("../../../kernel-wddm/src/dxgk/notifier_bind.rs");
const FLIP_PROGRAM_RS: &str = include_str!("../../../kernel-wddm/src/flip_program.rs");
const FLIP_CHAIN_RS: &str = include_str!("../src/gpu/display/flip_chain_model.rs");
const SCANOUT_PRESENTER_RS: &str = include_str!("../src/gpu/display/scanout_presenter.rs");
const PRESENT_MODEL_RS: &str = include_str!("../src/gpu/display/present_model.rs");

/// `NVC67D_DMA_METHOD_COUNT 27:18` / `NVC67D_DMA_METHOD_OFFSET 13:2`
/// (clc67d.h:64-65): byte offset of an incrementing method header.
fn method_of(header: u32) -> u32 {
    header & 0x3ffc
}

fn count_of(header: u32) -> u32 {
    (header >> 18) & 0x3ff
}

/// Method byte offsets of every (header, data) pair in a packet.
fn methods(words: &[u32]) -> Vec<u32> {
    words.chunks(2).map(|p| method_of(p[0])).collect()
}

fn value_of(words: &[u32], method: u32) -> Option<u32> {
    words
        .chunks(2)
        .find(|p| method_of(p[0]) == method)
        .map(|p| p[1])
}

fn rehearsal_words() -> (
    [u32; OWNER_DWORDS],
    [u32; CORE_DWORDS],
    [u32; WINDOW_DWORDS],
) {
    let cfg = ModesetConfig::panel_opted_in();
    let trained = nv_win_core::gpu::display::dp_train_sequence::TrainConfig {
        rate: LinkRate::Hbr2,
        lanes: 4,
        fec: false,
    };
    let mut owner = [0; OWNER_DWORDS];
    let mut core = [0; CORE_DWORDS];
    let mut window = [0; WINDOW_DWORDS];
    let mut edid = [0u8; 128];
    canonical_panel_edid(&mut edid);
    encode_rehearsal_method_stream(
        &cfg,
        trained,
        &edid,
        cfg.surface_gpu_va,
        &mut owner,
        &mut core,
        &mut window,
    )
    .unwrap();
    (owner, core, window)
}

fn timing_1080p60() -> RasterTiming {
    RasterTiming {
        active_width: 1920,
        active_height: 1080,
        total_width: 2200,
        total_height: 1125,
        h_sync_end: 43,
        v_sync_end: 4,
        h_blank_end: 191,
        v_blank_end: 40,
        h_blank_start: 2111,
        v_blank_start: 1120,
        pixel_clock_khz: 148_500,
    }
}

fn ampere_core(head: u8, window: u8, sor: u8) -> CoreModeset {
    CoreModeset {
        generation: Generation::Ampere,
        head,
        sor,
        sor_protocol: 8,
        display_id: 0x800,
        window,
        window_format_usage_bounds: 0x1,
        window_usage_bounds: 0x0011_0000 | 1920,
        control_or: 0x41,
        head_control: 0,
        output_scaler: 0x11,
        output_adjust_x: 0,
        output_adjust_y: 0,
        update_flags: 1,
        timing: timing_1080p60(),
    }
}

fn source_fn_body<'a>(src: &'a str, name: &str) -> &'a str {
    let pat = format!("fn {name}(");
    let start = src
        .find(&pat)
        .unwrap_or_else(|| panic!("fn {name} not found"));
    let rest = &src[start..];
    // Next sibling item at impl-method indentation ends the body.
    let end = rest[1..]
        .find("\n    fn ")
        .or_else(|| rest[1..].find("\n    /// "))
        .map_or(rest.len(), |i| i + 1);
    &rest[..end]
}

fn trace_actions(trace: &Trace) -> Vec<String> {
    (0..trace.len)
        .filter_map(|i| trace.get(i))
        .map(|s| format!("{:?}", s.action))
        .collect()
}

// ---------------------------------------------------------------------------
// Guards (verified correct against the open references; must stay green).
// ---------------------------------------------------------------------------

/// Every Ampere Core method the encoder emits is the clc67d.h method of the
/// same name: SOR_SET_CONTROL(a) 0x300+a*0x20 (clc67d.h:299),
/// WINDOW_SET_CONTROL(a) 0x1000+a*0x80 (:351), WINDOW_SET_WINDOW_FORMAT_USAGE_BOUNDS
/// 0x1004 (:364), WINDOW_SET_WINDOW_USAGE_BOUNDS 0x1010 (:471),
/// HEAD_SET_DISPLAY_ID(a,0) 0x2020 (:735), HEAD_SET_CONTROL_OUTPUT_RESOURCE 0x2004
/// (:504), HEAD_SET_CONTROL 0x2008 (:565), HEAD_SET_RASTER_* 0x2064..0x2070
/// (:829-838), HEAD_SET_PIXEL_CLOCK_FREQUENCY 0x200c (:691), _CONFIGURATION
/// 0x201c (:725), _FREQUENCY_MAX 0x2028 (:737), HEAD_SET_CONTROL_OUTPUT_SCALER
/// 0x2014 (:698), HEAD_SET_VIEWPORT_* 0x2048/0x204c/0x2058/0x205c (:817-826),
/// UPDATE 0x200 (:80).
#[test]
fn guard_core_method_offsets_match_clc67d() {
    for head in 0..4u8 {
        let mut out = [0u32; 44];
        let n = encode_core_modeset(&mut out, &ampere_core(head, 0, 1)).unwrap();
        assert_eq!(n, 40);
        let h = 0x2000 + u32::from(head) * 0x400;
        let want = [
            0x300 + 0x20,
            0x1000,
            0x1004,
            0x1010,
            h + 0x020,
            h + 0x004,
            h + 0x008,
            h + 0x064,
            h + 0x068,
            h + 0x06c,
            h + 0x070,
            h + 0x00c,
            h + 0x01c,
            h + 0x028,
            h + 0x014,
            h + 0x048,
            h + 0x04c,
            h + 0x058,
            h + 0x05c,
            0x200,
        ];
        assert_eq!(methods(&out[..n]), want.to_vec(), "head {head}");
        for pair in out[..n].chunks(2) {
            assert_eq!(count_of(pair[0]), 1, "single-dword method headers");
            assert_eq!(pair[0] >> 29, 0, "NVC67D_DMA_OPCODE_METHOD (clc67d.h:59)");
        }
    }
}

/// NVC67D_DMA_METHOD_OFFSET is 13:2 (clc67d.h:65): no Ampere Core method may
/// exceed 0x3ffc or its header silently aliases another method. The encoder
/// masks with 0xfffc, so this pins the reachable range instead.
#[test]
fn guard_core_methods_fit_c67d_offset_field() {
    for head in 0..8u8 {
        for window in 0..8u8 {
            let mut out = [0u32; 44];
            let n = encode_core_modeset(&mut out, &ampere_core(head, window, 0)).unwrap();
            for pair in out[..n].chunks(2) {
                assert_eq!(
                    pair[0] & 0xfffc,
                    pair[0] & 0x3ffc,
                    "head {head} win {window}"
                );
            }
        }
    }
}

/// C67E window methods: SET_PRESENT_CONTROL 0x308 (clc67e.h:279), SET_SIZE
/// 0x224 (:126), SET_SIZE_IN 0x298 (:186), SET_SIZE_OUT 0x2a4 (:189),
/// SET_STORAGE 0x228 (:129), SET_PARAMS 0x22c (:137) with FORMAT_X8R8G8B8 0xE6
/// (:145), SET_PLANAR_STORAGE(0) 0x230 (:175), SET_CONTEXT_DMA_ISO(0) 0x240
/// (:179), SET_OFFSET(0) 0x260 (:181, address >> 8 as nouveau wndwc37e.c),
/// UPDATE 0x200 (:53).
#[test]
fn guard_window_method_offsets_match_clc67e() {
    let s = XrgbSurface {
        width: 1920,
        height: 1080,
        crop_width: 1920,
        crop_height: 1080,
        output_width: 1920,
        output_height: 1080,
        pitch_bytes: 7680,
        control: 0,
        update_flags: 1,
    };
    let mut out = [0u32; 20];
    let n = encode_window_flip_pre_blackwell(&mut out, &s, 0xbeef_0001, 0x1_0000).unwrap();
    assert_eq!(
        methods(&out[..n]),
        vec![0x308, 0x224, 0x298, 0x2a4, 0x228, 0x22c, 0x230, 0x240, 0x260, 0x200]
    );
    assert_eq!(out[11], 0xe6);
    assert_eq!(
        out[13],
        7680 / 64,
        "SET_PLANAR_STORAGE_PITCH 12:0 in 64 B units"
    );
    assert_eq!(out[17], 0x100, "SET_OFFSET_ORIGIN = byte offset >> 8");
}

/// Raster for the canonical 1080p60 DTD equals nouveau head.c:298-306
/// (synce = sync_end - sync_start - 1, blanke = total - sync_start - 1,
/// blanks = blanke + active) used by headc57d_mode.
#[test]
fn guard_raster_1080p60_matches_nouveau_formulas() {
    let mut edid = [0u8; 128];
    canonical_panel_edid(&mut edid);
    let m = FirstDpMode::from_edid(
        &edid,
        TrainedDpLink {
            rate: DpRate::Hbr2,
            lanes: 1,
        },
    )
    .unwrap();
    // CTA-861 1080p60: hsync 2008..2052, vsync 1084..1089, total 2200x1125.
    let t = m.timing;
    assert_eq!((t.total_width, t.total_height), (2200, 1125));
    assert_eq!(
        (t.h_sync_end, t.v_sync_end),
        (2052 - 2008 - 1, 1089 - 1084 - 1)
    );
    assert_eq!(
        (t.h_blank_end, t.v_blank_end),
        (2200 - 2008 - 1, 1125 - 1084 - 1)
    );
    assert_eq!(
        (t.h_blank_start, t.v_blank_start),
        (2200 - 2008 - 1 + 1920, 1125 - 1084 - 1 + 1080)
    );
    assert!(!m.hsync_negative && !m.vsync_negative);
}

/// NV2080_CTRL_INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER_PARAMS (ctrl2080internal.h:1403-1414:
/// subDeviceId at +48, 56 B) and NV50VAIO_CHANNELDMA_ALLOCATION_PARAMETERS
/// (nvos.h:2885-2902: subDeviceId at +32, 40 B): the KMD writes the right offsets.
#[test]
fn guard_display_channel_param_offsets() {
    assert!(AMPERE_RS.contains("let mut pb = [0u8; 56];"));
    assert!(AMPERE_RS.contains("pb[48..52].copy_from_slice(&1u32.to_le_bytes()); // subDeviceId"));
    assert!(AMPERE_RS.contains("let mut cp = [0u8; 40];"));
    assert!(AMPERE_RS.contains("cp[32..36].copy_from_slice(&1u32.to_le_bytes());"));
}

#[test]
fn guard_hw_gate_denies_without_opt_in() {
    let r = evaluate_gate(&GateInputs {
        opt_in_present: false,
        boot_kicks: 0,
        prev_boot_abrupt: false,
        ack_crash: false,
        requested_gate: 0,
    });
    assert_eq!(r.decision, GateDecision::Deny(DenyReason::NoOptIn));
}

// ---------------------------------------------------------------------------
// Gate hardening regression tests.
// ---------------------------------------------------------------------------

/// D1. `pbTargetAperture` must be PHYS_PCI_COHERENT = 3 for a snooped sysmem
/// push buffer: enum `{IOVA, PHYS_NVM, PHYS_PCI, PHYS_PCI_COHERENT}`
/// (g_kern_disp_nvoc.h:1291-1298), selected for ADDR_SYSMEM + cacheSnoop
/// (kern_disp_0300.c:416-419; nouveau r570/disp.c:51-54). The KMD writes 2
/// (PHYS_PCI, non-snooped) while the buffer is MmCached (dma.rs:34).
#[test]
fn d1_pb_target_aperture_is_phys_pci_coherent() {
    let mut sites = 0;
    for line in AMPERE_RS.lines() {
        if let Some(i) = line.find("pb[40..44].copy_from_slice(&") {
            sites += 1;
            let v = &line[i + "pb[40..44].copy_from_slice(&".len()..];
            assert!(
                v.starts_with("3u32"),
                "pbTargetAperture site: {}",
                line.trim()
            );
        }
    }
    assert!(sites >= 1);
}

/// D2. Gate 9 is retired. Its legacy Core/Window channel path is removed;
/// digit 4 retains its distinct legacy bare-UPDATE selector meaning.
#[test]
fn d2_gate9_legacy_update_path_is_closed() {
    assert_eq!(action_for_gate(9), EvoGateAction::LegacyExperimentDenied);
    assert_eq!(action_for_gate(4), EvoGateAction::LegacyBareUpdate);
    assert!(!AMPERE_RS.contains("ampere_core_channel_legacy"));
    assert!(!AMPERE_RS.contains("ampere_core_push_probe"));
    assert!(!AMPERE_RS.contains("ampere_window_channel"));
}

/// D9/K1. The shared hw_gate denial must precede every selector-controlled
/// allocation and method submission; the current KMD has no persisted opt-in.
#[test]
fn d9_hw_gate_denies_before_selector_mutations() {
    let probe = source_fn_body(AMPERE_RS, "ampere_display_probe");
    let permit = probe.find("evo_mutation_permit(gate)").unwrap();
    let denied_return = probe.find("if experimental && !mutation_allowed").unwrap();
    let alloc = probe.find("ampere_display_instance_memory_setup").unwrap();
    let gated_calls = probe.find("self.ampere_evo_gates(").unwrap();
    assert!(permit < denied_return);
    assert!(denied_return < alloc);
    assert!(denied_return < gated_calls);
    assert!(AMPERE_RS.contains("opt_in_present: false"));
    assert!(AMPERE_RS.contains("evaluate_gate(&GateInputs"));
    // K5: single-predicate delegation — the G5 permit now decides via
    // PresentGate::consult_gate6 (owned state), not a second kernel-side
    // evaluate_gate5 construction.
    assert!(AMPERE_RS.contains("consult_gate6("));
}

/// X6. Gate 4 remains the legacy selector; future G5 uses its own exact-token
/// file and is diagnostic-only until an executor and permit are reviewed.
#[test]
fn x6_gate5_selector_is_a_distinct_deny_only_namespace() {
    assert_eq!(action_for_gate(4), EvoGateAction::LegacyBareUpdate);
    assert_eq!(action_for_gate(5), EvoGateAction::DpTrainingDenied);
    assert!(AMPERE_RS.contains("nvwin_evo_gate.txt"));
    assert!(AMPERE_RS.contains("nvwin_g5_stage.txt"));
    assert!(AMPERE_RS.contains("Gate5Selector::RmOnly"));
    assert!(AMPERE_RS.contains("Gate5Selector::FullModeset"));
    assert!(AMPERE_RS.contains("struct G5MutationPermit"));
    // T-a step 3b changed the signature to take the PresentGate permit;
    // match the prefix, not the old no-arg form (the deny-only body is
    // still checked by the audit).
    assert!(AMPERE_RS.contains("fn gate5_deny_dispatch("));
    assert!(!AMPERE_RS.contains("ampere_gate5_dispatch"));
}

/// G5-7d Z1. G5 stage 1/2 progress is a separate state machine; the
/// legacy `boot_kicks` counter cannot make stage 1 appear out of order.
#[test]
fn z1_gate5_permit_uses_independent_stage_progress() {
    use nv_win_core::hw_gate::{evaluate_gate5, Gate5Inputs, Gate5Stage};

    let rm = Gate5Inputs {
        opt_in_present: true,
        lock_clear: true,
        previous_boot_abrupt: false,
        crash_acknowledged: false,
        completed_stage: 0,
        attempted_this_load: false,
        requested_stage: Gate5Stage::RmOnly,
    };
    assert_eq!(evaluate_gate5(&rm), GateDecision::Allow);
    assert_eq!(
        evaluate_gate5(&Gate5Inputs {
            requested_stage: Gate5Stage::FullModeset,
            ..rm
        }),
        GateDecision::Deny(DenyReason::OutOfOrder)
    );
    assert_eq!(
        evaluate_gate5(&Gate5Inputs {
            completed_stage: 1,
            requested_stage: Gate5Stage::FullModeset,
            ..rm
        }),
        GateDecision::Allow
    );
    // K5: kernel permit delegates to the single gate-6 predicate.
    assert!(AMPERE_RS.contains("consult_gate6("));
    assert!(!AMPERE_RS.contains("decision: hw_gate_decision(requested_gate)"));
}

/// K5 follow-up: the kernel G5 permit delegates to the single gate-6
/// predicate with an exact stage mapping, and that predicate denies by
/// default (no opt-in / wrong authorized stage / stale epoch).
#[test]
fn k5_gate6_mapping_and_deny_default_pinned() {
    use nv_win_core::hw_gate::{evaluate_gate6, Gate6Inputs, Gate6Stage};

    assert_eq!(Gate6Stage::StaticScanout.code(), 1);
    assert_eq!(Gate6Stage::FlipChain.code(), 2);
    assert_eq!(Gate6Stage::CursorGammaModeset.code(), 3);
    assert_eq!(Gate6Stage::Lifecycle.code(), 4);
    // Kernel mapping pins (K5, G5-7 mutation-verified): exact arm text —
    // swapping the two arms must fail this test.
    assert!(AMPERE_RS.contains("Gate5Selector::RmOnly => Gate6Stage::StaticScanout"));
    assert!(AMPERE_RS.contains("Gate5Selector::FullModeset => Gate6Stage::FlipChain"));
    // Deny-default construction pin (FLIP-6 reshape): consult_gate6
    // delegates to the single owned OptInState whose fresh/absent-store
    // power-on state denies; no hardwired true literal reaches the consult.
    let start = PRESENT_GATE_RS.find("pub fn consult_gate6").unwrap();
    let rest = &PRESENT_GATE_RS[start..];
    let end = rest.find("\n    pub fn").unwrap_or(rest.len());
    let consult_body = &rest[..end];
    assert!(consult_body.contains("self.optin.consult_gate6(requested)"));
    assert!(!consult_body.contains("opt_in_present: false"));
    assert!(!consult_body.contains("opt_in_present: true"));
    // Core OptInState power-on default is deny and owns the consult.
    assert!(OPTIN_STATE_RS.contains("pub const fn new() -> Self"));
    assert!(OPTIN_STATE_RS.contains("opt_in_present: false,"));
    assert!(OPTIN_STATE_RS.contains("evaluate_gate6(&Gate6Inputs"));
    let fresh = nv_win_core::optin_state::OptInState::new();
    assert!(!fresh.opt_in_present());
    assert!(!fresh.lock_clear());
    assert_eq!(fresh.completed_stage(), 0);
    assert_eq!(
        fresh.consult_gate6(Gate6Stage::StaticScanout),
        GateDecision::Deny(DenyReason::NoOptIn)
    );

    let base = Gate6Inputs {
        opt_in_present: false,
        lock_clear: true,
        previous_boot_abrupt: false,
        crash_acknowledged: false,
        authorized_stage: Gate6Stage::StaticScanout.code(),
        permit_epoch: 0,
        current_epoch: 0,
        requested_stage: Gate6Stage::StaticScanout,
    };
    assert_eq!(
        evaluate_gate6(&base),
        GateDecision::Deny(DenyReason::NoOptIn)
    );
    let wrong_stage = Gate6Inputs {
        opt_in_present: true,
        authorized_stage: Gate6Stage::FlipChain.code(),
        ..base
    };
    assert_eq!(
        evaluate_gate6(&wrong_stage),
        GateDecision::Deny(DenyReason::OutOfOrder)
    );
    let stale_epoch = Gate6Inputs {
        opt_in_present: true,
        permit_epoch: 0,
        current_epoch: 1,
        ..base
    };
    assert_eq!(
        evaluate_gate6(&stale_epoch),
        GateDecision::Deny(DenyReason::OutOfOrder)
    );
}

/// PE stack bound: frame-critical vblank/drain constructors and steps
/// must stay outlined so by-value batch/state temps cannot re-enter
/// caller frames (Windows PE gate caught 2488 B DriverEntry-attributed
/// frames on the pre-fix build). Authoritative check remains the
/// Windows PE gate; Linux asm guard: tools/check_driverentry_frames.py.
#[test]
fn frame_critical_vblank_fns_stay_outlined() {
    // Each frame-critical fn must carry #[inline(never)] within the few
    // lines above its signature. The init_* helpers intentionally interpose
    // `// SAFETY:` lines between the attribute and the fn (unsafe-audit
    // adjacency), so this is a proximity pin, not an exact-adjacency pin.
    let lines: Vec<&str> = VBLANK_RS.lines().collect();
    for sig in [
        "pub unsafe fn init_in_place",
        "unsafe fn init_chain_field",
        "unsafe fn init_flip_field",
        "unsafe fn init_batch_scratch_field",
        "pub fn isr_claim_and_notify(",
        "pub fn drain_to_notify(",
        "fn drain_one(",
        "fn feed_flip_chain(",
        "fn drain_flip_count(",
        "pub fn stop_vblank(",
        "pub fn tdr_reset(",
    ] {
        let idx = lines
            .iter()
            .position(|l| l.contains(sig))
            .unwrap_or_else(|| panic!("missing fn: {sig}"));
        let outlined = lines[idx.saturating_sub(6)..idx]
            .iter()
            .any(|l| l.contains("#[inline(never)]"));
        assert!(outlined, "missing outline pin above: {sig}");
    }
    for needle in ["pub fn on_hardware_vblank_into(", "pub fn drain_into("] {
        assert!(
            FLIP_CHAIN_RS.contains(needle),
            "missing into-variant: {needle}"
        );
    }
}

/// D3. The gate-4a slot is deny-by-default, yet `run_gate_ladder` only records
/// that decision and still runs the Mutating DP steps (DPCD 0x600 power,
/// DPCD 0x100/0x101 writes, `DP_CTRL`) with no opt-in.
#[test]
#[ignore = "G5-7 D3 (legacy run_gate_ladder rehearsal, not the e2e path; see Y1): gate-4a mutating DP steps run while hw_gate denies"]
fn d3_gate4a_training_requires_hw_gate_allow() {
    let cfg = ModesetConfig::panel_default();
    assert!(!cfg.opt_in_present);
    let ladder = run_gate_ladder(&cfg, &ScriptedSink::success());
    assert!(ladder.gate4a_default_deny);
    let t = &ladder.gate4a.trace;
    let mutating: Vec<String> = (0..t.len)
        .filter_map(|i| t.get(i))
        .filter(|s| s.tag == StepTag::Mutating)
        .map(|s| format!("{:?}", s.action))
        .collect();
    assert!(
        mutating.is_empty(),
        "mutating steps without opt-in: {mutating:?}"
    );
}

/// D4. The legacy rehearsal must route through G5-2, which emits
/// HEAD_SET_HEAD_USAGE_BOUNDS (clc67d.h:745; nouveau headc57d.c:238-243).
#[test]
fn d4_core_modeset_emits_head_usage_bounds() {
    let (_, core, _) = rehearsal_words();
    let pairs = core.as_chunks::<2>().0;
    assert!(pairs
        .iter()
        .any(|p| p[0] & 0x3ffc == 0x2030 && p[1] == 1 << 12));
}

/// D5. The legacy rehearsal uses G5-2's active fetch bound and defined RGB
/// format mask (clc67d.h:364-415,471-487; NVKMS nvkms-evo3.h:46-55).
#[test]
fn d5_model_window_usage_bounds_cover_active_width() {
    let (_, core, _) = rehearsal_words();
    let pairs = core.as_chunks::<2>().0;
    assert!(pairs
        .iter()
        .any(|p| p[0] & 0x3ffc == 0x1004 && p[1] == 1 << 2));
    assert!(pairs
        .iter()
        .any(|p| p[0] & 0x3ffc == 0x1010 && p[1] == 0x0010_0796));
}

/// W1. G5-2 emits the complete C67E image/CSC/composition/notifier setup,
/// rather than relying on reset or previous Window state.
#[test]
fn w1_window_packet_sets_point_csc_composition_and_notifier() {
    let (_, _, window) = rehearsal_words();
    let methods = methods(&window);
    for required in [
        0x0290, 0x0400, 0x0414, 0x0428, 0x02ec, 0x0240, 0x021c, 0x0220, 0x0308, 0x0444, 0x0338,
        0x0218,
    ] {
        assert!(
            methods.contains(&required),
            "missing C67E method {required:#x}"
        );
    }
    assert_eq!(value_of(&window, 0x0400), Some(1 << 16));
    assert_eq!(value_of(&window, 0x0414), Some(1 << 16));
    assert_eq!(value_of(&window, 0x0428), Some(1 << 16));
    assert_eq!(value_of(&window, 0x02ec), Some(1 << 16));
    assert_eq!(value_of(&window, 0x0444), Some(0));
    assert_eq!(value_of(&window, 0x0338), Some(0));
    assert_eq!(value_of(&window, 0x0218), Some(0));
}

/// D6. An out-of-range head must fail closed before G5-2 encodes a route.
#[test]
fn d6_invalid_head_fails_closed() {
    let mut cfg = ModesetConfig::panel_opted_in();
    cfg.head = 0x100;
    let rep = run_modeset(&cfg, &ScriptedSink::success());
    assert!(!rep.complete(), "head 0x100 completed a modeset");
}

/// D7. Under GSP-RM, link training is one RM `DP_CTRL` per LTTPR target
/// (nouveau r535/disp.c:958-1032 replaces the manual nvkm_dp_train_cr/eq of
/// nvkm/engine/disp/dp.c:229-361). The plan writes DPCD 0x100/0x101 itself,
/// then `DP_CTRL`, then manual CR/EQ loops driven over AUX, i.e. a second
/// training on top of RM's.
#[test]
#[ignore = "G5-7 D7 (dp_train_sequence still emits manual CR/EQ; e2e uses it only as a config ladder, G5-3b is RM-only): manual AUX CR/EQ mixed with RM DP_CTRL training"]
fn d7_rm_dp_ctrl_training_not_mixed_with_manual_aux_training() {
    let plan = dp_train_sequence(&TrainInputs {
        subdevice: 0,
        display_id: 0x800,
        pixel_clock_khz: 148_500,
        bpp: 24,
        caps: LinkCaps {
            max_rate: LinkRate::Hbr3,
            max_lanes: 4,
            fec: false,
        },
    })
    .unwrap();
    let steps: Vec<TrainStep> = plan.steps[..plan.len].iter().flatten().copied().collect();
    assert!(steps
        .iter()
        .any(|s| matches!(s, TrainStep::DpCtrlSetLink { .. })));
    assert!(!steps.iter().any(|s| matches!(
        s,
        TrainStep::AuxWriteLinkConfig { .. }
            | TrainStep::ClockRecovery { .. }
            | TrainStep::ChannelEq { .. }
    )));
}

/// D8. With no head active after reset, nouveau acquires an OR with
/// `NV0073_CTRL_CMD_DFP_ASSIGN_SOR` (0x731152, ctrl0073dfp.h:602; nouveau
/// r535/disp.c:683-725) before training, and programs the SST stream with
/// `NV0073_CTRL_CMD_DP_CONFIG_STREAM` (0x731362, ctrl0073dp.h:1473; nouveau
/// r535/disp.c:444-470). The rehearsal does neither and hardcodes `sor: 0`.
#[test]
#[ignore = "G5-7 D8 (legacy run_modeset trace; fixed in G5-3b plan, see X2/X8): no DFP_ASSIGN_SOR / DP_CONFIG_STREAM in the legacy rehearsal"]
fn d8_modeset_assigns_sor_and_configures_sst_stream() {
    let rep = run_modeset(&ModesetConfig::panel_opted_in(), &ScriptedSink::success());
    assert!(rep.complete());
    let actions = trace_actions(&rep.trace);
    assert!(
        actions.iter().any(|a| a.contains("AssignSor")),
        "{actions:?}"
    );
    assert!(
        actions.iter().any(|a| a.contains("ConfigStream")),
        "{actions:?}"
    );
}

/// D9. With no opt-in the gate denies, but `run_modeset` has already run every
/// Mutating step before `HwGate`: DP training and the EVO allocation prefix
/// (push-buffer registration + Core/Window channel alloc, which on hardware
/// reset the firmware window and blanked the monitor, ampere.rs:30-31 run #84).
#[test]
#[ignore = "G5-7 D9 (legacy run_modeset; same inversion in run_full_ladder_e2e, see Y1): mutating DP + EVO channel alloc run before the hw_gate decision"]
fn d9_no_mutating_step_before_gate_decision() {
    let rep = run_modeset(&ModesetConfig::panel_default(), &ScriptedSink::success());
    assert!(!rep.complete());
    let t = &rep.trace;
    let mutating: Vec<String> = (0..t.len)
        .filter_map(|i| t.get(i))
        .filter(|s| s.tag == StepTag::Mutating)
        .map(|s| format!("{:?}", s.action))
        .collect();
    assert!(
        mutating.is_empty(),
        "mutating steps before deny: {mutating:?}"
    );
}

/// A7/A9 seat guards (G5-7 re-check on 9ddec11): the kernel flush
/// seat's two safety lines survived mutation because no host test
/// invokes the seat. Pin them as exact source needles (K5 style):
/// `now_ns` must clamp to >= 1 so a base-equal QPC read cannot stamp
/// ts_ns == 0, and the flush seat must `publish(state)` after
/// clearing the flip chain (flush_into -> retire count -> publish).
#[test]
fn seat_now_ns_clamps_nonzero() {
    let lines: Vec<&str> = VBLANK_RS.lines().collect();
    let idx = lines
        .iter()
        .position(|l| l.contains("fn now_ns("))
        .expect("now_ns seat clock missing");
    let body: String = lines[idx..(idx + 6).min(lines.len())].join("\n");
    assert!(
        body.contains(".max(1)"),
        "now_ns must clamp stamps to >= 1 (A9): {body}"
    );
}

#[test]
fn seat_flush_publishes_after_clear() {
    let start = VBLANK_RS
        .find("pub fn flush_for_mode_change(")
        .expect("flush seat missing");
    // Slice to the closing brace at column 0 of the seat fn.
    let rest = &VBLANK_RS[start..];
    let end = rest.find("\n}\n").expect("flush seat close missing");
    let body = &rest[..end];
    let into_at = body
        .find("flush_for_mode_change_into")
        .expect("flush seat must use the *_into variant");
    let count_at = body
        .find("count_batch_retired")
        .expect("flush seat must count retirements");
    let publish_at = body
        .find("publish(state)")
        .expect("flush seat must publish after clearing");
    assert!(
        into_at < count_at && count_at < publish_at,
        "flush order must be into ({into_at}) -> count ({count_at}) -> publish ({publish_at})"
    );
}

#[test]
fn stageb_c1_arm_seat_pinned() {
    // Stage B C1 (S1a): DxgkDdiCommitVidPn arms head 0 — only after the
    // commit returned SUCCESS, only under the single gate-6 predicate at
    // 6a, running state from the CORE head-state readback. Read-only:
    // no EVO writes may appear in this handler body.
    let start = DXGK_RS
        .find("fn dxgk_ddi_commit_vid_pn(")
        .expect("commit handler missing");
    let rest = &DXGK_RS[start..];
    let end = rest
        .find("\nunsafe extern")
        .expect("commit handler close missing");
    let body = &rest[..end];
    let success_at = body
        .find("NtStatus::SUCCESS.raw()")
        .expect("arm seat must gate on commit SUCCESS");
    let consult_at = body
        .find("consult_gate6(nv_win_core::hw_gate::Gate6Stage::StaticScanout)")
        .expect("arm seat must consult gate 6a");
    let affected_at = body
        .find("affected_vid_pn_source_id == 0")
        .expect("variant arms only single-head-0 commits");
    let arm_at = body
        .find("arm_head(&mut ctx.vblank_chain, 0)")
        .expect("arm seat must arm head 0");
    let awake_at = body
        .find("head_state_is_awake(")
        .expect("arm must be readback-sourced (B3)");
    assert!(
        !body.contains("return INVALID_VIDPN_TOPOLOGY"),
        "variant must never refuse CommitVidPn (B1/B2 held pending G5-7)"
    );
    assert!(
        success_at < consult_at && consult_at < affected_at && affected_at < awake_at && awake_at < arm_at,
        "variant arm order must be SUCCESS ({success_at}) -> consult ({consult_at}) -> affected ({affected_at}) -> readback ({awake_at}) -> arm ({arm_at})"
    );
    // Dominance (G5-7 (6)): the arm block must sit inside the Allow
    // comparison branch — replacing the condition with `true` while
    // keeping the consult call as a statement must fail here.
    let allow_at = body
        .find("== nv_win_core::hw_gate::GateDecision::Allow")
        .expect("arm must ride the Allow comparison, not a bare call");
    assert!(
        consult_at < allow_at && allow_at < arm_at,
        "Allow comparison ({allow_at}) must gate arm ({arm_at})"
    );
    assert!(
        body.contains("affected_vid_pn_source_id == u32::MAX"),
        "ID_ALL must arm like source 0 (F-a)"
    );
    assert!(
        body.contains("set_head_running(&mut ctx.vblank_chain, 0, true)")
            && body.contains("set_head_running(&mut ctx.vblank_chain, 0, false)"),
        "both running arms must exist (B3)"
    );
    assert!(
        body.contains("note_arm_failure(&ctx.vblank_chain)"),
        "arm failures must be counted (F-d)"
    );
    assert!(
        normalized_code(body).contains("klog::record(b,arm_failures,"),
        "arm_failures must be observable on the existing CommitVP record (F-d)"
    );
    assert!(
        body.contains("crate::vblank_chain::unwind_count(&ctx.vblank_chain)"),
        "unwind count must ride the CommitVP b field (existing site)"
    );
    // Control-flow dominance (G5-7 (6), F-A7 seat shape): the Allow
    // verdict must be bound by the exact `consult == Allow`
    // comparison in its let statement (never a bare consult call),
    // the affected predicate must be one if condition (head 0 /
    // ID_ALL, no other disjunction), and the arm must sit inside
    // `if gate_allows` after that header. Replacing the comparison
    // with `true` must fail here.
    let let_end = body[consult_at..]
        .find(';')
        .expect("gate_allows let statement missing")
        + consult_at;
    let let_stmt = &body[consult_at..let_end];
    assert!(
        let_stmt.contains("== nv_win_core::hw_gate::GateDecision::Allow"),
        "gate_allows must be bound by the Allow comparison: {let_stmt}"
    );
    // Exclusivity (Helper-5 O1): the RHS must be the bare comparison —
    // `== Allow || true` keeps the contains() needles above green.
    assert!(
        !let_stmt.contains("||")
            && !let_stmt.contains("&&")
            && !let_stmt.contains("true")
            && !let_stmt.contains("false"),
        "gate_allows RHS must be the bare Allow comparison (no operator/literal weakening): {let_stmt}"
    );
    // No shadow rebinding (Helper-5): a second `let gate_allows = true;`
    // between the comparison and `if gate_allows` would evade every
    // needle above while Rust shadowing gates the arm on a constant.
    // Count binding PATTERNS (text before the let's `=`), so `let mut`,
    // tuple destructures, and any position all count — literal-token
    // needles miss those shadow forms (Helper-5 S2/S3).
    let mut gate_bindings = 0usize;
    for (idx, _) in body.match_indices("let") {
        let pat = body[idx + 3..].split('=').next().unwrap_or("");
        if pat
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|t| t == "gate_allows")
        {
            gate_bindings += 1;
        }
    }
    assert_eq!(
        gate_bindings, 1,
        "exactly one gate_allows binding in the commit handler (no shadow let)"
    );
    let if_at = body[..affected_at]
        .rfind("if parsed")
        .expect("affected if header missing");
    let cond_end = body[affected_at..]
        .find("{\n")
        .expect("affected if-header close missing")
        + affected_at;
    let cond = &body[if_at..cond_end];
    assert!(
        !cond.contains(';'),
        "affected predicate must be one if condition, not statements"
    );
    assert!(
        cond.matches("||").count() == 1
            && cond.contains("|| parsed.affected_vid_pn_source_id == u32::MAX"),
        "affected predicate's only disjunction must be the ID_ALL term (no || bypass)"
    );
    let gate_if_at = body.find("if gate_allows").expect("arm gate if missing");
    assert!(
        consult_at < gate_if_at && gate_if_at < arm_at,
        "Allow comparison ({consult_at}) must gate arm ({arm_at}) via if gate_allows ({gate_if_at})"
    );
    for needle in [
        "affected_vid_pn_source_id == 0",
        "affected_vid_pn_source_id == u32::MAX",
    ] {
        assert!(
            cond.contains(needle),
            "affected predicate term {needle} must be inside the if condition"
        );
    }
    assert!(
        !body.contains("note_flip("),
        "C1 arm seat must not submit flips (that is C2/S3)"
    );
}

#[test]
fn modechange_flush_seat_pinned() {
    // F-A7 (S6): DxgkDdiCommitVidPn flushes queued old-mode tokens
    // BEFORE re-arming head 0 and confirms only after arm + sampler
    // succeed (core decision table in mode_change_model owns the
    // gating). Flips the pre-fix "zero callers" state to exactly one
    // flush and one confirm call site, in this handler only.
    // KNOWN LIMITS: text pins are best-effort — normalization strips
    // comments/strings so needles cannot hide there, but aliasing or
    // indirection could evade them, and source order proves call-site
    // placement, not runtime reachability (the core decision tests
    // own the branch table).
    let start = DXGK_RS
        .find("fn dxgk_ddi_commit_vid_pn(")
        .expect("commit handler missing");
    let rest = &DXGK_RS[start..];
    let end = rest
        .find("\nunsafe extern")
        .expect("commit handler close missing");
    let body = normalized_code(&rest[..end]);
    assert_eq!(
        body.matches("flush_for_mode_change(").count(),
        1,
        "exactly one flush call site in the commit handler"
    );
    assert_eq!(
        body.matches("confirm_mode_change(").count(),
        1,
        "exactly one confirm call site in the commit handler"
    );
    let flush_at = body.find("flush_for_mode_change(").unwrap();
    let arm_at = body.find("arm_head(&mutctx.vblank_chain,0)").unwrap();
    let sample_at = body.find("sample_notifier_snapshot(").unwrap();
    let confirm_at = body.find("confirm_mode_change(").unwrap();
    assert!(
        flush_at < arm_at && arm_at < sample_at && sample_at < confirm_at,
        "seat order must be flush ({flush_at}) -> arm ({arm_at}) -> sample ({sample_at}) -> confirm ({confirm_at})"
    );
    assert!(
        body.contains("should_flush(&inputs)") && body.contains("should_confirm(&inputs,&outcome)"),
        "seat must execute the core mode-change decision table"
    );
    assert_eq!(
        body.matches("note_mode_change_failure(").count(),
        3,
        "flush-fail, no-timing flush-skip and confirm-fail must each count (L3)"
    );
    let whole = normalized_code(DXGK_RS);
    assert_eq!(
        whole.matches("flush_for_mode_change(").count(),
        1,
        "zero flush callers anywhere else in dxgk.rs"
    );
    assert_eq!(
        whole.matches("confirm_mode_change(").count(),
        1,
        "zero confirm callers anywhere else in dxgk.rs"
    );
    // Normalized needle: CommitVP `d` field carries mode-change
    // rejects on the existing record (no klog growth). Windows
    // rustfmt wraps the record call, so match on normalized text.
    let rawn = normalized_code(&rest[..end]);
    assert!(
        rawn.contains("klog::record(b,arm_failures,unwind_count,s2_refusals,mode_change_failures"),
        "CommitVP d field must carry mode_change_failures"
    );
    assert!(
        rawn.contains("mode_change_failure_count(&ctx.vblank_chain)"),
        "CommitVP d source must be the sticky mode-change counter"
    );
}

#[test]
fn stageb_c2_submit_seat_pinned() {
    // Stage B C2 (S3): SetVidPnSourceAddress submits to the flip chain —
    // only under the single gate-6 predicate at 6b, only on an exact
    // registered-buffer hit (never the latest tracked address, A2),
    // format pinned B8G8R8A8 by the C3 contract. Pure queue: no EVO
    // programming (C4) may appear in this handler.
    let start = DXGK_RS
        .find("fn dxgk_ddi_set_vid_pn_source_address(")
        .expect("address handler missing");
    let rest = &DXGK_RS[start..];
    let end = rest
        .find("\nunsafe extern")
        .expect("address handler close missing");
    let body = &rest[..end];
    let latch_at = body
        .find("note_source_address(")
        .expect("latch seat missing");
    let consult_at = body
        .find("consult_gate6(nv_win_core::hw_gate::Gate6Stage::FlipChain)")
        .expect("submit seat must consult gate 6b");
    let allow_at = body
        .find("== nv_win_core::hw_gate::GateDecision::Allow")
        .expect("submit must ride the Allow comparison (dominance pin)");
    let armed_at = body
        .find("head_armed(&ctx.vblank_chain, 0)")
        .expect("submit-or-fail must predicate on armed head (B5)");
    let running_at = body
        .find("head_running(&ctx.vblank_chain, 0)")
        .expect("predicate must include running head (F-b)");
    let lookup_at = body
        .find("registered_buffer_at(")
        .expect("submit seat must do exact registration lookup");
    let flip_at = body
        .find("submit_flip(")
        .expect("submit seat must call submit_flip (CP-1 queue-first)");
    let became_at = body
        .find("0 if out.became_head")
        .expect("program-ahead must gate on became_head");
    let program_at = body
        .find("program_and_ack_head(")
        .expect("became-head path must program ahead");
    assert!(
        consult_at < allow_at
            && allow_at < armed_at
            && armed_at < running_at
            && running_at < lookup_at
            && lookup_at < flip_at
            && flip_at < became_at
            && became_at < program_at
            && program_at < latch_at,
        "submit order must be consult ({consult_at}) -> Allow ({allow_at}) -> armed ({armed_at}) -> running ({running_at}) -> lookup ({lookup_at}) -> submit_flip ({flip_at}) -> became_head ({became_at}) -> program ({program_at}) -> latch ({latch_at})"
    );
    // Wrapper ordering (s11.4): push -> sample -> ack; refusal
    // consumes the chain's synchronous batch at the seat.
    let ws = VBLANK_RS
        .find("pub fn program_and_ack_head(")
        .expect("program_and_ack_head wrapper missing");
    let wrest = &VBLANK_RS[ws..];
    let we = wrest.find("\n}\n").expect("wrapper close missing");
    let wbody = &wrest[..we];
    let push_at = wbody
        .find("call_program_seat(")
        .expect("wrapper must push via the outlined C4 seat shim");
    let sample_at = wbody
        .find("sample_notifier_snapshot(state)")
        .expect("wrapper must sample after push");
    let ack_at = wbody
        .find("note_program_accepted(cur.0)")
        .expect("wrapper must ack after sample");
    assert!(
        push_at < sample_at && sample_at < ack_at,
        "wrapper order must be push ({push_at}) -> sample ({sample_at}) -> ack ({ack_at})"
    );
    assert!(
        wbody.contains("consume_refusal_batch(state, out, cur.0)"),
        "wrapper must refuse via the outlined batch consumer"
    );
    let cs = VBLANK_RS
        .find("fn consume_refusal_batch(")
        .expect("refusal consumer missing");
    let crest = &VBLANK_RS[cs..];
    let ce = crest.find("\n}\n").expect("consumer close missing");
    assert!(
        crest[..ce].contains("note_program_refused_into(token, ts, scratch)"),
        "consumer must use the scratch-batch _into refusal API"
    );
    let shim_at = VBLANK_RS
        .find("fn call_program_seat(")
        .expect("outlined C4 seat shim missing");
    let shim_rest = &VBLANK_RS[shim_at..];
    let shim_end = shim_rest.find("\n}\n").expect("shim close missing");
    assert!(
        shim_rest[..shim_end].contains("on_program_flip("),
        "shim must call the C4 seat"
    );
    // Control-flow dominance (G5-7 (6)): every conjunct must sit
    // INSIDE the `if` header slice — a mutant keeping the calls as
    // statements behind `if true` must fail here. Anchored at the
    // `if` keyword; any statement terminator inside fails the pin.
    let if_at = body[..consult_at]
        .rfind("if ctx")
        .expect("submit if header missing");
    let cond_end = body[consult_at..]
        .find("{\n")
        .expect("submit if-header close missing")
        + consult_at;
    let cond = &body[if_at..cond_end];
    assert!(
        !cond.contains(';'),
        "submit predicate must be one if condition, not statements"
    );
    assert!(
        !cond.contains("||") && !cond.contains("!crate::vblank_chain::"),
        "submit predicate must be a pure && chain (no || bypass, no negated conjunct)"
    );
    // Positive form (recheck #3): the WHOLE normalized condition must
    // equal the expected conjunct chain — equality-negation, dropped
    // conjuncts, or operator swaps all change the normalized text.
    let normalized: String = cond.split_whitespace().collect::<Vec<_>>().join(" ");
    let expected = "if ctx .present_gate .consult_gate6(nv_win_core::hw_gate::Gate6Stage::FlipChain) == nv_win_core::hw_gate::GateDecision::Allow && crate::vblank_chain::head_armed(&ctx.vblank_chain, 0) && crate::vblank_chain::head_running(&ctx.vblank_chain, 0)";
    assert_eq!(
        normalized, expected,
        "submit condition must be exactly the 3-conjunct && chain (head bypasses ready via became_head program path)"
    );
    for needle in ["GateDecision::Allow", "head_armed(", "head_running("] {
        assert!(
            cond.contains(needle),
            "submit predicate conjunct {needle} must be inside the if condition"
        );
    }
    assert!(
        body.contains("ret.raw()") && !body.contains("st.raw()"),
        "handler must return the submit-seat status (ret), not st (F-b)"
    );
    assert!(
        body.contains("NtStatus::INSUFFICIENT_RESOURCES")
            && body.contains("NtStatus::INVALID_PARAMETER"),
        "submit-or-fail must map errors (B5), never SUCCESS-without-submit"
    );
    assert!(
        body.contains("PresentFormat::B8G8R8A8"),
        "C2 format must stay pinned B8G8R8A8 until C3 desc decode"
    );
    assert!(
        !body.contains("iso_program_for("),
        "C2 submit seat must not program EVO (that is C4)"
    );
    // Lookup + publish discipline in the chain module.
    assert!(
        VBLANK_RS.contains("pub fn registered_buffer_at("),
        "registered_buffer_at seat missing"
    );
    assert!(
        VBLANK_RS.contains("pub fn head_armed("),
        "head_armed seat missing (B5 predicate)"
    );
    assert!(
        VBLANK_RS.contains("FlipChainError::BufferInUse"),
        "note_flip must map busy/queue-full to code 4 (B5; BatchFull is unreachable in submit)"
    );
    for seat in [
        "pub fn head_running(",
        "pub fn completion_ready(",
        "pub fn registration_ready(",
        "pub fn program_flip_ready(",
    ] {
        assert!(VBLANK_RS.contains(seat), "{seat} predicate seat missing");
    }
    for seat in ["pub fn register_buffer(", "pub fn note_buffer_resident("] {
        let s = VBLANK_RS.find(seat).expect("registration seat missing");
        let r = &VBLANK_RS[s..];
        let e = r.find("\n}\n").expect("registration seat close missing");
        assert!(
            r[..e].contains("publish(state)"),
            "{seat} must publish so the ISR proof snapshot refreshes"
        );
    }
}

#[test]
fn stageb_readiness_lifecycle_pinned() {
    // Audit F-b durable invariant: registration/program-flip readiness
    // must not survive Stop/TDR/restart. Each lifecycle seat body must
    // call the shared clear; the setters must have no call sites yet
    // (sole-writer discipline until the C3/C4 seats land, which must
    // update this pin to their own file).
    for (seat, call) in [
        (
            "pub fn stop_vblank(",
            "\n    clear_readiness(state, ClearReason::Stop, true);\n",
        ),
        (
            "pub fn tdr_reset(",
            "\n    clear_readiness(state, ClearReason::TdrReset, true);\n",
        ),
        (
            "pub fn restart_after_tdr(",
            "\n    clear_readiness(state, ClearReason::Restart, false);\n",
        ),
    ] {
        let s = VBLANK_RS.find(seat).expect("lifecycle seat missing");
        let r = &VBLANK_RS[s..];
        let e = r.find("\n}\n").expect("lifecycle seat close missing");
        assert!(
            r[..e].contains(call),
            "{seat} must clear executor readiness as a top-level statement (F-b invariant; dead-branch wraps fail)"
        );
    }
    assert!(
        VBLANK_RS.contains("fn clear_readiness("),
        "shared readiness-clear helper missing"
    );
    assert!(
        !DXGK_RS.contains("note_program_flip_ready(")
            && !AMPERE_RS.contains("note_program_flip_ready(")
            && !NOTIFIER_BIND_RS.contains("note_program_flip_ready("),
        "note_program_flip_ready( must stay out of DDI/S2/binding modules"
    );
    // FLIP-5 C4 seat: exactly one true caller, inside the Allow path,
    // ordered AFTER the executor push call (F-A9 push-success only).
    let fln = normalized_code(FLIP_PROGRAM_RS);
    assert_eq!(
        fln.matches("note_program_flip_ready(state,true)").count(),
        1,
        "C4 seat must have exactly one readiness true caller"
    );
    let push_at = fln
        .find("publish_interlocked_pair(")
        .expect("C4 executor push call missing");
    let ready_at = fln
        .find("note_program_flip_ready(state,true)")
        .expect("C4 readiness call missing");
    assert!(
        push_at < ready_at,
        "F-A9: readiness true call must sit after the executor push"
    );
    // FLIP-4 S1b binding executor seat: the two notifier binding setters
    // and the registration-ready bit now have exactly one caller module
    // (`dxgk/notifier_bind.rs`), never the DDI root or the S2 executor.
    assert!(
        !DXGK_RS.contains("note_registration_ready(")
            && !AMPERE_RS.contains("note_registration_ready(")
            && !DXGK_RS.contains("note_notifier_binding(")
            && !AMPERE_RS.contains("note_notifier_binding("),
        "binding/registration setters stay out of dxgk.rs/ampere.rs (seat module only)"
    );
    assert_eq!(
        NOTIFIER_BIND_RS.matches("note_registration_ready(").count(),
        1,
        "registration-ready has exactly one seat caller"
    );
    assert_eq!(
        NOTIFIER_BIND_RS.matches("note_notifier_binding(").count(),
        3,
        "binding seat calls the binding setter for withdraw, publish and refusal clear"
    );
    assert_eq!(
        NOTIFIER_BIND_RS.matches("note_notifier_mapped(").count(),
        1,
        "mapped VA publish has exactly one seat caller"
    );
}

/// TDR R1/R4 kernel-seat pins (spec `docs/TDR_RECOVERY_KERNEL_SPEC.md`
/// §7): the discarded `restart_after_tdr` code is logged, `TdrRst`
/// carries the drain count, `ResetEngine` fails honestly instead of
/// returning fence 0 and clamps into the fence window, and slots
/// 73/74 carry `offset_of!` asserts. Whitespace-squashed matching so
/// rustfmt line splits cannot evade the pins.
#[test]
fn tdr_r1_r4_kernel_seats_pinned() {
    fn squash(s: &str) -> String {
        s.chars().filter(|c| !c.is_whitespace()).collect()
    }
    fn segment<'a>(src: &'a str, needle: &str) -> &'a str {
        let start = src.find(needle).expect("seat missing");
        let rest = &src[start..];
        let end = rest[1..]
            .find("\nunsafe extern")
            .map(|e| e + 1)
            .unwrap_or(rest.len());
        &rest[..end]
    }
    let dxgk = squash(DXGK_RS);
    // Slot asserts 73/74 (+0x248/+0x250).
    for pin in [
        "offset_of!(DriverInitializationData,dxgk_ddi_query_engine_status)==0x248",
        "offset_of!(DriverInitializationData,dxgk_ddi_reset_engine)==0x250",
    ] {
        assert!(dxgk.contains(pin), "missing slot assert: {pin}");
    }
    // R1: tdr_reset returns the retired count; ResetFromTimeout logs
    // it through the core record; the all-zero TdrRst is gone.
    assert!(
        squash(VBLANK_RS).contains("pubfntdr_reset(state:&mutVblankChainState)->u64"),
        "vblank_chain::tdr_reset must return the retired count (R1)"
    );
    let reset_seg = squash(segment(DXGK_RS, "fn dxgk_ddi_reset_from_timeout("));
    assert!(
        reset_seg.contains("letretired=crate::vblank_chain::tdr_reset(&mutctx.vblank_chain);"),
        "ResetFromTimeout must capture the drain-retired count (R1)"
    );
    assert!(
        reset_seg.contains("klog::record(b\"TdrRst\",rec_a,rec_b,rec_c,rec_d);"),
        "ResetFromTimeout must log the populated TdrRst record (R1)"
    );
    assert!(
        !dxgk.contains("klog::record(b\"TdrRst\",0,0,0,0);"),
        "all-zero TdrRst record must stay gone (R1)"
    );
    // R1: restart code captured and logged in TdrPlan.d; no discard.
    let restart_seg = squash(segment(DXGK_RS, "fn dxgk_ddi_restart_from_timeout("));
    assert!(
        restart_seg.contains(
            "letrestart_code=crate::vblank_chain::restart_after_tdr(&mutctx.vblank_chain);"
        ),
        "RestartFromTimeout must capture restart_after_tdr's code (R1)"
    );
    assert!(
        restart_seg.contains("klog::record(b\"TdrPlan\",tdr_to,tdr_len,1,restart_code);"),
        "RestartFromTimeout must log restart_code in TdrPlan.d (R1)"
    );
    assert!(
        !dxgk.contains("let_=crate::vblank_chain::restart_after_tdr"),
        "restart_after_tdr result must not be discarded (R1)"
    );
    // R4: core verdict + honest failure + pre-clamp window logged;
    // the raw candidate write is gone.
    let engine_seg = squash(segment(DXGK_RS, "fn dxgk_ddi_reset_engine("));
    for pin in [
        "nv_win_core::tdr_recovery::reset_engine_verdict(",
        "NtStatus::UNSUCCESSFUL.raw()",
        "pack_fence_window(last_notified,last_submitted)",
        "ctx.state_lock.lock_raise_to_dpc()",
    ] {
        assert!(engine_seg.contains(pin), "ResetEngine missing: {pin}");
    }
    assert!(
        !engine_seg.contains("*w.add(2)=last_fence"),
        "ResetEngine must not write the raw unclamped candidate (R4)"
    );
}

#[test]
fn stageb_s1b_sampler_pinned() {
    // S1b sampler seat (plan s10/OQ-W1): bounded read-only BAR1
    // snapshot. Bound-gate first (default no-op), exactly four
    // volatile reads at dword offsets 0..4, validity from decode,
    // no writes through the mapping, pre-mapped VA only (F-A2).
    let s = VBLANK_RS
        .find("pub fn sample_notifier_snapshot(")
        .expect("S1b sampler seat missing");
    let r = &VBLANK_RS[s..];
    let e = r.find("\n}\n").expect("S1b sampler close missing");
    let body = &r[..e];
    let mapped_at = body
        .find("notifier_mapped_va != 0")
        .expect("sampler must branch on the pre-mapped VA");
    let first_read_at = body
        .find("read_volatile")
        .expect("sampler must perform volatile reads on the mapped path");
    assert!(
        mapped_at < first_read_at,
        "mapped branch ({mapped_at}) must precede the reads ({first_read_at})"
    );
    assert!(
        !body.contains("MmMapIoSpaceEx") && !body.contains("MmUnmapIoSpace"),
        "sampler must never map on demand in lock-held slices (F-A2/s11.4)"
    );
    assert_eq!(
        body.matches("read_volatile").count(),
        4,
        "sampler must perform exactly four bounded reads on the mapped path"
    );
    for off in ["add(1)", "add(2)", "add(3)"] {
        assert!(body.contains(off), "sampler must read dword offset {off}");
    }
    assert!(
        body.contains("decode_notifier(NotifierClass::C67dCore, &words).is_ok()"),
        "snapshot validity must come from decode (stale-FINISHED guard)"
    );
    assert!(
        body.contains("note_notifier_snapshot(state, NotifierClass::C67dCore, words, valid)"),
        "sampler must publish via the snapshot seat"
    );
    assert!(
        VBLANK_RS.contains("IRQL: DISPATCH_LEVEL under `state_lock` (C1 arm seat and"),
        "sampler IRQL doc must state the DISPATCH-under-lock contract (F1)"
    );
    assert!(
        !body.contains("write_volatile")
            && !body.contains(".write32(")
            && !body.contains(".write64("),
        "sampler must never write through the mapping"
    );
    // Call site: inside the C1 arm block, after arm_head.
    let arm_at = DXGK_RS
        .find("arm_head(&mut ctx.vblank_chain, 0)")
        .expect("arm seat missing");
    let sample_at = DXGK_RS
        .find("sample_notifier_snapshot(&mut ctx.vblank_chain)")
        .expect("S1b call site missing");
    assert!(
        arm_at < sample_at,
        "sampler must run inside the arm block after arm_head"
    );
    // Containment (F5): the call must sit INSIDE the Allow+affected
    // arm block, after the awake/running handling — the block must
    // not have closed (8-space close) before the sampler call.
    let consult_at = DXGK_RS
        .find("consult_gate6(nv_win_core::hw_gate::Gate6Stage::StaticScanout)")
        .expect("arm consult missing");
    let cond_end = DXGK_RS[consult_at..]
        .find("{\n")
        .expect("arm block open missing")
        + consult_at;
    let segment = &DXGK_RS[cond_end..sample_at];
    assert!(
        segment.contains("set_head_running(&mut ctx.vblank_chain, 0, false)"),
        "sampler must run after the awake/running handling"
    );
    assert!(
        !segment.contains("\n        }\n"),
        "sampler must be inside the arm block (block must not close before it)"
    );
    // Default state: binding starts unbound; readiness clears it.
    let init_at = VBLANK_RS
        .find("notifier_record_pa), 0")
        .expect("binding must init unbound (default no-op)");
    assert!(init_at > 0);
    let clear_at = VBLANK_RS
        .find("fn clear_readiness(")
        .expect("clear_readiness missing");
    let clear_body = &VBLANK_RS[clear_at..];
    let clear_end = clear_body.find("\n}\n").expect("clear close missing");
    assert!(
        clear_body[..clear_end].contains("notifier_record_pa = 0"),
        "readiness clear must unbind the sampler"
    );
    assert!(
        clear_body[..clear_end].contains("state.readiness.clear(reason)"),
        "readiness clear must delegate to the core clear (F4)"
    );
    assert!(
        clear_body[..clear_end].contains("state.chain.note_notifier_unbound()"),
        "readiness clear must unbind the chain epoch when requested (seam)"
    );
    // Setter unbind must invalidate too (F4), not just zero the PA.
    let set_at = VBLANK_RS
        .find("pub(crate) fn note_notifier_binding(")
        .expect("binding setter missing");
    let set_rest = &VBLANK_RS[set_at..];
    let set_end = set_rest.find("\n}\n").expect("setter close missing");
    let set_body = &set_rest[..set_end];
    assert!(
        set_body.contains("state.chain.note_notifier_bound()")
            && set_body.contains(".note_bound(NotifierClass::C67dCore, generation)"),
        "bind must bridge the chain epoch into readiness (seam adoption)"
    );
    assert!(
        set_body.contains("state.chain.note_notifier_unbound()")
            && set_body.contains("ClearReason::Unbind"),
        "unbind via setter must unbind the chain and clear readiness (F4)"
    );
    let bound_at = set_body
        .find("note_notifier_bound()")
        .expect("setter must bump the chain epoch on bind");
    let publish_at = set_body
        .find("publish(state)")
        .expect("setter must publish after bridging");
    assert!(
        bound_at < publish_at,
        "epoch bridge ({bound_at}) must precede publish ({publish_at})"
    );
}

#[test]
fn stageb_pik2_feed_pinned() {
    // OQ-W1 adoption (same-stack rule): the kernel feeds
    // flip-retire-pending from FlipChain::head_queued() truth —
    // in publish() BEFORE proof_snapshot(), and per-entry in
    // drain_one BEFORE the replay. Dropping either feed, or
    // feeding after the snapshot, must fail here.
    let ps = VBLANK_RS
        .find("\npub(crate) fn publish(state: &mut VblankChainState)")
        .expect("publish seat missing");
    let prest = &VBLANK_RS[ps..];
    let pe = prest.find("\n}\n").expect("publish close missing");
    let pbody = &prest[..pe];
    let feed_at = pbody
        .find("set_flip_retire_pending(fc.head_queued())")
        .expect("publish must feed flip-retire-pending");
    assert!(
        pbody.contains("if let Some(fc) = state.flip_chain.as_ref()"),
        "publish must feed only when the flip chain exists (Hardening minor)"
    );
    let snap_at = pbody
        .find(".proof_snapshot(")
        .expect("proof snapshot construction missing");
    assert!(
        feed_at < snap_at,
        "feed ({feed_at}) must precede proof_snapshot ({snap_at})"
    );
    assert!(
        pbody.contains("fc.head_queued()"),
        "publish feed must derive from FlipChain::head_queued()"
    );
    let ds = VBLANK_RS
        .find("fn drain_one(")
        .expect("drain_one seat missing");
    let drest = &VBLANK_RS[ds..];
    let de = drest.find("\n}\n").expect("drain_one close missing");
    let dbody = &drest[..de];
    let dfeed_at = dbody
        .find("set_flip_retire_pending(fc.head_queued())")
        .expect("drain_one must refresh flip-retire-pending per entry");
    assert!(
        dbody.contains("if let Some(fc) = state.flip_chain.as_ref()"),
        "drain feed must apply only when the flip chain exists (Hardening minor)"
    );
    let replay_at = dbody
        .find("hardware_vblank_proven_ts(")
        .expect("drain replay missing");
    assert!(
        dfeed_at < replay_at,
        "per-entry feed ({dfeed_at}) must precede replay ({replay_at})"
    );
    assert!(
        dbody.contains("fc.head_queued()"),
        "drain feed must derive from FlipChain::head_queued()"
    );
    // Generation-aware ring (seam adoption + G5-7 Ruling 4): ISR
    // pushes carry the chain u64 binding generation and the drain
    // pops with generation + currency check.
    assert!(
        VBLANK_RS
            .contains("try_push_with_binding(entry, state.chain.current_binding_generation())"),
        "ISR push must carry the binding generation"
    );
    assert!(
        VBLANK_RS.contains("pop_with_binding()")
            && VBLANK_RS.contains(
                "binding_is_current(generation, state.chain.current_binding_generation())"
            ),
        "drain pop must be generation-aware with currency check"
    );
}

/// G5-7 Ruling 4 kernel pin: the kernel seats must carry the full u64
/// binding generation (never-reset counter + current-generation view),
/// not the legacy u32 epoch alias (E1 kernel adaptation landed with
/// the core widening; this pin guards against regressing to the alias).
#[test]
fn vblank_chain_binding_generation_needles() {
    assert!(
        VBLANK_RS
            .contains("try_push_with_binding(entry, state.chain.current_binding_generation())"),
        "ISR push must carry the full u64 binding generation"
    );
    assert!(
        VBLANK_RS.contains("binding_is_current(epoch, state.chain.current_binding_generation())")
            || VBLANK_RS.contains(
                "binding_is_current(generation, state.chain.current_binding_generation())"
            ),
        "DPC pop must check the full u64 generation"
    );
    assert!(
        VBLANK_RS.contains(
            "state.readiness.binding_generation() == state.chain.current_binding_generation()"
        ),
        "sampler gate must compare full u64 generations"
    );
    assert!(
        !VBLANK_RS.contains("state.chain.notifier_binding_epoch()"),
        "no legacy u32 epoch alias remains in the kernel seats"
    );
    assert!(
        VBLANK_RS.contains("state.chain.current_binding_generation() != 0"),
        "sampler gate must refuse the zero generation (0 == 0 is not current)"
    );
}

/// Gate-9 allowlist needle (Hardening minor, S2/C4 source-pin style):
/// `ampere_evo_gates` must fail closed on the action domain BEFORE
/// any work — the allowlist `matches!` sits before the first
/// `ampere_evo_classes` call in the function body, and
/// LegacyExperimentDenied is NOT in it. Mutants: M1 (delete early
/// return) and M3 (add LegacyExperimentDenied to allowlist) both
/// break these needles.
#[test]
fn gate9_allowlist_early_return_before_any_work() {
    let body_start = AMPERE_RS
        .find("fn ampere_evo_gates(")
        .expect("ampere_evo_gates present");
    let body = &AMPERE_RS[body_start..];
    let allowlist_at = body
        .find("EvoGateAction::Probe")
        .expect("allowlist present");
    let classes_at = body
        .find("self.ampere_evo_classes(")
        .expect("classes call present");
    assert!(
        allowlist_at < classes_at,
        "allowlist guard must precede ampere_evo_classes (placement pin)"
    );
    let guard = &body[..classes_at];
    for allowed in [
        "EvoGateAction::Probe",
        "EvoGateAction::AllocateChannels",
        "EvoGateAction::NopKick",
        "EvoGateAction::LegacyBareUpdate",
    ] {
        assert!(guard.contains(allowed), "allowlist missing {allowed}");
    }
    assert!(
        !guard.contains("EvoGateAction::LegacyExperimentDenied"),
        "LegacyExperimentDenied must NOT be allowlisted (M3 mutant)"
    );
    assert!(
        guard.contains("return;"),
        "early return present (M1 mutant)"
    );
    // Kick/word choices keyed on action, not raw gate thresholds.
    assert!(body.contains("action == EvoGateAction::LegacyBareUpdate"));
    assert!(body.contains("EvoGateAction::NopKick | EvoGateAction::LegacyBareUpdate"));
}

#[test]
fn kernel_cp_adoption_present() {
    // CP adoption landed (S3): the kernel seat now calls the
    // program-ahead ack APIs (submit_with_head in vblank_chain,
    // ack/refusal in the wrapper) instead of the legacy path.
    assert!(
        VBLANK_RS.contains("submit_with_head"),
        "kernel adoption must call submit_with_head"
    );
    assert!(
        VBLANK_RS.contains("note_program_accepted") && VBLANK_RS.contains("note_program_refused"),
        "kernel adoption must call ack/refusal"
    );
    assert!(
        DXGK_RS.contains("program_and_ack_head("),
        "dxgk submit seat must drive program-ahead"
    );
}

#[test]
fn kernel_cp_adoption_wired() {
    // Adoption landed (S3): kernel-wddm sources now call the ack
    // APIs (the pre-adoption absence gate inverts here).
    fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../kernel-wddm/src");
    let mut files = Vec::new();
    walk(&root, &mut files);
    assert!(
        !files.is_empty(),
        "kernel-wddm/src not found: {}",
        root.display()
    );
    let mut found = 0usize;
    let mut legacy_calls = 0usize;
    for file in files {
        let src = fs::read_to_string(&file).unwrap_or_default();
        for needle in [
            "submit_with_head",
            "note_program_accepted",
            "note_program_refused",
        ] {
            if src.contains(needle) {
                found += 1;
            }
        }
        legacy_calls += src.matches(".submit(").count();
    }
    assert_eq!(
        legacy_calls, 0,
        "kernel must not call legacy FlipChain::submit() (adoption uses submit_with_head only)"
    );
    assert!(
        found >= 3,
        "kernel adoption callers missing (submit_with_head + ack + refused)"
    );
}

#[test]
fn cp_symbols_survive_seam_merges() {
    // CP-only source needle (no S2 symbols): the program-ahead API and
    // the legacy/option-(a) path must survive seam rebases.
    for needle in [
        "pub fn submit_with_head",
        "pub struct SubmitResult",
        "pub enum ProgramState",
        "pub fn note_program_accepted",
        "pub fn note_program_refused",
        "pub fn note_program_refused_into",
        "program_state_invalid",
    ] {
        assert!(
            FLIP_CHAIN_RS.contains(needle),
            "CP needle missing after seam merge: {needle}"
        );
    }
}

/// Strip comments + string/char contents and all whitespace so
/// source pins match code tokens only: comments/strings cannot
/// smuggle needles, and alias spellings (`(*state).field`,
/// spaced macro calls, casts) survive normalization.
fn normalized_code(src: &str) -> String {
    let bytes: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut i = 0usize;
    let mut depth = 0usize;
    while i < bytes.len() {
        let c = bytes[i];
        let n = bytes.get(i + 1).copied();
        if depth > 0 {
            if c == '/' && n == Some('*') {
                depth += 1;
                i += 2;
            } else if c == '*' && n == Some('/') {
                depth -= 1;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if c == '/' && n == Some('/') {
            while i < bytes.len() && bytes[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && n == Some('*') {
            depth = 1;
            i += 2;
            continue;
        }
        if c == '"' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == '\\' {
                    i += 2;
                } else if bytes[i] == '"' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if c == '\'' {
            // Char literal (incl. escapes) only when it really
            // looks like one; lifetimes pass through untouched.
            let looks_char = matches!((n, bytes.get(i + 2)), (Some('\\'), _) | (_, Some('\'')));
            if looks_char {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == '\\' {
                        i += 2;
                    } else if bytes[i] == '\'' {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
                continue;
            }
            out.push(c);
            i += 1;
            continue;
        }
        if !c.is_whitespace() {
            out.push(c);
        }
        i += 1;
    }
    out
}

#[test]
fn stageb_scratch_no_alias_pinned() {
    // P2/P3 (G5-7 delta, Orch A/B tickets): feed_flip_chain
    // iterates the vblank batch held in the feed scratch across
    // program_and_ack_head; the refusal path must NEVER directly
    // reference that scratch in its own body (clobber => double-counted retires,
    // duplicate pushes). Distinct wrapper newtypes per field +
    // comment-stripped normalized needles (exact-substring pins
    // were evadable via `(*state).field` + a needle comment).
    // Kernel lib tests are E0152-blocked on host: this pin +
    // mutant is the executable evidence; core refusal semantics
    // are behaviorally covered by flip_chain_model tests.
    assert!(
        VBLANK_RS.contains("flip_batch_scratch: FlipBatchScratch"),
        "feed scratch field must use the FlipBatchScratch newtype"
    );
    assert!(
        VBLANK_RS.contains("flip_refusal_scratch: FlipRefusalScratch"),
        "refusal scratch field must use the FlipRefusalScratch newtype"
    );
    let whole = normalized_code(VBLANK_RS);
    assert!(
        whole.contains("addr_of_mut!((*dst).flip_batch_scratch)"),
        "init_in_place must initialize the feed scratch field"
    );
    assert!(
        whole.contains("addr_of_mut!((*dst).flip_refusal_scratch)"),
        "init_in_place must initialize the refusal scratch field"
    );
    // P3 helper scan (whole file): owner-site counts are exact, so
    // an out-of-body helper returning either scratch goes RED.
    assert_eq!(
        whole.matches("flip_batch_scratch.0").count(),
        3,
        "feed scratch .0 borrows must be exactly feed/drain/flush (P3)"
    );
    assert_eq!(
        whole.matches("flip_refusal_scratch.0").count(),
        1,
        "refusal scratch .0 borrow must be exactly the consume site (P3)"
    );
    // Accessor-split scan (P3 residual): total field-token counts
    // are exact too, so a helper that splits field from `.0`
    // (addr_of_mut!(state.flip_batch_scratch) then .0 via a temp)
    // still adds a token and goes RED. Claim scope: helpers that
    // add an owner site — not a runtime aliasing proof.
    assert_eq!(
        whole.matches("flip_batch_scratch").count(),
        5,
        "feed scratch token owner sites must be exactly: field decl, init_in_place, feed_flip_chain, drain_flip_count, flush_for_mode_change (P3)"
    );
    assert_eq!(
        whole.matches("flip_refusal_scratch").count(),
        3,
        "refusal scratch token owner sites must be exactly: field decl, init_in_place, consume_refusal_batch (P3)"
    );
    let feed_at = VBLANK_RS
        .find("fn feed_flip_chain(")
        .expect("feed_flip_chain missing");
    let feed = &VBLANK_RS[feed_at..];
    let feed_end = feed
        .find("\n/// Post-unlock emit phase")
        .expect("feed end missing");
    let feed_norm = normalized_code(&feed[..feed_end]);
    assert!(
        feed_norm.contains("state.flip_batch_scratch.0"),
        "feed must read the vblank batch from the feed scratch"
    );
    assert!(
        !feed_norm.contains("flip_refusal_scratch"),
        "feed must not directly reference the refusal scratch in this body"
    );
    let cons_at = VBLANK_RS
        .find("fn consume_refusal_batch(")
        .expect("consume_refusal_batch missing");
    let cons = &VBLANK_RS[cons_at..];
    let cons_end = cons
        .find("\n///")
        .expect("consume_refusal_batch end missing");
    let cons_norm = normalized_code(&cons[..cons_end]);
    assert!(
        cons_norm.contains("state.flip_refusal_scratch.0"),
        "refusal consumption must write the dedicated refusal scratch"
    );
    assert_eq!(
        cons_norm.matches("flip_refusal_scratch").count(),
        1,
        "refusal scratch token must appear exactly once (the borrow)"
    );
    assert!(
        !cons_norm.contains("flip_batch_scratch"),
        "refusal consumption must never directly reference the feed scratch in this body (P2/P3)"
    );
}

#[test]
fn stageb_rearm_site_pinned() {
    // Re-arm single-call-site rule (Orch A ruling): exactly ONE
    // `note_notifier_rearmed(` call site in kernel-wddm, in the
    // publish/ack path. FLIP-4 lands it in `program_and_ack_head`
    // BEFORE the C4 seat push (order re-arm -> push -> sample -> ack;
    // unreachable today behind the deny gates/SEAT_OK never returned).
    fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../kernel-wddm/src");
    let mut files = Vec::new();
    walk(&root, &mut files);
    assert!(
        !files.is_empty(),
        "kernel-wddm/src not found: {}",
        root.display()
    );
    let mut sites = 0usize;
    for file in files {
        let src = fs::read_to_string(&file).unwrap_or_default();
        sites += src.matches("note_notifier_rearmed(").count();
    }
    assert_eq!(
        sites, 1,
        "re-arm call site must be exactly one kernel site (publish/ack path)"
    );
    let seat_fn_at = VBLANK_RS
        .find("pub fn program_and_ack_head(")
        .expect("program_and_ack_head missing");
    let rearm_at = VBLANK_RS
        .find("state.chain.note_notifier_rearmed();")
        .expect("re-arm call site missing from vblank_chain");
    let push_at = VBLANK_RS[seat_fn_at..]
        .find("call_program_seat(")
        .map(|o| o + seat_fn_at)
        .expect("seat push call missing from program_and_ack_head");
    let ok_at = VBLANK_RS[seat_fn_at..]
        .find("verdict == crate::flip_program::SEAT_OK")
        .map(|o| o + seat_fn_at)
        .expect("SEAT_OK arm missing");
    let sample_at = VBLANK_RS[seat_fn_at..]
        .find("sample_notifier_snapshot(state);")
        .map(|o| o + seat_fn_at)
        .expect("sampler call missing");
    let ack_at = VBLANK_RS[seat_fn_at..]
        .find("note_program_accepted(cur.0)")
        .map(|o| o + seat_fn_at)
        .expect("ack call missing");
    assert!(
        seat_fn_at < rearm_at
            && rearm_at < push_at
            && push_at < ok_at
            && ok_at < sample_at
            && sample_at < ack_at,
        "publish/ack order must be re-arm -> seat push -> SEAT_OK -> sampler -> ack"
    );
}

#[test]
fn c3_s2_symbols_survive_core_merges() {
    // S2-only source needle on the L1 layer: the guard logic for the
    // certificate/alias/format/occupied-slot must survive merges.
    for needle in [
        "pub fn unregister_buffer",
        "pub struct ProofInvalidation",
        "pub source_id: u32",
        "pub pa: u64",
        "pub size_bytes: u64",
        "AliasedBuffer",
        "UnsupportedFormat",
        "FormatMismatch",
        "slot.backing.is_some()",
        "ranges_overlap",
    ] {
        assert!(
            FLIP_CHAIN_RS.contains(needle) || SCANOUT_PRESENTER_RS.contains(needle),
            "S2 needle missing after merge: {needle}"
        );
    }
}

#[test]
fn stageb_s2_skeleton_pinned() {
    // S2 skeleton (plan s10.2): permit-first executor; steps 1-3
    // deny-stubbed (sole `2` return), step 4 non-mutating
    // validation shell, step 5 real chain registration
    // (impl/s2-register-seat) — unreachable while steps 2-3 deny
    // and the StaticScanout consult denies. NOTHING reachable
    // may touch hardware; real steps land per-stage with their
    // own pins and replace the stubs one at a time.
    let s = AMPERE_RS
        .find("fn ampere_s2_register_scanout(")
        .expect("S2 skeleton executor missing");
    let r = &AMPERE_RS[s..];
    let e = r.find("\n    }\n").expect("S2 skeleton close missing");
    let body = &r[..e];
    let consult_at = body
        .find("consult_gate6(nv_win_core::hw_gate::Gate6Stage::StaticScanout)")
        .expect("skeleton must consult gate 6a first");
    assert!(
        body.contains("GateDecision::Allow"),
        "skeleton must ride the Allow comparison"
    );
    // Consult must be the FIRST executable statement (comments and
    // blank lines only may precede it) — statement-prefix mutants
    // that pre-run logic before the permit check must fail (P1).
    let open_at = body.find("{\n").expect("executor body open missing");
    let consult_line_at = body[..consult_at].rfind('\n').map(|i| i + 1).unwrap_or(0);
    for line in body[open_at + 2..consult_line_at].lines() {
        let t = line.trim();
        assert!(
            t.is_empty() || t.starts_with("//"),
            "consult must be the first executable statement, found: {t}"
        );
    }
    let mut prev = consult_at;
    for step in [
        "ampere_s2_step1_alloc_pin(state, request)",
        "ampere_s2_step2_gmmu_map(cap, request)",
        "ampere_s2_step3_ctxdma_bind(cap, request)",
        "ampere_s2_step4_plan_shell(request)",
        "ampere_s2_step5_register(state, request)",
    ] {
        let at = body
            .find(step)
            .unwrap_or_else(|| panic!("executor must call {step} in order"));
        assert!(
            at > prev,
            "step order violated at {step} ({at} after {prev})"
        );
        prev = at;
    }
    for (step, needle) in [
        (
            "fn ampere_s2_step2_gmmu_map(",
            "ampere_s2_step2_impl(cap,request)",
        ),
        (
            "fn ampere_s2_step3_ctxdma_bind(",
            "ampere_s2_step3_impl(cap,request)",
        ),
    ] {
        let ss = AMPERE_RS.find(step).expect("step delegate missing");
        let sr = &AMPERE_RS[ss..];
        let se = sr.find("\n    }\n").expect("delegate close missing");
        let srn = normalized_code(&sr[..se]);
        assert!(
            srn.contains(needle),
            "{step} must delegate to the impl in ampere_s2_steps.rs"
        );
    }
    let steps_src = AMPERE_S2_STEPS_RS;
    let stepsn = normalized_code(steps_src);
    assert!(
        stepsn.contains("fninstall_gmmu_root"),
        "capability must define install_gmmu_root"
    );
    assert!(
        stepsn.contains("CapabilityRefused"),
        "capability must refuse fail-closed at this stage"
    );
    assert!(
        stepsn.contains("step2_gmmu_map("),
        "step2 impl must call core step2_gmmu_map"
    );
    assert!(
        stepsn.contains("step3_ctxdma_bind("),
        "step3 impl must call core step3_ctxdma_bind"
    );
    assert!(
        stepsn.contains("clear_gmmu_map("),
        "arena zeroing must walk plan leaves via core clear_gmmu_map (P2)"
    );
    assert!(
        stepsn.contains("cleared==plan.pages"),
        "clear success must require cleared == plan.pages (P2 count check)"
    );
    // Per-function normalized pins replace the whole-skeleton denylist
    // (plan s10.2 pin redesign).
    let step2_fn = source_fn_body(steps_src, "ampere_s2_step2_impl");
    let step2n = normalized_code(step2_fn);
    let arch_at = step2n
        .find("ampere_s2_scanout_arch()")
        .expect("step2 body must derive arch from the session");
    let plan_at = step2n
        .find("step2_gmmu_map(")
        .expect("step2 body must call core step2_gmmu_map");
    assert!(
        arch_at < plan_at,
        "step2 arch must be session-derived before the core plan call"
    );
    for forbidden in [
        "register_buffer(",
        "note_buffer_resident(",
        "note_notifier_binding(",
        "MmMapLockedPages",
        ".write32(",
        "ptr::write",
        ".fill(",
        "write_bytes",
        "zero_arena",
        "copy_nonoverlapping",
        "arena[",
        "arena_bytes[",
    ] {
        assert!(
            !step2n.contains(forbidden),
            "step2 body must never reach {forbidden}"
        );
    }
    let step3_start = steps_src
        .find("fn alloc_surface_ctxdma(")
        .expect("step3 capability alloc missing");
    let step3_end = steps_src
        .find("fn ampere_s2_clear_arena(")
        .expect("step3 capability slice close missing");
    assert!(
        step3_start < step3_end,
        "step3 capability slice order malformed"
    );
    let step3n = normalized_code(&steps_src[step3_start..step3_end]);
    for needle in [
        "NV01_CONTEXT_DMA",
        "NV0002_CTRL_CMD_BIND_CONTEXTDMA",
        "CtxDmaAllocParams",
        "encode_ctxdma_bind",
        "ampere_rm_alloc_r570",
        "ampere_rm_ctrl_r570",
        "ampere_rm_free_r570",
        "step3_ctxdma_bind(",
    ] {
        assert!(
            step3n.contains(needle),
            "step3 slice must carry {needle} via the landed encoders/session seams"
        );
    }
    for forbidden in [
        "register_buffer(",
        "note_buffer_resident(",
        "note_notifier_binding(",
        "MmMapLockedPages",
        ".write32(",
        "ptr::write",
        "zero_arena",
    ] {
        assert!(
            !step3n.contains(forbidden),
            "step3 slice must never reach {forbidden}"
        );
    }
    assert!(
        normalized_code(GSP_SESSION_RS).contains("pubwindow_channel:"),
        "session must retain the window channel handle"
    );
    assert!(
        normalized_code(GSP_SESSION_RS).contains("pubsteps:"),
        "slot must carry S2SlotSteps state"
    );
    // Step-1: occupied guard, then pure layout validation, then
    // ensure-planner — in that order, before any allocator
    // contact. Code needles run on normalized source (comments/
    // strings stripped) so smuggled text cannot satisfy them
    // (G5-7 P2); the placement comment needle stays raw by
    // design (it pins the documented contract text itself).
    let s1 = AMPERE_RS
        .find("fn ampere_s2_step1_alloc_pin(")
        .expect("step-1 body missing");
    let s1r = &AMPERE_RS[s1..];
    let s1e = s1r.find("\n    }\n").expect("step-1 close missing");
    let s1body = &s1r[..s1e];
    let s1n = normalized_code(s1body);
    let occ_at = s1n
        .find("s2_slots[request.slot].is_some()")
        .expect("step-1 must guard occupied slots");
    let val_at = s1n
        .find("validate_scanout_layout(")
        .expect("step-1 must validate layout before reserving");
    let seam_at = s1n
        .find("ampere_s2_ensure_planner(request)")
        .expect("step-1 must pass through the planner ensure seam");
    assert!(
        occ_at < val_at && val_at < seam_at,
        "step-1 order must be occupied ({occ_at}) -> validate ({val_at}) -> ensure planner ({seam_at})"
    );
    assert!(
        s1n.contains("planner.alloc("),
        "step-1 must allocate from the session planner"
    );
    assert!(
        !s1n.contains("apply_reserve_set("),
        "caller reserves are session-once (applied in ensure), never per-request (F-A10)"
    );
    let alloc_at = s1n
        .find("planner.alloc(")
        .expect("step-1 must allocate from the session planner");
    assert!(
        seam_at < alloc_at,
        "planner ensure (with reserve sets) must precede alloc ({seam_at} < {alloc_at}) (P1)"
    );
    let att_at = s1n
        .find("if!request.caller_reserves_complete||request.caller_reserve_count>4{")
        .expect("attestation gate missing");
    assert!(
        att_at < seam_at,
        "attestation must gate before planner ensure ({att_at} < {seam_at}) (F-A11)"
    );
    assert!(
        !s1n.contains("release_reserve_set("),
        "step-1 failure paths must not release session caller reserves (F-A10)"
    );
    assert!(
        s1n.contains("ScanoutAlloc::bind("),
        "step-1 must bind the allocation as scanout before storing"
    );
    assert!(
        s1n.contains("s2_slots[request.slot]=Some("),
        "step-1 must store the bound slot on success"
    );
    assert!(
        s1n.contains("planner.free(handle)"),
        "bind failure must free the just-allocated tile (undo ladder)"
    );
    assert!(
        s1n.contains("PhysicalSegmentKind::VramInvisible"),
        "step-1 must prefer VramInvisible placement"
    );
    assert!(
        s1body.contains("no CPU write"),
        "placement contract must state no CPU write is assumed (CE-DMA path)"
    );
    assert!(
        s1n.contains("caller_reserves_complete"),
        "step-1 must gate on the caller completeness attestation (P1)"
    );
    assert!(
        s1n.contains("if!request.caller_reserves_complete||request.caller_reserve_count>4{"),
        "attestation gate condition must be exact on normalized code (P1)"
    );
    assert!(
        s1n.contains("note_s2_refusal"),
        "incomplete attestation must count on the CommitVP c field"
    );
    assert!(
        s1n.contains("s2_caller_live"),
        "step-1 must match requests against the live session caller set (F-A10)"
    );
    assert!(
        s1n.contains("s2_caller_specs[..self.s2_caller_count]"),
        "session-match must compare the full spec slice, not just count (R3)"
    );
    assert_eq!(
        s1n.matches(
            "ifself.s2_caller_live&&(request.caller_reserve_count!=self.s2_caller_count||request.caller_reserves[..request.caller_reserve_count]!=self.s2_caller_specs[..self.s2_caller_count]){"
        )
        .count(),
        1,
        "session-match guard must be the exact condition (neutralization kills it)"
    );
    assert!(
        s1n.contains("ampere_s2_scanout_arch()"),
        "step-1 must bind with the session-detected arch, never a hardcoded constant"
    );
    assert!(
        !s1n.contains("ScanoutArch::Blackwell"),
        "step-1 body must not hardcode Blackwell (session arch only)"
    );
    let ens_at = AMPERE_RS
        .find("fn ampere_s2_ensure_planner(")
        .expect("ensure_planner missing");
    let ens = &AMPERE_RS[ens_at..];
    let ens_end = ens.find("\n    }").expect("ensure_planner close missing");
    let ensn = normalized_code(&ens[..ens_end]);
    assert!(
        ensn.contains("PhysicalMemory::new("),
        "ensure_planner must construct the session planner"
    );
    assert_eq!(
        ensn.matches("apply_reserve_set(").count(),
        2,
        "ensure_planner must apply cited + caller reserve sets at creation (P1/F-A10)"
    );
    assert!(
        ensn.contains("wm::PRAMIN_SIZE"),
        "Ampere VGA reserve must use the cited PRAMIN envelope size"
    );
    assert!(
        ensn.contains("gsp_boot::GH100_VGA_WORKSPACE_SIZE"),
        "Blackwell VGA reserve must use the cited GH100 workspace size"
    );
    assert_eq!(
        ensn.matches("self.s2_planner=Some(planner)").count(),
        1,
        "planner must be stored exactly once, after all reserves succeed"
    );
    let arch_at = AMPERE_RS
        .find("fn ampere_s2_scanout_arch(")
        .expect("scanout arch mapping missing");
    let arch = &AMPERE_RS[arch_at..];
    let arch_end = arch.find("\n    }").expect("scanout arch close missing");
    let archn = normalized_code(&arch[..arch_end]);
    assert!(
        archn.contains("ArchFamily::Ampere"),
        "arch mapping must key on the session ArchFamily"
    );
    assert!(
        archn.contains("ScanoutArch::Ampere"),
        "GA10x (Ampere) session must bind the Ampere layout"
    );
    assert!(
        archn.contains("_=>None"),
        "unknown/unsupported ArchFamily must refuse (no scanout arch)"
    );
    let undo_at = AMPERE_RS
        .find("fn ampere_s2_step1_undo(")
        .expect("undo missing");
    let undo = &AMPERE_RS[undo_at..];
    let undo_end = undo.find("\n    }\n").expect("undo close missing");
    let undon = normalized_code(&undo[..undo_end]);
    assert!(
        !undon.contains("release_reserve_set("),
        "undo must not release session caller reserves (F-A10)"
    );
    assert!(
        undon.contains("ampere_s2_teardown_slot(self,cap,state,slot)"),
        "undo must route through the M1 execute-then-apply teardown seat"
    );
    assert!(
        !undon.contains("zero_arena"),
        "undo must never zero the whole shared arena (P2)"
    );
    let teardownn = normalized_code(AMPERE_S2_TEARDOWN_RS);
    assert!(
        teardownn.contains("next_teardown_action(")
            && teardownn.contains("execute_teardown_action(")
            && teardownn.contains("apply_teardown_action("),
        "teardown seat must compose the core walker execute-then-apply"
    );
    let exec_at = teardownn
        .find("if!execute_teardown_action(session,cap,chain,action){returnfalse;}")
        .expect("teardown must fail closed when execute fails");
    let apply_at = teardownn
        .find("ifapply_teardown_action(model,event,action).is_err(){returnfalse;}")
        .expect("teardown must apply the walker action");
    assert!(
        exec_at < apply_at,
        "teardown must execute hardware before applying walker state (R12)"
    );
    assert!(
        teardownn.contains("cap.free_ctxdma("),
        "teardown must execute FreeCtxdma actions via the capability (Q5)"
    );
    assert!(
        teardownn.contains("ampere_s2_clear_arena("),
        "teardown must execute UnmapGmmu via plan-scoped clearing (Q5)"
    );
    assert!(
        teardownn.contains("planner.free(handle).is_ok()"),
        "teardown must check the slot free result (truthful counting)"
    );
    assert!(
        !teardownn.contains("zero_arena"),
        "teardown must never zero the whole shared arena (P2)"
    );
    assert!(
        AMPERE_RS.contains("pub caller_reserves:"),
        "request must carry the caller-supplied reserve list (P1)"
    );
    assert!(
        VBLANK_RS.contains("pub fn note_s2_refusal"),
        "vblank chain must expose the S2 refusal counter"
    );
    assert!(
        DXGK_RS.contains("s2_refusal_count(&ctx.vblank_chain)"),
        "CommitVP c field must carry the S2 refusal count (existing site)"
    );
    assert!(
        normalized_code(GSP_SESSION_RS).contains("pubs2_caller_set:"),
        "session must hold the caller reserve set (F-A10)"
    );
    assert!(
        normalized_code(GSP_SESSION_RS).contains("s2_caller_live=false"),
        "teardown must clear the live caller-set flag (R3)"
    );
    assert!(
        !normalized_code(GSP_SESSION_RS).contains("pubcaller_set:"),
        "slot must not hold per-slot caller reserves (session-once)"
    );
    assert_eq!(
        AMPERE_RS.matches("const S2_INST_VRAM_BASE").count(),
        1,
        "InstVram base must have exactly one cited definition (P3 dedupe)"
    );
    assert!(
        GSP_SESSION_RS.contains("self.s2_planner = None"),
        "stop/restart teardown must drop the planner (fresh alloc ids)"
    );
    assert!(
        AMPERE_RS.contains("pub geometry: Option<"),
        "request must carry optional geometry for step-1"
    );
    assert_eq!(
        body.matches("ampere_s2_step1_undo(cap, state, request.slot)")
            .count(),
        4,
        "every downstream failure branch must run the step-1 undo ladder"
    );
    assert!(
        GSP_SESSION_RS.contains("pub s2_planner: Option<")
            && GSP_SESSION_RS.contains("pub s2_slots: [Option<S2SlotState>; 4]")
            && GSP_SESSION_RS.contains("pub bar1_size: u64")
            && GSP_SESSION_RS.contains("self.bar1_size = bar1_info.size")
            && GSP_SESSION_RS.contains("pub arch_family: ArchFamily")
            && GSP_SESSION_RS.contains("self.arch_family = identity.arch_family"),
        "session must own the step-1 planner + slots + runtime bar1_size + arch"
    );
    assert!(
        AMPERE_RS.contains("self.arch_family = ArchFamily::Ampere"),
        "GA10x boot path must record the Ampere session arch"
    );
    let s4 = AMPERE_RS
        .find("fn ampere_s2_step4_plan_shell(")
        .expect("step-4 shell missing");
    let s4r = &AMPERE_RS[s4..];
    let s4e = s4r.find("\n    }\n").expect("step-4 close missing");
    let s4n = normalized_code(&s4r[..s4e]);
    assert!(
        s4n.contains("plan_registration_backing("),
        "step-4 shell must validate via core planning"
    );
    assert!(
        s4n.contains("s2_slots"),
        "step-4 must consume the step-1 bound slot alloc (authoritative)"
    );
    assert!(
        !s4n.contains("request.alloc"),
        "step-4 must not validate the caller-carried alloc"
    );
    let s5 = AMPERE_RS
        .find("fn ampere_s2_step5_register(")
        .expect("step-5 register missing");
    let s5r = &AMPERE_RS[s5..];
    let s5e = s5r.find("\n    }\n").expect("step-5 close missing");
    let s5n = normalized_code(&s5r[..s5e]);
    assert!(
        s5n.contains("plan_registration_backing(&slot.alloc"),
        "step-5 must build backing from the step-1 bound slot alloc"
    );
    assert!(
        s5n.contains("registration_alloc_id(slot.dxgk_handle"),
        "step-5 must require the bound validated DXGK handle (UnboundDxgkHandle deny, no planner fallback)"
    );
    assert!(
        !s5n.contains("backing.alloc_id="),
        "step-5 must keep the presenter planner alloc_id on the backing (never overwrite with the DXGK handle)"
    );
    assert!(
        s5n.contains("vblank_chain::register_buffer(state,request.slot,dxgk_handle,backing"),
        "step-5 must register the presenter backing with its DXGK-handle identity binding"
    );
    assert!(
        s5n.contains("note_buffer_resident(state,request.slot,true)"),
        "step-5 must mark the registered buffer resident"
    );
    assert!(
        s5n.contains("unregister_buffer(state,request.slot)"),
        "step-5 resident failure must unregister (rollback)"
    );
    let bind_at = VBLANK_RS
        .find("pub(crate) fn note_notifier_binding(")
        .expect("binding setter missing");
    let bind_r = &VBLANK_RS[bind_at..];
    let bind_e = bind_r.find("\n}\n").expect("binding close missing");
    let bindn = normalized_code(&bind_r[..bind_e]);
    assert_eq!(
        bindn.matches("notifier_mapped_va=0").count(),
        2,
        "every binding branch must clear the mapped VA (F-A3 false-proof)"
    );
    let set_at = VBLANK_RS
        .find("pub(crate) fn note_notifier_mapped(")
        .expect("mapped setter missing");
    let set_r = &VBLANK_RS[set_at..];
    let set_e = set_r.find("\n}\n").expect("mapped setter close missing");
    let setn = normalized_code(&set_r[..set_e]);
    assert!(
        setn.contains("[0;NOTIFIER_DWORDS],false"),
        "VA clear must publish an invalid snapshot immediately (R1 timing)"
    );
    let samp_at = VBLANK_RS
        .find("pub fn sample_notifier_snapshot(")
        .expect("sampler missing");
    let samp_r = &VBLANK_RS[samp_at..];
    let samp_e = samp_r.find("\n}\n").expect("sampler close missing");
    let sampn = normalized_code(&samp_r[..samp_e]);
    assert!(
        !sampn.contains("MmMapIoSpaceEx"),
        "sampler must never map on demand in lock-held slices (F-A2/s11.4)"
    );
    assert!(
        sampn.contains("[0;NOTIFIER_DWORDS],false"),
        "unmapped sampler must publish an invalid snapshot, never stale-valid (R1)"
    );
    let paa_at = VBLANK_RS
        .find("pub fn program_and_ack_head(")
        .expect("program_and_ack_head missing");
    let paa_r = &VBLANK_RS[paa_at..];
    let paa_e = paa_r
        .find("\n}\n")
        .expect("program_and_ack_head close missing");
    let paan = normalized_code(&paa_r[..paa_e]);
    assert_eq!(
        paan.matches("consume_refusal_batch(").count(),
        2,
        "seat-refusal and ack-failure must both consume the refusal batch (F-A5)"
    );
    assert!(
        paan.contains("flip_refused.fetch_add"),
        "ack-failure path must count flip_refused (F-A5 diagnostics)"
    );
    let seat_at = DXGK_RS
        .find("0 if out.became_head")
        .expect("dxgk became_head seat missing");
    let seat_r = &DXGK_RS[seat_at..];
    let seat_w = &seat_r[..1600.min(seat_r.len())];
    let seatn = normalized_code(seat_w);
    let paa_dx = seatn
        .find("program_and_ack_head(")
        .expect("dxgk seat must call program_and_ack_head");
    let pub_dx = seatn
        .find("publish(")
        .expect("dxgk seat must publish after program_and_ack_head");
    assert!(
        paa_dx < pub_dx,
        "submit-seat refusal path must publish fresh proof after ack handling (F-A6)"
    );
    // Forbidden scan covers the WHOLE skeleton (executor + all
    // step bodies to EOF of the appended impl block), not just the
    // executor body — tokens hidden in step bodies must fail (P2).
    // register/resident are pinned positively in step 5 above
    // (unreachable while steps 2-3 deny); hardware-touching
    // calls stay forbidden skeleton-wide.
    let whole = &AMPERE_RS[s..];
    for forbidden in [
        "note_registration_ready(",
        "note_notifier_binding(",
        "sample_notifier_snapshot(",
        "MmMapIoSpaceEx",
        "MmMapLockedPages",
        ".write32(",
        ".write64(",
        "ptr::write",
        "write_volatile",
        "read_volatile",
    ] {
        assert!(
            !whole.contains(forbidden),
            "skeleton must never reach {forbidden} (deny-stubbed steps 1-3, shell-only step 4)"
        );
    }
}

#[test]
fn stageb_w1_seat_pinned() {
    // W1 kernel I/O seat (deny-stubbed): the trait covers the pure
    // model's whole op sequence and the stub performs zero real
    // file I/O — every op denies. Real Zw* bodies land only with
    // the approved W1 commit, which must update this pin.
    assert!(
        PERMIT_IO_RS.contains("pub trait PermitFileIo"),
        "PermitFileIo trait missing"
    );
    for op in [
        "fn create_temp(",
        "fn write_all(",
        "fn flush_temp(",
        "fn rename_replace(",
        "fn read_record(",
        "fn close(",
    ] {
        assert!(PERMIT_IO_RS.contains(op), "PermitFileIo op {op} missing");
    }
    assert_eq!(
        PERMIT_IO_RS.matches("Err(PermitIoError::Denied)").count(),
        5,
        "every ops except close must deny in the stub"
    );
    for forbidden in [
        "ZwCreateFile",
        "ZwWriteFile",
        "ZwFlushFileBuffers",
        "ZwSetInformationFile",
        "MmMapIoSpace",
    ] {
        assert!(
            !PERMIT_IO_RS.contains(forbidden),
            "stub must contain no real file I/O primitive: {forbidden}"
        );
    }
}

#[test]
fn stageb_s3_identity_map_present_form_and_s5_pinned() {
    // B-review fixes:
    // 1. One explicit DXGK-handle -> planner slot/alloc-id map owns
    //    both registration binding and decode resolution; a missing
    //    mapping denies with the distinct AllocationNotMapped error.
    assert!(FLIP_CHAIN_RS.contains("pub struct AllocationIdentityMap"));
    assert!(FLIP_CHAIN_RS.contains("pub fn bind("));
    assert!(FLIP_CHAIN_RS.contains("pub fn resolve("));
    assert!(FLIP_CHAIN_RS.contains("pub fn register_buffer_with_identity("));
    assert!(FLIP_CHAIN_RS.contains("pub fn unregister_buffer_with_identity("));
    assert!(FLIP_CHAIN_RS.contains("AllocationNotMapped"));
    let vn = normalized_code(VBLANK_RS);
    assert!(vn.contains(
        "allocation_identities:nv_win_core::gpu::display::flip_chain_model::AllocationIdentityMap"
    ));
    assert!(
        vn.contains("register_buffer_with_identity("),
        "kernel register_buffer must populate the identity map atomically"
    );
    assert!(
        vn.contains("unregister_buffer_with_identity("),
        "kernel unregister_buffer must drop the identity binding"
    );
    assert!(
        vn.contains("decode_source(fc,dxgk_handleasu64,address)"),
        "SetVidPn decode must resolve the DXGK handle through the identity map"
    );
    assert!(
        vn.contains("decode_source_handle(fc,dxgk_handleasu64)"),
        "Present decode must resolve the DXGK handle through the identity map"
    );
    assert!(
        !vn.contains("decode_allocation(alloc_handle"),
        "kernel decode must never cast a raw DXGK handle into a planner alloc_id"
    );

    // 2. Present consult selects source/destination by documented
    //    present FORM (MS Learn DXGKARG_PRESENT / DXGK_ALLOCATIONLIST
    //    / DXGKDDI_PRESENT / DXGK_PRESENTFLAGS), never reads element 0,
    //    and stays observation-only under the closed gate.
    for url in [
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_present",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_allocationlist",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_present",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_presentflags",
    ] {
        assert!(DXGK_RS.contains(url), "missing Learn citation: {url}");
    }
    let helper_at = DXGK_RS
        .find("unsafe fn s3_present_consult_source(")
        .expect("S3 present consult helper missing");
    let hr = &DXGK_RS[helper_at..];
    let he = hr.find("\n}\n").expect("helper close missing");
    let hn = normalized_code(&hr[..he]);
    assert!(PRESENT_MODEL_RS.contains("pub const DXGK_PRESENT_SOURCE_INDEX: usize = 1;"));
    assert!(PRESENT_MODEL_RS.contains("pub const DXGK_PRESENT_DESTINATION_INDEX: usize = 2;"));
    assert!(hn.contains("select_present_form(flags)"));
    assert!(hn.contains("form.source_index()"));
    assert!(hn.contains("form.destination_index()"));
    assert!(hn.contains("validate_present_form_handles(form,source_handle,destination_handle"));
    assert!(hn.contains("list.add(source_index*3).read_unaligned()"));
    assert!(hn.contains("list.add(destination_index*3).read_unaligned()"));
    assert!(
        !hn.contains("list.read_unaligned()"),
        "Present consult must never read element 0 as the source"
    );
    let present_at = DXGK_RS
        .find("fn dxgk_ddi_present(")
        .expect("Present handler missing");
    let pr = &DXGK_RS[present_at..];
    let pe = pr.find("\n}\n").expect("Present handler close missing");
    let pn = normalized_code(&pr[..pe]);
    assert!(pn.contains("s3_present_consult_source(&ctx.vblank_chain,args)"));
    assert!(pn.contains("consult_gate6(nv_win_core::hw_gate::Gate6Stage::FlipChain)"));
    for forbidden in [
        "submit_flip(",
        "note_flip(",
        "register_buffer(",
        "program_and_ack_head(",
    ] {
        assert!(
            !pn.contains(forbidden),
            "Present S3 consult must stay observation-only: {forbidden}"
        );
    }
    assert!(
        PRESENT_GATE_RS.contains("self.optin.consult_gate6(requested)")
            && OPTIN_STATE_RS.contains("opt_in_present: false,"),
        "present gate must stay closed (deny-by-default OptInState)"
    );

    // 3. S5 QueryCurrentFence uses an exact per-adapter tracker over
    //    every logged changing field, not a single-key function-static.
    let query_at = DXGK_RS
        .find("fn dxgk_ddi_query_current_fence(")
        .expect("QueryCurrentFence missing");
    let qr = &DXGK_RS[query_at..];
    let qe = qr.find("\n}\n").expect("QueryCurrentFence close missing");
    let qn = normalized_code(&qr[..qe]);
    assert!(qn.contains("observe_qcf_flip(&mutctx.vblank_chain,completed,arg.node_ordinal)"));
    assert!(
        !qn.contains("QCFFLIP_LAST"),
        "S5 change-only key must not be a function-static"
    );
    assert!(VBLANK_RS.contains("qcf_flip_tracker: FlipFenceTracker"));
    assert!(VBLANK_RS.contains("qcf_flip_tracker.observe(next)"));
    assert!(VBLANK_RS.contains("FlipFenceObservation::new("));
    assert!(PRESENT_MODEL_RS.contains("pub struct FlipFenceTracker"));
    assert!(PRESENT_MODEL_RS.contains("pub struct FlipFenceObservation"));
}

#[test]
fn stageb_s2_handle_resolution_pinned() {
    // B §240/B §241: handle validation uses the DXGKCB_GETHANDLEDATA
    // contract (NULL return -> STATUS_INVALID_HANDLE) through a
    // non-fakeable callback resolver; the helper has zero callers so
    // the S2 path stays non-enabling.
    let dx = normalized_code(DXGK_RS);
    assert!(DXGK_RS.contains(
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkcb_gethandledata"
    ));
    assert!(DXGK_RS.contains(
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkargcb_gethandledata"
    ));
    for needle in [
        "pubstructDxgkArgCbGetHandleData{pubh_object:u32,pubhandle_type:u32,pubflags:u32,}",
        "offset_of!(DxgkArgCbGetHandleData,h_object)==0",
        "offset_of!(DxgkArgCbGetHandleData,handle_type)==4",
        "offset_of!(DxgkArgCbGetHandleData,flags)==8",
        "size_of::<DxgkArgCbGetHandleData>()==12",
        "constDXGK_HANDLE_ALLOCATION:u32=1;",
        "constDXGKCB_GETHANDLEDATA_FLAG_DEVICE_SPECIFIC:u32=1;",
        "pubdxgk_cb_get_handle_data:Option<unsafeexternfn(*constDxgkArgCbGetHandleData)->Pvoid>,",
        "offset_of!(DxgkInterface,dxgk_cb_get_handle_data)==0x68",
        "letdata=unsafe{callback(&args)};",
        "ifdata.is_null(){None}else{Some(dataasusize)}",
        "ValidatedAllocHandle::validate_caller_handle(dxgk_handle,&resolver",
        "map_err(|_|NtStatus::INVALID_HANDLE.raw())",
    ] {
        assert!(
            dx.contains(needle),
            "missing handle-resolution pin: {needle}"
        );
    }
    // `unsafe fn` signature spelling after normalization.
    assert!(dx.contains("pub(crate)unsafefndxgk_validate_caller_alloc_handle("));
    assert_eq!(
        DXGK_RS
            .matches("dxgk_validate_caller_alloc_handle(")
            .count(),
        1,
        "validation helper must have zero callers (definition only; non-enabling)"
    );
    let amp = normalized_code(AMPERE_RS);
    assert!(
        !amp.contains("dxgk_validate_caller_alloc_handle("),
        "S2 executor must not call the validation helper directly"
    );
    // Core: nonzero alone no longer validates; NULL resolution denies.
    let scan = include_str!("../src/gpu/display/scanout_register_model/mod.rs");
    let sn = normalized_code(scan);
    assert!(sn.contains("pubtraitDxgkHandleDataResolver"));
    assert!(sn.contains("UnresolvedObject"));
    assert!(sn.contains(
        "pubfnvalidate_caller_handle<R:DxgkHandleDataResolver>(dxgk_handle:u64,resolver:&R"
    ));
    assert!(sn.contains("matchresolver.resolve_alloc_handle_data(dxgk_handle)"));
    assert!(sn.contains("Err(ValidatedAllocHandleError::UnresolvedObject)"));
    // Non-enabling S2 dispatch / gate posture unchanged by this fix.
    let disp = include_str!("../../../kernel-wddm/src/gsp_session/ampere_s2_dispatch.rs");
    let dn = normalized_code(disp);
    assert!(dn.contains("consult_gate6(nv_win_core::hw_gate::Gate6Stage::StaticScanout)"));
    assert!(dn.contains("pubfnampere_s2_dispatch("));
}
