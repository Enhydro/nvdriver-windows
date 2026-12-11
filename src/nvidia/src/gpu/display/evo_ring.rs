#![forbid(unsafe_code)]

//! Software bookkeeping for a single EVO DMA channel.

use core::mem::size_of;

// source: nvkms-types.h:78–79, nvkms-rm.c:3039–3042
pub const DEFAULT_RING_BYTES: u32 = 4096;
const TAIL_PAD_BYTES: u32 = 48;
// source: nvkms-dma.c:32,138–142
const CHASE_PAD_DWORDS: u32 = 5;
// source: nvkms-dma.c:106–110,120–125; clc67d.h:59–62,68; clca7d.h:59–62,68
const JUMP_TO_START: u32 = 0x2000_0000;
const DWORD_BYTES: u32 = size_of::<u32>() as u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RingError {
    InvalidSize,
    InvalidGet,
    EmptyRequest,
    RequestTooLarge,
    Full,
    StaleReservation,
    SequenceExhausted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RingWrite {
    Packet { byte_offset: u32, dwords: u32 },
    Jump { byte_offset: u32, word: u32 },
}

#[derive(Debug, PartialEq, Eq)]
pub struct Reservation {
    write: RingWrite,
    ring_limit: u32,
    sequence: u64,
    new_put: u32,
}

impl Reservation {
    pub fn write(&self) -> RingWrite {
        self.write
    }
}

/// Tracks byte offsets from an initially reset channel.
///
/// Keep one owner per channel and serialize writing each reservation and publishing it.
/// Only submit a reservation to its originating ring. The caller owns the DMA buffer,
/// GET reads, write ordering, PUT writes, and bounded retry policy.
#[derive(Debug)]
pub struct PushRing {
    limit: u32,
    put: u32,
    get: u32,
    jump_at: Option<u32>,
    sequence: u64,
}

impl Default for PushRing {
    fn default() -> Self {
        Self::with_limit(DEFAULT_RING_BYTES - TAIL_PAD_BYTES)
    }
}

impl PushRing {
    /// Creates a software ring using NVKMS's 12-dword tail padding.
    ///
    /// Other sizes are useful for modeling. Hardware support for sizes other
    /// than NVKMS's 4 KiB allocation is UNVERIFIED.
    pub fn new(size_bytes: u32) -> Result<Self, RingError> {
        if !size_bytes.is_multiple_of(DWORD_BYTES) || size_bytes <= TAIL_PAD_BYTES + DWORD_BYTES {
            return Err(RingError::InvalidSize);
        }
        Ok(Self::with_limit(size_bytes - TAIL_PAD_BYTES))
    }

    const fn with_limit(limit: u32) -> Self {
        Self {
            limit,
            put: 0,
            get: 0,
            jump_at: None,
            sequence: 0,
        }
    }

    pub fn put_byte_offset(&self) -> u32 {
        self.put
    }

    pub fn get_byte_offset(&self) -> u32 {
        self.get
    }

    pub fn is_idle(&self) -> bool {
        self.get == self.put
    }

    /// Reserves one complete packet, or the jump that must precede it.
    ///
    /// For `Jump`, write the single jump word, publish PUT zero, then retry
    /// the same request. A jump consumes the tail; it does not reserve the head.
    /// For `Full`, sample GET again before retrying.
    pub fn reserve(&self, dwords: u32) -> Result<Reservation, RingError> {
        if dwords == 0 {
            return Err(RingError::EmptyRequest);
        }
        if dwords >= self.limit / DWORD_BYTES {
            return Err(RingError::RequestTooLarge);
        }

        // source: nvkms-dma.c:103–145. Recompute from current offsets instead of
        // caching spare method words as nvkms-dma.h:178–187 does.
        let (write, new_put) = if self.put < self.get {
            let distance = (self.get - self.put) / DWORD_BYTES;
            if distance <= CHASE_PAD_DWORDS || dwords >= distance - 1 {
                return Err(RingError::Full);
            }
            (self.packet_at_put(dwords), self.put + dwords * DWORD_BYTES)
        } else if dwords < (self.limit - self.put) / DWORD_BYTES {
            (self.packet_at_put(dwords), self.put + dwords * DWORD_BYTES)
        } else if self.get != 0 {
            (
                RingWrite::Jump {
                    byte_offset: self.put,
                    word: JUMP_TO_START,
                },
                0,
            )
        } else {
            return Err(RingError::Full);
        };
        Ok(Reservation {
            write,
            ring_limit: self.limit,
            sequence: self.sequence,
            new_put,
        })
    }

    fn packet_at_put(&self, dwords: u32) -> RingWrite {
        RingWrite::Packet {
            byte_offset: self.put,
            dwords,
        }
    }

    /// Commits the bookkeeping after the caller has written the reserved words.
    /// The caller must order those writes before sending the returned PUT to MMIO.
    pub fn publish(&mut self, reservation: Reservation) -> Result<u32, RingError> {
        if reservation.sequence != self.sequence || reservation.ring_limit != self.limit {
            return Err(RingError::StaleReservation);
        }
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or(RingError::SequenceExhausted)?;
        if matches!(reservation.write, RingWrite::Jump { .. }) {
            self.jump_at = Some(self.put);
        }
        self.put = reservation.new_put;
        Ok(self.put)
    }

    /// Ingests a new GET sample from the published command stream.
    ///
    /// Forward progress through a published jump may skip directly to a valid
    /// offset on the head. GET values outside the submitted spans are rejected.
    /// Hardware reporting outside these spans is UNVERIFIED.
    pub fn observe_get(&mut self, get: u32) -> Result<(), RingError> {
        if !get.is_multiple_of(DWORD_BYTES) {
            return Err(RingError::InvalidGet);
        }

        if let Some(jump_at) = self.jump_at {
            if get <= self.put {
                self.jump_at = None;
            } else if !(self.get..=jump_at).contains(&get) {
                return Err(RingError::InvalidGet);
            }
        } else if !(self.get..=self.put).contains(&get) {
            return Err(RingError::InvalidGet);
        }
        self.get = get;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(ring: &mut PushRing, dwords: u32, byte_offset: u32, put: u32) {
        let reservation = ring.reserve(dwords).unwrap();
        assert_eq!(
            reservation.write(),
            RingWrite::Packet {
                byte_offset,
                dwords
            }
        );
        assert_eq!(ring.publish(reservation), Ok(put));
    }

    #[test]
    fn publishes_byte_offsets_and_observes_idle() {
        let mut ring = PushRing::default();
        assert!(ring.is_idle());
        packet(&mut ring, 2, 0, 8);
        packet(&mut ring, 3, 8, 20);
        assert_eq!(ring.put_byte_offset(), 20);
        assert_eq!(ring.observe_get(8), Ok(()));
        assert_eq!(ring.get_byte_offset(), 8);
        assert!(!ring.is_idle());
        assert_eq!(ring.observe_get(7), Err(RingError::InvalidGet));
        assert_eq!(ring.observe_get(4), Err(RingError::InvalidGet));
        assert_eq!(ring.observe_get(24), Err(RingError::InvalidGet));
        assert_eq!(ring.observe_get(20), Ok(()));
        assert!(ring.is_idle());
    }

    #[test]
    fn exact_tail_fill_waits_for_get_then_requires_jump() {
        let mut ring = PushRing::default();
        // The packet stops one dword before the 4048-byte offset limit.
        packet(&mut ring, 1011, 0, 4044);
        assert_eq!(ring.reserve(1), Err(RingError::Full));
        ring.observe_get(4).unwrap();
        let wrap = ring.reserve(1).unwrap();
        assert_eq!(
            wrap.write(),
            RingWrite::Jump {
                byte_offset: 4044,
                word: 0x2000_0000
            }
        );
        assert_eq!(ring.publish(wrap), Ok(0));
        assert_eq!(ring.reserve(1), Err(RingError::Full));
        assert!(!ring.is_idle());
        ring.observe_get(0).unwrap();
        assert!(ring.is_idle());
        packet(&mut ring, 1, 0, 4);
    }

    #[test]
    fn get_chasing_keeps_the_strict_gap_and_accepts_jump_progress() {
        let mut ring = PushRing::new(128).unwrap();
        packet(&mut ring, 16, 0, 64);
        ring.observe_get(20).unwrap();
        let wrap = ring.reserve(4).unwrap();
        assert_eq!(
            wrap.write(),
            RingWrite::Jump {
                byte_offset: 64,
                word: 0x2000_0000
            }
        );
        assert_eq!(ring.publish(wrap), Ok(0));
        assert_eq!(ring.reserve(1), Err(RingError::Full)); // Five-dword chase pad.
        ring.observe_get(24).unwrap();
        assert_eq!(ring.reserve(5), Err(RingError::Full)); // Strict free-count comparison.
        packet(&mut ring, 4, 0, 16);
        assert_eq!(ring.reserve(1), Err(RingError::Full));
        assert_eq!(ring.observe_get(68), Err(RingError::InvalidGet));
        ring.observe_get(64).unwrap();
        ring.observe_get(12).unwrap(); // GET can skip the zero immediately after the jump.
        assert!(!ring.is_idle());
        ring.observe_get(16).unwrap();
        assert!(ring.is_idle());
    }

    #[test]
    fn rejects_bad_sizes_and_requests_without_changing_state() {
        for bytes in [0, 52, 55, u32::MAX] {
            assert!(matches!(PushRing::new(bytes), Err(RingError::InvalidSize)));
        }
        let ring = PushRing::default();
        assert_eq!(ring.reserve(0), Err(RingError::EmptyRequest));
        assert_eq!(ring.reserve(1012), Err(RingError::RequestTooLarge));
        assert_eq!(ring.reserve(u32::MAX), Err(RingError::RequestTooLarge));
        assert!(ring.is_idle());
    }

    #[test]
    fn publishing_invalidates_other_reservations_for_the_same_put() {
        let mut ring = PushRing::default();
        let stale = ring.reserve(3).unwrap();
        packet(&mut ring, 2, 0, 8);
        assert_eq!(ring.publish(stale), Err(RingError::StaleReservation));
        assert_eq!(ring.put_byte_offset(), 8);
    }
}
