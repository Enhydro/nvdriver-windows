//! Pure GSP-RM RPC reply decoders extracted from the kernel
//! hardware-exec path (P-Muse-16): the global GR context-buffer size
//! table reply, the work-submit token reply, and the channel-create
//! reply id. All functions are total and panic-free on arbitrary
//! reply bytes (missing bytes read as 0 via [`crate::le`]); the
//! kernel keeps allocation, DMA mapping, promotion, and klog.

use crate::le::u32_at;
use crate::NvStatus;

/// Number of GPU-wide global GR context buffers in the reply table.
pub const GR_GLOBAL_COUNT: usize = 7;

/// GB202 subcontext header bytes prepended to the main GR context
/// buffer size.
pub const GB202_SUBCTX_HEADER_BYTES: usize = 64 * 0x1000;

/// Decoded global GR context-buffer sizes from a
/// `CTRL_STATIC_KGR_GET_CTX_BUFS` reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct GrGlobalCtxSizes {
    pub main_size: usize,
    pub patch_size: usize,
    /// Page-rounded sizes for global buffer indices
    /// `0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x18` (in that order).
    pub sizes: [usize; GR_GLOBAL_COUNT],
}

/// Reply dword indices (8-byte stride) of the global size table.
const GR_GLOBAL_INDICES: [usize; GR_GLOBAL_COUNT] = [0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x18];

fn page_round_up(size: usize) -> usize {
    if size > 0 {
        size.saturating_add(0xfff) & !0xfff
    } else {
        0
    }
}

/// Parse the global GR context-buffer sizes out of a
/// `CTRL_STATIC_KGR_GET_CTX_BUFS` RPC reply buffer. Sizes are u32
/// fields at 8-byte stride (main at index `0x00`, patch at `0x10`,
/// globals at [`GR_GLOBAL_INDICES`]), page-rounded; the main size
/// additionally includes [`GB202_SUBCTX_HEADER_BYTES`]. The GFXP
/// pool buffer (`[5]`) is only allocated when the GFXP control block
/// (`[4]`) is non-zero, so a zero `[4]` also zeroes `[5]`.
pub fn parse_gr_global_ctx_sizes(rpc_buf: &[u8]) -> GrGlobalCtxSizes {
    let rd_sz = |idx: usize| u32_at(rpc_buf, idx * 8).unwrap_or(0) as usize;
    let main_raw = rd_sz(0x00);
    let patch_raw = rd_sz(0x10);
    let mut sizes = [0usize; GR_GLOBAL_COUNT];
    let mut i = 0usize;
    while i < GR_GLOBAL_COUNT {
        let idx = GR_GLOBAL_INDICES.get(i).copied().unwrap_or(0);
        if let Some(slot) = sizes.get_mut(i) {
            *slot = page_round_up(rd_sz(idx));
        }
        i += 1;
    }
    if sizes[4] == 0 {
        sizes[5] = 0;
    }
    GrGlobalCtxSizes {
        main_size: if main_raw > 0 {
            page_round_up(main_raw) + GB202_SUBCTX_HEADER_BYTES
        } else {
            0
        },
        patch_size: page_round_up(patch_raw),
        sizes,
    }
}

/// Work-submit token from a `CTRL_CHAN_GET_WORK_SUBMIT_TOKEN` reply
/// (u32 at offset 0; missing bytes read as 0 = "no token").
pub fn parse_work_submit_token(rpc_buf: &[u8]) -> u32 {
    u32_at(rpc_buf, 0).unwrap_or(0)
}

/// A sibling channel is ready when the token query succeeded with
/// `NV_OK` (or the tolerated `0x40` status) *and* returned a nonzero
/// token.
pub fn work_submit_ready(token: u32, tok_status: Result<NvStatus, NvStatus>) -> bool {
    token != 0 && matches!(tok_status, Ok(NvStatus::OK) | Ok(NvStatus(0x40)))
}

/// Channel id from a channel-create RPC reply (u32 at offset `0x8c`).
pub const CHANNEL_CREATE_ID_OFFSET: usize = 0x8c;

/// Parse the channel id recorded in a channel-create reply buffer.
pub fn parse_channel_create_id(rpc_buf: &[u8]) -> u32 {
    u32_at(rpc_buf, CHANNEL_CREATE_ID_OFFSET).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::{offset_of, size_of};

    #[test]
    fn layout_constants() {
        assert_eq!(GR_GLOBAL_COUNT, 7);
        assert_eq!(GB202_SUBCTX_HEADER_BYTES, 0x4_0000);
        assert_eq!(CHANNEL_CREATE_ID_OFFSET, 0x8c);
        assert_eq!(size_of::<GrGlobalCtxSizes>(), 8 + 8 + 7 * 8);
        assert_eq!(offset_of!(GrGlobalCtxSizes, main_size), 0);
        assert_eq!(offset_of!(GrGlobalCtxSizes, patch_size), 8);
        assert_eq!(offset_of!(GrGlobalCtxSizes, sizes), 16);
    }

    #[test]
    fn empty_reply_is_all_zero() {
        let got = parse_gr_global_ctx_sizes(&[]);
        assert_eq!(
            got,
            GrGlobalCtxSizes {
                main_size: 0,
                patch_size: 0,
                sizes: [0; GR_GLOBAL_COUNT],
            }
        );
        assert_eq!(parse_work_submit_token(&[]), 0);
        assert_eq!(parse_channel_create_id(&[]), 0);
    }

    #[test]
    fn token_readiness_rules() {
        assert!(work_submit_ready(1, Ok(NvStatus::OK)));
        assert!(work_submit_ready(1, Ok(NvStatus(0x40))));
        assert!(!work_submit_ready(0, Ok(NvStatus::OK)));
        assert!(!work_submit_ready(1, Ok(NvStatus(0x41))));
        assert!(!work_submit_ready(1, Err(NvStatus::OK)));
    }
}
