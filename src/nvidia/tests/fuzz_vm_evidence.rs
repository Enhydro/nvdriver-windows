//! Deterministic fuzz/robustness suite for `vm_evidence` (P-Muse-18
//! follow-up closing the coverage-baseline gap): the bounded klog
//! ring-dump decoder and the kd-log summarizer.
//!
//! Evidence `[V]` offline only: fixed xorshift seeds, public APIs
//! only, no external crates. Oracles restate the documented
//! accounting/gate rules independently; arbitrary bytes must never
//! panic and malformed records must fail closed as counts, not
//! crashes.

use nv_win_core::gpu::vm_evidence::{
    decode, decode_kd_log, Verdict, KLOG_RING_BYTES, MAX_DDI_TAGS, MAX_DIAGNOSTIC_TAGS,
    MAX_DISPLAYS, MAX_TAGS,
};

/// Tiny deterministic xorshift64 PRNG (fixed seeds; mirrors fuzz_wire).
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
    fn boolean(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
}

/// Independent record-validity oracle: first space/tab token exists,
/// is <= 16 bytes and ASCII alphanumeric (after optional trailing CR).
fn oracle_record_valid(line: &[u8]) -> bool {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    let first_len = line
        .iter()
        .position(|b| *b == b' ' || *b == b'\t')
        .unwrap_or(line.len());
    let tag = &line[..first_len];
    !tag.is_empty() && tag.len() <= 16 && tag.iter().all(u8::is_ascii_alphanumeric)
}

fn oracle_nonblank_lines(bytes: &[u8]) -> Vec<&[u8]> {
    bytes
        .split(|b| *b == b'\n')
        .filter(|line| !line.iter().all(u8::is_ascii_whitespace))
        .collect()
}

fn check_decode_invariants(bytes: &[u8], report: &nv_win_core::gpu::vm_evidence::VmEvidenceReport) {
    let nonblank = oracle_nonblank_lines(bytes);
    assert_eq!(
        report.total_records as usize,
        nonblank.len(),
        "total records must equal nonblank lines (len={})",
        bytes.len()
    );
    assert_eq!(
        report.parsed_records + report.malformed_records,
        report.total_records
    );
    assert_eq!(report.ring_saturated, bytes.len() >= KLOG_RING_BYTES);
    if report.ring_saturated {
        assert!(report.wraparound_suspected);
    }
    if report.wraparound_suspected && !report.ring_saturated {
        let first = nonblank.first().copied().unwrap_or(&[]);
        assert!(
            !oracle_record_valid(first),
            "wraparound_suspected without saturation requires malformed first line"
        );
    }
    assert!(report.tag_len <= MAX_TAGS);
    assert!(report.ddi_tag_len <= MAX_DDI_TAGS);
    assert!(report.diagnostic_tag_len <= MAX_DIAGNOSTIC_TAGS);
    assert!(report.display_len <= MAX_DISPLAYS);
    let tag_sum: u32 = report.tags[..report.tag_len].iter().map(|t| t.count).sum();
    assert_eq!(tag_sum + report.tag_overflow, report.parsed_records);
    let ddi_sum: u32 = report.ddi_tags[..report.ddi_tag_len]
        .iter()
        .map(|t| t.count)
        .sum();
    assert!(ddi_sum <= report.parsed_records);
    for t in &report.tags[..report.tag_len] {
        assert!(t.count >= 1);
        assert!(usize::from(t.len) <= 16);
        assert!(!t.name().is_empty() || t.len == 0);
    }
    // Gate array shape + hardcoded Warn gates 3..5.
    for (i, gate) in report.gates.iter().enumerate() {
        assert_eq!(gate.gate, (i + 1) as u8);
    }
    assert_eq!(report.gates[2].verdict, Verdict::Warn);
    assert_eq!(report.gates[3].verdict, Verdict::Warn);
    assert_eq!(report.gates[4].verdict, Verdict::Warn);
    // Overall verdict rule (restated from derive_gates).
    let any_fail = report.gates.iter().any(|g| g.verdict == Verdict::Fail);
    let want_overall = if report.nonzero_status_records != 0 || any_fail {
        Verdict::Fail
    } else if report.gates.iter().all(|g| g.verdict == Verdict::Pass) {
        Verdict::Pass
    } else {
        Verdict::Warn
    };
    assert_eq!(report.overall, want_overall);
    // Hang signature rule (restated).
    let is_progress = |name: &str| {
        matches!(
            name,
            "SetVis"
                | "SetVisN"
                | "FlipVis"
                | "SetSrcMpo"
                | "DdiSubmit"
                | "DdiRender"
                | "DdiPres0"
                | "PresFl"
        )
    };
    let has_repeated = report.ddi_tags[..report.ddi_tag_len]
        .iter()
        .any(|t| is_progress(t.name()) && t.max_identical_run >= 3);
    let has_pending = report.ddi_tags[..report.ddi_tag_len]
        .iter()
        .any(|t| is_progress(t.name()));
    let want_hang = has_repeated
        && has_pending
        && report.control_interrupt_enable_calls == 0
        && report.vsync_event_records == 0
        && report.dma_completion_records == 0;
    assert_eq!(report.hang_signature, want_hang);
    // Estimated lost visibility (restated).
    let flip_vis = report
        .tags
        .iter()
        .take(report.tag_len)
        .find(|t| t.name() == "FlipVis")
        .map_or(0, |t| t.count);
    let want_lost = report
        .latest_visibility_total
        .map(|total| total.saturating_sub(flip_vis));
    assert_eq!(report.estimated_lost_visibility_records, want_lost);
}

