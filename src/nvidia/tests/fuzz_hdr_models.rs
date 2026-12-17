//! Deterministic fuzz for the unwired F1/F2 HDR/Advanced-Color models
//! (`[V]` offline only): CTA-861 HDR static metadata + colorimetry block
//! decode from raw EDID/CTA bytes, and the DXGI Advanced-Color decision
//! invariants (no HDR without sink support, never RESERVED/HLG).
//!
//! Fixed xorshift seeds, no external crates, bounded iterations, public
//! APIs only. Oracles restate the public CTA-861 layout and DXGI rules
//! independently of the implementation.

use nv_win_core::gpu::display::advanced_color_model::{
    decide_advanced_color, AdvancedColorInput, BitsPerColor, ChromaSiting, DxgiColorSpace, Eotf,
    NominalRange, Primaries, MF_VIDEO_CHROMA_SITING_LEFT, MF_VIDEO_CHROMA_SITING_TOPLEFT,
    MF_VIDEO_CHROMA_SITING_UNKNOWN,
};
use nv_win_core::gpu::display::edid::EDID_HEADER_MAGIC;
use nv_win_core::gpu::display::hdr_static_model::{
    decode_colorimetry_block, decode_cta_hdr_info, decode_edid_hdr_info,
    decode_hdr_static_metadata_block, ColorimetryInfo, HdrStaticError, HdrStaticInfo, SinkHdrInfo,
    CTA_DATA_BLOCK_TAG_EXTENDED, CTA_EXT_TAG_COLORIMETRY, CTA_EXT_TAG_HDR_STATIC_METADATA, CTA_TAG,
    EDID_BLOCK_LEN,
};

struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn byte(&mut self) -> u8 {
        (self.next_u64() >> 32) as u8
    }
    fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }
    fn buffer(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.byte()).collect()
    }
    fn boolean(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
}

fn fix_checksum(block: &mut [u8]) {
    assert_eq!(block.len(), EDID_BLOCK_LEN);
    let sum: u32 = block[..127].iter().map(|&b| u32::from(b)).sum();
    block[127] = ((256 - (sum & 0xff)) & 0xff) as u8;
}

fn base_edid(ext_count: u8) -> Vec<u8> {
    let mut b = vec![0u8; EDID_BLOCK_LEN];
    b[0..8].copy_from_slice(&EDID_HEADER_MAGIC);
    b[18] = 1;
    b[19] = 4;
    b[126] = ext_count;
    fix_checksum(&mut b);
    b
}

fn cta_block(blocks: &[Vec<u8>]) -> Vec<u8> {
    let mut b = vec![0u8; EDID_BLOCK_LEN];
    b[0] = CTA_TAG;
    b[1] = 3;
    let mut off = 4usize;
    for body in blocks {
        b[off] = (CTA_DATA_BLOCK_TAG_EXTENDED << 5) | (body.len() as u8);
        b[off + 1..off + 1 + body.len()].copy_from_slice(body);
        off += 1 + body.len();
    }
    b[2] = off as u8;
    fix_checksum(&mut b);
    b
}

fn hdr_body(eotf: u8, sm: u8, tail: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(3 + tail.len());
    v.push(CTA_EXT_TAG_HDR_STATIC_METADATA);
    v.push(eotf);
    v.push(sm);
    v.extend_from_slice(tail);
    v
}

