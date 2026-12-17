//! Present/flip/VSYNC/interrupt/power model gate (P-Spark-12).
//!
//! Pure consult layer between the WDDM DDIs (`dxgk.rs`, `kmdod/vsync.rs`)
//! and the offline decision models (`present_model`,
//! `power_lifecycle_model`, `hw_gate`). Every entry point decides
//! admission, ordering, and visibility per the models' blink rules and
//! returns small loggable summaries; the KMD executes NO hardware from
//! here. Scanout kicks stay behind the `hw_gate` interlock: inputs read
//! from the KMD-owned `OptInState` (FLIP-6), whose power-on/fresh and
//! absent-store defaults deny until a validated persisted record and an
//! explicit authorize exist — no stage is enabled by default. Real scanout
//! programming belongs to gate 5 (KMD lead).
//!
//! Constraints: `#![no_std]`-compatible, heap-free, no unwrap/expect/
//! panic/assert/indexing-that-can-panic; every frame is scalar locals plus
//! fixed model structs (well under the 1 KiB kernel stack budget).
//! Consults run at the caller's IRQL and block on nothing.
//!
//! Evidence tags: `[A]` repo-measured offsets/layouts reused from the
//! existing handlers; `[V]` host unit coverage lives in the models'
//! own `#[cfg(test)]` modules (this file adds no new logic needing
//! separate vectors — it only forwards validated model outputs).

use super::optin_state::{OptInState, PersistedOptIn};
use nv_win_core::gpu::display::present_model::{InterruptKind, PresentError, Presenter};
use nv_win_core::gpu::power_lifecycle_model::{
    self, LifecycleEvent, LifecycleState, PowerDecisionFields,
};
use nv_win_core::hw_gate::{evaluate_gate, DenyReason, Gate6Stage, GateDecision, GateInputs};

/// VidPn target this driver reports (`kmdod::vsync::TARGET_ID`,
/// child UID `0x100`).
pub const TARGET_ID: u32 = 0x100;
/// Firmware-inherited 1080p60 raster totals (vsync.rs panel note;
/// matches `DisplayEngine::get_scanline`'s `height + 45` convention).
pub const FW_HTOTAL: u32 = 2200;
pub const FW_VTOTAL: u32 = 1125;
pub const FW_VACTIVE: u32 = 1080;

/// Decoded, log-only outcome of `note_power`: unchanged model plan
/// outputs plus the decoded SetPowerState decision fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PowerPlanLog {
    pub from: u64,
    pub to: u64,
    pub plan_len: u64,
    pub gpu_steps: u64,
    pub decision: PowerDecisionFields,
}

impl PowerPlanLog {
    /// Pack the unchanged model plan outputs into one klog word (WI-06
    /// packing table): bits 0..8 `from`, bits 8..24 `to` (preserves the
    /// 0xFFFF BadTransition marker), bits 24..32 `plan_len`, bits 32..40
    /// `gpu_steps`, remaining bits zero.
    pub const fn packed_plan_word(self) -> u64 {
        (self.from & 0xFF)
            | ((self.to & 0xFFFF) << 8)
            | ((self.plan_len & 0xFF) << 24)
            | ((self.gpu_steps & 0xFF) << 32)
    }
}

/// Per-adapter model gate state. One instance lives in
/// `WddmAdapterContext::present_gate`.
pub struct PresentGate {
    presenter: Presenter,
    lifecycle: LifecycleState,
    /// The single authoritative KMD opt-in / authorization / permit /
    /// durable-completion / per-image-latch state (FLIP-6, power-on deny).
    optin: OptInState,
    last_gate_sig: u64,
    last_present_sig: u64,
    present_calls: u64,
    /// Last model-vs-legacy scanline agreement (0/1, 2 = unknown).
    /// Feeds transition-only `ScanDiv` logging in `DxgkDdiGetScanLine`.
    last_scan_eq: u8,
}

