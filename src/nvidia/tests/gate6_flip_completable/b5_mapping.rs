//! B5 error-mapping mirror for the core `FlipChainError` surface
//! (`docs/ACTIVATION_FAILURE_AUDIT.md` B5; plan §11.2/§11.3) (`[V]`).

use super::support::*;
use nv_win_core::gpu::display::flip_chain_model::{FlipChainError, FlipSubmit, SyncMode};
use nv_win_core::gpu::display::present_model::PresentFormat;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum B5Status {
    InvalidParameter,
    InsufficientResources,
}

/// B5 mapping mirror: model validation refuses map to `INVALID_PARAMETER`;
/// busy/queue-full maps to retryable `INSUFFICIENT_RESOURCES`. Exhaustive
/// `match` keeps the enum and mapping from drifting.
pub(crate) fn b5_submit_status(err: FlipChainError) -> B5Status {
    match err {
        FlipChainError::BufferInUse => B5Status::InsufficientResources,
        FlipChainError::BadBufferCount
        | FlipChainError::BadTiming
        | FlipChainError::BadBuffer
        | FlipChainError::BufferNotRegistered
        | FlipChainError::BufferOnScreen
        | FlipChainError::NotResident
        | FlipChainError::NullAddress
        | FlipChainError::AddressMismatch
        | FlipChainError::BadPitch
        | FlipChainError::BadToken
        | FlipChainError::TokenNotQueued
        | FlipChainError::NonMonotonicTimestamp
        | FlipChainError::InvalidTimestamp
        | FlipChainError::NotHardwareVblank
        | FlipChainError::ModeChangePending
        | FlipChainError::Stopped
        | FlipChainError::BatchFull
        | FlipChainError::WrongState
        | FlipChainError::ImmediateNotAdvertised
        | FlipChainError::AliasedBuffer
        | FlipChainError::AllocationNotMapped
        | FlipChainError::BadAllocationIdentity
        | FlipChainError::ProofPending
        | FlipChainError::StaleProof
        | FlipChainError::StaleProofInvalidation
        | FlipChainError::UnsupportedFormat
        | FlipChainError::FormatMismatch
        | FlipChainError::Layout(_)
        | FlipChainError::Iso(_) => B5Status::InvalidParameter,
    }
}

/// Submit-ahead publisher refusal is push-unavailable => retryable
/// `INSUFFICIENT_RESOURCES` (plan §11.3).
pub(crate) fn b5_program_refusal_status() -> B5Status {
    B5Status::InsufficientResources
}

#[test]
fn b5_error_mapping_classifies_validation_and_resource_refusals() {
    assert_eq!(
        b5_submit_status(FlipChainError::AddressMismatch),
        B5Status::InvalidParameter
    );
    assert_eq!(
        b5_submit_status(FlipChainError::NullAddress),
        B5Status::InvalidParameter
    );
    assert_eq!(
        b5_submit_status(FlipChainError::ImmediateNotAdvertised),
        B5Status::InvalidParameter
    );
    assert_eq!(
        b5_submit_status(FlipChainError::BufferInUse),
        B5Status::InsufficientResources
    );
    // The new suite's submit-side validation refusal uses the same map.
    with_scenario(|h| {
        let err = h
            .try_submit(FlipSubmit {
                buffer: 0,
                address: buf_va(1),
                segment: 1,
                pitch_bytes: PITCH,
                format: PresentFormat::B8G8R8A8,
                sync: SyncMode::VsyncLocked,
            })
            .unwrap_err();
        assert_eq!(err, FlipChainError::AddressMismatch);
        assert_eq!(b5_submit_status(err), B5Status::InvalidParameter);
        h.check_invariants();
    });
}
