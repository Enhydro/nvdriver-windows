//! Pure, bounded codec for the clean-room `GET_TELEMETRY_SNAPSHOT`
//! diagnostic escape (`[A]` custom versioned envelope, `[V]` host tests;
//! unwired — no KMD escape handler consumes it yet).
//!
//! Design provenance (`[A]`): `docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md`
//! §5/§6 T8a. This is **not** NVML ABI and claims no proprietary/client
//! compatibility; it is a fixed, pointer-free, read-only record under the
//! existing internal `NVWN` magic so a client can distinguish a measured
//! value from an unavailable field. The QAI perf-data structs have no
//! validity bits, so a wire zero is ambiguous; here every logical field has
//! an explicit validity bit and an absent field is rejected if its value
//! slot is non-zero.
//!
//! Wire envelope (all little-endian):
//! - Request (12 B): `magic = "NVWN"`, `version = 1`, `subtype = 6`
//!   (`GET_TELEMETRY_SNAPSHOT`). No pointers, no length-bearing payload.
//! - Response header (24 B): `magic`, `version` (supported version is
//!   echoed, including on a wrong-version refusal), `subtype`, `status`
//!   (`NvStatus`), `payload_len` (fixed record size on success, 0 on
//!   refusal), `flags` (reserved, must be 0).
//! - Success payload (424 B, total response 448 B, hard bound 4 KiB):
//!   `flags` (bit 0 = identity missing / fallback arch), `arch` code,
//!   two validity bitmask words (64 bits each), fixed 8-byte value slots,
//!   ECC tri-state fields, memory pools, and 16 engine-utilization bytes.
//!
//! Fail-closed rules:
//! - undersized request or output → `INVALID_PARAMETER`; wrong version →
//!   `NOT_SUPPORTED` with the supported version echoed in the response
//!   header; wrong magic/subtype/length/flags/validity bits → error.
//! - No field may be read when its validity bit is clear; absent slots
//!   must be zero on the wire (a non-zero absent slot is rejected).
//! - A measured zero is encoded with its validity bit set and value zero;
//!   an unavailable field has its bit clear. The two never collapse.
//! - Policy maxima/trips occupy dedicated policy slots (never live
//!   measurement slots), and the ECC section keeps the PT-5 tri-state
//!   (`Unsupported`/`Unavailable`/`Reported`) so a failed read cannot look
//!   like all-zero healthy counters.

pub mod decode;
pub mod decode_sections;
pub mod encode;
pub mod error;
pub mod request;
pub mod snapshot_payload;
pub mod wire_layout;

pub use decode::{decode_snapshot_response, DecodedSnapshotResponse};
pub use encode::encode_snapshot_response;
pub use error::{SnapshotCodecError, SnapshotRequestError};
pub use request::{
    encode_snapshot_refusal, encode_snapshot_request, parse_snapshot_request, SnapshotRequest,
};
pub use snapshot_payload::{PolicyLimits, TelemetrySnapshotPayload};
pub use wire_layout::{
    validity, GET_TELEMETRY_SNAPSHOT_HEADER_SIZE, GET_TELEMETRY_SNAPSHOT_MAX_OUTPUT_BYTES,
    GET_TELEMETRY_SNAPSHOT_PAYLOAD_SIZE, GET_TELEMETRY_SNAPSHOT_REQUEST_SIZE,
    GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE, GET_TELEMETRY_SNAPSHOT_SUBTYPE,
    GET_TELEMETRY_SNAPSHOT_VERSION,
};

#[cfg(test)]
mod tests;
