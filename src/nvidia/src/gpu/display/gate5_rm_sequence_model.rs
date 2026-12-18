//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` model of the GSP-RM control
//! sequence around a first (gate-5) modeset on one DP display — everything
//! *except* the EVO pushbuffer kick, which lives in `evo_bringup` /
//! `scanout_plan`. No I/O: the KMD executes the planned controls.
//!
//! Evidence: **[A]** open-gpu-kernel-modules 620.85 headers + `nvidia-modeset`
//! call sites only (cited `file:line` per control); **[V]** offline tests.
//! No VM/hardware run is claimed. Negative evidence **[A]**: there is no
//! `NV0073_CTRL_CMD_DP_SET_POWER` and no `NV0073_CTRL_CMD_DP_SET_LINK_CONFIG`
//! in `ctrl0073dp.h` (grep count 0). Link power is
//! `NV0073_CTRL_CMD_DP_MAIN_LINK_CTRL`; link config + training is
//! `NV0073_CTRL_CMD_DP_CTRL`. There is no SOR power control either: SOR
//! quiesce for retraining is `NV5070_CTRL_CMD_SET_SOR_FLUSH_MODE` on the
//! NV50 display handle, and panel power is
//! `NV0073_CTRL_CMD_SPECIFIC_SET_MONITOR_POWER`.
//!
//! Source-side training (extension, G5-3 follow-up): **[A]** the host
//! DPLib in `nvidia-modeset` (`src/common/displayport`, built into the
//! modeset driver per `srcs.mk:98+`) drives training only through RM
//! controls — `DP_NOTIFY_LT` bracket, `DP_CTRL` (RM/GSP then performs the
//! actual source training: DPCD link-config writes, training patterns,
//! CR/EQ adjustment loops), and `DP_CONFIGURE_FEC` after training.
//! Host AUX writes (`DP_AUXCH_CTRL`) only configure the sink (power
//! D0/D3 at DPCD 0x600, MST mode) and read status; they cannot make the
//! transmitter emit training patterns. Gate 4a therefore stays
//! deny-only for training. The exact DPLib retry/fallback loop is
//! modeled by [`TrainState`]/[`advance_train`].
//!
//! Supervisor interrupts (SV1/SV2/SV3): **[A]** no SV constants and no
//! host-side SV handler exist in open `nvidia-modeset` (searched
//! `src/nvidia-modeset/src/*.c`); the only host-visible supervisor surface
//! is `NV0073_CTRL_CMD_SYSTEM_ARM_LIGHTWEIGHT_SUPERVISOR` plus RM-internal
//! modeset start/end notification (`kern_disp.c:1968`). A first *full*
//! modeset must therefore not arm the lightweight supervisor; see
//! [`SupervisorMode`] and `docs/GATE5_RM_SEQUENCE.md` OQ-1.

mod constants;
pub use constants::*;

mod gate_policy;
pub use gate_policy::*;

mod params_route;
pub use params_route::*;

mod params_control;
pub use params_control::*;

mod plan;
pub use plan::*;

mod training;
pub use training::*;

#[cfg(test)]
mod tests;
