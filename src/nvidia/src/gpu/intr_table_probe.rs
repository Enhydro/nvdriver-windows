//! Read-only gate-1 probe for the firmware interrupt-vector table (pure).
//!
//! Decides the outcome of one `NV2080_CTRL_CMD_INTERNAL_INTR_GET_KERNEL_TABLE
//! (0x20800a5c)` probe: the KMD sends a zeroed 2128-byte buffer
//! (`nv_win_abi::rm_intr_table::encode_probe_request`), GSP-RM fills it,
//! and this module classifies the NV_STATUS plus the decoded reply into
//! exactly one outcome. The probe is READ-ONLY (a table fetch; the audit
//! in `tools/audit_gate1_rm_controls.py` lists no mutating control here,
//! and `docs/GATE1_RM_CONTROL_AUDIT.md` records the `0x20800a5c`
//! READ-ONLY row with its open-header citation), and every non-success
//! outcome is NON-FATAL: gate 1 learns "no vector yet" and the driver
//! keeps running without display interrupts.
//!
//! Refusal semantics (open RM, `nvidia/src/kernel/rmapi/control.c`
//! `serverControl_ValidateCookie`): an `RMCTRL_FLAGS_INTERNAL (0x80)`
//! control from a non-internal caller fails with
//! `NV_ERR_NOT_SUPPORTED (0x56)`; privilege shortfalls fail with
//! `NV_ERR_INSUFFICIENT_PERMISSIONS (0x1b)`. Both are *expected*
//! answers from GSP-RM to a third-party host client — clean
//! refusals, not errors. Any other nonzero status (notably
//! `NV_ERR_INVALID_ARGUMENT`, which would indict our own request
//! encoding) is `UnexpectedStatus`: still non-fatal for the probe,
//! but logged distinctly and never retried blindly.
//!
//! On `NV_OK` the reply is scanned in place (no 2128 B decode copy on
//! the kernel stack) and the display stall vector resolves over
//! `MC_ENGINE_IDX_DISP` with `vector_to_leaf` math, so the KMD learns
//! (vector, leaf register, leaf bit) or a principled
//! `NoDisplayGrant`. The decoded-params finder
//! (`find_stall_vector_in_reply`) is kept as the differential oracle:
//! tests prove it, the byte scan, and the converted
//! `irq_demux_model::find_stall_vector` all agree.

use super::irq_demux_model::{vector_to_leaf, MC_ENGINE_IDX_DISP, NV_INTR_VECTOR_INVALID};
use nv_win_abi::le::{u16_at, u32_at};
use nv_win_abi::rm_intr_table::{KernelTableParams, ENTRY_SIZE, MAX_TABLE_ENTRIES, PARAMS_SIZE};

/// `NV_OK` (`nvstatuscodes.h:27`).
pub const NV_OK: u32 = 0x0000_0000;
/// `NV_ERR_INSUFFICIENT_PERMISSIONS` (`nvstatuscodes.h:56`): privilege
/// shortfall — a clean refusal for this probe.
pub const NV_ERR_INSUFFICIENT_PERMISSIONS: u32 = 0x0000_001B;
/// `NV_ERR_INVALID_ACCESS_TYPE` (`nvstatuscodes.h:58`).
pub const NV_ERR_INVALID_ACCESS_TYPE: u32 = 0x0000_001D;
/// `NV_ERR_INVALID_ARGUMENT` (`nvstatuscodes.h:60`): our request
/// encoding would be at fault — unexpected, investigate.
pub const NV_ERR_INVALID_ARGUMENT: u32 = 0x0000_001F;
/// `NV_ERR_INVALID_CLIENT` (`nvstatuscodes.h:64`).
pub const NV_ERR_INVALID_CLIENT: u32 = 0x0000_0023;
/// `NV_ERR_INVALID_STATE` (`nvstatuscodes.h:93`).
pub const NV_ERR_INVALID_STATE: u32 = 0x0000_0040;
/// `NV_ERR_NOT_SUPPORTED` (`nvstatuscodes.h:115`): the signature of
/// an INTERNAL control refused to a non-internal caller — the
/// expected GSP-RM answer, a clean refusal.
pub const NV_ERR_NOT_SUPPORTED: u32 = 0x0000_0056;

/// Classification of the probe's NV_STATUS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusClass {
    /// `NV_OK`: decode the reply.
    Ok,
    /// `NOT_SUPPORTED` / `INSUFFICIENT_PERMISSIONS`: GSP-RM
    /// refused the internal control. Clean, non-fatal, expected.
    KnownRefusal,
    /// Any other nonzero status: non-fatal, but unexpected —
    /// logged distinctly, never retried blindly.
    Unexpected,
}

