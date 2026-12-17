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

use crate::backend::{BackendError, GpuControlBackend};
use crate::diagnostics_v3::{DriverPackageSummary, DriverStoreInventorySummary};
use crate::driver_health::{
    DisplayProvider, HealthAssessment, SafeBootMode,
};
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
    PackageDiff { loaded, staged_only }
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

/// A dry-run command plan. No process is spawned by this crate.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DryRunPlan {
    pub argv: Vec<String>,
    pub explanation: Vec<String>,
    pub requires_elevation: bool,
    pub blocked_reasons: Vec<String>,
}

impl DryRunPlan {
    fn new(argv: Vec<String>, requires_elevation: bool) -> Self {
        Self {
            argv,
            explanation: Vec::new(),
            requires_elevation,
            blocked_reasons: Vec::new(),
        }
    }

    fn base_elevation_note(&mut self) {
        push_unique(
            &mut self.blocked_reasons,
            "not elevated: elevation has not been checked; this dry-run plan spawns nothing",
        );
    }

    pub fn argv_line(&self) -> String {
        if self.argv.is_empty() {
            "(no command generated; manual action only)".to_owned()
        } else {
            self.argv.join(" ")
        }
    }

    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "Dry-run plan (executed: no; requires elevation: {}): {}",
            self.requires_elevation,
            self.argv_line()
        )];
        for explanation in &self.explanation {
            lines.push(format!("  explanation: {explanation}"));
        }
        if self.blocked_reasons.is_empty() {
            lines.push("  blocked reasons: none".to_owned());
        } else {
            for reason in &self.blocked_reasons {
                lines.push(format!("  blocked reason: {reason}"));
            }
        }
        lines
    }
}

fn push_unique(target: &mut Vec<String>, value: &str) {
    if !target.iter().any(|existing| existing == value) {
        target.push(value.to_owned());
    }
}

fn validate_published_name(plan: &mut DryRunPlan, published_name: &str) {
    if published_name.trim().is_empty() {
        push_unique(&mut plan.blocked_reasons, "published name is empty");
    } else if !published_name.trim().ends_with(".inf") {
        push_unique(
            &mut plan.blocked_reasons,
            "published name must be an .inf package name or INF path",
        );
    }
}

/// Build the dry-run `pnputil /add-driver ... /install` plan.
///
/// Without an inventory the rank comparison is unknown and the plan says
/// so. Use [`plan_install_with_inventory`] to explain when a supplied
/// package is lower-ranked than another supplied same-provider package.
pub fn plan_install(pkg: &DriverPackageRecord) -> DryRunPlan {
    let mut plan = DryRunPlan::new(
        vec![
            "pnputil".to_owned(),
            "/add-driver".to_owned(),
            pkg.published_name.clone(),
            "/install".to_owned(),
        ],
        true,
    );
    plan.explanation.push(format!(
        "Stages {} ({}, version {}) and installs it only if it is the highest-ranked matching package.",
        pkg.published_name,
        if pkg.provider.trim().is_empty() {
            "provider unknown"
        } else {
            pkg.provider.as_str()
        },
        pkg.driver_version
    ));
    match pkg.signer.as_deref() {
        Some(signer) => plan
            .explanation
            .push(format!("Inventory signer field: {signer}.")),
        None => push_unique(
            &mut plan.blocked_reasons,
            "package signer is unknown; a trusted signed package is required",
        ),
    }
    plan.explanation.push(
        "Driver rank was not compared (no inventory supplied); pnputil /install does not force a lower-ranked package onto a device."
            .to_owned(),
    );
    plan.base_elevation_note();
    validate_published_name(&mut plan, &pkg.published_name);
    plan
}

/// Like [`plan_install`] but explains a lower-ranked package against the
/// supplied inventory. Snapshots are never matched here; the explanation
/// only covers the public ranking note.
pub fn plan_install_with_inventory(
    pkg: &DriverPackageRecord,
    inventory: &[DriverPackageRecord],
) -> DryRunPlan {
    let mut plan = plan_install(pkg);
    plan.explanation.retain(|line| !line.contains("not compared"));
    let same_provider: Vec<&DriverPackageRecord> = inventory
        .iter()
        .filter(|candidate| candidate.provider == pkg.provider)
        .collect();
    let higher = pkg.rank.and_then(|rank| {
        same_provider
            .iter()
            .filter(|candidate| candidate.rank.is_some_and(|other| other > rank))
            .max_by_key(|candidate| candidate.rank)
            .copied()
    });
    if let Some(higher) = higher {
        plan.explanation.push(format!(
            "This package rank {:?} is lower than {} rank {:?}; pnputil /install will not take effect for a lower-ranked package.",
            pkg.rank, higher.published_name, higher.rank
        ));
    } else if pkg.rank.is_none()
        || same_provider
            .iter()
            .all(|candidate| candidate.rank.is_none())
    {
        plan.explanation.push(
            "Driver rank was not reported by this inventory; pnputil /install does not force a lower-ranked package onto a device. Verify the device-specific highest rank before using it."
                .to_owned(),
        );
    } else {
        plan.explanation.push(
            "No supplied same-provider package has a higher reported rank; verify device-specific ranking before using it."
                .to_owned(),
        );
    }
    plan
}

