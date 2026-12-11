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
pub const MAX_DDI_TAGS: usize = 32;
pub const MAX_KD_DDI_NAMES: usize = 9;

/// Gate-5 journal summary from the binary dump format
/// (`display::gate5_journal::decode_journal`): the write-ahead ring
/// the KMD flushes on seal/stop. Re-exported here so evidence
/// tooling has one entry point for both ring shapes.
pub use super::display::gate5_journal::JournalDecode;

/// Decode a gate-5 binary journal dump (chronological 16-byte
/// entries). `hung_step_id()` on the result names the step an
/// unclosed write-ahead intent belongs to.
pub fn decode_gate5_journal(bytes: &[u8]) -> JournalDecode {
    super::display::gate5_journal::decode_journal(bytes)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KdDdiCount {
    pub name: &'static str,
    pub count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KdLogSummary {
    pub ddies: [KdDdiCount; MAX_KD_DDI_NAMES],
    pub timed_lines: u32,
    pub first_time_ms: Option<u32>,
    pub last_time_ms: Option<u32>,
    pub max_gap_ms: Option<u32>,
}

impl KdLogSummary {
    pub const EMPTY: Self = Self {
        ddies: [
            KdDdiCount {
                name: "DxgkDdiPresent",
                count: 0,
            },
            KdDdiCount {
                name: "DxgkDdiSubmitCommand",
                count: 0,
            },
            KdDdiCount {
                name: "DxgkDdiSetVidPnSourceVisibility",
                count: 0,
            },
            KdDdiCount {
                name: "DxgkDdiSetVidPnSourceAddress",
                count: 0,
            },
            KdDdiCount {
                name: "DxgkDdiSetVidPnSourceAddressWithMultiPlaneOverlay3",
                count: 0,
            },
            KdDdiCount {
                name: "DxgkDdiControlInterrupt",
                count: 0,
            },
            KdDdiCount {
                name: "DxgkDdiControlInterrupt2",
                count: 0,
            },
            KdDdiCount {
                name: "DxgkDdiDpcRoutine",
                count: 0,
            },
            KdDdiCount {
                name: "DxgkDdiInterruptRoutine",
                count: 0,
            },
        ],
        timed_lines: 0,
        first_time_ms: None,
        last_time_ms: None,
        max_gap_ms: None,
    };
}

/// Best-effort parser for optional plain-text kd logs. Counts recognized DDI symbol
/// names per line and timestamps in `HH:MM:SS.mmm` form; it does not infer events
/// from debugger prose that lacks these explicit names.
pub fn decode_kd_log(bytes: &[u8]) -> KdLogSummary {
    let mut out = KdLogSummary::EMPTY;
    let mut previous = None;
    for line in bytes.split(|b| *b == b'\n') {
        for item in &mut out.ddies {
            if line
                .windows(item.name.len())
                .any(|window| window == item.name.as_bytes())
            {
                item.count = item.count.saturating_add(1);
            }
        }
        if let Some(time) = parse_timestamp(line) {
            out.timed_lines = out.timed_lines.saturating_add(1);
            out.first_time_ms.get_or_insert(time);
            if let Some(old) = previous {
                let gap = if time >= old {
                    time - old
                } else {
                    86_400_000u32.saturating_sub(old).saturating_add(time)
                };
                out.max_gap_ms = Some(out.max_gap_ms.map_or(gap, |current| current.max(gap)));
            }
            previous = Some(time);
            out.last_time_ms = Some(time);
        }
    }
    out
}

fn parse_timestamp(line: &[u8]) -> Option<u32> {
    if line.len() < 12 {
        return None;
    }
    for start in 0..=line.len() - 12 {
        let s = line.get(start..start + 12)?;
        if s.get(2) != Some(&b':') || s.get(5) != Some(&b':') || s.get(8) != Some(&b'.') {
            continue;
        }
        let digit = |range: core::ops::Range<usize>| -> Option<u32> {
            let mut n = 0u32;
            for b in s.get(range)? {
                if !b.is_ascii_digit() {
                    return None;
                }
                n = n.checked_mul(10)?.checked_add(u32::from(*b - b'0'))?;
            }
            Some(n)
        };
        let h = digit(0..2)?;
        let m = digit(3..5)?;
        let sec = digit(6..8)?;
        let ms = digit(9..12)?;
        if h < 24 && m < 60 && sec < 60 && ms < 1000 {
            return h
                .checked_mul(3_600_000)?
                .checked_add(m.checked_mul(60_000)?)?
                .checked_add(sec.checked_mul(1000)?)?
                .checked_add(ms);
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DdiTagCount {
    pub name: [u8; 16],
    pub len: u8,
    pub count: u32,
    pub max_identical_run: u32,
    pub last_fields: [Option<u32>; 4],
}

impl DdiTagCount {
    const EMPTY: Self = Self {
        name: [0; 16],
        len: 0,
        count: 0,
        max_identical_run: 0,
        last_fields: [None; 4],
    };
    pub fn name(&self) -> &str {
        core::str::from_utf8(self.name.get(..usize::from(self.len)).unwrap_or_default())
            .unwrap_or("")
    }
}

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
pub struct HeadReadbackEvidence {
    pub phase: Option<u32>,
    pub head_index: Option<u32>,
    pub display_id: Option<u32>,
    pub status_bits: Option<u32>,
    pub protocol: Option<u32>,
    pub link_bandwidth: Option<u32>,
    pub link_lanes: Option<u32>,
    pub vblank_counter: Option<u32>,
    pub fec_enabled: Option<u32>,
}

impl HeadReadbackEvidence {
    const EMPTY: Self = Self {
        phase: None,
        head_index: None,
        display_id: None,
        status_bits: None,
        protocol: None,
        link_bandwidth: None,
        link_lanes: None,
        vblank_counter: None,
        fec_enabled: None,
    };
}

/// Summary fields retained from the read-only `AmpEdid` / `AmpEdOk` records.
/// The actual EDID bytes are not included in the klog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EdidReadbackEvidence {
    pub probe_records: u32,
    pub probe_bit: Option<u32>,
    pub transport_status: Option<u32>,
    pub rm_status: Option<u32>,
    pub reported_bytes: Option<u32>,
    pub validation_records: u32,
    pub checksum_valid: Option<bool>,
    pub checksum_sum: Option<u32>,
}

impl EdidReadbackEvidence {
    const EMPTY: Self = Self {
        probe_records: 0,
        probe_bit: None,
        transport_status: None,
        rm_status: None,
        reported_bytes: None,
        validation_records: 0,
        checksum_valid: None,
        checksum_sum: None,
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

/// Latest throttled WDDM/display diagnostic samples retained from the text ring.
/// The fields are counters/arguments, not a hardware activity measurement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayCounterSamples {
    pub scan_c_records: u32,
    pub scan_c: [Option<u32>; 4],
    pub qcf_c_records: u32,
    pub qcf_c: [Option<u32>; 4],
    pub pres_hwq_records: u32,
    pub pres_hwq_last: [Option<u32>; 4],
    pub setvis_c_records: u32,
    pub setvis_c: [Option<u32>; 4],
    pub setvis_d_records: u32,
    pub setvis_d: [Option<u32>; 4],
    pub setvis_e_records: u32,
    pub setvis_e: [Option<u32>; 4],
    pub setvis_i_records: u32,
    pub setvis_i: [Option<u32>; 4],
}

impl DisplayCounterSamples {
    const EMPTY: Self = Self {
        scan_c_records: 0,
        scan_c: [None; 4],
        qcf_c_records: 0,
        qcf_c: [None; 4],
        pres_hwq_records: 0,
        pres_hwq_last: [None; 4],
        setvis_c_records: 0,
        setvis_c: [None; 4],
        setvis_d_records: 0,
        setvis_d: [None; 4],
        setvis_e_records: 0,
        setvis_e: [None; 4],
        setvis_i_records: 0,
        setvis_i: [None; 4],
    };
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
    pub ddi_tags: [DdiTagCount; MAX_DDI_TAGS],
    pub ddi_tag_len: usize,
    pub ddi_counter_values: [Option<u32>; 10],
    pub max_identical_ddi_tag: [u8; 16],
    pub max_identical_ddi_tag_len: u8,
    pub max_identical_ddi_args: [Option<u32>; 4],
    pub max_identical_ddi_run: u32,
    pub control_interrupt_enable_calls: u32,
    pub vsync_event_records: u32,
    pub dma_completion_records: u32,
    /// True when the ring contains full-WDDM `Ddi*` records. In that mode,
    /// the KMDOD-only software `KdVsync` timer is expected to be absent.
    pub full_wddm_mode: bool,
    pub display_counters: DisplayCounterSamples,
    pub edid: EdidReadbackEvidence,
    pub latest_visibility_total: Option<u32>,
    pub latest_visibility_true: Option<u32>,
    pub estimated_lost_visibility_records: Option<u32>,
    pub hang_signature: bool,
    /// Gate-5 journal text records (`G5Rb`/`G5Jnl`/`G5Fail`) seen in
    /// the ring; see `update_gate5` for the field packing.
    pub g5_records: u32,
    pub g5_failures: u32,
    pub g5_last_step_id: Option<u32>,
    pub g5_last_status: Option<u32>,
    pub g5_last_elapsed_ms: Option<u32>,
    pub g5_sealed_status: Option<u32>,
    /// Step whose checkpoint intent has no matching outcome yet:
    /// the text-ring bisect answer when the binary dump is absent.
    pub g5_unclosed_step_id: Option<u32>,
    pub tags: [TagCount; MAX_TAGS],
    pub tag_len: usize,
    pub diagnostic_tags: [DiagnosticTag; MAX_DIAGNOSTIC_TAGS],
    pub diagnostic_tag_len: usize,
    pub displays: [DisplayEvidence; MAX_DISPLAYS],
    pub display_len: usize,
    pub heads: [HeadReadbackEvidence; MAX_DISPLAYS],
    pub head_len: usize,
    pub gates: [GateResult; 5],
    pub overall: Verdict,
}

impl VmEvidenceReport {
    pub fn max_identical_ddi_tag_name(&self) -> &str {
        core::str::from_utf8(
            self.max_identical_ddi_tag
                .get(..usize::from(self.max_identical_ddi_tag_len))
                .unwrap_or_default(),
        )
        .unwrap_or("")
    }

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
        ddi_tags: [DdiTagCount::EMPTY; MAX_DDI_TAGS],
        ddi_tag_len: 0,
        ddi_counter_values: [None; 10],
        max_identical_ddi_tag: [0; 16],
        max_identical_ddi_tag_len: 0,
        max_identical_ddi_args: [None; 4],
        max_identical_ddi_run: 0,
        control_interrupt_enable_calls: 0,
        vsync_event_records: 0,
        dma_completion_records: 0,
        full_wddm_mode: false,
        display_counters: DisplayCounterSamples::EMPTY,
        edid: EdidReadbackEvidence::EMPTY,
        latest_visibility_total: None,
        latest_visibility_true: None,
        estimated_lost_visibility_records: None,
        hang_signature: false,
        g5_records: 0,
        g5_failures: 0,
        g5_last_step_id: None,
        g5_last_status: None,
        g5_last_elapsed_ms: None,
        g5_sealed_status: None,
        g5_unclosed_step_id: None,
        tags: [TagCount::EMPTY; MAX_TAGS],
        tag_len: 0,
        diagnostic_tags: [DiagnosticTag::EMPTY; MAX_DIAGNOSTIC_TAGS],
        diagnostic_tag_len: 0,
        displays: [DisplayEvidence::EMPTY; MAX_DISPLAYS],
        display_len: 0,
        heads: [HeadReadbackEvidence::EMPTY; MAX_DISPLAYS],
        head_len: 0,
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

/// Tags emitted at DDI entry points or their directly-associated wrappers.
/// Aggregate `DdiCnt*` and argument-dump `DdiPres*` rows are intentionally not
/// classified as independent DDI calls.
fn is_ddi_tag(tag: &[u8]) -> bool {
    matches!(
        tag,
        b"DdiCrDev"
            | b"DdiCrAlloc"
            | b"DdiOpenAl"
            | b"DdiRender"
            | b"DdiSubmit"
            | b"DdiPres0"
            | b"PresFl"
            | b"DdiCrProc"
            | b"DdiCrCtx"
            | b"DdiEscape"
            | b"DdiPower"
            | b"DdiQDEG"
            | b"DdiQEng"
            | b"KdDescAl"
            | b"SetVis"
            | b"SetVisN"
            | b"FlipVis"
            | b"SetSrcMpo"
            | b"CommitVP"
            | b"SetTimng"
            | b"IsSupVPn"
            | b"EnumCofn"
            | b"RecVidPn"
            | b"RecMonM"
            | b"QDevDesc"
            | b"ChildStat"
            | b"ChildRel"
            | b"CtrlInt"
            | b"CtrlInt2"
            | b"CtrlInt3"
            | b"Preempt"
            | b"UpdMonLI"
            | b"QryConnC"
            | b"GetScanL"
            | b"UpdActVP"
            | b"DdiPresent"
    )
}

fn update_ddi(report: &mut VmEvidenceReport, record: Record<'_>, values: [Option<u32>; 4]) {
    if record.tag.starts_with(b"Ddi") {
        report.full_wddm_mode = true;
    }
    // Completion-like tags do not all belong in the DDI-entry census. Count
    // them before the `is_ddi_tag` filter so KdVsync/DMA records are retained.
    if record.tag == b"KdVsync" {
        report.vsync_event_records = report.vsync_event_records.saturating_add(1);
    }
    if matches!(record.tag, b"DmaDone" | b"DmaComp" | b"DmaNotify") {
        report.dma_completion_records = report.dma_completion_records.saturating_add(1);
    }
    if !is_ddi_tag(record.tag) {
        return;
    }
    let index = if let Some(i) = report
        .ddi_tags
        .iter()
        .take(report.ddi_tag_len)
        .position(|item| item.name() == core::str::from_utf8(record.tag).unwrap_or(""))
    {
        i
    } else {
        if report.ddi_tag_len >= MAX_DDI_TAGS {
            return;
        }
        let i = report.ddi_tag_len;
        let Some(item) = report.ddi_tags.get_mut(i) else {
            return;
        };
        for (j, byte) in record.tag.iter().copied().enumerate() {
            if let Some(dst) = item.name.get_mut(j) {
                *dst = byte;
            }
        }
        item.len = record.tag.len() as u8;
        report.ddi_tag_len += 1;
        i
    };
    let Some(item) = report.ddi_tags.get_mut(index) else {
        return;
    };
    item.count = item.count.saturating_add(1);
    let same = item.last_fields == values;
    item.max_identical_run = if same {
        item.max_identical_run.saturating_add(1)
    } else {
        1
    };
    item.last_fields = values;
    if item.max_identical_run > report.max_identical_ddi_run {
        report.max_identical_ddi_run = item.max_identical_run;
        report.max_identical_ddi_args = values;
        report.max_identical_ddi_tag = item.name;
        report.max_identical_ddi_tag_len = item.len;
    }
    if matches!(record.tag, b"CtrlInt") && values.get(1).copied().flatten().is_some_and(|v| v != 0)
        || matches!(record.tag, b"CtrlInt2" | b"CtrlInt3")
            && values.get(1).copied().flatten() == Some(0)
    {
        report.control_interrupt_enable_calls =
            report.control_interrupt_enable_calls.saturating_add(1);
    }
    if record.tag == b"SetVisN" {
        report.latest_visibility_total = values.first().copied().flatten();
        report.latest_visibility_true = values.get(1).copied().flatten();
    }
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

fn head_mut(
    report: &mut VmEvidenceReport,
    phase: u32,
    head_index: u32,
) -> Option<&mut HeadReadbackEvidence> {
    if let Some(index) = report
        .heads
        .iter()
        .take(report.head_len)
        .position(|head| head.phase == Some(phase) && head.head_index == Some(head_index))
    {
        return report.heads.get_mut(index);
    }
    if report.head_len >= MAX_DISPLAYS {
        return None;
    }
    let index = report.head_len;
    let head = report.heads.get_mut(index)?;
    *head = HeadReadbackEvidence {
        phase: Some(phase),
        head_index: Some(head_index),
        ..HeadReadbackEvidence::EMPTY
    };
    report.head_len += 1;
    report.heads.get_mut(index)
}

/// Fold one gate-5 journal text record into the report. Packing
/// (`gate5_rollback_model::klog_fields`): `a = step_id |
/// status_code << 16`, `b = elapsed_ms`, `c = completed_mask`,
/// `d = budget_remaining_ms`. Tags: `G5Rb` undo outcomes, `G5Jnl`
/// checkpoints (intent+outcome) and seal, `G5Fail` failures/holds.
/// An intent (status 0) opens `g5_unclosed_step_id`; the matching
/// step's outcome closes it — the text-only hang bisect.
fn update_gate5(report: &mut VmEvidenceReport, tag: &[u8], a: Option<u32>, b: Option<u32>) {
    if !matches!(tag, b"G5Rb" | b"G5Jnl" | b"G5Fail") {
        return;
    }
    report.g5_records = report.g5_records.saturating_add(1);
    if tag == b"G5Fail" {
        report.g5_failures = report.g5_failures.saturating_add(1);
    }
    let Some(a) = a else {
        return;
    };
    let step_id = a & 0xffff;
    let status = (a >> 16) & 0xffff;
    report.g5_last_step_id = Some(step_id);
    report.g5_last_status = Some(status);
    report.g5_last_elapsed_ms = b;
    if status == 0 {
        report.g5_unclosed_step_id = Some(step_id);
    } else {
        if report.g5_unclosed_step_id == Some(step_id) {
            report.g5_unclosed_step_id = None;
        }
        if (6..=8).contains(&status) {
            report.g5_sealed_status = Some(status);
        }
    }
}

fn nonzero_status(report: &mut VmEvidenceReport, status: Option<u32>) {
    if status.is_some_and(|value| value != 0) {
        report.nonzero_status_records = report.nonzero_status_records.saturating_add(1);
        report.overall = Verdict::Fail;
    }
}

fn set_ddi_counter_sample(report: &mut VmEvidenceReport, offset: usize, values: [Option<u32>; 4]) {
    for (index, value) in values.into_iter().enumerate() {
        if let Some(slot) = report
            .ddi_counter_values
            .get_mut(offset.saturating_add(index))
        {
            *slot = value;
        }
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
        update_ddi(&mut report, record, [a, b, c, d]);
        update_diagnostic_tag(&mut report, record, [a, b, c, d]);
        update_gate5(&mut report, record.tag, a, b);
        match record.tag {
            b"DdiCnt1" => {
                set_ddi_counter_sample(&mut report, 0, [a, b, c, d]);
            }
            b"DdiCnt2" => {
                set_ddi_counter_sample(&mut report, 4, [a, b, c, d]);
            }
            b"DdiCnt3" => {
                set_ddi_counter_sample(&mut report, 8, [a, b, None, None]);
            }
            b"ScanC" => {
                report.display_counters.scan_c_records =
                    report.display_counters.scan_c_records.saturating_add(1);
                report.display_counters.scan_c = [a, b, c, d];
            }
            b"QcfC" => {
                report.display_counters.qcf_c_records =
                    report.display_counters.qcf_c_records.saturating_add(1);
                report.display_counters.qcf_c = [a, b, c, d];
            }
            b"PresHwQ" => {
                report.display_counters.pres_hwq_records =
                    report.display_counters.pres_hwq_records.saturating_add(1);
                report.display_counters.pres_hwq_last = [a, b, c, d];
            }
            b"SetVisC" => {
                report.display_counters.setvis_c_records =
                    report.display_counters.setvis_c_records.saturating_add(1);
                report.display_counters.setvis_c = [a, b, c, d];
            }
            b"SetVisD" => {
                report.display_counters.setvis_d_records =
                    report.display_counters.setvis_d_records.saturating_add(1);
                report.display_counters.setvis_d = [a, b, c, d];
            }
            b"SetVisE" => {
                report.display_counters.setvis_e_records =
                    report.display_counters.setvis_e_records.saturating_add(1);
                report.display_counters.setvis_e = [a, b, c, d];
            }
            b"SetVisI" => {
                report.display_counters.setvis_i_records =
                    report.display_counters.setvis_i_records.saturating_add(1);
                report.display_counters.setvis_i = [a, b, c, d];
            }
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
            b"EvoHead" => {
                if let Some(id_tag) = a {
                    let phase = id_tag >> 8;
                    let head_index = id_tag & 0xff;
                    if let Some(entry) = head_mut(&mut report, phase, head_index) {
                        entry.display_id = b;
                        entry.protocol = c;
                        entry.status_bits = d;
                    }
                }
            }
            b"EvoHeadLk" => {
                if let Some(id_tag) = a {
                    let phase = id_tag >> 8;
                    let head_index = id_tag & 0xff;
                    if let Some(entry) = head_mut(&mut report, phase, head_index) {
                        // `record()` writes eight hex digits per argument, retaining
                        // bandwidth in `b` and vblank in `d`; lane count and scanline
                        // occupy the lost high halves.
                        entry.link_bandwidth = b;
                        entry.link_lanes = None;
                        entry.fec_enabled = c;
                        entry.vblank_counter = d;
                    }
                }
            }
            b"AmpEdid" => {
                report.edid.probe_records = report.edid.probe_records.saturating_add(1);
                report.edid.probe_bit = a;
                report.edid.transport_status = b;
                report.edid.rm_status = c;
                report.edid.reported_bytes = d;
            }
            b"AmpEdOk" => {
                report.edid.validation_records = report.edid.validation_records.saturating_add(1);
                report.edid.checksum_valid = a.map(|valid| valid != 0);
                report.edid.checksum_sum = b;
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
    let flip_vis_count = report
        .tags
        .iter()
        .take(report.tag_len)
        .find(|t| t.name() == "FlipVis")
        .map_or(0, |t| t.count);
    report.estimated_lost_visibility_records = report
        .latest_visibility_total
        .map(|total| total.saturating_sub(flip_vis_count));
    let is_progress_tag = |name: &str| {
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
    let has_repeated = report
        .ddi_tags
        .iter()
        .take(report.ddi_tag_len)
        .any(|tag| is_progress_tag(tag.name()) && tag.max_identical_run >= 3);
    let has_pending_work = report
        .ddi_tags
        .iter()
        .take(report.ddi_tag_len)
        .any(|tag| is_progress_tag(tag.name()));
    report.hang_signature = has_repeated
        && has_pending_work
        && report.control_interrupt_enable_calls == 0
        && (report.full_wddm_mode || report.vsync_event_records == 0)
        && report.dma_completion_records == 0;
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
    extern crate std;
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
            .first()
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
    fn hang_signature_tracks_repeated_visibility_and_estimates_lost_events() {
        let mut log = std::vec::Vec::new();
        log.extend_from_slice(b"SetVisN a=0x74e0 b=0x0 c=0x0 d=0x0\n");
        log.extend_from_slice(b"DdiCnt1 a=0x1 b=0x2 c=0x3 d=0x4\n");
        for _ in 0..133 {
            log.extend_from_slice(b"FlipVis a=0x0 b=0x0 c=0x0 d=0x0\n");
        }
        for _ in 0..132 {
            log.extend_from_slice(b"KdDescAl a=0x60 b=0x3 c=0x0 d=0x1000\n");
        }
        for _ in 0..240 {
            log.extend_from_slice(b"PadTag a=0x0 b=0x0 c=0x0 d=0x0\n");
        }
        let report = decode(&log);
        let flip_count = report
            .ddi_tags
            .iter()
            .take(report.ddi_tag_len)
            .find(|tag| tag.name() == "FlipVis")
            .map(|tag| tag.count);
        let desc_count = report
            .ddi_tags
            .iter()
            .take(report.ddi_tag_len)
            .find(|tag| tag.name() == "KdDescAl")
            .map(|tag| tag.count);
        assert_eq!(flip_count, Some(133));
        assert_eq!(desc_count, Some(132));
        assert_eq!(report.latest_visibility_total, Some(0x74e0));
        assert_eq!(report.latest_visibility_true, Some(0));
        assert_eq!(report.ddi_counter_values.get(1).copied().flatten(), Some(2));
        assert_eq!(report.estimated_lost_visibility_records, Some(29_787));
        assert_eq!(report.max_identical_ddi_run, 133);
        assert!(report.hang_signature);
        assert_eq!(report.vsync_event_records, 0);
        assert_eq!(report.control_interrupt_enable_calls, 0);
        assert!(report.ring_saturated);
    }

    #[test]
    fn full_wddm_counter_samples_keep_throttled_values_without_fake_vsync() {
        let report = decode(
            b"DdiCrDev a=0x0 b=0x0 c=0x0 d=0x0\nScanC a=0x400 b=0x100 c=0x8 d=0x0\nQcfC a=0x800 b=0x0 c=0x0 d=0x0\nPresHwQ a=0x1 b=0x2 c=0x3 d=0x4\nSetVisC a=0x3ff b=0x0 c=0x0 d=0x0\nSetVisD a=0x0 b=0x0 c=0x0 d=0x0\nSetVisE a=0x0 b=0x0 c=0x0 d=0x400\nSetVisI a=0x10 b=0x20 c=0x0 d=0x0\n",
        );
        assert!(report.full_wddm_mode);
        assert_eq!(report.vsync_event_records, 0);
        assert_eq!(report.display_counters.scan_c_records, 1);
        assert_eq!(report.display_counters.scan_c[0], Some(1024));
        assert_eq!(report.display_counters.qcf_c[0], Some(2048));
        assert_eq!(report.display_counters.pres_hwq_records, 1);
        assert_eq!(report.display_counters.setvis_c[0], Some(1023));
        assert_eq!(report.display_counters.setvis_e[3], Some(1024));
    }

    #[test]
    fn full_wddm_hang_heuristic_does_not_treat_display_only_timer_as_completion() {
        let report = decode(
            b"DdiCrDev a=0x0 b=0x0 c=0x0 d=0x0\nKdVsync a=0x0 b=0x1 c=0x0 d=0x0\nSetVis a=0x0 b=0x0 c=0x0 d=0x0\nSetVis a=0x0 b=0x0 c=0x0 d=0x0\nSetVis a=0x0 b=0x0 c=0x0 d=0x0\n",
        );
        assert!(report.full_wddm_mode);
        assert_eq!(report.vsync_event_records, 1);
        assert!(report.hang_signature);
    }

    #[test]
    fn kd_log_parser_counts_ddi_symbols_and_timestamps_without_panicking() {
        let summary =
            decode_kd_log(b"12:00:00.010 DxgkDdiPresent begin\n12:00:00.090 DxgkDdiPresent end\n");
        assert_eq!(summary.ddies[0].count, 2);
        assert_eq!(summary.timed_lines, 2);
        assert_eq!(summary.max_gap_ms, Some(80));
        let _ = decode_kd_log(&[0xff; 256]);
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

    #[test]
    fn display_readback_preserves_low_half_vblank_and_edid_summary() {
        let report = decode(
            b"EvoHead a=0x0 b=0x800 c=0x8 d=0x1\nEvoHeadLk a=0x0 b=0x00000014 c=0x1 d=0x00001234\nAmpEdid a=0xb b=0x0 c=0x0 d=0x80\nAmpEdOk a=0x1 b=0x0 c=0x0 d=0x0\n",
        );
        let head = report
            .heads
            .iter()
            .take(report.head_len)
            .find(|head| head.display_id == Some(0x800));
        assert_eq!(head.and_then(|head| head.link_bandwidth), Some(0x14));
        assert_eq!(head.and_then(|head| head.link_lanes), None);
        assert_eq!(head.and_then(|head| head.vblank_counter), Some(0x1234));
        assert_eq!(report.edid.probe_records, 1);
        assert_eq!(report.edid.probe_bit, Some(0xb));
        assert_eq!(report.edid.reported_bytes, Some(128));
        assert_eq!(report.edid.checksum_valid, Some(true));
        assert_eq!(report.edid.checksum_sum, Some(0));
        let unpaired =
            decode(b"EvoAct a=0x0 b=0x800 c=0x0 d=0x0\nEvoHeadLk a=0x0 b=0x14 c=0x0 d=0x22\n");
        assert!(unpaired
            .heads
            .iter()
            .take(unpaired.head_len)
            .all(|head| head.display_id.is_none()));
    }

    #[test]
    fn gate5_text_records_bisect_hang_and_seal() {
        // a = step | status<<16. Checkpoint intent for PublishCore
        // (forward 9) with no outcome => unclosed = 9.
        let hung = decode(
            b"G5Jnl a=0x10009 b=0x2a c=0x1ff d=0x1388\nG5Jnl a=0x9 b=0x2a c=0x1ff d=0x1388\n",
        );
        assert_eq!(hung.g5_records, 2);
        assert_eq!(hung.g5_last_step_id, Some(9));
        assert_eq!(hung.g5_last_status, Some(0));
        assert_eq!(hung.g5_last_elapsed_ms, Some(0x2a));
        assert_eq!(hung.g5_unclosed_step_id, Some(9));
        assert_eq!(hung.g5_sealed_status, None);
        // Outcome closes it; seal + failure fold in.
        let done = decode(
            b"G5Jnl a=0x9 b=0x2a c=0x1ff d=0x1388\nG5Jnl a=0x10009 b=0x40 c=0x3ff d=0x1388\nG5Fail a=0x50015 b=0x50 c=0x3ff d=0x1000\nG5Jnl a=0x6001e b=0x60 c=0x3ff d=0x1000\n",
        );
        assert_eq!(done.g5_records, 4);
        assert_eq!(done.g5_failures, 1);
        assert_eq!(done.g5_unclosed_step_id, None);
        assert_eq!(done.g5_sealed_status, Some(6)); // SealedClean
        assert_eq!(done.g5_last_step_id, Some(30));
        // No G5 records: fields stay at defaults.
        let plain = decode(b"ProbeOK a=0x1 b=0x2 c=0x3 d=0x4\n");
        assert_eq!(plain.g5_records, 0);
        assert_eq!(plain.g5_unclosed_step_id, None);
    }

    #[test]
    fn gate5_binary_dump_delegation_decodes() {
        let d = decode_gate5_journal(&[]);
        assert_eq!(d.valid_entries, 0);
        assert_eq!(d.hung_step_id(), None);
    }
}
