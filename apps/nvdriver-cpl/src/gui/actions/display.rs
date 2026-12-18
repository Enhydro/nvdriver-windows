use super::super::{os_mode_choices, os_resolutions, sync_mode_indices, GuiState};

impl GuiState {
    pub fn cycle_os_display_mode(&mut self) -> Result<(), String> {
        let count = self
            .os_display_modes
            .as_ref()
            .map(os_mode_choices)
            .unwrap_or_default()
            .len();
        if count == 0 {
            return Err("Windows has not reported any selectable display modes".to_owned());
        }
        self.selected_display_mode_index = (self.selected_display_mode_index + 1) % count;
        if let Some(catalog) = self.os_display_modes.clone() {
            sync_mode_indices(self, &catalog);
        }
        self.status = format!(
            "Selected OS mode {} of {count}",
            self.selected_display_mode_index + 1
        );
        Ok(())
    }

    pub fn select_os_display_resolution(&mut self, index: usize) -> Result<(), String> {
        let catalog = self
            .os_display_modes
            .as_ref()
            .ok_or("Windows display mode list is unavailable")?;
        let values = os_resolutions(catalog);
        let (width, height) = *values
            .get(index)
            .ok_or("resolution selection is outside the OS-reported list")?;
        let mode = os_mode_choices(catalog)
            .into_iter()
            .find(|(_, mode)| mode.width == width && mode.height == height)
            .ok_or("resolution has no OS-reported modes")?;
        self.selected_display_resolution_index = index;
        self.selected_display_mode_index = os_mode_choices(catalog)
            .iter()
            .position(|choice| *choice == mode)
            .ok_or("selected mode disappeared from the current catalog")?;
        self.selected_display_refresh_index = 0;
        Ok(())
    }

    pub fn select_os_display_refresh(&mut self, index: usize) -> Result<(), String> {
        let catalog = self
            .os_display_modes
            .as_ref()
            .ok_or("Windows display mode list is unavailable")?;
        let Some((width, height)) = os_resolutions(catalog)
            .get(self.selected_display_resolution_index)
            .copied()
        else {
            return Err("selected resolution is unavailable".to_owned());
        };
        let choices = os_mode_choices(catalog);
        let selected = choices
            .iter()
            .enumerate()
            .filter(|(_, (_, mode))| mode.width == width && mode.height == height)
            .nth(index)
            .map(|(full_index, _)| full_index)
            .ok_or("refresh rate is outside the OS-reported list")?;
        self.selected_display_mode_index = selected;
        self.selected_display_refresh_index = index;
        Ok(())
    }

    pub fn begin_os_display_mode_apply<B: crate::display_modes::DisplayModeApplyBackend>(
        &mut self,
        now_seconds: u64,
        backend: &mut B,
    ) -> Result<(), String> {
        let catalog = self
            .os_display_modes
            .as_ref()
            .ok_or("Windows display mode list is unavailable")?;
        let (device, mode) = os_mode_choices(catalog)
            .get(self.selected_display_mode_index)
            .cloned()
            .ok_or("selected OS display mode is unavailable")?;
        self.display_mode_apply
            .begin(catalog, &device, &mode, now_seconds, backend)?;
        self.status = self.display_mode_apply.status.clone();
        Ok(())
    }

    pub fn confirm_os_display_mode(&mut self) -> Result<(), String> {
        self.display_mode_apply.confirm()?;
        self.status = self.display_mode_apply.status.clone();
        Ok(())
    }

    pub fn revert_os_display_mode<B: crate::display_modes::DisplayModeApplyBackend>(
        &mut self,
        backend: &mut B,
    ) -> Result<(), String> {
        self.display_mode_apply.revert(backend)?;
        self.status = self.display_mode_apply.status.clone();
        Ok(())
    }

    pub fn poll_os_display_revert<B: crate::display_modes::DisplayModeApplyBackend>(
        &mut self,
        now_seconds: u64,
        backend: &mut B,
    ) -> Result<bool, String> {
        let reverted = self.display_mode_apply.poll_timeout(now_seconds, backend)?;
        if reverted {
            self.status = self.display_mode_apply.status.clone();
        }
        Ok(reverted)
    }

    #[cfg(windows)]
    pub(in crate::gui) fn poll_display_mode_query(&mut self) -> bool {
        match self.display_mode_query.take() {
            Some(Ok(catalog)) => {
                self.os_display_modes = Some(catalog);
                self.selected_display_mode_index = 0;
                self.selected_display_resolution_index = 0;
                self.selected_display_refresh_index = 0;
                self.status = "OS display mode list refreshed".to_owned();
                true
            }
            Some(Err(error)) => {
                self.os_display_modes = None;
                self.status = format!("Display mode enumeration unavailable: {error}");
                true
            }
            None => false,
        }
    }
}
