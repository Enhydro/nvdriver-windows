//! Deterministic seeded robustness sweep for `gate5_journal`
//! (evidence `[V]`): random bytes must decode without panic, and
//! encode->decode round-trips preserve entries, seal, and the
//! write-ahead hang bisect. Public API only, no external crates.

use nv_win_core::gpu::display::gate5_journal::{
    decode_journal, encode_journal, Gate5Journal, JournalEntry, JournalStatus, JOURNAL_BYTES,
    JOURNAL_CAP, JOURNAL_ENTRY_BYTES,
};

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(0x5851_f42d_4c95_7f2d)
            .wrapping_add(0x1405_7b7e_296d_2053);
        self.0 >> 11
    }
    fn pick(&mut self, n: u64) -> usize {
        (self.next() % n.max(1)) as usize
    }
}

const STATUSES: [JournalStatus; 9] = [
    JournalStatus::Intent,
    JournalStatus::Ok,
    JournalStatus::Failed,
    JournalStatus::SkippedBudget,
    JournalStatus::SkippedDependency,
    JournalStatus::Held,
    JournalStatus::SealedClean,
    JournalStatus::SealedLeaked,
    JournalStatus::SealedHeld,
];

#[test]
fn random_bytes_never_panic_and_counts_are_bounded() {
    let mut rng = Lcg(0x51ab_3c9d_77e0_1234);
    let mut case = 0;
    while case < 2000 {
        let len = rng.pick(2 * JOURNAL_BYTES as u64 + 17);
        let mut buf = vec![0u8; len];
        for b in buf.iter_mut() {
            *b = (rng.next() & 0xff) as u8;
        }
        let d = decode_journal(&buf);
        // Every complete 16-byte chunk is either valid or malformed.
        let chunks = (len / JOURNAL_ENTRY_BYTES) as u32;
        assert!(
            d.valid_entries + d.malformed_entries <= chunks,
            "case {case}"
        );
        assert_eq!(
            d.truncated_bytes,
            (len % JOURNAL_ENTRY_BYTES) as u32,
            "case {case}"
        );
        assert!(d.entries_len <= JOURNAL_CAP, "case {case}");
        case += 1;
    }
}

#[test]
fn round_trip_preserves_entries_seal_and_hang() {
    let mut rng = Lcg(0xdead_beef_1357_2468);
    let mut case = 0;
    while case < 500 {
        let mut j = Gate5Journal::new();
        let sealed_at = rng.pick(40);
        let mut written = 0usize;
        let mut expected_sealed = None;
        while written < 45 {
            let step = match rng.pick(3) {
                0 => rng.pick(13) as u16,
                _ => (16 + rng.pick(15)) as u16,
            };
            let status = if written == sealed_at && sealed_at > 0 {
                STATUSES[6 + rng.pick(3)]
            } else {
                STATUSES[rng.pick(6)]
            };
            if j.record(step, status, written as u32, (case as u32) << 3)
                .is_none()
            {
                break;
            }
            if status.is_sealed() {
                expected_sealed = Some(status);
                break;
            }
            written += 1;
        }
        // End some attempts unclosed by appending a bare intent.
        let hang = expected_sealed.is_none() && rng.pick(2) == 0;
        if hang {
            let step = (16 + rng.pick(15)) as u16;
            let _ = j.record(step, JournalStatus::Intent, 999, 0);
        }
        let mut buf = [0u8; JOURNAL_BYTES];
        let n = encode_journal(&j, &mut buf);
        let d = decode_journal(&buf[..n]);
        assert_eq!(d.malformed_entries, 0, "case {case}");
        assert_eq!(d.seq_gaps, 0, "case {case}");
        assert_eq!(d.sealed, expected_sealed, "case {case}");
        assert_eq!(d.entries_len, j.len(), "case {case}");
        assert_eq!(j.last_unclosed(), d.last_unclosed(), "case {case}");
        let mut i = 0;
        while i < j.len() {
            assert_eq!(
                d.entries[i],
                Some(j.get(i).expect("entry")),
                "case {case} i={i}"
            );
            i += 1;
        }
        let _: &JournalEntry = &JournalEntry::new(0, 0, JournalStatus::Intent, 0, 0);
        case += 1;
    }
}
