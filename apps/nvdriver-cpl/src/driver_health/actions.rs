//! Ordered, guidance-only recovery actions (never executed here).

use super::assessment::{push_action, HealthState, SafeAction};
use super::inputs::HealthInputs;
use super::problem_code::ProblemClass;
use super::types::{DisplayProvider, IdentityMapping};

pub(crate) fn build_actions(
    inputs: &HealthInputs,
    state: HealthState,
    problem_class: Option<ProblemClass>,
    safe_mode: bool,
    provider_present: bool,
) -> Vec<SafeAction> {
    let mut actions = Vec::new();
    let basic_display_guidance = safe_mode
        || state == HealthState::BasicDisplayFallback
        || inputs.display_provider == Some(DisplayProvider::MicrosoftBasicDisplay);

    if safe_mode {
        push_action(
            &mut actions,
            SafeAction::guidance(
                "safe_mode_do_not_debug",
                "Do not debug the KMD in safe mode",
                "Windows safe mode loads only trusted drivers including Microsoft Basic Display Driver. Our demand-start KMD is not expected to run in safe mode; recovery there is disable/uninstall/reinstall, never debugging the driver in safe mode.",
                None,
            ),
        );
        push_action(
            &mut actions,
            SafeAction::guidance(
                "safe_mode_exit_manually",
                "Return to normal Windows manually",
                "Return to normal Windows before reinstalling the driver. This panel will not reboot the host and will not change bcdedit, Secure Boot, or test-signing.",
                None,
            ),
        );
    }

    if basic_display_guidance {
        push_action(
            &mut actions,
            SafeAction::guidance(
                "basic_display_recovery",
                "Recover from BasicDisplay fallback",
                "Microsoft Basic Display Driver is the safe-mode/setup fallback when the IHV driver is absent, broken, or disabled. Export diagnostics first, then use Device Manager or an elevated prompt manually. This panel never executes these commands.",
                None,
            ),
        );
        push_action(
            &mut actions,
            SafeAction::guidance(
                "rollback_guidance",
                "Check Device Manager Roll Back Driver",
                "Rollback is available only when Windows designated a backup after a successful install and a functioning device; an older package in the Driver Store is not sufficient.",
                None,
            ),
        );
        push_action(
            &mut actions,
            SafeAction::guidance(
                "disable_device",
                "Disable the NVIDIA device (manual, elevated)",
                "Run manually only if you intend to stop the device; this is guidance, not an action taken by the panel.",
                Some("pnputil /disable-device <device-instance-id>"),
            ),
        );
        push_action(
            &mut actions,
            SafeAction::guidance(
                "delete_driver_package",
                "Delete the driver package (manual, elevated)",
                "Device uninstall alone leaves the package in the Driver Store; deleting the package explicitly is the documented way to prevent PnP from reinstalling it. Verify the oem-number first.",
                Some("pnputil /delete-driver <oem-number>.inf /uninstall"),
            ),
        );
        push_action(
            &mut actions,
            SafeAction::guidance(
                "scan_devices",
                "Scan for hardware changes (manual, elevated)",
                "Use this after removing the package to let Windows enumerate the device again.",
                Some("pnputil /scan-devices"),
            ),
        );
        push_action(
            &mut actions,
            SafeAction::guidance(
                "reinstall_driver_package",
                "Reinstall the signed driver package (manual, elevated)",
                "Install from the package directory with a properly signed INF. Keep test-signing/signing changes in a disposable VM, never a host workaround.",
                Some("pnputil /add-driver <package>.inf /install"),
            ),
        );
        push_action(
            &mut actions,
            SafeAction::guidance(
                "enable_or_restart_device",
                "Enable or restart the device (manual, elevated)",
                "After installation, enable the device or restart it if it was disabled.",
                Some("pnputil /enable-device <device-instance-id>"),
            ),
        );
    }

    match problem_class {
        Some(ProblemClass::Disabled) => {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "enable_device",
                    "Enable the disabled device (manual)",
                    "Device Manager or an elevated pnputil command can re-enable it after you confirm why it was disabled.",
                    Some("pnputil /enable-device <device-instance-id>"),
                ),
            );
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "restart_device",
                    "Restart the device if enabling is insufficient (manual)",
                    "Use only after confirming the device node is the NVIDIA adapter.",
                    Some("pnputil /restart-device <device-instance-id>"),
                ),
            );
        }
        Some(ProblemClass::RebootRequired) => {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "restart_windows_manually",
                    "Restart Windows manually",
                    "CM_PROB_NEED_RESTART requires a manual restart; save work and restart when ready. This panel never reboots the host.",
                    None,
                ),
            );
        }
        Some(ProblemClass::StartFailed) => {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "collect_start_failure_evidence",
                    "Collect diagnostics before retrying",
                    "Export the diagnostics bundle and optional klog excerpt so the start failure has evidence. Do not retry blindly or bypass signing.",
                    None,
                ),
            );
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "reinstall_after_rollback",
                    "Roll back or reinstall the signed package",
                    "Use Device Manager Roll Back Driver when Windows designated a backup, otherwise uninstall and reinstall the signed package as a manual step.",
                    Some("pnputil /add-driver <package>.inf /install"),
                ),
            );
        }
        Some(ProblemClass::LoadBlocked) => {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "signed_package_required",
                    "Use a properly signed driver package",
                    "A blocked or unsigned driver cannot be bypassed from this panel. Do not modify bcdedit, Secure Boot, or test-signing on a host; use a disposable VM with test-signing only for development.",
                    None,
                ),
            );
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "reinstall_signed_package",
                    "Reinstall the signed package manually",
                    "Replace the package with a correctly signed build and reinstall it from an elevated prompt.",
                    Some("pnputil /add-driver <package>.inf /install"),
                ),
            );
        }
        Some(ProblemClass::ReinstallRequired) => {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "reinstall_required",
                    "Reinstall the driver package (manual)",
                    "The device has no valid/complete driver configuration. Reinstall from the signed package and scan for hardware changes.",
                    Some("pnputil /add-driver <package>.inf /install"),
                ),
            );
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "scan_after_reinstall",
                    "Scan for hardware changes (manual)",
                    "Let Windows bind the reinstalled package to the device.",
                    Some("pnputil /scan-devices"),
                ),
            );
        }
        Some(ProblemClass::NotPresent) => {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "check_device_presence",
                    "Check hardware presence and BIOS settings",
                    "The device is absent, phantom, or missing from the BIOS table. Check the physical seat/power and firmware settings manually; this panel cannot fix hardware presence.",
                    None,
                ),
            );
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "scan_devices",
                    "Scan for hardware changes (manual)",
                    "Use after confirming the GPU is present and powered.",
                    Some("pnputil /scan-devices"),
                ),
            );
        }
        Some(ProblemClass::ResourceConflict) => {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "inspect_resource_conflict",
                    "Inspect the Device Manager resource conflict",
                    "Resolve conflicting resources or firmware/BIOS assignments manually. Do not force a PCI bus reset on a shared GPU.",
                    None,
                ),
            );
        }
        Some(ProblemClass::PendingOrTransient) => {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "wait_or_restart_manually",
                    "Let the pending operation finish or restart manually",
                    "The problem code is pending/transient (for example held for eject, waiting on dependency, or device reset). Finish or cancel the operation in Windows and retry manually.",
                    None,
                ),
            );
        }
        Some(ProblemClass::InvalidOrRegistry) => {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "inspect_registry_or_device_record",
                    "Inspect the device record and reinstall if needed",
                    "The problem code indicates invalid data or a registry/driver service key issue. Use Device Manager or a clean reinstall; do not hand-edit driver registry keys.",
                    Some("pnputil /add-driver <package>.inf /install"),
                ),
            );
        }
        Some(ProblemClass::Unknown) => {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "unknown_problem_code",
                    "Unknown problem code: do not guess",
                    "The numeric code is preserved but has no verified public CM_PROB name in this model. Inspect Device Manager and the SetupAPI problem status; collect diagnostics before changing anything.",
                    None,
                ),
            );
        }
        Some(ProblemClass::OtherKnown) => {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "inspect_known_problem",
                    "Inspect the reported device problem",
                    "The public problem code is known but not automatically actionable. Check Device Manager and export diagnostics before making manual changes.",
                    None,
                ),
            );
        }
        Some(ProblemClass::None) | None => {}
    }

    push_state_actions(
        &mut actions,
        inputs,
        state,
        safe_mode,
        provider_present,
        basic_display_guidance,
    );

    actions
}

