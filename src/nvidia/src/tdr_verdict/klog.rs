//! Bounded klog text parser for the TDR/hang record shapes (`[A]` shape
//! from `kernel-wddm/src/klog.rs` and `docs/TDR_RECOVERY_KERNEL_SPEC.md`
//! §6.1; `[V]` host tests; no hardware/OS calls).

use crate::tdr_recovery::TdrResetRecord;

/// Fixed klog ring capacity (`kernel-wddm/src/klog.rs` `KLOG_CAP`).
pub const KLOG_RING_BYTES: usize = 16 * 1024;
/// Maximum accepted klog tag length for this structural decoder.
pub const MAX_KLOG_TAG_BYTES: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TdrPlanRecord {
    /// `TdrPlan.a`: lifecycle `to_state` code (`present_gate::state_code`).
    pub to_state: u64,
    /// `TdrPlan.b`: plan length.
    pub plan_len: u64,
    /// `TdrPlan.c`: 0 reset plan, 1 restart plan.
    pub is_restart: u64,
    /// `TdrPlan.d`: `restart_after_tdr` code on restart, else 0.
    pub restart_code: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DbgInfoRecord {
    /// `KdDbgInf.a`: `DXGKARG_COLLECTDBGINFO.Reason`.
    pub reason: u64,
    /// `KdDbgInf.b`: requested buffer size.
    pub buffer_size: u64,
    /// `KdDbgInf.c`: bytes written.
    pub written: u64,
    /// `KdDbgInf.d`: monotonic call counter.
    pub call_no: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HwTimeoutRecord {
    /// `HwTout.a`: `GP_GET` pointer value at timeout.
    pub gp_get: u64,
    /// `HwTout.b`: `GP_PUT_READ` pointer value at timeout.
    pub gp_put_rd: u64,
    /// `HwTout.c`: `PB_GET` value at timeout.
    pub pb_get: u64,
    /// `HwTout.d`: node ordinal.
    pub node: u64,
}

/// Last-observed raw records plus structural parser health. `None` means no
/// valid record of that tag was present; counts keep overwrite visibility.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KlogTdrObservations {
    /// Last valid `TdrRst` record when present.
    pub tdr_reset: Option<TdrResetRecord>,
    /// Number of valid `TdrRst` lines observed (including overwritten ones).
    pub tdr_reset_count: u32,
    /// Last valid `TdrPlan` with `is_restart == 0`.
    pub tdr_plan_reset: Option<TdrPlanRecord>,
    /// Last valid `TdrPlan` with `is_restart == 1`.
    pub tdr_plan_restart: Option<TdrPlanRecord>,
    /// Number of valid `TdrPlan` lines observed.
    pub tdr_plan_count: u32,
    /// Last valid `KdDbgInf` record when present.
    pub dbg_info: Option<DbgInfoRecord>,
    /// Number of valid `KdDbgInf` lines observed.
    pub dbg_info_count: u32,
    /// Last valid `HwTout` record when present.
    pub hw_timeout: Option<HwTimeoutRecord>,
    /// Number of valid `HwTout` lines observed.
    pub hw_timeout_count: u32,
    /// Valid structured klog lines seen (including non-TDR tags).
    pub parsed_records: u32,
    /// Lines that looked like klog records but failed structural parse, or
    /// structural errors in recognized TDR tags.
    pub malformed_records: u32,
    /// Final line had no terminating newline and was ignored as partial.
    pub partial_tail: bool,
    /// Input length reached/exceeded the fixed 16 KiB ring capacity.
    pub input_at_ring_bound: bool,
}

impl KlogTdrObservations {
    /// True when missing records cannot be trusted as absence.
    pub const fn evidence_lossy(self) -> bool {
        self.input_at_ring_bound || self.partial_tail || self.malformed_records > 0
    }

    /// True when any valid TDR reset/restart record was observed.
    pub const fn has_tdr_record(self) -> bool {
        self.tdr_reset.is_some() || self.tdr_plan_reset.is_some() || self.tdr_plan_restart.is_some()
    }
}

fn ascii_hex_digit(byte: u8) -> Option<u64> {
    match byte {
        b'0'..=b'9' => Some(u64::from(byte - b'0')),
        b'a'..=b'f' => Some(u64::from(byte - b'a') + 10),
        b'A'..=b'F' => Some(u64::from(byte - b'A') + 10),
        _ => None,
    }
}

fn parse_hex_u64(token: &[u8]) -> Option<u64> {
    let digits = token
        .strip_prefix(b"0x")
        .or_else(|| token.strip_prefix(b"0X"))?;
    if digits.is_empty() || digits.len() > 16 {
        return None;
    }
    let mut value = 0u64;
    for digit in digits {
        value = value
            .checked_mul(16)?
            .checked_add(ascii_hex_digit(*digit)?)?;
    }
    Some(value)
}

fn parse_field(token: Option<&[u8]>, prefix: &[u8]) -> Option<u64> {
    let value = token?.strip_prefix(prefix)?;
    parse_hex_u64(value)
}

fn parse_four_fields(rest: &[u8]) -> Option<[u64; 4]> {
    let mut tokens = rest
        .split(|byte| byte.is_ascii_whitespace())
        .filter(|token| !token.is_empty());
    let a = parse_field(tokens.next(), b"a=")?;
    let b = parse_field(tokens.next(), b"b=")?;
    let c = parse_field(tokens.next(), b"c=")?;
    let d = parse_field(tokens.next(), b"d=")?;
    if tokens.next().is_some() {
        return None;
    }
    Some([a, b, c, d])
}

fn valid_tag(tag: &[u8]) -> bool {
    if tag.is_empty() || tag.len() > MAX_KLOG_TAG_BYTES {
        return false;
    }
    let Some((first, rest)) = tag.split_first() else {
        return false;
    };
    if !first.is_ascii_alphabetic() {
        return false;
    }
    rest.iter()
        .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
}

fn all_printable_ascii(rest: &[u8]) -> bool {
    rest.iter()
        .all(|byte| *byte == b'\t' || (0x20..=0x7e).contains(byte))
}

fn saturating_inc(value: &mut u32) {
    *value = value.saturating_add(1);
}

fn observe_line(line: &[u8], obs: &mut KlogTdrObservations) {
    if line.is_empty() {
        return;
    }
    let split_at = line.iter().position(|byte| *byte == b' ' || *byte == b'\t');
    let Some(index) = split_at else {
        saturating_inc(&mut obs.malformed_records);
        return;
    };
    let Some(tag) = line.get(..index) else {
        saturating_inc(&mut obs.malformed_records);
        return;
    };
    if !valid_tag(tag) {
        saturating_inc(&mut obs.malformed_records);
        return;
    }
    let Some(mut rest) = line.get(index..) else {
        saturating_inc(&mut obs.malformed_records);
        return;
    };
    while let Some((first, tail)) = rest.split_first() {
        if *first == b' ' || *first == b'\t' {
            rest = tail;
        } else {
            break;
        }
    }
    match tag {
        b"TdrRst" => match parse_four_fields(rest) {
            Some([a, b, c, d]) => {
                saturating_inc(&mut obs.parsed_records);
                saturating_inc(&mut obs.tdr_reset_count);
                obs.tdr_reset = Some(TdrResetRecord {
                    collect_reason: a,
                    flip_retired: b,
                    reset_seq: c,
                    watchdog_count_before: d,
                });
            }
            None => saturating_inc(&mut obs.malformed_records),
        },
        b"TdrPlan" => match parse_four_fields(rest) {
            Some([a, b, c, d]) if c == 0 || c == 1 => {
                let record = TdrPlanRecord {
                    to_state: a,
                    plan_len: b,
                    is_restart: c,
                    restart_code: d,
                };
                saturating_inc(&mut obs.parsed_records);
                saturating_inc(&mut obs.tdr_plan_count);
                if c == 0 {
                    obs.tdr_plan_reset = Some(record);
                } else {
                    obs.tdr_plan_restart = Some(record);
                }
            }
            _ => saturating_inc(&mut obs.malformed_records),
        },
        b"KdDbgInf" => match parse_four_fields(rest) {
            Some([a, b, c, d]) => {
                saturating_inc(&mut obs.parsed_records);
                saturating_inc(&mut obs.dbg_info_count);
                obs.dbg_info = Some(DbgInfoRecord {
                    reason: a,
                    buffer_size: b,
                    written: c,
                    call_no: d,
                });
            }
            None => saturating_inc(&mut obs.malformed_records),
        },
        b"HwTout" => match parse_four_fields(rest) {
            Some([a, b, c, d]) => {
                saturating_inc(&mut obs.parsed_records);
                saturating_inc(&mut obs.hw_timeout_count);
                obs.hw_timeout = Some(HwTimeoutRecord {
                    gp_get: a,
                    gp_put_rd: b,
                    pb_get: c,
                    node: d,
                });
            }
            None => saturating_inc(&mut obs.malformed_records),
        },
        _ => {
            if all_printable_ascii(rest) {
                saturating_inc(&mut obs.parsed_records);
            } else {
                saturating_inc(&mut obs.malformed_records);
            }
        }
    }
}

/// Parse bounded klog text bytes into last-observed TDR records plus
/// structural health. Allocation-free and panic-free on arbitrary bytes.
/// Only newline-terminated lines are trusted; a final unterminated segment
/// is marked `partial_tail` and ignored (it may be a cut mid-record).
pub fn decode_klog_observations(bytes: &[u8]) -> KlogTdrObservations {
    let mut obs = KlogTdrObservations {
        input_at_ring_bound: bytes.len() >= KLOG_RING_BYTES,
        ..KlogTdrObservations::default()
    };
    let mut start = 0usize;
    for (index, byte) in bytes.iter().enumerate() {
        if *byte != b'\n' {
            continue;
        }
        let Some(mut line) = bytes.get(start..index) else {
            saturating_inc(&mut obs.malformed_records);
            start = index.saturating_add(1);
            continue;
        };
        if let Some(stripped) = line.strip_suffix(b"\r") {
            line = stripped;
        }
        observe_line(line, &mut obs);
        start = index.saturating_add(1);
    }
    if start < bytes.len() {
        obs.partial_tail = true;
    }
    obs
}
