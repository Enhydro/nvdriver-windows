//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` write-ahead journal
//! ring for gate-5 attempts: fixed 64-entry ring, exact 16-byte entry
//! layout, encoder, and validating decoder.
//!
//! The KMD owns the live ring in nonpaged adapter context and appends
//! one `Intent` entry BEFORE each gate-5 forward/undo step and its
//! outcome after. Because the intent lands first, a hang inside a
//! step leaves exactly one unclosed intent — [`JournalDecode`]
//! (offline, via `vm_evidence`) names that step from a dumped ring
//! alone. Worst case per attempt is 61 entries (14 forward pairs,
//! 16 undo pairs, 1 seal), inside the 64-entry cap.
//!
//! Evidence: `[A]` static format definition; host tests `[V]`.

/// Binary journal capacity (entries).
pub const JOURNAL_CAP: usize = 64;
/// Bytes per encoded journal entry (exact layout in [`encode_entry`]).
pub const JOURNAL_ENTRY_BYTES: usize = 16;
/// Binary journal size: 64 x 16 B = 1024 B.
pub const JOURNAL_BYTES: usize = JOURNAL_CAP * JOURNAL_ENTRY_BYTES;
/// Offset of `seq` (u32 LE) within an entry.
pub const OFF_SEQ: usize = 0;
/// Offset of `step_id` (u16 LE) within an entry.
pub const OFF_STEP_ID: usize = 4;
/// Offset of `status` (u8 code) within an entry.
pub const OFF_STATUS: usize = 6;
/// Offset of the reserved byte (must be 0) within an entry.
pub const OFF_RESERVED: usize = 7;
/// Offset of `elapsed_ms` (u32 LE) within an entry.
pub const OFF_ELAPSED_MS: usize = 8;
/// Offset of `detail` (u32 LE) within an entry.
pub const OFF_DETAIL: usize = 12;

/// Step-id space v2: forward indices 0..=13 (`ForwardStep::index`
/// in `gate5_rollback_model`, RM-only order) and undo ids 16..=31
/// (`UndoStep::id`). V1 dumps (forward 0..=12, undo 16..=30) decode
/// structurally but forward-step meanings differ; dumps are
/// per-attempt ephemeral evidence, so no cross-version compat is
/// promised beyond the stable 16-byte entry layout/status codes.
pub const fn step_id_valid(step_id: u16) -> bool {
    step_id <= 13 || (step_id >= 16 && step_id <= 31)
}

/// Journal entry status. `Intent` is write-ahead: recorded BEFORE
/// the step runs, so a hang leaves an intent with no outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JournalStatus {
    Intent,
    Ok,
    Failed,
    SkippedBudget,
    SkippedDependency,
    Held,
    SealedClean,
    SealedLeaked,
    SealedHeld,
}

impl JournalStatus {
    pub const fn code(self) -> u32 {
        match self {
            Self::Intent => 0,
            Self::Ok => 1,
            Self::Failed => 2,
            Self::SkippedBudget => 3,
            Self::SkippedDependency => 4,
            Self::Held => 5,
            Self::SealedClean => 6,
            Self::SealedLeaked => 7,
            Self::SealedHeld => 8,
        }
    }

    pub const fn from_code(code: u32) -> Option<Self> {
        match code {
            0 => Some(Self::Intent),
            1 => Some(Self::Ok),
            2 => Some(Self::Failed),
            3 => Some(Self::SkippedBudget),
            4 => Some(Self::SkippedDependency),
            5 => Some(Self::Held),
            6 => Some(Self::SealedClean),
            7 => Some(Self::SealedLeaked),
            8 => Some(Self::SealedHeld),
            _ => None,
        }
    }

    pub const fn is_sealed(self) -> bool {
        matches!(
            self,
            Self::SealedClean | Self::SealedLeaked | Self::SealedHeld
        )
    }
}

/// One binary journal entry (16 B encoded, see [`encode_entry`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JournalEntry {
    pub seq: u32,
    pub step_id: u16,
    pub status: JournalStatus,
    pub elapsed_ms: u32,
    pub detail: u32,
}

