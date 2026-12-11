//! Property/fuzz hardening for the gate-5/6 pure models (ticket
//! C-21 part 2). Evidence `[V]` offline only: deterministic seeded
//! sweeps, no hardware, oracle assertions restated from the cited
//! contracts (nouveau watermark integer math, journal 16 B layout,
//! DPCD status/adjust bit fields, RAMHT hash/probe, RM sequence
//! error precedence and rollback mapping). Malformed inputs must
//! fail closed or return typed errors — never panic, never leak a
//! half-applied state (failed inserts/records change nothing).

use std::collections::BTreeMap;

use nv_win_core::gpu::display::dp_sink_eval::{
    decode_adjust_request, decode_lane_status, eval_cr_done, eval_eq_done, next_drive_levels,
    AdjustReq, MAX_SINK_LANES,
};
use nv_win_core::gpu::display::dp_stream_params::{
    compute_dp_stream_watermark, dp1_symbol_rate_hz, DpStreamError, DpStreamTiming,
    INCREASED_WATERMARK_LIMIT, TU_SIZE, VALID_SYMBOL_RATES_HZ, WATERMARK_LIMIT,
};
use nv_win_core::gpu::display::evo_channel_model::EvoChannelKind;
use nv_win_core::gpu::display::evo_ctxdma_model::{
    ramht_context, ramht_hash, DisplayRamht, RamhtError, GA102_RAMHT_ENTRIES, RAMHT_ENTRY_BYTES,
};
use nv_win_core::gpu::display::gate5_journal::{
    decode_entry, decode_journal, encode_entry, encode_journal, step_id_valid, Gate5Journal,
    JournalEntry, JournalStatus, JOURNAL_BYTES, JOURNAL_CAP, JOURNAL_ENTRY_BYTES,
};
use nv_win_core::gpu::display::gate5_rm_sequence_model::{
    plan_sequence, rollback_plan, PlanError, SequenceInputs, StepKind, SupervisorMode, TrainType,
    DFP_SIGNAL_DP, DPCD_SET_POWER_ADDR, DPCD_SET_POWER_D3, DP_CMD_DISABLE_LINK_CONFIG,
    MAIN_LINK_POWER_DOWN, MAX_STEPS, MONITOR_POWER_OFF,
};

/// Tiny deterministic xorshift64 PRNG (fixed seeds; no external crates).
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
    fn u32v(&mut self) -> u32 {
        self.next_u64() as u32
    }
    fn u64v(&mut self) -> u64 {
        self.next_u64()
    }
    fn boolean(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
    fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len())]
    }
}

// ---------------------------------------------------------------------
// dp_stream_params
// ---------------------------------------------------------------------

#[test]
fn dp1_symbol_rate_hz_oracle() {
    // DPCD link-BW code x 27 MHz (DP1): 0x06/0x0a/0x14/0x1e only.
    let oracle: [(u32, u64); 4] = [
        (0x06, 162_000_000),
        (0x0a, 270_000_000),
        (0x14, 540_000_000),
        (0x1e, 810_000_000),
    ];
    for code in 0u32..=512 {
        let want = oracle.iter().find(|(c, _)| *c == code).map(|(_, r)| *r);
        assert_eq!(dp1_symbol_rate_hz(code), want, "code {code:#x}");
    }
    assert_eq!(dp1_symbol_rate_hz(u32::MAX), None);
    assert_eq!(dp1_symbol_rate_hz(0), None);
    // Every valid symbol rate round-trips through some DP1 code or is
    // a documented DP2 nominal rate in the valid table.
    for (code, _) in oracle {
        assert!(VALID_SYMBOL_RATES_HZ.contains(&dp1_symbol_rate_hz(code).unwrap()));
    }
}

fn stream_timing_1080p() -> DpStreamTiming {
    DpStreamTiming {
        pixel_clock_hz: 148_500_000,
        surface_width: 1920,
        raster_width: 2200,
        bits_per_component: 8,
        enhanced_framing: true,
        increased_watermark: false,
    }
}

