//! Tests for `present_model` (`[A]` hand-built vectors, no VM/H).
use super::*;

fn flip(id: u64, addr: u64) -> FlipRequest {
    FlipRequest {
        present_id: id,
        address: addr,
        segment: 1,
        pitch_bytes: 7680,
        format: PresentFormat::X8R8G8B8,
    }
}

fn presenter_1080p() -> Presenter {
    // 1080p totals: htotal 2200, vtotal 1125, vactive 1080.
    let mut p = Presenter::new(0x100, 2200, 1125, 1080);
    p.control_interrupt(InterruptKind::CrtcVsync, true);
    // Program an initial address so visibility is legal (blink rule 1).
    p.sources[0].programmed_address = 0x1_0000;
    p.sources[0].programmed_pitch = 7680;
    p.set_visibility(0, true).unwrap();
    p
}

#[test]
fn steady_60hz_flipping() {
    let mut p = presenter_1080p();
    let mut tick = 0u64;
    while tick < 60 {
        p.request_flip(0, flip(tick, 0x2_0000 + tick * 0x1000), 1)
            .unwrap();
        let plan = p.on_vblank(0).unwrap();
        // One latch + one retire + vsync + dpc per tick.
        assert_eq!(plan.len, 4);
        assert_eq!(p.take_completion(0), Some(tick));
        assert_eq!(p.vblank, (tick + 1) as u32);
        tick += 1;
    }
    // Monotonic counter, no reset.
    assert_eq!(p.vblank, 60);
}

#[test]
fn flip_storm_back_pressure() {
    let mut p = presenter_1080p();
    // Fill the queue without any vblank: first 3 ok, 4th rejected.
    p.request_flip(0, flip(1, 0x2_0000), 1).unwrap();
    p.request_flip(0, flip(2, 0x2_1000), 1).unwrap();
    p.request_flip(0, flip(3, 0x2_2000), 1).unwrap();
    assert_eq!(
        p.request_flip(0, flip(4, 0x2_3000), 1),
        Err(PresentError::QueueFull)
    );
    // One vblank retires exactly one; storm counter recorded.
    let plan = p.on_vblank(0).unwrap();
    assert!(plan.len >= 3);
    assert_eq!(p.take_completion(0), Some(1));
    // MPO overlay rejected, never queued.
    assert_eq!(
        p.request_flip(0, flip(9, 0x3_0000), 2),
        Err(PresentError::OverlayUnsupported)
    );
    // Null address and bad pitch rejected before queueing.
    assert_eq!(
        p.request_flip(0, flip(9, 0), 1),
        Err(PresentError::NullAddress)
    );
    let mut bad = flip(9, 0x3_0000);
    bad.pitch_bytes = 3;
    assert_eq!(p.request_flip(0, bad, 1), Err(PresentError::BadPitch));
}

#[test]
fn mode_change_mid_flight() {
    let mut p = presenter_1080p();
    p.request_flip(0, flip(7, 0x2_0000), 1).unwrap();
    let vb_before = p.vblank;
    // Retime to 4K totals mid-flight: queue + counter survive.
    p.retime(4400, 2250, 2160);
    assert_eq!(p.vblank, vb_before);
    let plan = p.on_vblank(0).unwrap();
    assert_eq!(p.vblank, vb_before.wrapping_add(1));
    assert_eq!(p.take_completion(0), Some(7));
    assert!(plan.len >= 3);
    // Scanline now wraps at the new total.
    p.tick = 2249;
    assert_eq!(p.scanline(), (2249, true));
    p.tick = 2250;
    assert_eq!(p.scanline(), (0, false));
}

#[test]
fn vsync_disable_enable_races() {
    let mut p = presenter_1080p();
    p.control_interrupt(InterruptKind::CrtcVsync, false);
    p.request_flip(0, flip(1, 0x2_0000), 1).unwrap();
    // Disabled: flip still latches (hardware does), but no notify ops.
    let plan = p.on_vblank(0).unwrap();
    assert_eq!(p.take_completion(0), Some(1));
    let mut saw_notify = false;
    let mut i = 0;
    while i < plan.len {
        if let Some(PresentOp::NotifyVsync { .. }) = plan.ops[i] {
            saw_notify = true;
        }
        i += 1;
    }
    assert!(!saw_notify);
    // Re-enable: next tick notifies exactly once.
    p.control_interrupt(InterruptKind::CrtcVsync, true);
    let plan = p.on_vblank(0).unwrap();
    let mut notifies = 0;
    let mut i = 0;
    while i < plan.len {
        if let Some(PresentOp::NotifyVsync { .. }) = plan.ops[i] {
            notifies += 1;
        }
        i += 1;
    }
    assert_eq!(notifies, 1);
}

#[test]
fn scanline_wrap_and_blank() {
    let mut p = presenter_1080p();
    p.tick = 1079;
    assert_eq!(p.scanline(), (1079, false));
    p.tick = 1080;
    assert_eq!(p.scanline(), (1080, true));
    p.tick = 1124;
    assert_eq!(p.scanline(), (1124, true));
    p.tick = 1125;
    assert_eq!(p.scanline(), (0, false));
    // Zero totals fail closed, never panic.
    p.retime(0, 0, 0);
    assert_eq!(p.scanline(), (0, false));
}

#[test]
fn blink_rules_visible_needs_address() {
    let mut p = Presenter::new(0x100, 2200, 1125, 1080);
    // Fresh source has address 0: visibility must fail, never report visible.
    assert_eq!(p.set_visibility(0, true), Err(PresentError::NullAddress));
    assert!(!p.sources[0].visible);
    // Bad source id fails closed.
    assert_eq!(p.set_visibility(9, true), Err(PresentError::BadSource));
    assert_eq!(
        p.request_flip(9, flip(1, 0x2_0000), 1),
        Err(PresentError::BadSource)
    );
}

#[test]
fn determinism_byte_identical() {
    let mut a = presenter_1080p();
    let mut b = presenter_1080p();
    a.request_flip(0, flip(1, 0x2_0000), 1).unwrap();
    b.request_flip(0, flip(1, 0x2_0000), 1).unwrap();
    let pa = a.on_vblank(0).unwrap();
    let pb = b.on_vblank(0).unwrap();
    assert_eq!(pa, pb);
    let mut ea = [0u8; 256];
    let mut eb = [0u8; 256];
    let na = encode_plan(&pa, &mut ea);
    let nb = encode_plan(&pb, &mut eb);
    assert_eq!(na, nb);
    assert_eq!(&ea[..na], &eb[..nb]);
}

fn test_binding() -> ProgramFlipBinding {
    ProgramFlipBinding {
        iso_dma: crate::gpu::display::evo_channel_model::IsoCtxDma {
            handle: 0x1234,
            target: crate::gpu::display::evo_channel_model::DMA_TARGET_VRAM,
            access: crate::gpu::display::evo_channel_model::DMA_ACCESS_RDWR,
            start: 0,
            limit: 0x3fff_ffff,
        },
        semaphore_dma: crate::gpu::display::evo_channel_model::NotifierCtxDma::for_slot(
            0x4567, 0x4000, 0,
        )
        .unwrap(),
        semaphore_offset_dwords: 1,
        pitch_bytes: 7680,
        width: 1920,
        height: 1080,
        surface_offset: 0x20_0000,
        surface_bytes: 1920 * 1080 * 4,
        window: 0,
        source_id: 0,
        segment: 2,
        format: PresentFormat::B8G8R8A8,
    }
}

const FROM_REG_ISO: crate::gpu::display::evo_channel_model::IsoCtxDma =
    crate::gpu::display::evo_channel_model::IsoCtxDma {
        handle: 0x1111,
        target: crate::gpu::display::evo_channel_model::DMA_TARGET_VRAM,
        access: crate::gpu::display::evo_channel_model::DMA_ACCESS_RDWR,
        start: 0x1000,
        limit: 0x1fff,
    };