impl JournalEntry {
    pub const fn new(
        seq: u32,
        step_id: u16,
        status: JournalStatus,
        elapsed_ms: u32,
        detail: u32,
    ) -> Self {
        Self {
            seq,
            step_id,
            status,
            elapsed_ms,
            detail,
        }
    }
}

/// Fixed write-ahead ring. The KMD appends intents/outcomes as the
/// gate-5 sequence runs; this type is the offline twin of that ring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gate5Journal {
    entries: [JournalEntry; JOURNAL_CAP],
    head: usize,
    total: u32,
    sealed: Option<JournalStatus>,
}

/// Compatibility alias: the ring originally lived in
/// `gate5_rollback_model`; new code uses [`Gate5Journal`].
pub type RollbackJournal = Gate5Journal;

impl Gate5Journal {
    pub const fn new() -> Self {
        Self {
            entries: [JournalEntry::new(0, 0, JournalStatus::Intent, 0, 0); JOURNAL_CAP],
            head: 0,
            total: 0,
            sealed: None,
        }
    }

    /// Append one entry; returns its sequence number. After sealing,
    /// further records are refused (returns `None`): a sealed
    /// attempt is immutable evidence.
    pub fn record(
        &mut self,
        step_id: u16,
        status: JournalStatus,
        elapsed_ms: u32,
        detail: u32,
    ) -> Option<u32> {
        if self.sealed.is_some() {
            return None;
        }
        let seq = self.total;
        let entry = JournalEntry::new(seq, step_id, status, elapsed_ms, detail);
        let slot = self.entries.get_mut(self.head)?;
        *slot = entry;
        self.head = (self.head + 1) % JOURNAL_CAP;
        self.total = self.total.saturating_add(1);
        if status.is_sealed() {
            self.sealed = Some(status);
        }
        Some(seq)
    }

    pub fn sealed(&self) -> Option<JournalStatus> {
        self.sealed
    }

    pub const fn is_empty(&self) -> bool {
        self.total == 0
    }

    /// Entries currently retained (<= cap; older ones overwritten).
    pub const fn len(&self) -> usize {
        if self.total < JOURNAL_CAP as u32 {
            self.total as usize
        } else {
            JOURNAL_CAP
        }
    }

    /// Total entries ever written (ring wrap counter).
    pub const fn total_written(&self) -> u32 {
        self.total
    }

    /// Chronological entry `idx` (0 = oldest retained).
    pub fn get(&self, idx: usize) -> Option<JournalEntry> {
        if idx >= self.len() {
            return None;
        }
        let start = if self.total < JOURNAL_CAP as u32 {
            0
        } else {
            self.head
        };
        self.entries.get((start + idx) % JOURNAL_CAP).copied()
    }

    /// Newest Intent with no later outcome for the same step: the
    /// step the attempt hung or died in.
    pub fn last_unclosed(&self) -> Option<JournalEntry> {
        let mut i = self.len();
        while i > 0 {
            i -= 1;
            let e = self.get(i)?;
            if e.status == JournalStatus::Intent && !self.closed_after(i, e.step_id) {
                return Some(e);
            }
        }
        None
    }

    fn closed_after(&self, idx: usize, step_id: u16) -> bool {
        let mut j = idx + 1;
        while j < self.len() {
            match self.get(j) {
                Some(later)
                    if later.step_id == step_id && later.status != JournalStatus::Intent =>
                {
                    return true;
                }
                _ => {}
            }
            j += 1;
        }
        false
    }
}

impl Default for Gate5Journal {
    fn default() -> Self {
        Self::new()
    }
}

