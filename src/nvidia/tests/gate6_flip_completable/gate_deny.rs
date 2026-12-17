//! Deny-by-default gate invariant at every core seat: zero completions with
//! frozen counters (FLIP-6 preserves it) (`[V]` host/core only).

use super::support::*;
use nv_win_core::gpu::display::flip_chain_model::FlipChainError;
use nv_win_core::gpu::display::flip_completion_model::finished_notifier_record;
use nv_win_core::gpu::display::present_model::PresentFormat;
use nv_win_core::gpu::display::scanout_presenter::{
    accept_proven_vblank, AtomicVblankLatch, PresenterConfig, PresenterError, ProvenVblankToken,
    ScanoutPresenter, SubmitOutcome,
};
use nv_win_core::gpu::display::vblank_notify_model::{VblankNotifyChain, VIDPN_TARGET_ID_SOURCE0};
use nv_win_core::gpu::vram_vaspace_model::{
    AllocationHandle, PhysicalSegmentKind, ScanoutAlloc, ScanoutArch, ScanoutGeometry,
    ScanoutLayout,
};
use nv_win_core::hw_gate::{DenyReason, GateDecision};

fn standalone_proof_token(
    address: u64,
    ts_ns: u64,
    count: u8,
    proof: &mut VblankNotifyChain,
) -> ProvenVblankToken {
    let _ = proof.note_notifier_bound();
    proof.set_head_latch_address(Some(address));
    proof.set_flip_retire_pending(false);
    accept_proven_vblank(
        proof,
        0,
        address,
        CLASS,
        &finished_notifier_record(count),
        ts_ns,
        true,
    )
    .expect("standalone proof mints a token for its configured address")
}

fn register_facade_backing(facade: &mut ScanoutPresenter, i: usize) {
    let geometry = ScanoutGeometry {
        width: 1920,
        height: 1080,
        bytes_per_pixel: 4,
        pitch_bytes: PITCH,
        layout: ScanoutLayout::Pitch,
    };
    let handle = AllocationHandle {
        id: 1 + i as u32,
        kind: PhysicalSegmentKind::VramInvisible,
        base: buf_pa(i),
        size: FRAME,
        pinned: true,
        evictable: false,
    };
    let alloc = ScanoutAlloc::bind(ScanoutArch::Ampere, &handle, geometry).unwrap();
    let backing = ScanoutPresenter::plan_registration_backing(
        &alloc,
        buf_pa(i),
        buf_va(i),
        PresentFormat::B8G8R8A8,
    )
    .unwrap();
    facade.register_buffer(i, backing).unwrap();
    facade.note_buffer_resident(i, true).unwrap();
}

fn gate_denied_facade() -> ScanoutPresenter {
    let cfg = PresenterConfig {
        opt_in_present: false,
        prev_boot_abrupt: false,
        ack_crash: false,
        ctx_dma: 0x1234,
        ctxdma_base: 0,
    };
    let mut facade =
        ScanoutPresenter::new(0, 0, VIDPN_TARGET_ID_SOURCE0, NBUF, timing_1080p60(), cfg).unwrap();
    for i in 0..NBUF {
        register_facade_backing(&mut facade, i);
    }
    facade
}

fn assert_closed_gate_refuses_submit(facade: &mut ScanoutPresenter) {
    let result = facade.consult_gate();
    assert_eq!(result.decision, GateDecision::Deny(DenyReason::NoOptIn));
    assert!(!facade.gate_allowed());
    assert_eq!(
        facade.submit_present(buf_va(0), PITCH, PresentFormat::B8G8R8A8),
        SubmitOutcome::Denied(GateDecision::Deny(DenyReason::NoOptIn))
    );
    assert_eq!(facade.chain().pending_len(), 0);
    assert_eq!(facade.chain().counters().submitted, 0);
}

fn assert_proof_tokens_drop_without_counters(facade: &mut ScanoutPresenter) {
    // A proof-minted hardware token drains through the closed gate as an
    // empty batch: zero completions, frozen counters, frozen fence.
    let mut proof = new_proof_chain();
    let latch = AtomicVblankLatch::new();
    let token0 = standalone_proof_token(buf_va(0), 1_000, 1, &mut proof);
    assert!(latch.claim(&token0));
    let drained = facade.drain_latch(&latch).unwrap().expect("latched");
    assert_eq!(drained.len, 0);
    let token1 = standalone_proof_token(buf_va(0), 2_000, 2, &mut proof);
    let direct = facade.on_vblank(&token1).unwrap();
    assert_eq!(direct.len, 0);

    assert_eq!(facade.chain().pending_len(), 0);
    assert_eq!(facade.chain().last_emitted_token(), 0);
    assert_eq!(facade.chain().counters().submitted, 0);
    assert_eq!(facade.chain().counters().flipped, 0);
    assert_eq!(facade.chain().counters().hw_events, 0);
    assert_eq!(facade.chain().counters().invalid_events, 0);
    assert_eq!(facade.chain().counters().duplicate_events, 0);
    assert_eq!(facade.chain().counters().cancelled, 0);
    assert_eq!(facade.chain().counters().failed_honest, 0);
}

fn assert_frozen_ack_refuse_and_drain(facade: &mut ScanoutPresenter) {
    assert_eq!(
        facade.note_program_accepted(1).unwrap_err(),
        PresenterError::Chain(FlipChainError::WrongState)
    );
    assert_eq!(
        facade.note_program_refused(1, 1_000).unwrap_err(),
        PresenterError::Chain(FlipChainError::WrongState)
    );
    assert_eq!(
        facade.submit_present(buf_va(1), PITCH, PresentFormat::B8G8R8A8),
        SubmitOutcome::Denied(GateDecision::Deny(DenyReason::NoOptIn))
    );

    // Drains settle nothing and leave every counter frozen at zero.
    let stop = facade.drain_for_stop(2_000).unwrap();
    assert_eq!(stop.len, 0);
    assert_eq!(facade.chain().last_emitted_token(), 0);
    assert_eq!(facade.chain().counters().submitted, 0);
    assert_eq!(facade.chain().counters().flipped, 0);
    assert_eq!(facade.chain().counters().failed_honest, 0);
    assert_eq!(facade.chain().counters().cancelled, 0);
    assert_eq!(
        facade.submit_present(buf_va(0), PITCH, PresentFormat::B8G8R8A8),
        SubmitOutcome::Denied(GateDecision::Deny(DenyReason::NoOptIn))
    );
}

#[test]
fn gate_deny_at_every_core_seat_gives_zero_completions_with_frozen_counters() {
    let mut facade = gate_denied_facade();
    assert_closed_gate_refuses_submit(&mut facade);
    assert_proof_tokens_drop_without_counters(&mut facade);
    assert_frozen_ack_refuse_and_drain(&mut facade);
}
