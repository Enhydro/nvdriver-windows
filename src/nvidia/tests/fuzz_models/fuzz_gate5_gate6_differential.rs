// ---------------------------------------------------------------------------
// G6-10 (part 2): deeper differential fuzz for gate5 journal entries,
// dp_stream watermark math, and intr_table_probe resolution.
// ---------------------------------------------------------------------------

#[test]
fn fuzz_gate5_journal_entry_and_decode_differential() {
    use nv_win_core::gpu::display::gate5_journal::{
        decode_entry, decode_journal, encode_entry, encode_journal, step_id_valid, Gate5Journal,
        JournalEntry, JournalStatus, JOURNAL_CAP,
    };

    fn oracle_decode(chunk: &[u8]) -> Option<JournalEntry> {
        if chunk.len() < 16 || chunk[7] != 0 {
            return None;
        }
        let status = JournalStatus::from_code(u32::from(chunk[6]))?;
        let step_id = u16::from_le_bytes([chunk[4], chunk[5]]);
        if !step_id_valid(step_id) {
            return None;
        }
        Some(JournalEntry::new(
            u32::from_le_bytes(chunk[0..4].try_into().unwrap()),
            step_id,
            status,
            u32::from_le_bytes(chunk[8..12].try_into().unwrap()),
            u32::from_le_bytes(chunk[12..16].try_into().unwrap()),
        ))
    }

    let statuses = [
        JournalStatus::Intent,
        JournalStatus::Ok,
        JournalStatus::Failed,
        JournalStatus::SkippedBudget,
        JournalStatus::SkippedDependency,
        JournalStatus::Held,
        JournalStatus::SealedClean,
        JournalStatus::SealedLeaked,
        JournalStatus::SealedHeld,
    ];
    let mut rng = XorShift::new(0xD0_0026);

    // encode_entry: exact layout oracle + short-buffer intactness.
    for _ in 0..256 {
        let e = JournalEntry::new(
            rng.u32v(),
            [0u16, 13, 14, 15, 16, 31, 32, u16::MAX][rng.below(8)],
            statuses[rng.below(statuses.len())],
            rng.u32v(),
            rng.u32v(),
        );
        let cap = rng.below(40);
        let mut out = vec![0xA5u8; cap];
        let n = encode_entry(&e, &mut out);
        if cap < 16 {
            assert_eq!(n, 0);
            assert!(
                out.iter().all(|b| *b == 0xA5),
                "short encode must not touch buf"
            );
        } else {
            assert_eq!(n, 16);
            let mut want = [0xA5u8; 40];
            want[0..4].copy_from_slice(&e.seq.to_le_bytes());
            want[4..6].copy_from_slice(&e.step_id.to_le_bytes());
            want[6] = e.status.code() as u8;
            want[7] = 0;
            want[8..12].copy_from_slice(&e.elapsed_ms.to_le_bytes());
            want[12..16].copy_from_slice(&e.detail.to_le_bytes());
            assert_eq!(&out[..cap.min(40)], &want[..cap.min(40)]);
            // Round-trip: decode_entry(encode(x)) is identity for valid step ids.
            if step_id_valid(e.step_id) {
                assert_eq!(decode_entry(&out[..16]), Some(e));
            } else {
                assert_eq!(decode_entry(&out[..16]), None);
            }
        }
        // Random chunk decode vs oracle (incl. reserved/status/step corruptions).
        let chunk_len = rng.below(24);
        let chunk = rng.buffer(chunk_len);
        assert_eq!(decode_entry(&chunk), oracle_decode(&chunk));
    }
    // Status code round-trip + unknown codes.
    for (code, want) in [
        (0u32, Some(JournalStatus::Intent)),
        (8, Some(JournalStatus::SealedHeld)),
        (9, None),
        (u32::MAX, None),
    ] {
        assert_eq!(JournalStatus::from_code(code), want);
    }
    for s in statuses {
        assert_eq!(JournalStatus::from_code(s.code()), Some(s));
        assert_eq!(
            s.is_sealed(),
            matches!(
                s,
                JournalStatus::SealedClean
                    | JournalStatus::SealedLeaked
                    | JournalStatus::SealedHeld
            )
        );
    }
    // step_id_valid boundary table.
    for (id, want) in [
        (0u16, true),
        (13, true),
        (14, false),
        (15, false),
        (16, true),
        (31, true),
        (32, false),
        (u16::MAX, false),
    ] {
        assert_eq!(step_id_valid(id), want, "step={id}");
    }

    // decode_journal accounting oracle over structured+random dumps.
    #[derive(Default)]
    struct Sim {
        valid: u32,
        malformed: u32,
        gaps: u32,
        sealed: Option<JournalStatus>,
        prev: Option<u32>,
        kept: Vec<JournalEntry>,
    }
    fn simulate(bytes: &[u8]) -> Sim {
        let mut sim = Sim::default();
        let mut pos = 0usize;
        while pos + 16 <= bytes.len() {
            let chunk = &bytes[pos..pos + 16];
            pos += 16;
            let e = match oracle_decode(chunk) {
                Some(e) => e,
                None => {
                    sim.malformed = sim.malformed.saturating_add(1);
                    continue;
                }
            };
            if sim.sealed.is_some() {
                sim.malformed = sim.malformed.saturating_add(1);
                continue;
            }
            if let Some(prev) = sim.prev {
                if e.seq != prev.wrapping_add(1) {
                    sim.gaps = sim.gaps.saturating_add(1);
                }
            }
            sim.prev = Some(e.seq);
            sim.valid = sim.valid.saturating_add(1);
            if e.status.is_sealed() {
                sim.sealed = Some(e.status);
            }
            if sim.kept.len() < JOURNAL_CAP {
                sim.kept.push(e);
            }
        }
        sim
    }

    for _ in 0..128 {
        // Build a dump from random valid/invalid entries + random tail.
        let mut journal = Gate5Journal::new();
        let mut bytes: Vec<u8> = Vec::new();
        for _ in 0..rng.below(80) {
            let e = JournalEntry::new(
                rng.u32v(),
                [0u16, 1, 13, 14, 16, 31][rng.below(6)],
                statuses[rng.below(statuses.len())],
                rng.u32v(),
                rng.u32v(),
            );
            let mut enc = [0u8; 16];
            encode_entry(&e, &mut enc);
            // Corrupt some entries (reserved byte / status / step).
            match rng.below(5) {
                0 => enc[7] = 1,
                1 => enc[6] = 200,
                2 => {
                    enc[4] = 14;
                    enc[5] = 0;
                }
                _ => {}
            }
            bytes.extend_from_slice(&enc);
            let _ = journal.record(e.step_id, e.status, e.elapsed_ms, e.detail);
        }
        let tail_len = rng.below(17);
        let tail = rng.buffer(tail_len);
        bytes.extend_from_slice(&tail);
        let d = decode_journal(&bytes);
        let sim = simulate(&bytes);
        assert_eq!(d.valid_entries, sim.valid);
        assert_eq!(d.malformed_entries, sim.malformed);
        assert_eq!(d.seq_gaps, sim.gaps);
        assert_eq!(d.sealed, sim.sealed);
        assert_eq!(d.truncated_bytes as usize, bytes.len() % 16);
        assert_eq!(d.entries_len, sim.kept.len());
        for (i, e) in sim.kept.iter().enumerate() {
            assert_eq!(d.entries[i], Some(*e));
        }
        assert_eq!(d, decode_journal(&bytes), "decode must be deterministic");
        // encode_journal truncation is entry-granular and prefix-stable.
        let mut full = vec![0u8; JOURNAL_CAP * 16];
        let full_n = encode_journal(&journal, &mut full);
        assert_eq!(full_n % 16, 0);
        for cap in [0usize, 1, 15, 16, 17, 100, full_n.saturating_sub(1), full_n] {
            let mut out = vec![0xA5u8; cap];
            let n = encode_journal(&journal, &mut out);
            assert_eq!(n % 16, 0);
            assert!(n <= cap.min(full_n));
            assert_eq!(&out[..n], &full[..n]);
        }
    }
}