/// Append state-specific guidance after the safe-mode/problem-class actions.
fn push_state_actions(
    actions: &mut Vec<SafeAction>,
    inputs: &HealthInputs,
    state: HealthState,
    safe_mode: bool,
    provider_present: bool,
    basic_display_guidance: bool,
) {
    if state == HealthState::DriverActive {
        if matches!(inputs.display_provider, Some(DisplayProvider::OurDriver))
            && inputs.identity_mapping != IdentityMapping::VerifiedSameAdapter
        {
            push_action(
                actions,
                SafeAction::guidance(
                    "display_attribution_unknown",
                    "Active display-path attribution is UNKNOWN",
                    "The injected driver record says active, but the CCD LUID to NvAdmin adapter ID mapping is unverified. This cannot prove our KMD is driving the panel or that Tier-1 scanout is not dark; check Display/Scanout Status and VM evidence instead of assuming.",
                    None,
                ),
            );
        } else {
            push_action(
                actions,
                SafeAction::guidance(
                    "verify_scanout_evidence",
                    "Verify display path separately from driver status",
                    "Driver status is based on injected inputs, not physical hardware verification. Scanout/pixel delivery still requires separate display and VM evidence.",
                    None,
                ),
            );
        }
    }

    if matches!(state, HealthState::ServiceNotRunning) {
        push_action(
            actions,
            SafeAction::guidance(
                "check_service_state",
                "Check why the driver service is stopped",
                "Inspect the service state and Device Manager; restart the device manually only after collecting diagnostics.",
                Some("pnputil /restart-device <device-instance-id>"),
            ),
        );
    }

    if matches!(state, HealthState::AdapterBackendUnavailable) {
        push_action(
            actions,
            SafeAction::guidance(
                "backend_unavailable",
                "Read-only backend/adapter is unavailable",
                "The driver record may look installed, but the read-only admin device or adapter enumeration is unavailable. This is not proof that display scanout is dark; inspect Device Manager and re-run diagnostics.",
                None,
            ),
        );
    }

    if matches!(state, HealthState::DriverNotInstalled) {
        push_action(
            actions,
            SafeAction::guidance(
                "driver_not_installed",
                "Install the driver package manually",
                "No driver provider/service is reported. Install a properly signed package from an elevated prompt if the hardware is present.",
                Some("pnputil /add-driver <package>.inf /install"),
            ),
        );
    }

    if state != HealthState::Unknown
        && state != HealthState::DriverActive
        && !safe_mode
        && (!provider_present && state == HealthState::DriverNotInstalled || basic_display_guidance)
    {
        push_action(
            actions,
            SafeAction::guidance(
                "export_diagnostics",
                "Export the redacted diagnostics bundle",
                "Collect driver health, device problem code, and source labels before and after manual recovery. The bundle is never uploaded automatically.",
                None,
            ),
        );
    }

    if state == HealthState::Unknown {
        push_action(
            actions,
            SafeAction::guidance(
                "collect_health_inputs",
                "Collect the missing health inputs",
                "Some injected inputs are unavailable or contradictory. Read device problem code/provider/version (SetupAPI or CM_Get_DevNode_Status), service state, safe-boot state, and backend/adapter presence, then reassess.",
                None,
            ),
        );
    }
}
