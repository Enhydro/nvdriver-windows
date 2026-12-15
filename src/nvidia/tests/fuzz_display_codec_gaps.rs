//! Deterministic fuzz for the display-codec paths that had no fuzz
//! target yet (evidence `[V]`, offline only): `edid::validate_edid`
//! (whole-EDID composition oracle), `edid::monitor_name` /
//! `preferred_dtd` first-match scans (direct-struct and byte-level),
//! `dp_link_model::parse_receiver_caps` full oracle, the `LinkRate`
//! scalar table (`raw_mbps_per_lane` / `dpcd_code` / `next_lower` /
//! `max`), `StatusSample` constructors (`all_done` / `cr_progress` /
//! `cr_max_vs` / `eq_progress`), `handle_hpd` truth table, and
//! `hdmi_audio_model::ShortAudioDesc::is_lpcm`.
//!
//! Style matches the other suites: fixed xorshift seeds, no external
//! crates, bounded iterations, public APIs only. Oracles restate the
//! documented layouts independently of the implementations.

use nv_win_core::gpu::display::dp_link_model::{
    handle_hpd, parse_receiver_caps, DpcdError, HpdAction, HpdEvent, LaneAdjust, LaneStatusView,
    LinkRate, ReceiverCaps, StatusSample, AUX_RD_INTERVAL_US,
};
use nv_win_core::gpu::display::edid::{
    monitor_name, parse_base_block, parse_extension, preferred_dtd, validate_edid, BaseBlock,
    Descriptor, DetailedTiming, EdidError, RangeLimits, EDID_BLOCK_LEN, EDID_HEADER_MAGIC,
};
use nv_win_core::gpu::display::hdmi_audio_model::ShortAudioDesc;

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
    fn buffer(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.byte()).collect()
    }
    fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }
    fn u32v(&mut self) -> u32 {
        self.next_u64() as u32
    }
    fn boolean(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
}

fn fix_checksum(block: &mut [u8]) {
    assert_eq!(block.len(), EDID_BLOCK_LEN);
    block[127] = 0;
    let sum: u32 = block[..127].iter().map(|&b| u32::from(b)).sum();
    block[127] = ((256 - (sum % 256)) % 256) as u8;
}

fn valid_base(ext_count: u8) -> Vec<u8> {
    let mut block = vec![0xffu8; EDID_BLOCK_LEN];
    block[0..8].copy_from_slice(&EDID_HEADER_MAGIC);
    block[18] = 1;
    block[19] = 4;
    block[126] = ext_count;
    fix_checksum(&mut block);
    block
}

fn ext_block(tag: u8, fill: u8) -> Vec<u8> {
    let mut block = vec![fill; EDID_BLOCK_LEN];
    block[0] = tag;
    fix_checksum(&mut block);
    block
}

/// Composition oracle for `validate_edid` restated from its contract:
/// base must parse; at least `extension_count` further whole blocks
/// must be present; each of the first `extension_count` blocks must
/// pass `parse_extension` (block index i+1).
fn validate_oracle(buf: &[u8]) -> Result<(BaseBlock, usize), EdidError> {
    let base = parse_base_block(buf)?;
    let want = usize::from(base.extension_count);
    let have = buf.len().saturating_sub(EDID_BLOCK_LEN) / EDID_BLOCK_LEN;
    if have < want {
        return Err(EdidError::ShortBuffer { offset: buf.len() });
    }
    for i in 0..want {
        let off = EDID_BLOCK_LEN + i * EDID_BLOCK_LEN;
        parse_extension(&buf[off..off + EDID_BLOCK_LEN], i + 1)?;
    }
    Ok((base, want))
}

