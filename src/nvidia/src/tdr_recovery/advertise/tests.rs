//! Sibling tests for the fail-closed per-engine TDR advertise gate.

use super::*;

#[test]
fn per_engine_tdr_advertise_is_fail_closed() {
    assert_eq!(
        per_engine_tdr_advertise_verdict(PerEngineTdrAdvertisePrereqs::OPEN),
        PerEngineTdrAdvertiseVerdict::DenyFailClosed
    );
    for mask in 0u32..64 {
        let p = PerEngineTdrAdvertisePrereqs {
            caps_offset_confirmed: mask & 1 != 0,
            vm_call_pattern_confirmed: mask & 2 != 0,
            query_status_r3_landed: mask & 4 != 0,
            reset_engine_r4_landed: mask & 8 != 0,
            qdeg_dependencies_audited: mask & 16 != 0,
            node_count_reconciled: mask & 32 != 0,
        };
        let want = if mask == 63 {
            PerEngineTdrAdvertiseVerdict::Allow
        } else {
            PerEngineTdrAdvertiseVerdict::DenyFailClosed
        };
        assert_eq!(per_engine_tdr_advertise_verdict(p), want, "mask={mask}");
    }
}
