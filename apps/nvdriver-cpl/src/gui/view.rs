use super::state::GuiState;

pub(super) fn klog_excerpt(bytes: &[u8]) -> Vec<String> {
    let mut lines = String::from_utf8_lossy(bytes)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .rev()
        .take(8)
        .map(|line| line.chars().take(240).collect::<String>())
        .collect::<Vec<_>>();
    lines.reverse();
    lines
}

pub(super) fn os_mode_choices(
    catalog: &crate::display_modes::DisplayModeCatalog,
) -> Vec<(String, crate::display_modes::DisplayModeRecord)> {
    catalog
        .adapters
        .iter()
        .filter(|adapter| adapter.attached)
        .flat_map(|adapter| {
            adapter
                .monitors
                .iter()
                .filter(|monitor| monitor.attached)
                .flat_map(move |monitor| {
                    monitor
                        .modes
                        .iter()
                        .cloned()
                        .map(move |mode| (adapter.device_name.clone(), mode))
                })
        })
        .collect()
}

pub(super) fn profile_default(key: &str) -> &'static str {
    crate::profiles::SETTING_DEFAULTS
        .iter()
        .find_map(|(candidate, value)| (*candidate == key).then_some(*value))
        .unwrap_or("NO DEFAULT")
}

pub(super) fn os_resolutions(
    catalog: &crate::display_modes::DisplayModeCatalog,
) -> Vec<(u32, u32)> {
    let mut resolutions = Vec::new();
    for (_, mode) in os_mode_choices(catalog) {
        if !resolutions.contains(&(mode.width, mode.height)) {
            resolutions.push((mode.width, mode.height));
        }
    }
    resolutions
}

pub(super) fn sync_mode_indices(
    state: &mut GuiState,
    catalog: &crate::display_modes::DisplayModeCatalog,
) {
    let choices = os_mode_choices(catalog);
    let Some((_, selected)) = choices.get(state.selected_display_mode_index) else {
        return;
    };
    state.selected_display_resolution_index = os_resolutions(catalog)
        .iter()
        .position(|value| *value == (selected.width, selected.height))
        .unwrap_or(0);
    let resolutions = os_resolutions(catalog);
    let Some(resolution) = resolutions.get(state.selected_display_resolution_index) else {
        return;
    };
    state.selected_display_refresh_index = choices
        .iter()
        .filter(|(_, mode)| (mode.width, mode.height) == *resolution)
        .position(|(_, mode)| mode == selected)
        .unwrap_or(0);
}

pub(super) fn monotonic_seconds() -> u64 {
    static PROCESS_START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    PROCESS_START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs()
}
