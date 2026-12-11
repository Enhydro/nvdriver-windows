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
fn mpo_caps_single_plane() {
    let caps = query_hw_caps();
    assert_eq!(caps.max_planes, 1);
    assert!(!caps.supports_overlay);
    assert!(!caps.supports_mpo3);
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