#[test]
fn fuzz_validate_edid_composition_oracle() {
    let mut rng = XorShift::new(0xC1);
    // Random buffers of every length: oracle agreement, never panic.
    for len in 0..=512usize {
        let buf = rng.buffer(len);
        assert_eq!(validate_edid(&buf), validate_oracle(&buf), "len {len}");
    }
    for _ in 0..128 {
        let ext_count = rng.below(4) as u8;
        let mut buf = valid_base(ext_count);
        // Append a random number of extension blocks (unknown tag 0x42,
        // checksum-valid) — sometimes one short, sometimes extra.
        let appended = rng.below(5);
        for i in 0..appended {
            buf.extend_from_slice(&ext_block(0x42, rng.byte()));
            let _ = i;
        }
        // Random trailing partial block.
        let tail = rng.below(64);
        buf.extend(rng.buffer(tail));
        assert_eq!(validate_edid(&buf), validate_oracle(&buf));
        // Every truncation of this EDID.
        for len in 0..buf.len() {
            assert_eq!(
                validate_edid(&buf[..len]),
                validate_oracle(&buf[..len]),
                "trunc {len}"
            );
        }
    }
    // Corrupt-checksum pins: unknown-tag block reports its own index;
    // a CTA-tagged block reports the hardcoded block 1 from
    // parse_cta_block (pinned as-is).
    let mut edid = valid_base(2);
    edid.extend_from_slice(&ext_block(0x42, 0x11));
    let mut bad2 = ext_block(0x42, 0x22);
    bad2[10] ^= 0xff; // break checksum of block index 2
    edid.extend_from_slice(&bad2);
    assert_eq!(
        validate_edid(&edid),
        Err(EdidError::BadChecksum { block: 2 })
    );
    let mut edid = valid_base(1);
    let mut cta = ext_block(0x02, 0x33);
    cta[10] ^= 0xff;
    edid.extend_from_slice(&cta);
    assert_eq!(
        validate_edid(&edid),
        Err(EdidError::BadChecksum { block: 1 })
    );
    // DisplayID-tagged (0x70) checksum-valid block counts as validated.
    let mut edid = valid_base(1);
    edid.extend_from_slice(&ext_block(0x70, 0x44));
    assert_eq!(validate_edid(&edid), validate_oracle(&edid));
    assert!(validate_edid(&edid).is_ok());
    // Base checksum corruption surfaces before any extension check.
    let mut edid = valid_base(1);
    edid.extend_from_slice(&ext_block(0x42, 0x55));
    edid[20] ^= 0xff;
    assert_eq!(
        validate_edid(&edid),
        Err(EdidError::BadChecksum { block: 0 })
    );
}

fn random_timing(rng: &mut XorShift) -> DetailedTiming {
    DetailedTiming {
        pixel_clock_khz: rng.u32v(),
        hactive: rng.u32v(),
        hblank: rng.u32v(),
        hsync_offset: rng.u32v(),
        hsync_width: rng.u32v(),
        hsync_positive: rng.boolean(),
        vactive: rng.u32v(),
        vblank: rng.u32v(),
        vsync_offset: rng.u32v(),
        vsync_width: rng.u32v(),
        vsync_positive: rng.boolean(),
        interlaced: rng.boolean(),
        hsize_mm: rng.u32v(),
        vsize_mm: rng.u32v(),
    }
}

#[test]
fn fuzz_monitor_name_and_preferred_dtd_scans() {
    let mut rng = XorShift::new(0xC2);
    // Direct-struct oracle: first MonitorName / first Detailed wins.
    for _ in 0..512 {
        let mut base = parse_base_block(&valid_base(0)).expect("fixture base");
        let mut names: [[u8; 13]; 4] = [[0; 13]; 4];
        for d in names.iter_mut() {
            for b in d.iter_mut() {
                *b = rng.byte();
            }
        }
        let timings = [random_timing(&mut rng), random_timing(&mut rng)];
        for slot in base.descriptors.iter_mut().enumerate() {
            let (i, d) = slot;
            *d = match rng.below(5) {
                0 => Descriptor::Detailed(timings[i % 2]),
                1 => Descriptor::MonitorName(names[i]),
                2 => Descriptor::MonitorSerial(names[i]),
                3 => Descriptor::RangeLimits(RangeLimits {
                    min_v_hz: rng.byte(),
                    max_v_hz: rng.byte(),
                    min_h_khz: rng.byte(),
                    max_h_khz: rng.byte(),
                    max_pclk_mhz: rng.byte(),
                }),
                _ => Descriptor::Reserved,
            };
        }
        let want_name = base.descriptors.iter().find_map(|d| match d {
            Descriptor::MonitorName(n) => Some(*n),
            _ => None,
        });
        let want_dtd = base.descriptors.iter().find_map(|d| match d {
            Descriptor::Detailed(t) => Some(*t),
            _ => None,
        });
        assert_eq!(monitor_name(&base), want_name);
        assert_eq!(preferred_dtd(&base), want_dtd);
    }
    // Byte-level: 0xFC descriptors and nonzero-pclk DTD descriptors in a
    // real base block; parsed scans must match the planted payloads
    // (the raw 13 text bytes follow the tag byte at descriptor +5).
    for fc_slot in 0..4usize {
        for dtd_slot in 0..4usize {
            let mut block = valid_base(0);
            block[54..126].fill(0); // zero descriptors: Reserved unless planted
            let name_bytes: [u8; 13] = *b"HELLO-MONITOR";
            let fc_off = 54 + fc_slot * 18;
            block[fc_off..fc_off + 5].copy_from_slice(&[0, 0, 0, 0xfc, 0]);
            block[fc_off + 5..fc_off + 18].copy_from_slice(&name_bytes);
            if dtd_slot != fc_slot {
                let dtd_off = 54 + dtd_slot * 18;
                block[dtd_off] = 0x40; // pclk low byte nonzero => Detailed
                block[dtd_off + 1] = 0x9a;
            }
            fix_checksum(&mut block);
            let base = parse_base_block(&block).expect("planted base parses");
            if dtd_slot != fc_slot {
                assert_eq!(monitor_name(&base), Some(name_bytes), "fc {fc_slot}");
                assert!(preferred_dtd(&base).is_some(), "dtd {dtd_slot}");
            } else {
                // Same slot: the FC plant overwrote the DTD plant, so
                // the name scan still finds it and no DTD exists.
                assert_eq!(monitor_name(&base), Some(name_bytes));
                assert_eq!(preferred_dtd(&base), None);
            }
        }
    }
}

