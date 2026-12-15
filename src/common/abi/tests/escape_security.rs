//! F1 regression tests for `docs/ESCAPE_SECURITY_REVIEW.md`.
//!
//! The pointer-list parsers shared by the admin and escape paths must
//! reject `(count, ptr)` pairs whose byte range crosses the canonical
//! user-space ceiling, not merely `ptr != 0`. Ignored until F1 lands.

use nv_win_abi::escape_params::{
    parse_bus_get_info_params, parse_clk_get_info_params, parse_gr_get_info_params,
};

fn list_params(count: u32, ptr: u64) -> [u8; 16] {
    let mut buf = [0u8; 16];
    buf[0x00..0x04].copy_from_slice(&count.to_le_bytes());
    buf[0x08..0x10].copy_from_slice(&ptr.to_le_bytes());
    buf
}

fn clk_params(count: u32, ptr: u64) -> [u8; 16] {
    let mut buf = [0u8; 16];
    buf[0x04..0x08].copy_from_slice(&count.to_le_bytes());
    buf[0x08..0x10].copy_from_slice(&ptr.to_le_bytes());
    buf
}

/// F1: 64 GR entries (512 bytes) at `0x0000_7fff_fffe_ff00` end at
/// `0x0000_7fff_ffff_0100`, past the `0x0000_7fff_ffff_0000` ceiling,
/// and 32 CLK entries (896 bytes) at the same start cross it as well.
#[test]
#[ignore = "F1"]
fn f1_pointer_list_parsers_reject_ceiling_crossing_ranges() {
    let ptr = 0x0000_7fff_fffe_ff00u64;
    assert!(parse_gr_get_info_params(&list_params(64, ptr)).is_none());
    assert!(parse_bus_get_info_params(&list_params(52, ptr)).is_none());
    assert!(parse_clk_get_info_params(&clk_params(32, ptr)).is_none());
}
