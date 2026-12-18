use crate::WireError;

/// Bounds-checked `u32` store for `encode` impls: `WireError::Length` when the
/// 4-byte range at `off` does not fit (mirrors the `check` length error).
pub(super) fn put_u32(
    bytes: &mut [u8],
    off: usize,
    v: u32,
    expected: usize,
) -> Result<(), WireError> {
    let actual = bytes.len();
    let error = || WireError::Length { expected, actual };
    let end = off.checked_add(4).ok_or_else(error)?;
    let dst = bytes.get_mut(off..end).ok_or_else(error)?;
    dst.copy_from_slice(&v.to_le_bytes());
    Ok(())
}

/// Bounds-checked byte-slice store for `encode` impls (see [`put_u32`]).
pub(super) fn put_bytes(
    bytes: &mut [u8],
    off: usize,
    src: &[u8],
    expected: usize,
) -> Result<(), WireError> {
    let actual = bytes.len();
    let error = || WireError::Length { expected, actual };
    let end = off.checked_add(src.len()).ok_or_else(error)?;
    let dst = bytes.get_mut(off..end).ok_or_else(error)?;
    for (d, s) in dst.iter_mut().zip(src.iter()) {
        *d = *s;
    }
    Ok(())
}
