//! Manage 3D Settings (local profile file only) and Video &
//! Unlocked Features (read-only capability query strings) pages.

use super::{source, PageModel, ProfileScope, QuerySource, RowSource, ViewRow};
use crate::app_picker::PickerRow;
use crate::profiles::{ProfileSet, ResolvedSetting, SETTING_DEFAULTS, SETTING_SCHEMA};
use std::collections::BTreeMap;

pub struct ProfilesPageInput<'a> {
    pub profiles: &'a ProfileSet,
    pub scope: ProfileScope,
    pub selected_app: Option<&'a str>,
    pub selected_setting: Option<(&'a str, &'a str)>,
    pub effective: Option<(&'a str, &'a BTreeMap<String, ResolvedSetting>)>,
    pub selected_adapter_id: Option<u32>,
    pub picker_rows: &'a [PickerRow],
    pub mock: bool,
}

/// Saved global/per-application local profile inventory lines.
fn push_profile_inventory(page: &mut PageModel, input: &ProfilesPageInput<'_>) {
    page.push_detail(
        format!("Global: {} setting(s)", input.profiles.global.len()),
        RowSource::LocalProfile,
    );
    for (key, value) in &input.profiles.global {
        page.push_detail(format!("{key} = {value}"), RowSource::LocalProfile);
    }
    for (exe, settings) in &input.profiles.applications {
        page.push_detail(
            format!("{exe}: {} setting(s)", settings.len()),
            RowSource::LocalProfile,
        );
        for (key, value) in settings {
            page.push_detail(format!("  {key} = {value}"), RowSource::LocalProfile);
        }
    }
    if input.profiles.global.is_empty() && input.profiles.applications.is_empty() {
        page.push_detail("No local profile settings", RowSource::LocalProfile);
    }
}

/// Editing-scope line plus the explicit driver-apply status.
fn push_profile_scope_status(page: &mut PageModel, input: &ProfilesPageInput<'_>) {
    page.push_detail(
        format!(
            "Editing scope: {}",
            match input.scope {
                ProfileScope::Global => "Global".to_owned(),
                ProfileScope::Application => input
                    .selected_app
                    .map_or_else(|| "Application (select an app)".to_owned(), str::to_owned),
            }
        ),
        RowSource::LocalProfile,
    );
    page.push_detail(
        "Driver apply status: NOT SUPPORTED — no verified 3D profile consumer in this build (live apply not available)",
        RowSource::NoLiveQuery("no verified 3D profile consumer in this build"),
    );
}

/// Effective `(value, storage label)` for one schema key in scope.
fn schema_setting_value<'a>(input: &ProfilesPageInput<'a>, key: &str) -> (&'a str, &'static str) {
    let app_value = input
        .selected_app
        .and_then(|app| input.profiles.applications.get(app))
        .and_then(|settings| settings.get(key));
    let global_value = input.profiles.global.get(key);
    match input.scope {
        ProfileScope::Global => global_value.map_or_else(
            || (profile_default(key), "DEFAULT"),
            |value| (value.as_str(), "SAVED GLOBAL"),
        ),
        ProfileScope::Application => app_value.map_or_else(
            || {
                global_value.map_or_else(
                    || (profile_default(key), "DEFAULT / INHERITED"),
                    |value| (value.as_str(), "INHERITED GLOBAL"),
                )
            },
            |value| (value.as_str(), "SAVED APP OVERRIDE"),
        ),
    }
}

/// One line per documented schema setting, labeled saved/default.
fn push_schema_setting_rows(page: &mut PageModel, input: &ProfilesPageInput<'_>) {
    for (key, _) in SETTING_SCHEMA {
        let (value, storage) = schema_setting_value(input, key);
        page.push_detail(
            format!(
                "{key}: {value} [{storage}; NOT AVAILABLE IN DRIVER BUILD — saved locally only]"
            ),
            RowSource::LocalProfile,
        );
    }
}

