use super::*;

const DRIVER_USAGE: &str = "usage: driver health [--scenario NAME] [--problem-code CODE] [--safe-boot normal|minimal|network|unknown] [--display-provider our_driver|basic|unknown|other:NAME] [--service-state running|stopped|disabled|absent|unknown] [--device-instance-id ID] [--json] | driver list [--json] | driver plan install|rollback|delete|disable <name-or-instance-id> [--health-scenario NAME] [--json]";

pub(super) fn driver_command(
    args: &[String],
    backend: &mut dyn GpuControlBackend,
    json: bool,
) -> Result<String, String> {
    match args.first().map(String::as_str) {
        Some("health") => driver_health_command(&args[1..], backend, json),
        Some("list") => driver_list_command(&args[1..], backend, json),
        Some("plan") => driver_plan_command(&args[1..], backend, json),
        _ => Err(DRIVER_USAGE.to_owned()),
    }
}

pub(super) fn driver_health_command(
    args: &[String],
    backend: &mut dyn GpuControlBackend,
    json: bool,
) -> Result<String, String> {
    if !backend.is_mock() {
        return Err(
            "driver health is available only with the mock backend (--mock); live SetupAPI/SCM/safe-boot reads are not wired"
                .to_owned(),
        );
    }
    let mut scenario = "healthy".to_owned();
    let mut problem_override = None;
    let mut safe_boot_override = None;
    let mut display_override = None;
    let mut service_override = None;
    let mut device_instance_override = None;
    let mut index = 0usize;
    while let Some(argument) = args.get(index) {
        match argument.as_str() {
            "--scenario" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--scenario requires a name".to_owned())?;
                scenario = value.clone();
                index += 2;
            }
            "--problem-code" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--problem-code requires a code".to_owned())?;
                problem_override = Some(crate::driver_health::parse_problem_code(value)?);
                index += 2;
            }
            "--safe-boot" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--safe-boot requires a mode".to_owned())?;
                safe_boot_override = Some(crate::driver_health::SafeBootMode::parse(value)?);
                index += 2;
            }
            "--display-provider" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--display-provider requires a value".to_owned())?;
                display_override = Some(crate::driver_health::DisplayProvider::parse(value)?);
                index += 2;
            }
            "--service-state" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--service-state requires a state".to_owned())?;
                service_override = Some(crate::driver_health::ServiceState::parse(value)?);
                index += 2;
            }
            "--device-instance-id" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--device-instance-id requires a value".to_owned())?;
                device_instance_override = Some(value.clone());
                index += 2;
            }
            other => return Err(format!("unexpected driver health option {other:?}")),
        }
    }
    let mut inputs = crate::driver_health::HealthInputs::mock_scenario(&scenario)?;
    if let Some(value) = problem_override {
        inputs.problem_code = Some(value);
    }
    if let Some(value) = safe_boot_override {
        inputs.safe_boot = Some(value);
    }
    if let Some(value) = display_override {
        inputs.display_provider = Some(value);
    }
    if let Some(value) = service_override {
        inputs.service_state = Some(value);
    }
    if let Some(value) = device_instance_override {
        inputs.device_instance_id = Some(value);
    }
    // Presence fields are injected inputs; reconcile only missing values from
    // this read-only adapter enumeration so the mock backend is actually queried.
    match backend.enumerate_adapters() {
        Ok(adapters) => {
            if inputs.backend_present.is_none() {
                inputs.backend_present = Some(true);
            }
            if inputs.adapter_present.is_none() {
                inputs.adapter_present = Some(!adapters.is_empty());
            }
        }
        Err(_) => {
            if inputs.backend_present.is_none() {
                inputs.backend_present = Some(false);
            }
            if inputs.adapter_present.is_none() {
                inputs.adapter_present = Some(false);
            }
        }
    }
    let assessment = inputs.assess();
    if json {
        Ok(crate::json::driver_health(&assessment))
    } else {
        Ok(assessment.lines().join("\n") + "\n")
    }
}

pub(super) fn driver_inventory(
    backend: &mut dyn GpuControlBackend,
) -> Result<Vec<crate::driver_packages::DriverPackageRecord>, String> {
    if !backend.is_mock() {
        return Err(
            "driver inventory is available only with the mock backend (--mock); live SetupAPI driver-store enumeration is not wired"
                .to_owned(),
        );
    }
    crate::driver_packages::DriverPackageSource::list_packages(backend)
        .map_err(|error| error.to_string())
}

