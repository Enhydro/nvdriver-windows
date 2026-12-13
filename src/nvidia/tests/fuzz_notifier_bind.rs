//! Seeded fuzz/differential suite for `notifier_bind_model` (`[V]`
//! offline only, no VM/HW): random stage/publish/withdraw/release/
//! tick streams assert the binder invariants after every operation
//! and replay byte-identically per seed.
//!
//! Invariants carried over from the unit pins (I1-I5 in the module
//! doc): a VA is sampler-visible only when bound; a published VA is
//! never unmapped; withdraw clears readiness in one step; the tick
//! sampler reads only the published VA and only for the real CRTC
//! IRQ source; chain/readiness epochs agree whenever bound.

use nv_win_core::gpu::display::evo_notifier::NotifierClass;
use nv_win_core::gpu::display::notifier_bind_model::{
    NotifierBinder, RecordMapper, RecordReader, TickSource,
};
use nv_win_core::gpu::display::proof_readiness::{ClearReason, ProofReadiness};
use nv_win_core::gpu::display::vblank_notify_model::VblankNotifyChain;
use std::cell::Cell;

const PA_A: u64 = 0x0000_0002_0000_1000;
const PA_B: u64 = 0x0000_0002_0000_2000;
const FINISHED: [u32; 4] = [0x8000_0005, 0, 9, 2];
const NOT_BEGUN: [u32; 4] = [0, 0, 1, 0];
const GARBAGE: [u32; 4] = [0xFFFF_FFFF, 0xDEAD_BEEF, 0, 0];

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

#[derive(Default)]
struct FakeMapper {
    maps: usize,
    unmaps: usize,
    unmapped: Vec<usize>,
    fail_next: bool,
}

impl RecordMapper for FakeMapper {
    fn map_record(&mut self, record_pa: u64) -> Option<usize> {
        self.maps += 1;
        if record_pa == 0 || !record_pa.is_multiple_of(16) {
            return None;
        }
        if core::mem::take(&mut self.fail_next) {
            return None;
        }
        Some(0x7000_0000 + self.maps * 0x1000)
    }

    fn unmap_record(&mut self, va: usize) {
        self.unmaps += 1;
        self.unmapped.push(va);
    }
}

struct FakeReader {
    words: Cell<[u32; 4]>,
    reads: Cell<usize>,
    last_va: Cell<usize>,
}

impl RecordReader for FakeReader {
    fn read_record(&self, va: usize) -> [u32; 4] {
        self.reads.set(self.reads.get() + 1);
        self.last_va.set(va);
        self.words.get()
    }
}

