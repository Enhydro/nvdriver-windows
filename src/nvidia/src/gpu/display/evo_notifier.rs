#![forbid(unsafe_code)]

//! Four-dword NvDisplay completion records read from caller-owned snapshots.
//!
//! clc67d.h:34–54 and clca7d.h:34–54 define the layout. The Window headers
//! define notifier programming methods (clc67e.h:117–125, clca7e.h:119–122,851–861).
//! NVKMS selects the same four-word format in nvkms-evo3.c:3766–3792 and
//! wires that flip path into both HALs (nvkms-evo3.c:8028, nvkms-evo4.c:3008).

// source: clc67d.h:35–36,49–54; clca7d.h:35–36,49–54
pub const NOTIFIER_DWORDS: usize = 16 / core::mem::size_of::<u32>();
const NOTIFIER_BYTES: u64 = 16; // clc67d.h:35
const STATUS_WORD: usize = 0;
const TIMESTAMP_LOW_WORD: usize = 2;
const TIMESTAMP_HIGH_WORD: usize = 3;

// source: clc67d.h:37–48; clca7d.h:37–48
const PRESENT_COUNT_MASK: u32 = 0xff;
const FIELD_BIT: u32 = 1 << 8;
const IMMEDIATE_FLIP_BIT: u32 = 1 << 9;
const STATUS_SHIFT: u32 = 30;
const STATUS_NOT_BEGUN: u32 = 0;
const STATUS_BEGUN: u32 = 1;
const STATUS_FINISHED: u32 = 2;

// source: nvkms-sync.c:29–38,49–67,82–89
const TIMESTAMP_LOW_INVALID: u32 = 1;
const TIMESTAMP_HIGH_INVALID: u32 = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifierClass {
    C67dCore,
    C67eWindow,
    Ca7dCore,
    Ca7eWindow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifierError {
    BufferTooShort,
    InvalidStatus,
}

/// Location programmed by SET_CONTEXT_DMA_NOTIFIER and SET_NOTIFIER_CONTROL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotifierSlot {
    pub dma: super::evo_channel_model::NotifierCtxDma,
    /// Displacement from the bound DMA object's base in 16-byte records.
    pub record_index: u8,
}

