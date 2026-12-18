//! WI-0 gamma/colorimetry honesty refusal pins (C1).
//! `[A]`/`[V]` offline host pins only.

use super::common::*;

#[test]
fn wi0_gamma_refuses_honestly() {
    let gamma_code = body_with_tags(dxgk_rs(), "fn dxgk_ddi_set_target_gamma(");
    assert!(
        gamma_code.contains("b\"KdNoGam\""),
        "gamma refusal counter missing"
    );
    assert!(
        gamma_code.contains("adapter.is_null()||args.is_null()"),
        "gamma null guard missing: {gamma_code}"
    );
    assert!(
        gamma_code.contains("NtStatus::INVALID_PARAMETER.raw()"),
        "gamma null guard must return INVALID_PARAMETER"
    );
    assert!(
        gamma_code.contains("NtStatus::NOT_SUPPORTED.raw()"),
        "gamma well-formed call must return NOT_SUPPORTED"
    );
    assert!(
        !gamma_code.contains("NtStatus::SUCCESS"),
        "gamma seat must contain no SUCCESS return (mutation to SUCCESS must go RED)"
    );
    let null_at = gamma_code.find("INVALID_PARAMETER").unwrap();
    let record_at = gamma_code.find("KdNoGam").unwrap();
    let not_sup_at = gamma_code.find("NOT_SUPPORTED").unwrap();
    assert!(
        null_at < record_at && record_at < not_sup_at,
        "gamma order must be null-guard -> counter -> NOT_SUPPORTED"
    );
}

#[test]
fn wi0_colorimetry_refuses_honestly() {
    let col_code = body_with_tags(dxgk_rs(), "fn dxgk_ddi_set_target_adjusted_colorimetry(");
    assert!(
        col_code.contains("b\"KdNoCol\""),
        "colorimetry refusal counter missing"
    );
    assert!(
        col_code.contains("adapter.is_null()||adjusted_colorimetry.is_null()"),
        "colorimetry null guard missing: {col_code}"
    );
    assert!(
        col_code.contains("NtStatus::INVALID_PARAMETER.raw()"),
        "colorimetry null guard must return INVALID_PARAMETER"
    );
    assert!(
        col_code.contains("NtStatus::NOT_SUPPORTED.raw()"),
        "colorimetry well-formed call must return NOT_SUPPORTED"
    );
    assert!(
        !col_code.contains("NtStatus::SUCCESS"),
        "colorimetry seat must contain no SUCCESS return (mutation to SUCCESS must go RED)"
    );
    let null_at = col_code.find("INVALID_PARAMETER").unwrap();
    let record_at = col_code.find("KdNoCol").unwrap();
    let not_sup_at = col_code.find("NOT_SUPPORTED").unwrap();
    assert!(
        null_at < record_at && record_at < not_sup_at,
        "colorimetry order must be null-guard -> counter -> NOT_SUPPORTED"
    );
}

#[test]
fn wi0_out_of_scope_neighbors_unchanged() {
    // Neighbor seats explicitly out of WI-0 scope remain untouched bodies.
    let analog = normalized_code(handler_body(
        dxgk_rs(),
        "fn dxgk_ddi_set_target_analog_copy_protection(",
    ));
    assert!(
        analog.contains("NtStatus::SUCCESS.raw()"),
        "analog copy protection seat is excluded from WI-0 (CONTENT OPEN-1/2)"
    );
    let content_type = normalized_code(handler_body(
        dxgk_rs(),
        "fn dxgk_ddi_set_target_content_type(",
    ));
    assert!(
        content_type.contains("NtStatus::SUCCESS.raw()"),
        "SetTargetContentType is deliberately unchanged by WI-0"
    );
}