const FROM_REG_SEM: crate::gpu::display::evo_channel_model::NotifierCtxDma =
    crate::gpu::display::evo_channel_model::NotifierCtxDma {
        handle: 0x2222,
        target: crate::gpu::display::evo_channel_model::DMA_TARGET_VRAM,
        access: crate::gpu::display::evo_channel_model::DMA_ACCESS_RDWR,
        start: 0x3000,
        limit: 0x3fff,
    };

fn from_registration_masked(keep: [bool; 12]) -> Option<ProgramFlipBinding> {
    ProgramFlipBinding::from_registration(
        keep[0].then_some(FROM_REG_ISO),
        keep[1].then_some(FROM_REG_SEM),
        keep[2].then_some(5u8),
        keep[3].then_some(7680u32),
        keep[4].then_some(1920u16),
        keep[5].then_some(1080u16),
        keep[6].then_some(0x20_0000u64),
        keep[7].then_some(0x80_0000u64),
        keep[8].then_some(2u8),
        keep[9].then_some(7u8),
        keep[10].then_some(3u32),
        keep[11].then_some(PresentFormat::X8R8G8B8),
    )
}

#[test]
fn program_flip_binding_from_registration_refuses_each_absent_field() {
    assert!(
        from_registration_masked([true; 12]).is_some(),
        "all twelve supplied inputs must be accepted"
    );
    for field in 0..12 {
        let mut keep = [true; 12];
        keep[field] = false;
        assert!(
            from_registration_masked(keep).is_none(),
            "absent field index {field} must refuse, never default"
        );
    }
}

#[test]
fn program_flip_binding_from_registration_copies_every_field_exactly() {
    let expected = ProgramFlipBinding {
        iso_dma: FROM_REG_ISO,
        semaphore_dma: FROM_REG_SEM,
        semaphore_offset_dwords: 5,
        pitch_bytes: 7680,
        width: 1920,
        height: 1080,
        surface_offset: 0x20_0000,
        surface_bytes: 0x80_0000,
        window: 2,
        source_id: 7,
        segment: 3,
        format: PresentFormat::X8R8G8B8,
    };
    let got = from_registration_masked([true; 12]).expect("all fields supplied");
    assert_eq!(got, expected);
    assert_eq!(got.iso_dma, FROM_REG_ISO);
    assert_eq!(got.semaphore_dma, FROM_REG_SEM);
    assert_eq!(got.semaphore_offset_dwords, 5);
    assert_eq!(got.pitch_bytes, 7680);
    assert_eq!(got.width, 1920);
    assert_eq!(got.height, 1080);
    assert_eq!(got.surface_offset, 0x20_0000);
    assert_eq!(got.surface_bytes, 0x80_0000);
    assert_eq!(got.window, 2);
    assert_eq!(got.source_id, 7);
    assert_eq!(got.segment, 3);
    assert_eq!(got.format, PresentFormat::X8R8G8B8);

    // Explicit zeros are legal supplied values, not absences.
    let zeros = ProgramFlipBinding::from_registration(
        Some(FROM_REG_ISO),
        Some(FROM_REG_SEM),
        Some(0),
        Some(7680),
        Some(1920),
        Some(1080),
        Some(0),
        Some(0x80_0000),
        Some(0),
        Some(0),
        Some(3),
        Some(PresentFormat::X8R8G8B8),
    )
    .expect("explicit zero values must be accepted");
    assert_eq!(zeros.semaphore_offset_dwords, 0);
    assert_eq!(zeros.surface_offset, 0);
    assert_eq!(zeros.window, 0);
    assert_eq!(zeros.source_id, 0);
}

#[test]
fn binding_identity_matches_variants() {
    // [V] F-A12: registration identity (source/segment/format) must
    // match the seat's submission identity before any encode.
    let binding = test_binding();
    assert_eq!(
        binding_identity_matches(&binding, 2, PresentFormat::B8G8R8A8),
        Ok(())
    );
    let mut wrong_source = binding;
    wrong_source.source_id = 1;
    assert_eq!(
        binding_identity_matches(&wrong_source, 2, PresentFormat::B8G8R8A8),
        Err(FlipIdentityError::SourceMismatch)
    );
    assert_eq!(
        binding_identity_matches(&binding, 3, PresentFormat::B8G8R8A8),
        Err(FlipIdentityError::SegmentMismatch)
    );
    assert_eq!(
        binding_identity_matches(&binding, 2, PresentFormat::X8R8G8B8),
        Err(FlipIdentityError::FormatMismatch)
    );
    // Check order is pinned: source, then segment, then format.
    assert_eq!(
        binding_identity_matches(&wrong_source, 3, PresentFormat::X8R8G8B8),
        Err(FlipIdentityError::SourceMismatch)
    );
    assert_eq!(
        binding_identity_matches(&binding, 3, PresentFormat::X8R8G8B8),
        Err(FlipIdentityError::SegmentMismatch)
    );
}

#[test]
fn program_flip_request_validates_and_derives_code() {
    use crate::gpu::display::evo_method_stream::{
        build_window_flip_stream, flip_stream_set_params_format, PresentBeginMode,
    };
    let binding = test_binding();
    // B8 registration: code 0xCF, and the builder must emit that same
    // resolved format word; never the old hardcoded X8 0xE6.
    let (req, code) = program_flip_request(
        PresentFormat::B8G8R8A8,
        7680,
        &binding,
        PresentBeginMode::NonTearing,
        7,
    )
    .unwrap();
    assert_eq!(code, 0xcf);
    assert_eq!(req.pitch_bytes, 7680);
    assert_eq!(req.release.value, 7);
    assert_eq!(req.begin_mode, PresentBeginMode::NonTearing);
    let stream = build_window_flip_stream(&req, code).unwrap();
    assert_eq!(flip_stream_set_params_format(&stream), Some(0xcf));
    assert_ne!(flip_stream_set_params_format(&stream), Some(0xe6));

    for format in [
        PresentFormat::B8G8R8A8,
        PresentFormat::A8R8G8B8,
        PresentFormat::X8R8G8B8,
        PresentFormat::R8G8B8A8,
        PresentFormat::A2R10G10B10,
        PresentFormat::Fp16,
    ] {
        let mut candidate = binding;
        candidate.format = format;
        let (req, code) =
            program_flip_request(format, 7680, &candidate, PresentBeginMode::NonTearing, 7)
                .unwrap();
        let stream = build_window_flip_stream(&req, code).unwrap();
        assert_eq!(
            flip_stream_set_params_format(&stream),
            Some(nv_params_format(format)),
            "{format:?}"
        );
    }

    let (_, code_x8) = program_flip_request(
        PresentFormat::X8R8G8B8,
        7680,
        &binding,
        PresentBeginMode::NonTearing,
        7,
    )
    .unwrap();
    assert_eq!(code_x8, 0xe6);
    // Reject an out-of-byte format code before encoding.
    assert_eq!(
        build_window_flip_stream(&req, 0x100),
        Err(crate::gpu::display::evo_method_stream::FlipBuildError::InvalidSurface)
    );

    // Immediate refused at the translator (M7).
    assert_eq!(
        program_flip_request(
            PresentFormat::B8G8R8A8,
            7680,
            &binding,
            PresentBeginMode::Immediate,
            7,
        ),
        Err(ProgramFlipBuildError::Immediate)
    );
    // Pitch must match the registered binding exactly.
    assert_eq!(
        program_flip_request(
            PresentFormat::B8G8R8A8,
            4096,
            &binding,
            PresentBeginMode::NonTearing,
            7,
        ),
        Err(ProgramFlipBuildError::PitchMismatch)
    );
}