#[test]
fn dp_stream_watermark_anchor_and_malformed_sweep() {
    // Anchor vector worked from the nouveau integer math (also the
    // module's own hand-computed test): HBR2 x1 clamps wm to LIMIT.
    let t = stream_timing_1080p();
    let p = compute_dp_stream_watermark(&t, 540_000_000, 1).unwrap();
    assert_eq!(p.watermark, WATERMARK_LIMIT);
    assert_eq!(p.tu_size, TU_SIZE);
    assert_eq!(p.h_blank_sym, 947);
    assert_eq!(p.v_blank_sym, 6796);
    let p4 = compute_dp_stream_watermark(&t, 810_000_000, 4).unwrap();
    assert_eq!(p4.watermark, WATERMARK_LIMIT);

    let mut rng = XorShift::new(0x6666_0001);
    let rates: [u64; 10] = [
        0,
        1,
        162_000_000,
        270_000_000,
        540_000_000,
        810_000_000,
        2_000_000_000,
        123_456_789,
        540_000_001,
        u64::MAX,
    ];
    for _ in 0..4000 {
        let surface = *rng.pick(&[0u32, 1, 59, 60, 61, 1920, 4096, u32::MAX]);
        let raster = match rng.below(5) {
            0 => surface,
            1 => surface.saturating_sub(1),
            2 => surface.saturating_add(280),
            3 => surface.saturating_add(rng.below(2000) as u32),
            _ => rng.u32v(),
        };
        let timing = DpStreamTiming {
            pixel_clock_hz: match rng.below(5) {
                0 => 0,
                1 => 148_500_000,
                2 => rng.u64v() % 2_000_000_000,
                3 => u64::MAX,
                _ => 1 + rng.u64v() % 100_000_000,
            },
            surface_width: surface,
            raster_width: raster,
            bits_per_component: *rng.pick(&[0u32, 1, 8, 10, 12, 255, u32::MAX]),
            enhanced_framing: rng.boolean(),
            increased_watermark: rng.boolean(),
        };
        let rate = *rng.pick(&rates);
        let lanes = *rng.pick(&[0u32, 1, 2, 3, 4, 5, 8, 255, u32::MAX]);
        // First-stage error precedence (documented in the fn):
        // InvalidInput (zeros) -> UnknownLinkRate -> Overflow (raster).
        let first_stage: Option<DpStreamError> = if timing.pixel_clock_hz == 0
            || lanes == 0
            || timing.bits_per_component == 0
            || rate == 0
        {
            Some(DpStreamError::InvalidInput)
        } else if !VALID_SYMBOL_RATES_HZ.contains(&rate) {
            Some(DpStreamError::UnknownLinkRate)
        } else if timing.raster_width < timing.surface_width {
            Some(DpStreamError::Overflow)
        } else {
            None
        };
        let got = compute_dp_stream_watermark(&timing, rate, lanes);
        if let Some(e) = first_stage {
            assert_eq!(got, Err(e), "t={timing:?} rate={rate} lanes={lanes}");
        } else if let Ok(p) = got {
            // Success invariants: TU fixed, watermark within the
            // documented [limit, 39] window, hblank fits blanking.
            assert_eq!(p.tu_size, TU_SIZE);
            let limit = if timing.increased_watermark {
                INCREASED_WATERMARK_LIMIT
            } else {
                WATERMARK_LIMIT
            };
            assert!(
                p.watermark >= limit && p.watermark <= 39,
                "wm={} limit={limit}",
                p.watermark
            );
            let capacity = (u128::from(timing.raster_width - timing.surface_width)
                * u128::from(rate))
                / u128::from(timing.pixel_clock_hz);
            assert!(
                u128::from(p.h_blank_sym) <= capacity,
                "hblank exceeds capacity"
            );
        }
    }
}

#[test]
fn dp_stream_watermark_lane_shape_is_quadratic_not_monotonic() {
    // The nouveau formula's watermark_f term is quadratic in
    // ratioF (peaks near ratioF = PF/2), so the watermark is NOT
    // monotonic in lanes: at 1 lane ratioF nears PF (wm_f -> small,
    // clamped at the limit), at 2 lanes it peaks. Pin the shape
    // with a worked counterexample plus determinism.
    let t = DpStreamTiming {
        pixel_clock_hz: 284_278_285,
        surface_width: 5424,
        raster_width: 6142,
        bits_per_component: 8,
        enhanced_framing: false,
        increased_watermark: true,
    };
    let w1 = compute_dp_stream_watermark(&t, 1_000_000_000, 1).unwrap();
    let w2 = compute_dp_stream_watermark(&t, 1_000_000_000, 2).unwrap();
    let w4 = compute_dp_stream_watermark(&t, 1_000_000_000, 4).unwrap();
    assert_eq!(w1.watermark, 22, "1-lane clamps at increased limit");
    assert_eq!(w2.watermark, 26, "2-lane quadratic peak");
    assert_eq!(w4.watermark, 22);
    assert!(w2.watermark > w1.watermark && w2.watermark > w4.watermark);
    // Determinism: identical inputs -> identical outputs.
    assert_eq!(
        compute_dp_stream_watermark(&t, 1_000_000_000, 2).unwrap(),
        w2
    );

    // Seeded sweep: whenever lanes 1/2/4 all succeed, outputs are
    // deterministic and within bounds (shape itself is regime-
    // dependent per the quadratic above, so no ordering is imposed).
    let mut rng = XorShift::new(0x6666_0002);
    let mut compared = 0;
    for _ in 0..2000 {
        let surface = 640 + rng.below(5000) as u32;
        let timing = DpStreamTiming {
            pixel_clock_hz: 50_000_000 + rng.u64v() % 1_000_000_000,
            surface_width: surface,
            raster_width: surface + 100 + rng.below(2000) as u32,
            bits_per_component: *rng.pick(&[6u32, 8, 10, 12]),
            enhanced_framing: rng.boolean(),
            increased_watermark: rng.boolean(),
        };
        let rate = *rng.pick(&VALID_SYMBOL_RATES_HZ);
        let a = compute_dp_stream_watermark(&timing, rate, 2);
        let b = compute_dp_stream_watermark(&timing, rate, 2);
        assert_eq!(a, b, "compute must be deterministic");
        if let Ok(p) = a {
            compared += 1;
            assert!(p.watermark <= 39);
        }
    }
    assert!(compared > 50, "sweep must hit Ok cases, got {compared}");
}

// ---------------------------------------------------------------------
// gate5_journal codec + ring
// ---------------------------------------------------------------------

fn journal_statuses() -> [JournalStatus; 9] {
    [
        JournalStatus::Intent,
        JournalStatus::Ok,
        JournalStatus::Failed,
        JournalStatus::SkippedBudget,
        JournalStatus::SkippedDependency,
        JournalStatus::Held,
        JournalStatus::SealedClean,
        JournalStatus::SealedLeaked,
        JournalStatus::SealedHeld,
    ]
}

