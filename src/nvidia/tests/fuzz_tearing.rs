//! Deterministic seeded fuzz for the P4 tearing + CTA-VRR extractions
//! (spec §6.4). Evidence `[V]` offline only: fixed seeds, public API,
//! no hardware, no external crates.
//!
//! Asserts:
//! - random EDID/CTA bytes through `parse_cta_block` never panic and
//!   a `Some` `vrr_range` always passes `VrrRange::validate()`;
//! - random `TearingInputs` always yield `Allowed` or a named reject
//!   (`tearing_eligibility` is total);
//! - `dp_adaptive_sync_range` stays the fail-closed `None` skeleton;
//! - seeded replay is deterministic.

use nv_win_core::gpu::display::dp_link_model::dp_adaptive_sync_range;
use nv_win_core::gpu::display::edid::{cta_vrr_range, parse_cta_block};
use nv_win_core::gpu::display::tearing_model::{
    tearing_eligibility, TearingInputs, TearingReject, TearingVerdict, DXGI_PRESENT_ALLOW_TEARING,
    DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING,
};

struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, bound: u64) -> u64 {
        if bound == 0 {
            0
        } else {
            self.next() % bound
        }
    }
}

fn fix_checksum(block: &mut [u8; 128]) {
    let sum: u8 = block[..127].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    block[127] = 0u8.wrapping_sub(sum);
}

fn verdict_code(v: TearingVerdict) -> u8 {
    match v {
        TearingVerdict::Allowed => 0,
        TearingVerdict::InvalidCall(TearingReject::NotFlipEffect) => 1,
        TearingVerdict::InvalidCall(TearingReject::SyncIntervalNotZero) => 2,
        TearingVerdict::InvalidCall(TearingReject::TearingFlagNotSetOnSwapchain) => 3,
        TearingVerdict::InvalidCall(TearingReject::ExclusiveFullscreen) => 4,
        TearingVerdict::InvalidCall(TearingReject::CapsDoNotAllowTearing) => 5,
    }
}

fn run_once(seed: u64) -> Vec<u8> {
    let mut rng = XorShift::new(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15).wrapping_add(1));
    let mut log = Vec::new();

    // Random raw bytes (mostly Err) and valid-checksum CTA blocks (Ok paths).
    for i in 0..240 {
        let mut block = [0u8; 128];
        for b in block.iter_mut() {
            *b = rng.next() as u8;
        }
        if i % 2 == 0 {
            block[0] = 0x02;
            block[1] = 3;
            block[2] = (4 + rng.below(100)) as u8;
            fix_checksum(&mut block);
        }
        if let Ok(cta) = parse_cta_block(&block) {
            if let Some(range) = cta.vrr_range {
                assert!(
                    range.validate().is_ok(),
                    "Some(vrr_range) must validate: {range:?}"
                );
            }
            assert_eq!(cta_vrr_range(&cta), cta.vrr_range);
        }
    }

    // Random TearingInputs: verdict must be total.
    for _ in 0..500 {
        let present_flags = if rng.below(2) == 0 {
            DXGI_PRESENT_ALLOW_TEARING
        } else {
            rng.next() as u32
        };
        let swapchain_flags = if rng.below(2) == 0 {
            DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING
        } else {
            rng.next() as u32
        };
        let inputs = TearingInputs {
            swap_effect_is_flip: rng.below(2) == 0,
            sync_interval: rng.below(6) as u32,
            present_flags,
            swapchain_flags,
            windowed_not_exclusive: rng.below(2) == 0,
            caps_allow_tearing: rng.below(2) == 0,
        };
        let verdict = tearing_eligibility(&inputs);
        match verdict {
            TearingVerdict::Allowed | TearingVerdict::InvalidCall(_) => {}
        }
        log.push(verdict_code(verdict));
    }

    // DPCD skeleton stays fail-closed None on arbitrary bytes.
    let len = rng.below(64) as usize;
    let bytes: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
    assert_eq!(dp_adaptive_sync_range(&bytes), None);
    log.push(u8::from(dp_adaptive_sync_range(&bytes).is_none()));
    log
}

#[test]
fn fuzz_tearing_and_cta_vrr_sequences() {
    for seed in [1u64, 0x7EA2_0002, 0xF00D_BEEF, 0x1234_5678_9ABC_DEF0] {
        let a = run_once(seed);
        let b = run_once(seed);
        assert_eq!(a, b, "tearing replay must be deterministic");
        assert!(!a.is_empty());
    }
}
