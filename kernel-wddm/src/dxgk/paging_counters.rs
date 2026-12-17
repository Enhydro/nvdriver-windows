//! Per-operation `DxgkDdiBuildPagingBuffer` call counters (bring-up trace).
//!
//! R2a (`docs/DX12_WDDM2_KERNEL_CONTRACT_SPEC.md` §7-R2): one
//! saturating slot per documented `DXGK_BUILDPAGINGBUFFER_OPERATION`
//! value 0..=25 (through `nv_win_core::gpu::vidmm_model`), so operations
//! never alias through `& 15`. The counters are relaxed atomics and are
//! safe under the handler's PASSIVE_LEVEL contract.

use core::sync::atomic::{AtomicU32, Ordering};
use nv_win_core::gpu::vidmm_model::{
    paging_op_counter_slot, saturating_op_count_inc, PAGING_OP_COUNTER_SLOTS,
};

/// One counter per documented `DXGK_BUILDPAGINGBUFFER_OPERATION`.
static PAGING_OPS: [AtomicU32; PAGING_OP_COUNTER_SLOTS] =
    [const { AtomicU32::new(0) }; PAGING_OP_COUNTER_SLOTS];

/// Counts one `DxgkDdiBuildPagingBuffer` operation by its full documented
/// operation index. Out-of-range values are ignored (never aliased) and
/// each counter saturates at `u32::MAX` rather than wrapping.
pub(super) fn count_operation(operation: u32) {
    if let Some(slot) = paging_op_counter_slot(operation) {
        if let Some(counter) = PAGING_OPS.get(slot) {
            let _ = counter.try_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                Some(saturating_op_count_inc(value))
            });
        }
    }
}

/// Reads one legacy bring-up counter slot (`0..=15` logged by `PgOps1..4`);
/// absent slots read as zero.
pub(super) fn read_slot(slot: usize) -> u64 {
    PAGING_OPS
        .get(slot)
        .map_or(0, |counter| u64::from(counter.load(Ordering::Relaxed)))
}