/// Resolved effective-profile lines for the selected application.
fn push_effective_profile(page: &mut PageModel, input: &ProfilesPageInput<'_>) {
    if let Some((app, values)) = input.effective {
        page.push_detail(
            format!("Effective profile for {app}:"),
            RowSource::LocalProfile,
        );
        for (key, setting) in values {
            page.push_detail(
                format!(
                    "  {key}={} [{}]",
                    setting.value,
                    match setting.origin {
                        crate::profiles::SettingOrigin::Global => "global",
                        crate::profiles::SettingOrigin::Application => "application override",
                    }
                ),
                RowSource::LocalProfile,
            );
        }
    }
}

/// Selected-setting detail plus the local-edit-only notice.
fn push_selected_setting(page: &mut PageModel, input: &ProfilesPageInput<'_>) {
    if let Some((key, rules)) = input.selected_setting {
        page.push_detail(
            format!("Selected setting: {key} ({rules})"),
            RowSource::LocalProfile,
        );
        page.push_detail(
            format!(
                "Selected adapter: {}",
                input.selected_adapter_id.map_or_else(
                    || "unavailable (not available)".to_owned(),
                    |id| format!("{id:#x}")
                )
            ),
            source(input.mock, QuerySource::NvAdminEnumAdapters),
        );
        page.notices.push(
            "Cycle Value or Set Value edits only the selected local profile scope; Save/Reload use the validated profile file. No listed setting is consumed by this driver build."
                .to_owned(),
        );
    }
}

fn push_picker_rows(page: &mut PageModel, input: &ProfilesPageInput<'_>) {
    if input.picker_rows.is_empty() {
        page.rows.push(ViewRow::not_available(
            "Add from running apps",
            RowSource::NoLiveQuery("no live process enumeration in this build"),
            "process picker unavailable (live Toolhelp32 seam not wired)",
        ));
        return;
    }
    for row in input.picker_rows {
        page.rows.push(ViewRow::available(
            format!("Add from running apps: {}", row.display_name),
            format!(
                "pid {} app_key={} [{}]; attaching edits only the local profile file (no driver effect, no registry write)",
                row.pid,
                row.app_key,
                if row.already_attached {
                    "attached"
                } else {
                    "not attached"
                }
            ),
            source(input.mock, QuerySource::ProcessPickerModel),
        ));
    }
}

pub fn profiles_page(input: ProfilesPageInput<'_>) -> PageModel {
    let mut page = PageModel::new("Manage 3D Settings");
    push_profile_inventory(&mut page, &input);
    push_profile_scope_status(&mut page, &input);
    push_picker_rows(&mut page, &input);
    page.push_detail(
        "Windows GPU preference (registry UserGpuPreferences) is not available in this build (not read or written; OPEN-3a).",
        RowSource::NoLiveQuery("OS GPU preference bridge not wired; not available"),
    );
    push_schema_setting_rows(&mut page, &input);
    push_effective_profile(&mut page, &input);
    push_selected_setting(&mut page, &input);
    page
}

pub fn video_unlocks_page(unlocks: &[String], error: Option<&str>, mock: bool) -> PageModel {
    let mut page = PageModel::new("Video & Unlocked Features");
    if unlocks.is_empty() {
        page.rows.push(ViewRow::not_available(
            "Read-only capability/unlock queries",
            source(mock, QuerySource::AdapterCapabilityQueries),
            error.unwrap_or("no NvAdmin adapter selected or no capability query returned data"),
        ));
        return page;
    }
    for line in unlocks {
        page.push_detail(
            line.clone(),
            source(mock, QuerySource::AdapterCapabilityQueries),
        );
    }
    page
}

fn profile_default(key: &str) -> &'static str {
    SETTING_DEFAULTS
        .iter()
        .find_map(|(candidate, value)| (*candidate == key).then_some(*value))
        .unwrap_or("NO DEFAULT")
}

#[cfg(test)]
#[path = "profiles_tests.rs"]
mod tests;