impl PresentGate {
    /// Fresh gate: D0 tracking starts here (pre-start bring-up is out of
    /// scope for the power model; see `power_lifecycle_model.rs`).
    pub const fn new() -> Self {
        Self {
            presenter: Presenter::new(TARGET_ID, FW_HTOTAL, FW_VTOTAL, FW_VACTIVE),
            lifecycle: LifecycleState::RunningD0,
            optin: OptInState::new(),
            last_gate_sig: u64::MAX,
            last_present_sig: u64::MAX,
            present_calls: 0,
            last_scan_eq: 2,
        }
    }

    /// Reset model state for the next StartDevice after StopDevice tore
    /// down WITHOUT replacing the single `OptInState`: the once-per-image
    /// mutation latch, volatile kick counter, loaded opt-in fields, and
    /// durable completion survive stop/restart; only authorization is
    /// cleared and the epoch advanced. The latch resets solely at a
    /// genuine image load (`load_optin` / `OptInState::load_into`).
    pub fn reset_for_restart(&mut self) {
        self.presenter = Presenter::new(TARGET_ID, FW_HTOTAL, FW_VTOTAL, FW_VACTIVE);
        self.lifecycle = LifecycleState::RunningD0;
        self.last_gate_sig = u64::MAX;
        self.last_present_sig = u64::MAX;
        self.present_calls = 0;
        self.last_scan_eq = 2;
        self.optin.clear_all();
    }

    /// Image-load boundary (PASSIVE_LEVEL): fill the single owned
    /// `OptInState` in place from a validated persisted record or deny
    /// defaults. Resets the per-image latch; no I/O under `state_lock`.
    pub fn load_optin(&mut self, record: Option<PersistedOptIn>) {
        self.optin.load_into(record);
    }

    /// Read-only validation half of the opt-in authorize path.
    pub fn validate_gate6_authorize(&self, stage: Gate6Stage) -> GateDecision {
        self.optin.validate_authorize(stage)
    }

    /// Image-load mutation latch setter: set immediately before the first
    /// mutating operation; survives clear/restart/TDR.
    pub fn note_optin_mutation_attempt(&mut self) {
        self.optin.note_mutation_attempt();
    }

    /// Explicit completion after the stage's operations and readbacks.
    pub fn mark_gate6_stage_complete(&mut self, stage: Gate6Stage) -> GateDecision {
        self.optin.mark_stage_complete(stage)
    }

    /// hw_gate inputs for one would-be display-engine kick, read from the
    /// KMD `OptInState`. The fresh state denies (no persisted opt-in); the
    /// evaluation + log prove the interlock is consulted.
    fn gate_inputs(&self) -> GateInputs {
        let kicks = self.optin.boot_kicks();
        GateInputs {
            // Unknown trusted boot identity denies; boot_kicks is diagnostic.
            opt_in_present: self.optin.kick_opt_in_present(),
            boot_kicks: kicks,
            prev_boot_abrupt: self.optin.previous_boot_abrupt(),
            ack_crash: self.optin.crash_acknowledged(),
            requested_gate: (kicks % 256) as u8,
        }
    }

    fn gate_code(decision: &GateDecision) -> (u64, u64) {
        match decision {
            GateDecision::Allow => (0, 0),
            GateDecision::Deny(DenyReason::NoOptIn) => (1, 1),
            GateDecision::Deny(DenyReason::NeedAckCrash) => (1, 2),
            GateDecision::Deny(DenyReason::OutOfOrder) => (1, 3),
            GateDecision::Deny(DenyReason::CounterSaturated) => (1, 4),
        }
    }

    /// Consult the interlock for a would-be kick. Returns
    /// `(decision, reason, kicks, changed_since_last)` for throttled logging.
    /// Never kicks on its own; the KMD must still gate the real write.
    pub fn consult_kick(&mut self) -> (u64, u64, u64, bool) {
        let result = evaluate_gate(&self.gate_inputs());
        let (decision, reason) = Self::gate_code(&result.decision);
        self.optin.note_boot_kicks(result.new_counter);
        let sig = (decision << 32) | reason;
        let changed = sig != self.last_gate_sig;
        if changed {
            self.last_gate_sig = sig;
        }
        (decision, reason, u64::from(result.new_counter), changed)
    }

