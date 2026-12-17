//! Deterministic fuzz groups for the multi-block EDID extension decoder
//! (`edid::validated_extent` / `validate_edid` / `parse_cta_block`) and the
//! whole-blob mode builder (`mode_list::build_from_edid_blocks`)
//! (P-Ember-B1 follow-up on `wt/glm-edid-cta` 86164477). Evidence `[V]`
//! offline only: fixed xorshift seeds, no external crates, public APIs.
//!
//! Groups (each has a proven-RED mutant, see docs/FUZZ_SUITE.md):
//! extension-count sweep vs an independent oracle, per-block checksum
//! gate, CTA data-block length overrun sweep, duplicate-VIC dedupe,
//! `MAX_MODES` boundary through real CTA DTDs, and a seeded
//! mutation/random sweep asserting fail-closed invariants on `Ok`.

use nv_win_core::gpu::display::edid::{
    parse_cta_block, parse_extension, validate_edid, validated_blocks_for_extent, validated_extent,
    EdidError, Extension, EDID_BLOCK_LEN, EDID_HEADER_MAGIC, MAX_CTA_DTDS, MAX_CTA_VICS,
};
use nv_win_core::gpu::display::mode_list::{
    build_from_edid_blocks, vic_timing, ModeList, MAX_MODES,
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
    fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }
    fn byte(&mut self) -> u8 {
        (self.next_u64() >> 32) as u8
    }
}

fn fix_checksum(block: &mut [u8]) {
    debug_assert_eq!(block.len(), EDID_BLOCK_LEN);
    let sum: u32 = block[..127].iter().map(|&b| b as u32).sum();
    block[127] = ((256 - (sum & 0xff)) & 0xff) as u8;
}

fn checksum_ok(block: &[u8]) -> bool {
    block.len() >= EDID_BLOCK_LEN
        && block[..EDID_BLOCK_LEN]
            .iter()
            .map(|&b| b as u32)
            .sum::<u32>()
            & 0xff
            == 0
}

/// 1080p60 DTD bytes (same hand-built layout as the unit tests).
fn write_dtd(buf: &mut [u8], off: usize, hactive: u32) {
    let pclk: u16 = 14850;
    buf[off] = (pclk & 0xff) as u8;
    buf[off + 1] = (pclk >> 8) as u8;
    buf[off + 2] = (hactive & 0xff) as u8;
    buf[off + 3] = 0x18;
    buf[off + 4] = (((hactive >> 8) & 0xf) as u8) << 4 | 0x01;
    buf[off + 5] = 0x38;
    buf[off + 6] = 0x2d;
    buf[off + 7] = 0x40;
    buf[off + 8] = 0x58;
    buf[off + 9] = 0x2c;
    buf[off + 10] = 0x45;
    buf[off + 17] = 0x06;
}

fn base_block(ext_count: u8) -> [u8; EDID_BLOCK_LEN] {
    let mut b = [0u8; EDID_BLOCK_LEN];
    b[0..8].copy_from_slice(&EDID_HEADER_MAGIC);
    b[18] = 1;
    b[19] = 4;
    b[20] = 0xa5;
    b[35] = 0x21; // established: 640x480@60 + 800x600@60
    b[38] = 0xd1;
    b[39] = 0xc0;
    write_dtd(&mut b, 54, 1920);
    b[126] = ext_count;
    fix_checksum(&mut b);
    b
}

/// CTA block with one Video Data Block listing `vics`, optional DTD widths
/// placed at `dtd_off`. Data blocks end exactly at `dtd_off`.
fn cta_block(vics: &[u8], dtd_widths: &[u32]) -> [u8; EDID_BLOCK_LEN] {
    let mut b = [0u8; EDID_BLOCK_LEN];
    b[0] = 0x02;
    b[1] = 3;
    let n = vics.len().min(31);
    let dtd_off = 4 + 1 + n;
    b[2] = dtd_off as u8;
    b[4] = (2 << 5) | (n as u8 & 0x1f);
    b[5..5 + n].copy_from_slice(&vics[..n]);
    for (i, &w) in dtd_widths.iter().enumerate() {
        write_dtd(&mut b, dtd_off + i * 18, w);
    }
    fix_checksum(&mut b);
    b
}

