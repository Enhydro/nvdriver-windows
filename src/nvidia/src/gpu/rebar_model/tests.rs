//! Tests for the pure Resizable BAR decoder (`docs/RESIZABLE_BAR_SPEC.md` step 1), [A]/[V].

use super::*;

const CONFIG_LEN: usize = 0x400;
const TRANSLATED: u64 = 0x100_0000;

fn blank() -> [u8; CONFIG_LEN] {
    [0; CONFIG_LEN]
}

fn put(buf: &mut [u8], offset: usize, value: u32) {
    buf[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn header(id: u32, next: u32) -> u32 {
    id | (next << HEADER_NEXT_SHIFT)
}

fn ctrl(bar_idx: u32, nbars: u32, code: u32) -> u32 {
    bar_idx | (nbars << CTRL_NBARS_SHIFT) | (code << CTRL_BAR_SIZE_SHIFT)
}

fn bitmap_for_codes(codes: &[u32]) -> u32 {
    let mut bitmap = 0u32;
    for &code in codes {
        bitmap |= 1u32 << (code + CAP_SIZES_SHIFT);
    }
    bitmap
}

fn single_bar1_config(bitmap: u32, code: u32) -> [u8; CONFIG_LEN] {
    let mut cfg = blank();
    put(&mut cfg, 0x100, header(0x15, 0));
    put(&mut cfg, 0x104, bitmap);
    put(&mut cfg, 0x108, ctrl(1, 1, code));
    cfg
}

fn present(config: &[u8]) -> RebarInfo {
    decode_bar1_rebar(config).info().expect("expected Present")
}

#[test]
fn present_256mib_code8_bit12() {
    let bitmap = bitmap_for_codes(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 11]);
    assert_eq!(bitmap & (1u32 << 12), 1u32 << 12);
    let cfg = single_bar1_config(bitmap, 8);
    let info = present(&cfg);
    assert!(info.present);
    assert_eq!(info.cap_offset, 0x100);
    assert_eq!(info.entry_index, 0);
    assert_eq!(info.nbars, 1);
    assert_eq!(info.bar_idx, 1);
    assert_eq!(info.sizes_bitmap, bitmap);
    assert_eq!(info.current_code, 8);
    assert_eq!(info.current_bytes, 256 * 1024 * 1024);
    assert_eq!(info.max_bytes, 2 * 1024 * 1024 * 1024);
    assert!(info.supports_size_code(8));
    assert!(!info.supports_size_code(9));
    assert_eq!(
        decode_bar1_rebar(&cfg).bar1_size_or_translated(TRANSLATED),
        info.current_bytes
    );
}

#[test]
fn present_32gib_code15_bit19() {
    let bitmap = bitmap_for_codes(&[8, 15, 19]);
    assert_eq!(bitmap & (1u32 << 19), 1u32 << 19);
    let cfg = single_bar1_config(bitmap, 15);
    let info = present(&cfg);
    assert_eq!(info.current_code, 15);
    assert_eq!(info.current_bytes, 32 * 1024 * 1024 * 1024);
    assert_eq!(info.max_bytes, 512 * 1024 * 1024 * 1024);
}

#[test]
fn vfio_singleton_bitmap_is_present_with_max_eq_current() {
    let cfg = single_bar1_config(bitmap_for_codes(&[15]), 15);
    let info = present(&cfg);
    assert!(info.is_singleton());
    assert_eq!(info.max_bytes, info.current_bytes);
    assert_eq!(info.current_bytes, 32 * 1024 * 1024 * 1024);
}

#[test]
fn two_entries_bar0_skipped_bar1_selected() {
    let mut cfg = blank();
    put(&mut cfg, 0x100, header(0x0001, 0x140));
    put(&mut cfg, 0x140, header(0x15, 0));
    put(&mut cfg, 0x144, bitmap_for_codes(&[8]));
    put(&mut cfg, 0x148, ctrl(0, 2, 8));
    put(&mut cfg, 0x14c, bitmap_for_codes(&[15, 16]));
    put(&mut cfg, 0x150, ctrl(1, 2, 15));
    let info = present(&cfg);
    assert_eq!(info.cap_offset, 0x140);
    assert_eq!(info.entry_index, 1);
    assert_eq!(info.nbars, 2);
    assert_eq!(info.current_bytes, 32 * 1024 * 1024 * 1024);
    assert_eq!(info.max_bytes, 64 * 1024 * 1024 * 1024);
}

#[test]
fn bitmap_with_holes_max_is_highest_set_bit() {
    let cfg = single_bar1_config(bitmap_for_codes(&[0, 8]), 0);
    let info = present(&cfg);
    assert_eq!(info.current_bytes, 1024 * 1024);
    assert_eq!(info.max_bytes, 256 * 1024 * 1024);
    assert!(!info.supports_size_code(1));
    assert!(!info.supports_size_code(28));
}

#[test]
fn absent_all_zero_config_fails_closed_to_translated() {
    let cfg = blank();
    assert_eq!(decode_bar1_rebar(&cfg), RebarDecode::Absent);
    assert_eq!(
        decode_bar1_rebar(&cfg).bar1_size_or_translated(TRANSLATED),
        TRANSLATED
    );
    assert!(!decode_bar1_rebar(&cfg).is_present());
}

#[test]
fn absent_chain_terminates_without_rebar() {
    let mut cfg = blank();
    put(&mut cfg, 0x100, header(0x0001, 0x140));
    put(&mut cfg, 0x140, header(0x0002, 0));
    assert_eq!(decode_bar1_rebar(&cfg), RebarDecode::Absent);
}

#[test]
fn absent_capability_governs_only_bar0() {
    let mut cfg = blank();
    put(&mut cfg, 0x100, header(0x15, 0));
    put(&mut cfg, 0x104, bitmap_for_codes(&[8]));
    put(&mut cfg, 0x108, ctrl(0, 1, 8));
    assert_eq!(decode_bar1_rebar(&cfg), RebarDecode::Absent);
    assert_eq!(
        decode_bar1_rebar(&cfg).bar1_size_or_translated(TRANSLATED),
        TRANSLATED
    );
}

#[test]
fn header_version_and_high_reserved_bits_ignored() {
    let mut cfg = blank();
    put(&mut cfg, 0x100, header(0x15 | (1 << 16), 0));
    put(&mut cfg, 0x104, bitmap_for_codes(&[8]) | 0xF);
    // Bits 14..31 are reserved/ignored; bit 13 is NOT ignored (OPEN Q1).
    put(&mut cfg, 0x108, ctrl(1, 1, 8) | 0xFFFF_C000);
    let info = present(&cfg);
    assert_eq!(info.sizes_bitmap, bitmap_for_codes(&[8]));
    assert_eq!(info.current_bytes, 256 * 1024 * 1024);
}

#[test]
fn bar_size_bit13_set_with_low_code8_is_unknown_not_256mib() {
    // Spec OPEN Q1: BAR_SIZE is 12:8 (Linux/GA100) vs 13:8 (published
    // GH100/GB100 headers). Bit 13 set + low code 8 must fail closed,
    // never truncate to a valid 256 MiB decode.
    let mut cfg = single_bar1_config(bitmap_for_codes(&[8]), 8);
    put(&mut cfg, 0x108, ctrl(1, 1, 8) | (1 << 13));
    let decoded = decode_bar1_rebar(&cfg);
    assert_eq!(decoded, RebarDecode::Unknown(RebarError::BarSizeBit13Set));
    assert!(!decoded.is_present());
    assert_eq!(decoded.info(), None);
    assert_eq!(decoded.bar1_size_or_translated(TRANSLATED), TRANSLATED);
}

#[test]
fn bar_size_bit13_set_with_other_codes_is_unknown() {
    for low_code in [0u32, 1, 4, 8, 10, 13, 15, 27, 31] {
        let mut cfg = single_bar1_config(bitmap_for_codes(&[8]), 8);
        put(&mut cfg, 0x108, ctrl(1, 1, low_code) | (1 << 13));
        assert_eq!(
            decode_bar1_rebar(&cfg),
            RebarDecode::Unknown(RebarError::BarSizeBit13Set),
            "low code {low_code}"
        );
        assert_eq!(
            decode_bar1_rebar(&cfg).bar1_size_or_translated(TRANSLATED),
            TRANSLATED
        );
    }
}

#[test]
fn bar_size_bit13_set_on_non_bar1_entry_fails_closed() {
    // Any capability control dword with the unresolved bit 13 set is
    // malformed for this fail-closed decoder, even if the entry is BAR0.
    let mut cfg = blank();
    put(&mut cfg, 0x100, header(0x15, 0));
    put(&mut cfg, 0x104, bitmap_for_codes(&[8]));
    put(&mut cfg, 0x108, ctrl(0, 2, 8) | (1 << 13));
    put(&mut cfg, 0x10c, bitmap_for_codes(&[15]));
    put(&mut cfg, 0x110, ctrl(1, 2, 15));
    assert_eq!(
        decode_bar1_rebar(&cfg),
        RebarDecode::Unknown(RebarError::BarSizeBit13Set)
    );
}

#[test]
fn bar_size_bit13_clear_unchanged() {
    for code in [0u32, 8, 15] {
        let cfg = single_bar1_config(bitmap_for_codes(&[code]), code);
        let info = present(&cfg);
        assert_eq!(
            info.current_bytes,
            size_bytes_for_code(code).expect("supported code")
        );
    }
    // High reserved bits with bit 13 clear remain ignored.
    let mut cfg = single_bar1_config(bitmap_for_codes(&[8]), 8);
    put(&mut cfg, 0x108, ctrl(1, 1, 8) | 0xFFFF_C000);
    assert_eq!(present(&cfg).current_bytes, 256 * 1024 * 1024);
}

#[test]
fn truncated_inputs_fail_closed_to_unknown() {
    let cfg = single_bar1_config(bitmap_for_codes(&[8]), 8);
    for len in [0usize, 1, 0x100, 0x101, 0x103] {
        assert_eq!(
            decode_bar1_rebar(&cfg[..len]),
            RebarDecode::Unknown(RebarError::Truncated { offset: 0x100 }),
            "len {len:#x}"
        );
        assert_eq!(
            decode_bar1_rebar(&cfg[..len]).bar1_size_or_translated(TRANSLATED),
            TRANSLATED
        );
    }
    let mut cfg = blank();
    put(&mut cfg, 0x100, header(0x0001, 0x200));
    assert_eq!(
        decode_bar1_rebar(&cfg[..0x180]),
        RebarDecode::Unknown(RebarError::Truncated { offset: 0x200 })
    );
    let cfg = single_bar1_config(bitmap_for_codes(&[8]), 8);
    assert_eq!(
        decode_bar1_rebar(&cfg[..0x108]),
        RebarDecode::Unknown(RebarError::Truncated { offset: 0x108 })
    );
}

#[test]
fn truncated_declared_entries_fail_closed() {
    let mut cfg = blank();
    put(&mut cfg, 0x100, header(0x15, 0));
    put(&mut cfg, 0x104, bitmap_for_codes(&[8]));
    put(&mut cfg, 0x108, ctrl(1, 3, 8));
    assert_eq!(
        decode_bar1_rebar(&cfg[..0x110]),
        RebarDecode::Unknown(RebarError::Truncated { offset: 0x110 })
    );
}

#[test]
fn unaligned_and_below_base_next_offsets_fail_closed() {
    let mut cfg = blank();
    put(&mut cfg, 0x100, header(0x0001, 0x102));
    assert_eq!(
        decode_bar1_rebar(&cfg),
        RebarDecode::Unknown(RebarError::UnalignedNextOffset { offset: 0x102 })
    );
    let mut cfg = blank();
    put(&mut cfg, 0x100, header(0x0001, 0x40));
    assert_eq!(
        decode_bar1_rebar(&cfg),
        RebarDecode::Unknown(RebarError::NextOffsetBelowBase { offset: 0x40 })
    );
}

#[test]
fn self_loop_and_backward_cycle_fail_closed_to_unknown() {
    let mut cfg = blank();
    put(&mut cfg, 0x100, header(0x0001, 0x100));
    assert_eq!(
        decode_bar1_rebar(&cfg),
        RebarDecode::Unknown(RebarError::CyclicChain {
            current: 0x100,
            next: 0x100
        })
    );
    let mut cfg = blank();
    put(&mut cfg, 0x100, header(0x0001, 0x140));
    put(&mut cfg, 0x140, header(0x0002, 0x100));
    assert_eq!(
        decode_bar1_rebar(&cfg),
        RebarDecode::Unknown(RebarError::CyclicChain {
            current: 0x140,
            next: 0x100
        })
    );
}

#[test]
fn chain_over_64_entries_fails_closed() {
    let mut cfg = blank();
    for i in 0..80u32 {
        let off = 0x100 + 4 * i as usize;
        put(&mut cfg, off, header(0x0001, 0x100 + 4 * (i + 1)));
    }
    assert_eq!(
        decode_bar1_rebar(&cfg),
        RebarDecode::Unknown(RebarError::ChainTooLong)
    );
    assert_eq!(
        decode_bar1_rebar(&cfg).bar1_size_or_translated(TRANSLATED),
        TRANSLATED
    );
}

#[test]
fn invalid_nbars_values_fail_closed() {
    for nbars in [0u32, 7] {
        let mut cfg = blank();
        put(&mut cfg, 0x100, header(0x15, 0));
        put(&mut cfg, 0x104, bitmap_for_codes(&[8]));
        put(&mut cfg, 0x108, ctrl(1, nbars, 8));
        assert_eq!(
            decode_bar1_rebar(&cfg),
            RebarDecode::Unknown(RebarError::InvalidNbars { nbars: nbars as u8 }),
            "NBARs={nbars}"
        );
    }
}

#[test]
fn zero_bitmap_and_current_not_in_bitmap_fail_closed() {
    let cfg = single_bar1_config(0, 8);
    assert_eq!(
        decode_bar1_rebar(&cfg),
        RebarDecode::Unknown(RebarError::ZeroSizesBitmap)
    );
    let cfg = single_bar1_config(bitmap_for_codes(&[8]), 15);
    assert_eq!(
        decode_bar1_rebar(&cfg),
        RebarDecode::Unknown(RebarError::CurrentSizeNotInBitmap { current_code: 15 })
    );
    assert_eq!(
        decode_bar1_rebar(&cfg).bar1_size_or_translated(TRANSLATED),
        TRANSLATED
    );
}

#[test]
fn duplicate_bar1_entries_fail_closed() {
    let mut cfg = blank();
    put(&mut cfg, 0x100, header(0x15, 0));
    put(&mut cfg, 0x104, bitmap_for_codes(&[8]));
    put(&mut cfg, 0x108, ctrl(1, 2, 8));
    put(&mut cfg, 0x10c, bitmap_for_codes(&[8]));
    put(&mut cfg, 0x110, ctrl(1, 2, 8));
    assert_eq!(
        decode_bar1_rebar(&cfg),
        RebarDecode::Unknown(RebarError::DuplicateBar1Entry)
    );
}

#[test]
fn size_bytes_for_code_checked_arithmetic() {
    assert_eq!(size_bytes_for_code(0), Some(1024 * 1024));
    assert_eq!(size_bytes_for_code(8), Some(256 * 1024 * 1024));
    assert_eq!(size_bytes_for_code(15), Some(32 * 1024 * 1024 * 1024));
    assert_eq!(size_bytes_for_code(19), Some(512 * 1024 * 1024 * 1024));
    assert_eq!(size_bytes_for_code(40), Some(1u64 << 60));
    assert_eq!(size_bytes_for_code(41), None);
    assert_eq!(size_bytes_for_code(u32::MAX), None);
}

#[test]
fn every_truncation_of_valid_config_never_panics_and_stays_consistent() {
    let cfg = single_bar1_config(bitmap_for_codes(&[8, 15]), 15);
    for len in 0..=cfg.len() {
        let decoded = decode_bar1_rebar(&cfg[..len]);
        match decoded {
            RebarDecode::Present(info) => {
                assert!(info.cap_offset + 12 <= len, "len {len:#x}");
                assert_eq!(info.current_bytes, 32 * 1024 * 1024 * 1024);
                assert_eq!(
                    decoded.bar1_size_or_translated(TRANSLATED),
                    info.current_bytes
                );
            }
            RebarDecode::Absent | RebarDecode::Unknown(_) => {
                assert_eq!(decoded.bar1_size_or_translated(TRANSLATED), TRANSLATED);
            }
        }
    }
}
