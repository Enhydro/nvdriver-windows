//! Bounds-checked little-endian readers (`#![no_std]`, panic-free).
//!
//! Every reader returns `None` instead of panicking when `off` is past
//! the end of `buf`, or when `off + N` overflows `usize`. Decoders that
//! have already validated an exact payload length with
//! [`crate::check`] map `None` to the existing [`crate::WireError`].

use core::convert::TryInto;

/// Byte at `off`, or `None` when out of bounds.
pub fn u8_at(buf: &[u8], off: usize) -> Option<u8> {
    buf.get(off).copied()
}

/// Little-endian `u16` at `off`, or `None` when out of bounds.
pub fn u16_at(buf: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes_at(buf, off)?))
}

/// Little-endian `u32` at `off`, or `None` when out of bounds.
pub fn u32_at(buf: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes_at(buf, off)?))
}

/// Little-endian `u64` at `off`, or `None` when out of bounds.
pub fn u64_at(buf: &[u8], off: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes_at(buf, off)?))
}

/// Little-endian `i32` at `off`, or `None` when out of bounds.
pub fn i32_at(buf: &[u8], off: usize) -> Option<i32> {
    Some(i32::from_le_bytes(bytes_at(buf, off)?))
}

/// Copy `N` bytes starting at `off`, or `None` when out of bounds.
pub fn bytes_at<const N: usize>(buf: &[u8], off: usize) -> Option<[u8; N]> {
    let end = off.checked_add(N)?;
    buf.get(off..end)?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: [u8; 8] = [0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08];

    #[test]
    fn in_range_reads() {
        assert_eq!(u8_at(&SAMPLE, 0), Some(0x01));
        assert_eq!(u8_at(&SAMPLE, 7), Some(0x08));
        assert_eq!(u16_at(&SAMPLE, 0), Some(0x0201));
        assert_eq!(u16_at(&SAMPLE, 2), Some(0x0403));
        assert_eq!(u32_at(&SAMPLE, 4), Some(0x0807_0605));
        assert_eq!(u64_at(&SAMPLE, 0), Some(0x0807_0605_0403_0201));
        assert_eq!(i32_at(&SAMPLE, 0), Some(0x0403_0201));
        assert_eq!(i32_at(&SAMPLE, 4), Some(0x0807_0605));
        assert_eq!(bytes_at::<4>(&SAMPLE, 0), Some([1, 2, 3, 4]));
        assert_eq!(bytes_at::<0>(&SAMPLE, 8), Some([]));
    }

    #[test]
    fn exact_end_is_in_range() {
        assert_eq!(u32_at(&SAMPLE, 4), Some(0x0807_0605));
        assert_eq!(u16_at(&SAMPLE, 6), Some(0x0807));
        assert_eq!(bytes_at::<4>(&SAMPLE, 4), Some([5, 6, 7, 8]));
        assert_eq!(u64_at(&SAMPLE, 0), Some(0x0807_0605_0403_0201));
    }

    #[test]
    fn off_by_one_past_end_is_none() {
        assert_eq!(u8_at(&SAMPLE, 8), None);
        assert_eq!(u16_at(&SAMPLE, 7), None);
        assert_eq!(u32_at(&SAMPLE, 5), None);
        assert_eq!(u64_at(&SAMPLE, 1), None);
        assert_eq!(i32_at(&SAMPLE, 5), None);
        assert_eq!(bytes_at::<4>(&SAMPLE, 5), None);
        assert_eq!(bytes_at::<0>(&SAMPLE, 9), None);
    }

    #[test]
    fn empty_buffer_is_none() {
        assert_eq!(u8_at(&[], 0), None);
        assert_eq!(u16_at(&[], 0), None);
        assert_eq!(u32_at(&[], 0), None);
        assert_eq!(u64_at(&[], 0), None);
        assert_eq!(i32_at(&[], 0), None);
        assert_eq!(bytes_at::<1>(&[], 0), None);
        assert_eq!(bytes_at::<0>(&[], 0), Some([]));
    }

    #[test]
    fn overflowing_offset_is_none() {
        assert_eq!(u8_at(&SAMPLE, usize::MAX), None);
        assert_eq!(u16_at(&SAMPLE, usize::MAX), None);
        assert_eq!(u32_at(&SAMPLE, usize::MAX), None);
        assert_eq!(u64_at(&SAMPLE, usize::MAX - 3), None);
        assert_eq!(i32_at(&SAMPLE, usize::MAX), None);
        assert_eq!(bytes_at::<4>(&SAMPLE, usize::MAX), None);
        assert_eq!(bytes_at::<4>(&SAMPLE, usize::MAX - 2), None);
    }
}