#[test]
fn latch_address_enables_visibility_and_commit_data() {
    // [V] Fresh presenter: no latched address (commit data false) and
    // TRUE visibility rejected (NullAddress). After latching a scanout
    // address both pass; clearing the latch (address 0) closes the
    // data again. This predicate is observability only (P-GLM-16);
    // it must never gate the CommitVidPn NTSTATUS.
    let mut p = Presenter::new(0x100, 2200, 1125, 1080);
    assert!(!commit_ready(&p.sources, 0));
    assert!(!commit_ready(&p.sources, D3DDDI_ID_ALL));
    assert_eq!(p.set_visibility(0, true), Err(PresentError::NullAddress));

    p.latch_address(0, 2, 0x1000_0000).unwrap();
    assert!(commit_ready(&p.sources, 0));
    assert!(commit_ready(&p.sources, D3DDDI_ID_ALL));
    assert_eq!(p.set_visibility(0, true), Ok(()));
    assert!(p.sources[0].visible);

    p.latch_address(0, 2, 0).unwrap();
    assert!(!commit_ready(&p.sources, 0));
    assert_eq!(p.set_visibility(0, true), Err(PresentError::NullAddress));

    // Out-of-table sources are never ready and latch fails closed.
    assert!(!commit_ready(&p.sources, 7));
    assert_eq!(p.latch_address(7, 0, 0x1000), Err(PresentError::BadSource));
    // Hiding never requires an address.
    assert_eq!(p.set_visibility(0, false), Ok(()));
}

#[test]
fn flip_flags_verdict_pins_refusals() {
    // [V] T-d: M7 immediate denial + documented shared-primary
    // refusal path. VsyncLocked (FlipOnNextVSync / ModeChange /
    // plain) is the only accepted class.
    assert_eq!(flip_flags_verdict(0), FlipFlagsVerdict::Accept);
    assert_eq!(
        flip_flags_verdict(SETVIDPNSOURCEADDRESS_FLAG_MODE_CHANGE),
        FlipFlagsVerdict::Accept
    );
    assert_eq!(
        flip_flags_verdict(SETVIDPNSOURCEADDRESS_FLAG_FLIP_ON_NEXT_VSYNC),
        FlipFlagsVerdict::Accept
    );
    assert_eq!(
        flip_flags_verdict(SETVIDPNSOURCEADDRESS_FLAG_FLIP_IMMEDIATE),
        FlipFlagsVerdict::RefuseImmediate
    );
    assert_eq!(
        flip_flags_verdict(
            SETVIDPNSOURCEADDRESS_FLAG_FLIP_IMMEDIATE
                | SETVIDPNSOURCEADDRESS_FLAG_FLIP_ON_NEXT_VSYNC
        ),
        FlipFlagsVerdict::RefuseImmediate
    );
    assert_eq!(
        flip_flags_verdict(SETVIDPNSOURCEADDRESS_FLAG_SHARED_PRIMARY_TRANSITION),
        FlipFlagsVerdict::RefuseSharedPrimary
    );
    // Shared-primary takes precedence (documented refusal path).
    assert_eq!(
        flip_flags_verdict(
            SETVIDPNSOURCEADDRESS_FLAG_SHARED_PRIMARY_TRANSITION
                | SETVIDPNSOURCEADDRESS_FLAG_FLIP_IMMEDIATE
        ),
        FlipFlagsVerdict::RefuseSharedPrimary
    );
    // Reserved/other bits alone do not refuse.
    assert_eq!(flip_flags_verdict(0xFFFF_FF00), FlipFlagsVerdict::Accept);
}

#[test]
fn mpo_caps_single_plane() {
    // C1 pin (MPO/HDR/VRR wiring spec §4): the KMD-internal hardware-caps
    // truth stays single-plane, no overlay, no MPO3, one queued flip until
    // a deliberate caps change updates this test in the same commit.
    let caps = query_hw_caps();
    assert_eq!(caps.max_planes, 1);
    assert!(!caps.supports_overlay);
    assert!(!caps.supports_mpo3);
    // R1/C1 pin [V] (MPO_HDR_VRR_KERNEL_WIRING_SPEC.md §4/§7-C1 at
    // 274737f6; DX12_WDDM2_KERNEL_CONTRACT_SPEC.md §7-R1 at 171ae800):
    // the KMD-internal honest statement stays single-plane, so the
    // dormant gamma/MPO handlers cannot become live over-claims via
    // QueryVidPnHWCapability. Any MPO enable must update this pin in
    // the same commit that flips the caps.
    assert_eq!(caps.max_queued_flips, 1);
}

// ---------------------------------------------------------------------------
// Scanout DDI-order session (G5-5) property tests [V]
// ---------------------------------------------------------------------------

fn session_1080p() -> ScanoutSession {
    let mut s = ScanoutSession::new(0x100, 2200, 1125, 1080);
    s.presenter
        .control_interrupt(InterruptKind::CrtcVsync, true);
    s
}

fn plan_has_program(plan: &PresentPlan) -> bool {
    let mut i = 0;
    while i < plan.len {
        if matches!(plan.ops[i], Some(PresentOp::ProgramScanout { .. })) {
            return true;
        }
        i += 1;
    }
    false
}

fn plan_has_retire(plan: &PresentPlan) -> bool {
    let mut i = 0;
    while i < plan.len {
        if matches!(plan.ops[i], Some(PresentOp::RetireFlip { .. })) {
            return true;
        }
        i += 1;
    }
    false
}

#[test]
fn scanout_commit_never_gated() {
    // [V] Commit succeeds on a fresh session with no address (fail-open
    // topology bookkeeping), is idempotent, and folds D3DDDI_ID_ALL to
    // source 0; only out-of-range ids fail.
    let mut s = session_1080p();
    assert!(!s.is_committed(0));
    assert_eq!(s.commit(0), Ok(()));
    assert!(s.is_committed(0));
    assert_eq!(s.commit(0), Ok(()));
    assert_eq!(s.commit(D3DDDI_ID_ALL), Ok(()));
    assert!(s.is_committed(D3DDDI_ID_ALL));
    assert_eq!(
        s.commit(7),
        Err(ScanoutError::Present(PresentError::BadSource))
    );
    assert!(!s.is_committed(7));
    assert!(s.check_invariants(0));
}

#[test]
fn scanout_no_program_before_resident() {
    // [V] Address, visible-TRUE, and flip all fail closed with NotResident
    // before VidMm reports residency, and nothing is latched or queued.
    let mut s = session_1080p();
    s.commit(0).unwrap();
    assert_eq!(
        s.set_address(0, 1, 0x1_0000),
        Err(ScanoutError::NotResident)
    );
    assert_eq!(s.presenter.sources[0].programmed_address, 0);
    assert_eq!(s.set_visibility(0, true), Err(ScanoutError::NotResident));
    assert!(!s.presenter.sources[0].visible);
    assert_eq!(
        s.queue_flip(0, flip(1, 0x2_0000), 1),
        Err(ScanoutError::NotResident)
    );
    assert_eq!(s.presenter.sources[0].pending_len, 0);
    assert!(s.check_invariants(0));

    // Once resident, the same calls succeed in any order.
    s.note_resident(0, true).unwrap();
    s.set_address(0, 1, 0x1_0000).unwrap();
    s.set_visibility(0, true).unwrap();
    s.queue_flip(0, flip(1, 0x2_0000), 1).unwrap();
    assert!(s.presenter.sources[0].visible);
    assert_eq!(s.presenter.sources[0].pending_len, 1);
    assert!(s.check_invariants(0));
}

