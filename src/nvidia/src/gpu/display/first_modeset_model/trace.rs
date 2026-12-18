use super::types::{Stage, StepTag, TraceAction, MAX_TRACE_STEPS};

/// One trace row: `detail` is the step payload (mask, rate code, method-word
/// digest, ...), `expected` is the readback the KMD must observe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TraceStep {
    pub stage: Stage,
    pub action: TraceAction,
    pub tag: StepTag,
    pub detail: u32,
    pub expected: u32,
}

/// Bounded ordered trace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trace {
    pub steps: [Option<TraceStep>; MAX_TRACE_STEPS],
    pub len: usize,
}

impl Trace {
    pub const fn empty() -> Self {
        Self {
            steps: [None; MAX_TRACE_STEPS],
            len: 0,
        }
    }

    pub fn push(&mut self, step: TraceStep) -> bool {
        if self.len >= MAX_TRACE_STEPS {
            return false;
        }
        match self.steps.get_mut(self.len) {
            Some(slot) => {
                *slot = Some(step);
                self.len += 1;
                true
            }
            None => false,
        }
    }

    pub fn get(&self, idx: usize) -> Option<TraceStep> {
        if idx >= MAX_TRACE_STEPS {
            return None;
        }
        match self.steps.get(idx) {
            Some(s) => *s,
            None => None,
        }
    }

    pub fn contains(&self, action: TraceAction) -> bool {
        let mut i = 0;
        // Clamp to storage capacity: slots past MAX_TRACE_STEPS read as
        // None in get(), so an over-large hand-built len must not spin.
        while i < self.len.min(MAX_TRACE_STEPS) {
            match self.get(i) {
                Some(s) if s.action == action => return true,
                _ => {}
            }
            i += 1;
        }
        false
    }

    pub fn count(&self, action: TraceAction) -> usize {
        let mut n = 0usize;
        let mut i = 0;
        while i < self.len.min(MAX_TRACE_STEPS) {
            match self.get(i) {
                Some(s) if s.action == action => n += 1,
                _ => {}
            }
            i += 1;
        }
        n
    }
}

/// Stable byte encoding of a trace (5 LE words per step) for digests and
/// byte-compare against guest klog captures.
pub fn encode_trace(trace: &Trace, out: &mut [u8]) -> usize {
    let mut pos = 0usize;
    let mut i = 0;
    while i < trace.len {
        match trace.get(i) {
            Some(s) => {
                pos = push_word(out, pos, s.stage.code());
                pos = push_word(out, pos, s.action.code());
                pos = push_word(out, pos, s.tag.code());
                pos = push_word(out, pos, s.detail);
                pos = push_word(out, pos, s.expected);
            }
            None => break,
        }
        i += 1;
    }
    pos
}

pub(super) fn push_word(out: &mut [u8], pos: usize, v: u32) -> usize {
    if pos.saturating_add(4) > out.len() {
        return pos;
    }
    match out.get_mut(pos..pos.saturating_add(4)) {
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

/// FNV-1a 64 over the encoded trace. Pure and allocation-free.
pub fn trace_digest(trace: &Trace) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut i = 0;
    // Clamp to storage capacity (see Trace::contains).
    while i < trace.len.min(MAX_TRACE_STEPS) {
        if let Some(s) = trace.get(i) {
            hash = fnv_word(hash, s.stage.code());
            hash = fnv_word(hash, s.action.code());
            hash = fnv_word(hash, s.tag.code());
            hash = fnv_word(hash, s.detail);
            hash = fnv_word(hash, s.expected);
        }
        i += 1;
    }
    hash
}

fn fnv_word(mut hash: u64, v: u32) -> u64 {
    let b = v.to_le_bytes();
    let mut i = 0;
    while i < 4 {
        if let Some(&byte) = b.get(i) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        i += 1;
    }
    hash
}
