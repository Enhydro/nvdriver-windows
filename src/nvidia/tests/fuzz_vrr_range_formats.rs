//! Focused offline `[V]` integration tests for each raw-EDID VRR range source.
//!
//! These are hand-built EDID/CTA/DisplayID byte vectors mirroring the open-source
//! public layouts cited in `vrr_range_model`; no VM, hardware, or register access.

use nv_win_core::gpu::display::vrr_range_model::*;

fn fix_block_checksum(block: &mut [u8; 128]) {
    let mut sum: u32 = 0;
    for b in &block[..127] {
        sum = sum.wrapping_add(u32::from(*b));
    }
    block[127] = 0u8.wrapping_sub((sum & 0xff) as u8);
}

fn base_block(ext_count: u8) -> [u8; 128] {
    let mut b = [0u8; 128];
    b[0..8].copy_from_slice(&EDID_HEADER_MAGIC);
    b[18] = 1;
    b[19] = 4;
    b[126] = ext_count;
    fix_block_checksum(&mut b);
    b
}

fn blob(base: [u8; 128], ext: [u8; 128]) -> [u8; 256] {
    let mut out = [0u8; 256];
    out[..128].copy_from_slice(&base);
    out[128..].copy_from_slice(&ext);
    out
}

fn cta_hf_vsdb_ext(min_hz: u8, max_hz: u16) -> [u8; 128] {
    let mut b = [0u8; 128];
    b[0] = CTA_EXTENSION_TAG;
    b[1] = 3;
    b[2] = 15;
    b[4] = (3 << 5) | 10;
    b[5..8].copy_from_slice(&HDMI_FORUM_VSDB_OUI);
    b[8] = 1;
    b[9] = 0x40;
    b[10] = 0x80;
    b[13] = (min_hz & 0x3f) | (((max_hz >> 8) & 0x03) as u8) << 6;
    b[14] = (max_hz & 0xff) as u8;
    fix_block_checksum(&mut b);
    b
}

fn displayid20_ext(blocks: &[&[u8]]) -> [u8; 128] {
    let mut b = [0u8; 128];
    b[0] = DISPLAYID_EXTENSION_TAG;
    b[1] = 0x20;
    b[2] = 121;
    b[3] = 4;
    let mut off = 0usize;
    for blk in blocks {
        for (i, byte) in blk.iter().enumerate() {
            b[5 + off + i] = *byte;
        }
        off += blk.len();
    }
    let mut sum: u32 = 0;
    for byte in &b[1..126] {
        sum = sum.wrapping_add(u32::from(*byte));
    }
    b[126] = 0u8.wrapping_sub((sum & 0xff) as u8);
    fix_block_checksum(&mut b);
    b
}

fn displayid1x_range_ext(min_hz: u8, max_hz: u8) -> [u8; 128] {
    let mut b = [0u8; 128];
    b[0] = DISPLAYID_EXTENSION_TAG;
    b[1] = 0x13;
    b[2] = 18;
    b[3] = 1;
    b[5] = DISPLAYID1X_BLOCK_RANGE_LIMITS;
    b[6] = 0;
    b[7] = 15;
    b[8 + 10] = min_hz;
    b[8 + 11] = max_hz;
    fix_block_checksum(&mut b);
    b
}

mod types {
    use super::*;

    #[test]
    fn declared_range_types_and_errors_round_trip() {
        let full = blob(base_block(1), cta_hf_vsdb_ext(48, 144));
        let r: DeclaredVrrRange = parse_vrr_range(&full).unwrap().unwrap();
        assert_eq!(r.min_refresh_hz, 48);
        assert_eq!(r.max_refresh_hz, 144);
        assert_eq!(r.range.min_refresh_millihz, 48_000);
        assert_eq!(r.source, VrrRangeSource::CtaHdmiForumVsdb);
        let err: VrrRangeError = VrrRangeError::ShortBuffer;
        assert_eq!(parse_vrr_range(&[]), Err(err));
    }
}

mod displayid {
    use super::*;

    #[test]
    fn unsupported_displayid_version_fails_closed() {
        let mut ext = [0u8; 128];
        ext[0] = DISPLAYID_EXTENSION_TAG;
        ext[1] = 0x21;
        fix_block_checksum(&mut ext);
        let full = blob(base_block(1), ext);
        assert_eq!(
            parse_vrr_range(&full),
            Err(VrrRangeError::UnsupportedDisplayIdVersion {
                block: 1,
                version: 0x21
            })
        );
    }
}

mod displayid1x {
    use super::*;

    #[test]
    fn range_limits_block_yields_sink_range() {
        let full = blob(base_block(1), displayid1x_range_ext(48, 120));
        let r = parse_vrr_range(&full).unwrap().unwrap();
        assert_eq!((r.min_refresh_hz, r.max_refresh_hz), (48, 120));
        assert_eq!(r.source, VrrRangeSource::DisplayId1xRangeLimits);
    }
}

mod displayid20 {
    use super::*;

    #[test]
    fn section_size_error_fails_closed() {
        let mut ext = displayid20_ext(&[]);
        ext[2] = 120;
        fix_block_checksum(&mut ext);
        let full = blob(base_block(1), ext);
        assert_eq!(
            parse_vrr_range(&full),
            Err(VrrRangeError::BadDisplayId { block: 1 })
        );
    }
}

mod displayid20_adaptive {
    use super::*;

    #[test]
    fn adaptive_sync_block_yields_sink_range() {
        let mut blk = [0u8; 9];
        blk[0] = DISPLAYID20_BLOCK_ADAPTIVE_SYNC;
        blk[2] = 6;
        blk[5] = 48; // min Hz
        blk[6] = 143; // max raw = stored - 1
        let full = blob(base_block(1), displayid20_ext(&[&blk]));
        let r = parse_vrr_range(&full).unwrap().unwrap();
        assert_eq!((r.min_refresh_hz, r.max_refresh_hz), (48, 144));
        assert_eq!(r.source, VrrRangeSource::DisplayId20AdaptiveSync);
    }
}

mod displayid20_range {
    use super::*;

    fn range_limits_block(seamless: bool) -> [u8; 12] {
        let mut blk = [0u8; 12];
        blk[0] = DISPLAYID20_BLOCK_RANGE_LIMITS;
        blk[1] = 1;
        blk[2] = 9;
        blk[6] = 0x40;
        blk[7] = 0x01;
        blk[9] = 48;
        blk[10] = 144;
        blk[11] = if seamless { 0x80 } else { 0 };
        blk
    }

    #[test]
    fn seamless_bit_gates_range_limits_as_vrr_declaration() {
        let off = displayid20_ext(&[&range_limits_block(false)]);
        assert_eq!(parse_vrr_range(&blob(base_block(1), off)), Ok(None));
        let on = displayid20_ext(&[&range_limits_block(true)]);
        let r = parse_vrr_range(&blob(base_block(1), on)).unwrap().unwrap();
        assert_eq!((r.min_refresh_hz, r.max_refresh_hz), (48, 144));
        assert_eq!(r.source, VrrRangeSource::DisplayId20RangeLimits);
    }
}
