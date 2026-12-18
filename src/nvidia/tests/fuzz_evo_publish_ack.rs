//! Seeded robustness fuzz for the publisher ack sequencer: random op
//! streams exercise exactly-once ack semantics, sequencer<->chain
//! state agreement, and no-panic/no-stuck invariants. Ack LEGALITY
//! (phase ordering) is pinned by gate5_publish_ack_contract, NOT by
//! this fuzz — its oracle mirrors sequencer outcomes by design.
//! Fixed-seed xorshift, no external crates.

use nv_win_core::gpu::display::evo_notifier::NOTIFIER_DWORDS;
use nv_win_core::gpu::display::evo_publish_ack::{
    EvoPublishAck, PublishAckError, PublishOutcome, DEFAULT_GET_READ_CEILING_PER_CHANNEL,
};
use nv_win_core::gpu::display::flip_chain_model::{
    FlipChain, FlipSubmit, FlipTiming, ProgramState, SyncMode,
};
use nv_win_core::gpu::display::present_model::PresentFormat;
use nv_win_core::gpu::display::scanout_backing::ScanoutBacking;
use nv_win_core::gpu::display::vblank_notify_model::PresentCountEpoch;

const ADDRESS: u64 = 0x1_0000_0000;
const PITCH: u32 = 7680;
const FINISHED: [u32; NOTIFIER_DWORDS] = [0x8000_0001, 0, 1, 1];
const GARBAGE: [u32; NOTIFIER_DWORDS] = [0xFFFF_FFFF, 0xFFFF_FFFF, 0xFFFF_FFFF, 0xFFFF_FFFF];

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6D_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn staged_chain() -> (FlipChain, u64) {
    let timing = FlipTiming {
        active_width: 1920,
        active_height: 1080,
        htotal: 2200,
        vtotal: 1125,
        vactive: 1080,
        pixel_clock_khz: 148_500,
    };
    let mut chain = FlipChain::new(0, 2, timing).unwrap();
    chain
        .register_buffer(
            0,
            ScanoutBacking {
                alloc_id: 1,
                gpu_va: ADDRESS,
                pa: 0x20_0000,
                size_bytes: 8_294_400,
                pitch_bytes: PITCH,
                format: PresentFormat::B8G8R8A8,
            },
        )
        .unwrap();
    chain.note_buffer_resident(0, true).unwrap();
    let staged = chain
        .submit_with_head(FlipSubmit {
            buffer: 0,
            address: ADDRESS,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::B8G8R8A8,
            sync: SyncMode::VsyncLocked,
        })
        .unwrap();
    (chain, staged.token)
}

#[test]
fn ack_robustness_exactly_once_under_random_ops() {
    for seed in [1u64, 7, 0x5eed, 0xabcd_1234, 99_991] {
        let mut rng = Lcg(seed ^ 0x9E37_79B9_7F4A_7C15);
        let (mut chain, token) = staged_chain();
        let mut seq = EvoPublishAck::new(DEFAULT_GET_READ_CEILING_PER_CHANNEL).unwrap();
        let mut epoch = PresentCountEpoch::new();
        // Mirror of the sequencer phase, advanced only on Ok outcomes.
        let mut acked = false;
        for _step in 0..48 {
            match rng.below(5) {
                0 => {
                    let _ = seq.note_rearmed();
                }
                1 => {
                    let _ = seq.publish_pair(&[1, 2], &[3, 4]);
                }
                2 => {
                    let _ = seq.sample_gets(
                        rng.below(11) as u16,
                        rng.below(11) as u16,
                        rng.below(2) == 1,
                        rng.below(2) == 1,
                    );
                }
                3 => {
                    let words = if rng.below(2) == 1 { FINISHED } else { GARBAGE };
                    let _ = seq.observe_finished_records(&words, &words, &mut epoch);
                }
                _ => {
                    let res = seq.note_program_accepted(&mut chain, token);
                    if acked {
                        assert_eq!(
                            res,
                            Err(PublishAckError::WrongPhase),
                            "second ack must stay WrongPhase (seed {seed})"
                        );
                    } else if res == Ok(PublishOutcome::Accepted) {
                        acked = true;
                    }
                }
            }
            // Robustness/agreement only (legality is pinned by
            // gate5_publish_ack_contract): an Ok ack may happen at
            // most once and must leave the token Accepted.
            if acked {
                assert_eq!(
                    chain.program_state(token),
                    Some(ProgramState::Accepted),
                    "seed {seed}: acked token must be Accepted"
                );
            } else {
                assert_ne!(
                    chain.program_state(token),
                    Some(ProgramState::Accepted),
                    "seed {seed}: token accepted before sequencer ack"
                );
            }
        }
    }
}

