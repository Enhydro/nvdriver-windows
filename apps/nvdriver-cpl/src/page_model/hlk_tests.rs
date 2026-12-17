use super::*;
use crate::hlk_preflight::PreflightInputs;

#[test]
fn hlk_page_defaults_to_not_run_and_carries_playlist_and_unavailable_import() {
    let inputs = PreflightInputs::default();
    let page = hlk_page(&inputs, true);
    assert_eq!(page.title, "HLK Preflight");
    assert!(page.is_honest_backing());
    assert_eq!(
        page.row("HLK playlist").map(|row| row.text()),
        Some("HLK playlist: UNKNOWN (read from HLK Studio)".to_owned())
    );
    for row in [
        "C1 Version gate (System.Client.Graphics.WDDM)",
        "C12 Submission hygiene",
    ] {
        let text = page.row(row).unwrap().text();
        assert!(text.contains("NOT RUN"));
    }
    assert!(page
        .row("HLK package import (.hlkx)")
        .unwrap()
        .text()
        .contains("refuses unknown formats"));
    let lines = page.render_lines(true).join("\n");
    assert!(!lines.to_ascii_lowercase().contains("certified"));
    assert!(!lines.to_ascii_lowercase().contains("whql passed"));

    let fixture = PreflightInputs {
        inf_hygiene: Some("INF hygiene: ok".to_owned()),
        pe_gate: Some("PE gate: ok".to_owned()),
        driver_ver_stamped: Some(true),
        catalog_present: Some(true),
        signature_status: Some("valid".to_owned()),
        playlist: Some("Graphics.Adapter".to_owned()),
    };
    let page = hlk_page(&fixture, true);
    assert!(page.is_honest_backing());
    assert_eq!(
        page.row("HLK playlist").map(|row| row.text()),
        Some("HLK playlist: Graphics.Adapter".to_owned())
    );
    assert!(page
        .row("C12 Submission hygiene")
        .unwrap()
        .text()
        .contains("EVIDENCE PRESENT"));
    let page = hlk_page(&PreflightInputs::default(), false);
    assert!(page.is_honest_backing());
}