#[test]
fn scanout_vblank_defers_latch_while_evicted() {
    // [V] A flip queued while resident does not latch across an eviction:
    // the vblank advances and still emits VSYNC, but programs nothing,
    // retires nothing, and preserves the queue until residency returns.
    let mut s = session_1080p();
    s.commit(0).unwrap();
    s.note_resident(0, true).unwrap();
    s.set_address(0, 1, 0x1_0000).unwrap();
    s.set_visibility(0, true).unwrap();
    s.queue_flip(0, flip(9, 0x2_0000), 1).unwrap();

    s.note_resident(0, false).unwrap();
    let v0 = s.presenter.vblank;
    let plan = s.vblank(0).unwrap();
    assert_eq!(s.presenter.vblank, v0.wrapping_add(1));
    assert!(!plan_has_program(&plan));
    assert!(!plan_has_retire(&plan));
    assert_eq!(s.presenter.sources[0].pending_len, 1);
    assert_eq!(s.presenter.take_completion(0), None);
    // The head keeps scanning the last latched surface: address unchanged.
    assert_eq!(s.presenter.sources[0].programmed_address, 0x1_0000);
    assert!(s.check_invariants(0));

    s.note_resident(0, true).unwrap();
    let plan = s.vblank(0).unwrap();
    assert!(plan_has_program(&plan));
    assert!(plan_has_retire(&plan));
    assert_eq!(s.presenter.sources[0].programmed_address, 0x2_0000);
    assert_eq!(s.presenter.take_completion(0), Some(9));
    assert!(s.check_invariants(0));
}

#[test]
fn scanout_false_retry_storm_terminates() {
    // [V] The guest's 29,920 x visible=FALSE storm shape: every FALSE
    // succeeds (source 0 and D3DDDI_ID_ALL alike), the first blanks the
    // source, and the rest are state-identical no-ops — the loop cannot
    // wedge on our status and the source recovers with TRUE afterwards.
    let mut s = session_1080p();
    s.commit(0).unwrap();
    s.note_resident(0, true).unwrap();
    s.set_address(0, 1, 0x1_0000).unwrap();
    s.set_visibility(0, true).unwrap();
    s.queue_flip(0, flip(3, 0x2_0000), 1).unwrap();

    assert_eq!(s.set_visibility(0, false), Ok(()));
    assert!(!s.presenter.sources[0].visible);
    let before = s.presenter;
    let mut n = 0u32;
    while n < 1000 {
        let id = if n & 1 == 0 { 0 } else { D3DDDI_ID_ALL };
        assert_eq!(s.set_visibility(id, false), Ok(()));
        n += 1;
    }
    assert_eq!(before, s.presenter);
    assert!(s.check_invariants(0));
    // Recovery: TRUE + vblank latch work after the storm.
    s.set_visibility(0, true).unwrap();
    let plan = s.vblank(0).unwrap();
    assert!(plan_has_program(&plan));
    assert_eq!(s.presenter.take_completion(0), Some(3));
}

#[test]
fn scanout_ddi_ordering_permutations_reach_consistent_state() {
    // [V] Every ordering of the seven DDI events (commit, residency,
    // address, visible-TRUE, single-plane flip, multi-plane MPO flip,
    // TDR reset) reaches a terminal consistent state: invariants hold
    // after each event and after a two-vblank settle,
    // ProgramScanout/RetireFlip appear only while resident and always
    // paired, the MPO flip never queues, TDR preserves the latched
    // address/visibility while draining in-flight flips, and teardown
    // restores fresh state.
    let mut order = [0u8, 1, 2, 3, 4, 5, 6];
    let mut count = 0u32;
    loop {
        let mut s = session_1080p();
        for event in order {
            match event {
                0 => {
                    let _ = s.commit(0);
                }
                1 => {
                    let _ = s.note_resident(0, true);
                }
                2 => {
                    let _ = s.set_address(0, 1, 0x1_0000);
                }
                3 => {
                    let _ = s.set_visibility(0, true);
                }
                4 => {
                    let _ = s.queue_flip(0, flip(7, 0x2_0000), 1);
                }
                5 => {
                    // Multi-plane MPO flip: always rejected (NotResident
                    // pre-residency, OverlayUnsupported once resident)
                    // and never queued.
                    let queued = s.presenter.sources[0].pending_len;
                    let r = s.queue_flip(0, flip(8, 0x2_1000), 2);
                    assert!(r.is_err(), "order {order:?}: MPO accepted");
                    assert_eq!(
                        s.presenter.sources[0].pending_len, queued,
                        "order {order:?}: MPO queued"
                    );
                }
                _ => {
                    // TDR reset mid-sequence: drains in-flight flips and
                    // completions, preserves the latched scanout state.
                    let addr = s.presenter.sources[0].programmed_address;
                    let vis = s.presenter.sources[0].visible;
                    let committed = s.is_committed(0);
                    let resident = s.is_resident(0);
                    assert_eq!(s.tdr_reset(0), Ok(()));
                    assert_eq!(s.presenter.sources[0].pending_len, 0);
                    assert_eq!(s.presenter.take_completion(0), None);
                    assert_eq!(s.presenter.sources[0].programmed_address, addr);
                    assert_eq!(s.presenter.sources[0].visible, vis);
                    assert_eq!(s.is_committed(0), committed);
                    assert_eq!(s.is_resident(0), resident);
                }
            }
            assert!(s.check_invariants(0), "order {order:?} event {event}");
        }
        // Settle: two vblanks; latch/program/completion only while resident.
        let mut k = 0;
        while k < 2 {
            let resident = s.is_resident(0);
            let plan = s.vblank(0).unwrap();
            if plan_has_program(&plan) || plan_has_retire(&plan) {
                assert!(resident, "order {order:?}: latch while evicted");
            }
            assert_eq!(
                plan_has_program(&plan),
                plan_has_retire(&plan),
                "order {order:?}: program/retire pairing"
            );
            assert!(s.check_invariants(0), "order {order:?} settle {k}");
            k += 1;
        }
        // Teardown restores the exact fresh state.
        s.teardown(0).unwrap();
        assert_eq!(s.presenter.sources[0], SourceState::new());
        assert!(!s.is_committed(0));
        assert!(!s.is_resident(0));
        assert!(s.check_invariants(0));

        count += 1;
        // Next lexicographic permutation of 0..7.
        let mut i = 6;
        while i > 0 && order[i - 1] >= order[i] {
            i -= 1;
        }
        if i == 0 {
            break;
        }
        let mut j = 6;
        while order[j] <= order[i - 1] {
            j -= 1;
        }
        order.swap(i - 1, j);
        order[i..].reverse();
    }
    assert_eq!(count, 5040);
}

#[test]
fn scanout_tdr_reset_mid_flip_drops_in_flight_keeps_scanout() {
    // [V] TDR with a queued flip and a retired completion: both are
    // discarded (the completion can never be honestly reported), the
    // dropped flip is counted, and the latched address, visibility,
    // commit, and residency survive so the head keeps scanning.
    let mut s = session_1080p();
    s.commit(0).unwrap();
    s.note_resident(0, true).unwrap();
    s.set_address(0, 1, 0x1_0000).unwrap();
    s.set_visibility(0, true).unwrap();
    s.queue_flip(0, flip(11, 0x2_0000), 1).unwrap();
    s.vblank(0).unwrap();
    assert_eq!(s.presenter.take_completion(0), Some(11));
    s.queue_flip(0, flip(12, 0x3_0000), 1).unwrap();
    s.queue_flip(0, flip(13, 0x4_0000), 1).unwrap();

    assert_eq!(s.tdr_reset(0), Ok(()));
    assert_eq!(s.presenter.sources[0].pending_len, 0);
    assert_eq!(s.presenter.take_completion(0), None);
    assert_eq!(s.presenter.sources[0].dropped_storm, 2);
    assert_eq!(s.presenter.sources[0].programmed_address, 0x2_0000);
    assert!(s.presenter.sources[0].visible);
    assert!(s.is_committed(0));
    assert!(s.is_resident(0));
    assert!(s.check_invariants(0));
    // TDR reset is idempotent and the source accepts new flips after it.
    assert_eq!(s.tdr_reset(0), Ok(()));
    assert_eq!(s.presenter.sources[0].dropped_storm, 2);
    s.queue_flip(0, flip(14, 0x5_0000), 1).unwrap();
    let plan = s.vblank(0).unwrap();
    assert!(plan_has_program(&plan));
    assert_eq!(s.presenter.take_completion(0), Some(14));
}