pub const fn classify_status(status: u32) -> StatusClass {
    if status == NV_OK {
        StatusClass::Ok
    } else if status == NV_ERR_NOT_SUPPORTED || status == NV_ERR_INSUFFICIENT_PERMISSIONS {
        StatusClass::KnownRefusal
    } else {
        StatusClass::Unexpected
    }
}

/// The single decided outcome of one probe round-trip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbeOutcome {
    /// Display stall vector learned: grant vector plus its leaf
    /// register/bit for the EN_SET/pending words, and the firmware
    /// table length for the klog.
    Resolved {
        vector: u32,
        leaf_reg: u32,
        leaf_bit: u32,
        table_len: usize,
    },
    /// Reply decoded but no valid DISP stall grant (absent entry or
    /// `NV_INTR_VECTOR_INVALID`): no vector, no interrupts. Non-fatal.
    NoDisplayGrant { table_len: usize },
    /// GSP-RM refused the internal control (`NOT_SUPPORTED` or
    /// `INSUFFICIENT_PERMISSIONS`). Clean, non-fatal, expected.
    Refused { status: u32 },
    /// Any other nonzero NV_STATUS. Non-fatal, logged distinctly.
    UnexpectedStatus { status: u32 },
    /// `NV_OK` but the reply bytes do not decode (short/truncated/
    /// over-long/corrupt count). Non-fatal; the table is untrusted.
    BadReply,
}

