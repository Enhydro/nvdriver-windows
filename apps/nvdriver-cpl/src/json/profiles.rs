use super::encode::{apps, quote, settings};
use crate::profiles::{ProfileSet, SETTING_SCHEMA};
use std::collections::BTreeMap;

pub fn profile_picker(rows: &[crate::app_picker::PickerRow], source: &str) -> String {
    let items = rows
        .iter()
        .map(|row| {
            format!(
                "{{\"pid\":{},\"app_key\":{},\"display_name\":{},\"already_attached\":{}}}",
                row.pid,
                quote(&row.app_key),
                quote(&row.display_name),
                row.already_attached
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"command\":\"profiles\",\"action\":\"pick\",\"ok\":true,\"source\":{},\"rows\":[{}]}}\n",
        quote(source),
        items
    )
}

pub fn profiles(profile: &ProfileSet, action: &str, other: Option<&ProfileSet>) -> String {
    let schema = if action == "schema" {
        format!(
            "[{}]",
            SETTING_SCHEMA
                .iter()
                .map(|(key, rules)| format!(
                    "{{\"key\":{},\"rules\":{}}}",
                    quote(key),
                    quote(rules)
                ))
                .collect::<Vec<_>>()
                .join(",")
        )
    } else {
        "[]".to_owned()
    };
    let diffs = other.map_or_else(
        || "[]".to_owned(),
        |other| profile_diff_json(other, profile),
    );
    format!("{{\"command\":\"profiles\",\"ok\":true,\"action\":{},\"global\":{},\"applications\":{},\"schema\":{},\"diffs\":{}}}\n", quote(action), settings(&profile.global), apps(&profile.applications), schema, diffs)
}

pub fn effective_profile(
    app: &str,
    values: &BTreeMap<String, crate::profiles::ResolvedSetting>,
) -> String {
    let entries = values
        .iter()
        .map(|(key, setting)| {
            format!(
                "{}:{{\"value\":{},\"origin\":{}}}",
                quote(key),
                quote(&setting.value),
                quote(match setting.origin {
                    crate::profiles::SettingOrigin::Global => "global",
                    crate::profiles::SettingOrigin::Application => "application_override",
                })
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!("{{\"command\":\"profiles\",\"ok\":true,\"action\":\"effective\",\"application\":{},\"settings\":{{{}}}}}\n",quote(app),entries)
}

pub fn profile_apps(applications: &[&str]) -> String {
    format!(
        "{{\"command\":\"profiles\",\"ok\":true,\"action\":\"list-apps\",\"applications\":[{}]}}\n",
        applications
            .iter()
            .map(|app| quote(app))
            .collect::<Vec<_>>()
            .join(",")
    )
}

pub(super) fn profile_diff_json(before: &ProfileSet, after: &ProfileSet) -> String {
    let mut entries = Vec::new();
    diff_scope(&mut entries, "global", &before.global, &after.global);
    let applications = before
        .applications
        .keys()
        .chain(after.applications.keys())
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    for exe in applications {
        let empty = BTreeMap::new();
        diff_scope(
            &mut entries,
            &exe,
            before.applications.get(&exe).unwrap_or(&empty),
            after.applications.get(&exe).unwrap_or(&empty),
        );
    }
    format!("[{}]", entries.join(","))
}

pub(super) fn diff_scope(
    entries: &mut Vec<String>,
    scope: &str,
    before: &BTreeMap<String, String>,
    after: &BTreeMap<String, String>,
) {
    let keys = before
        .keys()
        .chain(after.keys())
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    for key in keys {
        if before.get(&key) != after.get(&key) {
            let prior = before
                .get(&key)
                .map_or_else(|| "null".to_owned(), |v| quote(v));
            let next = after
                .get(&key)
                .map_or_else(|| "null".to_owned(), |v| quote(v));
            entries.push(format!(
                "{{\"scope\":{},\"key\":{},\"before\":{},\"after\":{}}}",
                quote(scope),
                quote(&key),
                prior,
                next
            ));
        }
    }
}
