//! Shared support for the completable-flip proof modules: fixtures, fake
//! publisher/executor, cross-model harness, and publish-trace assertions.
//! `[V]` host/core only.

#[path = "support/assertions.rs"]
mod assertions;
#[path = "support/executor.rs"]
mod executor;
#[path = "support/fixtures.rs"]
mod fixtures;
#[path = "support/harness.rs"]
mod harness;
#[path = "support/harness_ops.rs"]
mod harness_ops;

pub(crate) use assertions::*;
pub(crate) use executor::*;
pub(crate) use fixtures::*;
pub(crate) use harness::*;