    /// Record a gate-6 authorization for `stage` in the current epoch.
    /// The KMD opt-in authorize path (`kmdod::optin_state::authorize`) is
    /// the single production caller family; nothing enables it yet, so a
    /// fresh state keeps the permit at deny (authorized = none).
    pub fn note_gate6_authorized(&mut self, stage: Gate6Stage) {
        self.optin.note_authorized(stage);
    }

    /// Clear every gate-6 permit and advance the epoch so any previously
    /// noted authorization is stale. Called on stop/TDR/surprise; the
    /// per-image latch and durable completion are preserved.
    fn clear_gate6_permits(&mut self) {
        self.optin.clear_all();
    }

    /// Consult the single gate-6 predicate for a hardware-touching seat.
    /// Inputs come from the KMD `OptInState` (power-on/fresh/absent-store
    /// deny, same posture as `gate_inputs`) and the permit bookkeeping; the
    /// exact-match + epoch rules are enforced by the unchanged predicate.
    /// Pure: no I/O, no allocation, any IRQL the caller already holds
    /// (callers hold `state_lock`).
    pub fn consult_gate6(&self, requested: Gate6Stage) -> GateDecision {
        self.optin.consult_gate6(requested)
    }

    /// Model admission for a Present call. Log-only design: without a
    /// verified allocation-to-address decode the flip queue is not fed
    /// from this path (no pitch/format in `DXGKARG_PRESENT` here —
    /// UNVERIFIED layout, so no fake flip is submitted).
    /// NOT YET CALLED: `DxgkDdiPresent`'s first arg is not proven by any
    /// in-repo evidence to be the adapter context (the display-only
    /// present passes the adapter, but that is a different DDI), so
    /// dereferencing it would risk UB. Gate 5 (KMD lead) wires this hook
    /// once the handle identity is proven against the WDK headers.
    /// Returns `(allowed, pending, vsync_on, changed)` for logging.
    pub fn note_present(&mut self) -> (u64, u64, u64, bool) {
        self.present_calls = self.present_calls.saturating_add(1);
        let allowed = nv_win_core::gpu::power_lifecycle_model::submissions_allowed(self.lifecycle);
        // Heartbeat every 600th call plus any state change (quiet otherwise).
        // NOTE: vsync enable is adapter-wide in the model (`Presenter`),
        // while pending depth is per source.
        let pending = match self.presenter.sources.get(0) {
            Some(s) => s.pending_len as u64,
            None => 0,
        };
        let vsync = u64::from(self.presenter.vsync_enabled);
        let state_sig = (u64::from(allowed) << 48) | (pending << 32) | vsync;
        let changed = state_sig != self.last_present_sig || self.present_calls % 600 == 1;
        if changed {
            self.last_present_sig = state_sig;
        }
        (u64::from(allowed), pending, vsync, changed)
    }

    /// Mirror a visibility change into the model. The model has no latched
    /// scanout address until gate 5 programs one, so the code here is
    /// expected to be `NotVisible`/`NullAddress` today — that gap is the
    /// evidence gate 5 must close (blink rule: never visible without an
    /// address). Returns `(requested_visible, model_code)` with 0 = accept.
    pub fn note_visibility(&mut self, source_id: u32, visible: bool) -> (u64, u64) {
        let r = if (source_id as usize) < 2 {
            self.presenter.set_visibility(source_id, visible)
        } else {
            Err(PresentError::BadSource)
        };
        (u64::from(visible), Self::present_err_code(&r))
    }

    /// Latch a scanout address from `DxgkDdiSetVidPnSourceAddress`
    /// bookkeeping into the presenter model. Metadata only; returns a
    /// `present_err_code` value (0 = latched). Address 0 clears the
    /// latch (nothing programmed).
    pub fn note_address(&mut self, source_id: u32, segment: u32, address: u64) -> u64 {
        let r = self.presenter.latch_address(source_id, segment, address);
        Self::present_err_code(&r)
    }