#[test]
fn journal_entry_codec_layout_oracle_and_malformed_sweep() {
    // step-id space: forward 0..=13, undo 16..=31.
    for id in 0u32..=300 {
        let want = id <= 13 || (16..=31).contains(&id);
        assert_eq!(step_id_valid(id as u16), want, "id {id}");
    }
    assert!(!step_id_valid(14) && !step_id_valid(15) && !step_id_valid(32));

    let mut rng = XorShift::new(0x6666_1001);
    // Hand-laid oracle bytes for one entry.
    let e = JournalEntry::new(0x1122_3344, 17, JournalStatus::Failed, 250, 0xcafe);
    let mut buf = [0xaa_u8; 16];
    assert_eq!(encode_entry(&e, &mut buf), 16);
    assert_eq!(&buf[0..4], &0x1122_3344u32.to_le_bytes());
    assert_eq!(&buf[4..6], &17u16.to_le_bytes());
    assert_eq!(buf[6], 2); // Failed code
    assert_eq!(buf[7], 0); // reserved
    assert_eq!(&buf[8..12], &250u32.to_le_bytes());
    assert_eq!(&buf[12..16], &0xcafeu32.to_le_bytes());
    assert_eq!(decode_entry(&buf), Some(e));
    // Short output buffer: writes nothing, returns 0.
    let mut short = [0x55u8; 15];
    assert_eq!(encode_entry(&e, &mut short), 0);
    assert!(short.iter().all(|&b| b == 0x55));

    // Random valid entries round-trip; status codes are 0..=8 dense.
    for code in 0..=8u32 {
        assert_eq!(JournalStatus::from_code(code).unwrap().code(), code);
    }
    assert_eq!(JournalStatus::from_code(9), None);
    assert_eq!(JournalStatus::from_code(u32::MAX), None);
    for _ in 0..3000 {
        let entry = JournalEntry::new(
            rng.u32v(),
            *rng.pick(&[0u16, 13, 16, 31]),
            *rng.pick(&journal_statuses()),
            rng.u32v(),
            rng.u32v(),
        );
        let mut b = [0u8; 16];
        assert_eq!(encode_entry(&entry, &mut b), 16);
        assert_eq!(decode_entry(&b), Some(entry));
        // Any prefix shorter than 16 bytes is malformed.
        for n in 0..16 {
            assert_eq!(decode_entry(&b[..n]), None, "prefix {n}");
        }
    }
    // Arbitrary bytes: never panic; decoded entries re-encode stably
    // and satisfy the validity invariants by construction.
    for _ in 0..4000 {
        let mut b = [0u8; 16];
        for x in b.iter_mut() {
            *x = rng.byte();
        }
        if let Some(d) = decode_entry(&b) {
            assert!(step_id_valid(d.step_id));
            let mut re = [0u8; 16];
            assert_eq!(encode_entry(&d, &mut re), 16);
            assert_eq!(re[7], 0);
            assert_eq!(decode_entry(&re), Some(d));
        }
        // Single-bit corruptions of a valid entry: still no panic,
        // and a reserved-byte flip is always rejected.
        let valid = JournalEntry::new(7, 3, JournalStatus::Ok, 9, 9);
        let mut vb = [0u8; 16];
        encode_entry(&valid, &mut vb);
        vb[7] ^= 1;
        assert_eq!(decode_entry(&vb), None);
    }
}

#[test]
fn journal_ring_wrap_seal_and_last_unclosed_model() {
    let mut rng = XorShift::new(0x6666_1002);
    // Deterministic wrap: 200 records keep the newest 64 chronologically.
    let mut j = Gate5Journal::new();
    assert!(j.is_empty() && j.total_written() == 0);
    for i in 0..200u32 {
        let st = if i % 2 == 0 {
            JournalStatus::Intent
        } else {
            JournalStatus::Ok
        };
        // Pairs share a step id: even seq = Intent(step), odd = outcome.
        assert_eq!(j.record(((i / 2) % 14) as u16, st, i, i * 2), Some(i));
    }
    assert_eq!(j.len(), JOURNAL_CAP);
    assert_eq!(j.total_written(), 200);
    assert_eq!(j.get(0).unwrap().seq, 200 - JOURNAL_CAP as u32);
    assert_eq!(j.get(JOURNAL_CAP - 1).unwrap().seq, 199);
    assert_eq!(j.get(JOURNAL_CAP), None);
    assert_eq!(j.last_unclosed(), None, "pairs all closed");

    // Random op sequences vs a Vec model (retained window).
    for _trial in 0..60 {
        let mut j = Gate5Journal::new();
        let mut model: Vec<JournalEntry> = Vec::new();
        let mut sealed: Option<JournalStatus> = None;
        for _ in 0..300 {
            let step = rng.below(40) as u16; // includes invalid ids: ring stores, codec rejects later
            let st = *rng.pick(&journal_statuses());
            let elapsed = rng.u32v();
            let detail = rng.u32v();
            let seq_before = j.total_written();
            let got = j.record(step, st, elapsed, detail);
            if sealed.is_some() {
                assert_eq!(got, None, "record after seal must be refused");
            } else {
                assert_eq!(got, Some(seq_before));
                model.push(JournalEntry::new(seq_before, step, st, elapsed, detail));
                if st.is_sealed() {
                    sealed = Some(st);
                }
            }
            assert_eq!(j.len(), model.len().min(JOURNAL_CAP));
            assert_eq!(j.sealed(), sealed);
        }
        // Retained window equals the model's tail, chronological.
        let tail = &model[model.len().saturating_sub(JOURNAL_CAP)..];
        assert_eq!(j.len(), tail.len());
        for (i, e) in tail.iter().enumerate() {
            assert_eq!(j.get(i), Some(*e), "idx {i}");
        }
        // last_unclosed oracle over the retained window.
        let mut want = None;
        for (i, e) in tail.iter().enumerate() {
            if e.status == JournalStatus::Intent
                && !tail[i + 1..]
                    .iter()
                    .any(|l| l.step_id == e.step_id && l.status != JournalStatus::Intent)
            {
                want = Some(*e);
            }
        }
        assert_eq!(j.last_unclosed(), want);
    }
}