/// Exact 16-byte entry layout (little-endian):
/// `[0..4] seq u32` `[4..6] step_id u16` `[6] status u8`
/// `[7] reserved u8 = 0` `[8..12] elapsed_ms u32` `[12..16] detail u32`.
/// Writes nothing and returns 0 when `out` holds fewer than 16 bytes.
pub fn encode_entry(entry: &JournalEntry, out: &mut [u8]) -> usize {
    if out.len() < JOURNAL_ENTRY_BYTES {
        return 0;
    }
    let mut pos = 0usize;
    pos = put_u32(out, pos, entry.seq);
    pos = put_u16(out, pos, entry.step_id);
    pos = put_u8(out, pos, entry.status.code() as u8);
    pos = put_u8(out, pos, 0);
    pos = put_u32(out, pos, entry.elapsed_ms);
    pos = put_u32(out, pos, entry.detail);
    pos
}

/// Decode one 16-byte entry. Returns `None` (malformed) when the
/// reserved byte is nonzero, the status code is unknown, or the
/// step id is outside the forward/undo id space.
pub fn decode_entry(chunk: &[u8]) -> Option<JournalEntry> {
    if chunk.len() < JOURNAL_ENTRY_BYTES {
        return None;
    }
    if *chunk.get(OFF_RESERVED)? != 0 {
        return None;
    }
    let status = JournalStatus::from_code(u32::from(*chunk.get(OFF_STATUS)?))?;
    let step_id = get_u16(chunk, OFF_STEP_ID)?;
    if !step_id_valid(step_id) {
        return None;
    }
    Some(JournalEntry::new(
        get_u32(chunk, OFF_SEQ)?,
        step_id,
        status,
        get_u32(chunk, OFF_ELAPSED_MS)?,
        get_u32(chunk, OFF_DETAIL)?,
    ))
}

/// Encode retained entries chronologically (oldest first). This is
/// the dump format [`decode_journal`] consumes; it truncates cleanly
/// at 16-byte entry granularity.
pub fn encode_journal(journal: &Gate5Journal, out: &mut [u8]) -> usize {
    let mut pos = 0usize;
    let mut i = 0;
    while i < journal.len() {
        match journal.get(i) {
            Some(e) => match out.get_mut(pos..) {
                Some(rest) => {
                    let n = encode_entry(&e, rest);
                    if n == 0 {
                        break;
                    }
                    pos += n;
                }
                None => break,
            },
            None => break,
        }
        i += 1;
    }
    pos
}

/// Result of decoding an encoded journal dump. Valid entries are
/// retained in order (at most [`JOURNAL_CAP`] kept; later valid
/// entries beyond the cap still count in `valid_entries`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JournalDecode {
    pub entries: [Option<JournalEntry>; JOURNAL_CAP],
    pub entries_len: usize,
    pub valid_entries: u32,
    pub malformed_entries: u32,
    pub truncated_bytes: u32,
    pub seq_gaps: u32,
    pub sealed: Option<JournalStatus>,
}

impl JournalDecode {
    pub const EMPTY: Self = Self {
        entries: [None; JOURNAL_CAP],
        entries_len: 0,
        valid_entries: 0,
        malformed_entries: 0,
        truncated_bytes: 0,
        seq_gaps: 0,
        sealed: None,
    };

    /// Newest intent with no later outcome: the hung step, if any.
    pub fn last_unclosed(&self) -> Option<JournalEntry> {
        let mut i = self.entries_len;
        while i > 0 {
            i -= 1;
            let e = self.entries.get(i).copied().flatten()?;
            if e.status == JournalStatus::Intent && !self.closed_after(i, e.step_id) {
                return Some(e);
            }
        }
        None
    }

    fn closed_after(&self, idx: usize, step_id: u16) -> bool {
        let mut j = idx + 1;
        while j < self.entries_len {
            match self.entries.get(j).copied().flatten() {
                Some(later)
                    if later.step_id == step_id && later.status != JournalStatus::Intent =>
                {
                    return true;
                }
                _ => {}
            }
            j += 1;
        }
        false
    }

    pub fn hung_step_id(&self) -> Option<u16> {
        self.last_unclosed().map(|e| e.step_id)
    }

    pub fn last_entry(&self) -> Option<JournalEntry> {
        if self.entries_len == 0 {
            return None;
        }
        self.entries.get(self.entries_len - 1).copied().flatten()
    }
}

