use nv_win_abi::NvStatus;

/// Checked little-endian `u32` read at `offset`; short or overflowing
/// ranges return [`NvStatus::INVALID_ARGUMENT`] instead of panicking.
pub(super) fn read_u32_le(buf: &[u8], offset: usize) -> Result<u32, NvStatus> {
    let end = offset.checked_add(4).ok_or(NvStatus::INVALID_ARGUMENT)?;
    let bytes = buf.get(offset..end).ok_or(NvStatus::INVALID_ARGUMENT)?;
    let bytes: [u8; 4] = bytes.try_into().map_err(|_| NvStatus::INVALID_ARGUMENT)?;
    Ok(u32::from_le_bytes(bytes))
}

/// Checked little-endian `u64` read at `offset`; short or overflowing
/// ranges return [`NvStatus::INVALID_ARGUMENT`] instead of panicking.
pub(super) fn read_u64_le(buf: &[u8], offset: usize) -> Result<u64, NvStatus> {
    let end = offset.checked_add(8).ok_or(NvStatus::INVALID_ARGUMENT)?;
    let bytes = buf.get(offset..end).ok_or(NvStatus::INVALID_ARGUMENT)?;
    let bytes: [u8; 8] = bytes.try_into().map_err(|_| NvStatus::INVALID_ARGUMENT)?;
    Ok(u64::from_le_bytes(bytes))
}