impl NotifierSlot {
    /// Resolve a record address inside an allocated notifier context's
    /// inclusive DMA range, such as the allocation model's NotifierCtxDma.
    pub fn from_dma_range(
        dma: super::evo_channel_model::NotifierCtxDma,
        address: u64,
    ) -> Option<Self> {
        let offset = address.checked_sub(dma.start)?;
        let end = address.checked_add(NOTIFIER_BYTES - 1)?;
        if dma.handle == 0
            || !address.is_multiple_of(NOTIFIER_BYTES)
            || !offset.is_multiple_of(NOTIFIER_BYTES)
            || end > dma.limit
        {
            return None;
        }
        let record_index = u8::try_from(offset / NOTIFIER_BYTES).ok()?;
        Some(Self { dma, record_index })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifierStatus {
    NotBegun,
    Begun,
    Finished,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotifierState {
    pub status: NotifierStatus,
    /// Header's present counter, not a WDDM PresentId.
    pub present_count: u8,
    pub field: bool,
    pub immediate_flip: bool,
    /// Raw device timestamp when both dwords pass NVKMS's snapshot checks.
    pub timestamp: Option<u64>,
}

/// Decodes the first four dwords, which share an identical layout across the
/// supported classes. The caller must synchronize DMA reads and supply a
/// coherent snapshot. GET reaching PUT cannot substitute for FINISHED.
pub fn decode_notifier(
    _class: NotifierClass,
    words: &[u32],
) -> Result<NotifierState, NotifierError> {
    let slot = words
        .first_chunk::<NOTIFIER_DWORDS>()
        .ok_or(NotifierError::BufferTooShort)?;
    let header = slot[STATUS_WORD];
    let status = match header >> STATUS_SHIFT {
        STATUS_NOT_BEGUN => NotifierStatus::NotBegun,
        STATUS_BEGUN => NotifierStatus::Begun,
        STATUS_FINISHED => NotifierStatus::Finished,
        _ => return Err(NotifierError::InvalidStatus),
    };
    let low = slot[TIMESTAMP_LOW_WORD];
    let high = slot[TIMESTAMP_HIGH_WORD];
    let timestamp = (status != NotifierStatus::NotBegun
        && low != TIMESTAMP_LOW_INVALID
        && high != TIMESTAMP_HIGH_INVALID)
        .then_some((u64::from(high) << u32::BITS) | u64::from(low));
    Ok(NotifierState {
        status,
        present_count: (header & PRESENT_COUNT_MASK) as u8,
        field: header & FIELD_BIT != 0,
        immediate_flip: header & IMMEDIATE_FLIP_BIT != 0,
        timestamp,
    })
}

/// Resets the first slot to NOT_BEGUN, with NVKMS's invalid timestamp
/// markers. Leaves the reserved second dword and subsequent slots intact.
/// Only arm a slot whose previous device write is complete or quiesced.
pub fn arm_notifier(words: &mut [u32]) -> Result<(), NotifierError> {
    let slot = words
        .first_chunk_mut::<NOTIFIER_DWORDS>()
        .ok_or(NotifierError::BufferTooShort)?;
    slot[STATUS_WORD] = STATUS_NOT_BEGUN << STATUS_SHIFT;
    slot[TIMESTAMP_LOW_WORD] = TIMESTAMP_LOW_INVALID;
    slot[TIMESTAMP_HIGH_WORD] = TIMESTAMP_HIGH_INVALID;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finished_record_matches_core_header_and_window_format() {
        // Status 2 in 31:30, field 1 in bit 8, immediate flip in bit 9.
        let words = [0x8000_035a, 0xfeed_beef, 0x89ab_cdef, 0x0123_4567];
        for class in [
            NotifierClass::C67dCore,
            NotifierClass::C67eWindow,
            NotifierClass::Ca7dCore,
            NotifierClass::Ca7eWindow,
        ] {
            assert_eq!(
                decode_notifier(class, &words),
                Ok(NotifierState {
                    status: NotifierStatus::Finished,
                    present_count: 0x5a,
                    field: true,
                    immediate_flip: true,
                    timestamp: Some(0x0123_4567_89ab_cdef),
                })
            );
        }
    }

    #[test]
    fn begun_status_can_precede_timestamp_writes() {
        let begun = 0x4000_0001;
        for (low, high, timestamp) in [
            (1, 0, None),
            (1, 2, None),
            (9, 0, None),
            (9, 2, Some(0x0000_0002_0000_0009)),
        ] {
            let state = decode_notifier(NotifierClass::C67eWindow, &[begun, 0, low, high]).unwrap();
            assert_eq!(state.status, NotifierStatus::Begun);
            assert_eq!(state.timestamp, timestamp);
        }
    }

    #[test]
    fn arm_resets_status_and_timestamp_without_touching_other_words() {
        let mut words = [0x8000_035a, 0xfeed_beef, 9, 2, 0x8000_0000];
        arm_notifier(&mut words).unwrap();
        assert_eq!(words, [0, 0xfeed_beef, 1, 0, 0x8000_0000]);
        let state = decode_notifier(NotifierClass::Ca7eWindow, &words).unwrap();
        assert_eq!(state.status, NotifierStatus::NotBegun);
        assert_eq!(state.timestamp, None);
    }

    #[test]
    fn rejects_short_slots_and_reserved_status_encoding() {
        let mut words = [0xdead_beef; 3];
        assert_eq!(arm_notifier(&mut words), Err(NotifierError::BufferTooShort));
        assert_eq!(words, [0xdead_beef; 3]);
        assert_eq!(
            decode_notifier(NotifierClass::C67dCore, &words),
            Err(NotifierError::BufferTooShort)
        );
        assert_eq!(
            decode_notifier(NotifierClass::Ca7dCore, &[0xc000_0000, 0, 0, 0]),
            Err(NotifierError::InvalidStatus)
        );
    }
}