/// Decode an encoded journal dump (chronological, 16-byte entries).
/// Malformed entries (bad reserved/status/step) and entries after a
/// seal count as `malformed_entries` and are otherwise ignored;
/// a trailing partial entry counts once in `truncated_bytes`.
/// Sequence numbers of valid entries must ascend by 1 (wrapping);
/// discontinuities count in `seq_gaps` but do not drop entries —
/// a torn dump still bisects by intent/outcome pairing.
pub fn decode_journal(bytes: &[u8]) -> JournalDecode {
    let mut out = JournalDecode::EMPTY;
    out.truncated_bytes = (bytes.len() % JOURNAL_ENTRY_BYTES) as u32;
    let mut prev_seq: Option<u32> = None;
    let mut pos = 0usize;
    while pos + JOURNAL_ENTRY_BYTES <= bytes.len() {
        let chunk = match bytes.get(pos..pos + JOURNAL_ENTRY_BYTES) {
            Some(c) => c,
            None => break,
        };
        pos += JOURNAL_ENTRY_BYTES;
        let entry = match decode_entry(chunk) {
            Some(e) => e,
            None => {
                out.malformed_entries = out.malformed_entries.saturating_add(1);
                continue;
            }
        };
        if out.sealed.is_some() {
            out.malformed_entries = out.malformed_entries.saturating_add(1);
            continue;
        }
        if let Some(prev) = prev_seq {
            if entry.seq != prev.wrapping_add(1) {
                out.seq_gaps = out.seq_gaps.saturating_add(1);
            }
        }
        prev_seq = Some(entry.seq);
        out.valid_entries = out.valid_entries.saturating_add(1);
        if entry.status.is_sealed() {
            out.sealed = Some(entry.status);
        }
        if out.entries_len < JOURNAL_CAP {
            if let Some(slot) = out.entries.get_mut(out.entries_len) {
                *slot = Some(entry);
                out.entries_len += 1;
            }
        }
    }
    out
}

fn get_u16(chunk: &[u8], off: usize) -> Option<u16> {
    let lo = u16::from(*chunk.get(off)?);
    let hi = u16::from(*chunk.get(off + 1)?);
    Some(lo | (hi << 8))
}

fn get_u32(chunk: &[u8], off: usize) -> Option<u32> {
    let mut v: u32 = 0;
    let mut i = 0;
    while i < 4 {
        let b = u32::from(*chunk.get(off + i)?);
        v |= b << (8 * i);
        i += 1;
    }
    Some(v)
}

fn put_u8(out: &mut [u8], pos: usize, v: u8) -> usize {
    if pos >= out.len() {
        return pos;
    }
    match out.get_mut(pos) {
        Some(slot) => {
            *slot = v;
            pos + 1
        }
        None => pos,
    }
}

fn put_u16(out: &mut [u8], pos: usize, v: u16) -> usize {
    if pos.saturating_add(2) > out.len() {
        return pos;
    }
    match out.get_mut(pos..pos + 2) {
        Some(slot) => {
            let b = v.to_le_bytes();
            let mut i = 0;
            while i < 2 {
                if let (Some(d), Some(s)) = (slot.get_mut(i), b.get(i)) {
                    *d = *s;
                }
                i += 1;
            }
            pos + 2
        }
        None => pos,
    }
}

fn put_u32(out: &mut [u8], pos: usize, v: u32) -> usize {
    if pos.saturating_add(4) > out.len() {
        return pos;
    }
    match out.get_mut(pos..pos + 4) {
        Some(slot) => {
            let b = v.to_le_bytes();
            let mut i = 0;
            while i < 4 {
                if let (Some(d), Some(s)) = (slot.get_mut(i), b.get(i)) {
                    *d = *s;
                }
                i += 1;
            }
            pos + 4
        }
        None => pos,
    }
}

#[cfg(test)]
#[path = "gate5_journal/tests.rs"]
mod tests;