#[test]
fn fuzz_vm_evidence_decode_random_and_structured() {
    let mut rng = XorShift::new(0xE6_0015);

    // Arbitrary bytes at many lengths: total, deterministic, invariants.
    for len in (0..=512usize).step_by(1) {
        let buf = rng.buffer(len);
        let rep = decode(&buf);
        check_decode_invariants(&buf, &rep);
        assert_eq!(rep, decode(&buf), "decode must be deterministic");
    }
    // Large buffers around the ring saturation boundary.
    for len in [
        KLOG_RING_BYTES - 1,
        KLOG_RING_BYTES,
        KLOG_RING_BYTES + 1,
        2 * KLOG_RING_BYTES,
    ] {
        let buf = rng.buffer(len);
        let rep = decode(&buf);
        check_decode_invariants(&buf, &rep);
    }

    // Structured record lines: known tags x field shapes, then every
    // truncation of the joined log.
    let tags = [
        "ProbeOK",
        "EvoRoot",
        "EvoCaps",
        "EvoAlloc",
        "EvoGate",
        "DdiCnt1",
        "DdiCnt2",
        "DdiCnt3",
        "FlipVis",
        "SetVis",
        "DdiSubmit",
        "StartBAR0",
        "KdUmdOk",
        "X",
        "LongerThanSixteenChars",
        "has-dash",
        "under_score",
    ];
    let field_shapes: &[&str] = &[
        "a=0x1",
        "a=0",
        "a=0xdeadBEEF",
        "a=0xg",
        "a=",
        "a=18446744073709551616",
        "a=-1",
        "b=0x10",
        "c=99999999999999999999999",
        "d=0X2A",
        "x=5",
        "a0=7",
        "=9",
        "a==1",
        "",
    ];
    let mut lines: Vec<String> = Vec::new();
    for _ in 0..160 {
        let mut line = String::from(tags[rng.below(tags.len())]);
        for _ in 0..rng.below(5) {
            line.push(if rng.boolean() { ' ' } else { '\t' });
            line.push_str(field_shapes[rng.below(field_shapes.len())]);
        }
        if rng.boolean() {
            line.push('\r');
        }
        lines.push(line);
    }
    // Targeted hang-signature shape: repeated identical progress records.
    for _ in 0..6 {
        lines.push("FlipVis a=0x74e0 b=0".to_string());
    }
    lines.push("KdVis a=0x74e0 b=0".to_string());
    let joined = lines.join("\n");
    let bytes = joined.as_bytes();
    let rep = decode(bytes);
    check_decode_invariants(bytes, &rep);
    assert_eq!(rep, decode(bytes));
    assert!(
        rep.parsed_records > 0,
        "structured log must parse some records"
    );
    assert!(
        rep.malformed_records > 0,
        "structured log must contain malformed lines"
    );

    // Every truncation: never panics, invariants hold.
    for len in 0..=bytes.len() {
        let piece = &bytes[..len];
        let r = decode(piece);
        check_decode_invariants(piece, &r);
    }
    // Single-byte corruptions of the structured log (sampled).
    for _ in 0..256 {
        let mut corrupted = bytes.to_vec();
        let pos = rng.below(corrupted.len());
        corrupted[pos] = rng.byte();
        let r = decode(&corrupted);
        check_decode_invariants(&corrupted, &r);
    }
}