/// Device Manager Roll Back Driver has no PnPUtil verb. The plan keeps
/// `argv` empty and reports why; it never fabricates a rollback command.
pub fn plan_rollback(target: &DriverPackageRecord) -> DryRunPlan {
    let mut plan = DryRunPlan::new(Vec::new(), true);
    plan.explanation.push(format!(
        "Device Manager Roll Back Driver (DiRollbackDriver) swaps in the backup package Windows designated after a successful install on a functioning device; an older package in the store ({}) is not sufficient.",
        target.published_name
    ));
    plan.explanation.push(
        "No PnPUtil rollback verb exists for this action, so no argv is generated; perform the rollback manually in Device Manager only after verifying designation."
            .to_owned(),
    );
    if !rollback_available(target, &[]) {
        push_unique(
            &mut plan.blocked_reasons,
            "rollback backup is not designated for this loaded package (or the package is not loaded); rollback is unavailable",
        );
    }
    push_unique(
        &mut plan.blocked_reasons,
        "no public PnPUtil rollback verb exists; manual Device Manager action only",
    );
    plan.base_elevation_note();
    plan
}

/// Build the dry-run `pnputil /delete-driver ... /uninstall` plan.
pub fn plan_delete(pkg: &DriverPackageRecord) -> DryRunPlan {
    let mut plan = DryRunPlan::new(
        vec![
            "pnputil".to_owned(),
            "/delete-driver".to_owned(),
            pkg.published_name.clone(),
            "/uninstall".to_owned(),
        ],
        true,
    );
    plan.explanation.push(format!(
        "Deletes {} from the Driver Store and, on Windows 10 1607+, uninstalls it from devices using it; Device Manager or Basic Display fallback may be required after removal.",
        pkg.published_name
    ));
    if pkg.is_loaded {
        plan.explanation.push(
            "This package is reported as loaded; removing an active display driver can leave the system on Microsoft Basic Display until a replacement is installed."
                .to_owned(),
        );
    }
    plan.base_elevation_note();
    validate_published_name(&mut plan, &pkg.published_name);
    plan
}

/// Build a dry-run `pnputil /disable-device <instance-id>` plan.
pub fn plan_disable_device(device_instance_id: &str) -> DryRunPlan {
    let mut plan = DryRunPlan::new(
        vec![
            "pnputil".to_owned(),
            "/disable-device".to_owned(),
            device_instance_id.to_owned(),
        ],
        true,
    );
    plan.explanation.push(
        "Disables the named device instance; this drives StopDevice and does not delete the driver package."
            .to_owned(),
    );
    if device_instance_id.trim().is_empty() || device_instance_id.trim().starts_with('<') {
        push_unique(
            &mut plan.blocked_reasons,
            "device instance id is empty or a placeholder",
        );
    }
    plan.base_elevation_note();
    plan
}

/// Reasons that block mutating plans under the current health state.
pub fn health_gate_reasons(assessment: &HealthAssessment) -> Vec<String> {
    let mut reasons = Vec::new();
    if assessment.safe_boot.is_some_and(SafeBootMode::is_safe_mode) {
        reasons.push(
            "driver health gate: Windows safe mode reported; mutating driver-store actions are blocked"
                .to_owned(),
        );
    } else if matches!(
        assessment.safe_boot,
        None | Some(SafeBootMode::Unknown)
    ) {
        reasons.push(
            "driver health gate: safe-boot state is unknown and not verified; mutating driver-store actions are blocked"
                .to_owned(),
        );
    }
    if assessment.display_provider == Some(DisplayProvider::MicrosoftBasicDisplay)
        || matches!(
            assessment.state,
            crate::driver_health::HealthState::BasicDisplayFallback
                | crate::driver_health::HealthState::SafeModeBasicDisplay
                | crate::driver_health::HealthState::SafeModeDriverReported
        )
    {
        reasons.push(
            "driver health gate: BasicDisplay fallback or safe-mode display state reported; mutating driver-store actions are blocked"
                .to_owned(),
        );
    }
    reasons
}

/// Append health-gate blocked reasons to any dry-run plan.
pub fn apply_health_gate(plan: &mut DryRunPlan, assessment: &HealthAssessment) {
    for reason in health_gate_reasons(assessment) {
        push_unique(&mut plan.blocked_reasons, &reason);
    }
}

/// Optional sibling backend trait: sources that can enumerate the Driver
/// Store. Default implementation is unavailable, matching the read-only
/// `GpuControlBackend::read_klog` default-error pattern.
pub trait DriverPackageSource {
    fn list_packages(&mut self) -> Result<Vec<DriverPackageRecord>, BackendError> {
        Err(BackendError(
            "driver-store enumeration unavailable (live SetupAPI read is not wired)"
                .to_owned(),
        ))
    }
}