pub(super) fn driver_list_command(
    args: &[String],
    backend: &mut dyn GpuControlBackend,
    json: bool,
) -> Result<String, String> {
    if !args.is_empty() {
        return Err("usage: driver list [--json]".to_owned());
    }
    let packages = driver_inventory(backend)?;
    if json {
        return Ok(crate::json::driver_packages(
            &packages,
            if backend.is_mock() {
                "mock"
            } else {
                "backend_query"
            },
        ));
    }
    let mut output = format!(
        "Driver Store inventory (source: {}; read-only; no package was changed)\n",
        if backend.is_mock() {
            "mock fixture"
        } else {
            "backend query"
        }
    );
    if packages.is_empty() {
        output.push_str("No driver packages returned.\n");
        return Ok(output);
    }
    for package in packages {
        let state = match (package.is_loaded, package.is_staged) {
            (true, true) => "loaded+staged",
            (true, false) => "loaded",
            (false, true) => "staged-only",
            (false, false) => "not-staged",
        };
        output.push_str(&format!(
            "  {} [{}]: provider={} version={} date={} signer={} rank={}\n",
            package.published_name,
            state,
            package.provider,
            package.driver_version,
            package.date.as_deref().unwrap_or("unknown"),
            package.signer.as_deref().unwrap_or("unknown"),
            package
                .rank
                .map_or_else(|| "unknown".to_owned(), |rank| rank.to_string()),
        ));
    }
    Ok(output)
}

pub(super) fn driver_plan_command(
    args: &[String],
    backend: &mut dyn GpuControlBackend,
    json: bool,
) -> Result<String, String> {
    const USAGE: &str = "usage: driver plan install|rollback|delete|disable <published-name|device-instance-id> [--health-scenario NAME] [--json]";
    let action = args.first().map(String::as_str).ok_or(USAGE)?;
    let target = args.get(1).ok_or(USAGE)?;
    let mut scenario = "healthy".to_owned();
    let mut index = 2usize;
    while let Some(argument) = args.get(index) {
        if argument == "--health-scenario" {
            scenario = args
                .get(index + 1)
                .ok_or_else(|| "--health-scenario requires a name".to_owned())?
                .clone();
            index += 2;
        } else {
            return Err(format!("unexpected driver plan option {argument:?}"));
        }
    }
    if !backend.is_mock() {
        return Err(
            "driver plan is available only with the mock backend (--mock); live SetupAPI driver-store access and elevation checks are not wired"
                .to_owned(),
        );
    }
    let mut plan = match action {
        "install" => {
            let packages = driver_inventory(backend)?;
            let package = packages
                .iter()
                .find(|package| package.published_name == *target)
                .ok_or_else(|| {
                    format!(
                        "unknown published name {target:?}; run driver list to inspect inventory"
                    )
                })?;
            crate::driver_packages::plan_install_with_inventory(package, &packages)
        }
        "rollback" => {
            let packages = driver_inventory(backend)?;
            let package = packages
                .iter()
                .find(|package| package.published_name == *target)
                .ok_or_else(|| {
                    format!(
                        "unknown published name {target:?}; run driver list to inspect inventory"
                    )
                })?;
            crate::driver_packages::plan_rollback(package)
        }
        "delete" => {
            let packages = driver_inventory(backend)?;
            let package = packages
                .iter()
                .find(|package| package.published_name == *target)
                .ok_or_else(|| {
                    format!(
                        "unknown published name {target:?}; run driver list to inspect inventory"
                    )
                })?;
            crate::driver_packages::plan_delete(package)
        }
        "disable" => crate::driver_packages::plan_disable_device(target),
        other => {
            return Err(format!(
                "unknown driver plan action {other:?}; expected install|rollback|delete|disable"
            ));
        }
    };
    let health = crate::driver_health::HealthInputs::mock_scenario(&scenario)?.assess();
    crate::driver_packages::apply_health_gate(&mut plan, &health);
    if json {
        Ok(crate::json::driver_plan(
            action,
            &plan,
            health.source.label(),
        ))
    } else {
        Ok(plan.lines().join("\n") + "\n")
    }
}