fn displayid_block() -> [u8; EDID_BLOCK_LEN] {
    let mut b = [0u8; EDID_BLOCK_LEN];
    b[0] = 0x70;
    b[1] = 0x12;
    fix_checksum(&mut b);
    b
}

fn unknown_block(tag: u8) -> [u8; EDID_BLOCK_LEN] {
    let mut b = [0u8; EDID_BLOCK_LEN];
    b[0] = tag;
    b[1] = 0x55;
    fix_checksum(&mut b);
    b
}

fn blob(blocks: &[[u8; EDID_BLOCK_LEN]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(blocks.len() * EDID_BLOCK_LEN);
    for blk in blocks {
        out.extend_from_slice(blk);
    }
    out
}

fn count_mode(list: &ModeList, w: u32, h: u32, hz: u32) -> usize {
    let mut n = 0;
    for i in 0..list.len() {
        if let Some(m) = list.get(i) {
            if m.width == w && m.height == h && m.refresh_hz == hz {
                n += 1;
            }
        }
    }
    n
}

/// Invariants every built list must satisfy, whatever the input.
fn assert_list_invariants(list: &ModeList) {
    assert!(list.len() <= MAX_MODES, "len {} exceeds cap", list.len());
    for i in 0..list.len() {
        let m = list.get(i).expect("filled slots are Some");
        assert!(m.width > 0 && m.height > 0 && m.refresh_hz > 0);
        for j in (i + 1)..list.len() {
            let o = list.get(j).expect("filled slots are Some");
            assert!(
                !(m.width == o.width
                    && m.height == o.height
                    && m.refresh_hz == o.refresh_hz
                    && m.interlaced == o.interlaced),
                "duplicate mode ({},{},{}) at {} and {}",
                m.width,
                m.height,
                m.refresh_hz,
                i,
                j
            );
        }
    }
}

/// Independent oracle for the extent sweep: given declared count and the
/// supplied valid blocks, `Ok` iff supplied >= declared; extent is always
/// `128 * (1 + declared)` regardless of trailing extra blocks.
fn oracle_extent(declared: u8, supplied: usize) -> Result<usize, ()> {
    if supplied >= declared as usize {
        Ok(EDID_BLOCK_LEN * (1 + declared as usize))
    } else {
        Err(())
    }
}

#[test]
fn ext_count_sweep_matches_oracle() {
    // Truncated / oversized declared extension counts vs supplied blocks.
    for declared in [0u8, 1, 2, 3, 4, 5, 8, 16, 255] {
        for supplied in 0..=5usize {
            let mut blocks = vec![base_block(declared)];
            for _ in 0..supplied {
                blocks.push(cta_block(&[16], &[]));
            }
            let data = blob(&blocks);
            let got = validated_extent(&data).map_err(|_| ());
            assert_eq!(
                got,
                oracle_extent(declared, supplied),
                "declared={declared} supplied={supplied}"
            );
            // Duplicate helper contract: Ok(blocks) iff extent Ok and
            // blocks * 128 == extent, with > u8::MAX refused (never wrapped).
            match validated_blocks_for_extent(&data) {
                Ok(blocks) => {
                    let ext = validated_extent(&data).unwrap();
                    assert_eq!(usize::from(blocks) * EDID_BLOCK_LEN, ext);
                }
                Err(EdidError::TooManyBlocks { blocks }) => {
                    assert!(blocks > usize::from(u8::MAX));
                    assert_eq!(validated_extent(&data), Ok(EDID_BLOCK_LEN * blocks));
                }
                Err(_) => assert!(validated_extent(&data).is_err()),
            }
            // Builder agrees with the extent oracle, fail-closed whole.
            match build_from_edid_blocks(&data) {
                Ok(list) => {
                    assert!(supplied >= declared as usize);
                    assert_list_invariants(&list);
                }
                Err(_) => assert!(supplied < declared as usize),
            }
        }
    }
    // DisplayID / unknown extensions count toward the extent but add no
    // modes; supplied beyond declared is ignored (trailing bytes).
    let data = blob(&[
        base_block(2),
        displayid_block(),
        unknown_block(0x6d),
        unknown_block(0x02), // zeroed CTA, checksum valid
    ]);
    assert_eq!(validated_extent(&data), Ok(384));
    let list = build_from_edid_blocks(&data).unwrap();
    assert_list_invariants(&list);
    // Non-multiple-of-128 trailing garbage past the extent is ignored.
    let mut trailing = blob(&[base_block(1), cta_block(&[97], &[])]);
    trailing.extend_from_slice(&[0xaa; 37]);
    assert_eq!(validated_extent(&trailing), Ok(256));
    // A partial final block that is *within* the declared count fails.
    let short = blob(&[base_block(2), cta_block(&[16], &[])]);
    assert_eq!(
        validated_extent(&short),
        Err(EdidError::ShortBuffer {
            offset: short.len()
        })
    );
}

#[test]
fn checksum_gate_per_block() {
    // Corrupting any byte (or the checksum byte) of any validated block
    // fails the whole extent/build; re-fixing the checksum restores Ok,
    // proving the checksum (not the content) is the gate.
    let good = blob(&[base_block(2), cta_block(&[16], &[]), displayid_block()]);
    assert_eq!(validated_extent(&good), Ok(384));
    for blk in 0..3usize {
        for off in [0usize, 1, 63, 126, 127] {
            let mut bad = good.clone();
            bad[blk * EDID_BLOCK_LEN + off] ^= 0x01;
            // Byte 126 of the base is ext_count: flipping it changes the
            // declared count, which may still fail (count mismatch) --
            // either way a flipped validated byte must not yield Ok(384)
            // with the original declaration semantics.
            if blk == 0 && off == 126 {
                // declared becomes 3 (2^1) or whatever flip yields; the
                // extent, when Ok, must match the *new* declaration.
                if let Ok(ext) = validated_extent(&bad) {
                    assert_eq!(ext, EDID_BLOCK_LEN * (1 + bad[126] as usize));
                }
                continue;
            }
            assert!(
                validated_extent(&bad).is_err(),
                "blk {blk} off {off} must fail checksum gate"
            );
            assert!(build_from_edid_blocks(&bad).is_err());
            // Restore checksum on the mutated content: parses again
            // (content may differ, gate is the sum).
            fix_checksum(&mut bad[blk * EDID_BLOCK_LEN..(blk + 1) * EDID_BLOCK_LEN]);
            assert!(checksum_ok(
                &bad[blk * EDID_BLOCK_LEN..(blk + 1) * EDID_BLOCK_LEN]
            ));
            if blk == 0 && off < 8 {
                continue; // magic destroyed: header gate, not checksum
            }
            assert!(
                validated_extent(&bad).is_ok(),
                "blk {blk} off {off} with fixed checksum must pass"
            );
        }
    }
}

/// CTA block whose single data block at offset 4 claims `len` body bytes
/// while `dtd_off` bounds the collection. Checksum is valid throughout,
/// so only the length walk can reject it.
fn cta_overrun_block(tag: u8, len: u8, dtd_off: u8) -> [u8; EDID_BLOCK_LEN] {
    let mut b = [0u8; EDID_BLOCK_LEN];
    b[0] = 0x02;
    b[1] = 3;
    b[2] = dtd_off;
    b[4] = (tag << 5) | (len & 0x1f);
    fix_checksum(&mut b);
    b
}

#[test]
fn cta_datablock_overrun_sweep() {
    // Independent walk oracle for a single data block at offset 4.
    for tag in [1u8, 2, 3, 7] {
        for len in 0..=31u8 {
            for dtd_off in [4u8, 5, 6, 8, 16, 32, 100, 127] {
                let blk = cta_overrun_block(tag, len, dtd_off);
                let got = parse_cta_block(&blk);
                // dtd_off == 4 means an empty collection: the walk never
                // starts, so the byte at 4 is DTD space, not a header.
                let body_end = 4usize + 1 + len as usize;
                let walk_ok = dtd_off as usize <= 4
                    || (body_end <= dtd_off as usize
                        && !(tag == 7 && len == 0)
                        && !(tag == 3 && len < 3));
                match (walk_ok, got) {
                    (true, Ok(cta)) => {
                        assert!(cta.vic_count <= MAX_CTA_VICS);
                        assert!(cta.dtd_count <= MAX_CTA_DTDS);
                    }
                    (true, Err(e)) => {
                        panic!("walk-ok CTA rejected: {e:?} tag={tag} len={len} dtd_off={dtd_off}")
                    }
                    (false, Ok(_)) => {
                        panic!("overrunning CTA accepted: tag={tag} len={len} dtd_off={dtd_off}")
                    }
                    (false, Err(_)) => {}
                }
            }
        }
    }
    // The same overrun inside a whole blob fails extent and build.
    let bad = cta_overrun_block(2, 31, 8);
    let data = blob(&[base_block(1), bad]);
    assert!(validated_extent(&data).is_err());
    assert!(build_from_edid_blocks(&data).is_err());
    assert!(matches!(
        parse_extension(&bad, 1),
        Err(EdidError::BadDataBlock { .. })
    ));
    // Tag-7 extended block with zero length is malformed even in-bounds.
    let bad7 = cta_overrun_block(7, 0, 32);
    assert!(matches!(
        parse_cta_block(&bad7),
        Err(EdidError::BadDataBlock { .. })
    ));
    // dtd_off itself out of range (0..4 and >127 impossible in u8 >127
    // is encodable up to 255).
    for dtd_off in [0u8, 1, 3, 128, 200, 255] {
        let blk = cta_overrun_block(2, 0, dtd_off);
        assert!(
            matches!(parse_cta_block(&blk), Err(EdidError::BadCta { .. })),
            "dtd_off={dtd_off} must be BadCta"
        );
    }
}

#[test]
fn duplicate_vics_dedupe() {
    // Within one CTA: parse layer keeps raw VIC bytes (incl. duplicates
    // and native-bit variants), mode layer dedupes on timing.
    let cta = cta_block(&[97, 97, 0x80 | 97, 4, 4, 16], &[]);
    let parsed = parse_cta_block(&cta).unwrap();
    assert_eq!(parsed.vic_count, 6);
    let data = blob(&[base_block(1), cta]);
    let list = build_from_edid_blocks(&data).unwrap();
    assert_list_invariants(&list);
    assert_eq!(count_mode(&list, 3840, 2160, 60), 1, "VIC97 x3 -> one mode");
    assert_eq!(count_mode(&list, 1280, 720, 60), 1, "VIC4 x2 -> one mode");
    // VIC 16 is 1920x1080@60: collides with the base DTD, still one mode
    // and the preferred entry stays the base DTD.
    assert_eq!(count_mode(&list, 1920, 1080, 60), 1);
    assert_eq!(
        list.preferred().map(|m| (m.width, m.height)),
        Some((1920, 1080))
    );

    // Distinct VIC bytes with identical timing (2 and 3: 720x480@60)
    // dedupe to a single mode.
    let data = blob(&[base_block(1), cta_block(&[2, 3], &[])]);
    let list = build_from_edid_blocks(&data).unwrap();
    assert_eq!(count_mode(&list, 720, 480, 60), 1);

    // Across two CTA extensions: second block's VICs merge, repeats do
    // not grow the list. Expected distinct timings computed here from
    // the public VIC table oracle, minus collisions with base modes.
    let vics_a = [4u8, 31];
    let vics_b = [97u8, 4, 19];
    let data = blob(&[
        base_block(2),
        cta_block(&vics_a, &[]),
        cta_block(&vics_b, &[]),
    ]);
    let list = build_from_edid_blocks(&data).unwrap();
    assert_list_invariants(&list);
    let mut expected: Vec<(u32, u32, u32, bool)> = vec![
        (1920, 1080, 60, false), // base DTD (also absorbs VIC16-like/standard)
        (640, 480, 60, false),   // established
        (800, 600, 60, false),   // established
    ];
    for vic in vics_a.iter().chain(vics_b.iter()) {
        let (w, h, hz, _pclk, inter) = vic_timing(*vic).unwrap();
        let key = (w, h, hz, inter);
        if !expected.contains(&key) {
            expected.push(key);
        }
    }
    assert_eq!(list.len(), expected.len(), "oracle={expected:?}");
    for key in &expected {
        assert_eq!(count_mode(&list, key.0, key.1, key.2), 1, "key {key:?}");
    }
}

#[test]
fn max_modes_boundary_via_cta_dtds() {
    // Many unique CTA DTDs across many extensions: the list stops at
    // exactly MAX_MODES, keeps insertion order, preferred stays first.
    let mut blocks = vec![base_block(12)];
    let mut next_width = 1000u32;
    for _ in 0..12 {
        let widths: Vec<u32> = (0..6).map(|k| next_width + k * 16).collect();
        next_width += 6 * 16;
        blocks.push(cta_block(&[], &widths));
    }
    let data = blob(&blocks);
    assert_eq!(validated_extent(&data), Ok(13 * EDID_BLOCK_LEN));
    let list = build_from_edid_blocks(&data).unwrap();
    assert_list_invariants(&list);
    // Absolute pin (not the constant): raising MAX_MODES must go RED.
    assert_eq!(MAX_MODES, 64);
    assert_eq!(list.len(), 64);
    assert_eq!(
        list.preferred().map(|m| (m.width, m.height, m.refresh_hz)),
        Some((1920, 1080, 60))
    );
    // Base contributes 3 distinct modes (DTD + 2 established; the
    // standard timing dedupes against the DTD), so CTA DTD widths fill
    // slots 3..64 in order and anything past the cap is absent.
    assert_eq!(list.get(3).map(|m| m.width), Some(1000));
    let last_in = list.get(63).expect("cap slot filled");
    assert_eq!(last_in.width, 1000 + 60 * 16);
    // Width-only absence past the cap (CTA DTD refresh derives from the
    // fixed pixel clock, so it is not 60 for narrow widths).
    assert!((0..list.len()).all(|i| list.get(i).map(|m| m.width) != Some(last_in.width + 16)));
    // A duplicate of an early mode at the cap still dedupes (no growth,
    // no eviction): rebuild with the first CTA repeated at the end.
    let mut again = blocks.clone();
    again.push(cta_block(&[], &[1000]));
    let data = blob(&again);
    // declared count is still 12, so the 14th block is trailing/ignored.
    let list = build_from_edid_blocks(&data).unwrap();
    assert_eq!(list.len(), 64);
    assert_eq!(
        (0..list.len())
            .filter(|&i| list.get(i).map(|m| m.width) == Some(1000))
            .count(),
        1
    );
}

/// Independent CTA data-block walk: re-derives block boundaries from
/// raw bytes and asserts a successfully parsed block stays in bounds.
fn assert_cta_walk_in_bounds(blk: &[u8]) {
    let dtd_off = blk[2] as usize;
    let mut off = 4usize;
    while off < dtd_off {
        let header = blk[off];
        let len = (header & 0x1f) as usize;
        assert!(off + 1 + len <= dtd_off, "datablock escapes collection");
        off += 1 + len;
    }
    assert_eq!(off, dtd_off, "walk must land exactly on dtd_off");
}

#[test]
fn random_and_mutation_sweep_invariants() {
    let valid = blob(&[
        base_block(2),
        cta_block(&[97, 4, 31], &[1600]),
        cta_block(&[19, 4], &[]),
    ]);
    let mut rng = XorShift::new(0xED1D_0001);
    // Pure random buffers of every shape: never panic; any Ok extent
    // agrees with validate_edid and the declared byte.
    for _ in 0..400 {
        let len = rng.below(700);
        let mut buf = vec![0u8; len];
        for b in buf.iter_mut() {
            *b = rng.byte();
        }
        let _ = parse_cta_block(&buf);
        let _ = parse_extension(&buf, 1);
        match validated_extent(&buf) {
            Ok(ext) => {
                assert!(len >= EDID_BLOCK_LEN);
                assert_eq!(ext, EDID_BLOCK_LEN * (1 + buf[126] as usize));
                assert!(((ext - EDID_BLOCK_LEN) / EDID_BLOCK_LEN) as u8 == buf[126]);
                let (base, n) = validate_edid(&buf).unwrap();
                assert_eq!(n, buf[126] as usize);
                assert_eq!(base.extension_count, buf[126]);
                let blocks = validated_blocks_for_extent(&buf).unwrap();
                assert_eq!(usize::from(blocks) * EDID_BLOCK_LEN, ext);
                let list = build_from_edid_blocks(&buf).unwrap();
                assert_list_invariants(&list);
            }
            Err(_) => assert!(build_from_edid_blocks(&buf).is_err()),
        }
    }
    // Seeded mutations of a valid blob: bit flips, truncations,
    // declared-count edits (with base checksum re-fixed), block swaps.
    for iter in 0..600 {
        let mut m = valid.clone();
        match rng.below(5) {
            0 => {
                let i = rng.below(m.len());
                m[i] ^= 1u8 << rng.below(8);
            }
            1 => {
                let cut = rng.below(m.len() + 1);
                m.truncate(cut);
            }
            2 => {
                m[126] = rng.byte();
                let (lo, hi) = (0usize, EDID_BLOCK_LEN);
                fix_checksum(&mut m[lo..hi]);
            }
            3 => {
                m.swap(
                    EDID_BLOCK_LEN + rng.below(EDID_BLOCK_LEN),
                    2 * EDID_BLOCK_LEN + rng.below(EDID_BLOCK_LEN),
                );
            }
            _ => {
                let i = rng.below(m.len());
                m[i] = rng.byte();
            }
        }
        match validated_extent(&m) {
            Ok(ext) => {
                assert_eq!(ext, EDID_BLOCK_LEN * (1 + m[126] as usize), "iter {iter}");
                // Every validated block independently checksums.
                for b in 0..(ext / EDID_BLOCK_LEN) {
                    let blk = &m[b * EDID_BLOCK_LEN..(b + 1) * EDID_BLOCK_LEN];
                    assert!(checksum_ok(blk), "iter {iter} block {b}");
                    if b > 0 && blk[0] == 0x02 {
                        if let Extension::Cta(cta) = parse_extension(blk, b).unwrap() {
                            assert!(cta.vic_count <= MAX_CTA_VICS);
                            assert_cta_walk_in_bounds(blk);
                        }
                    }
                }
                let list = build_from_edid_blocks(&m).unwrap();
                assert_list_invariants(&list);
            }
            Err(_) => assert!(build_from_edid_blocks(&m).is_err(), "iter {iter}"),
        }
    }
    // Random CTA blocks with a valid checksum: parse is total, and any
    // Ok result keeps counts bounded and the walk in-bounds.
    let mut rng = XorShift::new(0xED1D_0002);
    for _ in 0..400 {
        let mut blk = [0u8; EDID_BLOCK_LEN];
        for b in blk.iter_mut() {
            *b = rng.byte();
        }
        blk[0] = 0x02;
        fix_checksum(&mut blk);
        if let Ok(cta) = parse_cta_block(&blk) {
            assert!(cta.vic_count <= MAX_CTA_VICS);
            assert!(cta.dtd_count <= MAX_CTA_DTDS);
            assert_cta_walk_in_bounds(&blk);
        }
        let _ = parse_extension(&blk, 7);
    }
}
