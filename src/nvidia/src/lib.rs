//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` OS-agnostic GPU hardware and RM core.
//! Mirrors `nvdriver/src/nvidia/src/lib.rs` (`nv-rs-core`) for Windows WDDM.
#![no_std]
#![forbid(unsafe_code)]

pub mod channels;
pub mod fence_tracker;
pub mod fifo;
pub mod gpu;
pub mod hardware;
pub mod honest_caps_model;
pub mod hw_gate;
pub mod mmu;
pub mod optin_state;
pub mod rmapi;
pub mod tdr_recovery;
pub mod tdr_verdict;
pub mod wddm_ddi_contracts_model;
pub mod wddm_state;