#[test]
fn journal_decode_journal_accounting_sweep() {
    let mut rng = XorShift::new(0x6666_1003);
    // Round-trip: journal -> encode -> decode preserves retained entries.
    let mut j = Gate5Journal::new();
    for i in 0..30u32 {
        let st = if i % 3 == 0 {
            JournalStatus::Intent
        } else {
            JournalStatus::Ok
        };
        j.record((i % 14) as u16, st, i * 10, i).unwrap();
    }
    j.record(31, JournalStatus::SealedClean, 999, 0).unwrap();
    let mut dump = [0u8; JOURNAL_BYTES];
    let n = encode_journal(&j, &mut dump);
    assert_eq!(n, 31 * JOURNAL_ENTRY_BYTES);
    let dec = decode_journal(&dump[..n]);
    assert_eq!(dec.valid_entries, 31);
    assert_eq!(dec.malformed_entries, 0);
    assert_eq!(dec.seq_gaps, 0);
    assert_eq!(dec.sealed, Some(JournalStatus::SealedClean));
    assert_eq!(dec.entries_len, 31);
    for (i, e) in dec.entries.iter().enumerate().take(31) {
        assert_eq!(*e, j.get(i), "entry {i}");
    }
    // encode_journal truncates cleanly at entry granularity.
    let mut tiny = [0u8; 20];
    assert_eq!(encode_journal(&j, &mut tiny), 16);

    // Random dumps: accounting oracle restating decode_journal's rules.
    for _ in 0..800 {
        let len = rng.below(200);
        let mut bytes = vec![0u8; len];
        for b in bytes.iter_mut() {
            *b = rng.byte();
        }
        let d = decode_journal(&bytes);
        assert_eq!(d.truncated_bytes, (len % JOURNAL_ENTRY_BYTES) as u32);
        let mut valid = 0u32;
        let mut malformed = 0u32;
        let mut gaps = 0u32;
        let mut sealed: Option<JournalStatus> = None;
        let mut prev: Option<u32> = None;
        let mut stored: Vec<JournalEntry> = Vec::new();
        let mut pos = 0usize;
        while pos + JOURNAL_ENTRY_BYTES <= bytes.len() {
            let chunk = &bytes[pos..pos + JOURNAL_ENTRY_BYTES];
            pos += JOURNAL_ENTRY_BYTES;
            let Some(e) = decode_entry(chunk) else {
                malformed += 1;
                continue;
            };
            if sealed.is_some() {
                malformed += 1;
                continue;
            }
            if let Some(p) = prev {
                if e.seq != p.wrapping_add(1) {
                    gaps += 1;
                }
            }
            prev = Some(e.seq);
            valid += 1;
            if e.status.is_sealed() {
                sealed = Some(e.status);
            }
            if stored.len() < JOURNAL_CAP {
                stored.push(e);
            }
        }
        assert_eq!(d.valid_entries, valid);
        assert_eq!(d.malformed_entries, malformed);
        assert_eq!(d.seq_gaps, gaps);
        assert_eq!(d.sealed, sealed);
        assert_eq!(d.entries_len, stored.len());
        for (i, e) in stored.iter().enumerate() {
            assert_eq!(d.entries[i], Some(*e), "stored {i}");
        }
    }
}


#[test]
fn journal_decode_journal_seq_gaps_structured() {
    // Random dumps almost never decode to valid entries, so seq-gap
    // accounting needs crafted valid entries (C-21 mutation N4
    // survivor: saturating_add(0) passed the random sweep).
    let craft = |seq: u32, step: u16, st: JournalStatus| -> [u8; 16] {
        let e = JournalEntry::new(seq, step, st, seq * 10, seq);
        let mut b = [0u8; 16];
        encode_entry(&e, &mut b);
        b
    };
    let mut dump: Vec<u8> = Vec::new();
    dump.extend_from_slice(&craft(10, 1, JournalStatus::Intent));
    dump.extend_from_slice(&craft(12, 1, JournalStatus::Ok)); // gap: 10 -> 12
    let mut bad = craft(13, 2, JournalStatus::Intent);
    bad[7] = 1; // reserved byte: malformed, skipped without seq update
    dump.extend_from_slice(&bad);
    dump.extend_from_slice(&craft(13, 2, JournalStatus::Intent)); // follows 12: no gap
    dump.extend_from_slice(&craft(20, 3, JournalStatus::SealedClean)); // gap: 13 -> 20, then sealed
    dump.extend_from_slice(&craft(21, 3, JournalStatus::Ok)); // after seal: malformed
    dump.extend_from_slice(&[0xaa; 5]); // trailing partial entry
    let d = decode_journal(&dump);
    assert_eq!(d.valid_entries, 4);
    assert_eq!(d.malformed_entries, 2, "reserved-bad chunk + after-seal entry");
    assert_eq!(d.seq_gaps, 2, "10->12 and 13->20 discontinuities");
    assert_eq!(d.truncated_bytes, 5);
    assert_eq!(d.sealed, Some(JournalStatus::SealedClean));
    assert_eq!(d.entries_len, 4);
    assert_eq!(d.entries[0].unwrap().seq, 10);
    assert_eq!(d.entries[3].unwrap().seq, 20);
    assert_eq!(d.last_entry().unwrap().seq, 20);
}

// ---------------------------------------------------------------------
// dp_sink_eval
// ---------------------------------------------------------------------