#[test]
fn fuzz_arbitrary_buffers_never_panic_and_fail_closed() {
    let mut rng = XorShift::new(0x0F1);
    for len in 0..=256usize {
        let buf = rng.buffer(len);
        // Whole-EDID decode: arbitrary random buffers fail closed.
        if decode_edid_hdr_info(&buf).is_ok() {
            assert!(len >= EDID_BLOCK_LEN);
        }
        let _ = decode_cta_hdr_info(&buf);
        let _ = decode_hdr_static_metadata_block(&buf);
        let _ = decode_colorimetry_block(&buf);
    }
    // Every truncation of a valid EDID/CTA pair fails below full extent.
    let mut blocks = vec![
        hdr_body(0x01, 0x01, &[]),
        vec![CTA_EXT_TAG_COLORIMETRY, 0x80, 0],
    ];
    let cta = cta_block(&blocks);
    let mut edid = base_edid(1);
    edid.extend_from_slice(&cta);
    for len in 0..edid.len() {
        assert!(decode_edid_hdr_info(&edid[..len]).is_err(), "trunc {len}");
    }
    for len in 0..cta.len() {
        assert!(decode_cta_hdr_info(&cta[..len]).is_err(), "cta trunc {len}");
    }
    // Every single-byte corruption of a valid EDID/CTA never panics.
    for idx in 0..edid.len() {
        let mut copy = edid.clone();
        copy[idx] ^= 0xff;
        let _ = decode_edid_hdr_info(&copy);
    }
    for idx in 0..cta.len() {
        let mut copy = cta.clone();
        copy[idx] ^= 0x01;
        let _ = decode_cta_hdr_info(&copy);
    }
    // Sorted/random data-block mixes inside a structurally valid CTA block.
    for _ in 0..256 {
        let n = rng.below(4);
        blocks.clear();
        for _ in 0..n {
            let kind = rng.below(4);
            let body = match kind {
                0 => {
                    let tail_len = rng.below(4);
                    let tail = rng.buffer(tail_len);
                    hdr_body(rng.byte() & 0x0f, rng.byte() & 0x01, &tail)
                }
                1 => vec![CTA_EXT_TAG_COLORIMETRY, rng.byte(), rng.byte() & 0xcf],
                _ => {
                    let body_len = 1 + rng.below(6);
                    rng.buffer(body_len)
                }
            };
            if body.len() > 12 {
                continue;
            }
            blocks.push(body);
        }
        let c = cta_block(&blocks);
        let _ = decode_cta_hdr_info(&c);
    }
}

/// Independent oracle for the HDR static block layout (CTA-861 7.5.13).
fn oracle_hdr(body: &[u8]) -> Result<HdrStaticInfo, ()> {
    if body.len() < 3 || body.len() > 6 || body[0] != CTA_EXT_TAG_HDR_STATIC_METADATA {
        return Err(());
    }
    if body[1] & 0xf0 != 0 || body[2] & 0xfe != 0 {
        return Err(());
    }
    let code = |idx: usize| -> Option<u8> {
        match body.get(idx) {
            Some(&0) | None => None,
            Some(&v) => Some(v),
        }
    };
    let max = code(3);
    let fall = code(4);
    let min = code(5);
    if min.is_some() && max.is_none() {
        return Err(());
    }
    if let (Some(m), Some(f)) = (max, fall) {
        if f > m {
            return Err(());
        }
    }
    Ok(HdrStaticInfo {
        eotf_traditional_sdr: body[1] & 1 != 0,
        eotf_traditional_hdr: body[1] & 2 != 0,
        eotf_pq: body[1] & 4 != 0,
        eotf_hlg: body[1] & 8 != 0,
        static_metadata_type1: body[2] & 1 != 0,
        desired_content_max_luminance: max,
        desired_content_max_frame_average_luminance: fall,
        desired_content_min_luminance: min,
    })
}

fn oracle_colorimetry(body: &[u8]) -> Result<ColorimetryInfo, ()> {
    if body.len() != 3 || body[0] != CTA_EXT_TAG_COLORIMETRY || body[2] & 0x30 != 0 {
        return Err(());
    }
    let b3 = body[1];
    let b4 = body[2];
    Ok(ColorimetryInfo {
        xvycc601: b3 & 1 != 0,
        xvycc709: b3 & 2 != 0,
        sycc601: b3 & 4 != 0,
        opycc601: b3 & 8 != 0,
        oprgb: b3 & 16 != 0,
        bt2020_cycc: b3 & 32 != 0,
        bt2020_ycc: b3 & 64 != 0,
        bt2020_rgb: b3 & 128 != 0,
        metadata_profile_flags: b4 & 0x0f,
        revision_specific_flags: (b4 >> 6) & 3,
        raw_byte4: b4,
    })
}

