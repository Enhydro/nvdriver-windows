//! Deterministic coverage-closer fuzz for modules that had no
//! fuzz/differential suite (P-Ember-B1, evidence `[V]` offline only).
//! Fixed xorshift seeds, public APIs only, fake MMIO, no hardware.
//! Per module: seeded random inputs, boundary/edge values, oracle
//! restatements of the documented rules where the module documents
//! them, determinism (replay-equality), and fail-closed invariants
//! (rejected calls leave state/writes untouched).

include!("fuzz_coverage_closers/common.rs");
include!("fuzz_coverage_closers/fuzz_dp_gmmu_umd.rs");
include!("fuzz_coverage_closers/fuzz_display_controllers_misc.rs");
include!("fuzz_coverage_closers/fuzz_watchdog_sync_gsp.rs");
include!("fuzz_coverage_closers/fuzz_ga10x_boot.rs");
include!("fuzz_coverage_closers/fuzz_pre_gsp_wddm_state.rs");
include!("fuzz_coverage_closers/fuzz_modeset_fence_vblank.rs");
include!("fuzz_coverage_closers/fuzz_scanout_gate5.rs");