#[test]
fn dp_sink_eval_decode_oracle_sweep() {
    let mut rng = XorShift::new(0x6666_2001);
    for _ in 0..3000 {
        let raw = [rng.byte(), rng.byte(), rng.byte()];
        let st = decode_lane_status(&raw);
        for lane in 0..MAX_SINK_LANES {
            let byte = raw[lane / 2];
            let nib = if lane % 2 == 0 {
                byte & 0x0f
            } else {
                (byte >> 4) & 0x0f
            };
            assert_eq!(
                st.cr_done[lane],
                nib & 0x01 != 0,
                "cr lane {lane} raw={raw:?}"
            );
            assert_eq!(st.eq_done[lane], nib & 0x02 != 0, "eq lane {lane}");
            assert_eq!(st.symbol_locked[lane], nib & 0x04 != 0, "lock lane {lane}");
        }
        assert_eq!(st.interlane_align_done, raw[2] & 0x01 != 0);
        assert_eq!(st.post_lt_adj_req_in_progress, raw[2] & 0x02 != 0);

        let raw2 = [rng.byte(), rng.byte()];
        let adj = decode_adjust_request(&raw2);
        for lane in 0..MAX_SINK_LANES {
            let byte = raw2[lane / 2];
            let (vs, pe) = if lane % 2 == 0 {
                (byte & 0x03, (byte >> 2) & 0x03)
            } else {
                ((byte >> 4) & 0x03, (byte >> 6) & 0x03)
            };
            assert_eq!(adj.vs[lane], vs, "vs lane {lane} raw={raw2:?}");
            assert_eq!(adj.pe[lane], pe, "pe lane {lane}");
        }
    }
}

#[test]
fn dp_sink_eval_done_and_drive_level_properties() {
    assert_eq!(nv_win_core::gpu::display::dp_sink_eval::MAX_DRIVE_LEVEL, 3, "2-bit DPCD rail saturates at 3");
    let mut rng = XorShift::new(0x6666_2002);
    for _ in 0..3000 {
        let raw = [rng.byte(), rng.byte(), rng.byte()];
        let st = decode_lane_status(&raw);
        for lanes in [0u8, 1, 2, 3, 4, 5, 255] {
            let in_range = (1..=4).contains(&lanes);
            let want_cr = in_range && (0..lanes as usize).all(|l| st.cr_done[l]);
            assert_eq!(eval_cr_done(&st, lanes), want_cr, "cr lanes={lanes}");
            let want_eq = in_range
                && st.interlane_align_done
                && (0..lanes as usize)
                    .all(|l| st.cr_done[l] && st.eq_done[l] && st.symbol_locked[l]);
            assert_eq!(eval_eq_done(&st, lanes), want_eq, "eq lanes={lanes}");
        }

        // Drive levels: clamp to rail, inactive lanes preserved,
        // unchanged flag exact, application idempotent (converges).
        let req = AdjustReq {
            vs: [rng.byte(), rng.byte(), rng.byte(), rng.byte()],
            pe: [rng.byte(), rng.byte(), rng.byte(), rng.byte()],
        };
        let cur_vs = [
            rng.byte() & 7,
            rng.byte() & 7,
            rng.byte() & 7,
            rng.byte() & 7,
        ];
        let cur_pe = [
            rng.byte() & 7,
            rng.byte() & 7,
            rng.byte() & 7,
            rng.byte() & 7,
        ];
        let lanes = *rng.pick(&[0u8, 1, 2, 3, 4, 5, 255]);
        let out = next_drive_levels(&req, lanes, cur_vs, cur_pe);
        let active = |l: usize| (l as u8) < lanes && (lanes as usize) <= MAX_SINK_LANES;
        let mut want_unchanged = true;
        for l in 0..MAX_SINK_LANES {
            if active(l) {
                let wv = if req.vs[l] <= 3 {
                    req.vs[l]
                } else {
                    3
                };
                let wp = if req.pe[l] <= 3 {
                    req.pe[l]
                } else {
                    3
                };
                assert_eq!(out.vs[l], wv, "vs lane {l}");
                assert_eq!(out.pe[l], wp, "pe lane {l}");
                if wv != cur_vs[l] || wp != cur_pe[l] {
                    want_unchanged = false;
                }
            } else {
                assert_eq!(out.vs[l], cur_vs[l], "inactive vs lane {l} preserved");
                assert_eq!(out.pe[l], cur_pe[l], "inactive pe lane {l} preserved");
            }
        }
        assert_eq!(out.unchanged, want_unchanged);
        // Idempotence: re-applying the request to the output changes nothing.
        let again = next_drive_levels(&req, lanes, out.vs, out.pe);
        assert!(again.unchanged, "drive levels must converge in one round");
        assert_eq!((again.vs, again.pe), (out.vs, out.pe));
    }
}

// ---------------------------------------------------------------------
// evo_ctxdma_model RAMHT
// ---------------------------------------------------------------------

fn ramht_hash_oracle(chid: u32, handle: u32) -> usize {
    // nvkm_ramht_hash: fold handle in 10-bit chunks, xor chid<<6, mask 10 bits.
    let mut hash = 0u32;
    let mut h = handle;
    while h != 0 {
        hash ^= h & 0x3ff;
        h >>= 10;
    }
    hash ^= chid << 6;
    (hash & 0x3ff) as usize
}