#[test]
fn scanout_teardown_restores_and_reuses() {
    // [V] A fully-driven session tears down to fresh state and the same
    // source immediately accepts a brand-new modeset sequence.
    let mut s = session_1080p();
    s.commit(0).unwrap();
    s.note_resident(0, true).unwrap();
    s.set_address(0, 1, 0x1_0000).unwrap();
    s.set_visibility(0, true).unwrap();
    s.queue_flip(0, flip(1, 0x2_0000), 1).unwrap();
    s.vblank(0).unwrap();
    assert_eq!(s.presenter.take_completion(0), Some(1));

    s.teardown(0).unwrap();
    // Source state is exactly fresh (the monotonic vblank counter is the
    // only thing teardown keeps, per the blink rules).
    assert_eq!(s.presenter.sources[0], SourceState::new());
    assert!(!s.is_committed(0));
    assert!(!s.is_resident(0));
    // Teardown is idempotent.
    s.teardown(0).unwrap();
    assert_eq!(s.presenter.sources[0], SourceState::new());

    // Reuse after teardown.
    s.presenter
        .control_interrupt(InterruptKind::CrtcVsync, true);
    s.commit(D3DDDI_ID_ALL).unwrap();
    s.note_resident(0, true).unwrap();
    s.set_address(0, 1, 0x3_0000).unwrap();
    s.set_visibility(0, true).unwrap();
    s.queue_flip(0, flip(2, 0x4_0000), 1).unwrap();
    let plan = s.vblank(0).unwrap();
    assert!(plan_has_program(&plan));
    assert_eq!(s.presenter.sources[0].programmed_address, 0x4_0000);
    assert!(s.check_invariants(0));
}

#[test]
fn scanout_iso_params_golden_and_rejections() {
    // [V] The ISO programming matches the repo window-encoder oracle
    // shape (ctxdma + offset>>8 + pitch>>6) with the stricter nvkms
    // 1024-byte offset alignment, and rejects every contract violation
    // fail-closed.
    let iso = program_iso_params(
        0xbeef_0001,
        0x2_1234_5400,
        7680,
        1920,
        PresentFormat::X8R8G8B8,
    )
    .unwrap();
    assert_eq!(
        iso,
        IsoProgram {
            ctx_dma: 0xbeef_0001,
            offset_units: 0x0212_3454,
            pitch_units: 120,
            format: 0xe6,
        }
    );
    // Zero offset with a live handle is legal (surface at ctxdma base).
    let iso = program_iso_params(7, 0, 7680, 1920, PresentFormat::X8R8G8B8).unwrap();
    assert_eq!(iso.offset_units, 0);

    let bad_addr = Err(ScanoutError::Present(PresentError::NullAddress));
    assert_eq!(
        program_iso_params(0, 0x1000, 7680, 1920, PresentFormat::X8R8G8B8),
        bad_addr
    );
    assert_eq!(
        program_iso_params(7, 0x101, 7680, 1920, PresentFormat::X8R8G8B8),
        bad_addr
    );
    assert_eq!(
        program_iso_params(7, 0x100, 7680, 1920, PresentFormat::X8R8G8B8),
        bad_addr
    );
    assert_eq!(
        program_iso_params(7, 1u64 << 40, 7680, 1920, PresentFormat::X8R8G8B8),
        bad_addr
    );
    let bad_pitch = Err(ScanoutError::Present(PresentError::BadPitch));
    assert_eq!(
        program_iso_params(7, 0x1000, 7681, 1920, PresentFormat::X8R8G8B8),
        bad_pitch
    );
    assert_eq!(
        program_iso_params(7, 0x1000, 0, 1920, PresentFormat::X8R8G8B8),
        bad_pitch
    );
    assert_eq!(
        program_iso_params(7, 0x1000, 0x2000 << 6, 1920, PresentFormat::X8R8G8B8),
        bad_pitch
    );
    assert_eq!(
        program_iso_params(7, 0x1000, 7616, 1920, PresentFormat::X8R8G8B8),
        bad_pitch
    );
}

#[test]
fn scanout_format_table_matches_c67e_header() {
    // [V] PresentFormat -> NVC67E_SET_PARAMS_FORMAT_* per clc67e.h:138-152.
    assert_eq!(nv_params_format(PresentFormat::B8G8R8A8), 0xcf);
    assert_eq!(nv_params_format(PresentFormat::A8R8G8B8), 0xcf);
    assert_eq!(nv_params_format(PresentFormat::X8R8G8B8), 0xe6);
    assert_eq!(nv_params_format(PresentFormat::R8G8B8A8), 0xd5);
    assert_eq!(nv_params_format(PresentFormat::A2R10G10B10), 0xdf);
    assert_eq!(nv_params_format(PresentFormat::Fp16), 0xca);
}

#[test]
fn scanout_vram_seam_end_to_end() {
    // [V] VRAM allocation -> ScanoutAlloc bind -> session residency ->
    // queued flip at the allocation base latches exactly that address;
    // eviction suppresses the program until residency returns.
    use crate::gpu::vram_vaspace_model::{
        AllocAlign, PhysicalMemory, PhysicalSegmentKind, ScanoutAlloc, ScanoutArch,
        ScanoutGeometry, ScanoutLayout,
    };

    let mut memory = PhysicalMemory::new(
        0x1_0000_0000,
        1u64 << 30,
        256u64 << 20,
        0x2_0000_0000,
        1u64 << 30,
    )
    .unwrap();
    let handle = memory
        .alloc(
            PhysicalSegmentKind::VramInvisible,
            9u64 << 20,
            AllocAlign::Page4k,
            true,
            false,
        )
        .unwrap();
    let mut alloc = ScanoutAlloc::bind(
        ScanoutArch::Ampere,
        &handle,
        ScanoutGeometry {
            width: 1920,
            height: 1080,
            bytes_per_pixel: 4,
            pitch_bytes: 7680,
            layout: ScanoutLayout::Pitch,
        },
    )
    .unwrap();
    assert!(!alloc.is_resident());

    let mut s = session_1080p();
    s.commit(0).unwrap();
    // Residency flows from the allocation record into the session.
    s.note_resident(0, alloc.is_resident()).unwrap();
    assert_eq!(
        s.queue_flip(0, flip(5, alloc.base), 1),
        Err(ScanoutError::NotResident)
    );
    alloc.set_resident(true);
    s.note_resident(0, alloc.is_resident()).unwrap();
    s.set_address(0, 1, alloc.base).unwrap();
    s.set_visibility(0, true).unwrap();
    s.queue_flip(0, flip(5, alloc.base), 1).unwrap();
    let plan = s.vblank(0).unwrap();
    assert!(plan_has_program(&plan));
    assert_eq!(s.presenter.sources[0].programmed_address, alloc.base);

    // Eviction suppresses the next latch without dropping the queue.
    alloc.set_resident(false);
    s.note_resident(0, alloc.is_resident()).unwrap();
    s.set_address(0, 1, alloc.base).unwrap_err();
    assert!(s.check_invariants(0));
}

// ---------------------------------------------------------------------------
// Scanout power/TDR join (G5-5d) property tests [V]
// ---------------------------------------------------------------------------

use crate::gpu::display::gate5_rollback_model::{ForwardStep, Terminal, ROLLBACK_BUDGET_MS};
use crate::gpu::power_lifecycle_model::{LifecycleError, LifecycleState};

fn power_1080p() -> ScanoutPower {
    let mut p = ScanoutPower::with_default_budget(0x100, 2200, 1125, 1080);
    p.session
        .presenter
        .control_interrupt(InterruptKind::CrtcVsync, true);
    p
}

