use super::inventory::{rollback_available, DriverPackageRecord};
use super::parse::parse_pnputil_enum_drivers;
use crate::backend::{BackendError, GpuControlBackend};
use crate::driver_health::{DisplayProvider, HealthAssessment, SafeBootMode};

/// A dry-run command plan. No process is spawned by this crate.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DryRunPlan {
    pub argv: Vec<String>,
    pub explanation: Vec<String>,
    pub requires_elevation: bool,
    pub blocked_reasons: Vec<String>,
}

impl DryRunPlan {
    pub(super) fn new(argv: Vec<String>, requires_elevation: bool) -> Self {
        Self {
            argv,
            explanation: Vec::new(),
            requires_elevation,
            blocked_reasons: Vec::new(),
        }
    }

    pub(super) fn base_elevation_note(&mut self) {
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

pub(super) fn push_unique(target: &mut Vec<String>, value: &str) {
    if !target.iter().any(|existing| existing == value) {
        target.push(value.to_owned());
    }
}

pub(super) fn validate_published_name(plan: &mut DryRunPlan, published_name: &str) {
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
    plan.explanation
        .retain(|line| !line.contains("not compared"));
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
    } else if matches!(assessment.safe_boot, None | Some(SafeBootMode::Unknown)) {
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
            "driver-store enumeration unavailable (live SetupAPI read is not wired)".to_owned(),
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
                "driver-store enumeration unavailable (live SetupAPI read is not wired)".to_owned(),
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
        "../../tests/fixtures/pnputil_enum_drivers.txt"
    ))
    .unwrap_or_default();
    for package in &mut packages {
        if package.published_name == "oem43.inf" {
            package.is_loaded = true;
        }
    }
    packages
}