#[test]
fn happy_path_still_acks() {
    let (mut chain, token) = staged_chain();
    let mut seq = EvoPublishAck::new(DEFAULT_GET_READ_CEILING_PER_CHANNEL).unwrap();
    let mut epoch = PresentCountEpoch::new();
    seq.note_rearmed().unwrap();
    assert_eq!(
        seq.publish_pair(&[1, 2], &[3, 4]),
        Ok(PublishOutcome::InProgress)
    );
    assert_eq!(
        seq.sample_gets(1, 1, true, true),
        Ok(PublishOutcome::InProgress)
    );
    assert_eq!(
        seq.observe_finished_records(&FINISHED, &FINISHED, &mut epoch),
        Ok(PublishOutcome::InProgress)
    );
    assert_eq!(
        seq.note_program_accepted(&mut chain, token),
        Ok(PublishOutcome::Accepted)
    );
    assert_eq!(chain.program_state(token), Some(ProgramState::Accepted));
}

#[test]
fn epoch_replay_never_acks_twice() {
    for seed in [1u64, 7, 0x5eed, 0xabcd_1234, 99_991] {
        let mut rng = Lcg(seed ^ 0x9E37_79B9_7F4A_7C15);
        let mut epoch = PresentCountEpoch::new();
        let mut count = rng.below(256) as u8;
        for _ in 0..64 {
            let mut words = FINISHED;
            words[0] = 0x8000_0000 | u32::from(count);
            let (mut chain, token) = staged_chain();
            let mut seq = EvoPublishAck::new(DEFAULT_GET_READ_CEILING_PER_CHANNEL).unwrap();
            seq.note_rearmed().unwrap();
            seq.publish_pair(&[1, 2], &[3, 4]).unwrap();
            seq.sample_gets(1, 1, true, true).unwrap();
            assert_eq!(
                seq.observe_finished_records(&words, &words, &mut epoch),
                Ok(PublishOutcome::InProgress),
                "seed {seed}: fresh count {count}"
            );
            assert_eq!(
                seq.note_program_accepted(&mut chain, token),
                Ok(PublishOutcome::Accepted)
            );

            let (mut replay_chain, replay_token) = staged_chain();
            let mut replay = EvoPublishAck::new(DEFAULT_GET_READ_CEILING_PER_CHANNEL).unwrap();
            replay.note_rearmed().unwrap();
            replay.publish_pair(&[1, 2], &[3, 4]).unwrap();
            replay.sample_gets(1, 1, true, true).unwrap();
            assert_eq!(
                replay.observe_finished_records(&words, &words, &mut epoch),
                Ok(PublishOutcome::HoldForQuiescence),
                "seed {seed}: replay of count {count} must hold"
            );
            assert_eq!(
                replay.note_program_accepted(&mut replay_chain, replay_token),
                Err(PublishAckError::WrongPhase)
            );
            // Stay well inside the 128-count forward window while varying
            // the seed's admitted sequence, so no earlier count re-admits.
            count = count.wrapping_add(1 + rng.below(2) as u8);
        }
    }
}
