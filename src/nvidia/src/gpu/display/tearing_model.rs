//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` tearing-eligibility model
//! (P4 of the pacing plan, spec §6.1).
//!
//! Public contract modeled `[D]` (Microsoft Learn, read 2026-12-16;
//! no proprietary NVIDIA code, headers, SDK, NVAPI, or binaries):
//! - `DXGI_PRESENT_ALLOW_TEARING` (`dxgi.h` / Learn "DXGI_PRESENT"):
//!   `0x00000200` (512). Used with swap chains created with
//!   `DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING`; present must use sync
//!   interval 0 and be windowed (not exclusive full-screen).
//! - `DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING` (`dxgi.h` / Learn
//!   "DXGI_SWAP_CHAIN_FLAG"): `0x00000800` (2048).
//! - `DXGI_ERROR_INVALID_CALL` (`0x887A000C`): invalid tearing present
//!   combination; the UMD maps rejects to `E_INVALIDARG` until the
//!   SDK constant is measured on the Windows host (spec §2.6 † row).
//!
//! Fail-closed gate: `TearingInputs::caps_allow_tearing` has exactly
//! one production source in the KMD and it is the literal `false`
//! until OQ-P4 closes (the `CheckFeatureSupport(PRESENT_ALLOW_TEARING)`
//! carrier and T1 immediate flips are not measured/proven yet).
//! `FlipCaps` therefore stays `0x2` (FlipOnVSyncMmIo only) and this
//! model never enables tearing or immediate flips.
//!
//! Evidence `[A]` static contract; `[V]` host unit + fuzz tests only.

/// `DXGI_PRESENT_ALLOW_TEARING` (public `dxgi.h` / Learn "DXGI_PRESENT"):
/// 512 (`0x200`).
pub const DXGI_PRESENT_ALLOW_TEARING: u32 = 512;

/// `DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING` (public `dxgi.h` / Learn
/// "DXGI_SWAP_CHAIN_FLAG"): 2048 (`0x800`).
pub const DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING: u32 = 2048;

/// Caller-supplied facts for one present's tearing eligibility check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TearingInputs {
    /// True for flip-model swap effects (`FLIP_SEQUENTIAL`/`FLIP_DISCARD`).
    pub swap_effect_is_flip: bool,
    /// Requested DXGI sync interval (0 required when tearing is active).
    pub sync_interval: u32,
    /// Present flags (`DXGI_PRESENT_*`; modeled bits + tearing bit).
    pub present_flags: u32,
    /// Swap-chain creation flags (`DXGI_SWAP_CHAIN_FLAG_*`).
    pub swapchain_flags: u32,
    /// True when the present is windowed / not exclusive full-screen.
    /// KMD shadow uses the fail-closed value except where a caller can
    /// observe the display-only path.
    pub windowed_not_exclusive: bool,
    /// Must stay `false` until OQ-P4 closes.
    pub caps_allow_tearing: bool,
}

/// Result of a tearing-eligibility check.
///
/// `Allowed` means the call is valid; tearing is active iff the
/// `DXGI_PRESENT_ALLOW_TEARING` flag is present, otherwise the present
/// proceeds vsync-locked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TearingVerdict {
    Allowed,
    InvalidCall(TearingReject),
}

/// First failing tearing validation rule, in pinned decision order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TearingReject {
    NotFlipEffect,
    SyncIntervalNotZero,
    TearingFlagNotSetOnSwapchain,
    ExclusiveFullscreen,
    CapsDoNotAllowTearing,
}

/// Evaluate tearing eligibility. First match wins:
/// `!swap_effect_is_flip` -> `NotFlipEffect`;
/// `sync_interval != 0` -> `SyncIntervalNotZero`;
/// present tearing flag absent -> `Allowed` (vsync-locked);
/// swap-chain tearing flag absent -> `TearingFlagNotSetOnSwapchain`;
/// `!windowed_not_exclusive` -> `ExclusiveFullscreen`;
/// `!caps_allow_tearing` -> `CapsDoNotAllowTearing`; else `Allowed`.
pub fn tearing_eligibility(inputs: &TearingInputs) -> TearingVerdict {
    if !inputs.swap_effect_is_flip {
        return TearingVerdict::InvalidCall(TearingReject::NotFlipEffect);
    }
    if inputs.sync_interval != 0 {
        return TearingVerdict::InvalidCall(TearingReject::SyncIntervalNotZero);
    }
    if inputs.present_flags & DXGI_PRESENT_ALLOW_TEARING == 0 {
        // Tearing not requested: the call is a valid vsync-locked present.
        return TearingVerdict::Allowed;
    }
    if inputs.swapchain_flags & DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING == 0 {
        return TearingVerdict::InvalidCall(TearingReject::TearingFlagNotSetOnSwapchain);
    }
    if !inputs.windowed_not_exclusive {
        return TearingVerdict::InvalidCall(TearingReject::ExclusiveFullscreen);
    }
    if !inputs.caps_allow_tearing {
        return TearingVerdict::InvalidCall(TearingReject::CapsDoNotAllowTearing);
    }
    TearingVerdict::Allowed
}

#[cfg(test)]
#[path = "tearing_model/tests.rs"]
mod tests;
