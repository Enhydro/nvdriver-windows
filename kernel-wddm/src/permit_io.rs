//! W1 permit-persistence kernel I/O seat (deny-stubbed skeleton).
//!
//! The pure model (G5-3) owns the record format and the
//! temp+rename op sequence over a virtual FS; this seat will
//! implement exactly those ops over Zw* primitives at
//! PASSIVE_LEVEL: create temp (GENERIC_WRITE|DELETE) -> write ->
//! flush -> rename-replace (FileRenameInformation) -> close.
//! Until the approved W1 landing, the only implementation is
//! [`DenyPermitIo`]: every op denies and no file I/O is reachable.

/// Errors surfaced by the permit file seat (the model maps every
/// error to deny; no partial-success semantics exist here).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermitIoError {
    /// Stub/no-permit refusal (the only reachable outcome today).
    Denied,
    /// Underlying I/O failure (future real implementation).
    Io,
}

/// Kernel-side file primitives behind the W1 pure op sequence.
/// All methods are PASSIVE_LEVEL only; none may be called from
/// DPC/ISR paths.
pub trait PermitFileIo {
    /// Create/truncate the temp progress file.
    fn create_temp(&mut self) -> Result<(), PermitIoError>;
    /// Write the full fixed-size record (bounded, non-paged buffer
    /// owned by the caller at PASSIVE).
    fn write_all(&mut self, record: &[u8]) -> Result<(), PermitIoError>;
    /// Flush the temp file to disk before rename.
    fn flush_temp(&mut self) -> Result<(), PermitIoError>;
    /// Atomically rename-replace the progress file (same directory).
    fn rename_replace(&mut self) -> Result<(), PermitIoError>;
    /// Read the current progress record; returns bytes copied.
    fn read_record(&mut self, buf: &mut [u8]) -> Result<usize, PermitIoError>;
    /// Close any open handle (no-op when nothing is open).
    fn close(&mut self);
}

/// Deny-stub seat: every op denies until the approved W1 landing
/// replaces these bodies with the Zw* primitive sequence.
pub struct DenyPermitIo;

impl PermitFileIo for DenyPermitIo {
    fn create_temp(&mut self) -> Result<(), PermitIoError> {
        Err(PermitIoError::Denied)
    }

    fn write_all(&mut self, _record: &[u8]) -> Result<(), PermitIoError> {
        Err(PermitIoError::Denied)
    }

    fn flush_temp(&mut self) -> Result<(), PermitIoError> {
        Err(PermitIoError::Denied)
    }

    fn rename_replace(&mut self) -> Result<(), PermitIoError> {
        Err(PermitIoError::Denied)
    }

    fn read_record(&mut self, _buf: &mut [u8]) -> Result<usize, PermitIoError> {
        Err(PermitIoError::Denied)
    }

    fn close(&mut self) {}
}
