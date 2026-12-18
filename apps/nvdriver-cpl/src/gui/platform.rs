use super::GuiState;

#[cfg(windows)]
pub fn run_native(mut state: GuiState) -> Result<(), String> {
    super::win32::run(&mut state)
}

#[cfg(not(windows))]
pub fn run_native(_state: GuiState) -> Result<(), String> {
    Err("the native Win32 GUI is available only on Windows".to_owned())
}
