//! Fail-closed `DXGK_DRIVERCAPS.SupportPerEngineTDR` advertising gate
//! (spec §7 R7).
//!
//! R7 requires O1 (caps offset) and O2 (VM-observed call pattern) to be
//! resolved before the capability bit may ever be set. All fields start
//! false, so the default verdict is deny.

/// Prerequisites for advertising `DXGK_DRIVERCAPS.SupportPerEngineTDR`
/// (spec §7 R7). O1 (caps offset) and O2 (VM-observed call pattern)
/// are OPEN; all fields start false, so the default is fail-closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PerEngineTdrAdvertisePrereqs {
    /// O1: caps offset confirmed against a header/REA source.
    pub caps_offset_confirmed: bool,
    /// O2: VM probe confirmed the caps-clear call pattern.
    pub vm_call_pattern_confirmed: bool,
    /// R3 QueryEngineStatus responsiveness landed.
    pub query_status_r3_landed: bool,
    /// R4 ResetEngine clamping landed.
    pub reset_engine_r4_landed: bool,
    /// QDEG cross-node dependency mask audited.
    pub qdeg_dependencies_audited: bool,
    /// Caps node count (6) reconciled with the 8-entry table.
    pub node_count_reconciled: bool,
}

impl PerEngineTdrAdvertisePrereqs {
    /// Default open state: every prerequisite unconfirmed.
    pub const OPEN: Self = Self {
        caps_offset_confirmed: false,
        vm_call_pattern_confirmed: false,
        query_status_r3_landed: false,
        reset_engine_r4_landed: false,
        qdeg_dependencies_audited: false,
        node_count_reconciled: false,
    };
}

/// R7 verdict: only [`Allow`](Self::Allow) when every prerequisite is
/// confirmed; otherwise deny fail-closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PerEngineTdrAdvertiseVerdict {
    /// Do not advertise the per-engine TDR capability bit.
    DenyFailClosed,
    /// All prerequisites confirmed; advertising may be reviewed.
    Allow,
}

/// Never advertises per-engine TDR silently: Allow requires every
/// prerequisite confirmed (R7).
pub const fn per_engine_tdr_advertise_verdict(
    prereqs: PerEngineTdrAdvertisePrereqs,
) -> PerEngineTdrAdvertiseVerdict {
    if prereqs.caps_offset_confirmed
        && prereqs.vm_call_pattern_confirmed
        && prereqs.query_status_r3_landed
        && prereqs.reset_engine_r4_landed
        && prereqs.qdeg_dependencies_audited
        && prereqs.node_count_reconciled
    {
        PerEngineTdrAdvertiseVerdict::Allow
    } else {
        PerEngineTdrAdvertiseVerdict::DenyFailClosed
    }
}

#[cfg(test)]
#[path = "advertise/tests.rs"]
mod tests;