fn drive_full_visible(p: &mut ScanoutPower) {
    p.commit(0).unwrap();
    p.note_resident(0, true).unwrap();
    p.set_address(0, 1, 0x1_0000).unwrap();
    p.set_visibility(0, true).unwrap();
    p.queue_flip(0, flip(21, 0x2_0000), 1).unwrap();
    p.vblank(0).unwrap();
    assert_eq!(p.session.presenter.take_completion(0), Some(21));
}

fn assert_gated_while_not_running(p: &mut ScanoutPower) {
    // [V] Programming entries refuse outside RunningD0; blanking,
    // residency reports, and teardown keep working everywhere.
    let gated = ScanoutPowerError::Lifecycle(LifecycleError::BadTransition);
    assert_eq!(p.commit(0), Err(gated));
    assert_eq!(p.set_address(0, 1, 0x9_0000), Err(gated));
    assert_eq!(p.queue_flip(0, flip(22, 0x9_0000), 1), Err(gated));
    assert_eq!(p.set_visibility(0, true), Err(gated));
    assert_eq!(
        p.vblank(0).map(|_| ()),
        Err(gated),
        "vblank must not latch/notify outside D0"
    );
    assert_eq!(p.set_visibility(0, false), Ok(()));
    assert_eq!(p.note_resident(0, false), Ok(()));
    assert_eq!(p.teardown(0), Ok(()));
}

#[test]
fn scanout_power_d0_d3_d0_cycle_all_sleep_kinds() {
    // [V] D0 -> sleep -> D0 for D3Hot, S3, and S4 with uniform mechanics:
    // intent (commit/address/visible) preserved, residency dropped,
    // in-flight drained, programming gated while asleep, and the resume
    // re-drive latches only after re-residency.
    for kind in [SleepKind::D3Hot, SleepKind::S3, SleepKind::S4] {
        let mut p = power_1080p();
        drive_full_visible(&mut p);
        p.queue_flip(0, flip(22, 0x3_0000), 1).unwrap();
        let before = p.remaining_ms();

        p.sleep(kind).unwrap();
        assert_eq!(p.lifecycle, LifecycleState::SleepingD3);
        assert!(p.remaining_ms() < before);
        // Intent preserved, backing dropped, queues drained.
        assert!(p.session.is_committed(0));
        assert_eq!(p.session.presenter.sources[0].programmed_address, 0x2_0000);
        assert!(p.session.presenter.sources[0].visible);
        assert!(!p.session.is_resident(0));
        assert_eq!(p.session.presenter.sources[0].pending_len, 0);
        assert_eq!(p.session.presenter.take_completion(0), None);
        assert!(p.session.check_invariants(0));

        assert_gated_while_not_running(&mut p);
        // The FALSE + teardown probes above blanked source 0; re-drive a
        // clean sleep/wake pair for the resume leg of this kind.
        let mut p = power_1080p();
        drive_full_visible(&mut p);
        p.sleep(kind).unwrap();
        p.wake().unwrap();
        assert_eq!(p.lifecycle, LifecycleState::RunningD0);
        // Intent survived; the latch still waits for re-residency.
        assert!(p.session.is_committed(0));
        assert_eq!(
            p.queue_flip(0, flip(23, 0x4_0000), 1),
            Err(ScanoutPowerError::Scanout(ScanoutError::NotResident))
        );
        p.note_resident(0, true).unwrap();
        p.queue_flip(0, flip(23, 0x4_0000), 1).unwrap();
        let plan = p.vblank(0).unwrap();
        assert!(plan_has_program(&plan));
        assert_eq!(p.session.presenter.take_completion(0), Some(23));
        assert!(p.session.check_invariants(0));
    }
}

#[test]
fn scanout_power_wake_rejects_queued_while_asleep() {
    // [V] A flip queued behind the join's back during D3 (simulated KMD
    // bug, written straight into the presenter) fails wake closed with
    // SessionDirty; the lifecycle stays asleep and nothing latches.
    let mut p = power_1080p();
    drive_full_visible(&mut p);
    p.sleep(SleepKind::D3Hot).unwrap();
    p.session.presenter.sources[0].pending[0] = Some(flip(99, 0x9_0000));
    p.session.presenter.sources[0].pending_len = 1;
    assert_eq!(p.wake(), Err(ScanoutPowerError::SessionDirty));
    assert_eq!(p.lifecycle, LifecycleState::SleepingD3);
    // Draining the rogue entry (stop path) unblocks wake.
    p.session.presenter.sources[0].pending[0] = None;
    p.session.presenter.sources[0].pending_len = 0;
    p.wake().unwrap();
    assert_eq!(p.lifecycle, LifecycleState::RunningD0);
}

#[test]
fn scanout_power_tdr_reset_restart() {
    // [V] TDR reset drops in-flight flips but keeps the last good scanout
    // on screen; restart tears down explicitly and the fresh DDI stream
    // re-drives from scratch.
    let mut p = power_1080p();
    drive_full_visible(&mut p);
    p.queue_flip(0, flip(24, 0x5_0000), 1).unwrap();

    p.reset_from_timeout().unwrap();
    assert_eq!(p.lifecycle, LifecycleState::TdrResetting);
    assert_eq!(p.session.presenter.sources[0].pending_len, 0);
    assert_eq!(p.session.presenter.sources[0].dropped_storm, 1);
    assert_eq!(p.session.presenter.sources[0].programmed_address, 0x2_0000);
    assert!(p.session.presenter.sources[0].visible);
    assert!(p.session.is_committed(0));
    assert!(p.session.is_resident(0));
    assert!(p.session.check_invariants(0));
    assert_gated_while_not_running(&mut p);

    // Restart territory: a second reset is a bad transition, restart works.
    assert_eq!(
        p.reset_from_timeout().map(|_| ()),
        Err(ScanoutPowerError::Lifecycle(LifecycleError::BadTransition))
    );
    // Re-drive a clean reset first (the gate probes above tore source 0).
    let mut p = power_1080p();
    drive_full_visible(&mut p);
    p.reset_from_timeout().unwrap();
    p.restart_from_timeout().unwrap();
    assert_eq!(p.lifecycle, LifecycleState::RunningD0);
    assert_eq!(p.session.presenter.sources[0], SourceState::new());
    assert!(!p.session.is_committed(0));
    assert!(!p.session.is_resident(0));
    // Fresh DDI stream works after restart.
    drive_full_visible(&mut p);
    assert!(p.session.check_invariants(0));
}

#[test]
fn scanout_power_stop_remove_matrix() {
    // [V] StopDevice from every stoppable state and RemoveDevice from every
    // live state end torn-down in the terminal lifecycle state; stop/remove
    // from terminal states fail closed as bad transitions.
    for setup in 0..3 {
        let mut p = power_1080p();
        drive_full_visible(&mut p);
        match setup {
            0 => {}
            1 => {
                p.sleep(SleepKind::S3).unwrap();
            }
            _ => {
                p.reset_from_timeout().unwrap();
            }
        }
        p.stop_device().unwrap();
        assert_eq!(p.lifecycle, LifecycleState::Stopped);
        assert_eq!(p.session.presenter.sources[0], SourceState::new());
        assert!(!p.session.is_committed(0));
    }
    let mut p = power_1080p();
    p.stop_device().unwrap();
    assert_eq!(
        p.stop_device().map(|_| ()),
        Err(ScanoutPowerError::Lifecycle(LifecycleError::BadTransition))
    );

    for setup in 0..3 {
        let mut p = power_1080p();
        drive_full_visible(&mut p);
        match setup {
            0 => {}
            1 => {
                p.sleep(SleepKind::S4).unwrap();
            }
            _ => {
                p.reset_from_timeout().unwrap();
            }
        }
        let before = p.remaining_ms();
        p.remove_device().unwrap();
        assert_eq!(p.lifecycle, LifecycleState::SurpriseRemoved);
        assert_eq!(p.session.presenter.sources[0], SourceState::new());
        // Surprise plan has zero GPU steps: removal spends nothing.
        assert_eq!(p.remaining_ms(), before);
    }
    let mut p = power_1080p();
    p.remove_device().unwrap();
    assert_eq!(
        p.remove_device().map(|_| ()),
        Err(ScanoutPowerError::Lifecycle(LifecycleError::BadTransition))
    );
}

