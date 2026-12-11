//! Offline unit tests for `gate5_journal` (evidence `[V]`):
//! golden byte layout, encoder/decoder round-trip, malformed-entry
//! rejection, truncated-tail handling, seq-gap accounting, and
//! write-ahead hang bisection.
use super::*;

#[test]
fn golden_entry_bytes() {
    let e = JournalEntry::new(0x0102_0304, 20, JournalStatus::Ok, 1250, 0x1fff);
    let mut buf = [0u8; 16];
    assert_eq!(encode_entry(&e, &mut buf), 16);
    assert_eq!(
        buf,
        [
            0x04, 0x03, 0x02, 0x01, // seq LE
            20, 0x00, // step_id LE
            0x01, 0x00, // status Ok, reserved
            0xe2, 0x04, 0x00, 0x00, // 1250 LE
            0xff, 0x1f, 0x00, 0x00, // detail LE
        ]
    );
    assert_eq!(decode_entry(&buf), Some(e));
    // Short output writes nothing.
    let mut tiny = [0xffu8; 15];
    assert_eq!(encode_entry(&e, &mut tiny), 0);
    assert!(tiny.iter().all(|b| *b == 0xff));
}

#[test]
fn status_codes_round_trip_and_unknown_rejected() {
    for (code, st) in [
        (0, JournalStatus::Intent),
        (1, JournalStatus::Ok),
        (2, JournalStatus::Failed),
        (3, JournalStatus::SkippedBudget),
        (4, JournalStatus::SkippedDependency),
        (5, JournalStatus::Held),
        (6, JournalStatus::SealedClean),
        (7, JournalStatus::SealedLeaked),
        (8, JournalStatus::SealedHeld),
    ] {
        assert_eq!(JournalStatus::from_code(code), Some(st));
        assert_eq!(st.code(), code);
    }
    assert_eq!(JournalStatus::from_code(9), None);
    assert_eq!(JournalStatus::from_code(u32::MAX), None);
    assert!(JournalStatus::SealedHeld.is_sealed());
    assert!(!JournalStatus::Held.is_sealed());
}

#[test]
fn malformed_entries_rejected() {
    let good = JournalEntry::new(7, 9, JournalStatus::Intent, 42, 0x800);
    let mut buf = [0u8; 16];
    let _ = encode_entry(&good, &mut buf);
    let mut bad = buf;
    bad[OFF_RESERVED] = 1;
    assert_eq!(decode_entry(&bad), None);
    let mut bad = buf;
    bad[OFF_STATUS] = 9;
    assert_eq!(decode_entry(&bad), None);
    let mut bad = buf;
    bad[OFF_STEP_ID] = 14; // gap band 14..15 invalid
    assert_eq!(decode_entry(&bad), None);
    let mut bad = buf;
    bad[OFF_STEP_ID] = 32; // above undo id 31
    assert_eq!(decode_entry(&bad), None);
    assert_eq!(decode_entry(&buf[..15]), None);
    assert!(step_id_valid(0) && step_id_valid(13) && step_id_valid(16) && step_id_valid(31));
    assert!(!step_id_valid(14) && !step_id_valid(15) && !step_id_valid(32));
}

#[test]
fn round_trip_hung_step_bisected() {
    let mut j = Gate5Journal::new();
    let _ = j.record(8, JournalStatus::Intent, 0, 0);
    let _ = j.record(8, JournalStatus::Ok, 1, 0);
    let _ = j.record(20, JournalStatus::Intent, 2, 0x1fff); // teardown intent
    let mut buf = [0u8; JOURNAL_BYTES];
    let n = encode_journal(&j, &mut buf);
    assert_eq!(n, 3 * JOURNAL_ENTRY_BYTES);
    let d = decode_journal(&buf[..n]);
    assert_eq!(d.valid_entries, 3);
    assert_eq!(d.malformed_entries, 0);
    assert_eq!(d.seq_gaps, 0);
    assert_eq!(d.truncated_bytes, 0);
    assert_eq!(d.sealed, None);
    assert_eq!(d.hung_step_id(), Some(20));
    assert_eq!(d.last_unclosed().map(|e| e.seq), Some(2));
    assert_eq!(d.last_entry().map(|e| e.step_id), Some(20));
    // Closing outcome clears the hang.
    let mut j2 = j;
    let _ = j2.record(20, JournalStatus::Ok, 900, 0x1fff);
    let _ = j2.record(30, JournalStatus::SealedClean, 901, 0x1fff);
    let n2 = encode_journal(&j2, &mut buf);
    let d2 = decode_journal(&buf[..n2]);
    assert_eq!(d2.sealed, Some(JournalStatus::SealedClean));
    assert_eq!(d2.hung_step_id(), None);
}

#[test]
fn decode_counts_gaps_malformed_truncation_and_post_seal() {
    let mut buf = [0u8; 16 * 6 + 5];
    let mut pos = 0usize;
    for (seq, step, st) in [
        (10u32, 0u16, JournalStatus::Intent),
        (12, 0, JournalStatus::Ok), // gap: 11 missing
        (13, 30, JournalStatus::SealedClean),
        (14, 20, JournalStatus::Ok), // post-seal -> malformed
    ] {
        let e = JournalEntry::new(seq, step, st, 0, 0);
        pos += encode_entry(&e, &mut buf[pos..]);
    }
    // One reserved-corrupt entry and one unknown-status entry.
    let e = JournalEntry::new(15, 20, JournalStatus::Ok, 0, 0);
    let mut chunk = [0u8; 16];
    let _ = encode_entry(&e, &mut chunk);
    chunk[OFF_RESERVED] = 7;
    buf[pos..pos + 16].copy_from_slice(&chunk);
    pos += 16;
    let mut chunk = [0u8; 16];
    let _ = encode_entry(&e, &mut chunk);
    chunk[OFF_STATUS] = 200;
    buf[pos..pos + 16].copy_from_slice(&chunk);
    let d = decode_journal(&buf);
    assert_eq!(d.valid_entries, 3);
    assert_eq!(d.malformed_entries, 3); // post-seal + 2 corrupt
    assert_eq!(d.seq_gaps, 1);
    assert_eq!(d.truncated_bytes, 5);
    assert_eq!(d.sealed, Some(JournalStatus::SealedClean));
    assert_eq!(decode_journal(&[]).valid_entries, 0);
    assert_eq!(decode_journal(&[1, 2, 3]).truncated_bytes, 3);
}

#[test]
fn wrap_round_trip_retains_newest_and_bisects() {
    let mut j = Gate5Journal::new();
    let mut s = 0u32;
    while s < 70 {
        let _ = j.record(16, JournalStatus::Ok, s, 0);
        s += 1;
    }
    let _ = j.record(26, JournalStatus::Intent, 70, 0);
    let mut buf = [0u8; JOURNAL_BYTES];
    let n = encode_journal(&j, &mut buf);
    assert_eq!(n, JOURNAL_BYTES);
    let d = decode_journal(&buf[..n]);
    // Retained window starts at seq 7 (71 written, 64 kept).
    assert_eq!(d.entries_len, JOURNAL_CAP);
    assert_eq!(d.entries[0].map(|e| e.seq), Some(7));
    assert_eq!(d.seq_gaps, 0);
    assert_eq!(d.hung_step_id(), Some(26));
}
