//! Host tests for `vblank_notify_model` (`[A]` vectors, no VM/HW).
//! Every test proves one honest-interim rule: notification only from armed
//! hardware vblank, software ticks frozen, completion only on address match.

use super::super::present_model::{FlipRequest, InterruptKind, PresentFormat};
use super::{encode_notify_plan, ChainError, NotifyOp, VblankNotifyChain, VblankSource};

const TARGET: u32 = 0x100;

fn chain() -> VblankNotifyChain {
    VblankNotifyChain::new(TARGET, 2200, 1125, 1080)
}

fn flip(id: u64, addr: u64) -> FlipRequest {
    FlipRequest {
        present_id: id,
        address: addr,
        segment: 1,
        pitch_bytes: 7680,
        format: PresentFormat::X8R8G8B8,
    }
}

fn has_notify(plan: &super::NotifyPlan) -> bool {
    let mut i = 0;
    while i < plan.len {
        if let Some(Some(NotifyOp::NotifyInterrupt { .. })) = plan.ops.get(i) {
            return true;
        }
        i += 1;
    }
    false
}

fn has_complete(plan: &super::NotifyPlan, id: u64, addr: u64) -> bool {
    let mut i = 0;
    while i < plan.len {
        match plan.ops.get(i) {
            Some(Some(NotifyOp::CompleteFlip {
                present_id,
                address,
            })) if *present_id == id && *address == addr => return true,
            _ => {}
        }
        i += 1;
    }
    false
}

#[test]
fn armed_hw_vblank_notifies_with_latched_address() {
    let mut c = chain();
    assert_eq!(c.source(), VblankSource::None);
    assert!(c.arm_head(0).is_ok());
    c.control_interrupt(InterruptKind::CrtcVsync, true);
    assert!(c.queue_flip(flip(7, 0x4000)).is_ok());
    let plan = c.hardware_vblank(0).unwrap();
    assert!(has_notify(&plan));
    // The notify carries the latched flip address, not a constant.
    let mut saw_addr = false;
    let mut i = 0;
    while i < plan.len {
        if let Some(Some(NotifyOp::NotifyInterrupt {
            kind,
            target_id,
            address,
        })) = plan.ops.get(i)
        {
            assert_eq!(*kind, InterruptKind::CrtcVsync);
            assert_eq!(*target_id, TARGET);
            assert_eq!(*address, 0x4000);
            saw_addr = true;
        }
        i += 1;
    }
    assert!(saw_addr);
    assert!(has_complete(&plan, 7, 0x4000));
    assert_eq!(c.vblank(), 1);
    assert_eq!(c.notified_vblank(), 1);
    // Latch registered: visibility now legal, hw latch matches.
    assert!(c.set_visibility(true).is_ok());
    assert!(c.report_hw_latch(0x4000).is_ok());
}

#[test]
fn vblank_without_flip_still_notifies_but_completes_nothing() {
    let mut c = chain();
    assert!(c.arm_head(0).is_ok());
    c.control_interrupt(InterruptKind::CrtcVsync, true);
    let plan = c.hardware_vblank(0).unwrap();
    assert!(has_notify(&plan));
    assert!(!has_complete(&plan, 0, 0));
    assert_eq!(c.vblank(), 1);
}

#[test]
fn disabled_vblank_advances_silently() {
    let mut c = chain();
    assert!(c.arm_head(0).is_ok());
    // Interrupts never enabled: the retrace is real (counter moves) but
    // nothing is emitted.
    let plan = c.hardware_vblank(0).unwrap();
    assert_eq!(plan.len, 0);
    assert_eq!(c.vblank(), 1);
    assert_eq!(c.notified_vblank(), 0);
}

#[test]
fn software_ticks_stay_frozen() {
    let mut c = chain();
    assert!(c.arm_head(0).is_ok());
    c.control_interrupt(InterruptKind::CrtcVsync, true);
    let (v0, t0) = c.software_tick();
    let mut n = 0;
    while n < 60 {
        let (v, t) = c.software_tick();
        assert_eq!((v, t), (v0, t0));
        n += 1;
    }
    let (line0, vb0) = c.scanline();
    let (v1, t1) = c.software_tick();
    assert_eq!((v1, t1), (v0, t0));
    assert_eq!(c.scanline(), (line0, vb0));
    // One hardware vblank moves everything exactly once.
    let _ = c.hardware_vblank(0).unwrap();
    assert_eq!(c.vblank(), v0 + 1);
}

#[test]
fn disarmed_or_wrong_head_fails_closed() {
    let mut c = chain();
    c.control_interrupt(InterruptKind::CrtcVsync, true);
    assert_eq!(
        c.hardware_vblank(0).unwrap_err(),
        ChainError::NoVblankSource
    );
    assert_eq!(c.vblank(), 0);
    assert!(c.arm_head(1).is_ok());
    assert_eq!(
        c.hardware_vblank(0).unwrap_err(),
        ChainError::NoVblankSource
    );
    assert_eq!(c.vblank(), 0);
    // Right head works.
    assert!(c.hardware_vblank(1).is_ok());
    assert_eq!(c.vblank(), 1);
    // Disarm closes it again.
    c.disarm();
    assert_eq!(
        c.hardware_vblank(1).unwrap_err(),
        ChainError::NoVblankSource
    );
}

#[test]
fn hw_latch_mismatch_rejects_completion() {
    let mut c = chain();
    assert!(c.arm_head(0).is_ok());
    c.control_interrupt(InterruptKind::CrtcVsync, true);
    assert!(c.queue_flip(flip(3, 0x4000)).is_ok());
    let _ = c.hardware_vblank(0).unwrap();
    // Stale/torn latch: a different address must never complete the flip.
    assert_eq!(
        c.report_hw_latch(0x5000).unwrap_err(),
        ChainError::AddressMismatch
    );
    assert!(c.report_hw_latch(0x4000).is_ok());
}

#[test]
fn bad_head_and_blink_rule_rejections() {
    let mut c = chain();
    assert_eq!(c.arm_head(9).unwrap_err(), ChainError::BadHead);
    assert_eq!(c.arm_head(4).unwrap_err(), ChainError::BadHead);
    // Visible without any programmed address stays rejected.
    assert!(c.set_visibility(true).is_err());
}

#[test]
fn notify_plans_are_deterministic() {
    let run = || {
        let mut c = chain();
        c.arm_head(0).unwrap();
        c.control_interrupt(InterruptKind::CrtcVsync, true);
        c.queue_flip(flip(11, 0x8000)).unwrap();
        c.hardware_vblank(0).unwrap()
    };
    let a = run();
    let b = run();
    let mut ea = [0u8; 128];
    let mut eb = [0u8; 128];
    let na = encode_notify_plan(&a, &mut ea);
    let nb = encode_notify_plan(&b, &mut eb);
    assert_eq!(na, nb);
    assert!(na > 0);
    let mut i = 0;
    while i < na {
        assert_eq!(ea[i], eb[i]);
        i += 1;
    }
}
