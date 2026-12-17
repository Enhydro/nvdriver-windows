//! Sibling tests for the `CollectDbgInfo` pure payload and clamp.

use super::*;

#[test]
fn collect_dbg_info_payload_exact_layout() {
    assert_eq!(DBGINFO_PAYLOAD_LEN, 32);
    let rec = TdrDbgInfoRecord {
        reason: 0x0000_0117,
        reset_count: 0x0102_0304,
        rc_triggers: 0x0506_0708,
        node0_last_completed: 0x1112_1314,
        node0_last_notified: 0x2122_2324,
        node0_last_submitted: 0x3132_3334,
    };
    let mut out = [0u8; DBGINFO_PAYLOAD_LEN];
    encode_collect_dbg_info_payload(rec, &mut out);
    // NVDBG101 magic, little-endian in memory.
    assert_eq!(
        &out[0..8],
        &[0x31, 0x30, 0x31, 0x47, 0x42, 0x44, 0x56, 0x4E]
    );
    assert_eq!(&out[8..12], &0x0000_0117u32.to_le_bytes());
    assert_eq!(&out[12..16], &0x0102_0304u32.to_le_bytes());
    assert_eq!(&out[16..20], &0x0506_0708u32.to_le_bytes());
    assert_eq!(&out[20..24], &0x1112_1314u32.to_le_bytes());
    assert_eq!(&out[24..28], &0x2122_2324u32.to_le_bytes());
    assert_eq!(&out[28..32], &0x3132_3334u32.to_le_bytes());

    let mut empty = [0xffu8; DBGINFO_PAYLOAD_LEN];
    encode_collect_dbg_info_payload(TdrDbgInfoRecord::empty(), &mut empty);
    assert_eq!(&empty[0..8], &DBGINFO_MAGIC.to_le_bytes());
    assert!(empty[8..].iter().all(|b| *b == 0));
}

#[test]
fn collect_dbg_info_decision_clamps_and_null_args_unsuccessful() {
    assert_eq!(
        collect_dbg_info_decision(false, true, 32),
        CollectDbgInfoVerdict::Unsuccessful
    );
    assert_eq!(
        collect_dbg_info_decision(false, false, 0),
        CollectDbgInfoVerdict::Unsuccessful
    );
    for buffer_present in [false, true] {
        for size in [0u64, 1, 7, 8, 15, 16, 31, 32, 33, 64, u64::MAX] {
            let d = collect_dbg_info_decision(true, buffer_present, size);
            let written = match d {
                CollectDbgInfoVerdict::Success { written } => written,
                CollectDbgInfoVerdict::Unsuccessful => panic!("args present"),
            };
            if !buffer_present {
                assert_eq!(written, 0);
            } else {
                let want = size.min(DBGINFO_PAYLOAD_LEN as u64) as u32;
                assert_eq!(written, want, "size={size}");
                assert!(written <= DBGINFO_PAYLOAD_LEN as u32);
                assert!(u64::from(written) <= size);
            }
        }
    }
}