#[test]
fn fuzz_dp_stream_watermark_differential() {
    use nv_win_core::gpu::display::dp_stream_params::{
        compute_dp_stream_watermark, DpStreamError, DpStreamParams, DpStreamTiming,
        VALID_SYMBOL_RATES_HZ,
    };

    const PF: u128 = 100_000;
    fn to_u32(v: u128) -> Option<u32> {
        if v > u32::MAX as u128 {
            None
        } else {
            Some(v as u32)
        }
    }
    fn oracle(t: &DpStreamTiming, rate: u64, lanes: u32) -> Result<DpStreamParams, DpStreamError> {
        if t.pixel_clock_hz == 0 || lanes == 0 || t.bits_per_component == 0 || rate == 0 {
            return Err(DpStreamError::InvalidInput);
        }
        if !VALID_SYMBOL_RATES_HZ.contains(&rate) {
            return Err(DpStreamError::UnknownLinkRate);
        }
        if t.raster_width < t.surface_width {
            return Err(DpStreamError::Overflow);
        }
        let (adjust, minimum): (u128, u128) = if t.increased_watermark {
            (8, 22)
        } else {
            (2, 20)
        };
        // Impl saturates bpc*3 in u32 before widening -- mirror exactly.
        let depth = u128::from(t.bits_per_component.saturating_mul(3));
        let pclk = u128::from(t.pixel_clock_hz);
        let min_rate = u128::from(rate);
        let lanes128 = u128::from(lanes);
        if pclk * depth >= 8 * min_rate * lanes128 {
            return Err(DpStreamError::BandwidthTooSmall);
        }
        let ratio_num = pclk
            .checked_mul(depth)
            .and_then(|v| v.checked_mul(PF))
            .ok_or(DpStreamError::Overflow)?;
        let ratio_f = ratio_num
            .checked_div(8 * min_rate * lanes128)
            .ok_or(DpStreamError::Overflow)?;
        if PF < ratio_f {
            return Err(DpStreamError::RatioOutOfRange);
        }
        let watermark_f = ratio_f
            .checked_mul(64)
            .and_then(|v| v.checked_mul(PF - ratio_f))
            .and_then(|v| v.checked_div(PF))
            .ok_or(DpStreamError::Overflow)?;
        let per_link = (depth * PF) / (8 * lanes128);
        let wm_inner = (2 * per_link + watermark_f) / PF;
        let mut watermark = adjust + wm_inner;
        let num_symbols_per_line = u128::from(t.surface_width) * depth / (8 * lanes128);
        if watermark > 39 || watermark > num_symbols_per_line {
            return Err(DpStreamError::WatermarkOutOfBounds);
        }
        if watermark < minimum {
            watermark = minimum;
        }
        let mut blanking_bits: u128 = 3 * 8 * lanes128;
        if t.enhanced_framing {
            blanking_bits += 3 * 8 * lanes128;
        }
        blanking_bits += 3 * 8 * 4;
        let remain = t.surface_width % lanes;
        if remain != 0 {
            blanking_bits += u128::from(lanes - remain) * depth;
        }
        let num_blanking = (blanking_bits * PF) / (8 * lanes128);
        let min_hblank_inner = num_blanking
            .checked_mul(pclk)
            .and_then(|v| v.checked_div(min_rate))
            .and_then(|v| v.checked_div(PF))
            .ok_or(DpStreamError::Overflow)?;
        let min_hblank = to_u32(min_hblank_inner + 12).ok_or(DpStreamError::Overflow)?;
        if min_hblank > t.raster_width - t.surface_width {
            return Err(DpStreamError::MinHBlankTooLarge);
        }
        if t.surface_width <= 60 {
            return Err(DpStreamError::SurfaceTooNarrow);
        }
        let hblank_base =
            u128::from(t.raster_width - t.surface_width - min_hblank) * min_rate / pclk;
        let hblank_sym_i: i128 = hblank_base as i128
            - 1
            - 3
            - if lanes == 1 {
                9
            } else if lanes == 2 {
                6
            } else {
                3
            };
        let h_blank_sym = if hblank_sym_i < 0 {
            0
        } else {
            to_u32(hblank_sym_i as u128).ok_or(DpStreamError::Overflow)?
        };
        let hblank_capacity = u128::from(t.raster_width - t.surface_width) * min_rate / pclk;
        if u128::from(h_blank_sym) > hblank_capacity {
            return Err(DpStreamError::BlankSymExceedsBlanking);
        }
        let vblank_sym_i: i128 = if t.surface_width < 40 {
            0
        } else {
            (u128::from(t.surface_width - 40) * min_rate / pclk) as i128
                - 1
                - if lanes == 1 {
                    39
                } else if lanes == 2 {
                    21
                } else {
                    12
                }
        };
        let v_blank_sym = if vblank_sym_i < 0 {
            0
        } else {
            to_u32(vblank_sym_i as u128).ok_or(DpStreamError::Overflow)?
        };
        Ok(DpStreamParams {
            watermark: to_u32(watermark).ok_or(DpStreamError::Overflow)?,
            h_blank_sym,
            v_blank_sym,
            tu_size: 64,
        })
    }

    let mut rng = XorShift::new(0xD0_0027);
    for _ in 0..1024 {
        let timing = DpStreamTiming {
            pixel_clock_hz: match rng.below(5) {
                0 => 0,
                1 => 148_500_000,
                2 => rng.next_u64(),
                3 => u64::MAX - rng.below(1000) as u64,
                _ => rng.next_u64() & 0xFFFF_FFFF,
            },
            surface_width: [0u32, 40, 60, 61, 1920, u32::MAX][rng.below(6)],
            raster_width: [0u32, 100, 1920, 2200, u32::MAX][rng.below(5)],
            bits_per_component: [0u32, 8, 10, 16, u32::MAX][rng.below(5)],
            enhanced_framing: rng.boolean(),
            increased_watermark: rng.boolean(),
        };
        let rate = match rng.below(4) {
            0 => VALID_SYMBOL_RATES_HZ[rng.below(VALID_SYMBOL_RATES_HZ.len())],
            1 => 0,
            2 => 5_400_000_000, // raw bit rate trap (10x): UnknownLinkRate
            _ => rng.next_u64(),
        };
        let lanes = [0u32, 1, 2, 4, 8, u32::MAX][rng.below(6)];
        let got = compute_dp_stream_watermark(&timing, rate, lanes);
        let want = oracle(&timing, rate, lanes);
        assert_eq!(got, want, "timing={timing:?} rate={rate} lanes={lanes}");
        if let Ok(p) = got {
            assert_eq!(p.tu_size, 64);
            assert!(p.watermark <= 39);
        }
    }
}