#[test]
fn fuzz_vm_evidence_kd_log_summary() {
    let mut rng = XorShift::new(0xE6_0016);
    let names = [
        "DxgkDdiPresent",
        "DxgkDdiSubmitCommand",
        "DxgkDdiSetVidPnSourceVisibility",
        "DxgkDdiSetVidPnSourceAddress",
        "DxgkDdiSetVidPnSourceAddressWithMultiPlaneOverlay3",
        "DxgkDdiControlInterrupt",
        "DxgkDdiControlInterrupt2",
        "DxgkDdiDpcRoutine",
        "DxgkDdiInterruptRoutine",
    ];

    // Oracle timestamp scan (independent restatement).
    fn oracle_ts(line: &[u8]) -> Option<u32> {
        if line.len() < 12 {
            return None;
        }
        for start in 0..=line.len() - 12 {
            let s = &line[start..start + 12];
            if s[2] != b':' || s[5] != b':' || s[8] != b'.' {
                continue;
            }
            let num = |range: std::ops::Range<usize>| -> Option<u32> {
                let mut n = 0u32;
                for &b in &s[range] {
                    if !b.is_ascii_digit() {
                        return None;
                    }
                    n = n.checked_mul(10)?.checked_add(u32::from(b - b'0'))?;
                }
                Some(n)
            };
            let (h, m, sec, ms) = (num(0..2)?, num(3..5)?, num(6..8)?, num(9..12)?);
            if h < 24 && m < 60 && sec < 60 && ms < 1000 {
                return Some(h * 3_600_000 + m * 60_000 + sec * 1000 + ms);
            }
        }
        None
    }

    for _ in 0..256 {
        // Build a log from fragments: names, timestamps (valid/invalid), prose.
        let mut log: Vec<u8> = Vec::new();
        let n_lines = rng.below(24);
        for _ in 0..n_lines {
            match rng.below(5) {
                0 => {
                    let name = names[rng.below(names.len())];
                    log.extend_from_slice(name.as_bytes());
                    log.extend_from_slice(b" called\n");
                }
                1 => {
                    let (h, m, sec, ms) =
                        (rng.below(30), rng.below(70), rng.below(70), rng.below(1200));
                    log.extend_from_slice(
                        format!("{h:02}:{m:02}:{sec:02}.{ms:03} tick\n").as_bytes(),
                    );
                }
                2 => log.extend_from_slice(b"plain prose without symbols\n"),
                3 => {
                    log.extend_from_slice(names[rng.below(names.len())].as_bytes());
                    log.extend_from_slice(b" and also ");
                    log.extend_from_slice(names[rng.below(names.len())].as_bytes());
                    log.push(b'\n');
                }
                _ => {
                    let junk_len = rng.below(40);
                    let junk = rng.buffer(junk_len);
                    log.extend_from_slice(&junk);
                }
            }
        }
        let summary = decode_kd_log(&log);
        assert_eq!(
            summary,
            decode_kd_log(&log),
            "kd summary must be deterministic"
        );

        // Oracle: per-line substring counts + timestamp list.
        let mut want_counts = [0u32; 9];
        let mut times: Vec<u32> = Vec::new();
        for line in log.split(|b| *b == b'\n') {
            for (i, name) in names.iter().enumerate() {
                let needle = name.as_bytes();
                if line.len() >= needle.len() && line.windows(needle.len()).any(|w| w == needle) {
                    want_counts[i] = want_counts[i].saturating_add(1);
                }
            }
            if let Some(t) = oracle_ts(line) {
                times.push(t);
            }
        }
        for (i, item) in summary.ddies.iter().enumerate() {
            assert_eq!(item.name, names[i]);
            assert_eq!(item.count, want_counts[i], "name={}", names[i]);
        }
        assert_eq!(summary.timed_lines as usize, times.len());
        if times.is_empty() {
            assert_eq!(summary.first_time_ms, None);
            assert_eq!(summary.last_time_ms, None);
            assert_eq!(summary.max_gap_ms, None);
        } else {
            assert_eq!(summary.first_time_ms, Some(times[0]));
            assert_eq!(summary.last_time_ms, Some(times[times.len() - 1]));
            if times.len() >= 2 {
                let mut want_gap = 0u32;
                for w in times.windows(2) {
                    let gap = if w[1] >= w[0] {
                        w[1] - w[0]
                    } else {
                        86_400_000u32.saturating_sub(w[0]).saturating_add(w[1])
                    };
                    want_gap = want_gap.max(gap);
                }
                assert_eq!(summary.max_gap_ms, Some(want_gap));
            } else {
                assert_eq!(summary.max_gap_ms, None);
            }
        }
    }

    // Arbitrary bytes: never panics (incl. name-length windows edges).
    for len in (0..=300usize).step_by(7) {
        let buf = rng.buffer(len);
        let _ = decode_kd_log(&buf);
        let _ = decode(&buf);
    }
    // Empty input is the empty summary/report.
    assert_eq!(
        decode_kd_log(&[]),
        nv_win_core::gpu::vm_evidence::KdLogSummary::EMPTY
    );
    let empty = decode(&[]);
    assert_eq!(empty.total_records, 0);
    assert_eq!(empty.parsed_records, 0);
    assert_eq!(empty.malformed_records, 0);
    assert!(!empty.ring_saturated);
    assert!(!empty.wraparound_suspected);
}