#[test]
fn scanout_power_fail_modeset_every_prefix() {
    // [V] Failing AT each of the 14 forward steps: the rollback side
    // reports Clean with the gate back to DENY inside the total budget,
    // and the session side needs nothing before the surface pin (but must
    // already be unlatched/invisible/queue-free) and tears down after it.
    // BasicDisplay-safe = unlatched + invisible + Clean + DENY.
    for k in 0..14usize {
        let failed = ForwardStep::from_index(k).unwrap();
        let mut p = power_1080p();
        if k <= ForwardStep::AllocIsoResources.index() {
            p.commit(0).unwrap();
        } else {
            drive_full_visible(&mut p);
            p.queue_flip(0, flip(25, 0x6_0000), 1).unwrap();
        }
        let before = p.remaining_ms();
        let outcome = p.fail_modeset_at(failed, 0).unwrap();
        assert_eq!(outcome.terminal, Terminal::Clean, "prefix {k}");
        assert_eq!(outcome.gate_returns_deny, k > 0, "prefix {k}");
        assert!(outcome.spent_ms <= ROLLBACK_BUDGET_MS, "prefix {k}");
        assert_eq!(p.remaining_ms(), before - outcome.spent_ms);
        if k <= ForwardStep::AllocIsoResources.index() {
            assert_eq!(outcome.action, ModesetSessionAction::None, "prefix {k}");
            // Commit intent survives; no scanout exists to tear down.
            assert!(p.session.is_committed(0));
            assert_eq!(p.session.presenter.sources[0].programmed_address, 0);
            assert!(!p.session.presenter.sources[0].visible);
        } else {
            assert_eq!(outcome.action, ModesetSessionAction::Teardown, "prefix {k}");
            assert_eq!(p.session.presenter.sources[0], SourceState::new());
            assert!(!p.session.is_committed(0));
            assert!(!p.session.is_resident(0));
        }
        assert!(p.session.check_invariants(0), "prefix {k}");
    }
    // SessionDirty: a latched session cannot meet a pre-pin failure.
    let mut p = power_1080p();
    drive_full_visible(&mut p);
    let before = p.remaining_ms();
    assert_eq!(
        p.fail_modeset_at(ForwardStep::HwGateAllow, 0).map(|_| ()),
        Err(ScanoutPowerError::SessionDirty)
    );
    // Nothing mutated, nothing spent.
    assert_eq!(p.remaining_ms(), before);
    assert_eq!(p.session.presenter.sources[0].programmed_address, 0x2_0000);
}

#[test]
fn scanout_power_budget_exhaustion_is_fail_closed() {
    // [V] Past the allowance, transitions report BudgetExhausted AFTER the
    // CPU-local subset ran (lifecycle advanced, session safe); an exact-fit
    // allowance succeeds with zero remaining.
    let mut p = ScanoutPower::new(0x100, 2200, 1125, 1080, 100);
    drive_full_visible(&mut p);
    assert_eq!(
        p.sleep(SleepKind::D3Hot),
        Err(ScanoutPowerError::BudgetExhausted)
    );
    assert_eq!(p.lifecycle, LifecycleState::SleepingD3);
    assert!(!p.session.is_resident(0));
    assert_eq!(p.session.presenter.sources[0].pending_len, 0);
    assert_eq!(p.remaining_ms(), 100);

    let mut p = ScanoutPower::new(0x100, 2200, 1125, 1080, 100);
    drive_full_visible(&mut p);
    let outcome = p.fail_modeset_at(ForwardStep::SetVisible, 0);
    assert_eq!(outcome.map(|_| ()), Err(ScanoutPowerError::BudgetExhausted));
    assert_eq!(p.session.presenter.sources[0], SourceState::new());
    assert_eq!(p.remaining_ms(), 100);

    let mut p = ScanoutPower::new(0x100, 2200, 1125, 1080, 100);
    drive_full_visible(&mut p);
    assert_eq!(
        p.reset_from_timeout(),
        Err(ScanoutPowerError::BudgetExhausted)
    );
    assert_eq!(p.lifecycle, LifecycleState::TdrResetting);
    assert_eq!(p.session.presenter.sources[0].pending_len, 0);

    // Exact fit: sleep costs 2035 ms (mirrored undo bounds), restart 25 ms.
    let mut p = ScanoutPower::new(0x100, 2200, 1125, 1080, 2035);
    drive_full_visible(&mut p);
    p.sleep(SleepKind::D3Hot).unwrap();
    assert_eq!(p.remaining_ms(), 0);
    p.wake().unwrap();
    p.note_resident(0, true).unwrap();
    assert_eq!(
        p.sleep(SleepKind::D3Hot),
        Err(ScanoutPowerError::BudgetExhausted)
    );
}

#[test]
fn on_vblank_gated_defers_latch_until_resident() {
    let mut p = presenter_1080p();
    p.request_flip(0, flip(1, 0x2_0000), 1).unwrap();
    let vblank_before = p.vblank;
    // Not resident: tick/vblank still advance and vsync notifies emit,
    // but no scanout programs and nothing retires (queue preserved).
    let plan = p.on_vblank_gated(0, false).unwrap();
    assert_eq!(p.vblank, vblank_before + 1);
    assert_eq!(plan.len, 2, "only NotifyVsync + NotifyDpc expected");
    assert!(plan.ops[..plan.len].iter().all(|op| !matches!(
        op,
        Some(PresentOp::ProgramScanout { .. } | PresentOp::RetireFlip { .. })
    )));
    assert_eq!(p.take_completion(0), None);
    // Resident on the next vblank: exactly that flip latches + retires.
    let plan = p.on_vblank_gated(0, true).unwrap();
    assert_eq!(plan.len, 4);
    assert_eq!(p.take_completion(0), Some(1));
    assert_eq!(p.take_completion(0), None);
    // Unknown source id fails closed.
    assert!(p.on_vblank_gated(99, true).is_err());
}

#[test]
fn iso_program_matches_surface_contract() {
    let iso = program_iso_params(0x1234, 0x2000, 7680, 1920, PresentFormat::X8R8G8B8).unwrap();
    assert!(iso.matches_surface(1920, PresentFormat::X8R8G8B8));
    // Width is not stored: a narrower surface the pitch still covers
    // produces the same program dwords.
    assert!(iso.matches_surface(800, PresentFormat::X8R8G8B8));
    // Wider than the pitch covers -> the program would be rejected.
    assert!(!iso.matches_surface(2560, PresentFormat::X8R8G8B8));
    // Different format dword -> different program.
    assert!(!iso.matches_surface(1920, PresentFormat::A8R8G8B8));
    // Pitch-unit overflow fails closed instead of wrapping.
    let mut overflow = iso;
    overflow.pitch_units = u32::MAX;
    assert!(!overflow.matches_surface(1920, PresentFormat::X8R8G8B8));
    // Mutation spot-check (C-21 M25, survivor): replacing
    // checked_mul(64) with wrapping_mul(64) is indistinguishable
    // here. Even at the exact aliasing boundary (+2^26 units wraps
    // the byte pitch back to 7680), the final struct-equality
    // against program_iso_params output rejects the non-canonical
    // pitch_units, so both variants return false for every input.
    let mut alias = iso;
    alias.pitch_units += 1 << 26;
    assert!(!alias.matches_surface(1920, PresentFormat::X8R8G8B8));
}

