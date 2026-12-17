//! Shared hand-built EDID/CTA/DisplayID fixtures for `vrr_range_model`
//! offline `[V]` unit tests.

use super::super::*;

pub(super) fn fix_block_checksum(block: &mut [u8; 128]) {
    let mut sum: u32 = 0;
    let mut i = 0;
    while i < 127 {
        sum = sum.wrapping_add(block[i] as u32);
        i += 1;
    }
    block[127] = 0u8.wrapping_sub((sum & 0xff) as u8);
}

pub(super) fn base_block(ext_count: u8) -> [u8; 128] {
    let mut b = [0u8; 128];
    b[0..8].copy_from_slice(&EDID_HEADER_MAGIC);
    b[8] = 0x04;
    b[9] = 0x43;
    b[18] = 1;
    b[19] = 4;
    b[20] = 0xa5;
    b[23] = 120;
    b[126] = ext_count;
    fix_block_checksum(&mut b);
    b
}

pub(super) fn cta_with_hf_vsdb(revision: u8, body: &[u8]) -> [u8; 128] {
    let mut b = [0u8; 128];
    b[0] = CTA_EXTENSION_TAG;
    b[1] = revision;
    assert!(body.len() <= 30);
    let data_len = 1 + body.len();
    b[2] = (4 + data_len) as u8;
    b[4] = (3 << 5) | (body.len() as u8 & 0x1f);
    let mut i = 0;
    while i < body.len() {
        b[5 + i] = body[i];
        i += 1;
    }
    fix_block_checksum(&mut b);
    b
}

pub(super) fn hf_body(min_hz: u8, max_hz: u16, len: usize) -> [u8; 10] {
    let mut body = [0u8; 10];
    body[0] = 0xd8;
    body[1] = 0x5d;
    body[2] = 0xc4;
    body[3] = 1; // HF-VSDB version
    body[4] = 0x40; // max TMDS char rate (arbitrary valid)
    body[5] = 0x80; // SCDC present
    body[6] = 0;
    body[7] = 0; // FAPA/ALLM/FVA/CNMVRR/CinemaVRR/Mdelta/QMS
    body[8] = (min_hz & 0x3f) | (((max_hz >> 8) & 0x03) as u8) << 6;
    body[9] = (max_hz & 0xff) as u8;
    let _ = len;
    body
}

pub(super) fn displayid20_with_blocks(blocks: &[&[u8]]) -> [u8; 128] {
    let mut b = [0u8; 128];
    b[0] = DISPLAYID_EXTENSION_TAG;
    b[1] = 0x20;
    b[2] = 121;
    b[3] = 4; // desktop productivity use case
    b[4] = 0;
    let mut off = 0usize;
    for blk in blocks {
        assert!(off + blk.len() <= 121);
        let mut i = 0;
        while i < blk.len() {
            b[5 + off + i] = blk[i];
            i += 1;
        }
        off += blk.len();
    }
    // Section checksum at 126 over bytes 1..=126.
    let mut sum: u32 = 0;
    let mut i = 1usize;
    while i < 126 {
        sum = sum.wrapping_add(b[i] as u32);
        i += 1;
    }
    b[126] = 0u8.wrapping_sub((sum & 0xff) as u8);
    fix_block_checksum(&mut b);
    b
}

pub(super) fn adaptive_sync_block(descriptors: &[(u8, u16)]) -> [u8; 3 + 24] {
    let mut b = [0u8; 27];
    b[0] = DISPLAYID20_BLOCK_ADAPTIVE_SYNC;
    b[1] = 0;
    b[2] = (descriptors.len() * 6) as u8;
    let mut d = 0usize;
    while d < descriptors.len() && d < 4 {
        let (min_hz, max_hz) = descriptors[d];
        let off = 3 + d * 6;
        b[off] = 0; // operation_range_info
        b[off + 1] = 0; // max_single_frame_inc
        b[off + 2] = min_hz;
        let max_raw = max_hz.saturating_sub(1);
        b[off + 3] = (max_raw & 0xff) as u8;
        b[off + 4] = ((max_raw >> 8) & 0x03) as u8;
        b[off + 5] = 0; // max_single_frame_dec
        d += 1;
    }
    b
}

pub(super) fn range_limits20_block(
    rev: u8,
    min_hz: u8,
    max_hz: u16,
    seamless: bool,
) -> [u8; 3 + 9] {
    let mut b = [0u8; 12];
    b[0] = DISPLAYID20_BLOCK_RANGE_LIMITS;
    b[1] = rev & 0x07;
    b[2] = 9;
    b[3] = 0x00; // pclk_min raw low
    b[4] = 0x00;
    b[5] = 0x00;
    b[6] = 0x00; // pclk_max raw low
    b[7] = 0x40;
    b[8] = 0x01;
    b[9] = min_hz;
    b[10] = (max_hz & 0xff) as u8;
    b[11] = ((max_hz >> 8) & 0x03) as u8 | if seamless { 0x80 } else { 0 };
    b
}

pub(super) fn displayid1x_with_range_limits(min_hz: u8, max_hz: u8) -> [u8; 128] {
    let mut b = [0u8; 128];
    b[0] = DISPLAYID_EXTENSION_TAG;
    b[1] = 0x13;
    // Block = type(1)+rev(1)+len(1)+15 payload = 18 bytes.
    b[2] = 18;
    b[3] = 1;
    b[4] = 0;
    b[5] = DISPLAYID1X_BLOCK_RANGE_LIMITS;
    b[6] = 0;
    b[7] = 15;
    // payload at 8..23
    b[8 + 10] = min_hz;
    b[8 + 11] = max_hz;
    fix_block_checksum(&mut b);
    b
}

pub(super) fn blob(blocks: &[[u8; 128]]) -> [u8; 384] {
    assert!(blocks.len() <= 3);
    let mut out = [0u8; 384];
    let mut i = 0;
    while i < blocks.len() {
        out[i * 128..(i + 1) * 128].copy_from_slice(&blocks[i]);
        i += 1;
    }
    out
}
