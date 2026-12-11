//! Deterministic fuzz suite for `dwm_session_model` (P-Pi-04).
//! Evidence `[V]` offline only: fixed xorshift seed, public APIs only.

use nv_win_core::gpu::display::dwm_session_model::{
    minimal_fixes, run_session, EnablePath, SessionInputs, SessionOutcome, WaitKind,
    WaitOutcomeKind, NOTIF_CRTC_VSYNC, NOTIF_DMA_COMPLETED, NOTIF_MONITORED_FENCE, TDR_DELAY_MS,
};

/// Tiny deterministic xorshift64 PRNG (fixed seeds; fuzz_models style).
struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }
    fn boolean(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
}

#[test]
fn fuzz_random_sessions_hold_invariants() {
    let mut rng = XorShift::new(0xD40A_0004);
    let mut progress = 0u32;
    let mut hangs = 0u32;
    let mut tdrs = 0u32;
    for _ in 0..3000 {
        let mut inp = SessionInputs::healthy();
        inp.notif_mask = (rng.next_u64() as u32) & 0x1f;
        if rng.boolean() {
            inp.notif_mask |= NOTIF_DMA_COMPLETED;
        }
        if rng.boolean() {
            inp.notif_mask |= NOTIF_CRTC_VSYNC;
        }
        if rng.boolean() {
            inp.notif_mask |= NOTIF_MONITORED_FENCE;
        }
        inp.enable_path = match rng.below(4) {
            0 => EnablePath::ControlInterrupt2,
            1 => EnablePath::ControlInterrupt3,
            2 => EnablePath::DisplayOnlyControl,
            _ => EnablePath::Never,
        };
        inp.vsync_target_matches = rng.boolean();
        inp.vsync_phys_addr_valid = rng.boolean();
        inp.query_current_fence_advances = rng.boolean();
        inp.submitted_fence = rng.below(3) as u64;
        inp.source_ever_visible = rng.boolean();
        inp.scanout_programmed = rng.boolean();
        inp.submit_completes_immediately = rng.boolean();
        inp.hw_queue_present_used = rng.boolean();

        let rep = run_session(&inp);
        let rep2 = run_session(&inp);
        assert_eq!(rep, rep2, "non-deterministic session for {inp:?}");

        // First-stall consistency with rows and outcome kind.
        match rep.outcome {
            SessionOutcome::Progress { frames } => {
                progress += 1;
                assert_eq!(frames, rep.frames_completed);
                assert_eq!(rep.first_stalled, None);
                let mut i = 0;
                while i < rep.rows_len {
                    assert_eq!(rep.rows[i].unwrap().outcome, WaitOutcomeKind::Passed);
                    i += 1;
                }
            }
            SessionOutcome::SilentHang { wait } => {
                hangs += 1;
                assert_eq!(rep.first_stalled, Some(wait));
                assert!(!wait.tdr_bounded());
                let last = rep.rows[rep.rows_len - 1].unwrap();
                assert_eq!(last.wait, wait);
                assert_eq!(last.outcome, WaitOutcomeKind::SilentHang);
            }
            SessionOutcome::Tdr { wait, after_ms } => {
                tdrs += 1;
                assert_eq!(rep.first_stalled, Some(wait));
                assert!(wait.tdr_bounded());
                assert_eq!(after_ms, TDR_DELAY_MS);
                let last = rep.rows[rep.rows_len - 1].unwrap();
                assert_eq!(last.outcome, WaitOutcomeKind::Tdr);
                assert_eq!(last.elapsed_ms, TDR_DELAY_MS);
            }
        }
        // Progress requires every gate the loop checks.
        if rep.progress() {
            assert!(inp.vsync_effective());
            assert!(inp.scanout_programmed && inp.source_ever_visible);
            assert!(inp.query_current_fence_advances || inp.submitted_fence == 0);
            assert!(!inp.hw_queue_present_used || inp.has(NOTIF_MONITORED_FENCE));
        }
        // Minimal-fix search always terminates and never panics.
        let (_mask, after) = minimal_fixes(&inp);
        if matches!(
            rep.outcome,
            SessionOutcome::Tdr {
                wait: WaitKind::DmaCompletion,
                ..
            }
        ) {
            assert!(matches!(after.outcome, SessionOutcome::Tdr { .. }));
        }
    }
    assert!(progress > 0, "fuzz never progressed");
    assert!(hangs > 0, "fuzz never hung");
    assert!(tdrs > 0, "fuzz never TDRd");
}
