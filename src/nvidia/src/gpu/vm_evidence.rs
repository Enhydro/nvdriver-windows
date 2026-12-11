//! Bounded decoder for the printable KMD klog ring dump.
//!
//! The kernel ring is exposed as text records (`tag a=0x... b=... c=... d=...`),
//! including when callers save the bytes with a `.bin` suffix. This module does
//! not allocate and treats malformed input as data rather than a panic.
#![forbid(unsafe_code)]

pub const KLOG_RING_BYTES: usize = 16_384;
pub const MAX_TAGS: usize = 64;
pub const MAX_DISPLAYS: usize = 16;
pub const MAX_DIAGNOSTIC_TAGS: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TagCount {
    pub name: [u8; 16],
    pub len: u8,
    pub count: u32,
}

impl TagCount {
    const EMPTY: Self = Self {
        name: [0; 16],
        len: 0,
        count: 0,
    };
    pub fn name(&self) -> &str {
        core::str::from_utf8(self.name.get(..usize::from(self.len)).unwrap_or_default())
            .unwrap_or("")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiagnosticTag {
    pub name: [u8; 16],
    pub len: u8,
    pub count: u32,
    pub last_fields: [Option<u32>; 4],
}

impl DiagnosticTag {
    const EMPTY: Self = Self {
        name: [0; 16],
        len: 0,
        count: 0,
        last_fields: [None; 4],
    };
    pub fn name(&self) -> &str {
        core::str::from_utf8(self.name.get(..usize::from(self.len)).unwrap_or_default())
            .unwrap_or("")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayEvidence {
    pub display_id: u32,
    pub sor_index: Option<u32>,
    pub connector_type: Option<u32>,
    pub or_type: Option<u32>,
    pub protocol: Option<u32>,
    pub dfp_flags: Option<u32>,
    pub dfp_link_state_bits: Option<u32>,
    pub uhbr_supported: Option<u32>,
    pub link_lanes: Option<u32>,
    pub link_bandwidth: Option<u32>,
    pub fec_enabled: Option<u32>,
    pub last_status: Option<u32>,
}

impl DisplayEvidence {
    const EMPTY: Self = Self {
        display_id: 0,
        sor_index: None,
        connector_type: None,
        or_type: None,
        protocol: None,
        dfp_flags: None,
        dfp_link_state_bits: None,
        uhbr_supported: None,
        link_lanes: None,
        link_bandwidth: None,
        fec_enabled: None,
        last_status: None,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Warn,
    Fail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GateResult {
    pub gate: u8,
    pub verdict: Verdict,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VmEvidenceReport {
    pub boot0: Option<u32>,
    pub boot42: Option<u32>,
    pub chip_id: Option<u32>,
    pub arch_family: Option<u32>,
    pub start_device_seen: bool,
    pub gate_reached: Option<u32>,
    pub window_mask: Option<u32>,
    pub head_count: Option<u32>,
    pub display_channel_count: Option<u32>,
    pub active_status: Option<u32>,
    pub active_display_id: Option<u32>,
    pub active_sor_raw: Option<u32>,
    pub supported_status: Option<u32>,
    pub supported_mask: Option<u32>,
    pub hotplug_status: Option<u32>,
    pub hotplug_mask: Option<u32>,
    pub kick_records: u32,
    pub interlock_records: u32,
    pub last_kick_stage: Option<u32>,
    pub last_kick_put_low: Option<u32>,
    pub last_kick_get_low: Option<u32>,
    pub last_kick_result_low: Option<u32>,
    pub last_interlock_decision: Option<u32>,
    pub nonzero_status_records: u32,
    pub gate1_failure: bool,
    pub gate2_failure: bool,
    pub alloc_core_mask: u8,
    pub alloc_window_pb_mask: u16,
    pub alloc_window_channel_mask: u16,
    pub alloc_window_ctrl_mask: u16,
    pub total_records: u32,
    pub parsed_records: u32,
    pub malformed_records: u32,
    pub ring_saturated: bool,
    pub wraparound_suspected: bool,
    pub tag_overflow: u32,
    pub tags: [TagCount; MAX_TAGS],
    pub tag_len: usize,
    pub diagnostic_tags: [DiagnosticTag; MAX_DIAGNOSTIC_TAGS],
    pub diagnostic_tag_len: usize,
    pub displays: [DisplayEvidence; MAX_DISPLAYS],
    pub display_len: usize,
    pub gates: [GateResult; 5],
    pub overall: Verdict,
}

impl VmEvidenceReport {
    const EMPTY: Self = Self {
        boot0: None,
        boot42: None,
        chip_id: None,
        arch_family: None,
        start_device_seen: false,
        gate_reached: None,
        window_mask: None,
        head_count: None,
        display_channel_count: None,
        active_status: None,
        active_display_id: None,
        active_sor_raw: None,
        supported_status: None,
        supported_mask: None,
        hotplug_status: None,
        hotplug_mask: None,
        kick_records: 0,
        interlock_records: 0,
        last_kick_stage: None,
        last_kick_put_low: None,
        last_kick_get_low: None,
        last_kick_result_low: None,
        last_interlock_decision: None,
        nonzero_status_records: 0,
        gate1_failure: false,
        gate2_failure: false,
        alloc_core_mask: 0,
        alloc_window_pb_mask: 0,
        alloc_window_channel_mask: 0,
        alloc_window_ctrl_mask: 0,
        total_records: 0,
        parsed_records: 0,
        malformed_records: 0,
        ring_saturated: false,
        wraparound_suspected: false,
        tag_overflow: 0,
        tags: [TagCount::EMPTY; MAX_TAGS],
        tag_len: 0,
        diagnostic_tags: [DiagnosticTag::EMPTY; MAX_DIAGNOSTIC_TAGS],
        diagnostic_tag_len: 0,
        displays: [DisplayEvidence::EMPTY; MAX_DISPLAYS],
        display_len: 0,
        gates: [
            GateResult {
                gate: 1,
                verdict: Verdict::Warn,
            },
            GateResult {
                gate: 2,
                verdict: Verdict::Warn,
            },
            GateResult {
                gate: 3,
                verdict: Verdict::Warn,
            },
            GateResult {
                gate: 4,
                verdict: Verdict::Warn,
            },
            GateResult {
                gate: 5,
                verdict: Verdict::Warn,
            },
        ],
        overall: Verdict::Warn,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Record<'a> {
    tag: &'a [u8],
    fields: [Option<u64>; 4],
}

fn parse_hex(token: &[u8]) -> Option<u64> {
    let Some(digits) = token
        .strip_prefix(b"0x")
        .or_else(|| token.strip_prefix(b"0X"))
    else {
        if token.is_empty() {
            return None;
        }
        let mut value = 0u64;
        for byte in token {
            if !byte.is_ascii_digit() {
                return None;
            }
            value = value
                .checked_mul(10)?
                .checked_add(u64::from(*byte - b'0'))?;
        }
        return Some(value);
    };
    if digits.is_empty() {
        return None;
    }
    let mut value = 0u64;
    for byte in digits {
        let digit = match byte {
            b'0'..=b'9' => u64::from(*byte - b'0'),
            b'a'..=b'f' => u64::from(*byte - b'a' + 10),
            b'A'..=b'F' => u64::from(*byte - b'A' + 10),
            _ => return None,
        };
        value = value.checked_mul(16)?.checked_add(digit)?;
    }
    Some(value)
}

fn parse_record(line: &[u8]) -> Option<Record<'_>> {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    let mut parts = line
        .split(|b| *b == b' ' || *b == b'\t')
        .filter(|p| !p.is_empty());
    let tag = parts.next()?;
    if tag.len() > 16 || !tag.iter().all(u8::is_ascii_alphanumeric) {
        return None;
    }
    let mut fields = [None; 4];
    for part in parts {
        let Some(split) = part.iter().position(|b| *b == b'=') else {
            continue;
        };
        let (key, value) = part.split_at(split);
        let raw = value.get(1..)?;
        let slot = match key {
            b"a" => 0,
            b"b" => 1,
            b"c" => 2,
            b"d" => 3,
            _ => continue,
        };
        if let Some(value) = fields.get_mut(slot) {
            *value = parse_hex(raw);
        }
    }
    Some(Record { tag, fields })
}

fn field(record: Record<'_>, index: usize) -> Option<u32> {
    u32::try_from(record.fields.get(index).copied().flatten()?).ok()
}

fn count_tag(report: &mut VmEvidenceReport, tag: &[u8]) {
    for item in report.tags.iter_mut().take(report.tag_len) {
        if item.name.get(..usize::from(item.len)) == Some(tag) {
            item.count = item.count.saturating_add(1);
            return;
        }
    }
    if report.tag_len == MAX_TAGS {
        report.tag_overflow = report.tag_overflow.saturating_add(1);
        return;
    }
    let Some(item) = report.tags.get_mut(report.tag_len) else {
        return;
    };
    for (index, byte) in tag.iter().copied().enumerate() {
        let Some(dst) = item.name.get_mut(index) else {
            return;
        };
        *dst = byte;
    }
    item.len = tag.len() as u8;
    item.count = 1;
    report.tag_len += 1;
}

fn diagnostic_slot(tag: &[u8]) -> Option<usize> {
    match tag {
        b"KdNoMon" => Some(0),
        b"KdSupChk" => Some(1),
        b"KdEnRet" => Some(2),
        b"KdAllocD" => Some(3),
        b"KdSubmitD" => Some(4),
        b"KdPageOp" => Some(5),
        b"FlipVis" => Some(6),
        b"GateKick" => Some(7),
        b"PwrPlan" => Some(8),
        b"EvoSafe" => Some(9),
        _ => None,
    }
}

fn update_diagnostic_tag(
    report: &mut VmEvidenceReport,
    record: Record<'_>,
    values: [Option<u32>; 4],
) {
    let Some(index) = diagnostic_slot(record.tag) else {
        return;
    };
    let Some(item) = report.diagnostic_tags.get_mut(index) else {
        return;
    };
    for (offset, byte) in record.tag.iter().copied().enumerate() {
        let Some(dst) = item.name.get_mut(offset) else {
            return;
        };
        *dst = byte;
    }
    item.len = record.tag.len() as u8;
    item.count = item.count.saturating_add(1);
    item.last_fields = values;
    report.diagnostic_tag_len = report.diagnostic_tag_len.max(index.saturating_add(1));
}

fn display_mut(report: &mut VmEvidenceReport, id: u32) -> Option<&mut DisplayEvidence> {
    if let Some(index) = report
        .displays
        .iter()
        .take(report.display_len)
        .position(|entry| entry.display_id == id)
    {
        return report.displays.get_mut(index);
    }
    if report.display_len >= MAX_DISPLAYS {
        return None;
    }
    let index = report.display_len;
    let entry = report.displays.get_mut(index)?;
    *entry = DisplayEvidence {
        display_id: id,
        ..DisplayEvidence::EMPTY
    };
    report.display_len += 1;
    Some(entry)
}

fn nonzero_status(report: &mut VmEvidenceReport, status: Option<u32>) {
    if status.is_some_and(|value| value != 0) {
        report.nonzero_status_records = report.nonzero_status_records.saturating_add(1);
        report.overall = Verdict::Fail;
    }
}

/// Decode the KMD ring's text dump. The routine is allocation-free and bounded by `bytes`.
pub fn decode(bytes: &[u8]) -> VmEvidenceReport {
    let mut report = VmEvidenceReport::EMPTY;
    report.ring_saturated = bytes.len() >= KLOG_RING_BYTES;
    let mut first_nonblank = true;
    for raw_line in bytes.split(|b| *b == b'\n') {
        if raw_line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        report.total_records = report.total_records.saturating_add(1);
        let Some(record) = parse_record(raw_line) else {
            report.malformed_records = report.malformed_records.saturating_add(1);
            if first_nonblank {
                report.wraparound_suspected = true;
            }
            first_nonblank = false;
            continue;
        };
        first_nonblank = false;
        report.parsed_records = report.parsed_records.saturating_add(1);
        count_tag(&mut report, record.tag);
        let a = field(record, 0);
        let b = field(record, 1);
        let c = field(record, 2);
        let d = field(record, 3);
        update_diagnostic_tag(&mut report, record, [a, b, c, d]);
        match record.tag {
            b"ProbeOK" => {
                report.start_device_seen = true;
                report.boot0 = a;
                report.boot42 = b;
                report.chip_id = c;
                report.arch_family = d;
            }
            b"StartBAR0" | b"StartBAR1" | b"StartBAR2" => report.start_device_seen = true,
            b"EvoGate" => {
                report.gate_reached = a;
                report.window_mask = b;
                report.head_count = c;
                report.display_channel_count = d;
            }
            b"EvoRoot" => {
                report.gate1_failure |=
                    a.is_some_and(|value| value != 0) || b.is_some_and(|value| value != 0);
                nonzero_status(&mut report, a);
                nonzero_status(&mut report, b);
            }
            b"EvoCaps" => {
                report.gate1_failure |= a.is_some_and(|value| value != 0);
                nonzero_status(&mut report, a);
            }
            b"EvoAlloc" => {
                if let Some(stage) = a {
                    match stage {
                        1 => {
                            report.alloc_core_mask |= 1;
                            if b != Some(0) {
                                report.gate2_failure = true;
                                nonzero_status(&mut report, b);
                            }
                        }
                        2 => {
                            report.alloc_core_mask |= 2;
                            if b != Some(0) {
                                report.gate2_failure = true;
                                nonzero_status(&mut report, b);
                            }
                        }
                        3 => {
                            report.alloc_core_mask |= 4;
                            if b != c {
                                report.gate2_failure = true;
                            }
                        }
                        _ => {
                            let bit = 1u16.checked_shl(stage & 0xf).unwrap_or(0);
                            match stage & !0xf {
                                0x20 => {
                                    report.alloc_window_pb_mask |= bit;
                                    if b != Some(0) {
                                        report.gate2_failure = true;
                                        nonzero_status(&mut report, b);
                                    }
                                }
                                0x30 => {
                                    report.alloc_window_channel_mask |= bit;
                                    if b != Some(0) {
                                        report.gate2_failure = true;
                                        nonzero_status(&mut report, b);
                                    }
                                }
                                0x40 => {
                                    report.alloc_window_ctrl_mask |= bit;
                                    if b != c {
                                        report.gate2_failure = true;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
            b"KdSupChk" => nonzero_status(&mut report, d),
            b"KdEnRet" => nonzero_status(&mut report, b),
            b"EvoAct" => {
                report.active_status = a;
                report.active_display_id = b;
                report.active_sor_raw = c;
                nonzero_status(&mut report, a);
            }
            b"EvoSup" => {
                report.supported_status = a;
                report.supported_mask = b;
                nonzero_status(&mut report, a);
            }
            b"EvoHot" => {
                report.hotplug_status = a;
                report.hotplug_mask = b;
                nonzero_status(&mut report, a);
            }
            b"EvoTyp" => {
                if let Some(entry) = a.and_then(|id| display_mut(&mut report, id)) {
                    entry.last_status = b;
                    entry.connector_type = c;
                    nonzero_status(&mut report, b);
                }
            }
            b"EvoOr" => {
                if let Some(entry) = a.and_then(|id| display_mut(&mut report, id)) {
                    entry.last_status = b;
                    entry.or_type = c;
                    entry.protocol = d;
                    nonzero_status(&mut report, b);
                }
            }
            b"EvoIdx" => {
                if let Some(entry) = a.and_then(|id| display_mut(&mut report, id)) {
                    entry.sor_index = c;
                    entry.last_status = b;
                    nonzero_status(&mut report, b);
                }
            }
            b"EvoDfp" => {
                if let Some(entry) = a.and_then(|id| display_mut(&mut report, id)) {
                    entry.last_status = b;
                    entry.dfp_flags = c;
                    entry.dfp_link_state_bits = c.map(|flags| (flags >> 20) & 0x3);
                    entry.uhbr_supported = d;
                    nonzero_status(&mut report, b);
                }
            }
            b"EvoHeadLk" => {
                if let Some(entry) = a.and_then(|tag| display_mut(&mut report, tag as u32)) {
                    // The logger truncates the high 32-bit half of the packed lanes/BW value.
                    entry.link_lanes = None;
                    entry.link_bandwidth = b;
                    entry.fec_enabled = c;
                }
            }
            b"EvoKick" => {
                report.kick_records = report.kick_records.saturating_add(1);
                report.last_kick_stage = a;
                report.last_kick_put_low = b;
                report.last_kick_get_low = c;
                report.last_kick_result_low = d;
            }
            b"GateKick" => {
                report.interlock_records = report.interlock_records.saturating_add(1);
                report.last_interlock_decision = a;
            }
            tag if tag == b"EvoNotify" || tag == b"EvoInter" => {
                report.interlock_records = report.interlock_records.saturating_add(1)
            }
            _ => {}
        }
    }
    report.wraparound_suspected |= report.ring_saturated;
    derive_gates(&mut report);
    report
}

fn derive_gates(report: &mut VmEvidenceReport) {
    let has = |name: &[u8]| {
        report
            .tags
            .iter()
            .take(report.tag_len)
            .any(|item| item.name() == core::str::from_utf8(name).unwrap_or(""))
    };
    let root_caps = has(b"EvoRoot") && has(b"EvoCaps");
    if let Some(gate) = report.gates.get_mut(0) {
        gate.verdict = if report.gate1_failure && root_caps {
            Verdict::Fail
        } else if root_caps {
            Verdict::Pass
        } else {
            Verdict::Warn
        };
    }
    let alloc = has(b"EvoAlloc");
    if let Some(gate) = report.gates.get_mut(1) {
        let full_core = report.alloc_core_mask & 0x7 == 0x7;
        let complete_window = report.alloc_window_pb_mask
            & report.alloc_window_channel_mask
            & report.alloc_window_ctrl_mask
            != 0;
        gate.verdict = if alloc && report.gate2_failure {
            Verdict::Fail
        } else if full_core && complete_window {
            Verdict::Pass
        } else {
            Verdict::Warn
        };
    }
    // Compact klog records discard high 32-bit PUT/GET and completion bits, so a kick
    // attempt alone cannot prove GET progress or notifier completion.
    if let Some(gate) = report.gates.get_mut(2) {
        gate.verdict = Verdict::Warn;
    }
    // GateKick logs policy consultation, not an interlocked UPDATE result.
    if let Some(gate) = report.gates.get_mut(3) {
        gate.verdict = Verdict::Warn;
    }
    // Visibility/Present records do not prove monitor pixel delivery.
    if let Some(gate) = report.gates.get_mut(4) {
        gate.verdict = Verdict::Warn;
    }
    report.overall = if report.nonzero_status_records != 0
        || report
            .gates
            .iter()
            .any(|gate| gate.verdict == Verdict::Fail)
    {
        Verdict::Fail
    } else if report
        .gates
        .iter()
        .all(|gate| gate.verdict == Verdict::Pass)
    {
        Verdict::Pass
    } else {
        Verdict::Warn
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_documented_connector_and_gate_excerpt() {
        let log = b"ProbeOK a=0x00000001 b=0x174a1000 c=0x174 d=0x5\nEvoGate a=0x1 b=0xff c=0x4 d=0x54\nEvoRoot a=0x0 b=0x0 c=0x0 d=0x0\nEvoCaps a=0x0 b=0x24 c=0x0 d=0x0\nEvoSup a=0x0 b=0x7f00 c=0x7f00 d=0x0\nEvoHot a=0x0 b=0x800 c=0x0 d=0x0\nEvoAct a=0x1f b=0x0 c=0x0 d=0x0\nEvoTyp a=0x800 b=0x0 c=0x2 d=0x0\nEvoOr a=0x800 b=0x0 c=0x2 d=0x8\nEvoIdx a=0x800 b=0x0 c=0x3 d=0x1\nEvoDfp a=0x800 b=0x0 c=0x0208001b d=0x0\n";
        let report = decode(log);
        assert_eq!(report.chip_id, Some(0x174));
        assert_eq!(report.gate_reached, Some(1));
        assert_eq!(report.supported_mask, Some(0x7f00));
        assert_eq!(report.hotplug_mask, Some(0x800));
        let display = report
            .displays
            .get(0)
            .copied()
            .unwrap_or(DisplayEvidence::EMPTY);
        assert_eq!(display.display_id, 0x800);
        assert_eq!(display.sor_index, Some(3));
        assert_eq!(display.protocol, Some(8));
        assert_eq!(
            report.gates.first().map(|gate| gate.verdict),
            Some(Verdict::Pass)
        );
        assert_eq!(report.overall, Verdict::Fail);
    }

    #[test]
    fn arbitrary_bytes_are_total_and_report_pressure() {
        let input = [0xff; KLOG_RING_BYTES + 1];
        let report = decode(&input);
        assert!(report.ring_saturated);
        assert!(report.wraparound_suspected);
        assert_eq!(report.malformed_records, 1);
    }

    #[test]
    fn deterministic_arbitrary_byte_corpus_never_panics() {
        let mut state = 0x9e37_79b9u32;
        let mut bytes = [0u8; 513];
        for len in 0..=bytes.len() {
            for byte in bytes.iter_mut().take(len) {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                *byte = state as u8;
            }
            let _ = decode(bytes.get(..len).unwrap_or_default());
        }
    }

    #[test]
    fn accepts_text_and_binary_named_dump_as_same_bytes() {
        let report = decode(b"EvoAlloc a=0x1 b=0x0 c=0x7ec45000 d=0x0\n");
        assert_eq!(
            report.gates.get(1).map(|gate| gate.verdict),
            Some(Verdict::Warn)
        );
    }

    #[test]
    fn gate_two_requires_successful_core_and_one_window() {
        let ok = decode(b"EvoAlloc a=0x1 b=0x0 c=0x7ec45000 d=0x0\nEvoAlloc a=0x2 b=0x0 c=0x0 d=0x0\nEvoAlloc a=0x3 b=0x4 c=0x4 d=0x0\nEvoAlloc a=0x20 b=0x0 c=0x7ec44000 d=0x0\nEvoAlloc a=0x30 b=0x0 c=0x4 d=0x0\nEvoAlloc a=0x40 b=0x0 c=0x0 d=0x0\n");
        assert_eq!(
            ok.gates.get(1).map(|gate| gate.verdict),
            Some(Verdict::Pass)
        );
        let failed =
            decode(b"EvoAlloc a=0x1 b=0x0 c=0x1000 d=0x0\nEvoAlloc a=0x2 b=0x65 c=0x0 d=0x0\n");
        assert_eq!(
            failed.gates.get(1).map(|gate| gate.verdict),
            Some(Verdict::Fail)
        );
    }

    #[test]
    fn kick_and_interlock_are_reported_as_attempts_not_completion_proof() {
        let report = decode(b"EvoKick a=0x2 b=0x0 c=0x4 d=0x1\nGateKick a=0x1 b=0x0 c=0x2 d=0x0\n");
        assert_eq!(report.last_kick_stage, Some(2));
        assert_eq!(report.last_kick_get_low, Some(4));
        assert_eq!(report.last_interlock_decision, Some(1));
        assert_eq!(
            report.gates.get(2).map(|gate| gate.verdict),
            Some(Verdict::Warn)
        );
        assert_eq!(
            report.gates.get(3).map(|gate| gate.verdict),
            Some(Verdict::Warn)
        );
    }

    #[test]
    fn glm_spark_diagnostic_tags_keep_latest_raw_fields_and_counts() {
        let report = decode(b"KdNoMon a=0x780 b=0x438 c=0x0 d=0x0\nKdNoMon a=0x780 b=0x438 c=0x0 d=0x0\nKdEnRet a=0x3 b=0xc0262507 c=0x0 d=0x0\nFlipVis a=0x1 b=0x0 c=0x0 d=0x0\nPwrPlan a=0x1 b=0x2 c=0x3 d=0x4\n");
        let preferred = report
            .diagnostic_tags
            .iter()
            .find(|tag| tag.name() == "KdNoMon");
        assert_eq!(preferred.map(|tag| tag.count), Some(2));
        assert_eq!(
            preferred.and_then(|tag| tag.last_fields.first().copied().flatten()),
            Some(0x780)
        );
        assert_eq!(report.nonzero_status_records, 1);
    }
}