    /// Commit-time data for `DxgkDdiCommitVidPn`: whether the affected
    /// source (`D3DDDI_ID_ALL` resolves to source 0) already has a
    /// latched nonzero scanout address. Observability only — this must
    /// never gate the commit NTSTATUS (P-GLM-16).
    pub fn commit_ready(&self, affected: u32) -> bool {
        nv_win_core::gpu::display::present_model::commit_ready(&self.presenter.sources, affected)
    }

    /// Mirror a ControlInterrupt enable/disable into the model.
    /// Unknown (non-VSYNC) kinds are left to `wddm_state`; returns
    /// `(mapped, enabled, submissions_allowed)`.
    pub fn note_control(&mut self, kind: u32, enable: bool, source_id: u32) -> (u64, u64, u64) {
        let mapped = match kind {
            3 => {
                self.presenter
                    .control_interrupt(InterruptKind::CrtcVsync, enable);
                1
            }
            5 => {
                self.presenter
                    .control_interrupt(InterruptKind::DisplayOnlyVsync, enable);
                1
            }
            _ => 0,
        };
        let _ = source_id;
        (
            mapped,
            u64::from(enable),
            u64::from(nv_win_core::gpu::power_lifecycle_model::submissions_allowed(self.lifecycle)),
        )
    }

    /// Advance the model one vblank (called from the 60 Hz vsync timer at
    /// DISPATCH_LEVEL under the adapter lock). Latches at most one pending
    /// flip and drains its completion: no completion-notify path exists yet,
    /// so completions are dropped, never faked outward (gate 5 owns the
    /// real latch + notify).
    pub fn tick_vblank(&mut self) {
        if self.presenter.on_vblank(0).is_ok() {
            while self.presenter.take_completion(0).is_some() {}
        }
    }

    /// Model scanline for `DxgkDdiGetScanLine`. Advances only across vblank
    /// ticks (blink rule); never synthesizes motion per call.
    pub fn scanline(&self) -> (u32, bool) {
        self.presenter.scanline()
    }

    /// Record a model-vs-legacy scanline comparison for transition-only
    /// `ScanDiv` logging. Returns `(agree, changed)`.
    pub fn note_scan_compare(&mut self, agree: bool) -> (u64, bool) {
        let v = u64::from(agree);
        let changed = self.last_scan_eq != v as u8;
        self.last_scan_eq = v as u8;
        (v, changed)
    }

    /// Power-state event mapping. `PowerDeviceD0 = 1 .. PowerDeviceD3 = 4`
    /// per the repo's WDK reading (`wddm_state::set_power_state`); D1/D2
    /// have no model event and are left to `wddm_state` (UNVERIFIED here).
    /// Accepts the decoded decision fields (log-only; raw device state
    /// drives the existing mapping) and passes them through to the
    /// returned log record. Plan outputs are unchanged.
    #[inline(never)]
    pub fn note_power(&mut self, decision: PowerDecisionFields) -> Option<PowerPlanLog> {
        let device_power_state = decision.device_state_raw;
        let event = match device_power_state {
            1 => LifecycleEvent::SetPowerD0,
            4 => LifecycleEvent::SetPowerD3,
            _ => return None,
        };
        let from = Self::state_code(self.lifecycle);
        let (mid, mut plan) = match power_lifecycle_model::transition(self.lifecycle, event) {
            Ok(v) => v,
            Err(_) => {
                return Some(PowerPlanLog {
                    from,
                    to: 0xFFFF,
                    plan_len: 0,
                    gpu_steps: 0,
                    decision,
                });
            }
        };
        // Synchronous DDI: complete the intermediate state at once. A
        // second-step failure can only mean model drift; keep the merged
        // plan and report the intermediate state for triage.
        let to = match power_lifecycle_model::transition(mid, LifecycleEvent::PowerComplete) {
            Ok((done, rest)) => {
                let mut i = 0;
                while i < rest.len {
                    if let Some(Some(op)) = rest.steps.get(i) {
                        let _ = plan.push(*op);
                    }
                    i += 1;
                }
                done
            }
            Err(_) => mid,
        };
        self.lifecycle = to;
        Some(PowerPlanLog {
            from,
            to: Self::state_code(to),
            plan_len: plan.len as u64,
            gpu_steps: Self::gpu_steps(&plan),
            decision,
        })
    }

