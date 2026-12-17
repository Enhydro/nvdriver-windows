//! Pure, read-only driver-health assessment model.
//!
//! This module classifies SetupAPI/Configuration Manager problem codes
//! (`CM_PROB_*` from the public `cfg.h` contract) and produces ordered,
//! guidance-only recovery actions. Every input is injected: no registry
//! read, no SetupAPI/SCM FFI, no process spawn, and no mutation happen
//! here. In particular, safe-boot state is an injected input; the classic
//! `SafeBoot\Option` registry mechanism is UNVERIFIED and is not read by
//! this module.
//!
//! Problem-code names and values follow the public Windows `cfg.h`
//! constants and the public Device Manager error-code table. Unknown
//! nonzero codes are preserved numerically and are never guessed.
//!
//! Layout: `problem_code` (constants/classification), `types` (injected
//! enums), `inputs`/`mock` (input record + scenarios), `assessment`
//! (decision logic), `actions` (guidance), `render` (text/JSON).

pub mod actions;
pub mod assessment;
pub mod inputs;
pub mod mock;
pub mod problem_code;
pub mod render;
pub mod types;

pub use assessment::{
    DisplayAttribution, HealthAssessment, HealthEvidence, HealthState, SafeAction,
};
pub use inputs::HealthInputs;
pub use problem_code::*;
pub use types::{DisplayProvider, IdentityMapping, SafeBootMode, ServiceState, Source};

#[cfg(test)]
mod tests;
