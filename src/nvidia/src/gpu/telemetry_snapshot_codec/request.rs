//! Fixed 12-byte `GET_TELEMETRY_SNAPSHOT` request parsing and fail-closed
//! refusal header encoding (`[A]` custom versioned envelope; no pointers).

use nv_win_abi::wddm::NVWIN_ESCAPE_MAGIC;

use super::error::{SnapshotCodecError, SnapshotRequestError};
use super::wire_layout::*;

/// Validated request fields. No pointers or caller addresses are ever parsed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SnapshotRequest {
    /// Validated protocol version (always the supported version).
    pub version: u32,
    /// Validated subtype (always `GET_TELEMETRY_SNAPSHOT`).
    pub subtype: u32,
}

/// Encode the fixed 12-byte request (`magic`, `version`, `subtype`).
pub fn encode_snapshot_request(out: &mut [u8]) -> Result<usize, SnapshotCodecError> {
    if out.len() < GET_TELEMETRY_SNAPSHOT_REQUEST_SIZE {
        return Err(SnapshotCodecError::OutputTooSmall);
    }
    let dst = out
        .get_mut(..GET_TELEMETRY_SNAPSHOT_REQUEST_SIZE)
        .ok_or(SnapshotCodecError::OutputTooSmall)?;
    dst.fill(0);
    write_u32(dst, 0, NVWIN_ESCAPE_MAGIC)?;
    write_u32(dst, 4, GET_TELEMETRY_SNAPSHOT_VERSION)?;
    write_u32(dst, 8, GET_TELEMETRY_SNAPSHOT_SUBTYPE)?;
    Ok(GET_TELEMETRY_SNAPSHOT_REQUEST_SIZE)
}

/// Parse/validate a `GET_TELEMETRY_SNAPSHOT` request prefix. Extra trailing
/// bytes are ignored because the request carries no length/pointer fields.
pub fn parse_snapshot_request(bytes: &[u8]) -> Result<SnapshotRequest, SnapshotRequestError> {
    if bytes.len() < GET_TELEMETRY_SNAPSHOT_REQUEST_SIZE {
        return Err(SnapshotRequestError::TooShort);
    }
    let magic = read_u32(bytes, 0).map_err(|_| SnapshotRequestError::TooShort)?;
    if magic != NVWIN_ESCAPE_MAGIC {
        return Err(SnapshotRequestError::BadMagic);
    }
    let version = read_u32(bytes, 4).map_err(|_| SnapshotRequestError::TooShort)?;
    if version != GET_TELEMETRY_SNAPSHOT_VERSION {
        return Err(SnapshotRequestError::UnsupportedVersion { received: version });
    }
    let subtype = read_u32(bytes, 8).map_err(|_| SnapshotRequestError::TooShort)?;
    if subtype != GET_TELEMETRY_SNAPSHOT_SUBTYPE {
        return Err(SnapshotRequestError::UnsupportedSubtype { received: subtype });
    }
    Ok(SnapshotRequest { version, subtype })
}

/// Encode a fail-closed refusal header. Always echoes the supported version
/// (the wrong-version rule) and writes `payload_len = 0`; leaves bytes past
/// the 24-byte header untouched.
pub fn encode_snapshot_refusal(
    error: SnapshotRequestError,
    out: &mut [u8],
) -> Result<usize, SnapshotCodecError> {
    if out.len() < GET_TELEMETRY_SNAPSHOT_HEADER_SIZE {
        return Err(SnapshotCodecError::OutputTooSmall);
    }
    let dst = out
        .get_mut(..GET_TELEMETRY_SNAPSHOT_HEADER_SIZE)
        .ok_or(SnapshotCodecError::OutputTooSmall)?;
    dst.fill(0);
    write_u32(dst, OFF_MAGIC, NVWIN_ESCAPE_MAGIC)?;
    write_u32(dst, OFF_VERSION, GET_TELEMETRY_SNAPSHOT_VERSION)?;
    write_u32(dst, OFF_SUBTYPE, GET_TELEMETRY_SNAPSHOT_SUBTYPE)?;
    write_u32(dst, OFF_STATUS, error.status().0)?;
    write_u32(dst, OFF_PAYLOAD_LEN, 0)?;
    write_u32(dst, OFF_HEADER_FLAGS, 0)?;
    Ok(GET_TELEMETRY_SNAPSHOT_HEADER_SIZE)
}