#[test]
fn fuzz_block_decode_agrees_with_layout_oracle() {
    let mut rng = XorShift::new(0x0F2);
    for _ in 0..2048 {
        // Bias toward syntactically valid headers and random payloads.
        let len = 1 + rng.below(8);
        let mut body = rng.buffer(len);
        if rng.boolean() && len >= 3 {
            body[0] = CTA_EXT_TAG_HDR_STATIC_METADATA;
            body[1] &= 0x0f;
            body[2] &= 0x01;
        }
        assert_eq!(
            decode_hdr_static_metadata_block(&body).ok(),
            oracle_hdr(&body).ok()
        );

        let mut c = vec![0u8; 3];
        c[0] = CTA_EXT_TAG_COLORIMETRY;
        c[1] = rng.byte();
        c[2] = rng.byte() & 0xcf;
        match (decode_colorimetry_block(&c), oracle_colorimetry(&c)) {
            (Ok(a), Ok(b)) => assert_eq!(a, b),
            (Err(_), Err(_)) => {}
            _ => panic!("colorimetry oracle disagreement on {c:02x?}"),
        }
        // Also compare Err/Ok only on arbitrary lengths.
        let raw_len = rng.below(6);
        let raw = rng.buffer(raw_len);
        match (decode_colorimetry_block(&raw), oracle_colorimetry(&raw)) {
            (Ok(a), Ok(b)) => assert_eq!(a, b),
            (Err(_), Err(_)) => {}
            _ => panic!("colorimetry oracle disagreement on {raw:02x?}"),
        }
    }
}

fn random_sink(rng: &mut XorShift) -> SinkHdrInfo {
    if rng.below(3) == 0 {
        return SinkHdrInfo::NONE;
    }
    let hdr = HdrStaticInfo {
        eotf_traditional_sdr: rng.boolean(),
        eotf_traditional_hdr: rng.boolean(),
        eotf_pq: rng.boolean(),
        eotf_hlg: rng.boolean(),
        static_metadata_type1: rng.boolean(),
        desired_content_max_luminance: if rng.boolean() {
            Some(rng.byte())
        } else {
            None
        },
        desired_content_max_frame_average_luminance: None,
        desired_content_min_luminance: None,
    };
    let colorimetry = ColorimetryInfo {
        xvycc601: false,
        xvycc709: false,
        sycc601: false,
        opycc601: false,
        oprgb: false,
        bt2020_cycc: rng.boolean(),
        bt2020_ycc: rng.boolean(),
        bt2020_rgb: rng.boolean(),
        metadata_profile_flags: 0,
        revision_specific_flags: 0,
        raw_byte4: 0,
    };
    SinkHdrInfo {
        hdr_static: if rng.below(5) == 0 { None } else { Some(hdr) },
        colorimetry: if rng.below(5) == 0 {
            None
        } else {
            Some(colorimetry)
        },
    }
}

