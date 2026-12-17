use super::*;
use crate::profiles::ProfileSet;

#[test]
fn profiles_page_lists_picker_rows_or_explicitly_marks_picker_unavailable() {
    let profiles = ProfileSet::default();
    let rows = crate::app_picker::picker_rows(
        &crate::app_picker::mock_processes(),
        &profiles,
    );
    let page = profiles_page(ProfilesPageInput {
        profiles: &profiles,
        scope: ProfileScope::Application,
        selected_app: None,
        selected_setting: None,
        effective: None,
        selected_adapter_id: Some(0x600),
        picker_rows: &rows,
        mock: true,
    });
    assert!(page.is_honest_backing());
    let row = page
        .row("Add from running apps: ExampleGame.EXE (Example Game)")
        .expect("picker row present");
    assert!(row.text().contains("app_key=examplegame.exe"));
    assert!(row.text().contains("[not attached]"));
    assert!(row.text().contains("no registry write"));
    assert!(page
        .render_lines(true)
        .iter()
        .any(|line| line.contains("not available in this build")));
    let page = profiles_page(ProfilesPageInput {
        profiles: &profiles,
        scope: ProfileScope::Global,
        selected_app: None,
        selected_setting: None,
        effective: None,
        selected_adapter_id: None,
        picker_rows: &[],
        mock: false,
    });
    assert!(page.is_honest_backing());
    assert!(page
        .row("Add from running apps")
        .is_some_and(|row| row.text().contains("process picker unavailable")));
}
