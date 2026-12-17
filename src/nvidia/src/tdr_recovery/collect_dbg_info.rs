//! Bounded `DxgkDdiCollectDbgInfo` payload and verdict (R5, spec
//! §1.5/§2.7/§6.2).
//!
//! Public contract (Microsoft Learn "DxgkDdiCollectDbgInfo"): copy up
//! to `BufferSize` bytes into `pBuffer`; documented returns are
//! `STATUS_SUCCESS`, `STATUS_NO_MEMORY`, and `STATUS_UNSUCCESSFUL`
//! (the old null-args `STATUS_INVALID_PARAMETER` is replaced by
//! `Unsuccessful`). No locks are taken in the KMD seat.

/// Fixed payload bound (`[D]` no system maximum; spec §2.7/§6.2).
pub const DBGINFO_PAYLOAD_LEN: usize = 32;
/// Existing record magic (`NVDBG101` big-endian label).
pub const DBGINFO_MAGIC: u64 = 0x4E56_4442_4731_3031;

/// Byte offsets of the 32-byte payload: magic u64, then six u32
/// fields (reason, reset count, RC triggers, node-0 completed /
/// notified / submitted fence triple).
pub const DBGINFO_OFF_MAGIC: usize = 0;
/// Offset of `reason` (`u32`).
pub const DBGINFO_OFF_REASON: usize = 8;
/// Offset of the adapter reset count (`u32`).
pub const DBGINFO_OFF_RESET_COUNT: usize = 12;
/// Offset of the RC trigger count (`u32`).
pub const DBGINFO_OFF_RC_TRIGGERS: usize = 16;
/// Offset of node-0 last-completed fence (`u32`).
pub const DBGINFO_OFF_COMPLETED: usize = 20;
/// Offset of node-0 last-notified fence (`u32`).
pub const DBGINFO_OFF_NOTIFIED: usize = 24;
/// Offset of node-0 last-submitted fence (`u32`).
pub const DBGINFO_OFF_SUBMITTED: usize = 28;

/// Lock-free mirror snapshot encoded into `CollectDbgInfo` (R5): the
/// KMD refreshes the atomics at Reset/Restart/Preempt seats and reads
/// them without taking `state_lock`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct TdrDbgInfoRecord {
    /// Last `CollectDbgInfo` reason (bugcheck-style code).
    pub reason: u32,
    /// Adapter reset sequence count.
    pub reset_count: u32,
    /// RC watchdog trigger count.
    pub rc_triggers: u32,
    /// Node-0 last-completed fence.
    pub node0_last_completed: u32,
    /// Node-0 last-notified fence.
    pub node0_last_notified: u32,
    /// Node-0 last-submitted fence.
    pub node0_last_submitted: u32,
}

impl TdrDbgInfoRecord {
    /// Zero-valued record (all mirrors unset).
    pub const fn empty() -> Self {
        Self {
            reason: 0,
            reset_count: 0,
            rc_triggers: 0,
            node0_last_completed: 0,
            node0_last_notified: 0,
            node0_last_submitted: 0,
        }
    }
}

/// `DxgkDdiCollectDbgInfo` verdict: null args return
/// `Unsuccessful` (a Learn-documented return), otherwise success with
/// the clamped byte count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollectDbgInfoVerdict {
    /// `STATUS_SUCCESS` with `written <= 32` bytes to copy.
    Success {
        /// Clamped byte count (`0..=32`).
        written: u32,
    },
    /// `STATUS_UNSUCCESSFUL` for missing argument block.
    Unsuccessful,
}

/// Pure `DxgkDdiCollectDbgInfo` clamping/status decision (R5).
pub const fn collect_dbg_info_decision(
    args_present: bool,
    buffer_present: bool,
    buffer_size: u64,
) -> CollectDbgInfoVerdict {
    if !args_present {
        return CollectDbgInfoVerdict::Unsuccessful;
    }
    let written = if buffer_present {
        if buffer_size > DBGINFO_PAYLOAD_LEN as u64 {
            DBGINFO_PAYLOAD_LEN as u32
        } else {
            buffer_size as u32
        }
    } else {
        0
    };
    CollectDbgInfoVerdict::Success { written }
}

/// Encodes the 32-byte little-endian payload into `out` (exact size;
/// no partial encoding).
pub fn encode_collect_dbg_info_payload(
    record: TdrDbgInfoRecord,
    out: &mut [u8; DBGINFO_PAYLOAD_LEN],
) {
    out[DBGINFO_OFF_MAGIC..DBGINFO_OFF_REASON].copy_from_slice(&DBGINFO_MAGIC.to_le_bytes());
    out[DBGINFO_OFF_REASON..DBGINFO_OFF_RESET_COUNT].copy_from_slice(&record.reason.to_le_bytes());
    out[DBGINFO_OFF_RESET_COUNT..DBGINFO_OFF_RC_TRIGGERS]
        .copy_from_slice(&record.reset_count.to_le_bytes());
    out[DBGINFO_OFF_RC_TRIGGERS..DBGINFO_OFF_COMPLETED]
        .copy_from_slice(&record.rc_triggers.to_le_bytes());
    out[DBGINFO_OFF_COMPLETED..DBGINFO_OFF_NOTIFIED]
        .copy_from_slice(&record.node0_last_completed.to_le_bytes());
    out[DBGINFO_OFF_NOTIFIED..DBGINFO_OFF_SUBMITTED]
        .copy_from_slice(&record.node0_last_notified.to_le_bytes());
    out[DBGINFO_OFF_SUBMITTED..DBGINFO_PAYLOAD_LEN]
        .copy_from_slice(&record.node0_last_submitted.to_le_bytes());
}

#[cfg(test)]
#[path = "collect_dbg_info/tests.rs"]
mod tests;