#[test]
fn fuzz_link_rate_scalars_and_status_samples() {
    let table = [
        (LinkRate::Rbr, 1620u32, 0x06u8),
        (LinkRate::Hbr, 2700, 0x0a),
        (LinkRate::Hbr2, 5400, 0x14),
        (LinkRate::Hbr3, 8100, 0x1e),
    ];
    for (i, &(rate, mbps, code)) in table.iter().enumerate() {
        assert_eq!(rate.raw_mbps_per_lane(), mbps);
        assert_eq!(rate.dpcd_code(), code);
        if i > 0 {
            assert!(table[i - 1].0 < rate, "rates strictly increasing");
        }
    }
    assert_eq!(LinkRate::max(), LinkRate::Hbr3);
    assert_eq!(LinkRate::Rbr.next_lower(), None);
    assert_eq!(LinkRate::Hbr.next_lower(), Some(LinkRate::Rbr));
    assert_eq!(LinkRate::Hbr2.next_lower(), Some(LinkRate::Hbr));
    assert_eq!(LinkRate::Hbr3.next_lower(), Some(LinkRate::Hbr2));
    // Walking next_lower from max visits every rate strictly descending.
    let mut seen = Vec::new();
    let mut cur = Some(LinkRate::max());
    while let Some(r) = cur {
        seen.push(r);
        cur = r.next_lower();
    }
    assert_eq!(
        seen,
        vec![LinkRate::Hbr3, LinkRate::Hbr2, LinkRate::Hbr, LinkRate::Rbr]
    );

    // StatusSample constructors, field-exact (vs passes through unclamped).
    let zero_adj = LaneAdjust {
        vs: 0,
        pe: 0,
        max_vs: false,
        max_pe: false,
    };
    let all = StatusSample::all_done();
    assert_eq!(
        all.status,
        LaneStatusView {
            cr_done_mask: 0x0f,
            eq_done_mask: 0x0f,
            symbol_lock_mask: 0x0f,
            interlane_align: true,
            link_status_updated: false,
        }
    );
    assert_eq!(all.adjust, [zero_adj; 4]);
    for vs in [0u8, 1, 3, 4, 255] {
        let s = StatusSample::cr_progress(vs);
        assert_eq!(s.status.cr_done_mask, 0);
        assert_eq!(s.status.eq_done_mask, 0);
        assert!(!s.status.interlane_align);
        assert_eq!(s.adjust[0].vs, vs);
        assert!(s.adjust.iter().all(|a| *a
            == LaneAdjust {
                vs,
                pe: 0,
                max_vs: false,
                max_pe: false
            }));
    }
    let mut want_max = StatusSample::cr_progress(3);
    want_max.adjust = [LaneAdjust {
        vs: 3,
        pe: 0,
        max_vs: true,
        max_pe: false,
    }; 4];
    assert_eq!(StatusSample::cr_max_vs(), want_max);
    let mut want_eq = StatusSample::all_done();
    want_eq.status.eq_done_mask = 0;
    want_eq.status.symbol_lock_mask = 0;
    want_eq.status.interlane_align = false;
    assert_eq!(StatusSample::eq_progress(), want_eq);
}