#[test]
fn ramht_hash_and_context_oracle() {
    let mut rng = XorShift::new(0x6666_3001);
    for _ in 0..3000 {
        let (chid, handle) = (rng.u32v(), rng.u32v());
        assert_eq!(ramht_hash(chid, handle), ramht_hash_oracle(chid, handle));
        assert!(ramht_hash(chid, handle) < GA102_RAMHT_ENTRIES);
    }
    assert_eq!(ramht_hash(0, 0), 0);
    // Context word: (chid<<25) | (client & 0x3fff) | (inst_off<<9).
    assert_eq!(
        ramht_context(5, 0x2abc, 0x2000),
        (5u32 << 25) | (0x2abc & 0x3fff) | (0x2000 << 9)
    );
    assert_eq!(
        ramht_context(0, u32::MAX, 0),
        0x3fff,
        "client masked to 14 bits"
    );
}

#[test]
fn ramht_model_property_insert_search_remove_no_leak() {
    let mut rng = XorShift::new(0x6666_3002);
    let mut table = DisplayRamht::new();
    let mut model: BTreeMap<(u32, u32), usize> = BTreeMap::new(); // (chid,handle) -> cookie
    for _ in 0..4000 {
        match rng.below(3) {
            0 => {
                let chid = rng.below(4) as u32;
                let handle = rng.below(40) as u32; // includes 0
                let before = table.len();
                let got = table.insert(chid, handle, 0x1000 + handle * 24);
                if handle == 0 {
                    assert_eq!(got, Err(RamhtError::NotFound));
                    assert_eq!(table.len(), before, "failed insert must not leak");
                } else {
                    match model.entry((chid, handle)) {
                        std::collections::btree_map::Entry::Occupied(_) => {
                            assert_eq!(got, Err(RamhtError::Duplicate));
                            assert_eq!(table.len(), before, "duplicate must not leak");
                        }
                        std::collections::btree_map::Entry::Vacant(v) => {
                            let cookie = got.unwrap();
                            assert!(cookie < GA102_RAMHT_ENTRIES);
                            assert_eq!(table.search(chid, handle), Some(cookie));
                            v.insert(cookie);
                        }
                    }
                }
            }
            1 => {
                let chid = rng.below(4) as u32;
                let handle = rng.below(40) as u32;
                assert_eq!(
                    table.search(chid, handle),
                    model.get(&(chid, handle)).copied(),
                    "search chid={chid} handle={handle}"
                );
            }
            _ => {
                let before = table.len();
                let cookie = if model.is_empty() || rng.boolean() {
                    rng.below(GA102_RAMHT_ENTRIES + 50)
                } else {
                    *rng.pick(&model.values().cloned().collect::<Vec<_>>())
                };
                let got = table.remove(cookie);
                let key = model.iter().find(|(_, c)| **c == cookie).map(|(k, _)| *k);
                match (got, key) {
                    (Ok(()), Some(k)) => {
                        model.remove(&k);
                        assert_eq!(table.search(k.0, k.1), None, "removed key must not search");
                    }
                    (Err(RamhtError::NotFound), None) => {
                        assert_eq!(table.len(), before, "failed remove must not change len");
                    }
                    other => panic!("remove mismatch: {other:?} key={key:?}"),
                }
            }
        }
        assert_eq!(table.len(), model.len(), "table/model size drift (leak?)");
    }
}

#[test]
fn ramht_fill_full_and_checked_insert_kinds() {
    // checked_insert: only Core/Window kinds accept binds.
    let mut t = DisplayRamht::new();
    assert_eq!(
        t.checked_insert(EvoChannelKind::WindowImm, 1, 10, 0),
        Err(RamhtError::ChannelMismatch)
    );
    assert_eq!(
        t.checked_insert(EvoChannelKind::CursorPio, 1, 10, 0),
        Err(RamhtError::ChannelMismatch)
    );
    assert_eq!(t.len(), 0, "rejected binds must not leak");
    assert!(t.checked_insert(EvoChannelKind::Core, 1, 10, 0).is_ok());
    assert!(t.checked_insert(EvoChannelKind::Window, 2, 20, 0).is_ok());
    assert_eq!(t.len(), 2);

    // Fill every slot (linear probe over 1024 entries), then Full,
    // then free one slot and reuse it.
    let mut t = DisplayRamht::new();
    let mut first_cookie = None;
    for handle in 1..=(GA102_RAMHT_ENTRIES as u32) {
        let c = t.insert(7, handle, handle * 8).unwrap();
        if first_cookie.is_none() {
            first_cookie = Some(c);
        }
    }
    assert_eq!(t.len(), GA102_RAMHT_ENTRIES);
    assert_eq!(t.insert(7, 999_999, 0), Err(RamhtError::Full));
    assert_eq!(t.len(), GA102_RAMHT_ENTRIES, "full refusal must not leak");
    // Duplicate check still fires before Full on a full table.
    assert_eq!(t.insert(7, 1, 0), Err(RamhtError::Duplicate));
    t.remove(first_cookie.unwrap()).unwrap();
    assert_eq!(t.len(), GA102_RAMHT_ENTRIES - 1);
    assert!(
        t.insert(7, 999_999, 0).is_ok(),
        "freed slot must be reusable"
    );
    assert!(t.search(7, 999_999).is_some());
}

#[test]
fn ramht_encode_entry_layout_and_failures() {
    let mut t = DisplayRamht::new();
    let cookie = t.insert(5, 0x1234, 0x2000).unwrap();
    let mut out = [0xaau8; 16];
    assert_eq!(
        t.encode_entry(cookie, 0x2abc, &mut out).unwrap(),
        RAMHT_ENTRY_BYTES
    );
    assert_eq!(&out[0..4], &0x1234u32.to_le_bytes());
    assert_eq!(&out[4..8], &ramht_context(5, 0x2abc, 0x2000).to_le_bytes());
    assert!(
        out[8..].iter().all(|&b| b == 0xaa),
        "encode writes exactly 8 bytes"
    );
    // Short buffer and bad/freed cookies fail closed.
    let mut short = [0u8; 7];
    assert_eq!(
        t.encode_entry(cookie, 1, &mut short),
        Err(RamhtError::NotFound)
    );
    assert_eq!(
        t.encode_entry(GA102_RAMHT_ENTRIES + 5, 1, &mut out),
        Err(RamhtError::NotFound)
    );
    t.remove(cookie).unwrap();
    assert_eq!(
        t.encode_entry(cookie, 1, &mut out),
        Err(RamhtError::NotFound)
    );
}

