//! Offline `[V]` unit tests for `vrr_range_model`.
//!
//! Hand-built EDID/CTA/DisplayID byte vectors and adversarial random/truncation
//! sweeps; no hardware, VM, or register access. Cases are grouped in small
//! sibling modules under `vrr_range_model/tests/`; shared fixtures live in
//! `fixtures.rs`.

#[path = "tests/cta.rs"]
mod cta;
#[path = "tests/displayid20.rs"]
mod displayid20;
#[path = "tests/fail_closed.rs"]
mod fail_closed;
#[path = "tests/fixtures.rs"]
mod fixtures;
#[path = "tests/store.rs"]
mod store;
