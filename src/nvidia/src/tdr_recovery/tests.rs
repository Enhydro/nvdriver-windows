//! Sibling tests for the shared `tdr_recovery` root types.

use super::*;

#[test]
fn tdr_reset_record_fields_are_reason_retired_seq_watchdog() {
    let r = TdrResetRecord {
        collect_reason: 0x117,
        flip_retired: 3,
        reset_seq: 2,
        watchdog_count_before: 1,
    };
    assert_eq!(r.fields(), (0x117, 3, 2, 1));
}