// ---------------------------------------------------------------------
// gate5_rm_sequence plan + rollback
// ---------------------------------------------------------------------

fn seq_inputs(rng: &mut XorShift) -> SequenceInputs {
    SequenceInputs {
        display_id: rng.u32v(),
        supported_mask: rng.u32v(),
        dfp_signal: rng.u32v(),
        num_heads: rng.below(6) as u32,
        num_sors: rng.below(8) as u32,
        lane_count: *rng.pick(&[0u32, 1, 2, 3, 4, 8, 16]),
        link_bw: *rng.pick(&[0u32, 0x06, 0x0a, 0x14, 0x1e, 255]),
        head_idx: rng.below(40) as u32,
        head_active: rng.boolean(),
        sor_number: rng.below(8) as u32,
        gcp_packet: [rng.byte(); 36],
        avi_packet: [rng.byte(); 36],
        supervisor: if rng.boolean() {
            SupervisorMode::FullRmInternal
        } else {
            SupervisorMode::Lightweight
        },
        sink_power_on_before_lt: rng.boolean(),
        fec_requested: rng.boolean(),
        post_lt_adjust_supported: rng.boolean(),
        train_type: *rng.pick(&[TrainType::Normal, TrainType::Fast, TrainType::NoTraining]),
    }
}

fn seq_error_oracle(inp: &SequenceInputs) -> Option<PlanError> {
    if inp.display_id.count_ones() != 1 {
        return Some(PlanError::DisplayIdNotSingleBit);
    }
    if inp.supported_mask & inp.display_id == 0 {
        return Some(PlanError::DisplayIdNotSupported);
    }
    if inp.dfp_signal != DFP_SIGNAL_DP {
        return Some(PlanError::DfpSignalNotDp);
    }
    if inp.num_heads == 0 {
        return Some(PlanError::ZeroHeads);
    }
    if inp.num_sors == 0 || inp.num_sors as usize > 4 {
        return Some(PlanError::ZeroSors);
    }
    if inp.head_idx >= 32 {
        return Some(PlanError::HeadIdxOutOfRange);
    }
    if inp.supervisor == SupervisorMode::Lightweight {
        return Some(PlanError::LightweightSupervisorForFullModeset);
    }
    if !matches!(inp.lane_count, 1 | 2 | 4 | 8) || inp.link_bw == 0 {
        return Some(PlanError::BadDpCtrlWord);
    }
    None
}

fn valid_seq_inputs(rng: &mut XorShift) -> SequenceInputs {
    let bit = 1u32 << rng.below(31);
    SequenceInputs {
        display_id: bit,
        supported_mask: bit | rng.u32v(),
        dfp_signal: DFP_SIGNAL_DP,
        num_heads: 1 + rng.below(8) as u32,
        num_sors: 1 + rng.below(4) as u32,
        lane_count: *rng.pick(&[1u32, 2, 4, 8]),
        link_bw: *rng.pick(&[0x06u32, 0x0a, 0x14, 0x1e]),
        head_idx: rng.below(32) as u32,
        head_active: rng.boolean(),
        sor_number: rng.below(4) as u32,
        gcp_packet: [rng.byte(); 36],
        avi_packet: [rng.byte(); 36],
        supervisor: SupervisorMode::FullRmInternal,
        sink_power_on_before_lt: rng.boolean(),
        fec_requested: rng.boolean(),
        post_lt_adjust_supported: rng.boolean(),
        train_type: *rng.pick(&[TrainType::Normal, TrainType::Fast, TrainType::NoTraining]),
    }
}

fn kind_pos(
    plan: &nv_win_core::gpu::display::gate5_rm_sequence_model::Plan,
    kind: StepKind,
) -> Option<usize> {
    (0..plan.len).find(|&i| plan.steps[i].kind == kind)
}

