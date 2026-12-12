//! Gate-5a RM wire codecs for the kernel executor seat (G5-3 item 3).
//!
//! IRQL: pure encode/decode over caller buffers, safe at any IRQL.
//! This module makes NO RM/GSP transport calls — it only turns typed
//! parameters into exact wire bytes (and readbacks back), delegating
//! layouts to the golden-tested core codecs in `nv-win-abi` /
//! `nv-win-core` (open-header layouts, `docs/GATE5_RM_SEQUENCE.md`).
//! Every encoder writes into a caller frame of at most
//! [`MAX_FRAME_BYTES`] via the `*_into` pattern and fails closed on
//! short/oversized buffers. Golden vectors live in the core codec
//! tests (executed there); the `cfg(test)` goldens below are
//! source-pins until a Windows-side runner executes them ([A]).

use nv_win_abi::rm_display_ctrl::{DpCtrl, DpGetLinkConfig};
use nv_win_abi::Wire;
use nv_win_core::gpu::display::gate5_rm_sequence_model::{
    ConfigureFecParams, DfpAssignSorParams, DpConfigStreamParams, DpNotifyLtParams,
};

/// Hard frame ceiling for every codec here (kernel stack budget).
pub const MAX_FRAME_BYTES: usize = 1024;

/// Codec failure (never panics, never partial-writes past `out`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodecError {
    /// Caller buffer smaller than the wire struct.
    BufferTooSmall { needed: usize, have: usize },
    /// Wire struct itself exceeds the frame ceiling (unreachable for
    /// the built-in layouts; kept fail-closed).
    FrameTooLarge { needed: usize },
}

fn check_frame(needed: usize, out_len: usize) -> Result<(), CodecError> {
    if needed > MAX_FRAME_BYTES {
        return Err(CodecError::FrameTooLarge { needed });
    }
    if out_len < needed {
        return Err(CodecError::BufferTooSmall { needed, have: out_len });
    }
    Ok(())
}

/// Encode `NV0073_CTRL_CMD_DP_CTRL` (28 B) into `out`; returns bytes written.
pub fn encode_dp_ctrl_into(p: &DpCtrl, out: &mut [u8]) -> Result<usize, CodecError> {
    check_frame(DpCtrl::SIZE, out.len())?;
    p.encode(&mut out[..DpCtrl::SIZE])
        .map_err(|_| CodecError::BufferTooSmall { needed: DpCtrl::SIZE, have: out.len() })?;
    Ok(DpCtrl::SIZE)
}

/// Encode `NV0073_CTRL_CMD_DP_GET_LINK_CONFIG` (24 B) into `out`.
pub fn encode_get_link_config_into(p: &DpGetLinkConfig, out: &mut [u8]) -> Result<usize, CodecError> {
    check_frame(DpGetLinkConfig::SIZE, out.len())?;
    p.encode(&mut out[..DpGetLinkConfig::SIZE]).map_err(|_| CodecError::BufferTooSmall {
        needed: DpGetLinkConfig::SIZE,
        have: out.len(),
    })?;
    Ok(DpGetLinkConfig::SIZE)
}

/// Encode `NV0073_CTRL_CMD_DP_CONFIG_STREAM` SST params (84 B) into `out`.
pub fn encode_dp_config_stream_into(
    p: &DpConfigStreamParams,
    out: &mut [u8],
) -> Result<usize, CodecError> {
    check_frame(DpConfigStreamParams::SIZE, out.len())?;
    let mut buf = [0u8; DpConfigStreamParams::SIZE];
    p.encode(&mut buf);
    let n = DpConfigStreamParams::SIZE;
    if let Some(dst) = out.get_mut(..n) {
        dst.copy_from_slice(&buf);
    }
    Ok(n)
}

/// Encode `NV0073_CTRL_CMD_DFP_ASSIGN_SOR` params (80 B) into `out`.
/// Output fields (sorAssignList/WithTag) are zeroed; RM fills them.
pub fn encode_assign_sor_into(p: &DfpAssignSorParams, out: &mut [u8]) -> Result<usize, CodecError> {
    check_frame(DfpAssignSorParams::SIZE, out.len())?;
    let mut buf = [0u8; DfpAssignSorParams::SIZE];
    p.encode(&mut buf);
    let n = DfpAssignSorParams::SIZE;
    if let Some(dst) = out.get_mut(..n) {
        dst.copy_from_slice(&buf);
    }
    Ok(n)
}