#[test]
fn session_clear_latched_address_only_matches() {
    // [V] S2 teardown: clearing a retired surface address is exact —
    // a non-match leaves the latch untouched, a match clears it and
    // forces the source invisible so check_invariants holds.
    let mut s = ScanoutSession::new(0x100, 2200, 1125, 1080);
    s.note_resident(0, true).unwrap();
    s.set_address(0, 1, 0x2000_0000).unwrap();
    s.set_visibility(0, true).unwrap();
    assert_eq!(s.clear_latched_address(0, 0x3000_0000), Ok(false));
    assert_eq!(s.latched_address(0), Some(0x2000_0000));
    assert!(s.is_visible(0));
    assert_eq!(s.clear_latched_address(0, 0x2000_0000), Ok(true));
    assert_eq!(s.latched_address(0), None);
    assert!(!s.is_visible(0));
    assert!(s.check_invariants(0));
}

#[test]
fn present_form_selection_and_handle_validation_fail_closed() {
    // Public DXGKARG_PRESENT / DXGK_ALLOCATIONLIST: source element is 1,
    // destination element is 2, element 0 is always NULL. Present form
    // from DXGK_PRESENTFLAGS selects the documented presence rules;
    // unsupported/ambiguous combinations refuse.
    assert_eq!(DXGK_PRESENT_SOURCE_INDEX, 1);
    assert_eq!(DXGK_PRESENT_DESTINATION_INDEX, 2);
    assert_ne!(DXGK_PRESENT_SOURCE_INDEX, 0);
    assert_ne!(DXGK_PRESENT_DESTINATION_INDEX, 0);

    assert_eq!(
        select_present_form(DXGK_PRESENTFLAG_BLT),
        Ok(PresentForm::Blt)
    );
    assert_eq!(
        select_present_form(DXGK_PRESENTFLAG_FLIP),
        Ok(PresentForm::Flip)
    );
    assert_eq!(
        select_present_form(DXGK_PRESENTFLAG_COLOR_FILL),
        Ok(PresentForm::ColorFill)
    );
    // Auxiliary documented Blt/flip bits (LinearToSrgb, FlipWithNoWait)
    // do not change the form.
    assert_eq!(
        select_present_form(DXGK_PRESENTFLAG_BLT | 0x40),
        Ok(PresentForm::Blt)
    );
    assert_eq!(
        select_present_form(DXGK_PRESENTFLAG_FLIP | 0x08),
        Ok(PresentForm::Flip)
    );
    // No form bit / ambiguous combinations / unsupported stereo, MPO,
    // and reserved bits all fail closed.
    assert_eq!(select_present_form(0), Err(PresentFormError::NoFormFlag));
    assert_eq!(
        select_present_form(DXGK_PRESENTFLAG_BLT | DXGK_PRESENTFLAG_FLIP),
        Err(PresentFormError::AmbiguousFlags)
    );
    assert_eq!(
        select_present_form(DXGK_PRESENTFLAG_BLT | DXGK_PRESENTFLAG_COLOR_FILL),
        Err(PresentFormError::AmbiguousFlags)
    );
    assert_eq!(
        select_present_form(DXGK_PRESENTFLAG_FLIP | DXGK_PRESENTFLAG_COLOR_FILL),
        Err(PresentFormError::AmbiguousFlags)
    );
    assert_eq!(
        select_present_form(
            DXGK_PRESENTFLAG_BLT | DXGK_PRESENTFLAG_FLIP | DXGK_PRESENTFLAG_COLOR_FILL
        ),
        Err(PresentFormError::AmbiguousFlags)
    );
    for unsupported in [0x100u32, 0x200, 0x400, 0x800, 0x1000, 0x8000] {
        assert_eq!(
            select_present_form(DXGK_PRESENTFLAG_FLIP | unsupported),
            Err(PresentFormError::UnsupportedFlags),
            "unsupported flags {unsupported:#x} must deny"
        );
    }

    // Selected indices are documented per form; presence rules match
    // DXGKDDI_PRESENT (Blt both, Flip source-only, ColorFill dest-only).
    let blt = PresentForm::Blt;
    assert_eq!(blt.source_index(), 1);
    assert_eq!(blt.destination_index(), 2);
    assert!(blt.source_present() && blt.destination_present());
    assert_eq!(validate_present_form_handles(blt, 0x11, 0x22), Ok(()));
    assert_eq!(
        validate_present_form_handles(blt, 0, 0x22),
        Err(PresentFormError::MissingSource)
    );
    assert_eq!(
        validate_present_form_handles(blt, 0x11, 0),
        Err(PresentFormError::MissingDestination)
    );

    let flip = PresentForm::Flip;
    assert_eq!(flip.source_index(), 1);
    assert_eq!(flip.destination_index(), 2);
    assert!(flip.source_present() && !flip.destination_present());
    assert_eq!(validate_present_form_handles(flip, 0x11, 0), Ok(()));
    assert_eq!(
        validate_present_form_handles(flip, 0, 0),
        Err(PresentFormError::MissingSource)
    );
    assert_eq!(
        validate_present_form_handles(flip, 0x11, 0x22),
        Err(PresentFormError::UnexpectedDestination)
    );

    let fill = PresentForm::ColorFill;
    assert_eq!(fill.source_index(), 1);
    assert_eq!(fill.destination_index(), 2);
    assert!(!fill.source_present() && fill.destination_present());
    assert_eq!(validate_present_form_handles(fill, 0, 0x22), Ok(()));
    assert_eq!(
        validate_present_form_handles(fill, 0x11, 0x22),
        Err(PresentFormError::UnexpectedSource)
    );
    assert_eq!(
        validate_present_form_handles(fill, 0, 0),
        Err(PresentFormError::MissingDestination)
    );
}

#[test]
fn flip_fence_tracker_keys_all_fields_and_is_per_adapter() {
    // S5: payload-only changes (completed present id, DMA fence, node)
    // emit even when the flip-token fence is unchanged; exact repeats
    // suppress; per-adapter trackers are independent.
    let base = FlipFenceObservation::new(160, 80, 42, 0);
    let mut a = FlipFenceTracker::new();
    let mut b = FlipFenceTracker::new();
    assert_eq!(a.last(), None);
    assert_eq!(b.last(), None);
    assert!(a.observe(base), "first observation must emit");
    assert!(!a.observe(base), "exact repeat must suppress");
    assert!(
        a.observe(FlipFenceObservation::new(160, 81, 42, 0)),
        "payload-only present-id change must emit"
    );
    assert!(!a.observe(FlipFenceObservation::new(160, 81, 42, 0)));
    assert!(
        a.observe(FlipFenceObservation::new(160, 81, 43, 0)),
        "payload-only DMA-fence change must emit"
    );
    assert!(
        a.observe(FlipFenceObservation::new(160, 81, 43, 1)),
        "node-ordinal change must emit"
    );
    assert!(
        a.observe(FlipFenceObservation::new(161, 81, 43, 1)),
        "token-fence change must emit"
    );

    // Adapter B is independent of adapter A: its first observation of
    // the same tuple as A's last still emits, and updates on A/B never
    // suppress or alter each other.
    assert!(b.observe(FlipFenceObservation::new(161, 81, 43, 1)));
    assert!(!b.observe(FlipFenceObservation::new(161, 81, 43, 1)));
    assert!(a.observe(FlipFenceObservation::new(162, 81, 43, 1)));
    assert!(
        !b.observe(FlipFenceObservation::new(161, 81, 43, 1)),
        "adapter A's newer observation must not change adapter B"
    );
    assert!(
        b.observe(FlipFenceObservation::new(161, 82, 43, 1)),
        "adapter B payload-only change after A advanced must emit"
    );
    assert_eq!(
        a.last().map(|o| o.flip_token_fence),
        Some(162),
        "adapter B's observation must not change adapter A"
    );
    assert_eq!(
        b.last().map(|o| o.completed_present_id),
        Some(82),
        "adapter B stored its own observation"
    );
}
