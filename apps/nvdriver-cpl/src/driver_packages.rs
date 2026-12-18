//! Pure driver-store inventory records and dry-run PnPUtil plans.
//!
//! Public basis: PnPUtil verb syntax/examples and `DiRollbackDriver`
//! semantics (Microsoft Learn):
//! <https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/pnputil-command-syntax>
//! and
//! <https://learn.microsoft.com/en-us/windows/win32/api/newdev/nf-newdev-dirollbackdriver>.
//!
//! This module only builds text/argv plans. It never spawns a process,
//! never elevates, and never mutates the Driver Store. `pnputil` text
//! parsing is a fixture-tested fallback because human-oriented output is
//! not a stable API; live enumeration belongs in a Windows SetupAPI seam.

mod inventory;
mod parse;
mod plans;

pub use inventory::{
    diff_packages, rollback_available, store_inventory_summary, DriverPackageRecord, PackageDiff,
};
pub use parse::parse_pnputil_enum_drivers;
pub use plans::{
    apply_health_gate, health_gate_reasons, mock_inventory, plan_delete, plan_disable_device,
    plan_install, plan_install_with_inventory, plan_rollback, DriverPackageSource, DryRunPlan,
};

#[cfg(test)]
use crate::backend::GpuControlBackend;
#[cfg(test)]
use crate::source::Source;
#[cfg(test)]
use parse::split_version_and_date;

#[cfg(test)]
#[path = "driver_packages_tests.rs"]
mod tests;