#[test]
fn fuzz_intr_table_probe_resolve_differential() {
    use nv_win_abi::rm_intr_table::{
        KernelTableEntry, KernelTableParams, MAX_TABLE_ENTRIES, PARAMS_SIZE,
    };
    use nv_win_abi::Wire;
    use nv_win_core::gpu::intr_table_probe::{
        classify_status, find_stall_vector_in_reply, resolve_probe, ProbeOutcome, StatusClass,
        NV_ERR_INSUFFICIENT_PERMISSIONS, NV_ERR_NOT_SUPPORTED, NV_OK,
    };
    use nv_win_core::gpu::irq_demux_model::{vector_to_leaf, MC_ENGINE_IDX_DISP};

    fn oracle_resolve(status: u32, reply: &[u8]) -> ProbeOutcome {
        match classify_status(status) {
            StatusClass::KnownRefusal => return ProbeOutcome::Refused { status },
            StatusClass::Unexpected => return ProbeOutcome::UnexpectedStatus { status },
            StatusClass::Ok => {}
        }
        if reply.len() != PARAMS_SIZE {
            return ProbeOutcome::BadReply;
        }
        let table_len = u32::from_le_bytes(reply[0..4].try_into().unwrap()) as usize;
        if table_len > MAX_TABLE_ENTRIES {
            return ProbeOutcome::BadReply;
        }
        let mut grant = None;
        let mut i = 0usize;
        while i < table_len {
            let off = 4 + i * 16;
            let engine = u16::from_le_bytes(reply[off..off + 2].try_into().unwrap());
            let vector = u32::from_le_bytes(reply[off + 8..off + 12].try_into().unwrap());
            if grant.is_none() && engine == MC_ENGINE_IDX_DISP && vector != u32::MAX {
                grant = Some(vector);
            }
            i += 1;
        }
        match grant {
            Some(vector) => match vector_to_leaf(vector) {
                Some((leaf_reg, leaf_bit)) => ProbeOutcome::Resolved {
                    vector,
                    leaf_reg,
                    leaf_bit,
                    table_len,
                },
                None => ProbeOutcome::NoDisplayGrant { table_len },
            },
            None => ProbeOutcome::NoDisplayGrant { table_len },
        }
    }

    let mut rng = XorShift::new(0xD0_0028);
    // Status classification table (exact codes).
    assert_eq!(classify_status(NV_OK), StatusClass::Ok);
    assert_eq!(
        classify_status(NV_ERR_NOT_SUPPORTED),
        StatusClass::KnownRefusal
    );
    assert_eq!(
        classify_status(NV_ERR_INSUFFICIENT_PERMISSIONS),
        StatusClass::KnownRefusal
    );
    for s in [1u32, 0x55, 0x57, u32::MAX, 0xDEAD_BEEF] {
        assert_eq!(classify_status(s), StatusClass::Unexpected);
    }

    // Random replies x random statuses vs oracle.
    for _ in 0..256 {
        let len = match rng.below(4) {
            0 => PARAMS_SIZE,
            1 => rng.below(PARAMS_SIZE),
            2 => PARAMS_SIZE + rng.below(64),
            _ => rng.below(64),
        };
        let reply = rng.buffer(len);
        let status = [
            NV_OK,
            NV_ERR_NOT_SUPPORTED,
            NV_ERR_INSUFFICIENT_PERMISSIONS,
            1,
            u32::MAX,
        ][rng.below(5)];
        assert_eq!(
            resolve_probe(status, &reply),
            oracle_resolve(status, &reply),
            "status={status:#x} len={len}"
        );
    }

    // Structured replies via the abi encoder: resolve + find differential.
    for _ in 0..256 {
        let n = rng.below(MAX_TABLE_ENTRIES + 20);
        let mut entries = [KernelTableEntry {
            engine_idx: 0,
            pmc_mask: 0,
            vector_stall: 0,
            vector_nonstall: 0,
        }; MAX_TABLE_ENTRIES];
        let mut truth: Vec<(u16, u32)> = Vec::new();
        for slot in entries.iter_mut().take(n.min(MAX_TABLE_ENTRIES)) {
            let (engine, vector) = (
                [MC_ENGINE_IDX_DISP, 0, 9, u16::MAX][rng.below(4)],
                [u32::MAX, 193, 0, u32::MAX - 1, rng.u32v()][rng.below(5)],
            );
            *slot = KernelTableEntry {
                engine_idx: engine,
                pmc_mask: rng.u32v(),
                vector_stall: vector,
                vector_nonstall: rng.u32v(),
            };
            truth.push((engine, vector));
        }
        let params = KernelTableParams {
            table_len: n as u32,
            entries,
            subtree_masks: [0x40; 8],
            disabled_gin_message: 255,
        };
        let mut buf = vec![0xA5u8; PARAMS_SIZE];
        // KernelTableParams Wire encode writes the full params size.
        let enc = params.encode(&mut buf);
        if n > MAX_TABLE_ENTRIES {
            // table_len beyond cap: encode may still write; resolve must BadReply.
            let _ = enc;
            assert_eq!(resolve_probe(NV_OK, &buf), ProbeOutcome::BadReply);
            continue;
        }
        assert!(enc.is_ok(), "encode of in-cap params must succeed: {enc:?}");
        assert_eq!(resolve_probe(NV_OK, &buf), oracle_resolve(NV_OK, &buf));
        // find_stall_vector_in_reply vs manual walk for several (engine, n).
        for (engine, nth) in [
            (MC_ENGINE_IDX_DISP, 0usize),
            (MC_ENGINE_IDX_DISP, 1),
            (9u16, 0),
            (0u16, 2),
        ] {
            let mut want = None;
            let mut seen = 0usize;
            for &(e, v) in &truth {
                if e == engine && v != u32::MAX {
                    if seen == nth {
                        want = Some(v);
                        break;
                    }
                    seen += 1;
                }
            }
            assert_eq!(
                find_stall_vector_in_reply(&params, engine, nth),
                want,
                "engine={engine} n={nth} truth={truth:?}"
            );
        }
        // Corrupt table_len beyond cap -> BadReply regardless of entries.
        let mut corrupt = buf.clone();
        corrupt[0..4].copy_from_slice(&(MAX_TABLE_ENTRIES as u32 + 1).to_le_bytes());
        assert_eq!(resolve_probe(NV_OK, &corrupt), ProbeOutcome::BadReply);
    }
}
