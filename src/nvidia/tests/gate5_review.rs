//! G5-7 adversarial gate-5 readiness review: offline regression tests.
//!
//! Evidence `[V]` offline only (no VM, no GPU). Every expected value cites the
//! open reference it came from (`open-gpu-kernel-modules` 620.85 headers,
//! nouveau, NVKMS); see `docs/GATE5_READINESS_REVIEW.md` for the full finding
//! list and file:line citations on both sides.
//!
//! Two kinds of test live here:
//! - **Guards** (run by default): pin facts the review verified as correct
//!   today, so a later edit cannot silently regress them.
//! - **Defect tests** (`#[ignore = "G5-7 Dn ..."]`): encode the behaviour the
//!   open references require and remain disabled until their specific fixes
//!   land. Safety fixes completed in the kernel wiring suite run by default.

#[path = "support/source_pins.rs"]
mod source_pins;

include!("gate5_review/support.rs");
include!("gate5_review/guards_and_gate_hardening.rs");
include!("gate5_review/modeset_seats.rs");
include!("gate5_review/kernel_seats_cp.rs");
include!("gate5_review/scratch_rearm_s2.rs");
include!("gate5_review/stageb_w1_s3.rs");
