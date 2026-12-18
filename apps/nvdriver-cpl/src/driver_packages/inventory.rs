use crate::diagnostics_v3::{DriverPackageSummary, DriverStoreInventorySummary};
use crate::source::Source;

/// One Driver Store package as reported by an injected inventory source.
///
/// `rollback_backup_designated` is only true when a source can observe
/// Windows' Device Manager backup designation; an older package existing
/// in the store is not sufficient for rollback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriverPackageRecord {
    pub published_name: String,
    pub provider: String,
    pub driver_version: String,
    pub signer: Option<String>,
    pub is_loaded: bool,
    pub is_staged: bool,
    pub rank: Option<u32>,
    pub date: Option<String>,
    pub rollback_backup_designated: bool,
}

impl DriverPackageRecord {
    pub fn summary(&self) -> DriverPackageSummary {
        DriverPackageSummary {
            published_name: self.published_name.clone(),
            provider: Some(self.provider.clone()).filter(|value| !value.is_empty()),
            version: Some(self.driver_version.clone()).filter(|value| !value.is_empty()),
            date: self.date.clone(),
            loaded: Some(self.is_loaded),
        }
    }
}

/// Convert driver-store records into the diagnostics v3 summary shape so
/// the v3 bundle and the CLI share one vocabulary.
pub fn store_inventory_summary(
    records: &[DriverPackageRecord],
    source: Source,
) -> DriverStoreInventorySummary {
    DriverStoreInventorySummary {
        source,
        packages: records.iter().map(DriverPackageRecord::summary).collect(),
    }
}

/// Loaded packages and packages present only in the store.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackageDiff {
    pub loaded: Vec<DriverPackageRecord>,
    pub staged_only: Vec<DriverPackageRecord>,
}

pub fn diff_packages(records: &[DriverPackageRecord]) -> PackageDiff {
    let mut loaded = Vec::new();
    let mut staged_only = Vec::new();
    for record in records {
        if record.is_loaded {
            loaded.push(record.clone());
        } else if record.is_staged {
            staged_only.push(record.clone());
        }
    }
    loaded.sort_by(|left, right| left.published_name.cmp(&right.published_name));
    staged_only.sort_by(|left, right| left.published_name.cmp(&right.published_name));
    PackageDiff {
        loaded,
        staged_only,
    }
}

/// Public `DiRollbackDriver` rule: a rollback backup is designated only
/// after a successful install on a functioning device. The mere presence
/// of an older package in `candidates` never makes rollback available.
pub fn rollback_available(
    loaded: &DriverPackageRecord,
    candidates: &[DriverPackageRecord],
) -> bool {
    let _ = candidates;
    loaded.is_loaded && loaded.rollback_backup_designated
}