fn caps_oracle(dpcd: &[u8]) -> Result<ReceiverCaps, DpcdError> {
    let byte = |a: usize| {
        dpcd.get(a)
            .copied()
            .ok_or(DpcdError::ShortBlock { offset: a })
    };
    let rev = byte(0x000)?;
    let rate = match byte(0x001)? {
        0x06 => LinkRate::Rbr,
        0x0a => LinkRate::Hbr,
        0x14 => LinkRate::Hbr2,
        0x1e => LinkRate::Hbr3,
        _ => return Err(DpcdError::BadRate { offset: 0x001 }),
    };
    let lc = byte(0x002)?;
    let lanes = lc & 0x1f;
    if lanes != 1 && lanes != 2 && lanes != 4 {
        return Err(DpcdError::BadLaneCount { offset: 0x002 });
    }
    let misc = byte(0x003)?;
    let interval = byte(0x00e)? & 0x7f;
    Ok(ReceiverCaps {
        dpcd_rev: rev,
        max_rate: rate,
        max_lanes: lanes,
        enhanced_framing: lc & 0x80 != 0,
        tps3: lc & 0x40 != 0,
        tps4: misc & 0x80 != 0,
        downspread: misc & 0x01 != 0,
        aux_interval_us: u32::from(interval) * AUX_RD_INTERVAL_US,
    })
}

#[test]
fn fuzz_parse_receiver_caps_oracle_and_hpd_table() {
    let mut rng = XorShift::new(0xC3);
    for len in 0..=40usize {
        let buf = rng.buffer(len);
        assert_eq!(parse_receiver_caps(&buf), caps_oracle(&buf), "len {len}");
    }
    for _ in 0..512 {
        let len = 15 + rng.below(32);
        let buf = rng.buffer(len);
        assert_eq!(parse_receiver_caps(&buf), caps_oracle(&buf));
    }
    // Every rate code and lane-count byte exhaustively (other bytes
    // planted valid: downspread/TPS4 byte 0, interval byte max).
    for code in 0..=255u8 {
        for lc in [0u8, 1, 2, 3, 4, 5, 0x1f, 0x80, 0x81, 0x84, 0xff] {
            let mut buf = [0u8; 16];
            buf[0x001] = code;
            buf[0x002] = lc;
            buf[0x00e] = 0xff;
            assert_eq!(
                parse_receiver_caps(&buf),
                caps_oracle(&buf),
                "code {code:#x} lc {lc:#x}"
            );
        }
    }
    // HPD truth table (post-BUG-1 rule per reviewed lane commit 00049e3b,
    // docs/DP_LINK_MODEL.md): long pulse
    // always reprobes; a short pulse containing the automated-test bit
    // (0x02, DPCD_IRQ_AUTOMATED_TEST) or exactly the CP-only vector (0x04,
    // DPCD_IRQ_CP_IRQ) is Ignore; otherwise Retrain iff link_status_updated.
    for updated in [false, true] {
        assert_eq!(handle_hpd(HpdEvent::LongPulse, updated), HpdAction::Reprobe);
    }
    for irq in 0..=255u8 {
        let want_updated = if irq & 0x02 != 0 || irq == 0x04 {
            HpdAction::Ignore
        } else {
            HpdAction::Retrain
        };
        assert_eq!(
            handle_hpd(HpdEvent::ShortPulse { irq_vector: irq }, true),
            want_updated,
            "irq {irq}"
        );
        assert_eq!(
            handle_hpd(HpdEvent::ShortPulse { irq_vector: irq }, false),
            HpdAction::Ignore,
            "irq {irq}"
        );
    }
    // is_lpcm: format_code == 1 exactly, other fields irrelevant.
    let mut rng = XorShift::new(0xC4);
    for code in 0..=255u8 {
        let sad = ShortAudioDesc {
            format_code: code,
            max_channels: rng.byte(),
            freq_bitmap: rng.byte(),
            detail: rng.byte(),
        };
        assert_eq!(sad.is_lpcm(), code == 1, "format {code}");
    }
}
