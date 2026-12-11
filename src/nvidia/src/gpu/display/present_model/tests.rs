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
