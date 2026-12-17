//! HDCP 1.x / 2.2 Content Protection Offload (`SEC2` / `DPU`) — offline
//! state-machine oracle only, never a Windows HDCP implementation.
//!
//! Ported from `nvdriver/src/nvidia/src/gpu/hdcp.rs` (`#![no_std]`, `#![forbid(unsafe_code)]`).
//!
//! Naming guard (docs/CONTENT_PROTECTION_SPEC.md §5, rules H1/H2):
//! - Rule H1: nothing in the KMD may call [`HdcpController::authenticate_head`]
//!   or read [`HdcpController::keys_decrypted`] as evidence for an OPM,
//!   QueryInterface, or ELD answer. This model's results must never feed
//!   OPM/ELD answers; the fuzz oracle is kept as state-machine-only.
//! - Rule H2: no key material may be added to this model; keys are out of
//!   scope for this repository lane. [`HdcpController::load_decrypted_keys`]
//!   only records a model flag and performs no key load.
//! - It performs no AUX/DDC transaction, key exchange, SRM/revocation
//!   handling, or link-encryption programming. There is no standalone
//!   HDCP query/enable WDDM DDI: any real exposure must go through the
//!   documented OPM query-interface surface.

use nv_win_abi::NvStatus;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HdcpVersion {
    None,
    Hdcp1x,
    Hdcp22,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HdcpHeadSession {
    pub version: HdcpVersion,
    pub authenticated: bool,
    pub encryption_enabled: bool,
    pub bksv: [u8; 5],
}

/// Offline HDCP state-machine oracle only. Never use its fields or
/// authenticate results as evidence for OPM or ELD answers (rule H1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HdcpController {
    pub skip_hdcp22_init: bool,
    pub keys_decrypted: bool,
    pub heads: [HdcpHeadSession; 4],
}

impl Default for HdcpController {
    fn default() -> Self {
        Self::new()
    }
}

impl HdcpController {
    pub const fn new() -> Self {
        Self {
            skip_hdcp22_init: false,
            keys_decrypted: false,
            heads: [HdcpHeadSession {
                version: HdcpVersion::None,
                authenticated: false,
                encryption_enabled: false,
                bksv: [0; 5],
            }; 4],
        }
    }

    /// Model-only flag toggle for the offline oracle; performs no key load
    /// and must not be read as OPM/ELD evidence (rules H1/H2).
    pub fn load_decrypted_keys(&mut self, key_valid: bool) -> NvStatus {
        if !key_valid {
            return NvStatus::INVALID_DATA;
        }
        self.keys_decrypted = true;
        NvStatus::OK
    }

    /// Offline state-machine oracle step (BKSV popcount rule only). No KMD
    /// caller may use this result as evidence for OPM/ELD answers (rule H1);
    /// it performs no link authentication or encryption programming.
    pub fn authenticate_head(&mut self, head: u8, version: HdcpVersion, bksv: [u8; 5]) -> NvStatus {
        let idx = head as usize;
        if idx >= self.heads.len() || !self.keys_decrypted {
            return NvStatus::STATE_IN_USE;
        }
        if version == HdcpVersion::None {
            return NvStatus::INVALID_ARGUMENT;
        }
        if version == HdcpVersion::Hdcp22 && self.skip_hdcp22_init {
            return NvStatus::NOT_SUPPORTED;
        }
        if version == HdcpVersion::Hdcp1x {
            let ones: u32 = bksv.iter().map(|b| b.count_ones()).sum();
            if ones != 20 {
                return NvStatus::INVALID_DATA;
            }
        }
        let slot = match self.heads.get_mut(idx) {
            Some(slot) => slot,
            None => return NvStatus::STATE_IN_USE,
        };
        *slot = HdcpHeadSession {
            version,
            authenticated: true,
            encryption_enabled: true,
            bksv,
        };
        NvStatus::OK
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authenticate_head_rejects_out_of_range_head() {
        // [V] Head indices at or beyond the fixed array are refused.
        let mut c = HdcpController::new();
        c.keys_decrypted = true;
        assert_eq!(
            c.authenticate_head(4, HdcpVersion::Hdcp1x, [0x11; 5]),
            NvStatus::STATE_IN_USE
        );
        assert_eq!(
            c.authenticate_head(u8::MAX, HdcpVersion::Hdcp1x, [0x11; 5]),
            NvStatus::STATE_IN_USE
        );
    }
}