#[test]
fn gate5_rm_plan_sequence_malformed_sweep_and_invariants() {
    let mut rng = XorShift::new(0x6666_4001);
    let mut oks = 0;
    for _ in 0..4000 {
        let inp = if rng.below(3) == 0 {
            valid_seq_inputs(&mut rng)
        } else {
            seq_inputs(&mut rng)
        };
        let want_err = seq_error_oracle(&inp);
        let got = plan_sequence(&inp);
        match want_err {
            Some(e) => assert_eq!(got, Err(e), "inp={inp:?}"),
            None => {
                oks += 1;
                let plan = got.unwrap();
                // Exact length: 23 base (serializer bracket on) plus
                // one per set optional flag (flush enter+exit = 2).
                let want_len = 23
                    + 2 * usize::from(inp.head_active)
                    + usize::from(inp.sink_power_on_before_lt)
                    + usize::from(inp.post_lt_adjust_supported)
                    + usize::from(inp.fec_requested);
                assert_eq!(plan.len, want_len, "inp={inp:?}");
                assert!(plan.len <= MAX_STEPS);
                assert_eq!(plan.steps[0].kind, StepKind::AllocDisplayCommon);
                let assign = kind_pos(&plan, StepKind::AssignSor).unwrap();
                assert_eq!(plan.steps[assign].arg, inp.display_id);
                let train = kind_pos(&plan, StepKind::DpCtrlTrain).unwrap();
                let stream = kind_pos(&plan, StepKind::DpConfigStream).unwrap();
                let verify = kind_pos(&plan, StepKind::VerifyLinkConfig).unwrap();
                assert!(
                    assign < train && train < stream && stream < verify,
                    "phase order"
                );
                assert_eq!(plan.steps[verify].arg, inp.display_id);
                assert_eq!(plan.steps[verify].arg2, inp.lane_count);
                // DP_CTRL words on the train step match the C-20 oracle fn.
                let (cmd, data) =
                    nv_win_core::gpu::display::gate5_rm_sequence_model::dp_ctrl_words_full(
                        inp.lane_count,
                        inp.link_bw,
                        inp.train_type,
                        inp.fec_requested,
                        false,
                    )
                    .unwrap();
                assert_eq!((plan.steps[train].arg, plan.steps[train].arg2), (cmd, data));
                // Optional steps present iff their input flags are set.
                assert_eq!(
                    kind_pos(&plan, StepKind::SorFlushEnter).is_some(),
                    inp.head_active
                );
                assert_eq!(
                    kind_pos(&plan, StepKind::SorFlushExit).is_some(),
                    inp.head_active
                );
                assert_eq!(
                    kind_pos(&plan, StepKind::AuxSinkPowerD0).is_some(),
                    inp.sink_power_on_before_lt
                );
                assert_eq!(
                    kind_pos(&plan, StepKind::AuxPostLtAdjust).is_some(),
                    inp.post_lt_adjust_supported
                );
                assert_eq!(
                    kind_pos(&plan, StepKind::ConfigureFec).is_some(),
                    inp.fec_requested
                );
                if inp.head_active {
                    let enter = kind_pos(&plan, StepKind::SorFlushEnter).unwrap();
                    let exit = kind_pos(&plan, StepKind::SorFlushExit).unwrap();
                    assert!(
                        enter < train && stream < exit,
                        "flush brackets train+stream"
                    );
                }
                // No rollback-only kinds leak into the happy plan.
                for s in &plan.steps[..plan.len] {
                    assert!(
                        !matches!(
                            s.kind,
                            StepKind::RbOdPacketDisable
                                | StepKind::RbMonitorPowerOff
                                | StepKind::RbMainLinkPowerDown
                                | StepKind::RbDpCtrlDisableLinkConfig
                                | StepKind::RbSorFlushExit
                                | StepKind::RbAuxSinkPowerD3
                                | StepKind::RbDpConfigStreamDisable
                        ),
                        "rollback kind in happy plan: {:?}",
                        s.kind
                    );
                }
            }
        }
    }
    assert!(oks > 100, "sweep must reach Ok plans, got {oks}");
}

#[test]
fn gate5_rm_rollback_plan_reverse_completed_mapping() {
    let mut rng = XorShift::new(0x6666_4002);
    // Mapping oracle restated from rollback_plan's documented table.
    let mapped = |kind: StepKind, arg: u32, arg2: u32| -> Option<(StepKind, u32, u32)> {
        match kind {
            StepKind::OdPacketGcpAvMuteEnable | StepKind::OdPacketAviEnable => {
                Some((StepKind::RbOdPacketDisable, 0, arg2))
            }
            StepKind::MonitorPowerOn => {
                Some((StepKind::RbMonitorPowerOff, MONITOR_POWER_OFF, arg2))
            }
            StepKind::MainLinkPowerUp | StepKind::MainLinkPowerDown => {
                Some((StepKind::RbMainLinkPowerDown, MAIN_LINK_POWER_DOWN, 0))
            }
            StepKind::DpCtrlTrain => Some((
                StepKind::RbDpCtrlDisableLinkConfig,
                DP_CMD_DISABLE_LINK_CONFIG,
                0,
            )),
            StepKind::SorFlushEnter => Some((StepKind::RbSorFlushExit, arg, arg2)),
            StepKind::NotifyLtStart => Some((StepKind::NotifyLtEnd, 0, 0)),
            StepKind::AuxSinkPowerD0 => Some((
                StepKind::RbAuxSinkPowerD3,
                DPCD_SET_POWER_ADDR,
                u32::from(DPCD_SET_POWER_D3),
            )),
            StepKind::ConfigureFec => Some((StepKind::ConfigureFec, 0, 0)),
            StepKind::DpConfigStream => Some((StepKind::RbDpConfigStreamDisable, 0, arg)),
            _ => None,
        }
    };
    for _ in 0..500 {
        let inp = valid_seq_inputs(&mut rng);
        let happy = plan_sequence(&inp).unwrap();
        let mut completed = [false; MAX_STEPS];
        for c in completed.iter_mut() {
            *c = rng.boolean();
        }
        let rb = rollback_plan(&happy, &completed);
        // Oracle: reverse order over completed steps, mapped kinds only.
        let mut want: Vec<(StepKind, u32, u32)> = Vec::new();
        let mut i = happy.len;
        while i > 0 {
            i -= 1;
            if completed.get(i).copied().unwrap_or(false) {
                let s = happy.steps[i];
                if let Some(m) = mapped(s.kind, s.arg, s.arg2) {
                    want.push(m);
                }
            }
        }
        assert_eq!(rb.len, want.len(), "inp={inp:?} completed={completed:?}");
        for (j, w) in want.iter().enumerate() {
            let s = rb.steps[j];
            assert_eq!((s.kind, s.arg, s.arg2), *w, "rb step {j}");
        }
        // Nothing completed -> nothing to undo.
        let none_rb = rollback_plan(&happy, &[false; MAX_STEPS]);
        assert_eq!(none_rb.len, 0);
    }
}