/// Encode `NV0073_CTRL_CMD_DP_NOTIFY_LT` params (12 B) into `out`.
pub fn encode_notify_lt_into(p: &DpNotifyLtParams, out: &mut [u8]) -> Result<usize, CodecError> {
    check_frame(DpNotifyLtParams::SIZE, out.len())?;
    let mut buf = [0u8; DpNotifyLtParams::SIZE];
    p.encode(&mut buf);
    let n = DpNotifyLtParams::SIZE;
    if let Some(dst) = out.get_mut(..n) {
        dst.copy_from_slice(&buf);
    }
    Ok(n)
}

/// Encode `NV0073_CTRL_CMD_DP_CONFIGURE_FEC` params (12 B) into `out`.
pub fn encode_configure_fec_into(
    p: &ConfigureFecParams,
    out: &mut [u8],
) -> Result<usize, CodecError> {
    check_frame(ConfigureFecParams::SIZE, out.len())?;
    let mut buf = [0u8; ConfigureFecParams::SIZE];
    p.encode(&mut buf);
    let n = ConfigureFecParams::SIZE;
    if let Some(dst) = out.get_mut(..n) {
        dst.copy_from_slice(&buf);
    }
    Ok(n)
}

/// Decode tagged SOR assignments `(displayMask, sorType)` per SOR index
/// from an ASSIGN_SOR readback reply (80 B struct; short input ⇒ zeros
/// via the core decoder's bounds-checked reads).
pub fn decode_assign_sor_tagged(
    reply: &[u8],
) -> [(u32, u32); nv_win_core::gpu::display::gate5_rm_sequence_model::MAX_SORS] {
    DfpAssignSorParams::tagged_assignments(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golden_dp_ctrl_bytes() {
        // Golden vector restated from the core codec layout
        // (ctrl0073dp.h:441 offsets 0/4/8/12/16/20/24; abi tests pin it).
        let p = DpCtrl {
            subdevice: 0,
            display_id: 0x800,
            cmd: (1 << 0) | (1 << 1) | (1 << 7),
            data: (0x1e << 8) | 4 | (1 << 18),
            err: 0,
            retry_ms: 0,
            eight_lane_dpcd_base: 0,
        };
        let mut out = [0u8; MAX_FRAME_BYTES];
        assert_eq!(encode_dp_ctrl_into(&p, &mut out), Ok(28));
        assert_eq!(&out[4..8], &0x800u32.to_le_bytes());
        assert_eq!(&out[8..12], &p.cmd.to_le_bytes());
        assert_eq!(&out[12..16], &p.data.to_le_bytes());
        // Short buffer fails closed.
        assert_eq!(
            encode_dp_ctrl_into(&p, &mut out[..10]),
            Err(CodecError::BufferTooSmall { needed: 28, have: 10 })
        );
    }

    #[test]
    fn golden_config_stream_and_assign_sor_sizes() {
        let mut out = [0u8; MAX_FRAME_BYTES];
        let cs = DpConfigStreamParams::sst_default(0, 2, true);
        assert_eq!(encode_dp_config_stream_into(&cs, &mut out), Ok(84));
        assert_eq!(&out[8..12], &2u32.to_le_bytes());
        assert_eq!(out[16], 1, "bEnableOverride");
        assert_eq!(&out[72..76], &64u32.to_le_bytes(), "tuSize");
        let a = DfpAssignSorParams::new(0x800);
        assert_eq!(encode_assign_sor_into(&a, &mut out), Ok(80));
        assert_eq!(&out[4..8], &0x800u32.to_le_bytes());
        assert_eq!(encode_assign_sor_into(&a, &mut out[..79]), Err(CodecError::BufferTooSmall { needed: 80, have: 79 }));
    }

    #[test]
    fn tagged_readback_decode_matches_core() {
        let mut rb = [0u8; 80];
        rb[40 + 16..40 + 20].copy_from_slice(&0x800u32.to_le_bytes());
        rb[40 + 20..40 + 24].copy_from_slice(&1u32.to_le_bytes());
        let tagged = decode_assign_sor_tagged(&rb);
        assert_eq!(tagged[2], (0x800, 1));
        assert_eq!(decode_assign_sor_tagged(&[]), [(0, 0); 4]);
    }
}
