//! `DxgkDdiQueryEngineStatus` pure decision (R3, spec §1.3/§2.2/§7).
//!
//! Public contract (Microsoft Learn "DxgkDdiQueryEngineStatus"):
//! PASSIVE_LEVEL, must always succeed, reports progress/responsiveness
//! through `DXGK_ENGINESTATUS.Responsive`; the bit value is pinned in
//! `nv_win_abi::wddm_args::ENGINESTATUS_RESPONSIVE`.

use crate::gpu::power_lifecycle_model::LifecycleState;
use nv_win_abi::wddm_args::ENGINESTATUS_RESPONSIVE;

/// Decision for one `DxgkDdiQueryEngineStatus` call. Responsiveness is
/// static node-table membership except that a `TdrResetting` lifecycle
/// forces not-responsive (R3). `engine_ordinal_valid` reports the
/// single-engine-per-node table's verifiable ordinal (only 0) without
/// changing the node-level status word (fail-closed observability).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueryEngineStatusDecision {
    /// Value written to `DXGK_ENGINESTATUS` (`1` or `0`).
    pub engine_status: u32,
    /// True when the node is responsive (status bit set).
    pub responsive: bool,
    /// True when the lifecycle is `TdrResetting` (forced not-responsive).
    pub tdr_resetting: bool,
    /// True only for an in-table node with the verifiable ordinal 0.
    pub engine_ordinal_valid: bool,
}

/// One `AMPERE_WDDM_NODES` entry carries one hardware engine, so engine
/// ordinal 0 is the only verifiable ordinal; nonzero is unproven.
pub const fn engine_ordinal_valid(node_in_table: bool, engine_ordinal: u32) -> bool {
    node_in_table && engine_ordinal == 0
}

/// Pure `DxgkDdiQueryEngineStatus` decision (spec R3).
pub const fn query_engine_status_decision(
    node_in_table: bool,
    lifecycle: LifecycleState,
    engine_ordinal: u32,
) -> QueryEngineStatusDecision {
    let tdr_resetting = matches!(lifecycle, LifecycleState::TdrResetting);
    let responsive = node_in_table && !tdr_resetting;
    QueryEngineStatusDecision {
        engine_status: if responsive {
            ENGINESTATUS_RESPONSIVE
        } else {
            0
        },
        responsive,
        tdr_resetting,
        engine_ordinal_valid: engine_ordinal_valid(node_in_table, engine_ordinal),
    }
}

#[cfg(test)]
#[path = "query_status/tests.rs"]
mod tests;