#[test]
fn fuzz_advanced_color_invariants() {
    let mut rng = XorShift::new(0x0F3);
    let primaries = [Primaries::Bt601, Primaries::Bt709, Primaries::Bt2020];
    let eotfs = [Eotf::Gamma22, Eotf::Pq, Eotf::Hlg];
    let ranges = [NominalRange::Full, NominalRange::Studio];
    let sitings = [
        ChromaSiting::None,
        ChromaSiting::Left,
        ChromaSiting::TopLeft,
    ];
    let bpcs = [BitsPerColor::Bpc8, BitsPerColor::Bpc10, BitsPerColor::Bpc12];

    for _ in 0..4096 {
        let input = AdvancedColorInput {
            sink: random_sink(&mut rng),
            primaries: primaries[rng.below(primaries.len())],
            eotf: eotfs[rng.below(eotfs.len())],
            range: ranges[rng.below(ranges.len())],
            siting: sitings[rng.below(sitings.len())],
            bits_per_color: bpcs[rng.below(bpcs.len())],
        };
        let d = decide_advanced_color(input);
        let set = d.supported_dxgi_spaces;
        // Hard bans: RESERVED, CUSTOM and HLG DXGI spaces never appear.
        assert!(!set.contains(DxgiColorSpace::Reserved));
        assert!(!set.contains(DxgiColorSpace::Custom));
        assert!(!set.contains(DxgiColorSpace::YcbcrStudioGHLGTopLeftP2020));
        assert!(!set.contains(DxgiColorSpace::YcbcrFullGHLGTopLeftP2020));
        // hdr_allowed is exactly the sink ∩ depth ∩ model intersection.
        let expected_hdr = input.eotf == Eotf::Pq
            && input.primaries == Primaries::Bt2020
            && input.bits_per_color != BitsPerColor::Bpc8
            && input.sink.supports_hdr10_static()
            && input.sink.supports_bt2020();
        assert_eq!(d.hdr_allowed, expected_hdr);
        let hdr_space = set.contains(DxgiColorSpace::RgbFullG2084NoneP2020)
            || set.contains(DxgiColorSpace::RgbStudioG2084NoneP2020)
            || set.contains(DxgiColorSpace::YcbcrStudioG2084LeftP2020)
            || set.contains(DxgiColorSpace::YcbcrStudioG2084TopLeftP2020);
        assert_eq!(hdr_space, expected_hdr);
        if !expected_hdr {
            assert_eq!(set.bits() & !((1 << 0) | (1 << 2) | (1 << 8) | (1 << 9)), 0);
        }
        // Siting-specific YCbCr HDR space selection.
        if expected_hdr {
            match input.siting {
                ChromaSiting::Left => {
                    assert!(set.contains(DxgiColorSpace::YcbcrStudioG2084LeftP2020));
                    assert!(!set.contains(DxgiColorSpace::YcbcrStudioG2084TopLeftP2020));
                }
                ChromaSiting::TopLeft => {
                    assert!(set.contains(DxgiColorSpace::YcbcrStudioG2084TopLeftP2020));
                    assert!(!set.contains(DxgiColorSpace::YcbcrStudioG2084LeftP2020));
                }
                ChromaSiting::None => {
                    assert!(!set.contains(DxgiColorSpace::YcbcrStudioG2084LeftP2020));
                    assert!(!set.contains(DxgiColorSpace::YcbcrStudioG2084TopLeftP2020));
                }
            }
        }
        // MF chroma siting and subtype are exact functions of the input.
        assert_eq!(
            d.mf_chroma_siting,
            match input.siting {
                ChromaSiting::None => MF_VIDEO_CHROMA_SITING_UNKNOWN,
                ChromaSiting::Left => MF_VIDEO_CHROMA_SITING_LEFT,
                ChromaSiting::TopLeft => MF_VIDEO_CHROMA_SITING_TOPLEFT,
            }
        );
        match input.bits_per_color {
            BitsPerColor::Bpc8 => assert!(d.subtype.is_some()),
            BitsPerColor::Bpc10 => assert!(d.subtype.is_some()),
            BitsPerColor::Bpc12 => assert!(d.subtype.is_none()),
        }
    }
}

#[test]
fn fuzz_hdr_error_variants_are_non_partial() {
    // Sanity check that malformed blocks never return partial fields.
    for body in [
        vec![0x06],
        vec![0x06, 0x04],
        vec![0x06, 0x04, 0x01, 1, 2, 3, 4],
        vec![0x06, 0x10, 0x01],
        vec![0x06, 0x04, 0x02],
    ] {
        assert!(matches!(
            decode_hdr_static_metadata_block(&body),
            Err(HdrStaticError::BadLength { .. }) | Err(HdrStaticError::ReservedBitsSet { .. })
        ));
    }
}