impl DriverPackageSource for crate::backend::MockBackend {
    fn list_packages(&mut self) -> Result<Vec<DriverPackageRecord>, BackendError> {
        Ok(mock_inventory())
    }
}

impl DriverPackageSource for dyn GpuControlBackend + '_ {
    fn list_packages(&mut self) -> Result<Vec<DriverPackageRecord>, BackendError> {
        if self.is_mock() {
            Ok(mock_inventory())
        } else {
            Err(BackendError(
                "driver-store enumeration unavailable (live SetupAPI read is not wired)"
                    .to_owned(),
            ))
        }
    }
}

/// Fixture inventory parsed from the recorded `pnputil /enum-drivers`
/// fallback fixture. The enum output does not report which package is
/// loaded; the mock marks the newest fixture package as loaded only for
/// offline demo/tests.
pub fn mock_inventory() -> Vec<DriverPackageRecord> {
    let mut packages = parse_pnputil_enum_drivers(include_str!(
        "../tests/fixtures/pnputil_enum_drivers.txt"
    ))
    .expect("checked-in pnputil fixture must parse");
    for package in &mut packages {
        if package.published_name == "oem43.inf" {
            package.is_loaded = true;
        }
    }
    packages
}

struct PendingPackage {
    published_name: String,
    provider: Option<String>,
    driver_version: Option<String>,
    signer: Option<String>,
    date: Option<String>,
}

impl PendingPackage {
    fn new(published_name: &str) -> Self {
        Self {
            published_name: published_name.to_owned(),
            provider: None,
            driver_version: None,
            signer: None,
            date: None,
        }
    }

    fn finish(self) -> Result<DriverPackageRecord, String> {
        if self.published_name.trim().is_empty() {
            return Err("pnputil entry has an empty Published Name".to_owned());
        }
        let provider = self
            .provider
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| {
                format!(
                    "pnputil entry {} is missing Provider Name",
                    self.published_name
                )
            })?;
        let driver_version = self
            .driver_version
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| {
                format!(
                    "pnputil entry {} is missing Driver Version",
                    self.published_name
                )
            })?;
        Ok(DriverPackageRecord {
            published_name: self.published_name,
            provider,
            driver_version,
            signer: self.signer.filter(|value| !value.trim().is_empty()),
            is_loaded: false,
            is_staged: true,
            rank: None,
            date: self.date,
            rollback_backup_designated: false,
        })
    }
}

fn split_version_and_date(raw: &str) -> (String, Option<String>) {
    let mut parts = raw.split_whitespace();
    let first = parts.next().unwrap_or_default();
    let rest = parts.collect::<Vec<_>>().join(" ");
    if !rest.is_empty()
        && (first.contains('/') || first.contains('-'))
        && first.chars().any(|ch| ch.is_ascii_digit())
    {
        (rest, Some(first.to_owned()))
    } else {
        (raw.trim().to_owned(), None)
    }
}

/// Fixture-tested fallback parser for `pnputil /enum-drivers` text.
///
/// PnPUtil output is a human interface, not a stable API, and does not
/// report loaded state, rank, or rollback designation; parsed records are
/// marked staged with those fields unknown. Malformed entries fail closed.
pub fn parse_pnputil_enum_drivers(text: &str) -> Result<Vec<DriverPackageRecord>, String> {
    let mut records = Vec::new();
    let mut current: Option<PendingPackage> = None;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            if let Some(pending) = current.take() {
                records.push(pending.finish()?);
            }
            continue;
        }
        if line.eq_ignore_ascii_case("Microsoft PnP Utility") {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            return Err(format!("malformed pnputil line {line:?}"));
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        match key.as_str() {
            "published name" => {
                if let Some(pending) = current.take() {
                    records.push(pending.finish()?);
                }
                current = Some(PendingPackage::new(value));
            }
            "provider name" => {
                if let Some(pending) = current.as_mut() {
                    pending.provider = Some(value.to_owned());
                }
            }
            "driver version" => {
                if let Some(pending) = current.as_mut() {
                    let (version, date) = split_version_and_date(value);
                    pending.driver_version = Some(version);
                    pending.date = date;
                }
            }
            "signer name" => {
                if let Some(pending) = current.as_mut() {
                    pending.signer = Some(value.to_owned());
                }
            }
            _ => {}
        }
    }
    if let Some(pending) = current.take() {
        records.push(pending.finish()?);
    }
    if records.is_empty() {
        return Err("no Published Name entries found in pnputil /enum-drivers text".to_owned());
    }
    records.sort_by(|left, right| left.published_name.cmp(&right.published_name));
    for window in records.windows(2) {
        if window[0].published_name == window[1].published_name {
            return Err(format!(
                "duplicate Published Name {} in pnputil text",
                window[0].published_name
            ));
        }
    }
    Ok(records)
}

#[cfg(test)]
#[path = "driver_packages_tests.rs"]
mod tests;