    /// Stop-device sequencing. Runs the model teardown plan for the log,
    /// then the caller runs the real teardown, then `reset_for_restart`.
    pub fn note_stop(&mut self) -> (u64, u64, u64) {
        self.clear_gate6_permits();
        let from = Self::state_code(self.lifecycle);
        match power_lifecycle_model::transition(self.lifecycle, LifecycleEvent::StopDevice) {
            Ok((to, plan)) => {
                self.lifecycle = to;
                (from, plan.len as u64, Self::gpu_steps(&plan))
            }
            Err(_) => (from, 0, 0),
        }
    }

    /// Surprise-removal sequencing. The emitted plan must contain zero
    /// GPU-touching steps (invariant); the count is logged as proof.
    pub fn note_surprise(&mut self) -> (u64, u64) {
        self.clear_gate6_permits();
        match power_lifecycle_model::transition(self.lifecycle, LifecycleEvent::SurpriseRemoval) {
            Ok((to, plan)) => {
                self.lifecycle = to;
                (plan.len as u64, Self::gpu_steps(&plan))
            }
            Err(_) => (0, 0),
        }
    }

    /// Current lifecycle state for read-only DDI decisions (R3
    /// `QueryEngineStatus` reports not-responsive while
    /// `TdrResetting`). Callers synchronize via the adapter
    /// `state_lock`.
    pub fn lifecycle_state(&self) -> LifecycleState {
        self.lifecycle
    }

    /// TDR reset/restart sequencing. Returns `(to_state, plan_len)`.
    pub fn note_tdr(&mut self, reset: bool) -> (u64, u64) {
        self.clear_gate6_permits();
        let event = if reset {
            LifecycleEvent::TdrReset
        } else {
            LifecycleEvent::TdrRestart
        };
        match power_lifecycle_model::transition(self.lifecycle, event) {
            Ok((to, plan)) => {
                self.lifecycle = to;
                (Self::state_code(to), plan.len as u64)
            }
            Err(_) => (0xFFFF, 0),
        }
    }

    /// Count plan steps that require a live GPU (surprise-removal proof).
    fn gpu_steps(plan: &power_lifecycle_model::LifecyclePlan) -> u64 {
        let mut n: u64 = 0;
        let mut i = 0;
        while i < plan.len {
            match plan.steps.get(i) {
                Some(Some(step)) if step.requires_gpu() => {
                    n = n.saturating_add(1);
                }
                _ => {}
            }
            i += 1;
        }
        n
    }

    const fn state_code(state: power_lifecycle_model::LifecycleState) -> u64 {
        match state {
            power_lifecycle_model::LifecycleState::Uninitialized => 0,
            power_lifecycle_model::LifecycleState::Starting => 1,
            power_lifecycle_model::LifecycleState::RunningD0 => 2,
            power_lifecycle_model::LifecycleState::TransitioningD3 => 3,
            power_lifecycle_model::LifecycleState::SleepingD3 => 4,
            power_lifecycle_model::LifecycleState::ResumingD0 => 5,
            power_lifecycle_model::LifecycleState::Stopping => 6,
            power_lifecycle_model::LifecycleState::Stopped => 7,
            power_lifecycle_model::LifecycleState::SurpriseRemoved => 8,
            power_lifecycle_model::LifecycleState::TdrResetting => 9,
        }
    }

    /// Map a model `PresentError` to a stable log code (NOT an NTSTATUS).
    /// `Ok = 0`, `QueueFull = 1`, `NullAddress = 2`, `BadPitch = 3`,
    /// `OverlayUnsupported = 4`, `NotVisible = 5`, `BadSource = 6`.
    const fn present_err_code(result: &Result<(), PresentError>) -> u64 {
        match result {
            Ok(()) => 0,
            Err(PresentError::QueueFull) => 1,
            Err(PresentError::NullAddress) => 2,
            Err(PresentError::BadPitch) => 3,
            Err(PresentError::OverlayUnsupported) => 4,
            Err(PresentError::NotVisible) => 5,
            Err(PresentError::BadSource) => 6,
        }
    }
}