/// Find the nth stall grant for an engine directly over a decoded reply,
/// with identical semantics to `find_stall_vector` (proven
/// equivalent by the differential test below): skip
/// `NV_INTR_VECTOR_INVALID` grants, return the nth valid one.
pub fn find_stall_vector_in_reply(
    params: &KernelTableParams,
    engine_idx: u16,
    n: usize,
) -> Option<u32> {
    let mut seen = 0usize;
    let mut i = 0usize;
    let entries = params.valid_entries();
    while i < entries.len() {
        match entries.get(i) {
            Some(entry)
                if entry.engine_idx == engine_idx
                    && entry.vector_stall != NV_INTR_VECTOR_INVALID =>
            {
                if seen == n {
                    return Some(entry.vector_stall);
                }
                seen += 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Byte-offset layout of the params reply (`rm_intr_table`): `tableLen`
/// u32@0, then 16-byte entries (`engineIdx` u16@+0, `vectorStall` u32@+8).
const TABLE_LEN_OFF: usize = 0;
const TABLE_OFF: usize = 4;
const ENTRY_VECTOR_OFF: usize = 8;

/// Scan raw reply bytes in place for the first valid DISP stall grant.
/// Returns `(table_len, first_grant)`, or `None` for any malformed
/// reply (wrong length, corrupt count, torn entry). Walking bytes —
/// not `KernelTableParams::decode` — keeps the kernel path free of a
/// 2128 B stack copy; the differential test below proves this scan
/// agrees with the decoded-params walk and with the converted
/// `find_stall_vector`.
fn scan_reply(reply: &[u8]) -> Option<(usize, Option<u32>)> {
    if reply.len() != PARAMS_SIZE {
        return None;
    }
    let table_len = u32_at(reply, TABLE_LEN_OFF)? as usize;
    if table_len > MAX_TABLE_ENTRIES {
        return None;
    }
    let mut grant = None;
    let mut i = 0usize;
    while i < table_len {
        let off = TABLE_OFF + i * ENTRY_SIZE;
        let engine_idx = u16_at(reply, off)?;
        let vector = u32_at(reply, off + ENTRY_VECTOR_OFF)?;
        if grant.is_none() && engine_idx == MC_ENGINE_IDX_DISP && vector != NV_INTR_VECTOR_INVALID {
            grant = Some(vector);
        }
        i += 1;
    }
    Some((table_len, grant))
}

/// Decide one probe round-trip: status first (never inspect the reply
/// on failure), then the in-place byte scan, then leaf math. Total
/// over all inputs; every non-`Resolved` outcome is non-fatal.
pub fn resolve_probe(status: u32, reply_bytes: &[u8]) -> ProbeOutcome {
    match classify_status(status) {
        StatusClass::KnownRefusal => return ProbeOutcome::Refused { status },
        StatusClass::Unexpected => return ProbeOutcome::UnexpectedStatus { status },
        StatusClass::Ok => {}
    }
    let (table_len, grant) = match scan_reply(reply_bytes) {
        Some(v) => v,
        None => return ProbeOutcome::BadReply,
    };
    match grant {
        Some(vector) => match vector_to_leaf(vector) {
            Some((leaf_reg, leaf_bit)) => ProbeOutcome::Resolved {
                vector,
                leaf_reg,
                leaf_bit,
                table_len,
            },
            None => ProbeOutcome::NoDisplayGrant { table_len },
        },
        None => ProbeOutcome::NoDisplayGrant { table_len },
    }
}

#[cfg(test)]
mod tests {
    use super::super::irq_demux_model::{
        find_stall_vector, IntrTableEntry, NV_INTR_VECTOR_INVALID,
    };
    use super::*;
    use nv_win_abi::rm_intr_table::{
        encode_probe_request, KernelTableEntry as AbiEntry, MAX_TABLE_ENTRIES, PARAMS_SIZE,
    };
    use nv_win_abi::Wire;

    fn reply_with(entries: &[(u16, u32)]) -> [u8; PARAMS_SIZE] {
        let mut all = [AbiEntry {
            engine_idx: 0,
            pmc_mask: 0,
            vector_stall: 0,
            vector_nonstall: 0,
        }; MAX_TABLE_ENTRIES];
        let mut i = 0;
        while i < entries.len() {
            if let (Some(&(engine, vector)), Some(dst)) = (entries.get(i), all.get_mut(i)) {
                *dst = AbiEntry {
                    engine_idx: engine,
                    pmc_mask: 0xA5A5_A5A5,
                    vector_stall: vector,
                    vector_nonstall: vector.wrapping_add(1),
                };
            }
            i += 1;
        }
        let params = KernelTableParams {
            table_len: entries.len() as u32,
            entries: all,
            subtree_masks: [0x40; 8],
            disabled_gin_message: 255,
        };
        let mut buf = encode_probe_request();
        params.encode(&mut buf).unwrap();
        buf
    }

    #[test]
    fn status_classification_table() {
        assert_eq!(classify_status(NV_OK), StatusClass::Ok);
        assert_eq!(
            classify_status(NV_ERR_NOT_SUPPORTED),
            StatusClass::KnownRefusal
        );
        assert_eq!(
            classify_status(NV_ERR_INSUFFICIENT_PERMISSIONS),
            StatusClass::KnownRefusal
        );
        for status in [
            NV_ERR_INVALID_ACCESS_TYPE,
            NV_ERR_INVALID_ARGUMENT,
            NV_ERR_INVALID_CLIENT,
            NV_ERR_INVALID_STATE,
            0x1,
            0xDEAD_BEEF,
            u32::MAX,
        ] {
            assert_eq!(classify_status(status), StatusClass::Unexpected);
        }
        assert_eq!(NV_OK, 0);
        assert_eq!(NV_ERR_NOT_SUPPORTED, 0x56);
        assert_eq!(NV_ERR_INSUFFICIENT_PERMISSIONS, 0x1B);
    }

    #[test]
    fn refusals_never_decode() {
        // Even a valid-looking reply is ignored on nonzero status.
        let good = reply_with(&[(MC_ENGINE_IDX_DISP, 193)]);
        assert_eq!(
            resolve_probe(NV_ERR_NOT_SUPPORTED, &good),
            ProbeOutcome::Refused {
                status: NV_ERR_NOT_SUPPORTED
            }
        );
        assert_eq!(
            resolve_probe(NV_ERR_INSUFFICIENT_PERMISSIONS, &good),
            ProbeOutcome::Refused {
                status: NV_ERR_INSUFFICIENT_PERMISSIONS
            }
        );
        assert_eq!(
            resolve_probe(NV_ERR_INVALID_ARGUMENT, &good),
            ProbeOutcome::UnexpectedStatus {
                status: NV_ERR_INVALID_ARGUMENT
            }
        );
        // ... and garbage bytes are equally safe on refusal paths.
        let garbage = [0xFFu8; 64];
        assert_eq!(
            resolve_probe(NV_ERR_NOT_SUPPORTED, &garbage),
            ProbeOutcome::Refused {
                status: NV_ERR_NOT_SUPPORTED
            }
        );
    }

    #[test]
    fn resolved_carries_vector_and_leaf() {
        let buf = reply_with(&[(9, 40), (MC_ENGINE_IDX_DISP, 193)]);
        assert_eq!(
            resolve_probe(NV_OK, &buf),
            ProbeOutcome::Resolved {
                vector: 193,
                leaf_reg: 6,
                leaf_bit: 1,
                table_len: 2,
            }
        );
        // Second DISP entry (low-latency inst) is NOT the primary:
        // n=0 resolves the first grant only.
        let buf2 = reply_with(&[(MC_ENGINE_IDX_DISP, 193), (MC_ENGINE_IDX_DISP, 201)]);
        assert_eq!(
            resolve_probe(NV_OK, &buf2),
            ProbeOutcome::Resolved {
                vector: 193,
                leaf_reg: 6,
                leaf_bit: 1,
                table_len: 2,
            }
        );
    }

    #[test]
    fn no_grant_and_bad_reply_are_non_fatal() {
        // No DISP entry at all.
        let buf = reply_with(&[(9, 40)]);
        assert_eq!(
            resolve_probe(NV_OK, &buf),
            ProbeOutcome::NoDisplayGrant { table_len: 1 }
        );
        // DISP present but explicitly ungranted.
        let buf = reply_with(&[(MC_ENGINE_IDX_DISP, NV_INTR_VECTOR_INVALID)]);
        assert_eq!(
            resolve_probe(NV_OK, &buf),
            ProbeOutcome::NoDisplayGrant { table_len: 1 }
        );
        // Empty table decodes fine: zeroed fill is not a grant.
        let buf = encode_probe_request();
        assert_eq!(
            resolve_probe(NV_OK, &buf),
            ProbeOutcome::NoDisplayGrant { table_len: 0 }
        );
        // Truncated / over-long / corrupt-count replies.
        assert_eq!(
            resolve_probe(NV_OK, &buf[..PARAMS_SIZE - 1]),
            ProbeOutcome::BadReply
        );
        assert_eq!(resolve_probe(NV_OK, &[]), ProbeOutcome::BadReply);
        let mut evil = buf;
        evil[0..4].copy_from_slice(&129u32.to_le_bytes());
        assert_eq!(resolve_probe(NV_OK, &evil), ProbeOutcome::BadReply);
    }

    #[test]
    fn in_place_walk_matches_converted_find_stall_vector() {
        // Differential: same predicate, no copy. Seeded LCG, no crates.
        let mut state = 0x1234_5678u64;
        let mut next_u32 = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 17) as u32
        };
        let mut round = 0;
        while round < 64 {
            let len = (next_u32() % 9) as usize;
            let mut all = [AbiEntry {
                engine_idx: 0,
                pmc_mask: 0,
                vector_stall: 0,
                vector_nonstall: 0,
            }; MAX_TABLE_ENTRIES];
            let mut converted = [IntrTableEntry::new(0, 0, 0, 0); MAX_TABLE_ENTRIES];
            let mut i = 0;
            while i < len {
                let engine = [0u16, 2, 2, 9, 181, 169, 200][(next_u32() % 7) as usize];
                let vector = match next_u32() % 4 {
                    0 => NV_INTR_VECTOR_INVALID,
                    1 => next_u32() % 512,
                    2 => next_u32(),
                    _ => 0,
                };
                let abi = AbiEntry {
                    engine_idx: engine,
                    pmc_mask: next_u32(),
                    vector_stall: vector,
                    vector_nonstall: next_u32(),
                };
                if let Some(dst) = all.get_mut(i) {
                    *dst = abi;
                }
                if let Some(dst) = converted.get_mut(i) {
                    *dst = IntrTableEntry::new(
                        abi.engine_idx,
                        abi.pmc_mask,
                        abi.vector_stall,
                        abi.vector_nonstall,
                    );
                }
                i += 1;
            }
            let params = KernelTableParams {
                table_len: len as u32,
                entries: all,
                subtree_masks: [0; 8],
                disabled_gin_message: 0,
            };
            let conv_slice = match converted.get(..len) {
                Some(s) => s,
                None => &[],
            };
            for engine in [0u16, 2, 9, 181] {
                for n in 0..4 {
                    assert_eq!(
                        find_stall_vector_in_reply(&params, engine, n),
                        find_stall_vector(conv_slice, engine, n),
                        "round={round} engine={engine} n={n}"
                    );
                }
            }
            // And the full probe agrees with the manual composition.
            let mut buf = encode_probe_request();
            params.encode(&mut buf).unwrap();
            let outcome = resolve_probe(NV_OK, &buf);
            match find_stall_vector(conv_slice, MC_ENGINE_IDX_DISP, 0) {
                Some(v) => match vector_to_leaf(v) {
                    Some((reg, bit)) => assert_eq!(
                        outcome,
                        ProbeOutcome::Resolved {
                            vector: v,
                            leaf_reg: reg,
                            leaf_bit: bit,
                            table_len: len,
                        }
                    ),
                    None => assert_eq!(outcome, ProbeOutcome::NoDisplayGrant { table_len: len }),
                },
                None => assert_eq!(outcome, ProbeOutcome::NoDisplayGrant { table_len: len }),
            }
            round += 1;
        }
    }
}