fn run_seed(seed: u64, ops: usize) -> Vec<String> {
    let mut rng = Lcg(seed | 1);
    let mut b = NotifierBinder::new();
    let mut c = VblankNotifyChain::new(0x100, 2200, 1125, 1080);
    let mut r = ProofReadiness::new();
    let mut m = FakeMapper::default();
    let reader = FakeReader {
        words: Cell::new(FINISHED),
        reads: Cell::new(0),
        last_va: Cell::new(0),
    };
    let mut log: Vec<String> = Vec::new();

    for _ in 0..ops {
        let reads_before = reader.reads.get();
        let published_before = b.published_va();
        match rng.below(10) {
            0..=1 => {
                let pa = match rng.below(5) {
                    0 => 0,
                    1 => PA_A + 8,
                    2 => PA_B,
                    _ => PA_A,
                };
                if rng.below(6) == 0 {
                    m.fail_next = true;
                }
                let res = b.stage(pa, &mut m);
                log.push(format!("stage pa={pa:#x} -> {res:?}"));
            }
            2..=3 => {
                let res = b.publish(&mut c, &mut r);
                log.push(format!("publish -> {res:?}"));
            }
            4 => {
                let reason = match rng.below(4) {
                    0 => ClearReason::Unbind,
                    1 => ClearReason::Stop,
                    2 => ClearReason::TdrReset,
                    _ => ClearReason::Restart,
                };
                b.withdraw(&mut c, &mut r, reason);
                log.push(format!("withdraw {reason:?}"));
            }
            5 => {
                let res = b.release_pending(&mut m);
                log.push(format!("release -> {res:?}"));
            }
            6..=8 => {
                let source = match rng.below(4) {
                    0 => TickSource::SyntheticTimer,
                    1 => TickSource::DisplayOnlyTimer,
                    _ => TickSource::CrtcVsyncIrq,
                };
                let words = match rng.below(4) {
                    0 => NOT_BEGUN,
                    1 => GARBAGE,
                    _ => FINISHED,
                };
                reader.words.set(words);
                let valid_before = r.notifier_valid();
                let words_before = r.notifier_words();
                match b.refresh_on_tick(source, &reader, &c, &mut r) {
                    Err(e) => {
                        assert_eq!(
                            reader.reads.get(),
                            reads_before,
                            "a refused source never touches the record"
                        );
                        assert_eq!(r.notifier_valid(), valid_before);
                        assert_eq!(r.notifier_words(), words_before);
                        log.push(format!("tick {source:?} err {e:?}"));
                    }
                    Ok(s) => {
                        log.push(format!(
                            "tick {source:?} valid={} reads={}",
                            s.valid,
                            reader.reads.get()
                        ));
                        if let Some(pv) = published_before {
                            assert_eq!(reader.reads.get(), reads_before + 1);
                            assert_eq!(reader.last_va.get(), pv);
                        } else {
                            assert_eq!(
                                reader.reads.get(),
                                reads_before,
                                "unbound/staged tick never reads"
                            );
                            assert!(!s.valid);
                        }
                    }
                }
            }
            _ => {
                // Program-ready probe: must agree with bound+epoch state.
                let gate = b.may_set_program_ready(&c, &r);
                let expect = b.published_va().is_some()
                    && c.notifier_binding_epoch() != 0
                    && r.binding_epoch() == c.notifier_binding_epoch();
                assert_eq!(gate, expect);
                log.push(format!("gate={gate}"));
            }
        }

        // Invariants after every operation.
        let published = b.published_va();
        if let Some(va) = published {
            assert!(b.published_pa().is_some());
            assert!(c.notifier_binding_epoch() != 0);
            assert_eq!(
                r.binding_epoch(),
                c.notifier_binding_epoch(),
                "I5: epochs agree whenever bound"
            );
            assert!(
                !m.unmapped.contains(&va),
                "I2: a published VA is never unmapped"
            );
            assert_eq!(b.staged_va(), None);
            assert_eq!(b.pending_unmap(), None);
        } else {
            assert_eq!(b.published_pa(), None);
        }
        if b.staged_va().is_some() {
            assert_eq!(published, None, "I1: staged VA is not sampler-visible");
        }
        if let Some(pending) = b.pending_unmap() {
            assert_eq!(published, None, "I2: pending VA is not published");
            assert_eq!(b.staged_va(), None);
            assert!(
                !m.unmapped.contains(&pending),
                "pending VA unmapped at most once, only via release"
            );
        }
        assert!(m.unmaps <= m.maps, "unmaps never exceed maps");
        for va in &m.unmapped {
            assert!(
                *va != 0x7000_0000,
                "mapper produced a real VA for every unmap"
            );
        }
        if published.is_none() {
            assert!(
                !r.notifier_valid() || b.staged_va().is_some() || b.pending_unmap().is_some(),
                "valid snapshot only survives while staged/pending transitions run"
            );
        }
        let _ = NotifierClass::C67dCore;
    }
    log
}

#[test]
fn seeded_streams_preserve_binder_invariants_and_replay() {
    for seed in [1u64, 7, 42, 1337, 0xB1D2_0001, 0xDEAD_BEEF] {
        let a = run_seed(seed, 600);
        let b = run_seed(seed, 600);
        assert_eq!(a, b, "seed {seed} must replay deterministically");
        assert!(!a.is_empty());
    }
}
