//! Fail-closed request and codec errors with their NV/NT status mapping
//! for `GET_TELEMETRY_SNAPSHOT`.

use nv_win_abi::{NtStatus, NvStatus};

use super::wire_layout::GET_TELEMETRY_SNAPSHOT_VERSION;

/// Fail-closed reasons a `GET_TELEMETRY_SNAPSHOT` request header is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotRequestError {
    /// Fewer than 12 request bytes were supplied.
    TooShort,
    /// Magic does not equal the internal `NVWN` magic.
    BadMagic,
    /// Version is not the supported version (response echoes supported).
    UnsupportedVersion { received: u32 },
    /// Subtype is not `GET_TELEMETRY_SNAPSHOT`.
    UnsupportedSubtype { received: u32 },
}

impl SnapshotRequestError {
    /// Inner NVWN envelope status (the existing native escape header uses
    /// NV status words): `INVALID_ARGUMENT` for a malformed/undersized
    /// request maps to `NtStatus::INVALID_PARAMETER` at the DDI boundary.
    pub const fn status(self) -> NvStatus {
        match self {
            Self::TooShort | Self::BadMagic => NvStatus::INVALID_ARGUMENT,
            Self::UnsupportedVersion { .. } | Self::UnsupportedSubtype { .. } => {
                NvStatus::NOT_SUPPORTED
            }
        }
    }

    /// DDI-facing mapping: undersized/malformed → `STATUS_INVALID_PARAMETER`,
    /// wrong version/subtype → `STATUS_NOT_SUPPORTED`.
    pub const fn nt_status(self) -> NtStatus {
        NtStatus::from_nv_status(self.status())
    }

    /// Wrong-version refusals echo the supported version in the response
    /// header. Other requests carry it too; this helper states the spec
    /// requirement explicitly.
    pub const fn echoes_supported_version(self) -> Option<u32> {
        match self {
            Self::UnsupportedVersion { .. } => Some(GET_TELEMETRY_SNAPSHOT_VERSION),
            _ => None,
        }
    }
}

/// Fail-closed response encode/decode errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotCodecError {
    /// Caller output buffer is smaller than the fixed record/header.
    OutputTooSmall,
    /// Input ended before a required fixed field.
    Truncated,
    /// Response magic is not `NVWN`.
    InvalidMagic,
    /// Response version is not the supported protocol version.
    UnsupportedVersion { received: u32 },
    /// Response subtype is not `GET_TELEMETRY_SNAPSHOT`.
    InvalidSubtype { received: u32 },
    /// Reserved response header flags were non-zero.
    InvalidHeaderFlags,
    /// Status/refusal encoding is inconsistent.
    InvalidStatus,
    /// `payload_len`/buffer length does not match the fixed record shape.
    InvalidPayloadLength,
    /// Payload identity flags contain unknown bits.
    InvalidFlags,
    /// Validity mask has bits outside the defined field set set.
    ReservedValidityBits,
    /// A field with validity bit clear carried a non-zero value slot.
    AbsentFieldNonZero,
    /// A present field value is outside its allowed domain.
    InvalidValue,
    /// ECC tri-state/status/counters violate the PT-5 honesty rules.
    InvalidEcc,
}

impl SnapshotCodecError {
    /// Inner NVWN envelope status for this codec error.
    pub const fn status(self) -> NvStatus {
        match self {
            Self::UnsupportedVersion { .. } => NvStatus::NOT_SUPPORTED,
            _ => NvStatus::INVALID_ARGUMENT,
        }
    }

    /// DDI-facing NTSTATUS mapping (`NOT_SUPPORTED` for version mismatch,
    /// `INVALID_PARAMETER` otherwise).
    pub const fn nt_status(self) -> NtStatus {
        NtStatus::from_nv_status(self.status())
    }
}
